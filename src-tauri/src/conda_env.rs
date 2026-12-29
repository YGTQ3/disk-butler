//! conda 环境总览（高级功能 · 只读 + 官方命令清理包缓存）。
//! 只读扫描本机 conda（常见默认安装位置）的环境列表、每个环境的大小 / Python 版本 / 包数 / 最近改动，
//! 以及 pkgs 包缓存目录（含 `conda clean --all --json --dry-run` 只读估算可清项）。
//! 清理只走 conda 官方命令 `conda clean --all`，绝不直接删环境或 pkgs 里的任何文件。
//! 信任边界：清理命令不接受任何路径参数，每次重新定位 conda 与 pkgs 目录。

use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CondaEnvInfo {
    pub name: String,
    pub is_base: bool,
    pub path: String,
    pub size_bytes: u64,
    pub file_count: u64,
    pub python_version: String,
    pub package_count: u32,
    pub last_changed: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CondaPkgs {
    pub path: String,
    pub size_bytes: u64,
    pub package_dir_count: u32,
    pub reclaimable_bytes: u64,
    pub tarball_count: u32,
    pub tarball_bytes: u64,
    pub package_count: u32,
    pub package_bytes: u64,
    pub index_cache_count: u32,
    pub tempfile_count: u32,
    pub logfile_count: u32,
    pub dry_run_ok: bool,
    pub dry_run_error: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CondaEnvScan {
    pub available: bool,
    pub conda_path: String,
    pub conda_version: String,
    pub base_dir: String,
    pub envs: Vec<CondaEnvInfo>,
    pub envs_total_bytes: u64,
    pub pkgs: Option<CondaPkgs>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CondaCleanReport {
    pub freed: u64,
    pub pkgs_before: u64,
    pub pkgs_after: u64,
    pub conda_path: String,
}

/// `conda clean --json --dry-run` 解析后的只读估算。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct DryRunStats {
    reclaimable_bytes: u64,
    tarball_count: u32,
    tarball_bytes: u64,
    package_count: u32,
    package_bytes: u64,
    index_cache_count: u32,
    tempfile_count: u32,
    logfile_count: u32,
}

// ---------- 路径定位 ----------

/// 固定的 conda 候选安装根（按顺序取第一个存在 `Scripts\conda.exe` 的）。
fn candidate_bases() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(p) = std::env::var_os("USERPROFILE") {
        let p = PathBuf::from(p);
        out.push(p.join("miniconda3"));
        out.push(p.join("anaconda3"));
    }
    if let Some(p) = std::env::var_os("LOCALAPPDATA") {
        let p = PathBuf::from(p);
        out.push(p.join("miniconda3"));
        out.push(p.join("anaconda3"));
    }
    if let Some(p) = std::env::var_os("ProgramData") {
        let p = PathBuf::from(p);
        out.push(p.join("miniconda3"));
        out.push(p.join("anaconda3"));
    }
    out
}

/// base_dir = conda.exe 的父目录（Scripts）的上一级。
fn base_dir_from_exe(exe: &Path) -> Option<PathBuf> {
    exe.parent()?.parent().map(|p| p.to_path_buf())
}

fn locate_conda_in(candidates: &[PathBuf]) -> Option<(PathBuf, PathBuf)> {
    for base in candidates {
        let exe = base.join("Scripts").join("conda.exe");
        if exe.is_file() {
            let derived = base_dir_from_exe(&exe).unwrap_or_else(|| base.clone());
            return Some((exe, derived));
        }
    }
    None
}

fn locate_conda() -> Option<(PathBuf, PathBuf)> {
    locate_conda_in(&candidate_bases())
}

fn normalized_path(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

// ---------- 外部命令 ----------

fn run_conda(exe: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new(exe)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
}

/// 从可能带额外输出的文本里取出 JSON 对象片段。
fn extract_json(s: &str) -> Option<&str> {
    let start = s.find('{')?;
    let end = s.rfind('}')?;
    if end <= start {
        return None;
    }
    Some(&s[start..=end])
}

fn tail_of(s: &str, max_chars: usize) -> String {
    let compact = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = compact.chars().collect();
    if chars.len() <= max_chars {
        compact
    } else {
        chars[chars.len() - max_chars..].iter().collect()
    }
}

/// `conda --version` 输出 `conda 26.5.3` → 取 `26.5.3`。
fn parse_conda_version(s: &str) -> String {
    for line in s.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("conda ") {
            return rest.split_whitespace().next().unwrap_or("").to_string();
        }
        return line.split_whitespace().last().unwrap_or("").to_string();
    }
    String::new()
}

// ---------- JSON 解析（纯函数） ----------

/// 解析 `conda env list --json` → 环境根路径列表。
fn parse_env_list_json(s: &str) -> Option<Vec<String>> {
    let body = extract_json(s)?;
    let v: Value = serde_json::from_str(body).ok()?;
    let arr = v.get("envs")?.as_array()?;
    Some(
        arr.iter()
            .filter_map(|x| x.as_str())
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect(),
    )
}

fn pkgs_dirs_total_count(v: Option<&Value>) -> u32 {
    v.and_then(|x| x.get("pkgs_dirs"))
        .and_then(|x| x.as_object())
        .map(|m| {
            m.values()
                .filter_map(|arr| arr.as_array().map(|a| a.len() as u32))
                .fold(0u32, |acc, n| acc.saturating_add(n))
        })
        .unwrap_or(0)
}

fn total_size_of(v: Option<&Value>) -> u64 {
    v.and_then(|x| x.get("total_size"))
        .and_then(|x| x.as_u64())
        .unwrap_or(0)
}

fn array_len_of(v: Option<&Value>, key: &str) -> u32 {
    v.and_then(|x| x.get(key))
        .and_then(|x| x.as_array())
        .map(|a| a.len().min(u32::MAX as usize) as u32)
        .unwrap_or(0)
}

/// 解析 `conda clean --all --json --dry-run` 输出。
fn parse_dry_run_json(s: &str) -> Result<DryRunStats, String> {
    let body = extract_json(s).ok_or_else(|| "conda 返回内容无法解析".to_string())?;
    let v: Value = serde_json::from_str(body).map_err(|_| "conda 返回内容无法解析".to_string())?;
    if v.get("success").and_then(|x| x.as_bool()) != Some(true) {
        let reason = v
            .get("error")
            .and_then(|x| x.as_str())
            .unwrap_or("conda 返回失败");
        return Err(reason.to_string());
    }
    let tarballs = v.get("tarballs");
    let packages = v.get("packages");
    let tarball_bytes = total_size_of(tarballs);
    let package_bytes = total_size_of(packages);
    Ok(DryRunStats {
        reclaimable_bytes: tarball_bytes.saturating_add(package_bytes),
        tarball_count: pkgs_dirs_total_count(tarballs),
        tarball_bytes,
        package_count: pkgs_dirs_total_count(packages),
        package_bytes,
        index_cache_count: array_len_of(v.get("index_cache"), "files"),
        tempfile_count: array_len_of(Some(&v), "tempfiles"),
        logfile_count: array_len_of(Some(&v), "logfiles"),
    })
}

/// 核对 `conda clean --all --json --yes` 的执行结果：退出码 + 输出 JSON 的 success。
fn verify_clean_output(stdout: &str, stderr: &str, code: Option<i32>) -> Result<(), String> {
    if code != Some(0) {
        let tail = tail_of(&format!("{} {}", stdout, stderr), 300);
        let code = code.unwrap_or(-1);
        return Err(if tail.is_empty() {
            format!("conda 清理失败（退出码 {}）", code)
        } else {
            format!("conda 清理失败（退出码 {}）：{}", code, tail)
        });
    }
    let Some(body) = extract_json(stdout) else {
        return Err(format!(
            "conda 清理返回内容无法解析：{}",
            tail_of(stdout, 300)
        ));
    };
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return Err(format!(
            "conda 清理返回内容无法解析：{}",
            tail_of(stdout, 300)
        ));
    };
    if v.get("success").and_then(|x| x.as_bool()) != Some(true) {
        let reason = v
            .get("error")
            .and_then(|x| x.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| tail_of(&format!("{} {}", stdout, stderr), 300));
        return Err(format!("conda 清理失败：{}", reason));
    }
    Ok(())
}

// ---------- 目录大小 / 环境元信息 ----------

fn mtime_secs(md: &std::fs::Metadata) -> Option<u64> {
    md.modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

/// 递归统计目录内文件总字节数与文件数；`exclude_top` 中的顶层子目录名（大小写不敏感）整棵跳过。
fn dir_stats(root: &Path, exclude_top: &[&str]) -> (u64, u64) {
    let mut bytes = 0u64;
    let mut files = 0u64;
    let Ok(read) = std::fs::read_dir(root) else {
        return (0, 0);
    };
    for e in read.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if exclude_top
                .iter()
                .any(|x| e.file_name().to_string_lossy().eq_ignore_ascii_case(x))
            {
                continue;
            }
            let (b, f) = dir_stats(&e.path(), &[]);
            bytes = bytes.saturating_add(b);
            files = files.saturating_add(f);
        } else if ft.is_file() {
            if let Ok(md) = e.metadata() {
                bytes = bytes.saturating_add(md.len());
                files = files.saturating_add(1);
            }
        }
    }
    (bytes, files)
}

fn dir_stats_all(root: &Path) -> (u64, u64) {
    dir_stats(root, &[])
}

/// 从 `conda-meta/python-*.json` 读 Python 版本；找不到返回空串。
fn read_python_version(env_dir: &Path) -> String {
    let Ok(read) = std::fs::read_dir(env_dir.join("conda-meta")) else {
        return String::new();
    };
    let mut candidates: Vec<PathBuf> = Vec::new();
    for e in read.flatten() {
        let is_file = e.file_type().map(|t| t.is_file()).unwrap_or(false);
        if !is_file {
            continue;
        }
        let low = e.file_name().to_string_lossy().to_lowercase();
        if low.starts_with("python-") && low.ends_with(".json") {
            candidates.push(e.path());
        }
    }
    candidates.sort();
    for p in candidates {
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        let text = text.trim_start_matches('\u{feff}');
        if let Ok(v) = serde_json::from_str::<Value>(text) {
            if let Some(ver) = v.get("version").and_then(|x| x.as_str()) {
                let ver = ver.trim();
                if !ver.is_empty() {
                    return ver.to_string();
                }
            }
        }
    }
    String::new()
}

/// `conda-meta/*.json` 个数（conda 安装的包清单）。
fn count_meta_packages(env_dir: &Path) -> u32 {
    let Ok(read) = std::fs::read_dir(env_dir.join("conda-meta")) else {
        return 0;
    };
    let n = read
        .flatten()
        .filter(|e| {
            e.file_type().map(|t| t.is_file()).unwrap_or(false)
                && e.file_name()
                    .to_string_lossy()
                    .to_lowercase()
                    .ends_with(".json")
        })
        .count();
    n.min(u32::MAX as usize) as u32
}

/// 最近改动：优先 `conda-meta/history` 的 mtime，其次环境目录 mtime，再不行 0。
fn env_last_changed(env_dir: &Path) -> u64 {
    let history = env_dir.join("conda-meta").join("history");
    let t = std::fs::metadata(&history)
        .ok()
        .and_then(|m| mtime_secs(&m))
        .unwrap_or(0);
    if t > 0 {
        return t;
    }
    std::fs::metadata(env_dir)
        .ok()
        .and_then(|m| mtime_secs(&m))
        .unwrap_or(0)
}

fn env_info(path: &Path, is_base: bool) -> CondaEnvInfo {
    let name = if is_base {
        "base".to_string()
    } else {
        path.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    };
    let (size_bytes, file_count) = if is_base {
        // base 必须排除顶层 pkgs 与 envs（避免与包缓存/命名环境重复计数）
        dir_stats(path, &["pkgs", "envs"])
    } else {
        dir_stats_all(path)
    };
    CondaEnvInfo {
        name,
        is_base,
        path: path.to_string_lossy().to_string(),
        size_bytes,
        file_count,
        python_version: read_python_version(path),
        package_count: count_meta_packages(path),
        last_changed: env_last_changed(path),
    }
}

fn fallback_env_paths(base_dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![base_dir.to_path_buf()];
    if let Ok(read) = std::fs::read_dir(base_dir.join("envs")) {
        let mut envs: Vec<PathBuf> = read
            .flatten()
            .filter(|e| {
                e.file_type()
                    .map(|t| t.is_dir() && !t.is_symlink())
                    .unwrap_or(false)
            })
            .map(|e| e.path())
            .collect();
        envs.sort();
        out.extend(envs);
    }
    out
}

fn list_env_paths(exe: &Path, base_dir: &Path) -> Vec<PathBuf> {
    if let Ok(out) = run_conda(exe, &["env", "list", "--json"]) {
        if out.status.success() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            if let Some(list) = parse_env_list_json(&stdout) {
                if !list.is_empty() {
                    return list.into_iter().map(PathBuf::from).collect();
                }
            }
        }
    }
    fallback_env_paths(base_dir)
}

fn count_pkgs_subdirs(pkgs_dir: &Path) -> u32 {
    let Ok(read) = std::fs::read_dir(pkgs_dir) else {
        return 0;
    };
    let n = read
        .flatten()
        .filter(|e| {
            let Ok(ft) = e.file_type() else { return false };
            if !ft.is_dir() || ft.is_symlink() {
                return false;
            }
            !e.file_name().to_string_lossy().eq_ignore_ascii_case("cache")
        })
        .count();
    n.min(u32::MAX as usize) as u32
}

fn run_dry_run(exe: &Path) -> Result<DryRunStats, String> {
    let out = run_conda(exe, &["clean", "--all", "--json", "--dry-run"])
        .map_err(|e| format!("无法运行 conda：{}", e))?;
    if !out.status.success() {
        return Err(format!(
            "conda dry-run 失败（退出码 {}）",
            out.status.code().unwrap_or(-1)
        ));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_dry_run_json(&stdout)
}

fn scan_pkgs(exe: &Path, pkgs_dir: &Path) -> CondaPkgs {
    let (size_bytes, _) = dir_stats_all(pkgs_dir);
    let package_dir_count = count_pkgs_subdirs(pkgs_dir);
    let base = CondaPkgs {
        path: pkgs_dir.to_string_lossy().to_string(),
        size_bytes,
        package_dir_count,
        reclaimable_bytes: 0,
        tarball_count: 0,
        tarball_bytes: 0,
        package_count: 0,
        package_bytes: 0,
        index_cache_count: 0,
        tempfile_count: 0,
        logfile_count: 0,
        dry_run_ok: false,
        dry_run_error: String::new(),
    };
    match run_dry_run(exe) {
        Ok(d) => CondaPkgs {
            reclaimable_bytes: d.reclaimable_bytes,
            tarball_count: d.tarball_count,
            tarball_bytes: d.tarball_bytes,
            package_count: d.package_count,
            package_bytes: d.package_bytes,
            index_cache_count: d.index_cache_count,
            tempfile_count: d.tempfile_count,
            logfile_count: d.logfile_count,
            dry_run_ok: true,
            dry_run_error: String::new(),
            ..base
        },
        Err(e) => CondaPkgs {
            dry_run_error: e,
            ..base
        },
    }
}

// ---------- 对外接口 ----------

/// 只读扫描本机 conda 环境与包缓存；没找到 conda 返回 `available=false`（不报错）。
pub fn scan() -> CondaEnvScan {
    let Some((exe, base_dir)) = locate_conda() else {
        return CondaEnvScan {
            available: false,
            conda_path: String::new(),
            conda_version: String::new(),
            base_dir: String::new(),
            envs: Vec::new(),
            envs_total_bytes: 0,
            pkgs: None,
        };
    };

    let conda_version = run_conda(&exe, &["--version"])
        .ok()
        .map(|o| parse_conda_version(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();

    let env_paths = list_env_paths(&exe, &base_dir);
    let base_norm = normalized_path(&base_dir.to_string_lossy());
    let mut seen: HashSet<String> = HashSet::new();
    let mut envs: Vec<CondaEnvInfo> = Vec::new();
    for p in env_paths {
        if !p.is_dir() {
            continue;
        }
        let norm = normalized_path(&p.to_string_lossy());
        let is_base = norm == base_norm;
        if !seen.insert(norm) {
            continue;
        }
        envs.push(env_info(&p, is_base));
    }
    envs.sort_by(|a, b| {
        b.is_base
            .cmp(&a.is_base)
            .then_with(|| a.name.cmp(&b.name))
    });
    let envs_total_bytes = envs
        .iter()
        .fold(0u64, |acc, e| acc.saturating_add(e.size_bytes));

    let pkgs_dir = base_dir.join("pkgs");
    let pkgs = if pkgs_dir.is_dir() {
        Some(scan_pkgs(&exe, &pkgs_dir))
    } else {
        None
    };

    CondaEnvScan {
        available: true,
        conda_path: exe.to_string_lossy().to_string(),
        conda_version,
        base_dir: base_dir.to_string_lossy().to_string(),
        envs,
        envs_total_bytes,
        pkgs,
    }
}

/// 用 conda 官方命令清理包缓存（`conda clean --all --json --yes`），返回清理前后 pkgs 目录大小。
pub fn clean() -> Result<CondaCleanReport, String> {
    let (exe, base_dir) = locate_conda().ok_or_else(|| "未检测到 conda".to_string())?;
    let pkgs_dir = base_dir.join("pkgs");
    if !pkgs_dir.is_dir() {
        return Err("没找到 conda 的 pkgs 包缓存目录".to_string());
    }
    let pkgs_before = dir_stats_all(&pkgs_dir).0;
    let out = run_conda(&exe, &["clean", "--all", "--json", "--yes"])
        .map_err(|e| format!("无法运行 conda：{}", e))?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    verify_clean_output(&stdout, &stderr, out.status.code())?;
    let pkgs_after = dir_stats_all(&pkgs_dir).0;
    Ok(CondaCleanReport {
        freed: pkgs_before.saturating_sub(pkgs_after),
        pkgs_before,
        pkgs_after,
        conda_path: exe.to_string_lossy().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("db-conda-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn parses_conda_version() {
        assert_eq!(parse_conda_version("conda 26.5.3\n"), "26.5.3");
        assert_eq!(parse_conda_version("conda 24.1.2\r\n"), "24.1.2");
        assert_eq!(parse_conda_version(""), "");
    }

    #[test]
    fn derives_base_dir_from_exe() {
        let p = Path::new(r"C:\Users\u\miniconda3\Scripts\conda.exe");
        assert_eq!(
            base_dir_from_exe(p).unwrap(),
            PathBuf::from(r"C:\Users\u\miniconda3")
        );
        assert!(base_dir_from_exe(Path::new("conda.exe")).is_none());
    }

    #[test]
    fn locates_first_existing_conda() {
        let base = unique_dir("locate");
        let a = base.join("miniconda3");
        let b = base.join("anaconda3");
        std::fs::create_dir_all(b.join("Scripts")).unwrap();
        std::fs::write(b.join("Scripts").join("conda.exe"), b"x").unwrap();

        let found = locate_conda_in(&[a.clone(), b.clone()]).unwrap();
        assert_eq!(found.0, b.join("Scripts").join("conda.exe"));
        assert_eq!(found.1, b);
        assert!(locate_conda_in(&[a]).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn parses_env_list_json() {
        let s = r#"{"envs":["C:\\Users\\u\\miniconda3","C:\\Users\\u\\miniconda3\\envs\\foo"]}"#;
        assert_eq!(
            parse_env_list_json(s).unwrap(),
            vec![
                "C:\\Users\\u\\miniconda3".to_string(),
                "C:\\Users\\u\\miniconda3\\envs\\foo".to_string()
            ]
        );
        assert!(parse_env_list_json("not json").is_none());
        assert!(parse_env_list_json(r#"{"foo":1}"#).is_none());
    }

    #[test]
    fn parses_dry_run_json() {
        let s = r#"{"success":true,"tarballs":{"total_size":36800,"pkgs_dirs":{"C:\\mc\\pkgs":["a.tar.bz2","b.conda"]}},"index_cache":{"files":["x.json"]},"packages":{"total_size":1024,"pkgs_dirs":{"C:\\mc\\pkgs":["pkg1","pkg2"]}},"tempfiles":[],"logfiles":["l1"]}"#;
        let d = parse_dry_run_json(s).unwrap();
        assert_eq!(d.reclaimable_bytes, 36_800 + 1_024);
        assert_eq!(d.tarball_count, 2);
        assert_eq!(d.tarball_bytes, 36_800);
        assert_eq!(d.package_count, 2);
        assert_eq!(d.package_bytes, 1_024);
        assert_eq!(d.index_cache_count, 1);
        assert_eq!(d.tempfile_count, 0);
        assert_eq!(d.logfile_count, 1);
        assert!(parse_dry_run_json(r#"{"success":false}"#).is_err());
        assert!(parse_dry_run_json("oops").is_err());
    }

    #[test]
    fn verifies_clean_output() {
        assert!(verify_clean_output(r#"{"success":true}"#, "", Some(0)).is_ok());
        let e = verify_clean_output("", "boom", Some(1)).unwrap_err();
        assert!(e.contains("退出码 1"));
        assert!(verify_clean_output("not json", "", Some(0)).is_err());
        assert!(verify_clean_output(r#"{"success":false}"#, "", Some(0)).is_err());
    }

    #[test]
    fn dir_stats_excludes_top_level_dirs_when_asked() {
        let base = unique_dir("stats");
        std::fs::create_dir_all(base.join("pkgs")).unwrap();
        std::fs::create_dir_all(base.join("envs").join("x")).unwrap();
        std::fs::create_dir_all(base.join("Lib")).unwrap();
        std::fs::write(base.join("pkgs").join("big.bin"), vec![0u8; 100]).unwrap();
        std::fs::write(base.join("envs").join("x").join("e.bin"), vec![0u8; 50]).unwrap();
        std::fs::write(base.join("Lib").join("a.py"), vec![0u8; 10]).unwrap();
        std::fs::write(base.join("python.exe"), vec![0u8; 7]).unwrap();

        let (bytes, files) = dir_stats(&base, &["pkgs", "envs"]);
        assert_eq!(bytes, 17);
        assert_eq!(files, 2);

        let (bytes_all, files_all) = dir_stats(&base, &[]);
        assert_eq!(bytes_all, 167);
        assert_eq!(files_all, 4);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn env_info_reads_python_version_and_meta() {
        let base = unique_dir("env");
        let meta = base.join("conda-meta");
        std::fs::create_dir_all(&meta).unwrap();
        std::fs::write(
            meta.join("python-3.12.13-0.json"),
            br#"{"name":"python","version":"3.12.13"}"#,
        )
        .unwrap();
        std::fs::write(
            meta.join("python_abi-3.12-0.json"),
            br#"{"name":"python_abi","version":"9.9"}"#,
        )
        .unwrap();
        std::fs::write(meta.join("numpy-1.0-0.json"), br#"{"name":"numpy"}"#).unwrap();
        std::fs::write(meta.join("history"), b"==> 2026-07-08 <==\n").unwrap();
        std::fs::write(base.join("file.bin"), vec![0u8; 12]).unwrap();

        let info = env_info(&base, true);
        assert_eq!(info.name, "base");
        assert!(info.is_base);
        // 文件数 = 4 个 conda-meta 文件 + 1 个环境文件（大小含 conda-meta 自身，仅排除顶层 pkgs/envs）
        assert!(info.size_bytes > 12);
        assert_eq!(info.file_count, 5);
        assert_eq!(info.python_version, "3.12.13");
        assert_eq!(info.package_count, 3);
        assert!(info.last_changed > 0);

        let named = env_info(&base, false);
        assert_eq!(
            named.name,
            base.file_name().unwrap().to_string_lossy().to_string()
        );
        assert!(!named.is_base);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn scan_struct_serializes_camel_case() {
        let scan = CondaEnvScan {
            available: false,
            conda_path: String::new(),
            conda_version: String::new(),
            base_dir: String::new(),
            envs: Vec::new(),
            envs_total_bytes: 0,
            pkgs: None,
        };
        let json = serde_json::to_string(&scan).unwrap();
        assert!(json.contains("envsTotalBytes"));
        assert!(json.contains("condaPath"));
        assert!(json.contains("\"available\":false"));
    }
}
