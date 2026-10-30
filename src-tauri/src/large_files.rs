//! 大文件盘点（只读）：全盘枚举用户数据区的大文件，按大小排序，交用户自己决定。
//! 不删除、不上传；只读元数据。系统目录、已装软件目录与应用数据目录不纳入。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Instant, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

/// 至少多大才列入（更小的文件归目录透视，不在这里刷屏）。
const MIN_SIZE: u64 = 500 * 1024 * 1024; // 500MB
/// 最多返回多少条（按大小取前 N）。
const TOP_N: usize = 200;

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LargeFile {
    pub name: String,
    pub path: String,
    pub size: u64,
    /// Unix 秒；0 表示取不到。
    pub modified: u64,
    /// 盘符字母，如 "C"。
    pub drive: String,
    /// 人话类型：视频/图片/压缩包/安装包/模型/虚拟机/数据库/文档/其他。
    pub kind: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LargeFilesScan {
    pub entries: Vec<LargeFile>,
    /// 所有 >=500MB 文件的合计大小（entries 只是其中最大的 200 个）。
    pub total_size: u64,
    /// 所有 >=500MB 文件的个数。
    pub matched_count: u64,
    /// 本次遍历过的文件总数。
    pub scanned_files: u64,
    /// 已排除的目录名（给用户看的口径说明）。
    pub excluded: Vec<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct LargeFilesProgress {
    drive: String,
    files_scanned: u64,
    bytes_scanned: u64,
    current_path: String,
    done: bool,
}

fn skip_dir_name(name: &str) -> bool {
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
fn is_system_file(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "pagefile.sys" | "hiberfil.sys" | "swapfile.sys" | "dumpstack.log.tmp"
    )
}

fn kind_of(ext: &str) -> &'static str {
    match ext {
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "flv" | "webm" | "m4v" | "ts" | "m2ts"
        | "rmvb" => "视频",
        "psd" | "ai" | "raw" | "cr2" | "nef" | "arw" | "dng" => "图片",
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "iso" => "压缩包/镜像",
        "exe" | "msi" | "msix" | "appx" => "安装包",
        "gguf" | "safetensors" | "pt" | "pth" | "onnx" | "ckpt" => "模型",
        "vmdk" | "vdi" | "vhdx" | "qcow2" => "虚拟机",
        "mdf" | "ldf" | "sqlite" | "db" => "数据库",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" => "文档",
        _ => "其他",
    }
}

/// 盘点所有盘符下 >=500MB 的用户数据文件。只读。
pub fn scan_large_files(app: Option<&AppHandle>) -> LargeFilesScan {
    let drives = crate::scan::list_drives()
        .into_iter()
        .filter(|d| d.total > 0)
        .collect::<Vec<_>>();
    let mut all: Vec<LargeFile> = Vec::new();
    let mut total_size = 0u64;
    let mut matched_count = 0u64;
    let mut scanned_files = 0u64;

    for d in &drives {
        let root = PathBuf::from(&d.mount_point);
        let mut last_emit = Instant::now();
        let mut drive_files = 0u64;
        let mut drive_bytes = 0u64;
        let mut current_path = String::new();

        let walker = jwalk::WalkDir::new(&root)
            .skip_hidden(false)
            .process_read_dir(|_, _, _, children| {
                children.retain(|r| {
                    r.as_ref()
                        .map(|e| {
                            !(e.file_type().is_dir()
                                && skip_dir_name(&e.file_name().to_string_lossy()))
                        })
                        .unwrap_or(false)
                });
            });

        for e in walker.into_iter().flatten() {
            if !e.file_type().is_file() {
                continue;
            }
            let Ok(meta) = e.metadata() else { continue };
            let size = meta.len();
            drive_files += 1;
            drive_bytes += size;
            if size < MIN_SIZE {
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
                .map(|x| x.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|x| x.as_secs())
                .unwrap_or(0);
            matched_count += 1;
            total_size += size;
            all.push(LargeFile {
                name,
                path: path.to_string_lossy().to_string(),
                size,
                modified,
                drive: d.letter.clone(),
                kind: kind_of(&ext).to_string(),
            });
            current_path = path.to_string_lossy().to_string();
            if let Some(app) = app {
                if last_emit.elapsed().as_millis() >= 200 {
                    let _ = app.emit(
                        "large-files-progress",
                        LargeFilesProgress {
                            drive: d.letter.clone(),
                            files_scanned: drive_files,
                            bytes_scanned: drive_bytes,
                            current_path: current_path.clone(),
                            done: false,
                        },
                    );
                    last_emit = Instant::now();
                }
            }
        }

        scanned_files += drive_files;
        if let Some(app) = app {
            let _ = app.emit(
                "large-files-progress",
                LargeFilesProgress {
                    drive: d.letter.clone(),
                    files_scanned: drive_files,
                    bytes_scanned: drive_bytes,
                    current_path,
                    done: true,
                },
            );
        }
    }

    all.sort_by(|a, b| b.size.cmp(&a.size));
    all.truncate(TOP_N);

    LargeFilesScan {
        entries: all,
        total_size,
        matched_count,
        scanned_files,
        excluded: vec![
            "Windows".into(),
            "Program Files".into(),
            "Program Files (x86)".into(),
            "ProgramData".into(),
            "AppData".into(),
            "$Recycle.Bin".into(),
            "System Volume Information".into(),
            "node_modules".into(),
            ".git".into(),
        ],
    }
}
