//! 软件残留与数据盘点（高级功能 · 只列事实，由用户勾选清理）。
//! Tab A 工具残留：固定 8 项目录清单（opencode / codex / puppeteer 等），只返回实际存在的目录；
//! Tab B AppData 盘点：Local / Roaming 顶层 ≥10 MB 的软件目录，按软件别名分组，分类为
//! in_use（注册表安装清单有关键词命中）/ residue（未找到安装记录）/ locked（聊天、系统红线，不提供删除）。
//! 信任边界：清理只接受前端传来的 id（`tool:<catalog_id>` / `appdata:<Local|Roaming>:<单段目录名>`），
//! 后端从固定清单与安全规则自行重解析路径并全部校验通过后才开始删除，绝不接受前端传路径。

use rayon::prelude::*;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// AppData 盘点只收录 ≥ 10 MB 的顶层目录（另加：整根空壳根，见下）。
const MIN_APPDATA_BYTES: u64 = 10 * 1024 * 1024;

/// 整根空壳根（0 文件）的年龄门槛：最后修改满 7 天才收录（docs/42 评估结论）。
const EMPTY_ROOT_MIN_AGE_SECS: u64 = 7 * 24 * 60 * 60;

/// 校验失败统一提示（任一 id 非法或已不存在 → 整体拒绝、不删任何东西）。
const RESCAN_MSG: &str = "所选项目已不存在或已变化，请重新扫描";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResidueItem {
    pub id: String,
    pub group: String,
    pub name: String,
    pub tool: String,
    pub path: String,
    pub display_path: String,
    pub size_bytes: u64,
    pub last_write: u64,
    pub risk: String,
    pub description: String,
    pub impact: String,
    pub warn: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResidueScan {
    pub items: Vec<ToolResidueItem>,
    pub total_count: usize,
    pub total_size: u64,
    pub cache_count: usize,
    pub cache_size: u64,
    pub data_count: usize,
    pub data_size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppDataDirInfo {
    pub root: String,
    pub name: String,
    /// 绝对路径（前端「打开位置」用）
    pub path: String,
    pub rel_path: String,
    pub size_bytes: u64,
    pub file_count: u64,
    pub last_write: u64,
    pub software_key: String,
    pub software: String,
    pub category: String,
    pub locked_reason: String,
    pub install_record: String,
    /// "normal"（≥10MB 常规目录）或 "empty"（整根空壳：0 文件、满 ≥7 天、过保护名单/属性检查）
    pub root_state: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppDataInventory {
    pub dirs: Vec<AppDataDirInfo>,
    pub total_count: usize,
    pub total_size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResidueCleanReport {
    pub removed: usize,
    pub freed: u64,
    pub skipped: usize,
    pub errors: Vec<String>,
}

// ---------- 固定工具残留目录清单 ----------

struct ToolSpec {
    id: &'static str,
    group: &'static str,
    name: &'static str,
    tool: &'static str,
    /// 相对 `%USERPROFILE%` 的路径（也用于清理时按 catalog 重算绝对路径）
    rel_path: &'static str,
    display_path: &'static str,
    risk: &'static str,
    description: &'static str,
    impact: &'static str,
    warn: &'static str,
}

const TOOL_CATALOG: [ToolSpec; 8] = [
    ToolSpec {
        id: "cache-opencode",
        group: "cache",
        name: "opencode 缓存",
        tool: "opencode",
        rel_path: ".cache\\opencode",
        display_path: ".cache\\opencode",
        risk: "skills",
        description: "运行时缓存：bin / npm / packages / skills。删了下次运行 opencode 时会按需重新下载。",
        impact: "下次运行 opencode 时会按需重新下载",
        warn: "其中 skills 可能是你自己写的技能，不一定是缓存 —— 删前请点开目录确认；建议只清理可再下载的缓存部分。",
    },
    ToolSpec {
        id: "cache-codex-runtimes",
        group: "cache",
        name: "codex 运行时缓存",
        tool: "codex",
        rel_path: ".cache\\codex-runtimes",
        display_path: ".cache\\codex-runtimes",
        risk: "",
        description: "Codex 下载的运行时缓存。删了下次运行 Codex 相关工具时会按需重新下载。",
        impact: "下次运行 Codex 相关工具时会按需重新下载",
        warn: "",
    },
    ToolSpec {
        id: "cache-puppeteer",
        group: "cache",
        name: "Puppeteer 浏览器内核",
        tool: "puppeteer",
        rel_path: ".cache\\puppeteer",
        display_path: ".cache\\puppeteer",
        risk: "",
        description: "Puppeteer 自带的 Chromium / headless 内核。删了下次用到自动化任务时会重新下载数百 MB。",
        impact: "下次用到自动化任务时会重新下载数百 MB",
        warn: "",
    },
    ToolSpec {
        id: "cache-chrome-devtools-mcp",
        group: "cache",
        name: "chrome-devtools-mcp 数据",
        tool: "chrome-devtools-mcp",
        rel_path: ".cache\\chrome-devtools-mcp",
        display_path: ".cache\\chrome-devtools-mcp",
        risk: "profile",
        description: "名字像缓存，实际是浏览器 profile（chrome-profile）。",
        impact: "需要重新登录（登录态 / Cookie 会丢）",
        warn: "里面可能有登录态 / Cookie —— 删了要重新登录；确认不需要再用这个工具再勾。",
    },
    ToolSpec {
        id: "data-opencode",
        group: "data",
        name: "opencode 数据（任务 / 历史）",
        tool: "opencode",
        rel_path: ".local\\share\\opencode",
        display_path: ".local\\share\\opencode",
        risk: "history",
        description: "含会话记录 / 任务快照 / 日志 / 仓库缓存（storage、snapshot、log、repos、tool-output）。",
        impact: "历史任务 / 会话找不回",
        warn: "删了原历史任务 / 会话就找不回来了 —— 确认不再用 opencode 再勾；拿不准先别删。",
    },
    ToolSpec {
        id: "data-codex-home",
        group: "data",
        name: "Codex 配置与历史",
        tool: "codex",
        rel_path: ".codex",
        display_path: ".codex",
        risk: "history",
        description: "含归档会话（archived_sessions）、配置、临时文件（.tmp）等。",
        impact: "历史会话找不回，配置需重新设置",
        warn: "删了历史会话找不回；里面还有配置，重装后要重新登录/配置。",
    },
    ToolSpec {
        id: "data-openai-codex-local",
        group: "data",
        name: "Codex 应用数据",
        tool: "codex",
        rel_path: "AppData\\Local\\OpenAI\\Codex",
        display_path: "AppData\\Local\\OpenAI\\Codex",
        risk: "",
        description: "Codex 的本地应用数据，可能含任务与配置。",
        impact: "可能丢失任务记录与配置",
        warn: "不确定里面是什么就先点开看看；可能含任务记录/配置文件。",
    },
    ToolSpec {
        id: "data-opencode-desktop",
        group: "data",
        name: "opencode 桌面端数据",
        tool: "opencode",
        rel_path: "AppData\\Roaming\\ai.opencode.desktop",
        display_path: "AppData\\Roaming\\ai.opencode.desktop",
        risk: "",
        description: "桌面端应用数据，可能含任务 / 登录态。",
        impact: "可能丢失任务记录 / 登录态",
        warn: "",
    },
];

// ---------- 目录遍历（大小 + 最新文件修改时间） ----------

fn mtime_secs(md: &std::fs::Metadata) -> Option<u64> {
    md.modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

fn dir_mtime_secs(dir: &Path) -> u64 {
    std::fs::metadata(dir)
        .ok()
        .and_then(|m| mtime_secs(&m))
        .unwrap_or(0)
}

/// 符号链接或 Windows 重解析点（含联接点/junction）——一律不进入、不删除。
fn is_reparse_or_symlink(md: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if (md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    md.file_type().is_symlink()
}

/// 递归统计目录：返回 (文件总字节数, 目录内最新文件 mtime Unix 秒；无文件则回退目录 mtime, 文件数, 是否完整读完)。
/// 跳过符号链接/联接点；读不到的分支会跳过并把「完整」置 false（空壳判定据此宁漏报不误报）。
fn walk_stats(root: &Path) -> (u64, u64, u64, bool) {
    let mut size = 0u64;
    let mut last = 0u64;
    let mut files = 0u64;
    let mut complete = true;
    let mut stack: Vec<PathBuf> = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            complete = false;
            continue;
        };
        for e in read {
            let Ok(e) = e else {
                complete = false;
                continue;
            };
            let Ok(ft) = e.file_type() else {
                complete = false;
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                match e.metadata() {
                    Ok(md) if !is_reparse_or_symlink(&md) => stack.push(e.path()),
                    Ok(_) => {}
                    Err(_) => complete = false,
                }
            } else if ft.is_file() {
                match e.metadata() {
                    Ok(md) => {
                        if is_reparse_or_symlink(&md) {
                            continue;
                        }
                        size = size.saturating_add(md.len());
                        files = files.saturating_add(1);
                        if let Some(t) = mtime_secs(&md) {
                            if t > last {
                                last = t;
                            }
                        }
                    }
                    Err(_) => complete = false,
                }
            }
        }
    }
    if last == 0 {
        last = dir_mtime_secs(root);
    }
    (size, last, files, complete)
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ---------- Tab A 工具残留 ----------

fn empty_tool_scan() -> ToolResidueScan {
    ToolResidueScan {
        items: Vec::new(),
        total_count: 0,
        total_size: 0,
        cache_count: 0,
        cache_size: 0,
        data_count: 0,
        data_size: 0,
    }
}

fn scan_tool_residue_in(profile: &Path) -> ToolResidueScan {
    let mut items: Vec<ToolResidueItem> = Vec::new();
    for spec in TOOL_CATALOG.iter() {
        let path = profile.join(spec.rel_path);
        let Ok(md) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !md.is_dir() || md.file_type().is_symlink() {
            continue;
        }
        let (size_bytes, last_write, _file_count, _) = walk_stats(&path);
        items.push(ToolResidueItem {
            id: spec.id.to_string(),
            group: spec.group.to_string(),
            name: spec.name.to_string(),
            tool: spec.tool.to_string(),
            path: path.to_string_lossy().to_string(),
            display_path: spec.display_path.to_string(),
            size_bytes,
            last_write,
            risk: spec.risk.to_string(),
            description: spec.description.to_string(),
            impact: spec.impact.to_string(),
            warn: spec.warn.to_string(),
        });
    }
    let sum = |pred: &dyn Fn(&ToolResidueItem) -> bool| -> (usize, u64) {
        items.iter().filter(|i| pred(i)).fold((0usize, 0u64), |(c, s), i| {
            (c + 1, s.saturating_add(i.size_bytes))
        })
    };
    let (cache_count, cache_size) = sum(&|i| i.group == "cache");
    let (data_count, data_size) = sum(&|i| i.group == "data");
    let total_size = cache_size.saturating_add(data_size);
    ToolResidueScan {
        total_count: items.len(),
        items,
        total_size,
        cache_count,
        cache_size,
        data_count,
        data_size,
    }
}

/// 只读扫描固定清单内的工具缓存 / 数据目录（只返回存在的目录）。
pub fn scan_tool_residue() -> ToolResidueScan {
    let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from) else {
        return empty_tool_scan();
    };
    scan_tool_residue_in(&profile)
}

// ---------- Tab B AppData 盘点 ----------

/// AppData 顶层排除的系统 / 非软件目录（大小写不敏感）。
fn is_excluded_appdata_name(name: &str) -> bool {
    let low = name.to_lowercase();
    matches!(
        low.as_str(),
        "temp"
            | "programs"
            | "packages"
            | "crashdumps"
            | "package cache"
            | "downloaded installations"
            | "comms"
            | "connecteddevicesplatform"
    )
}

/// 不提供删除的锁定目录：聊天/个人数据（chat）与系统/厂商共用（system）。
fn locked_reason_for(name: &str) -> Option<&'static str> {
    let low = name.to_lowercase();
    if low.starts_with("dingtalk") || matches!(low.as_str(), "tencent" | "qq" | "qqex" | "wxwork") {
        return Some("chat");
    }
    if low.starts_with("microsoft") {
        return Some("system");
    }
    None
}

// ---------- 整根空壳根（候选20 · 并入 AppData 盘点） ----------

/// 整根空壳根的保护名单（不收录、不提供删除）：程序更新器占位、Playwright 内核占位、系统/开发工具占位等
/// （docs/42 评估结论；本机实测空壳 Top 全是这些「故意的空目录」）。
fn is_protected_empty_root(name: &str) -> bool {
    let low = name.to_lowercase();
    low.ends_with("updater")
        || low.starts_with("ms-playwright")
        || matches!(
            low.as_str(),
            "virtualstore"
                | "deployment"
                | "apps"
                | "upgrade"
                | "symbols"
                | "refsrcsymbols"
                | "symbolsourcesymbols"
                | "crashpad"
        )
}

/// 含 只读 / 隐藏 / 系统 / 不参与索引 属性的目录：按评估结论不进空壳根。
#[cfg(windows)]
fn has_protected_dir_attrs(md: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
    const FILE_ATTRIBUTE_NOT_CONTENT_INDEXED: u32 = 0x2000;
    (md.file_attributes()
        & (FILE_ATTRIBUTE_READONLY
            | FILE_ATTRIBUTE_HIDDEN
            | FILE_ATTRIBUTE_SYSTEM
            | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED))
        != 0
}

#[cfg(not(windows))]
fn has_protected_dir_attrs(_md: &std::fs::Metadata) -> bool {
    false
}

/// 整根空壳根收录判定：0 文件且完整读完 + 不在保护名单 + 无受保护属性 + 最后修改满 ≥7 天。
/// `complete=false`（有子目录读不到）时宁漏报不误报，不算空壳。
fn empty_root_eligible(
    name: &str,
    path: &Path,
    file_count: u64,
    complete: bool,
    last_write: u64,
    now: u64,
) -> bool {
    if !complete || file_count != 0 || last_write == 0 || is_protected_empty_root(name) {
        return false;
    }
    if now.saturating_sub(last_write) < EMPTY_ROOT_MIN_AGE_SECS {
        return false;
    }
    let Ok(md) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !md.is_dir() || is_reparse_or_symlink(&md) || has_protected_dir_attrs(&md) {
        return false;
    }
    true
}

/// 常见软件别名表：目录名 → (software_key, 显示名)；未命中时 key=目录名小写去符号、显示名=原目录名。
fn software_alias(dir_name: &str) -> (String, String) {
    let low = dir_name.to_lowercase();
    let hit: Option<(&'static str, &'static str)> = if low == "qodercn"
        || low == "qoder"
        || low.starts_with("com.qoder")
        || low.starts_with("qoderwork")
    {
        Some(("qoder", "Qoder 系列"))
    } else if low.starts_with("dingtalk") {
        Some(("dingtalk", "钉钉"))
    } else if low == "tencent" || low.starts_with("tencent") || low == "qq" || low == "qqex" {
        Some(("tencent", "腾讯系（微信 / QQ）"))
    } else if low.starts_with("microsoft") {
        Some(("microsoft", "Microsoft（系统与 Office）"))
    } else if low.starts_with("jianying") {
        Some(("jianyingpro", "剪映（JianyingPro）"))
    } else if low.starts_with("jetbrains") {
        Some(("jetbrains", "JetBrains"))
    } else if low.starts_with("openai") {
        Some(("openai", "OpenAI（Codex）"))
    } else if low.contains("opencode") {
        Some(("opencode", "opencode 桌面端"))
    } else if low == "electron" {
        Some(("electron", "Electron（开发缓存）"))
    } else if low.contains("synology") {
        Some(("synologydrive", "SynologyDrive"))
    } else if low.starts_with("quark") {
        Some(("quark", "夸克"))
    } else if low.starts_with("qianwen") {
        Some(("qianwenime", "通义千问输入法"))
    } else if low.starts_with("baomihua") {
        Some(("baomihua", "暴喵花"))
    } else if low.starts_with("netease") {
        Some(("netease", "网易"))
    } else if low.starts_with("google") {
        Some(("google", "Google"))
    } else if low.starts_with("sogou") {
        Some(("sogou", "搜狗"))
    } else {
        None
    };
    match hit {
        Some((k, s)) => (k.to_string(), s.to_string()),
        None => {
            let key: String = low.chars().filter(|c| c.is_alphanumeric()).collect();
            let key = if key.is_empty() { low } else { key };
            (key, dir_name.to_string())
        }
    }
}

// ---------- 注册表已安装清单（只读，保守匹配） ----------

fn read_installed_records() -> Vec<(String, String)> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;
    const KEYS: [(winreg::HKEY, &str); 3] = [
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_CURRENT_USER,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
    ];
    let mut out: Vec<(String, String)> = Vec::new();
    for (hive, path) in KEYS {
        let Ok(root) = RegKey::predef(hive).open_subkey(path) else {
            continue;
        };
        for sub in root.enum_keys().flatten() {
            let Ok(k) = root.open_subkey(&sub) else {
                continue;
            };
            let name: String = k.get_value("DisplayName").unwrap_or_default();
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            let publisher: String = k.get_value("Publisher").unwrap_or_default();
            out.push((name.to_lowercase(), publisher.trim().to_lowercase()));
        }
    }
    out
}

/// 按软件 key 生成已安装清单匹配关键词；未知软件退化为按目录名匹配。
fn install_keywords(software_key: &str, dir_name: &str) -> Vec<String> {
    let kws: &[&str] = match software_key {
        "qoder" => &["qoder", "通义灵码", "lingma"],
        "dingtalk" => &["dingtalk", "钉钉"],
        "tencent" => &["tencent", "腾讯", "微信", "wechat", "qq"],
        "microsoft" => &["microsoft"],
        "jianyingpro" => &["jianying", "剪映"],
        "jetbrains" => &["jetbrains"],
        "openai" => &["openai", "codex"],
        "opencode" => &["opencode"],
        "electron" => &["electron"],
        "synologydrive" => &["synology", "群晖"],
        "quark" => &["quark", "夸克"],
        "qianwenime" => &["qianwen", "千问"],
        "baomihua" => &["baomihua", "暴喵花"],
        "netease" => &["netease", "网易"],
        "google" => &["google"],
        "sogou" => &["sogou", "搜狗"],
        _ => return vec![dir_name.to_lowercase()],
    };
    kws.iter().map(|s| s.to_string()).collect()
}

/// 已安装清单中是否有条目（DisplayName / Publisher）命中关键词。
fn matches_installed(
    software_key: &str,
    dir_name: &str,
    records: &[(String, String)],
) -> bool {
    let kws = install_keywords(software_key, dir_name);
    for (name, publisher) in records {
        for kw in &kws {
            if !kw.is_empty() && (name.contains(kw.as_str()) || publisher.contains(kw.as_str())) {
                return true;
            }
        }
    }
    false
}

fn scan_appdata_with(
    roots: &[(&'static str, PathBuf)],
    min_bytes: u64,
    records: &[(String, String)],
) -> AppDataInventory {
    scan_appdata_with_now(roots, min_bytes, records, now_secs())
}

fn scan_appdata_with_now(
    roots: &[(&'static str, PathBuf)],
    min_bytes: u64,
    records: &[(String, String)],
    now: u64,
) -> AppDataInventory {
    let mut candidates: Vec<(&'static str, String, PathBuf)> = Vec::new();
    for (label, root) in roots.iter() {
        let label: &'static str = *label;
        let Ok(read) = std::fs::read_dir(root) else {
            continue;
        };
        for e in read.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            // 只看顶层直接子目录，跳过符号链接/联接点
            if !ft.is_dir() || ft.is_symlink() {
                continue;
            }
            let Ok(md) = e.metadata() else { continue };
            if is_reparse_or_symlink(&md) {
                continue;
            }
            let name = e.file_name().to_string_lossy().to_string();
            if is_excluded_appdata_name(&name) || !is_safe_appdata_name(&name) {
                continue;
            }
            candidates.push((label, name, e.path()));
        }
    }

    let mut dirs: Vec<AppDataDirInfo> = candidates
        .into_par_iter()
        .filter_map(|(label, name, path)| {
            let (size_bytes, last_write, file_count, complete) = walk_stats(&path);
            let empty = empty_root_eligible(&name, &path, file_count, complete, last_write, now);
            if !empty && size_bytes < min_bytes {
                return None;
            }
            let root_state = if empty { "empty" } else { "normal" }.to_string();
            let (software_key, software) = software_alias(&name);
            let found = matches_installed(&software_key, &name, records);
            let install_record = if found { "found" } else { "not_found" }.to_string();
            let (category, locked_reason) = match locked_reason_for(&name) {
                Some(r) => ("locked".to_string(), r.to_string()),
                None if found => ("in_use".to_string(), String::new()),
                None => ("residue".to_string(), String::new()),
            };
            Some(AppDataDirInfo {
                root: label.to_string(),
                rel_path: format!("{}\\{}", label, name),
                path: path.to_string_lossy().to_string(),
                name,
                size_bytes,
                file_count,
                last_write,
                software_key,
                software,
                category,
                locked_reason,
                install_record,
                root_state,
            })
        })
        .collect();

    dirs.sort_by(|a, b| {
        b.size_bytes
            .cmp(&a.size_bytes)
            .then_with(|| a.rel_path.cmp(&b.rel_path))
    });
    let total_size = dirs
        .iter()
        .fold(0u64, |acc, d| acc.saturating_add(d.size_bytes));
    AppDataInventory {
        total_count: dirs.len(),
        total_size,
        dirs,
    }
}

/// 只读盘点 Local / Roaming 顶层 ≥10 MB 的软件目录（按占用降序；只列事实，不判断已卸载）。
pub fn scan_appdata_inventory() -> AppDataInventory {
    let mut roots: Vec<(&'static str, PathBuf)> = Vec::new();
    if let Some(p) = std::env::var_os("LOCALAPPDATA") {
        roots.push(("Local", PathBuf::from(p)));
    }
    if let Some(p) = std::env::var_os("APPDATA") {
        roots.push(("Roaming", PathBuf::from(p)));
    }
    let records = read_installed_records();
    scan_appdata_with(&roots, MIN_APPDATA_BYTES, &records)
}

// ---------- 统一清理（id 白名单重解析） ----------

/// AppData 目录名单段名校验：禁止路径分隔符 / 通配符 / 冒号 / 控制字符 / `..` / 首尾空格。
fn is_safe_appdata_name(name: &str) -> bool {
    !name.is_empty()
        && name == name.trim()
        && name != "."
        && !name.contains("..")
        && !name.ends_with('.')
        && !name.chars().any(|c| {
            matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()
        })
}

#[derive(Clone, Copy, PartialEq)]
enum TargetKind {
    /// 常规工具 / AppData 目录：整目录删除
    RemoveAll,
    /// 整根空壳根：只逐级 remove_dir，绝不删除任何文件
    EmptyRoot,
}

struct ResolvedTarget {
    path: PathBuf,
    display: String,
    kind: TargetKind,
}

fn resolve_tool_id(catalog_id: &str, profile: Option<&Path>) -> Option<(PathBuf, String)> {
    let spec = TOOL_CATALOG.iter().find(|s| s.id == catalog_id)?;
    let profile = profile?;
    let path = profile.join(spec.rel_path);
    let md = std::fs::symlink_metadata(&path).ok()?;
    if !md.is_dir() || is_reparse_or_symlink(&md) {
        return None;
    }
    // 防御性：规范化后必须仍落在用户目录内，且不是用户目录本身（防中间联接点逃逸）
    let canon_profile = profile.canonicalize().ok()?;
    let canon_path = path.canonicalize().ok()?;
    if canon_path == canon_profile || !canon_path.starts_with(&canon_profile) {
        return None;
    }
    Some((path, spec.display_path.to_string()))
}

fn resolve_appdata_id(
    root_label: &str,
    name: &str,
    local: Option<&Path>,
    roaming: Option<&Path>,
) -> Option<(PathBuf, String)> {
    if !is_safe_appdata_name(name) {
        return None;
    }
    if is_excluded_appdata_name(name) || locked_reason_for(name).is_some() {
        return None;
    }
    let root = match root_label {
        "Local" => local?,
        "Roaming" => roaming?,
        _ => return None,
    };
    let path = root.join(name);
    let md = std::fs::symlink_metadata(&path).ok()?;
    if !md.is_dir() || is_reparse_or_symlink(&md) {
        return None;
    }
    // 额外校验：规范化后的父目录必须就是对应根目录（防拼接逃逸）
    let canon_root = root.canonicalize().ok()?;
    let canon_path = path.canonicalize().ok()?;
    if canon_path.parent() != Some(canon_root.as_path()) {
        return None;
    }
    Some((path, format!("{}\\{}", root_label, name)))
}

fn resolve_id(
    id: &str,
    profile: Option<&Path>,
    local: Option<&Path>,
    roaming: Option<&Path>,
) -> Option<(PathBuf, String)> {
    if let Some(rest) = id.strip_prefix("tool:") {
        resolve_tool_id(rest, profile)
    } else if let Some(rest) = id.strip_prefix("appdata:") {
        let (root_label, name) = rest.split_once(':')?;
        resolve_appdata_id(root_label, name, local, roaming)
    } else {
        None
    }
}

/// 空壳根专用删除：自底向上逐个 `remove_dir`，任何文件 / 链接 / 重解析点都会让删除失败。
/// 即使扫描后目录里冒出新内容，也绝不会被误删（天然并发兜底）。
fn remove_empty_tree(dir: &Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let ft = e.file_type()?;
        if ft.is_symlink() {
            return Err(std::io::Error::other("目录内出现链接"));
        }
        if !ft.is_dir() {
            return Err(std::io::Error::other("目录内出现文件"));
        }
        let md = std::fs::symlink_metadata(e.path())?;
        if is_reparse_or_symlink(&md) {
            return Err(std::io::Error::other("目录内出现链接"));
        }
        remove_empty_tree(&e.path())?;
    }
    std::fs::remove_dir(dir)
}

fn clean_items_in(
    ids: &[String],
    profile: Option<&Path>,
    local: Option<&Path>,
    roaming: Option<&Path>,
) -> Result<ResidueCleanReport, String> {
    clean_items_in_now(ids, profile, local, roaming, now_secs())
}

fn clean_items_in_now(
    ids: &[String],
    profile: Option<&Path>,
    local: Option<&Path>,
    roaming: Option<&Path>,
    now: u64,
) -> Result<ResidueCleanReport, String> {
    if ids.is_empty() {
        return Err("没有选中任何项目".to_string());
    }
    // 先去重并全部校验：任一非法/不存在/已变化 → 整体拒绝，不删任何东西
    let mut seen: Vec<&str> = Vec::new();
    let mut targets: Vec<ResolvedTarget> = Vec::new();
    for id in ids {
        if seen.contains(&id.as_str()) {
            continue;
        }
        seen.push(id.as_str());
        let Some((path, display)) = resolve_id(id, profile, local, roaming) else {
            return Err(RESCAN_MSG.to_string());
        };
        let kind = if let Some(rest) = id.strip_prefix("appdata:") {
            let Some((_root_label, name)) = rest.split_once(':') else {
                return Err(RESCAN_MSG.to_string());
            };
            let (size_bytes, last_write, file_count, complete) = walk_stats(&path);
            if file_count == 0 {
                // 空壳根：当场重扫确认仍符合收录条件（0 文件、完整读完、过保护/属性、满 7 天）
                if !empty_root_eligible(name, &path, file_count, complete, last_write, now) {
                    return Err(RESCAN_MSG.to_string());
                }
                TargetKind::EmptyRoot
            } else if size_bytes >= MIN_APPDATA_BYTES {
                TargetKind::RemoveAll
            } else {
                // 既不是 ≥10MB 常规目录、也不是合规空壳根 → 不再符合盘点收录条件
                return Err(RESCAN_MSG.to_string());
            }
        } else {
            TargetKind::RemoveAll
        };
        targets.push(ResolvedTarget { path, display, kind });
    }

    // 逐个删除（不进回收站；被占用/已变化跳过并记人话错误）
    let mut report = ResidueCleanReport {
        removed: 0,
        freed: 0,
        skipped: 0,
        errors: Vec::new(),
    };
    for t in targets {
        match t.kind {
            TargetKind::EmptyRoot => match remove_empty_tree(&t.path) {
                Ok(_) => {
                    report.removed += 1;
                }
                Err(e) => {
                    report.skipped += 1;
                    report
                        .errors
                        .push(format!("{}：已变化或不再为空（已跳过：{}）", t.display, e));
                }
            },
            TargetKind::RemoveAll => {
                let before = walk_stats(&t.path).0;
                match std::fs::remove_dir_all(&t.path) {
                    Ok(_) => {
                        report.removed += 1;
                        report.freed = report.freed.saturating_add(before);
                    }
                    Err(e) => {
                        report.skipped += 1;
                        report
                            .errors
                            .push(format!("{}：删除失败（可能正被占用：{}）", t.display, e));
                    }
                }
            }
        }
    }
    Ok(report)
}

/// 清理所选 id（`tool:<catalog_id>` / `appdata:<Local|Roaming>:<name>`）。
/// 路径一律由后端按固定清单与安全规则重解析；整目录删除，不进回收站。
pub fn clean_items(ids: &[String]) -> Result<ResidueCleanReport, String> {
    let profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
    clean_items_in(
        ids,
        profile.as_deref(),
        local.as_deref(),
        roaming.as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("db-residue-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn safe_appdata_names_reject_traversal_and_bad_chars() {
        assert!(is_safe_appdata_name("QoderCN"));
        assert!(is_safe_appdata_name("com.qoder.app.stable"));
        assert!(is_safe_appdata_name("QoderWork CN"));
        let bad = [
            "", ".", "..", "a..b", " ..", "a/b", "a\\b", "C:x", "a*b", "a?b", "a\"b", "a<b",
            "a>b", "a|b", " lead", "trail ", "tail.", "a\tb", "a\nb", "a\rb",
        ];
        for b in bad {
            assert!(!is_safe_appdata_name(b), "should reject {:?}", b);
        }
    }

    #[test]
    fn locks_chat_and_system_names() {
        assert_eq!(locked_reason_for("DingTalk_133"), Some("chat"));
        assert_eq!(locked_reason_for("dingtalk"), Some("chat"));
        assert_eq!(locked_reason_for("Tencent"), Some("chat"));
        assert_eq!(locked_reason_for("QQ"), Some("chat"));
        assert_eq!(locked_reason_for("QQEX"), Some("chat"));
        assert_eq!(locked_reason_for("WXWork"), Some("chat"));
        assert_eq!(locked_reason_for("Microsoft"), Some("system"));
        assert_eq!(locked_reason_for("QoderCN"), None);
    }

    #[test]
    fn excluded_system_dirs_are_skipped() {
        let names = [
            "Temp",
            "Programs",
            "Packages",
            "CrashDumps",
            "Package Cache",
            "Downloaded Installations",
            "Comms",
            "ConnectedDevicesPlatform",
        ];
        for n in names {
            assert!(is_excluded_appdata_name(n), "should exclude {}", n);
        }
        assert!(!is_excluded_appdata_name("QoderCN"));
    }

    #[test]
    fn software_alias_groups_known_apps() {
        assert_eq!(
            software_alias("QoderCN"),
            ("qoder".to_string(), "Qoder 系列".to_string())
        );
        assert_eq!(software_alias("com.qoder.app.stable").0, "qoder");
        assert_eq!(software_alias("com.qodercn.app.stable").0, "qoder");
        assert_eq!(software_alias("Qoder").0, "qoder");
        assert_eq!(software_alias("QoderWork CN").0, "qoder");
        assert_eq!(
            software_alias("DingTalk_133"),
            ("dingtalk".to_string(), "钉钉".to_string())
        );
        assert_eq!(software_alias("Tencent").0, "tencent");
        assert_eq!(software_alias("QQEX").0, "tencent");
        assert_eq!(software_alias("Microsoft").0, "microsoft");
        assert_eq!(software_alias("JianyingPro").0, "jianyingpro");
        assert_eq!(software_alias("JetBrains").0, "jetbrains");
        assert_eq!(software_alias("OpenAI").0, "openai");
        assert_eq!(software_alias("ai.opencode.desktop").0, "opencode");
        assert_eq!(software_alias("oh-my-opencode").0, "opencode");
        assert_eq!(software_alias("electron").0, "electron");
        assert_eq!(software_alias("SynologyDrive").0, "synologydrive");
        assert_eq!(software_alias("QuarkCloud").0, "quark");
        assert_eq!(software_alias("QianwenIME").0, "qianwenime");
        assert_eq!(software_alias("BaoMiHua").0, "baomihua");
        assert_eq!(software_alias("Netease").0, "netease");
        assert_eq!(software_alias("Google").0, "google");
        assert_eq!(software_alias("SogouInput").0, "sogou");
        assert_eq!(
            software_alias("Some.Weird-App"),
            ("someweirdapp".to_string(), "Some.Weird-App".to_string())
        );
    }

    #[test]
    fn installed_keyword_matching_is_conservative() {
        let records = vec![
            ("qoder cn 1.0".to_string(), "qoder".to_string()),
            ("剪映专业版".to_string(), "字节跳动".to_string()),
            ("opencode cli".to_string(), "".to_string()),
            ("fooutility 1.0".to_string(), "".to_string()),
            ("microsoft office".to_string(), "microsoft corporation".to_string()),
        ];
        assert!(matches_installed("qoder", "QoderCN", &records));
        assert!(matches_installed("jianyingpro", "JianyingPro", &records));
        assert!(matches_installed("opencode", "ai.opencode.desktop", &records));
        assert!(matches_installed("microsoft", "Microsoft", &records));
        // 未知目录只按目录名匹配
        assert!(matches_installed("fooutility", "FooUtility", &records));
        assert!(!matches_installed("someother", "SomeOther", &records));
        assert!(!matches_installed("qoder", "QoderCN", &[]));
    }

    #[test]
    fn scan_tool_residue_only_lists_existing_dirs() {
        let base = unique_dir("tool");
        std::fs::create_dir_all(base.join(".cache").join("opencode").join("skills")).unwrap();
        std::fs::write(
            base.join(".cache").join("opencode").join("skills").join("a.md"),
            b"12345",
        )
        .unwrap();
        std::fs::create_dir_all(base.join(".codex")).unwrap();
        std::fs::write(base.join(".codex").join("config.json"), b"123").unwrap();
        // 同名普通文件不可当作目录
        std::fs::write(base.join(".cache").join("puppeteer"), b"file").unwrap();

        let scan = scan_tool_residue_in(&base);
        assert_eq!(scan.total_count, 2);
        assert_eq!(scan.total_size, 8);
        let ids: Vec<&str> = scan.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, vec!["cache-opencode", "data-codex-home"]);
        assert_eq!(scan.cache_count, 1);
        assert_eq!(scan.cache_size, 5);
        assert_eq!(scan.data_count, 1);
        assert_eq!(scan.data_size, 3);

        let oc = &scan.items[0];
        assert_eq!(oc.group, "cache");
        assert_eq!(oc.tool, "opencode");
        assert_eq!(oc.display_path, ".cache\\opencode");
        assert_eq!(oc.risk, "skills");
        assert!(!oc.description.is_empty() && !oc.warn.is_empty() && !oc.impact.is_empty());
        assert!(oc.last_write > 0);
        assert_eq!(oc.path, base.join(".cache").join("opencode").to_string_lossy());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn resolve_ids_enforces_whitelist_and_safety() {
        let base = unique_dir("resolve");
        let profile = base.join("profile");
        let local = base.join("local");
        let roaming = base.join("roaming");
        std::fs::create_dir_all(profile.join(".cache").join("opencode")).unwrap();
        std::fs::create_dir_all(local.join("GoodDir")).unwrap();
        std::fs::create_dir_all(local.join("Temp")).unwrap();
        std::fs::create_dir_all(roaming.join("QoderCN")).unwrap();

        let ok = resolve_id(
            "tool:cache-opencode",
            Some(&profile),
            Some(&local),
            Some(&roaming),
        )
        .unwrap();
        assert_eq!(ok.0, profile.join(".cache").join("opencode"));
        assert_eq!(ok.1, ".cache\\opencode");

        let ok = resolve_id(
            "appdata:Roaming:QoderCN",
            Some(&profile),
            Some(&local),
            Some(&roaming),
        )
        .unwrap();
        assert_eq!(ok.0, roaming.join("QoderCN"));
        assert_eq!(ok.1, "Roaming\\QoderCN");

        let bad = [
            "tool:not-in-catalog",
            "tool:../cache-opencode",
            "tool:cache-opencode/../x",
            "tool:",
            "appdata:",
            "appdata:Local",
            "appdata:Local:",
            "appdata:Local:..",
            "appdata:Local:../roaming",
            "appdata:Local:a\\b",
            "appdata:Local:GoodDir/../Temp",
            "appdata:Local:Temp",
            "appdata:Local:Microsoft",
            "appdata:Local:QQ",
            "appdata:Local:DingTalk_133",
            "appdata:Local:Missing",
            "appdata:Other:GoodDir",
            "appdata:Local:GoodDir:extra",
            "arbitrary:C:\\Windows",
            "",
        ];
        for id in bad {
            assert!(
                resolve_id(id, Some(&profile), Some(&local), Some(&roaming)).is_none(),
                "should reject {}",
                id
            );
        }
        // 缺少对应根目录时拒绝
        assert!(resolve_id("appdata:Local:GoodDir", Some(&profile), None, Some(&roaming)).is_none());
        assert!(resolve_id("tool:cache-opencode", None, Some(&local), Some(&roaming)).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn clean_validates_all_before_deleting_and_reports_sizes() {
        let base = unique_dir("clean");
        let profile = base.join("profile");
        let local = base.join("local");
        let roaming = base.join("roaming");
        std::fs::create_dir_all(profile.join(".cache").join("opencode")).unwrap();
        std::fs::write(
            profile.join(".cache").join("opencode").join("a.bin"),
            vec![0u8; 100],
        )
        .unwrap();
        std::fs::create_dir_all(local.join("GoodDir").join("sub")).unwrap();
        std::fs::write(
            local.join("GoodDir").join("sub").join("b.bin"),
            vec![0u8; 10 * 1024 * 1024],
        )
        .unwrap();
        std::fs::create_dir_all(local.join("KeepDir")).unwrap();

        // 混入锁定名 → 整体拒绝，好的那个也不能先被删
        let ids = vec![
            "appdata:Local:KeepDir".to_string(),
            "appdata:Local:QQ".to_string(),
        ];
        assert!(clean_items_in(&ids, Some(&profile), Some(&local), Some(&roaming)).is_err());
        assert!(local.join("KeepDir").is_dir());

        // 去重后清理：重复 id 只算一次
        let ids = vec![
            "tool:cache-opencode".to_string(),
            "appdata:Local:GoodDir".to_string(),
            "tool:cache-opencode".to_string(),
        ];
        let r = clean_items_in(&ids, Some(&profile), Some(&local), Some(&roaming)).unwrap();
        assert_eq!(r.removed, 2);
        assert_eq!(r.freed, 100 + 10 * 1024 * 1024);
        assert_eq!(r.skipped, 0);
        assert!(r.errors.is_empty());
        assert!(!profile.join(".cache").join("opencode").exists());
        assert!(!local.join("GoodDir").exists());
        assert!(local.join("KeepDir").is_dir());

        // 空列表拒绝
        assert!(clean_items_in(&[], Some(&profile), Some(&local), Some(&roaming)).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn scans_appdata_top_level_with_category_and_threshold() {
        let base = unique_dir("appdata");
        let local = base.join("local");
        let roaming = base.join("roaming");
        std::fs::create_dir_all(local.join("QoderCN")).unwrap();
        std::fs::write(local.join("QoderCN").join("data.bin"), vec![0u8; 64]).unwrap();
        std::fs::create_dir_all(roaming.join("DingTalk_133")).unwrap();
        std::fs::write(roaming.join("DingTalk_133").join("chat.db"), vec![0u8; 32]).unwrap();
        std::fs::create_dir_all(local.join("Temp")).unwrap();
        std::fs::write(local.join("Temp").join("x.bin"), vec![0u8; 128]).unwrap();
        std::fs::create_dir_all(local.join("Tiny")).unwrap();
        std::fs::write(local.join("Tiny").join("y.bin"), vec![0u8; 4]).unwrap();
        std::fs::create_dir_all(local.join("LonelyApp")).unwrap();
        std::fs::write(local.join("LonelyApp").join("z.bin"), vec![0u8; 16]).unwrap();

        let records = vec![("qoder cn 1.0".to_string(), "qoder".to_string())];
        let roots: Vec<(&'static str, PathBuf)> =
            vec![("Local", local.clone()), ("Roaming", roaming.clone())];
        let inv = scan_appdata_with(&roots, 8, &records);

        let names: Vec<&str> = inv.dirs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, vec!["QoderCN", "DingTalk_133", "LonelyApp"]);
        assert_eq!(inv.total_count, 3);
        assert_eq!(inv.total_size, 64 + 32 + 16);

        let q = inv.dirs.iter().find(|d| d.name == "QoderCN").unwrap();
        assert_eq!(q.root, "Local");
        assert_eq!(q.rel_path, "Local\\QoderCN");
        assert_eq!(q.software_key, "qoder");
        assert_eq!(q.software, "Qoder 系列");
        assert_eq!(q.category, "in_use");
        assert_eq!(q.install_record, "found");
        assert_eq!(q.locked_reason, "");
        assert!(q.last_write > 0);

        let d = inv.dirs.iter().find(|d| d.name == "DingTalk_133").unwrap();
        assert_eq!(d.root, "Roaming");
        assert_eq!(d.rel_path, "Roaming\\DingTalk_133");
        assert_eq!(d.software_key, "dingtalk");
        assert_eq!(d.category, "locked");
        assert_eq!(d.locked_reason, "chat");

        let l = inv.dirs.iter().find(|d| d.name == "LonelyApp").unwrap();
        assert_eq!(l.category, "residue");
        assert_eq!(l.install_record, "not_found");
        assert_eq!(l.software_key, "lonelyapp");
        assert_eq!(l.software, "LonelyApp");

        // 阈值过滤：低于 min_bytes 的不收录（Temp 总是被排除）
        let inv = scan_appdata_with(&roots, 32, &records);
        assert_eq!(inv.total_count, 2);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn scan_struct_serializes_camel_case() {
        let inv = AppDataInventory {
            dirs: vec![AppDataDirInfo {
                root: "Local".to_string(),
                name: "EmptyShell".to_string(),
                path: "C:\\X".to_string(),
                rel_path: "Local\\EmptyShell".to_string(),
                size_bytes: 0,
                file_count: 0,
                last_write: 0,
                software_key: "emptyshell".to_string(),
                software: "EmptyShell".to_string(),
                category: "residue".to_string(),
                locked_reason: String::new(),
                install_record: "not_found".to_string(),
                root_state: "empty".to_string(),
            }],
            total_count: 1,
            total_size: 0,
        };
        let json = serde_json::to_string(&inv).unwrap();
        assert!(json.contains("totalCount"));
        assert!(json.contains("totalSize"));
        assert!(json.contains("\"fileCount\":0"));
        assert!(json.contains("\"rootState\":\"empty\""));
    }

    #[test]
    fn empty_shell_roots_include_only_aged_unprotected_dirs() {
        let base = unique_dir("emptyroot");
        let local = base.join("local");
        let roaming = base.join("roaming");
        std::fs::create_dir_all(local.join("EmptyOld").join("nested")).unwrap();
        std::fs::create_dir_all(local.join("Some-updater")).unwrap();
        std::fs::create_dir_all(local.join("QuarkUpdater")).unwrap();
        std::fs::create_dir_all(local.join("ms-playwright")).unwrap();
        std::fs::create_dir_all(local.join("VirtualStore")).unwrap();
        std::fs::create_dir_all(local.join("Deployment")).unwrap();
        std::fs::create_dir_all(roaming.join("Lenovo")).unwrap();
        std::fs::create_dir_all(local.join("SmallFiles")).unwrap();
        std::fs::write(local.join("SmallFiles").join("a.txt"), b"x").unwrap();

        let roots: Vec<(&'static str, PathBuf)> = vec![
            ("Local", local.clone()),
            ("Roaming", roaming.clone()),
        ];
        let now = now_secs();

        // 刚创建的空壳根（<7 天）不收录
        let fresh = scan_appdata_with_now(&roots, 8, &[], now);
        assert!(fresh.dirs.is_empty());

        // 8 天后：非保护空壳根（含嵌套空目录）收录；保护名单与非空小目录不收录
        let later = now + EMPTY_ROOT_MIN_AGE_SECS + 60;
        let aged = scan_appdata_with_now(&roots, 8, &[], later);
        let names: Vec<&str> = aged.dirs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, vec!["EmptyOld", "Lenovo"]);
        for d in &aged.dirs {
            assert_eq!(d.root_state, "empty");
            assert_eq!(d.file_count, 0);
            assert_eq!(d.size_bytes, 0);
            assert!(!d.install_record.is_empty());
        }
        // 保护名单逐个确认
        for n in [
            "some-updater",
            "quarkupdater",
            "ms-playwright-go",
            "virtualstore",
            "deployment",
            "apps",
            "upgrade",
            "symbols",
            "refsrcsymbols",
            "symbolsourcesymbols",
            "crashpad",
        ] {
            assert!(is_protected_empty_root(n), "should protect {}", n);
        }
        assert!(!is_protected_empty_root("Lenovo"));
        // 年龄门槛纯函数：刚改过 → 不收录；满 7 天 → 收录
        let empty_path = local.join("EmptyOld");
        assert!(!empty_root_eligible("EmptyOld", &empty_path, 0, true, now, now));
        assert!(empty_root_eligible(
            "EmptyOld",
            &empty_path,
            0,
            true,
            now - EMPTY_ROOT_MIN_AGE_SECS,
            now
        ));
        // 不完整读取（有子目录读不到）→ 宁漏报不误报
        assert!(!empty_root_eligible(
            "EmptyOld",
            &empty_path,
            0,
            false,
            now - EMPTY_ROOT_MIN_AGE_SECS,
            now
        ));
        // 有文件 → 不算空壳
        assert!(!empty_root_eligible(
            "EmptyOld",
            &empty_path,
            1,
            true,
            now - EMPTY_ROOT_MIN_AGE_SECS,
            now
        ));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(windows)]
    #[test]
    fn protected_dir_attrs_exclude_empty_root() {
        let base = unique_dir("emptyattr");
        let d = base.join("Ro");
        std::fs::create_dir_all(&d).unwrap();
        let mut perms = std::fs::metadata(&d).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&d, perms).unwrap();
        let md = std::fs::symlink_metadata(&d).unwrap();
        assert!(has_protected_dir_attrs(&md));
        let now = now_secs();
        assert!(!empty_root_eligible("Ro", &d, 0, true, now - EMPTY_ROOT_MIN_AGE_SECS, now));
        let mut perms = std::fs::metadata(&d).unwrap().permissions();
        perms.set_readonly(false);
        std::fs::set_permissions(&d, perms).unwrap();
        assert!(!has_protected_dir_attrs(&std::fs::symlink_metadata(&d).unwrap()));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn clean_empty_root_revalidates_and_never_deletes_files() {
        let base = unique_dir("cleanempty");
        let profile = base.join("profile");
        let local = base.join("local");
        let roaming = base.join("roaming");
        std::fs::create_dir_all(local.join("EmptyOld").join("sub")).unwrap();
        std::fs::create_dir_all(local.join("EmptyRecent")).unwrap();
        std::fs::create_dir_all(local.join("SmallDir")).unwrap();
        std::fs::write(local.join("SmallDir").join("a.txt"), b"keep").unwrap();
        std::fs::create_dir_all(local.join("Mixed").join("sub")).unwrap();
        std::fs::write(local.join("Mixed").join("sub").join("b.txt"), b"keep").unwrap();

        let now = now_secs();
        let later = now + EMPTY_ROOT_MIN_AGE_SECS + 60;

        // 未满 7 天的空壳根拒绝清理
        assert!(clean_items_in_now(
            &["appdata:Local:EmptyRecent".to_string()],
            Some(&profile),
            Some(&local),
            Some(&roaming),
            now,
        )
        .is_err());
        assert!(local.join("EmptyRecent").is_dir());

        // 非空且 <10MB 的小目录不再符合收录条件 → 拒绝（即使传了 id）
        assert!(clean_items_in_now(
            &["appdata:Local:SmallDir".to_string()],
            Some(&profile),
            Some(&local),
            Some(&roaming),
            later,
        )
        .is_err());
        assert!(local.join("SmallDir").join("a.txt").exists());

        // 满 7 天的空壳根：逐级 remove_dir 成功，freed 为 0
        let r = clean_items_in_now(
            &["appdata:Local:EmptyOld".to_string()],
            Some(&profile),
            Some(&local),
            Some(&roaming),
            later,
        )
        .unwrap();
        assert_eq!(r.removed, 1);
        assert_eq!(r.freed, 0);
        assert_eq!(r.skipped, 0);
        assert!(!local.join("EmptyOld").exists());

        // remove_empty_tree 自带并发兜底：目录内出现文件则失败且不删任何文件
        assert!(remove_empty_tree(&local.join("Mixed")).is_err());
        assert!(local.join("Mixed").join("sub").join("b.txt").exists());

        // 空列表拒绝
        assert!(
            clean_items_in_now(&[], Some(&profile), Some(&local), Some(&roaming), later).is_err()
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
