//! PowerPoint 自动保存残留（一键清理 · 高级功能）。
//! 只读扫描 `%APPDATA%\Microsoft\PowerPoint` 顶层 `*.tmp`（PowerPoint 自动恢复副本，本质是完整 pptx 包），
//! 交前端按「天」分组展示；用户勾选后可：①导出到指定目录（改名为 .pptx，先看再决定）；②二次确认后永久删除。
//! 信任边界：前端只传文件名列表（导出另加目标目录），后端每次当场重扫该目录白名单——
//! 不在重扫结果里的名字一律拒绝，绝不接受前端传任意路径。

use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PptTmpFile {
    pub name: String,
    pub size: u64,
    /// 最后修改时间（Unix 秒）；前端据此按本地日期分组
    pub modified: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PptTmpScan {
    pub files: Vec<PptTmpFile>,
    pub total_count: usize,
    pub total_size: u64,
    /// 实际扫描的目录（给用户看的人话路径）
    pub dir: String,
    /// 检测到 POWERPNT.EXE 正在运行
    pub powerpoint_running: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PptTmpExported {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PptTmpExportReport {
    pub exported_count: usize,
    pub exported_bytes: u64,
    pub dest_dir: String,
    pub files: Vec<PptTmpExported>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PptTmpCleanReport {
    pub removed: usize,
    pub freed: u64,
    pub skipped: usize,
    pub errors: Vec<String>,
}

fn default_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("Microsoft")
        .join("PowerPoint")
}

fn is_tmp_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .map(|e| e.eq_ignore_ascii_case("tmp"))
        .unwrap_or(false)
}

/// 单个文件名必须是不含路径/盘符的纯文件名（防路径拼接；真正的白名单校验靠当场重扫比对）。
fn is_safe_file_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains(':')
        && Path::new(name).file_name().map(|f| f == name).unwrap_or(false)
}

/// 扫描目录顶层 `*.tmp`（不递归；子目录与符号链接跳过），按修改时间升序返回。
fn scan_in(dir: &Path) -> Vec<PptTmpFile> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PptTmpFile> = read
        .flatten()
        .filter_map(|e| {
            if !e.file_type().ok()?.is_file() {
                return None;
            }
            let name = e.file_name().to_string_lossy().to_string();
            if !is_tmp_name(&name) {
                return None;
            }
            let meta = e.metadata().ok()?;
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            Some(PptTmpFile {
                name,
                size: meta.len(),
                modified,
            })
        })
        .collect();
    files.sort_by(|a, b| a.modified.cmp(&b.modified).then_with(|| a.name.cmp(&b.name)));
    files
}

/// 当场重扫白名单：文件名 → 绝对路径（只收顶层 *.tmp）。
fn scanned_map(dir: &Path) -> HashMap<String, PathBuf> {
    let mut map = HashMap::new();
    let Ok(read) = std::fs::read_dir(dir) else {
        return map;
    };
    for e in read.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if !ft.is_file() {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if is_tmp_name(&name) {
            map.insert(name, e.path());
        }
    }
    map
}

/// 校验并去重前端传来的文件名：必须全部出现在当场重扫的白名单里，否则整体拒绝（提示重新扫描）。
fn validate_names(
    allowed: &HashMap<String, PathBuf>,
    names: &[String],
) -> Result<Vec<String>, String> {
    if names.is_empty() {
        return Err("没有选中任何文件".to_string());
    }
    let mut out: Vec<String> = Vec::new();
    for n in names {
        if !is_safe_file_name(n) || !allowed.contains_key(n) {
            return Err(format!(
                "所选文件已不存在或已变化，请重新扫描后再试：{}",
                n
            ));
        }
        if !out.contains(n) {
            out.push(n.clone());
        }
    }
    Ok(out)
}

fn powerpoint_running() -> bool {
    let sys = sysinfo::System::new_all();
    sys.processes()
        .values()
        .any(|p| p.name().to_string_lossy().eq_ignore_ascii_case("POWERPNT.EXE"))
}

/// 只读扫描（供前端按天分组展示）。
pub fn scan() -> PptTmpScan {
    let dir = default_dir();
    let files = scan_in(&dir);
    let total_size = files.iter().map(|f| f.size).sum();
    PptTmpScan {
        total_count: files.len(),
        total_size,
        files,
        dir: dir.to_string_lossy().to_string(),
        powerpoint_running: powerpoint_running(),
    }
}

fn normalized_path(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

/// 导出子文件夹名必须是单个安全名字（不含路径分隔符/盘符/通配符等，防路径拼接）。
fn is_safe_folder_name(name: &str) -> bool {
    !name.is_empty()
        && name == name.trim()
        && name.chars().count() <= 80
        && name != "."
        && name != ".."
        && !name.chars().any(|c| {
            matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()
        })
}

/// 在目录内为 `stem.pptx` 找一个不存在的路径（重名自动 ` (2)`/` (3)`…，绝不覆盖）。
fn unique_pptx_path(dir: &Path, stem: &str) -> PathBuf {
    let mut target = dir.join(format!("{}.pptx", stem));
    let mut n = 2u32;
    while target.exists() && n < 1000 {
        target = dir.join(format!("{} ({}).pptx", stem, n));
        n += 1;
    }
    target
}

/// 在父目录内为导出子文件夹找一个不存在的路径（重名自动 ` (2)`/` (3)`…）。
fn unique_folder_path(base: &Path, folder_name: &str) -> PathBuf {
    let mut target = base.join(folder_name);
    let mut n = 2u32;
    while target.exists() && n < 1000 {
        target = base.join(format!("{} ({})", folder_name, n));
        n += 1;
    }
    target
}

/// Unix 秒 → 本地时间 "YYYY-MM-DD HH:MM"（Win32 FileTimeToLocalFileTime；失败返回空串）。
fn local_datetime_string(secs: u64) -> String {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
    use windows_sys::Win32::System::Time::FileTimeToSystemTime;
    let ticks = (secs as u128 + 11_644_473_600u128) * 10_000_000u128;
    let ft = FILETIME {
        dwLowDateTime: (ticks & 0xFFFF_FFFF) as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut local = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut st = SYSTEMTIME {
        wYear: 0,
        wMonth: 0,
        wDayOfWeek: 0,
        wDay: 0,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    unsafe {
        if FileTimeToLocalFileTime(&ft, &mut local) == 0 {
            return String::new();
        }
        if FileTimeToSystemTime(&local, &mut st) == 0 {
            return String::new();
        }
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute
    )
}

/// `说明.txt` 清单内容（UTF-8 BOM 由写入处添加）。rows: (导出文件名, 字节数, 修改时间 Unix 秒)
fn note_file_content(src: &Path, rows: &[(String, u64, u64)]) -> String {
    let total_mb = rows.iter().map(|r| r.1).sum::<u64>() as f64 / 1_048_576.0;
    let mut lines: Vec<String> = vec![
        "PPT 自动保存副本导出".to_string(),
        format!(
            "来源：{}（PowerPoint 自动恢复副本，原名 .tmp，已改名为 .pptx）",
            src.to_string_lossy()
        ),
        "说明：双击即可用 PowerPoint 打开核对；如提示损坏：文件→打开→浏览→选中文件→打开按钮旁箭头→打开并修复。"
            .to_string(),
        String::new(),
        format!("共 {} 个文件，合计 {:.1} MB", rows.len(), total_mb),
        String::new(),
        format!("{:<18} {:>9}   {}", "文件名", "大小(MB)", "原修改时间"),
        "-".repeat(48),
    ];
    for (name, bytes, secs) in rows {
        lines.push(format!(
            "{:<18} {:>9.1}   {}",
            name,
            *bytes as f64 / 1_048_576.0,
            local_datetime_string(*secs)
        ));
    }
    lines.join("\r\n") + "\r\n"
}

fn export_in(
    src: &Path,
    dest_base: &Path,
    names: &[String],
    folder_name: &str,
) -> Result<PptTmpExportReport, String> {
    let allowed = scanned_map(src);
    let picked = validate_names(&allowed, names)?;
    if !is_safe_folder_name(folder_name) {
        return Err(format!("导出文件夹名不合法：{}", folder_name));
    }
    // 父目录不能是源目录本身或其子目录（防把 .pptx 写回 PowerPoint 数据目录）
    let src_norm = normalized_path(&src.to_string_lossy());
    let dest_norm = normalized_path(&dest_base.to_string_lossy());
    if dest_norm == src_norm || dest_norm.starts_with(&format!("{}\\", src_norm)) {
        return Err("不能导出到 PowerPoint 原始数据目录，请另选一个位置".to_string());
    }
    std::fs::create_dir_all(dest_base).map_err(|e| format!("无法创建导出位置：{}", e))?;

    // 多个副本统一收进一个新建子文件夹（如 PPT自动保存恢复_202512），不散落到用户所选目录里
    let folder = unique_folder_path(dest_base, folder_name);
    std::fs::create_dir_all(&folder).map_err(|e| format!("无法创建导出文件夹：{}", e))?;

    let mut report = PptTmpExportReport {
        exported_count: 0,
        exported_bytes: 0,
        dest_dir: folder.to_string_lossy().to_string(),
        files: Vec::new(),
        errors: Vec::new(),
    };
    let mut note_rows: Vec<(String, u64, u64)> = Vec::new();
    for name in picked {
        let from = &allowed[&name];
        let stem = Path::new(&name)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| name.clone());
        let target = unique_pptx_path(&folder, &stem);
        match std::fs::copy(from, &target) {
            Ok(bytes) => {
                report.exported_count += 1;
                report.exported_bytes += bytes;
                let modified = std::fs::metadata(from)
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let file_name = target
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                note_rows.push((file_name, bytes, modified));
                report.files.push(PptTmpExported {
                    from: from.to_string_lossy().to_string(),
                    to: target.to_string_lossy().to_string(),
                });
            }
            Err(e) => {
                report.errors.push(format!("{}：导出失败（{}）", name, e));
            }
        }
    }
    if !note_rows.is_empty() {
        // 清单按原修改时间从新到旧排（方便对照哪天/哪一次保存）
        note_rows.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        let mut bytes = vec![0xEFu8, 0xBB, 0xBF];
        bytes.extend(note_file_content(src, &note_rows).into_bytes());
        if std::fs::write(folder.join("说明.txt"), bytes).is_err() {
            report
                .errors
                .push("副本已导出，但 说明.txt 写入失败".to_string());
        }
    }
    Ok(report)
}

/// 导出所选副本到用户指定的位置：统一收进新建子文件夹（folder_name），副本改名 .pptx 并附 `说明.txt` 清单。
pub fn export(
    names: &[String],
    dest_dir: &str,
    folder_name: &str,
) -> Result<PptTmpExportReport, String> {
    let dest = dest_dir.trim();
    if dest.is_empty() {
        return Err("请先选择导出位置".to_string());
    }
    export_in(&default_dir(), Path::new(dest), names, folder_name)
}

fn clean_in(src: &Path, names: &[String]) -> Result<PptTmpCleanReport, String> {
    let allowed = scanned_map(src);
    let picked = validate_names(&allowed, names)?;
    let mut report = PptTmpCleanReport {
        removed: 0,
        freed: 0,
        skipped: 0,
        errors: Vec::new(),
    };
    for name in picked {
        let path = &allowed[&name];
        let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        match std::fs::remove_file(path) {
            Ok(_) => {
                report.removed += 1;
                report.freed += size;
            }
            Err(_) => {
                report.skipped += 1;
                report.errors.push(format!("{}：删除失败（可能正被占用）", name));
            }
        }
    }
    Ok(report)
}

/// 清理所选副本（永久删除，不进回收站；被占用自动跳过）。
pub fn clean(names: &[String]) -> Result<PptTmpCleanReport, String> {
    clean_in(&default_dir(), names)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("db-ppt-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn scan_only_lists_top_level_tmp_files() {
        let base = unique_dir("scan");
        let src = base.join("pp");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("a.tmp"), b"12345").unwrap();
        std::fs::write(src.join("B.TMP"), b"1234567").unwrap();
        std::fs::write(src.join("deck.pptx"), b"ignore").unwrap();
        std::fs::write(src.join("sub").join("c.tmp"), b"ignore").unwrap();

        let files = scan_in(&src);
        assert_eq!(files.len(), 2);
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        assert!(names.contains(&"a.tmp") && names.contains(&"B.TMP"));
        assert_eq!(files.iter().map(|f| f.size).sum::<u64>(), 12);
        assert!(scan_in(&base.join("missing")).is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn safe_name_rejects_traversal() {
        assert!(is_safe_file_name("ppt1234.tmp"));
        assert!(!is_safe_file_name("../ppt1234.tmp"));
        assert!(!is_safe_file_name("a\\b.tmp"));
        assert!(!is_safe_file_name("C:ppt.tmp"));
        assert!(!is_safe_file_name(".."));
        assert!(!is_safe_file_name(""));
    }

    #[test]
    fn export_collects_files_into_new_subfolder_with_note_and_rejects_bad() {
        let base = unique_dir("export");
        let src = base.join("pp");
        let dest = base.join("out");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.tmp"), b"AAA").unwrap();
        std::fs::write(src.join("b.tmp"), b"BBBB").unwrap();

        let r = export_in(&src, &dest, &["a.tmp".to_string()], "PPT自动保存恢复_202512").unwrap();
        assert_eq!(r.exported_count, 1);
        assert_eq!(r.exported_bytes, 3);
        let folder = dest.join("PPT自动保存恢复_202512");
        assert_eq!(std::fs::read(folder.join("a.pptx")).unwrap(), b"AAA");
        assert!(!folder.join("b.pptx").exists());
        assert_eq!(r.dest_dir, folder.to_string_lossy().to_string());
        // 说明.txt：UTF-8 BOM + 清单行（文件名 / 大小 / 原修改时间）
        let note = std::fs::read(folder.join("说明.txt")).unwrap();
        assert_eq!(&note[..3], &[0xEF, 0xBB, 0xBF]);
        let text = String::from_utf8_lossy(&note);
        assert!(text.contains("PPT 自动保存副本导出"));
        assert!(text.contains("a.pptx"));

        // 再次导出同名文件夹 → 自动新建「… (2)」，不覆盖上次内容
        let r2 = export_in(&src, &dest, &["a.tmp".to_string()], "PPT自动保存恢复_202512").unwrap();
        assert_eq!(r2.exported_count, 1);
        assert!(dest.join("PPT自动保存恢复_202512 (2)").join("a.pptx").exists());
        assert_eq!(std::fs::read(folder.join("a.pptx")).unwrap(), b"AAA");

        // 未扫描到的名字 / 路径穿越 / 非法文件夹名一律拒绝
        assert!(export_in(&src, &dest, &["nope.tmp".to_string()], "X").is_err());
        assert!(export_in(&src, &dest, &["..\\a.tmp".to_string()], "X").is_err());
        assert!(export_in(&src, &dest, &["a.tmp".to_string()], "../escape").is_err());
        assert!(export_in(&src, &dest, &["a.tmp".to_string()], "a\\b").is_err());
        assert!(export_in(&src, &dest, &["a.tmp".to_string()], "").is_err());

        // 不允许导出到源目录或其子目录
        assert!(export_in(&src, &src, &["a.tmp".to_string()], "X").is_err());
        assert!(export_in(&src, &src.join("out"), &["a.tmp".to_string()], "X").is_err());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn local_datetime_string_has_expected_shape() {
        let s = local_datetime_string(1_765_437_480);
        assert_eq!(s.len(), 16, "got {}", s);
        assert_eq!(&s[4..5], "-");
        assert_eq!(&s[7..8], "-");
        assert_eq!(&s[10..11], " ");
        assert_eq!(&s[13..14], ":");
    }

    #[test]
    fn clean_removes_only_selected_and_rescans() {
        let base = unique_dir("clean");
        let src = base.join("pp");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.tmp"), b"AAA").unwrap();
        std::fs::write(src.join("b.tmp"), b"BBBB").unwrap();
        std::fs::write(src.join("c.tmp"), b"CCC").unwrap();

        let r = clean_in(&src, &["a.tmp".to_string(), "c.tmp".to_string()]).unwrap();
        assert_eq!(r.removed, 2);
        assert_eq!(r.freed, 6);
        assert!(r.errors.is_empty());
        assert!(!src.join("a.tmp").exists() && !src.join("c.tmp").exists());
        assert!(src.join("b.tmp").exists());

        // 再次清理已删掉的文件 → 当场重扫校验拒绝，提示重新扫描
        assert!(clean_in(&src, &["a.tmp".to_string()]).is_err());
        assert!(clean_in(&src, &[]).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }
}
