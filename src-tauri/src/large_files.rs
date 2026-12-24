//! 大文件盘点（只读）：枚举用户数据区的大文件，按大小排序，交用户自己决定。
//! 不删除、不上传；只读元数据。系统目录、已装软件目录与常规应用数据目录不纳入，
//! 但会定向识别 AppData 下动辄数十 GB 的 WSL / Docker 虚拟磁盘（.vhdx）。

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

const DEFAULT_MIN_SIZE_MB: u64 = 500;
const MIN_ALLOWED_SIZE_MB: u64 = 50;
const MAX_ALLOWED_SIZE_MB: u64 = 10_240;
/// 多盘扫描时每盘保留前 N 个，防止数据盘电影/游戏挤掉系统盘大文件。
const PER_DRIVE_TOP_N: usize = 100;
/// 单盘扫描时保留前 N 个。
const SINGLE_DRIVE_TOP_N: usize = 200;

static ACTIVE_CANCEL: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

struct ScanGuard;

impl ScanGuard {
    fn acquire() -> Result<(Self, Arc<AtomicBool>), String> {
        let mut slot = ACTIVE_CANCEL.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_some() {
            return Err("已有大文件扫描正在进行中，请等待完成或先取消。".to_string());
        }
        let flag = Arc::new(AtomicBool::new(false));
        *slot = Some(flag.clone());
        Ok((Self, flag))
    }
}

impl Drop for ScanGuard {
    fn drop(&mut self) {
        let mut slot = ACTIVE_CANCEL.lock().unwrap_or_else(|e| e.into_inner());
        *slot = None;
    }
}

/// 取消正在进行的大文件扫描（幂等）。
pub fn cancel_scan() -> bool {
    let slot = ACTIVE_CANCEL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(flag) = slot.as_ref() {
        flag.store(true, Ordering::SeqCst);
        true
    } else {
        false
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LargeFile {
    pub name: String,
    pub path: String,
    pub size: u64,
    /// Unix 秒；0 表示取不到。
    pub modified: u64,
    /// 盘符字母，如 "C"。
    pub drive: String,
    /// 人话类型：视频/图片/压缩包/镜像/安装包/模型/虚拟机/游戏资源/数据库/文档/其他。
    pub kind: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LargeFilesScan {
    pub entries: Vec<LargeFile>,
    /// 所有命中阈值文件的合计大小（entries 为各盘 Top N 汇总）。
    pub total_size: u64,
    /// 所有命中阈值文件的个数。
    pub matched_count: u64,
    /// 本次遍历过的文件总数。
    pub scanned_files: u64,
    /// 已排除的目录名（给用户看的口径说明）。
    pub excluded: Vec<String>,
    /// 本次使用的体积阈值（字节）。
    pub min_size: u64,
    /// 本次实际扫描的盘符字母列表。
    pub scanned_drives: Vec<String>,
    /// 使用的扫描引擎："mft" | "jwalk" | "hybrid"。
    pub engine: String,
    /// 是否由用户主动取消。
    pub cancelled: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct LargeFilesProgress {
    drive: String,
    files_scanned: u64,
    bytes_scanned: u64,
    current_path: String,
    engine: String,
    done: bool,
}

pub(crate) fn skip_dir_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "windows"
            | "program files"
            | "program files (x86)"
            | "programdata"
            | "$recycle.bin"
            | "system volume information"
            | "recovery"
            | "config.msi"
            | "$winreagent"
            | "perflogs"
            | "appdata"
            | "node_modules"
            | ".git"
    )
}

/// 盘根的系统页面/休眠文件：用户不能删，不应出现在资产列表里误导决策。
pub(crate) fn is_system_file(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "pagefile.sys" | "hiberfil.sys" | "swapfile.sys" | "dumpstack.log.tmp"
    )
}

/// 即使位于 AppData 下也应纳入大文件视野的 WSL / Docker 虚拟磁盘路径。
pub(crate) fn is_appdata_virtual_disk_exception(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    if !matches!(ext.as_deref(), Some("vhdx" | "vhd")) {
        return false;
    }
    let lower = path.to_string_lossy().to_ascii_lowercase();
    let is_wsl_pkg = lower
        .find(r"\appdata\local\packages\")
        .map(|i| lower[i + r"\appdata\local\packages\".len()..].contains(r"\localstate\"))
        .unwrap_or(false);
    is_wsl_pkg || lower.contains(r"\appdata\local\docker\wsl\")
}

pub(crate) fn kind_of(ext: &str) -> &'static str {
    match ext {
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "flv" | "webm" | "m4v" | "ts" | "m2ts"
        | "rmvb" => "视频",
        "psd" | "ai" | "raw" | "cr2" | "nef" | "arw" | "dng" | "tif" | "tiff" => "图片",
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "iso" | "img" | "dmg" | "wim"
        | "esd" => "压缩包/镜像",
        "exe" | "msi" | "msix" | "appx" => "安装包",
        "gguf" | "safetensors" | "pt" | "pth" | "onnx" | "ckpt" => "模型",
        "vmdk" | "vdi" | "vhdx" | "vhd" | "qcow2" | "ova" | "ovf" => "虚拟机",
        "pak" | "rpf" | "vpk" | "bsa" | "ba2" | "cas" | "forge" | "wad" | "upk" | "uasset" => {
            "游戏资源"
        }
        "mdf" | "ldf" | "sqlite" | "sqlite3" | "db" | "bak" => "数据库",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" => "文档",
        _ => "其他",
    }
}

pub(crate) fn clamp_min_size_bytes(min_size_mb: Option<u64>) -> u64 {
    let mb = min_size_mb
        .unwrap_or(DEFAULT_MIN_SIZE_MB)
        .clamp(MIN_ALLOWED_SIZE_MB, MAX_ALLOWED_SIZE_MB);
    mb * 1024 * 1024
}

fn modified_secs(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|x| x.as_secs())
        .unwrap_or(0)
}

fn drive_letter_of_path(path: &Path) -> Option<String> {
    let s = path.to_string_lossy();
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        Some((bytes[0] as char).to_ascii_uppercase().to_string())
    } else {
        None
    }
}

fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| m.is_dir() && !m.file_type().is_symlink())
        .unwrap_or(false)
}

/// 定向检查 `%LOCALAPPDATA%` 下的 WSL (`Packages\*\LocalState\*.vhdx`) 与 Docker (`Docker\wsl\**\*.vhdx`)，
/// 避免因排除 AppData 而漏掉几十 GB 的虚拟磁盘；用 symlink_metadata 跳过目录联接防跨盘重复计数。
fn collect_appdata_vhdx(
    local_appdata: &Path,
    target_drive: &str,
    min_size: u64,
    out: &mut Vec<LargeFile>,
) {
    let Some(drive) = drive_letter_of_path(local_appdata) else {
        return;
    };
    if !drive.eq_ignore_ascii_case(target_drive) {
        return;
    }

    let mut vhdx_paths: Vec<PathBuf> = Vec::new();

    // 1. WSL 发行版虚拟磁盘：Packages\<pkg>\LocalState\*.vhdx
    let packages_dir = local_appdata.join("Packages");
    if is_real_dir(&packages_dir) {
        if let Ok(pkgs) = std::fs::read_dir(&packages_dir) {
            for pkg in pkgs.flatten() {
                let pkg_path = pkg.path();
                if !is_real_dir(&pkg_path) {
                    continue;
                }
                let local_state = pkg_path.join("LocalState");
                if !is_real_dir(&local_state) {
                    continue;
                }
                if let Ok(files) = std::fs::read_dir(&local_state) {
                    for f in files.flatten() {
                        let p = f.path();
                        if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                            if ext.eq_ignore_ascii_case("vhdx") || ext.eq_ignore_ascii_case("vhd") {
                                vhdx_paths.push(p);
                            }
                        }
                    }
                }
            }
        }
    }

    // 2. Docker Desktop WSL 虚拟磁盘：Docker\wsl\**\*.vhdx（限制深度 <= 4，不跟随符号链接）
    let docker_dir = local_appdata.join("Docker");
    let docker_wsl = docker_dir.join("wsl");
    if is_real_dir(&docker_dir) && is_real_dir(&docker_wsl) {
        for e in jwalk::WalkDir::new(&docker_wsl)
            .max_depth(4)
            .follow_links(false)
            .skip_hidden(false)
            .into_iter()
            .flatten()
        {
            let ft = e.file_type();
            if ft.is_symlink() || !ft.is_file() {
                continue;
            }
            let p = e.path();
            if let Some(ext) = p.extension().and_then(|x| x.to_str()) {
                if ext.eq_ignore_ascii_case("vhdx") || ext.eq_ignore_ascii_case("vhd") {
                    vhdx_paths.push(p);
                }
            }
        }
    }

    for p in vhdx_paths {
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() || meta.len() < min_size {
            continue;
        }
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let ext = p
            .extension()
            .map(|x| x.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        out.push(LargeFile {
            name,
            path: p.to_string_lossy().to_string(),
            size: meta.len(),
            modified: modified_secs(&meta),
            drive: drive.clone(),
            kind: kind_of(&ext).to_string(),
        });
    }
}

struct DriveScanResult {
    entries: Vec<LargeFile>,
    total_size: u64,
    matched_count: u64,
    scanned_files: u64,
}

fn scan_drive_jwalk(
    drive_letter: &str,
    mount_point: &str,
    min_size: u64,
    top_n: usize,
    cancel: &AtomicBool,
    app: Option<&AppHandle>,
) -> DriveScanResult {
    let root = PathBuf::from(mount_point);
    let mut last_emit = Instant::now();
    let mut drive_files = 0u64;
    let mut drive_bytes = 0u64;
    let mut current_path = String::new();
    let mut matched: Vec<LargeFile> = Vec::new();
    let mut total_size = 0u64;
    let mut matched_count = 0u64;

    let walker = jwalk::WalkDir::new(&root)
        .skip_hidden(false)
        .process_read_dir(|_, _, _, children| {
            children.retain(|r| {
                r.as_ref()
                    .map(|e| {
                        !(e.file_type().is_dir() && skip_dir_name(&e.file_name().to_string_lossy()))
                    })
                    .unwrap_or(false)
            });
        });

    for e in walker.into_iter().flatten() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if !e.file_type().is_file() {
            continue;
        }
        let Ok(meta) = e.metadata() else { continue };
        let size = meta.len();
        drive_files += 1;
        drive_bytes += size;

        // 修复进度假死：节流上报放在大小过滤之前，遍历海量小文件目录也能实时跳动。
        if let Some(app) = app {
            if last_emit.elapsed().as_millis() >= 200 {
                current_path = e.path().to_string_lossy().to_string();
                let _ = app.emit(
                    "large-files-progress",
                    LargeFilesProgress {
                        drive: drive_letter.to_string(),
                        files_scanned: drive_files,
                        bytes_scanned: drive_bytes,
                        current_path: current_path.clone(),
                        engine: "jwalk".to_string(),
                        done: false,
                    },
                );
                last_emit = Instant::now();
            }
        }

        if size < min_size {
            continue;
        }
        let path = e.path();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if is_system_file(&name) {
            continue;
        }
        let ext = path
            .extension()
            .map(|x| x.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        matched_count += 1;
        total_size += size;
        matched.push(LargeFile {
            name,
            path: path.to_string_lossy().to_string(),
            size,
            modified: modified_secs(&meta),
            drive: drive_letter.to_string(),
            kind: kind_of(&ext).to_string(),
        });
    }

    if !cancel.load(Ordering::Relaxed) {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            if !local.trim().is_empty() {
                let mut seen: HashSet<String> = matched
                    .iter()
                    .map(|f| f.path.to_ascii_lowercase())
                    .collect();
                let mut extra = Vec::new();
                collect_appdata_vhdx(Path::new(&local), drive_letter, min_size, &mut extra);
                for item in extra {
                    if seen.insert(item.path.to_ascii_lowercase()) {
                        matched_count += 1;
                        total_size += item.size;
                        matched.push(item);
                    }
                }
            }
        }
    }

    if let Some(app) = app {
        let _ = app.emit(
            "large-files-progress",
            LargeFilesProgress {
                drive: drive_letter.to_string(),
                files_scanned: drive_files,
                bytes_scanned: drive_bytes,
                current_path,
                engine: "jwalk".to_string(),
                done: true,
            },
        );
    }

    matched.sort_by(|a, b| b.size.cmp(&a.size));
    matched.truncate(top_n);

    DriveScanResult {
        entries: matched,
        total_size,
        matched_count,
        scanned_files: drive_files,
    }
}

fn try_scan_drive_mft(
    drive_letter: &str,
    mount_point: &str,
    min_size: u64,
    top_n: usize,
    cancel: &AtomicBool,
    app: Option<&AppHandle>,
) -> Option<DriveScanResult> {
    if !crate::scan::is_ntfs_drive_root(mount_point) {
        return None;
    }
    let emit = |files: u64, bytes: u64, phase: &str, done: bool| {
        if let Some(app) = app {
            let _ = app.emit(
                "large-files-progress",
                LargeFilesProgress {
                    drive: drive_letter.to_string(),
                    files_scanned: files,
                    bytes_scanned: bytes,
                    current_path: phase.to_string(),
                    engine: "mft".to_string(),
                    done,
                },
            );
        }
    };

    // 1. 优先经后台只读服务（普通权限也能秒扫；若为老版服务或未安装则自动回退）
    let res = crate::svc_client::scan_large_files_via_service(
        mount_point,
        min_size,
        top_n,
        cancel,
        |f, b, _p, ph| emit(f, b, ph, false),
    )
    .or_else(|_| {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".to_string());
        }
        // 2. 回退本进程直读（主程序已以管理员身份运行时可直接秒扫）
        crate::mft_scan::scan_large_files_mft(
            mount_point,
            min_size,
            top_n,
            Some(cancel),
            |f, b, _p, ph| emit(f, b, ph, false),
        )
    })
    .ok()?;

    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    emit(res.scanned_files, res.total_size, "扫描完成", true);
    Some(DriveScanResult {
        entries: res.entries,
        total_size: res.total_size,
        matched_count: res.matched_count,
        scanned_files: res.scanned_files,
    })
}

/// 盘点指定盘符（或全部盘符）下 >= 阈值 的用户数据大文件。只读，支持取消与 MFT 秒级加速。
pub fn scan_large_files(
    app: Option<&AppHandle>,
    target_drives: Option<Vec<String>>,
    min_size_mb: Option<u64>,
) -> Result<LargeFilesScan, String> {
    let (_guard, cancel) = ScanGuard::acquire()?;
    let min_size = clamp_min_size_bytes(min_size_mb);

    let filter_set: Option<HashSet<String>> = target_drives.and_then(|list| {
        let set: HashSet<String> = list
            .into_iter()
            .filter_map(|s| {
                let c = s.trim().chars().next()?;
                if c.is_ascii_alphabetic() {
                    Some(c.to_ascii_uppercase().to_string())
                } else {
                    None
                }
            })
            .collect();
        if set.is_empty() { None } else { Some(set) }
    });

    let drives: Vec<_> = crate::scan::list_drives()
        .into_iter()
        .filter(|d| d.total > 0)
        .filter(|d| {
            filter_set
                .as_ref()
                .map(|set| set.contains(&d.letter.to_ascii_uppercase()))
                .unwrap_or(true)
        })
        .collect();

    if drives.is_empty() {
        return Err("未找到所选盘符，请刷新后重试。".to_string());
    }

    let per_drive_top = if drives.len() <= 1 {
        SINGLE_DRIVE_TOP_N
    } else {
        PER_DRIVE_TOP_N
    };

    let mut all: Vec<LargeFile> = Vec::new();
    let mut total_size = 0u64;
    let mut matched_count = 0u64;
    let mut scanned_files = 0u64;
    let mut scanned_drives: Vec<String> = Vec::new();
    let mut used_mft = false;
    let mut used_jwalk = false;

    for d in &drives {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        scanned_drives.push(d.letter.clone());
        let res = if let Some(mft_res) = try_scan_drive_mft(
            &d.letter,
            &d.mount_point,
            min_size,
            per_drive_top,
            &cancel,
            app,
        ) {
            used_mft = true;
            mft_res
        } else {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            used_jwalk = true;
            scan_drive_jwalk(
                &d.letter,
                &d.mount_point,
                min_size,
                per_drive_top,
                &cancel,
                app,
            )
        };
        total_size += res.total_size;
        matched_count += res.matched_count;
        scanned_files += res.scanned_files;
        all.extend(res.entries);
    }

    let cancelled = cancel.load(Ordering::Relaxed);
    all.sort_by(|a, b| b.size.cmp(&a.size));

    let engine = match (used_mft, used_jwalk) {
        (true, false) => "mft",
        (false, true) => "jwalk",
        (true, true) => "hybrid",
        (false, false) => "jwalk",
    };

    Ok(LargeFilesScan {
        entries: all,
        total_size,
        matched_count,
        scanned_files,
        excluded: vec![
            "Windows".into(),
            "Program Files".into(),
            "Program Files (x86)".into(),
            "ProgramData".into(),
            "AppData（仅保留 WSL/Docker 虚拟磁盘）".into(),
            "$Recycle.Bin".into(),
            "System Volume Information".into(),
            "Recovery".into(),
            "PerfLogs".into(),
            "Config.Msi".into(),
            "$WinREAgent".into(),
            "node_modules".into(),
            ".git".into(),
        ],
        min_size,
        scanned_drives,
        engine: engine.to_string(),
        cancelled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_of_covers_game_assets_and_virtual_disks() {
        assert_eq!(kind_of("pak"), "游戏资源");
        assert_eq!(kind_of("rpf"), "游戏资源");
        assert_eq!(kind_of("vhdx"), "虚拟机");
        assert_eq!(kind_of("gguf"), "模型");
        assert_eq!(kind_of("wim"), "压缩包/镜像");
    }

    #[test]
    fn clamp_min_size_respects_bounds() {
        assert_eq!(clamp_min_size_bytes(None), 500 * 1024 * 1024);
        assert_eq!(clamp_min_size_bytes(Some(1)), 50 * 1024 * 1024);
        assert_eq!(clamp_min_size_bytes(Some(100)), 100 * 1024 * 1024);
        assert_eq!(clamp_min_size_bytes(Some(999_999)), 10_240 * 1024 * 1024);
    }

    #[test]
    fn appdata_vhdx_exception_matches_wsl_and_docker_only() {
        assert!(is_appdata_virtual_disk_exception(Path::new(
            r"C:\Users\me\AppData\Local\Packages\CanonicalGroupLimited.Ubuntu\LocalState\ext4.vhdx"
        )));
        assert!(is_appdata_virtual_disk_exception(Path::new(
            r"C:\Users\me\AppData\Local\Docker\wsl\disk\docker_data.vhdx"
        )));
        assert!(!is_appdata_virtual_disk_exception(Path::new(
            r"C:\Users\me\AppData\Local\SomeApp\cache.dat"
        )));
    }

    #[test]
    fn collect_appdata_vhdx_finds_wsl_and_docker_disks() {
        let base = std::env::temp_dir().join(format!("diskbutler-vhdx-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let wsl_dir = base.join("Packages").join("Ubuntu").join("LocalState");
        let docker_dir = base.join("Docker").join("wsl").join("disk");
        std::fs::create_dir_all(&wsl_dir).unwrap();
        std::fs::create_dir_all(&docker_dir).unwrap();
        std::fs::write(wsl_dir.join("ext4.vhdx"), vec![0u8; 64]).unwrap();
        std::fs::write(docker_dir.join("docker_data.vhdx"), vec![0u8; 64]).unwrap();

        let drive = drive_letter_of_path(&base).unwrap();
        let mut out = Vec::new();
        collect_appdata_vhdx(&base, &drive, 10, &mut out);
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|f| f.kind == "虚拟机"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn cancel_flag_guard_blocks_concurrent_and_signals() {
        assert!(!cancel_scan());
        {
            let (_g, flag) = ScanGuard::acquire().unwrap();
            assert!(ScanGuard::acquire().is_err());
            assert!(!flag.load(Ordering::SeqCst));
            assert!(cancel_scan());
            assert!(flag.load(Ordering::SeqCst));
        }
        assert!(!cancel_scan());
    }
}
