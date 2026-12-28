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

fn export_in(src: &Path, dest: &Path, names: &[String]) -> Result<PptTmpExportReport, String> {
    let allowed = scanned_map(src);
    let picked = validate_names(&allowed, names)?;
    // 目标目录不能是源目录本身或其子目录（防把 .pptx 写回 PowerPoint 数据目录）
    let src_norm = normalized_path(&src.to_string_lossy());
    let dest_norm = normalized_path(&dest.to_string_lossy());
    if dest_norm == src_norm || dest_norm.starts_with(&format!("{}\\", src_norm)) {
        return Err("不能导出到 PowerPoint 原始数据目录，请另选一个文件夹".to_string());
    }
    std::fs::create_dir_all(dest).map_err(|e| format!("无法创建导出文件夹：{}", e))?;

    let mut report = PptTmpExportReport {
        exported_count: 0,
        exported_bytes: 0,
        dest_dir: dest.to_string_lossy().to_string(),
        files: Vec::new(),
        errors: Vec::new(),
    };
    for name in picked {
        let from = &allowed[&name];
        let stem = Path::new(&name)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| name.clone());
        // 改名为 .pptx 方便直接打开；目标已有同名文件则自动加 (2)/(3)…，绝不覆盖用户已有文件
        let mut target = dest.join(format!("{}.pptx", stem));
        let mut n = 2u32;
        while target.exists() && n < 1000 {
            target = dest.join(format!("{} ({}).pptx", stem, n));
            n += 1;
        }
        match std::fs::copy(from, &target) {
            Ok(bytes) => {
                report.exported_count += 1;
                report.exported_bytes += bytes;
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
    Ok(report)
}

/// 导出所选副本到用户指定目录，改名为 .pptx（不覆盖同名文件）。
pub fn export(names: &[String], dest_dir: &str) -> Result<PptTmpExportReport, String> {
    let dest = dest_dir.trim();
    if dest.is_empty() {
        return Err("请先选择导出文件夹".to_string());
    }
    export_in(&default_dir(), Path::new(dest), names)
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
    fn export_copies_as_pptx_without_overwrite_and_rejects_bad() {
        let base = unique_dir("export");
        let src = base.join("pp");
        let dest = base.join("out");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.tmp"), b"AAA").unwrap();
        std::fs::write(src.join("b.tmp"), b"BBBB").unwrap();

        let r = export_in(&src, &dest, &["a.tmp".to_string()]).unwrap();
        assert_eq!(r.exported_count, 1);
        assert_eq!(r.exported_bytes, 3);
        assert_eq!(std::fs::read(dest.join("a.pptx")).unwrap(), b"AAA");
        assert!(!dest.join("b.pptx").exists());

        // 再导出一次同名 → 自动加后缀，不覆盖已有内容
        let r2 = export_in(&src, &dest, &["a.tmp".to_string()]).unwrap();
        assert_eq!(r2.exported_count, 1);
        assert!(dest.join("a (2).pptx").exists());
        assert_eq!(std::fs::read(dest.join("a.pptx")).unwrap(), b"AAA");

        // 未扫描到的名字 / 路径穿越一律拒绝
        assert!(export_in(&src, &dest, &["nope.tmp".to_string()]).is_err());
        assert!(export_in(&src, &dest, &["..\\a.tmp".to_string()]).is_err());

        // 不允许导出到源目录或其子目录
        assert!(export_in(&src, &src, &["a.tmp".to_string()]).is_err());
        assert!(export_in(&src, &src.join("out"), &["a.tmp".to_string()]).is_err());

        let _ = std::fs::remove_dir_all(&base);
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
