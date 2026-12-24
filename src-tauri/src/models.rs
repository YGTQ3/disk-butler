//! 模型管家（只检测不清理）：盘点本地大模型文件，列出来交给用户自己决定。
//! 只读枚举环境变量、官方配置、常见目录与用户自定义目录；从不删除任何东西。

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use tauri::Manager;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelEntry {
    /// 来源应用，如 "LM Studio" / "Ollama" / "HuggingFace" / "自定义"
    pub source: String,
    /// 磁盘上的实际文件名
    pub name: String,
    /// 易读模型名（如 Ollama 反查出的 `qwen2.5:14b`、HF 逻辑文件名）
    pub display_name: Option<String>,
    /// 分片所属模型组（如 HF 的 `org/repo`），供前端折叠聚合
    pub group: Option<String>,
    /// 完整路径（供"打开所在文件夹"）
    pub path: String,
    pub size: u64,
    /// 最后修改时间（Unix 秒；0 表示取不到）
    pub modified: u64,
    /// 推荐卸载命令（如 `ollama rm qwen2.5:14b`），仅供一键复制
    pub cli_hint: Option<String>,
    /// Ollama 下无任何 manifest 引用的孤儿权重文件
    pub is_orphan: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannedModelDir {
    pub source: String,
    pub path: String,
    pub exists: bool,
    pub is_custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelScan {
    pub entries: Vec<ModelEntry>,
    pub total_size: u64,
    pub scanned_dirs: Vec<ScannedModelDir>,
}

/// 至少多大才算"大模型文件"（更小的多是分词器/配置，不值得列）。
const MIN_SIZE: u64 = 50 * 1024 * 1024; // 50MB

fn is_model_file(name_lower: &str) -> bool {
    name_lower.ends_with(".gguf")
        || name_lower.ends_with(".safetensors")
        || name_lower.ends_with(".bin")
        || name_lower.ends_with(".pt")
        || name_lower.ends_with(".pth")
        || name_lower.ends_with(".onnx")
        || name_lower.ends_with(".ckpt")
}

fn normalize_dir_key(p: &Path) -> String {
    let raw = p.to_string_lossy().replace('/', "\\");
    let trimmed = raw.trim_end_matches('\\');
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        format!("{}\\", trimmed.to_ascii_lowercase())
    } else {
        trimmed.to_ascii_lowercase()
    }
}

/// 读取 Windows 底层文件唯一标识 (volume_serial, index_high, index_low)，
/// 用于彻底防止 HF snapshots/blobs 硬链接或目录重叠导致的重复计数。
#[cfg(windows)]
fn file_unique_id(path: &Path) -> Option<(u32, u32, u32)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let f = std::fs::File::open(path).ok()?;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetFileInformationByHandle(f.as_raw_handle() as _, &mut info) };
    if ok == 0 {
        return None;
    }
    Some((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

#[cfg(not(windows))]
fn file_unique_id(_path: &Path) -> Option<(u32, u32, u32)> {
    None
}

struct DedupSet {
    ids: HashSet<(u32, u32, u32)>,
    paths: HashSet<String>,
}

impl DedupSet {
    fn new() -> Self {
        Self {
            ids: HashSet::new(),
            paths: HashSet::new(),
        }
    }

    fn insert(&mut self, path: &Path) -> bool {
        if let Some(id) = file_unique_id(path) {
            return self.ids.insert(id);
        }
        let key = std::fs::canonicalize(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .to_ascii_lowercase();
        self.paths.insert(key)
    }
}

fn modified_secs(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 解析 Ollama manifests 目录，构建 `sha256-<hex>` -> 模型名称列表（如 `["qwen2.5:14b"]`）。
/// 返回 `(是否找到 manifests 目录, blob_filename -> Vec<model_tag>)`。
fn parse_ollama_manifests(ollama_root: &Path) -> (bool, HashMap<String, Vec<String>>) {
    let manifests_dir = ollama_root.join("manifests");
    if !manifests_dir.is_dir() {
        return (false, HashMap::new());
    }
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for e in jwalk::WalkDir::new(&manifests_dir)
        .skip_hidden(false)
        .into_iter()
        .flatten()
    {
        if !e.file_type().is_file() {
            continue;
        }
        let p = e.path();
        let Ok(rel) = p.strip_prefix(&manifests_dir) else {
            continue;
        };
        let comps: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect();
        if comps.len() < 3 {
            continue;
        }
        let tag = &comps[comps.len() - 1];
        let model = &comps[comps.len() - 2];
        let namespace = &comps[comps.len() - 3];
        let registry = if comps.len() >= 4 {
            Some(comps[..comps.len() - 3].join("/"))
        } else {
            None
        };
        let model_label = match registry.as_deref() {
            Some(reg) if !reg.eq_ignore_ascii_case("registry.ollama.ai") => {
                format!("{reg}/{namespace}/{model}:{tag}")
            }
            _ if namespace.eq_ignore_ascii_case("library") => format!("{model}:{tag}"),
            _ => format!("{namespace}/{model}:{tag}"),
        };

        let Ok(bytes) = std::fs::read(&p) else {
            continue;
        };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        let mut digests: Vec<&str> = Vec::new();
        if let Some(d) = val.get("config").and_then(|c| c.get("digest")).and_then(|s| s.as_str()) {
            digests.push(d);
        }
        if let Some(layers) = val.get("layers").and_then(|l| l.as_array()) {
            for layer in layers {
                if let Some(d) = layer.get("digest").and_then(|s| s.as_str()) {
                    digests.push(d);
                }
            }
        }
        for digest in digests {
            let blob_name = digest.replace(':', "-").to_ascii_lowercase();
            let list = map.entry(blob_name).or_default();
            if !list.contains(&model_label) {
                list.push(model_label.clone());
            }
        }
    }
    (true, map)
}

/// 从路径中提取 HuggingFace `models--<org>--<repo>` 或 ModelScope 仓库名，用于分片折叠聚合。
fn extract_model_group(path: &Path, source: &str) -> Option<String> {
    if source == "HuggingFace" {
        for comp in path.components() {
            let s = comp.as_os_str().to_string_lossy();
            if let Some(rest) = s.strip_prefix("models--") {
                return Some(rest.replacen("--", "/", 1));
            }
        }
    }
    if source == "ModelScope" {
        let comps: Vec<String> = path
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect();
        if let Some(idx) = comps.iter().position(|c| c.eq_ignore_ascii_case("hub")) {
            if comps.len() >= idx + 4 {
                return Some(format!("{}/{}", comps[idx + 1], comps[idx + 2]));
            }
        }
    }
    None
}

/// 为 HuggingFace 缓存构建 `blob_file_name -> logical_file_name` 映射（从 snapshots 里的符号链接反查）。
fn build_hf_symlink_map(root: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for e in jwalk::WalkDir::new(root)
        .skip_hidden(false)
        .into_iter()
        .flatten()
    {
        if !e.file_type().is_symlink() {
            continue;
        }
        let p = e.path();
        let Some(logical_name) = p.file_name().map(|n| n.to_string_lossy().to_string()) else {
            continue;
        };
        if let Ok(target) = std::fs::read_link(&p) {
            if let Some(blob_name) = target.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()) {
                map.entry(blob_name).or_insert(logical_name);
            }
        }
    }
    map
}

/// 从 LM Studio 的 settings.json 中读取自定义的 `downloadsFolder`（若存在且有效）。
fn read_lmstudio_downloads_folder(settings_path: &Path) -> Option<PathBuf> {
    let bytes = std::fs::read(settings_path).ok()?;
    let val: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let folder = val.get("downloadsFolder")?.as_str()?.trim();
    if folder.is_empty() {
        return None;
    }
    Some(PathBuf::from(folder))
}

fn collect_models_in_dir(
    root: &Path,
    source: &str,
    min_size: u64,
    dedup: &mut DedupSet,
    out: &mut Vec<ModelEntry>,
) {
    if !root.exists() {
        return;
    }
    let (has_ollama_manifests, ollama_map) = if source == "Ollama" {
        parse_ollama_manifests(root)
    } else {
        (false, HashMap::new())
    };
    let hf_symlink_map = if source == "HuggingFace" {
        build_hf_symlink_map(root)
    } else {
        HashMap::new()
    };

    // 将非 blobs 目录排在 blobs 之前处理，使硬链接模式下优先保留人类可读文件名（snapshots/）而非 sha256 哈希名。
    let mut non_blob_files: Vec<(PathBuf, u64, u64, bool)> = Vec::new();
    let mut blob_files: Vec<(PathBuf, u64, u64, bool)> = Vec::new();

    for e in jwalk::WalkDir::new(root)
        .skip_hidden(false)
        .into_iter()
        .flatten()
    {
        let ft = e.file_type();
        if ft.is_symlink() || !ft.is_file() {
            continue;
        }
        let Ok(meta) = e.metadata() else { continue };
        let size = meta.len();
        if size < min_size {
            continue;
        }
        let p = e.path();
        let in_blobs = p
            .components()
            .any(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case("blobs"));
        let modified = modified_secs(&meta);
        if in_blobs {
            blob_files.push((p, size, modified, true));
        } else {
            non_blob_files.push((p, size, modified, false));
        }
    }

    for (p, size, modified, in_blobs) in non_blob_files.into_iter().chain(blob_files) {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let nl = name.to_ascii_lowercase();
        let is_ollama_blob =
            source == "Ollama" && in_blobs && nl.starts_with("sha256-") && !nl.contains("-partial");
        let hf_logical_name = if source == "HuggingFace" {
            hf_symlink_map.get(&nl).cloned()
        } else {
            None
        };
        let is_hf_mapped_blob = hf_logical_name
            .as_deref()
            .map(|n| is_model_file(&n.to_ascii_lowercase()))
            .unwrap_or(false);

        if !is_model_file(&nl) && !is_ollama_blob && !is_hf_mapped_blob {
            continue;
        }
        if !dedup.insert(&p) {
            continue;
        }

        let mut display_name = hf_logical_name;
        let mut cli_hint = None;
        let mut is_orphan = false;
        let group = extract_model_group(&p, source);

        if is_ollama_blob {
            if let Some(models) = ollama_map.get(&nl) {
                display_name = Some(models.join(", "));
                if let Some(first) = models.first() {
                    cli_hint = Some(format!("ollama rm {first}"));
                }
            } else if has_ollama_manifests {
                is_orphan = true;
                display_name = Some("未关联模型清单的孤儿权重".to_string());
            }
        }

        out.push(ModelEntry {
            source: source.to_string(),
            name,
            display_name,
            group,
            path: p.to_string_lossy().to_string(),
            size,
            modified,
            cli_hint,
            is_orphan,
        });
    }
}

fn env_non_empty(key: &str) -> Option<PathBuf> {
    let v = std::env::var(key).ok()?;
    let t = v.trim();
    if t.is_empty() {
        return None;
    }
    let p = PathBuf::from(t);
    if p.is_absolute() { Some(p) } else { None }
}

/// 组装全部待扫描的模型目录（环境变量 + 官方配置 + 常见工具目录 + 用户自定义目录），按规范化路径去重。
fn discover_model_dirs(custom_dirs: &[String]) -> Vec<ScannedModelDir> {
    let profile = env_non_empty("USERPROFILE");
    let local = env_non_empty("LOCALAPPDATA");
    let appdata = env_non_empty("APPDATA");

    let mut raw: Vec<(&str, PathBuf, bool)> = Vec::new();

    // 1. 环境变量优先
    if let Some(p) = env_non_empty("OLLAMA_MODELS") {
        raw.push(("Ollama", p, false));
    }
    if let Some(p) = env_non_empty("HUGGINGFACE_HUB_CACHE") {
        raw.push(("HuggingFace", p, false));
    }
    if let Some(p) = env_non_empty("HF_HOME") {
        let hub = p.join("hub");
        raw.push(("HuggingFace", if hub.exists() { hub } else { p }, false));
    }
    if let Some(p) = env_non_empty("MODELSCOPE_CACHE") {
        raw.push(("ModelScope", p, false));
    }
    if let Some(p) = env_non_empty("LM_STUDIO_MODELS") {
        raw.push(("LM Studio", p, false));
    }

    // 2. LM Studio 官方配置中的 downloadsFolder
    if let Some(base) = &profile {
        if let Some(folder) = read_lmstudio_downloads_folder(&base.join(".lmstudio").join("settings.json")) {
            raw.push(("LM Studio", folder, false));
        }
    }
    if let Some(ad) = &appdata {
        if let Some(folder) = read_lmstudio_downloads_folder(&ad.join("LM Studio").join("settings.json")) {
            raw.push(("LM Studio", folder, false));
        }
    }

    // 3. 常见工具默认目录（仅当对应环境变量非空且为绝对路径时拼接）
    if let Some(base) = &profile {
        raw.extend([
            ("LM Studio", base.join(".lmstudio").join("models"), false),
            ("LM Studio", base.join(".cache").join("lm-studio").join("models"), false),
            ("Ollama", base.join(".ollama").join("models"), false),
            ("HuggingFace", base.join(".cache").join("huggingface"), false),
            ("ModelScope", base.join(".cache").join("modelscope"), false),
            ("GPT4All", base.join(".cache").join("gpt4all"), false),
            ("Jan", base.join("jan").join("models"), false),
            ("ComfyUI", base.join("ComfyUI").join("models"), false),
        ]);
    }
    if let Some(loc) = &local {
        raw.push(("GPT4All", loc.join("nomic.ai").join("GPT4All"), false));
    }
    if let Some(ad) = &appdata {
        raw.extend([
            ("Jan", ad.join("Jan").join("data").join("models"), false),
            (
                "AnythingLLM",
                ad.join("anythingllm-desktop").join("storage").join("models"),
                false,
            ),
            ("Cherry Studio", ad.join("CherryStudio").join("models"), false),
        ]);
    }

    // 4. 用户自定义目录
    for c in custom_dirs {
        let t = c.trim().trim_matches('"');
        if !t.is_empty() {
            raw.push(("自定义", PathBuf::from(t), true));
        }
    }

    let mut seen: HashSet<String> = HashSet::new();
    let mut dirs: Vec<ScannedModelDir> = Vec::new();
    for (source, path, is_custom) in raw {
        if !path.is_absolute() {
            continue;
        }
        let key = normalize_dir_key(&path);
        if !seen.insert(key) {
            continue;
        }
        let exists = path.is_dir();
        dirs.push(ScannedModelDir {
            source: source.to_string(),
            path: path.to_string_lossy().to_string(),
            exists,
            is_custom,
        });
    }
    dirs
}

/// 盘点本地大模型文件。只扫已发现与自定义模型目录，只读，不删除。
pub fn scan_models(custom_dirs: &[String]) -> ModelScan {
    let scanned_dirs = discover_model_dirs(custom_dirs);
    let mut out: Vec<ModelEntry> = Vec::new();
    let mut dedup = DedupSet::new();
    for d in &scanned_dirs {
        if d.exists {
            collect_models_in_dir(Path::new(&d.path), &d.source, MIN_SIZE, &mut dedup, &mut out);
        }
    }
    out.sort_by(|a, b| b.size.cmp(&a.size));
    let total_size = out.iter().map(|e| e.size).sum();
    ModelScan {
        entries: out,
        total_size,
        scanned_dirs,
    }
}

fn custom_dirs_file(app: &tauri::AppHandle) -> Option<PathBuf> {
    Some(app.path().app_data_dir().ok()?.join("model-custom-dirs.json"))
}

pub fn load_custom_dirs(app: &tauri::AppHandle) -> Vec<String> {
    let Some(file) = custom_dirs_file(app) else {
        return Vec::new();
    };
    std::fs::read(&file)
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<String>>(&b).ok())
        .unwrap_or_default()
}

fn save_custom_dirs(app: &tauri::AppHandle, dirs: &[String]) -> Result<(), String> {
    let file = custom_dirs_file(app).ok_or_else(|| "无法定位应用数据目录".to_string())?;
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建数据目录失败：{e}"))?;
    }
    let json = serde_json::to_vec_pretty(dirs).map_err(|e| format!("序列化配置失败：{e}"))?;
    std::fs::write(&file, json).map_err(|e| format!("保存配置失败：{e}"))
}

pub fn add_custom_dir(app: &tauri::AppHandle, raw_path: &str) -> Result<Vec<String>, String> {
    let trimmed = raw_path.trim().trim_matches('"');
    if trimmed.is_empty() {
        return Err("请输入文件夹路径".to_string());
    }
    let p = PathBuf::from(trimmed);
    if !p.is_absolute() {
        return Err("请输入完整路径（例如 D:\\Models）".to_string());
    }
    if !p.is_dir() {
        return Err(format!("文件夹不存在或无法访问：{}", trimmed));
    }
    let key = normalize_dir_key(&p);
    let mut dirs = load_custom_dirs(app);
    if !dirs.iter().any(|d| normalize_dir_key(Path::new(d)) == key) {
        dirs.push(p.to_string_lossy().to_string());
        save_custom_dirs(app, &dirs)?;
    }
    Ok(dirs)
}

pub fn remove_custom_dir(app: &tauri::AppHandle, raw_path: &str) -> Result<Vec<String>, String> {
    let key = normalize_dir_key(Path::new(raw_path.trim().trim_matches('"')));
    let mut dirs = load_custom_dirs(app);
    dirs.retain(|d| normalize_dir_key(Path::new(d)) != key);
    save_custom_dirs(app, &dirs)?;
    Ok(dirs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ollama_manifest_maps_blob_and_marks_orphan() {
        let base = std::env::temp_dir().join(format!("diskbutler-ollama-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let manifest_path = base
            .join("manifests")
            .join("registry.ollama.ai")
            .join("library")
            .join("qwen2.5")
            .join("14b");
        let blobs_dir = base.join("blobs");
        std::fs::create_dir_all(manifest_path.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&blobs_dir).unwrap();

        let manifest_json = r#"{"config":{"digest":"sha256:cfg1"},"layers":[{"digest":"sha256:aaaa1111"}]}"#;
        std::fs::write(&manifest_path, manifest_json).unwrap();
        std::fs::write(blobs_dir.join("sha256-aaaa1111"), vec![0u8; 64]).unwrap();
        std::fs::write(blobs_dir.join("sha256-orphan99"), vec![0u8; 64]).unwrap();

        let mut dedup = DedupSet::new();
        let mut out = Vec::new();
        collect_models_in_dir(&base, "Ollama", 10, &mut dedup, &mut out);
        assert_eq!(out.len(), 2);

        let mapped = out.iter().find(|e| e.name == "sha256-aaaa1111").unwrap();
        assert_eq!(mapped.display_name.as_deref(), Some("qwen2.5:14b"));
        assert_eq!(mapped.cli_hint.as_deref(), Some("ollama rm qwen2.5:14b"));
        assert!(!mapped.is_orphan);

        let orphan = out.iter().find(|e| e.name == "sha256-orphan99").unwrap();
        assert!(orphan.is_orphan);
        assert!(orphan.cli_hint.is_none());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn hardlink_dedup_prevents_double_counting_and_keeps_snapshot_name() {
        let base = std::env::temp_dir().join(format!("diskbutler-hf-dedup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let model_root = base.join("hub").join("models--Qwen--Qwen2.5-7B");
        let blobs = model_root.join("blobs");
        let snap = model_root.join("snapshots").join("rev1");
        std::fs::create_dir_all(&blobs).unwrap();
        std::fs::create_dir_all(&snap).unwrap();

        let blob_file = blobs.join("deadbeef");
        std::fs::write(&blob_file, vec![1u8; 128]).unwrap();
        let snap_file = snap.join("model-00001-of-00004.safetensors");
        std::fs::hard_link(&blob_file, &snap_file).unwrap();

        let mut dedup = DedupSet::new();
        let mut out = Vec::new();
        collect_models_in_dir(&base, "HuggingFace", 10, &mut dedup, &mut out);
        assert_eq!(out.len(), 1, "硬链接指向同一文件不应重复计数");
        assert_eq!(out[0].name, "model-00001-of-00004.safetensors");
        assert_eq!(out[0].group.as_deref(), Some("Qwen/Qwen2.5-7B"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn lmstudio_settings_folder_is_parsed() {
        let path = std::env::temp_dir().join(format!("diskbutler-lms-{}.json", std::process::id()));
        std::fs::write(&path, r#"{"downloadsFolder":"D:\\AI\\LMStudioModels"}"#).unwrap();
        assert_eq!(
            read_lmstudio_downloads_folder(&path),
            Some(PathBuf::from(r"D:\AI\LMStudioModels"))
        );
        let _ = std::fs::remove_file(&path);
    }
}
