//! 一键清理引擎：白名单制。
//! 只清理经过验证安全的目录；每一项都向用户说明「这是什么、删了会怎样」。
//! 前端只能传回条目 id，实际路径始终由本模块重新解析，杜绝任意路径删除。

use jwalk::WalkDir;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathDetail {
    pub path: String,
    pub size: u64,
    /// true = 该路径是单个文件（清理时删文件本身），false = 目录（清理时只删目录内容、保留目录）
    pub is_file: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupItem {
    pub id: String,
    pub name: String,
    /// 这是什么
    pub description: String,
    /// 删了会怎样
    pub impact: String,
    /// 将被清理的具体路径及各自大小（详情透明化）
    pub paths: Vec<PathDetail>,
    pub size: u64,
    /// "safe" | "caution"
    pub safety: String,
    /// 清理策略分型："junk" 垃圾残留 | "cache" 性能缓存 | "data" 数据类
    pub kind: String,
    /// 占用相对磁盘剩余空间微不足道，不值得动
    pub negligible: bool,
    pub default_checked: bool,
}

/// 清理页扫描结果：项目列表 + 磁盘空间水位（前端据此展示缓存策略提示）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupScan {
    pub items: Vec<CleanupItem>,
    pub free: u64,
    pub space_tight: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemResult {
    pub id: String,
    pub name: String,
    pub freed: u64,
    /// 被占用而跳过的文件数（正在运行的程序持有）
    pub skipped: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupReport {
    pub results: Vec<ItemResult>,
    pub total_freed: u64,
    pub free_before: u64,
    pub free_after: u64,
}

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from)
}

fn dir_size(path: &Path) -> u64 {
    if !path.exists() {
        return 0;
    }
    WalkDir::new(path)
        .skip_hidden(false)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| e.metadata().map(|m| m.len()).unwrap_or(0))
        .sum()
}

/// 删除目录「内容」（保留目录本身）。返回跳过的文件/目录数，被占用的自动跳过。
fn delete_contents(path: &Path) -> u64 {
    let mut skipped = 0u64;
    let Ok(read) = std::fs::read_dir(path) else {
        return 1;
    };
    for entry in read.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if std::fs::remove_dir_all(&p).is_err() {
                // 整体删除失败：深入删除能删的部分，剩余计为跳过
                skipped += delete_contents(&p);
                if std::fs::remove_dir(&p).is_err() {
                    skipped += 1;
                }
            }
        } else if std::fs::remove_file(&p).is_err() {
            skipped += 1;
        }
    }
    skipped
}

// ---------- 回收站（Windows Shell API） ----------

fn recycle_bin_size() -> u64 {
    use windows_sys::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};
    unsafe {
        let mut info = SHQUERYRBINFO {
            cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
            i64Size: 0,
            i64NumItems: 0,
        };
        let hr = SHQueryRecycleBinW(std::ptr::null(), &mut info);
        if hr == 0 {
            info.i64Size as u64
        } else {
            0
        }
    }
}

fn empty_recycle_bin() -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::{
        SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND,
    };
    unsafe {
        let hr = SHEmptyRecycleBinW(
            std::ptr::null_mut(),
            std::ptr::null(),
            SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
        );
        // S_OK=0；回收站本来就空时部分系统返回 E_UNEXPECTED，同样视作成功
        if hr == 0 || recycle_bin_size() == 0 {
            Ok(())
        } else {
            Err(format!("清空回收站失败 (HRESULT=0x{:08X})", hr))
        }
    }
}

// ---------- 白名单定义 ----------

struct Candidate {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    impact: &'static str,
    safety: &'static str,
    paths: Vec<PathBuf>,
}

/// 注册表卸载表中 WPS Office 当前安装版本（如 "12.1.0.26895"）。
/// 查不到、或多处记录版本不一致（歧义）时返回 None——此时宁可不提供旧版本清理项。
fn wps_installed_version() -> Option<String> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;
    let hives: [(winreg::HKEY, &str); 3] = [
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
    ];
    let mut found: Option<String> = None;
    for (hive, path) in hives {
        let Ok(key) = RegKey::predef(hive).open_subkey(path) else { continue };
        for sub in key.enum_keys().flatten() {
            let Ok(k) = key.open_subkey(&sub) else { continue };
            let Ok(name) = k.get_value::<String, _>("DisplayName") else { continue };
            if !name.contains("WPS Office") {
                continue;
            }
            let Ok(ver) = k.get_value::<String, _>("DisplayVersion") else { continue };
            let ver = ver.trim().to_string();
            if ver.is_empty() {
                continue;
            }
            match &found {
                Some(v) if *v != ver => return None,
                _ => found = Some(ver),
            }
        }
    }
    found
}

/// 从 WPS Office 目录下的子目录名中挑出「非当前版本」的版本目录（升级残留）。
/// 以注册表安装版本为锚点：当前版本目录必须存在于列表中，否则说明目录结构与
/// 注册表对不上（可能是绿色版/异常安装），返回空——宁可不清。
/// 只认纯版本号命名（如 12.1.0.26375），其余目录名一律不碰。
fn wps_stale_version_dirs(dir_names: &[String], installed: &str) -> Vec<String> {
    fn is_version_name(s: &str) -> bool {
        !s.is_empty()
            && s.split('.').count() >= 2
            && s.split('.')
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    }
    if !dir_names.iter().any(|d| d == installed) {
        return Vec::new();
    }
    dir_names
        .iter()
        .filter(|d| is_version_name(d) && d.as_str() != installed)
        .cloned()
        .collect()
}

/// Chromium 缓存指纹：同级目录下 Cache 与 (Code Cache 或 GPUCache) 并存才认定——
/// 单独一个 "Cache" 命名太泛（可能是应用自定义数据），不认。
/// 命中后只点名标准可重建缓存子目录，绝不返回同级的其他目录（账号/配置/聊天数据）。
fn chromium_cache_dirs(dir: &Path) -> Vec<PathBuf> {
    let cache = dir.join("Cache");
    if !cache.is_dir() {
        return Vec::new();
    }
    if !dir.join("Code Cache").is_dir() && !dir.join("GPUCache").is_dir() {
        return Vec::new();
    }
    let mut out = vec![cache];
    for sub in ["Code Cache", "GPUCache", "DawnCache", "ShaderCache"] {
        let p = dir.join(sub);
        if p.is_dir() {
            out.push(p);
        }
    }
    out
}

/// 扫描 LOCALAPPDATA/APPDATA 顶层目录的 Electron 应用缓存（指纹见 chromium_cache_dirs）。
/// 下探两级：顶层目录自身（如 taobao）+ 一级子目录（如千牛的多实例编号目录）。
/// 排除名单：已有专项规则的（防重复计数）+ 聊天数据同树的 Tencent 系（观察名单永久拒绝）。
fn collect_electron_caches(root: &Path, out: &mut Vec<PathBuf>) {
    fn excluded(name: &str) -> bool {
        let n = name.to_lowercase();
        n.starts_with("dingtalk")
            || matches!(
                n.as_str(),
                "microsoft"
                    | "google"
                    | "360chrome"
                    | "360chromex"
                    | "360se6"
                    | "code"
                    | "jianyingpro"
                    | "meitu"
                    | "com.diskbutler.app"
                    | "temp"
                    | "packages"
                    | "tencent"
            )
    }
    let Ok(read) = std::fs::read_dir(root) else { return };
    for e in read.flatten() {
        let top = e.path();
        if !top.is_dir() {
            continue;
        }
        if excluded(&e.file_name().to_string_lossy()) {
            continue;
        }
        out.extend(chromium_cache_dirs(&top));
        if let Ok(subs) = std::fs::read_dir(&top) {
            for s in subs.flatten() {
                let sp = s.path();
                if sp.is_dir() {
                    out.extend(chromium_cache_dirs(&sp));
                }
            }
        }
    }
}

/// PowerPoint 自动保存临时副本（`%APPDATA%\Microsoft\PowerPoint\*.tmp`）的最低年龄门槛：
/// 只列入超过 30 天没修改过的旧副本，正在编辑/刚崩溃待恢复的近期文件一律不碰。
const POWERPOINT_TMP_MIN_AGE_DAYS: u64 = 30;

/// 判断一个文件名/修改时间是否属于「可清理的 PowerPoint 旧临时副本」。
/// 只看扩展名 `.tmp` 和年龄门槛；取不到修改时间、或修改时间晚于当前时间 → 不列入（宁漏报不误报）。
fn powerpoint_tmp_is_stale(name: &str, modified: Option<SystemTime>, now: SystemTime) -> bool {
    let is_tmp = Path::new(name)
        .extension()
        .map(|e| e.eq_ignore_ascii_case("tmp"))
        .unwrap_or(false);
    if !is_tmp {
        return false;
    }
    let Some(mtime) = modified else { return false };
    match now.duration_since(mtime) {
        Ok(age) => age >= Duration::from_secs(POWERPOINT_TMP_MIN_AGE_DAYS * 24 * 3600),
        Err(_) => false,
    }
}

/// 枚举 PowerPoint 数据目录顶层超过门槛的 `.tmp` 文件（不递归，子目录和符号链接跳过）。
fn stale_powerpoint_tmps(dir: &Path, now: SystemTime) -> Vec<PathBuf> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = read
        .flatten()
        .filter(|e| {
            let Ok(ft) = e.file_type() else { return false };
            if !ft.is_file() {
                return false;
            }
            let modified = e.metadata().ok().and_then(|m| m.modified().ok());
            powerpoint_tmp_is_stale(&e.file_name().to_string_lossy(), modified, now)
        })
        .map(|e| e.path())
        .collect();
    out.sort();
    out
}

/// 组装候选清理项。路径全部由环境变量动态解析。
fn candidates() -> Vec<Candidate> {
    let local = env_path("LOCALAPPDATA");
    let roaming = env_path("APPDATA");
    let mut out: Vec<Candidate> = Vec::new();

    if let Some(local) = &local {
        out.push(Candidate {
            id: "temp",
            name: "临时文件 (Temp)",
            description: "各种程序运行时产生的临时文件，Windows 不会主动清空。",
            impact: "没有影响。正在使用的文件会自动跳过，不会影响正在运行的程序。",
            safety: "safe",
            paths: vec![local.join("Temp")],
        });
        out.push(Candidate {
            id: "npm-cache",
            name: "npm 缓存",
            description: "Node.js 包管理器下载的安装包缓存。",
            impact: "没有影响。以后安装依赖时会按需重新下载。",
            safety: "safe",
            // 默认在 LOCALAPPDATA；部分环境把缓存目录配在 %APPDATA%\npm-cache（_cacache）。
            // 三样本佐证：0813-2120 首见 roaming _cacache / 0821-0905 14.5M / 1006-1648 1039M。
            paths: {
                let mut v = vec![local.join("npm-cache")];
                if let Some(r) = &roaming {
                    let rc = r.join("npm-cache");
                    if rc.exists() {
                        v.push(rc);
                    }
                }
                v
            },
        });
        out.push(Candidate {
            id: "pip-cache",
            name: "pip 缓存",
            description: "Python 包管理器下载的安装包缓存。",
            impact: "没有影响。以后安装依赖时会按需重新下载。",
            safety: "safe",
            paths: vec![local.join("pip").join("cache")],
        });

        // Flutter/Dart 包缓存（Pub Cache）：`flutter pub get`/`dart pub get` 会自动重新拉取，
        // 与 npm/pip/maven/cargo 同型包缓存。双样本佐证：0824-0011 270M / 1006-1648 675M。
        out.push(Candidate {
            id: "pub-cache",
            name: "Flutter/Dart 包缓存",
            description: "Flutter/Dart 项目下载的依赖包缓存（你的代码和项目不在这里）。",
            impact: "没有影响。下次运行 flutter pub get 时会自动重新下载。",
            safety: "safe",
            paths: vec![local.join("Pub").join("Cache")],
        });

        // 各软件更新包残留：LOCALAPPDATA 下 *-updater 目录
        if let Ok(read) = std::fs::read_dir(local) {
            let updaters: Vec<PathBuf> = read
                .flatten()
                .filter(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .to_lowercase()
                        .ends_with("-updater")
                        && e.path().is_dir()
                })
                .map(|e| e.path())
                .collect();
            if !updaters.is_empty() {
                out.push(Candidate {
                    id: "updaters",
                    name: "软件更新包残留",
                    description: "各软件下载的旧版本更新安装包（*-updater 目录）。",
                    impact: "没有影响。软件需要更新时会重新下载；若某软件正提示“重启以完成更新”，建议先重启它再清理。",
                    safety: "safe",
                    paths: updaters,
                });
            }
        }

        // WPS 旧版本残留：升级后遗留的完整旧程序目录。
        // 以注册表安装版本为锚点（而非“保留最新版”——用户可能降级或回滚），
        // 查不到版本、或版本目录对不上时一律不提供，宁可漏清。
        if let Some(installed) = wps_installed_version() {
            let wps_root = local.join("Kingsoft").join("WPS Office");
            if let Ok(read) = std::fs::read_dir(&wps_root) {
                let names: Vec<String> = read
                    .flatten()
                    .filter(|e| e.path().is_dir())
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .collect();
                let stale = wps_stale_version_dirs(&names, &installed);
                if !stale.is_empty() {
                    out.push(Candidate {
                        id: "wps-old-versions",
                        name: "WPS 旧版本残留",
                        description: "WPS Office 升级后留下的旧版本程序文件（正在使用的版本不会列入）。",
                        impact: "没有影响。WPS 现在运行的是新版本，这些只是升级没删干净的旧程序。",
                        safety: "safe",
                        paths: stale.iter().map(|n| wps_root.join(n)).collect(),
                    });
                }
            }
        }

        // 浏览器缓存（仅 Cache/Code Cache/Service Worker 缓存目录，不碰账户、历史记录与 SW 注册数据 Database）
        let mut browser: Vec<PathBuf> = Vec::new();
        let mut bases = vec![
            local.join("Microsoft").join("Edge").join("User Data").join("Default"),
            local.join("Google").join("Chrome").join("User Data").join("Default"),
            local.join("360Chrome").join("Chrome").join("User Data").join("Default"),
            local.join("360ChromeX").join("Chrome").join("User Data").join("Default"),
            local.join("CentBrowser").join("User Data").join("Default"),
            local.join("Quark").join("User Data").join("Default"),
        ];
        if let Some(r) = &roaming {
            bases.push(r.join("360se6").join("User Data").join("Default"));
        }
        for base in bases {
            for sub in [
                "Cache",
                "Code Cache",
                "GPUCache",
                // Service Worker 的纯缓存子目录；Database 是 SW 注册数据，绝不碰
                "Service Worker\\CacheStorage",
                "Service Worker\\ScriptCache",
            ] {
                let p = base.join(sub);
                if p.exists() {
                    browser.push(p);
                }
            }
        }
        if !browser.is_empty() {
            out.push(Candidate {
                id: "browser-cache",
                name: "浏览器缓存 (Edge/Chrome/360系/夸克等)",
                description: "浏览器缓存的网页图片、脚本和网页应用的离线缓存（含 Service Worker 缓存），只清缓存，不碰账户、密码和历史记录。",
                impact: "几乎没有影响。常用网页首次打开会稍慢一点，网页应用的离线缓存会重新建立，浏览器使用中时部分文件会跳过。",
                safety: "safe",
                paths: browser,
            });
        }

        out.push(Candidate {
            id: "jetbrains-cache",
            name: "JetBrains IDE 索引缓存",
            description: "IDEA/PyCharm 等的代码索引缓存（配置和项目不在这里）。",
            impact: "打开项目后 IDE 需要重新建立索引，期间会变慢几分钟。不常用 IDE 可放心清。",
            safety: "caution",
            paths: vec![local.join("JetBrains")],
        });

        // 剪映缓存：素材/渲染缓存，草稿和工程文件不在此目录
        let jy = local.join("JianyingPro").join("User Data").join("Cache");
        if jy.exists() {
            out.push(Candidate {
                id: "jianying-cache",
                name: "剪映缓存",
                description: "剪映视频编辑器的素材与渲染缓存（草稿和工程文件不在这里）。",
                impact: "⚠ 已下载的云端素材需要重新下载，打开旧项目首次加载会变慢。正在剪片子时不建议清。",
                safety: "caution",
                paths: vec![jy],
            });
        }

        // Playwright 自动化浏览器内核：缺失时工具会提示/自动重新下载
        let mut pw: Vec<PathBuf> = Vec::new();
        for name in ["ms-playwright", "ms-playwright-go", "ms-playwright-mcp"] {
            let p = local.join(name);
            if p.exists() {
                pw.push(p);
            }
        }
        if !pw.is_empty() {
            out.push(Candidate {
                id: "playwright-browsers",
                name: "Playwright 测试浏览器内核",
                description: "自动化工具 Playwright 下载的独立浏览器（不写代码的电脑上一般没有这项）。",
                impact: "⚠ 下次运行自动化任务时需重新下载数百 MB 浏览器内核。不用自动化/AI 工具的可放心清。",
                safety: "caution",
                paths: pw,
            });
        }

        // 钉钉网页缓存：只点名 Chromium 网页缓存子目录（目录名带版本号如 DingTalk_133/108），不碰消息与文件。
        // 本机实证两种布局：新版在 `DingTalk_xxx\Default\` 下，旧版（如 DingTalk_108）直接平铺在顶层；
        // 旧版顶层与 Network(Cookie)/Local Storage/IndexedDB/databases/Session Storage 同层混存，
        // 故只能按名白名单点名网页缓存子目录，绝不能用“顶层所有子目录”的宽匹。
        let mut dd: Vec<PathBuf> = Vec::new();
        if let Ok(read) = std::fs::read_dir(local) {
            for e in read.flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if n.starts_with("dingtalk") && e.path().is_dir() {
                    // 新版在 Default\ 下、旧版平铺顶层：两处都只取下列标准网页缓存子目录。
                    for base in [e.path(), e.path().join("Default")] {
                        for sub in ["Cache", "Code Cache", "GPUCache", "DawnCache", "ShaderCache"] {
                            let p = base.join(sub);
                            if p.is_dir() {
                                dd.push(p);
                            }
                        }
                    }
                }
            }
        }
        if !dd.is_empty() {
            out.push(Candidate {
                id: "dingtalk-cache",
                name: "钉钉网页缓存",
                description: "钉钉内置浏览器的图片与脚本缓存（聊天记录和文件不在这里）。",
                impact: "几乎没有影响。钉钉里的页面首次打开会稍慢一点。",
                safety: "safe",
                paths: dd,
            });
        }

        // uv 缓存：Python 包管理器 uv 的下载缓存（同 npm/pip 同类）
        out.push(Candidate {
            id: "uv-cache",
            name: "uv 缓存",
            description: "Python 包管理器 uv 下载的安装包缓存。",
            impact: "没有影响。以后安装依赖时会按需重新下载。",
            safety: "safe",
            paths: vec![local.join("uv").join("cache")],
        });

        // 图形着色器缓存：完全可再生
        let mut gpu: Vec<PathBuf> = Vec::new();
        for p in [
            local.join("D3DSCache"),
            local.join("NVIDIA").join("DXCache"),
            local.join("NVIDIA").join("GLCache"),
            local.join("AMD").join("DxCache"),
            local.join("AMD").join("DxcCache"),
            local.join("AMD").join("GLCache"),
            local.join("AMD").join("Radeonsoftware").join("cache"),
            local.join("AMD").join("AMDRSSrcExt").join("cache"),
            local.join("AMD").join("PPC").join("temp"),
            local.join("Steam").join("htmlcache").join("ShaderCache"),
        ] {
            if p.exists() {
                gpu.push(p);
            }
        }
        if !gpu.is_empty() {
            out.push(Candidate {
                id: "gpu-cache",
                name: "显卡着色器缓存",
                description: "DirectX/显卡驱动的着色器编译缓存。",
                impact: "没有影响。游戏/应用首次启动时会自动重新生成，首次加载稍慢。",
                safety: "safe",
                paths: gpu,
            });
        }

        // 极限竞速：地平线4 内嵌浏览器(CEF)缓存：双样本佐证（20260819-1918 2.38G / 20260824-2116 1.68G）。
        // 游戏内商店/活动页的网页缓存，删后自动重建；存档在 Packages/steamapps，不在此。
        let forza_cef = local.join("ForzaHorizon4").join("cef").join("cache");
        if forza_cef.exists() {
            out.push(Candidate {
                id: "forza-cef-cache",
                name: "极限竞速地平线4 网页缓存",
                description: "极限竞速：地平线4 游戏内网页（商店/活动页）的缓存文件（存档不在这里）。",
                impact: "没有影响。游戏下次打开相关页面时会自动重新下载。",
                safety: "safe",
                paths: vec![forza_cef],
            });
        }

        // Android Studio 日志/临时文件：目录名带版本号（AndroidStudio2024.3），代码枚举
        let mut asl: Vec<PathBuf> = Vec::new();
        if let Ok(read) = std::fs::read_dir(local.join("Google")) {
            for e in read.flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if n.starts_with("androidstudio") && e.path().is_dir() {
                    for sub in ["log", "tmp"] {
                        let p = e.path().join(sub);
                        if p.exists() {
                            asl.push(p);
                        }
                    }
                }
            }
        }
        if !asl.is_empty() {
            out.push(Candidate {
                id: "androidstudio-logs",
                name: "Android Studio 日志与临时文件",
                description: "Android Studio 运行产生的日志和临时文件（项目和 SDK 不在这里）。",
                impact: "没有影响。需要时会自动重建。",
                safety: "safe",
                paths: asl,
            });
        }

        // 群晖 Synology Drive 客户端日志/临时文件（同步的文件不在此）
        let mut syn: Vec<PathBuf> = Vec::new();
        for p in [
            local.join("SynologyDrive").join("log"),
            local.join("SynologyDrive").join("temp"),
            local.join("SynologyDrive").join("data").join("tmp"),
        ] {
            if p.exists() {
                syn.push(p);
            }
        }
        if !syn.is_empty() {
            out.push(Candidate {
                id: "synology-logs",
                name: "Synology Drive 日志与临时文件",
                description: "群晖同步客户端的运行日志和临时文件（你同步的文件不在这里）。",
                impact: "没有影响。客户端会自动重建。",
                safety: "safe",
                paths: syn,
            });
        }

        out.push(Candidate {
            id: "crash-reports",
            name: "崩溃转储与错误报告",
            description: "程序崩溃时的现场快照和 Windows 错误报告存档，只对排查问题有用。",
            impact: "没有影响。除非你正在追查某个程序的崩溃原因。",
            safety: "safe",
            paths: vec![
                local.join("CrashDumps"),
                local.join("Microsoft").join("Windows").join("WER"),
            ],
        });

        // OneDrive 运行日志：纯日志，微软官方排障步骤即含删除该目录（OneDrive 会自动重建）。
        // 20260806 样本实证：%LOCALAPPDATA%\Microsoft\OneDrive\logs。
        let od_logs = local.join("Microsoft").join("OneDrive").join("logs");
        if od_logs.exists() {
            out.push(Candidate {
                id: "onedrive-logs",
                name: "OneDrive 日志",
                description: "OneDrive 云盘客户端的运行日志（你同步的文件不在这里）。",
                impact: "没有影响。OneDrive 会在运行中自动写新日志。",
                safety: "safe",
                paths: vec![od_logs],
            });
        }

        // 搜狗 PDF 运行日志：双样本佐证（123M → 1G），纯日志删了无影响。
        // 20260812 样本实证：%LOCALAPPDATA%\sogoupdf\log。
        let sogou_log = local.join("sogoupdf").join("log");
        if sogou_log.exists() {
            out.push(Candidate {
                id: "sogoupdf-logs",
                name: "搜狗 PDF 日志",
                description: "搜狗 PDF 阅读器的运行日志。",
                impact: "没有影响。软件运行时会自动写新日志。",
                safety: "safe",
                paths: vec![sogou_log],
            });
        }

        // 美图秀秀 PC 版缓存：双样本佐证（20260812 MTXXAgent+XiuXiu / 20260813 MTXXPCL+XiuXiu）。
        // MTXX = 美图秀秀；只点名 Cache/Temp 子目录，素材与用户作品不在其中。
        let mut meitu: Vec<PathBuf> = Vec::new();
        for p in [
            local.join("Meitu").join("MTXXAgent").join("Cache"),
            local.join("Meitu").join("MTXXPCL").join("Cache"),
            local.join("Meitu").join("XiuXiu").join("Cache"),
            local.join("Meitu").join("XiuXiu").join("Temp"),
        ] {
            if p.exists() {
                meitu.push(p);
            }
        }
        if !meitu.is_empty() {
            out.push(Candidate {
                id: "meitu-cache",
                name: "美图秀秀缓存",
                description: "美图秀秀 PC 版的运行缓存与临时文件（你的图片和作品不在这里）。",
                impact: "几乎没有影响。美图秀秀下次使用时会自动重建。",
                safety: "safe",
                paths: meitu,
            });
        }

        // 万兴 PDFelement 日志与临时文件：三样本佐证（20260813-0037/2257、20260812-1612）。
        // 版本目录名可变（PDFelement/9/10/11/12），扫描 PDFelement* 与 PDFThumbnail 前缀，
        // 只点名 Log/Temp 子目录，用户文档不在其中。
        let mut ws: Vec<PathBuf> = Vec::new();
        if let Some(r) = &roaming {
            let ws_root = r.join("Wondershare");
            if let Ok(read) = std::fs::read_dir(&ws_root) {
                for e in read.flatten() {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    if n.starts_with("pdfelement") || n.starts_with("pdfthumbnail") {
                        for sub in ["Log", "Temp"] {
                            let p = e.path().join(sub);
                            if p.exists() {
                                ws.push(p);
                            }
                        }
                    }
                }
            }
        }
        if !ws.is_empty() {
            out.push(Candidate {
                id: "wondershare-logs",
                name: "万兴 PDF 日志与临时文件",
                description: "万兴 PDFelement 等软件的运行日志和临时文件（你编辑的文档不在这里）。",
                impact: "没有影响。软件下次运行时会自动写新日志。",
                safety: "safe",
                paths: ws,
            });
        }

        // 前端包管理器缓存（npm-cache 已单独列出）
        let mut jscache: Vec<PathBuf> = Vec::new();
        for p in [
            local.join("Yarn").join("Cache"),
            local.join("pnpm").join("store"),
            local.join("pnpm-cache"),
        ] {
            if p.exists() {
                jscache.push(p);
            }
        }
        if !jscache.is_empty() {
            out.push(Candidate {
                id: "js-pkg-cache",
                name: "Yarn/pnpm 缓存",
                description: "Node.js 包管理器的下载缓存。",
                impact: "基本没有影响。pnpm 项目重装依赖时需重新下载。",
                safety: "safe",
                paths: jscache,
            });
        }

        // 豆包着色器缓存：布局非标准 Electron 三件套（Cache 与 ShaderCache 不同级），
        // electron-cache 指纹不命中，按样本 cacheHits 实证点名收录。完全可再生。
        let doubao_sc = local.join("Doubao").join("User Data").join("ShaderCache");
        if doubao_sc.exists() {
            out.push(Candidate {
                id: "doubao-shadercache",
                name: "豆包着色器缓存",
                description: "豆包 AI 应用内置网页内核的显卡着色器缓存（对话记录和账号不在这里）。",
                impact: "没有影响。下次启动豆包时会自动重新生成。",
                safety: "safe",
                paths: vec![doubao_sc],
            });
        }

        // MiKTeX 字体/包缓存与日志：LaTeX 发行版按需自动重建。
        // friend-f 样本实证：fontconfig\cache、miktex\cache、miktex\log 三个子目录。
        let mut miktex: Vec<PathBuf> = Vec::new();
        for p in [
            local.join("MiKTeX").join("fontconfig").join("cache"),
            local.join("MiKTeX").join("miktex").join("cache"),
            local.join("MiKTeX").join("miktex").join("log"),
        ] {
            if p.exists() {
                miktex.push(p);
            }
        }
        if !miktex.is_empty() {
            out.push(Candidate {
                id: "miktex-cache",
                name: "MiKTeX 字体与包缓存",
                description: "LaTeX 排版系统 MiKTeX 的字体缓存和包管理日志。",
                impact: "没有影响。MiKTeX 编译文档时会自动重建字体缓存。",
                safety: "safe",
                paths: miktex,
            });
        }

        // OriginLab 临时文件：数据分析软件的 TMP 目录，纯临时文件。
        // friend-f 样本实证：OriginLab\102b\TMP（102b 为 Origin 2025b 版本目录）。
        let mut origin_tmp: Vec<PathBuf> = Vec::new();
        if let Ok(read) = std::fs::read_dir(local.join("OriginLab")) {
            for e in read.flatten() {
                if e.path().is_dir() {
                    let tmp = e.path().join("TMP");
                    if tmp.exists() {
                        origin_tmp.push(tmp);
                    }
                }
            }
        }
        if !origin_tmp.is_empty() {
            out.push(Candidate {
                id: "originlab-temp",
                name: "Origin 数据分析临时文件",
                description: "OriginLab 数据分析软件的临时文件目录。",
                impact: "没有影响。软件运行时按需重新创建。",
                safety: "safe",
                paths: origin_tmp,
            });
        }

        // TeamViewer 运行日志：远控软件的操作记录，官方文档提供"清除日志"按钮。
        let tv_logs = local.join("TeamViewer").join("Logs");
        if tv_logs.exists() {
            out.push(Candidate {
                id: "teamviewer-logs",
                name: "TeamViewer 运行日志",
                description: "TeamViewer 远程协助软件的运行日志。",
                impact: "没有影响。下次远程连接时会自动写新日志。",
                safety: "safe",
                paths: vec![tv_logs],
            });
        }

        // OfficePLUS 临时文件：微软 PPT 模板插件的 Temp 目录，纯临时文件。
        // 2026-08-20 双样本佐证（1908 样本 1.22G / 1918 样本 534M）。
        let officeplus_tmp = local.join("OfficePLUS").join("Temp");
        if officeplus_tmp.exists() {
            out.push(Candidate {
                id: "officeplus-temp",
                name: "OfficePLUS 模板插件临时文件",
                description: "OfficePLUS（微软 PPT 模板插件）运行时产生的临时文件。",
                impact: "没有影响。插件下次使用时按需重新创建。",
                safety: "safe",
                paths: vec![officeplus_tmp],
            });
        }

        // Squirrel 更新临时文件：Discord/WeMod 等 Electron 应用共用。
        // 2026-10-30 本机实测仅 Squirrel-Install.log/SquirrelSetup.log（16K），
        // 样本 2043 达 1.45G（更新包解压中间产物）；三~四样本佐证。
        let squirrel_tmp = local.join("SquirrelTemp");
        if squirrel_tmp.exists() {
            out.push(Candidate {
                id: "squirrel-temp",
                name: "Squirrel 更新临时文件",
                description: "部分软件（如 Discord、WeMod）自动更新时解压的安装包和临时文件。",
                impact: "没有影响。软件需要更新时会重新下载；若某软件正提示“重启以完成更新”，建议先完成更新再清理。",
                safety: "safe",
                paths: vec![squirrel_tmp],
            });
        }

        // Docker Desktop 运行日志：2026-10-30 双样本佐证（1015-1538 6.85G / 1023-2040 1.66G）。
        // 只点名 log 子目录；镜像/容器/卷与配置不在此，删后 Docker 自动重建。
        let docker_log = local.join("Docker").join("log");
        if docker_log.exists() {
            out.push(Candidate {
                id: "docker-logs",
                name: "Docker 运行日志",
                description: "Docker Desktop 的运行日志与排障信息（镜像、容器和你的项目不在这里）。",
                impact: "没有影响。删除后 Docker 会重新写新日志，不影响容器、镜像和项目；但如果你正在排查 Docker 问题，历史日志会丢失，建议排障完成后再清。",
                safety: "safe",
                paths: vec![docker_log],
            });
        }
    }

    // 用户主目录下的开发/AI 缓存（体积大、重下载成本高，均列为谨慎项）
    if let Some(home) = env_path("USERPROFILE") {
        out.push(Candidate {
            id: "gradle-cache",
            name: "Gradle 构建缓存",
            description: "Android/Java 项目的构建与依赖缓存。",
            impact: "没有影响。下次构建时重新下载依赖，首次构建变慢。",
            safety: "safe",
            paths: vec![home.join(".gradle").join("caches")],
        });
        out.push(Candidate {
            id: "nuget-cache",
            name: "NuGet 包缓存",
            description: ".NET 项目的依赖包下载缓存。",
            impact: "项目重新构建时需重新下载全部依赖，可能耗时较长。",
            safety: "caution",
            // 2026-10-30 样本 + 本机实测：%LOCALAPPDATA%\NuGet 下另有 HTTP 包缓存，
            // 目录名随版本为 v3-cache（本机实测）或 Cache（样本 0834），两者都探测；
            // 同级的 Migrations 是配置迁移记录，不收录。
            paths: {
                let mut v = vec![home.join(".nuget").join("packages")];
                if let Some(l) = &local {
                    for sub in ["v3-cache", "Cache"] {
                        let p = l.join("NuGet").join(sub);
                        if p.exists() {
                            v.push(p);
                        }
                    }
                }
                v
            },
        });
        out.push(Candidate {
            id: "maven-cache",
            name: "Maven 依赖缓存",
            description: "Java 项目的依赖包缓存 (.m2)。",
            impact: "项目重新构建时需重新下载全部依赖，国内网络下可能很慢。",
            safety: "caution",
            paths: vec![home.join(".m2").join("repository")],
        });
        out.push(Candidate {
            id: "hf-cache",
            name: "HuggingFace AI 模型缓存",
            description: "AI 模型文件缓存，单个模型动辄数 GB。",
            impact: "⚠ 再次使用对应模型时需重新下载大文件，耗时取决于网速。",
            safety: "caution",
            paths: vec![home.join(".cache").join("huggingface")],
        });
        out.push(Candidate {
            id: "cargo-cache",
            name: "cargo 缓存",
            description: "Rust 包管理器 cargo 下载的 crate 源码包缓存。",
            impact: "没有影响。以后构建项目时会按需重新下载依赖包。",
            safety: "safe",
            paths: vec![home.join(".cargo").join("registry")],
        });
    }

    if let Some(roaming) = &roaming {
        out.push(Candidate {
            id: "idm-dwnldata",
            name: "IDM 未完成下载分块",
            description: "IDM 下载器暂停/未完成任务的临时分块文件。",
            impact: "⚠ 未完成的下载任务会丢失断点进度，需要从头下载。已完成的文件不受影响。",
            safety: "caution",
            paths: vec![roaming.join("IDM").join("DwnlData")],
        });
        out.push(Candidate {
            id: "neatdm-cache",
            name: "NeatDM 下载数据",
            description: "Neat Download Manager 的下载记录与未完成任务的临时分块文件。",
            impact: "⚠ 未完成的下载任务会丢失断点进度，需要从头下载。已完成的文件不受影响。",
            safety: "caution",
            paths: vec![roaming.join("NeatDM")],
        });

        // VS Code 缓存：仅标准缓存子目录，设置与插件不在其中
        let mut vsc: Vec<PathBuf> = Vec::new();
        for sub in ["Cache", "CachedData", "Code Cache", "GPUCache"] {
            let p = roaming.join("Code").join(sub);
            if p.exists() {
                vsc.push(p);
            }
        }
        if !vsc.is_empty() {
            out.push(Candidate {
                id: "vscode-cache",
                name: "VS Code 缓存",
                description: "VS Code 编辑器的界面与代码缓存（设置、插件和项目不在这里）。",
                impact: "几乎没有影响。下次启动 VS Code 会自动重建，首次打开稍慢。",
                safety: "safe",
                paths: vsc,
            });
        }

        // Adobe 媒体缓存：Pr/Ae 的预览渲染缓存，剪辑机上动辄几十 GB
        let mut amc: Vec<PathBuf> = Vec::new();
        for sub in ["Media Cache Files", "Media Cache"] {
            let p = roaming.join("Adobe").join("Common").join(sub);
            if p.exists() {
                amc.push(p);
            }
        }
        if !amc.is_empty() {
            out.push(Candidate {
                id: "adobe-media-cache",
                name: "Adobe 媒体缓存 (Pr/Ae)",
                description: "Premiere/After Effects 等生成的预览与音频缓存（工程文件和素材不在这里）。",
                impact: "⚠ 打开旧项目时需重新生成媒体缓存，首次会慢。正在剪片子时不建议清。",
                safety: "caution",
                paths: amc,
            });
        }

        // Adobe CameraRaw 缓存：RAW 文件的预览/解马赛克渲染缓存，删除后打开 RAW 自动重建
        // 本机实证（2026-08-02）：%LOCALAPPDATA%\Adobe\CameraRaw\Cache2 = 284 MB / 144 个 .dat
        // 注意目录名是 Cache2（新版）或 Cache（旧版），两个都探测
        if let Some(local) = &local {
            let mut cr: Vec<PathBuf> = Vec::new();
            for sub in ["Cache2", "Cache"] {
                let p = local.join("Adobe").join("CameraRaw").join(sub);
                if p.exists() {
                    cr.push(p);
                }
            }
            if !cr.is_empty() {
                out.push(Candidate {
                    id: "adobe-cameraraw-cache",
                    name: "Adobe CameraRaw 缓存",
                    description: "Photoshop/Lightroom 打开 RAW 文件时生成的预览渲染缓存（不含照片本体、编辑参数、用户预设）。",
                    impact: "删除后再次打开 RAW 文件时预览会重新生成，首次稍慢。",
                    safety: "safe",
                    paths: cr,
                });
            }
        }

        // Adobe 应用杂项缓存：PS 的 GPUCache/字体缓存/日志 + LR 的 Caches
        // PS 目录带版本号（“Adobe Photoshop 2020”等），需枚举
        let mut adc: Vec<PathBuf> = Vec::new();
        if let Ok(read) = std::fs::read_dir(roaming.join("Adobe")) {
            for e in read.flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if n.starts_with("adobe photoshop") {
                    let base = e.path();
                    // 版本目录内的设置子目录名也带版本号，枚举查找
                    if let Ok(sub_read) = std::fs::read_dir(&base) {
                        for se in sub_read.flatten() {
                            let sn = se.file_name().to_string_lossy().to_lowercase();
                            if sn.contains("settings") {
                                let wc = se.path().join("web-cache-temp");
                                if wc.exists() {
                                    adc.push(wc);
                                }
                            }
                        }
                    }
                    let ft = base.join("CT Font Cache");
                    if ft.exists() {
                        adc.push(ft);
                    }
                    let logs = base.join("Logs");
                    if logs.exists() {
                        adc.push(logs);
                    }
                }
            }
        }
        // Lightroom CC/Classic 缓存（GPUCache/Code Cache/字体等，纯可再生）
        if let Some(local) = &local {
            let lr_cache = local.join("Adobe").join("Lightroom").join("Caches");
            if lr_cache.exists() {
                adc.push(lr_cache);
            }
        }
        if !adc.is_empty() {
            out.push(Candidate {
                id: "adobe-app-cache",
                name: "Adobe 应用缓存 (PS/LR)",
                description: "Photoshop/Lightroom 的 GPU 缓存、字体缓存、日志等可再生数据（不含用户设置、画笔、动作）。",
                impact: "没有实质影响。重启 Adobe 软件后自动重建，首次启动稍慢。",
                safety: "safe",
                paths: adc,
            });
        }

        // WPS 缓存：文档本体与云同步数据不在此目录。
        // friend-d/friend-e 双样本佐证扩充：office6\log、PDF\Cache 与 LOCALAPPDATA 侧
        // kupdateUI\cache、wpsoffice\cache（cacheHits 实证，只点名具体子目录，存在才收录）。
        let mut wps: Vec<PathBuf> = vec![roaming.join("kingsoft").join("office6").join("cache")];
        for p in [
            roaming.join("kingsoft").join("office6").join("log"),
            roaming.join("kingsoft").join("PDF").join("Cache"),
            // 20260812/20260813 双样本佐证扩充：WPS 图片（wpsphoto+）缓存
            roaming.join("kingsoft").join("wpsphoto+").join("cache"),
        ] {
            if p.exists() {
                wps.push(p);
            }
        }
        if let Some(local) = &local {
            for p in [
                local.join("Kingsoft").join("kupdateUI").join("cache"),
                local.join("Kingsoft").join("wpsoffice").join("cache"),
            ] {
                if p.exists() {
                    wps.push(p);
                }
            }
        }
        out.push(Candidate {
            id: "wps-cache",
            name: "WPS 缓存",
            description: "WPS Office 的运行缓存与日志（文档和云同步数据不在这里）。",
            impact: "没有影响。WPS 会在使用中自动重建。",
            safety: "safe",
            paths: wps,
        });

        // iSlide PPT 插件运行日志：2GB+ 的纯日志，删了无影响。
        // friend-f 样本实证：%APPDATA%\iSlide\iSlide Tools\Logs。
        let islide_logs = roaming.join("iSlide").join("iSlide Tools").join("Logs");
        if islide_logs.exists() {
            out.push(Candidate {
                id: "islide-logs",
                name: "iSlide PPT 插件日志",
                description: "iSlide PowerPoint 插件的运行日志。",
                impact: "没有影响。插件下次运行会自动写新日志。",
                safety: "safe",
                paths: vec![islide_logs],
            });
        }

        // 游戏运行日志与崩溃转储：纯程序自动生成的调试信息，不影响游戏进度。
        // friend-f 样本实证：Civ VI / SpiritCity / Pal / ManorLords / SlayTheSpire2 / Paradox launcher 等。
        // 20260811/20260813 双样本佐证扩充：TslGame（PUBG）/ NRC 的 Saved\Logs。
        // 注意：只点名 Logs/dumps/cache 子目录，不碰 Saved（存档）和 SaveGames。
        let mut game_logs: Vec<PathBuf> = Vec::new();
        // Civ VI
        let civ_base = local.as_ref().map(|l| l.join("Firaxis Games").join("Sid Meier's Civilization VI"));
        if let Some(civ) = &civ_base {
            for sub in ["Cache", "dumps", "Logs"] {
                let p = civ.join(sub);
                if p.exists() { game_logs.push(p); }
            }
        }
        // 其他游戏（Saved\Logs 模式）
        // EpicGamesLauncher：2026-08-20 四样本佐证（2045/1509/0020/1918，单机最大 318M）。
        if let Some(l) = &local {
            for name in ["SpiritCity", "Pal", "ManorLords", "TslGame", "NRC", "EpicGamesLauncher"] {
                let p = l.join(name).join("Saved").join("Logs");
                if p.exists() { game_logs.push(p); }
            }
        }
        // Daedalic (Shadow Tactics)
        if let Some(l) = &local {
            let p = l.join("Daedalic Entertainment GmbH").join("ShadowTacticsBladesoftheShogun").join("Cache");
            if p.exists() { game_logs.push(p); }
        }
        // Slay the Spire 2 (roaming)
        {
            let p = roaming.join("SlayTheSpire2").join("logs");
            if p.exists() { game_logs.push(p); }
        }
        // Paradox Interactive launcher
        if let Some(l) = &local {
            let p = l.join("Paradox Interactive").join("launcher-v2").join("logs");
            if p.exists() { game_logs.push(p); }
        }
        {
            let p = roaming.join("Paradox Interactive").join("launcher-v2").join("cache");
            if p.exists() { game_logs.push(p); }
        }
        if !game_logs.is_empty() {
            out.push(Candidate {
                id: "game-logs",
                name: "游戏运行日志与崩溃转储",
                description: "各游戏的运行日志和崩溃报告（存档和存档不在这里），仅供排查问题时使用。",
                impact: "没有影响。游戏下次运行会自动写新日志。",
                safety: "safe",
                paths: game_logs,
            });
        }
    }

    // Electron 通用缓存：Chromium 指纹识别（Cache 与 Code Cache/GPUCache 同级并存才认定），
    // 一条引擎规则覆盖淘宝/千牛/Notion 等网页内核应用；已有专项规则的目录列入排除名单防重复。
    let mut electron: Vec<PathBuf> = Vec::new();
    for root in [&local, &roaming] {
        if let Some(root) = root {
            collect_electron_caches(root, &mut electron);
        }
    }
    if !electron.is_empty() {
        electron.sort();
        electron.dedup();
        out.push(Candidate {
            id: "electron-cache",
            name: "网页型应用缓存 (Electron)",
            description: "淘宝、千牛等网页内核应用的运行缓存（按 Chromium 缓存指纹识别，只清缓存目录，不碰账号与数据）。",
            impact: "几乎没有影响。应用下次启动时会自动重建缓存，首次打开稍慢一点。",
            safety: "safe",
            paths: electron,
        });
    }

    // PowerPoint 自动保存临时副本：异常退出/自动保存遗留的 *.tmp。
    // 本机实证（2026-12-28）：%APPDATA%\Microsoft\PowerPoint 下 66 个 pptXXXX.tmp 共 3.78G，全部一年未动。
    // 只列入超过 30 天未修改的旧副本，保护正在编辑/刚崩溃待恢复的文件；safety=caution → 默认不勾选。
    // paths 里是文件而非目录，run() 对文件路径直接 remove_file（不碰目录下其它文件）。
    if let Some(r) = &roaming {
        let stale = stale_powerpoint_tmps(&r.join("Microsoft").join("PowerPoint"), SystemTime::now());
        if !stale.is_empty() {
            out.push(Candidate {
                id: "powerpoint-tmp",
                name: "PowerPoint 自动保存残留",
                description: "PowerPoint 自动保存产生、留在它数据目录里的临时副本（.tmp），只列出超过 30 天没动过的旧副本。",
                impact: "⚠ 删了不影响已经保存的演示文稿；但如果你曾遇到崩溃、还想从这些副本里找回没另存的内容，删了就找不回来了。清理前请先关闭 PowerPoint，并确认没有要恢复的文件。",
                safety: "caution",
                paths: stale,
            });
        }
    }

    out
}

/// 打开系统回收站窗口。回收站是虚拟目录，没有文件系统路径，
/// 不能走 openPath（Win10 上会报「找不到」），必须用 shell: 协议。
pub fn open_recycle_bin() -> Result<(), String> {
    std::process::Command::new("explorer.exe")
        .arg("shell:RecycleBinFolder")
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("打开回收站失败：{}", e))
}

/// 清理策略分型：垃圾残留（删了纯赚）/ 性能缓存（空间充足可留）/ 数据类（默认不动）
fn kind_of(id: &str) -> &'static str {
    match id {
        "temp" | "updaters" | "crash-reports" | "androidstudio-logs" | "synology-logs"
        | "wps-old-versions" | "islide-logs" | "originlab-temp" | "teamviewer-logs"
        | "game-logs" | "onedrive-logs" | "sogoupdf-logs" | "wondershare-logs"
        | "officeplus-temp" | "squirrel-temp" | "docker-logs" | "powerpoint-tmp" => "junk",
        "idm-dwnldata" | "neatdm-cache" | "recycle-bin" => "data",
        _ => "cache",
    }
}

/// 智能默认勾选：
/// - 微小项（占用 < max(100MB, 剩余空间的1%)）不勾——不值得动；
/// - 垃圾残留：安全且不微小则勾；
/// - 性能缓存：只有磁盘空间紧张时才勾（缓存是拿空间换体验的资产）；
/// - 数据类：永不默认勾。
fn compute_default(kind: &str, safety: &str, negligible: bool, space_tight: bool) -> bool {
    if negligible || safety != "safe" {
        return false;
    }
    match kind {
        "junk" => true,
        "cache" => space_tight,
        _ => false,
    }
}

/// 枚举所有存在且非空的清理项（含大小计算，可能耗几秒）。
pub fn list_items() -> CleanupScan {
    let free = c_drive_free();
    let total = c_drive_total();
    // 空间紧张：剩余 < 15% 或 < 20GB
    let space_tight = free < total / 100 * 15 || free < 20 * 1024 * 1024 * 1024;
    // 微小阈值：剩余空间的 1%，不低于 100MB
    let negligible_threshold = std::cmp::max(100 * 1024 * 1024, free / 100);

    let mut items: Vec<CleanupItem> = candidates()
        .into_iter()
        .filter_map(|c| {
            // 逐路径算大小，只保留非空路径，供前端“查看详情”展示
            let mut details: Vec<PathDetail> = c
                .paths
                .iter()
                .filter_map(|p| {
                    let s = dir_size(p);
                    if s == 0 {
                        return None;
                    }
                    Some(PathDetail {
                        path: p.to_string_lossy().to_string(),
                        size: s,
                        is_file: p.is_file(),
                    })
                })
                .collect();
            details.sort_by(|a, b| b.size.cmp(&a.size));
            let size: u64 = details.iter().map(|d| d.size).sum();
            if size == 0 {
                return None;
            }
            let kind = kind_of(c.id);
            let negligible = size < negligible_threshold;
            Some(CleanupItem {
                id: c.id.to_string(),
                name: c.name.to_string(),
                description: c.description.to_string(),
                impact: c.impact.to_string(),
                paths: details,
                size,
                safety: c.safety.to_string(),
                kind: kind.to_string(),
                negligible,
                default_checked: compute_default(kind, c.safety, negligible, space_tight),
            })
        })
        .collect();

    // 回收站（独立于文件系统白名单）
    let rb = recycle_bin_size();
    if rb > 0 {
        items.push(CleanupItem {
            id: "recycle-bin".to_string(),
            name: "回收站".to_string(),
            description: "你之前删除的文件都暂存在这里。".to_string(),
            impact: "⚠ 清空后这些文件将永久删除、无法找回。请先确认里面没有还想要的东西。"
                .to_string(),
            paths: vec![PathDetail {
                path: "系统回收站（所有盘符）".to_string(),
                size: rb,
                is_file: false,
            }],
            size: rb,
            safety: "caution".to_string(),
            kind: "data".to_string(),
            negligible: rb < negligible_threshold,
            default_checked: false,
        });
    }

    items.sort_by(|a, b| b.size.cmp(&a.size));
    CleanupScan {
        items,
        free,
        space_tight,
    }
}

/// 挂载点是否为 C 盘根目录（issue #6：沙盒虚拟磁盘等文件夹挂载卷不得参与 C 盘容量统计）。
fn is_c_drive_root(mount: &str) -> bool {
    let m = mount.to_ascii_uppercase();
    crate::scan::is_drive_root(&m) && m.starts_with('C')
}

fn c_drive_free() -> u64 {
    use sysinfo::Disks;
    let disks = Disks::new_with_refreshed_list();
    disks
        .list()
        .iter()
        .find(|d| is_c_drive_root(&d.mount_point().to_string_lossy()))
        .map(|d| d.available_space())
        .unwrap_or(0)
}

fn c_drive_total() -> u64 {
    use sysinfo::Disks;
    let disks = Disks::new_with_refreshed_list();
    disks
        .list()
        .iter()
        .find(|d| is_c_drive_root(&d.mount_point().to_string_lossy()))
        .map(|d| d.total_space())
        .unwrap_or(0)
}

// ---------- 高级：系统深度清理（DISM 组件存储清理） ----------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeepCleanReport {
    pub freed: u64,
    pub free_before: u64,
    pub free_after: u64,
}

/// 系统级清理报告（Windows\Temp + 更新缓存）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemCleanReport {
    pub freed: u64,
    pub free_before: u64,
    pub free_after: u64,
    /// 因检测到挂起更新/待重启，已跳过 Windows 更新缓存（只清了系统临时目录）
    pub update_cache_skipped: bool,
}

/// 系统级清理·只读分析结果：两个目标各自当前大小 + 是否有挂起更新。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemAnalyzeReport {
    /// C:\Windows\Temp 当前大小
    pub temp_bytes: u64,
    /// SoftwareDistribution\Download 更新下载缓存当前大小
    pub update_cache_bytes: u64,
    /// 是否有挂起的 Windows 更新（有则清理时会跳过更新缓存）
    pub update_pending: bool,
}

/// DISM 执行期间的真实进度事件（仅当日志中确实解析到 `[...xx.x%]` 时发送）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DismProgress {
    pub phase: &'static str,
    pub percent: f64,
}

/// DISM 只读分析报告：原始关键行 + 微软是否推荐清理
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeepAnalyzeReport {
    /// DISM 报告的关键行（如“备份和已禁用的功能 : 19.24 GB”），原样展示保证透明
    pub lines: Vec<String>,
    /// 微软官方建议：Some(true)=推荐清理，Some(false)=不必，None=未能识别
    pub recommended: Option<bool>,
    /// “备份和已禁用的功能”体积（GB）——可清理主体，供前端大字标注预估释放量
    pub backup_gb: Option<f64>,
    /// 用户主动中止了本次只读分析
    pub cancelled: bool,
}

/// 从 DISM 输出中提取关键信息行与推荐结论（中英文系统兼容）
fn parse_dism_analyze(text: &str) -> DeepAnalyzeReport {
    let mut lines_out: Vec<String> = Vec::new();
    let mut recommended: Option<bool> = None;
    let mut backup_gb: Option<f64> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('[') || line.contains("====") {
            continue; // 进度条与空行
        }
        // 过滤头部信息
        if line.starts_with("部署映像")
            || line.starts_with("Deployment Image")
            || line.starts_with("版本")
            || line.starts_with("Version")
            || line.starts_with("映像版本")
            || line.starts_with("Image Version")
        {
            continue;
        }
        if !line.contains(':') && !line.contains('：') {
            continue;
        }
        let lower = line.to_lowercase();
        if line.contains("组件存储清理") || lower.contains("component store cleanup") {
            let value = line.rsplit([':', '：']).next().unwrap_or("").trim();
            recommended = Some(value.contains('是') || value.eq_ignore_ascii_case("yes"));
        }
        // 提取可清理主体体积：“备份和已禁用的功能 : 19.24 GB”
        if line.contains("备份和已禁用") || lower.contains("backups and disabled") {
            let value = line.rsplit([':', '：']).next().unwrap_or("").trim();
            let mut parts = value.split_whitespace();
            if let Some(num) = parts.next() {
                let unit = parts.next().unwrap_or("GB").to_uppercase();
                if let Ok(n) = num.parse::<f64>() {
                    backup_gb = Some(match unit.as_str() {
                        "MB" => n / 1024.0,
                        "KB" => n / 1024.0 / 1024.0,
                        "TB" => n * 1024.0,
                        _ => n,
                    });
                }
            }
        }
        lines_out.push(line.to_string());
    }
    DeepAnalyzeReport {
        lines: lines_out,
        recommended,
        backup_gb,
        cancelled: false,
    }
}

fn dism_report_score(text: &str) -> usize {
    let text = text.to_lowercase();
    [
        "备份和已禁用",
        "组件存储清理",
        "backups and disabled",
        "component store cleanup",
    ]
    .iter()
    .filter(|marker| text.contains(*marker))
    .count()
}

fn decode_dism_output(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let (text, _, _) = encoding_rs::UTF_16LE.decode(&bytes[2..]);
        return text.into_owned();
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (text, _, _) = encoding_rs::UTF_16BE.decode(&bytes[2..]);
        return text.into_owned();
    }

    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let utf8 = std::str::from_utf8(bytes).ok();
    let (gbk, _, _) = encoding_rs::GBK.decode(bytes);

    match utf8 {
        Some(utf8) if dism_report_score(utf8) >= dism_report_score(&gbk) => utf8.to_string(),
        Some(_) | None => gbk.into_owned(),
    }
}

/// 从 DISM 重定向输出中解析最新一条进度条百分比（形如 `[===   12.5%   ]`）。
/// 仅匹配方括号包裹的 DISM 进度行，避免误匹配正文中的普通 `%`；读不到返回 None（不造假 0%）。
fn parse_dism_progress(bytes: &[u8]) -> Option<f64> {
    if bytes.is_empty() {
        return None;
    }
    let text = decode_dism_output(bytes);
    for seg in text.rsplit(['\r', '\n']) {
        let s = seg.trim();
        let Some(inner) = s.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) else {
            continue;
        };
        let Some(pct_pos) = inner.find('%') else {
            continue;
        };
        let before = inner[..pct_pos].trim_end();
        let num_str: String = before
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        if num_str.is_empty() {
            continue;
        }
        if let Ok(v) = num_str.parse::<f64>() {
            if v.is_finite() && (0.0..=100.0).contains(&v) {
                return Some(v);
            }
        }
    }
    None
}

/// 读取 DISM 日志尾部（最多 8KB）解析实时进度；文件未生成或暂时被锁时静默返回 None。
fn read_dism_log_progress(log: &std::path::Path) -> Option<f64> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(log).ok()?;
    let len = f.metadata().ok()?.len();
    if len == 0 {
        return None;
    }
    const TAIL_MAX: u64 = 8192;
    let mut buf = Vec::new();
    if len <= TAIL_MAX {
        f.read_to_end(&mut buf).ok()?;
    } else {
        let mut bom = [0u8; 2];
        let _ = f.read_exact(&mut bom);
        let has_utf16_bom = bom == [0xFF, 0xFE] || bom == [0xFE, 0xFF];
        let mut start = len - TAIL_MAX;
        if has_utf16_bom {
            start = (start / 2) * 2;
            buf.extend_from_slice(&bom);
        }
        f.seek(SeekFrom::Start(start)).ok()?;
        let mut tail = vec![0u8; TAIL_MAX as usize];
        let n = f.read(&mut tail).ok()?;
        buf.extend_from_slice(&tail[..n]);
    }
    parse_dism_progress(&buf)
}

fn wait_child_with_log_progress(
    mut child: std::process::Child,
    log: &std::path::Path,
    mut on_progress: impl FnMut(f64),
) -> Result<std::process::ExitStatus, String> {
    let mut last_pct: Option<f64> = None;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {}
            Err(_) => {
                return child
                    .wait()
                    .map_err(|e| format!("等待任务完成失败：{}", e));
            }
        }
        if let Some(pct) = read_dism_log_progress(log) {
            let changed = match last_pct {
                Some(prev) => (pct - prev).abs() >= 0.05,
                None => true,
            };
            if changed {
                last_pct = Some(pct);
                on_progress(pct);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1000));
    }
}

/// 日志路径进入 PowerShell 单引号字符串前的转义：`'` → `''`。
/// 不转义时，含单引号的 %TEMP%（如用户名 O'Neil）会提前截断单引号串，
/// 使整条命令在 PowerShell 层解析失败（exit 1），被误报成「已取消授权」（issue#10 排查实测）。
fn ps_single_quote_escape(s: &str) -> String {
    s.replace('\'', "''")
}

/// DISM 退出码的人话翻译（反馈 Y=5 / AD=5 收尾窗口 / AE=87 同源缺口）：只翻有把握的，其余不猜。
fn dism_exit_hint(code: i32) -> &'static str {
    match code {
        5 => "系统拒绝了 DISM 的写入：若刚重启过电脑，系统可能仍在后台进行更新收尾，等 5~10 分钟再重试；若非刚重启，多为安全软件拦截、或 Windows Modules Installer 服务被禁用，可临时退出安全软件或把该服务改回手动后重试。",
        87 => "DISM 认为收到的命令参数无效：多为系统 servicing 状态异常（如挂起的更新）。请先重启电脑，开机后等 5~10 分钟让更新彻底收尾再重试。",
        _ => "可稍后重试；若反复出现，请把下方「本次执行的命令」和退出码反馈给作者。",
    }
}

/// 提权 cmd 里实际执行的 DISM 命令行（报错时原样展示，免得再向用户要证据）。
/// DISM 用绝对路径：避免 PATH/当前目录同名物劫持（issue#10 残留嫌疑）。
/// ⚠ 绝对路径**不加引号**：PS 5.1 Start-Process 不给参数补外层引号，若首字符是引号会触发
/// cmd /c 的「剥首尾引号」规则，吃掉日志路径的闭引号（本地实测 exit=1）；%windir% 不含空格，无需引号。
fn dism_inner_command(dism_args: &str, log: &std::path::Path) -> String {
    let log_ps = ps_single_quote_escape(&log.display().to_string());
    format!(r#"%windir%\System32\Dism.exe {dism_args} > "{log_ps}" 2>&1"#)
}

/// UAC 提权被用户取消时，外层 PowerShell 的专用退出码（Win32 ERROR_CANCELLED）。
/// 用于与「提权脚本执行本身返回 1」区分——历史上两者都是 1，导致用户已同意授权、
/// 但脚本执行的非 0 退出被误报成「已取消授权」（系统临时文件清理实测复现，issue#10 同源缺口）。
/// 注：deep_clean_system / analyze_system_clean 的 inner 已 exit 0 兜底，1223 唯一来自外层 catch；
/// DISM 版（dism_ps_command）原样透传 Dism.exe 退出码，理论上若 DISM 返回 1223 会有歧义，
/// 但 1223 非 DISM 文档码、用户已同意授权时几乎不可能，属可接受（CodeReview 2026-10-08 记录）。
const UAC_CANCELLED_EXIT: i32 = 1223;
const DISM_ANALYZE_CANCELLED_EXIT: i32 = 90001;

struct ActiveDismAnalyze {
    cancel_flag: std::path::PathBuf,
    cancelled: bool,
}

static ACTIVE_DISM_ANALYZE: std::sync::Mutex<Option<ActiveDismAnalyze>> =
    std::sync::Mutex::new(None);

struct DismAnalyzeGuard {
    log: std::path::PathBuf,
    err_log: std::path::PathBuf,
    cancel_flag: std::path::PathBuf,
}

impl DismAnalyzeGuard {
    fn acquire(
        log: std::path::PathBuf,
        err_log: std::path::PathBuf,
        cancel_flag: std::path::PathBuf,
    ) -> Result<Self, String> {
        let mut slot = ACTIVE_DISM_ANALYZE
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if slot.is_some() {
            return Err("当前已有 DISM 分析在进行中，请勿重复启动。".to_string());
        }
        *slot = Some(ActiveDismAnalyze {
            cancel_flag: cancel_flag.clone(),
            cancelled: false,
        });
        Ok(Self {
            log,
            err_log,
            cancel_flag,
        })
    }

    fn was_cancelled(&self) -> bool {
        ACTIVE_DISM_ANALYZE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|a| a.cancelled)
            .unwrap_or(false)
    }
}

impl Drop for DismAnalyzeGuard {
    fn drop(&mut self) {
        let mut slot = ACTIVE_DISM_ANALYZE
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *slot = None;
        let _ = std::fs::remove_file(&self.cancel_flag);
        drop(slot);
        let _ = std::fs::remove_file(&self.log);
        let _ = std::fs::remove_file(&self.err_log);
    }
}

/// 请求中止当前运行中的只读 DISM 分析（不接受前端传参，仅写后端持有的随机哨兵路径）。
pub fn cancel_deep_analyze() -> Result<bool, String> {
    let mut slot = ACTIVE_DISM_ANALYZE
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let Some(active) = slot.as_mut() else {
        return Ok(false);
    };
    std::fs::write(&active.cancel_flag, b"1").map_err(|e| format!("写入中止信号失败：{}", e))?;
    active.cancelled = true;
    Ok(true)
}

/// 提权侧内联看门狗脚本（-EncodedCommand 传递，不向 %TEMP% 落脚本文件；防 TOCTOU）。
/// 仅对只读分析提供精确取消：持有 Dism.exe 真实进程句柄，仅以 Test-Path 检测哨兵存在性（不读内容）。
fn dism_analyze_watchdog_script(
    log: &std::path::Path,
    err_log: &std::path::Path,
    cancel_flag: &std::path::Path,
) -> String {
    let out_ps = ps_single_quote_escape(&log.display().to_string());
    let err_ps = ps_single_quote_escape(&err_log.display().to_string());
    let flag_ps = ps_single_quote_escape(&cancel_flag.display().to_string());
    format!(
        "Write-Host '正在执行 DISM 只读分析（不修改系统），完成后本窗口会自动关闭，请勿手动关闭...'; \
         $flag = '{flag_ps}'; \
         if (Test-Path -LiteralPath $flag) {{ exit {cancel_code} }}; \
         $dism = Join-Path $env:SystemRoot 'System32\\Dism.exe'; \
         try {{ \
           $p = Start-Process -FilePath $dism -ArgumentList '/Online','/Cleanup-Image','/AnalyzeComponentStore' \
             -NoNewWindow -PassThru -ErrorAction Stop -RedirectStandardOutput '{out_ps}' -RedirectStandardError '{err_ps}'; \
         }} catch {{ exit -1 }}; \
         if ($null -eq $p) {{ exit -1 }}; \
         $null = $p.Handle; \
         while (-not $p.HasExited) {{ \
           if (Test-Path -LiteralPath $flag) {{ \
             try {{ $p.Kill() }} catch {{}}; \
             try {{ $null = $p.WaitForExit(3000) }} catch {{}}; \
             exit {cancel_code} \
           }}; \
           Start-Sleep -Milliseconds 500 \
         }}; \
         $p.WaitForExit(); \
         $code = $p.ExitCode; if ($null -eq $code) {{ $code = -1 }}; exit $code",
        cancel_code = DISM_ANALYZE_CANCELLED_EXIT
    )
}

fn dism_analyze_ps_command(
    log: &std::path::Path,
    err_log: &std::path::Path,
    cancel_flag: &std::path::Path,
) -> String {
    let encoded = encode_ps_command(&dism_analyze_watchdog_script(log, err_log, cancel_flag));
    format!(
        "try {{ $p = Start-Process -Verb RunAs -Wait -PassThru -FilePath powershell.exe -ArgumentList '-NoProfile','-EncodedCommand','{}'; $code = $p.ExitCode; if ($null -eq $code) {{ $code = -1 }}; exit $code }} catch {{ exit {} }}",
        encoded, UAC_CANCELLED_EXIT
    )
}

/// 包一层提权 PowerShell：同步等待、退出码透传。
/// try/catch 精确捕获 UAC 取消（Start-Process -Verb RunAs 被拒会抛 Win32 异常）→ 专用码 UAC_CANCELLED_EXIT，
/// 使「用户取消」与「提权脚本执行失败」可区分。
fn dism_ps_command(dism_args: &str, log: &std::path::Path) -> String {
    let inner = dism_inner_command(dism_args, log);
    format!(
        "try {{ $p = Start-Process -Verb RunAs -Wait -PassThru -FilePath cmd.exe -ArgumentList '/d','/c','{}'; exit $p.ExitCode }} catch {{ exit {} }}",
        inner, UAC_CANCELLED_EXIT
    )
}

/// 回显用：cmd 实际看到的命令（日志路径**不**做 PS 转义），供报错文案展示，
/// 免得用户拿带 `''` 的转义形态去手动复现反而被误导。
fn dism_display_command(dism_args: &str, log: &std::path::Path) -> String {
    format!(r#"%windir%\System32\Dism.exe {dism_args} > "{}" 2>&1"#, log.display())
}

/// 只读分析：DISM /AnalyzeComponentStore，不做任何更改。
/// 经单次提权内联看门狗执行，支持后端哨兵精准中止；完成后按 BOM/UTF-8/GBK 识别解码。
pub fn deep_analyze(
    on_progress: impl FnMut(f64),
) -> Result<DeepAnalyzeReport, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let uniq = format!(
        "{}-{:x}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let tmp = std::env::temp_dir();
    let log = tmp.join(format!("diskbutler-dism-a-{}.log", uniq));
    let err_log = tmp.join(format!("diskbutler-dism-ae-{}.log", uniq));
    let cancel_flag = tmp.join(format!("diskbutler-dism-cancel-{}.flag", uniq));
    let _ = std::fs::remove_file(&log);
    let _ = std::fs::remove_file(&err_log);
    let _ = std::fs::remove_file(&cancel_flag);
    let guard = DismAnalyzeGuard::acquire(log.clone(), err_log.clone(), cancel_flag.clone())?;
    let dism_args = "/Online /Cleanup-Image /AnalyzeComponentStore";

    let ps = dism_analyze_ps_command(&log, &err_log, &cancel_flag);
    let child = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("启动分析失败：{}", e))?;
    let status = wait_child_with_log_progress(child, &log, on_progress)?;

    let code = status.code().unwrap_or(-1);
    if guard.was_cancelled() || code == DISM_ANALYZE_CANCELLED_EXIT {
        return Ok(DeepAnalyzeReport {
            lines: Vec::new(),
            recommended: None,
            backup_gb: None,
            cancelled: true,
        });
    }
    if code == UAC_CANCELLED_EXIT {
        return Err("已取消授权，未执行分析。".to_string());
    }
    if code != 0 {
        let tail = [&log, &err_log]
            .iter()
            .filter_map(|p| std::fs::read(p).ok())
            .map(|b| decode_dism_output(&b))
            .flat_map(|t| {
                t.lines()
                    .rev()
                    .filter(|l| !l.trim().is_empty() && !l.starts_with('['))
                    .take(2)
                    .map(|l| l.trim().to_string())
                    .collect::<Vec<_>>()
            })
            .take(3)
            .collect::<Vec<_>>()
            .join(" | ");
        let tail_seg = if tail.is_empty() {
            String::new()
        } else {
            format!(" 原始信息：{}", tail)
        };
        return Err(format!(
            "分析未完成（退出码 {}）。{}{} 本次执行的命令：{}",
            code,
            dism_exit_hint(code),
            tail_seg,
            dism_display_command(dism_args, &log)
        ));
    }

    let bytes = std::fs::read(&log).map_err(|e| format!("读取分析结果失败：{}", e))?;
    let text = decode_dism_output(&bytes);
    let report = parse_dism_analyze(&text);
    if report.lines.is_empty() {
        return Err("分析完成但未能读到报告内容，可稍后重试。".to_string());
    }
    Ok(report)
}

/// 执行 DISM /StartComponentCleanup：清理 Windows 更新的旧版本备份（WinSxS）。
/// 与 deep_analyze 同一条已验证通道：提权 cmd + 日志重定向，同步等待 5~20 分钟。
pub fn deep_clean(
    on_progress: impl FnMut(f64),
) -> Result<DeepCleanReport, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let free_before = c_drive_free();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos();
    let log = std::env::temp_dir().join(format!("diskbutler-dism-c{:x}.log", nonce));
    let _ = std::fs::remove_file(&log);
    let dism_args = "/Online /Cleanup-Image /StartComponentCleanup";

    let ps = dism_ps_command(dism_args, &log);
    let child = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("启动清理失败：{}", e))?;
    let status = wait_child_with_log_progress(child, &log, on_progress).map_err(|e| {
        let _ = std::fs::remove_file(&log);
        e
    })?;

    let code = status.code().unwrap_or(-1);
    if code == UAC_CANCELLED_EXIT {
        let _ = std::fs::remove_file(&log);
        return Err("已取消授权，未执行清理。".to_string());
    }
    // 0 = 成功；3010 = 成功但需重启
    if code != 0 && code != 3010 {
        // 附带日志尾部帮助定位
        let tail = std::fs::read(&log)
            .ok()
            .map(|b| {
                let t = decode_dism_output(&b);
                t.lines()
                    .rev()
                    .filter(|l| !l.trim().is_empty() && !l.starts_with('['))
                    .take(3)
                    .collect::<Vec<_>>()
                    .join(" | ")
            })
            .unwrap_or_default();
        let _ = std::fs::remove_file(&log);
        return Err(format!(
            "系统清理未完成（退出码 {}）。{} 原始信息：{} 本次执行的命令：{}",
            code,
            dism_exit_hint(code),
            tail,
            dism_display_command(dism_args, &log)
        ));
    }

    let _ = std::fs::remove_file(&log); // 卫生：用完即删
    let free_after = c_drive_free();
    Ok(DeepCleanReport {
        freed: free_after.saturating_sub(free_before),
        free_before,
        free_after,
    })
}

// ---------- 高级：系统级清理（Windows\Temp + 更新缓存，需提权） ----------

fn pending_xml_exists(system_root: &std::path::Path) -> bool {
    system_root.join("WinSxS").join("pending.xml").exists()
}

/// 是否有挂起的 Windows 更新/待重启（系统更新缓存跳过与 DISM 跑前预警共用，纯只读无需提权）。
pub fn update_pending() -> bool {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let reg_pending = hklm
        .open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending")
        .is_ok()
        || hklm
            .open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired")
            .is_ok();
    let xml_pending = std::env::var_os("SystemRoot")
        .map(|r| pending_xml_exists(std::path::Path::new(&r)))
        .unwrap_or(false);
    reg_pending || xml_pending
}

/// 将脚本编码为 PowerShell -EncodedCommand 参数（UTF-16LE 后 Base64）。
/// 内联传参，避免向 %TEMP% 落地可被同账户进程篡改的脚本文件（承接卸载流程的 TOCTOU 加固姿势）。
fn encode_ps_command(script: &str) -> String {
    let utf16: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    base64_encode(&utf16)
}

/// 标准 Base64 编码（无外部依赖，供 -EncodedCommand 内联提权脚本用）。
fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

/// 高级：系统级清理——清系统临时目录 + Windows 更新下载缓存（需 UAC 授权，单次提权）。
/// 红线：`Windows\Temp` 与 `SoftwareDistribution\Download` 精确路径、删内容不删目录、占用自动跳过；
/// 有挂起更新时只清临时目录、跳过更新缓存；清更新缓存用 try/finally 停/启 wuauserv 保证服务拉回。
pub fn deep_clean_system() -> Result<SystemCleanReport, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let free_before = c_drive_free();
    let pending = update_pending();

    // 提权内联脚本：先清系统 Temp 内容；无挂起更新时才停服务清更新缓存（finally 保证 wuauserv 拉回）
    let mut inner = String::from(
        "$ErrorActionPreference='SilentlyContinue'; try { \
         Get-ChildItem -LiteralPath \"$env:SystemRoot\\Temp\" -Force | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue;",
    );
    if !pending {
        inner.push_str(
            " try { Stop-Service wuauserv -Force -ErrorAction SilentlyContinue; \
             Get-ChildItem -LiteralPath \"$env:SystemRoot\\SoftwareDistribution\\Download\" -Force | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue } \
             finally { Start-Service wuauserv -ErrorAction SilentlyContinue }",
        );
    }
    // 系统清理是「尽力而为」：占用跳过、服务停/启失败都不该让整次清理判失败。外层 try/catch 兜底
    // 吞掉终止性错误并 exit 0，避免这些附带错误的非 0 退出被透传后误报（历史上被当成「已取消授权」）。
    // 实际释放量由清理前后 C 盘空闲差体现，不依赖退出码。
    inner.push_str(" } catch {} ; exit 0");
    let encoded = encode_ps_command(&inner);
    // try/catch 精确捕获 UAC 取消（Start-Process -Verb RunAs 被拒抛 Win32 异常）→ 专用码，
    // 与「提权脚本执行返回 1」区分，杜绝同意授权后仍误报「已取消授权」。
    let ps = format!(
        "try {{ $p = Start-Process -Verb RunAs -Wait -PassThru -FilePath powershell.exe -ArgumentList '-NoProfile','-EncodedCommand','{}'; exit $p.ExitCode }} catch {{ exit {} }}",
        encoded, UAC_CANCELLED_EXIT
    );
    let status = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("启动系统清理失败：{}", e))?;

    let code = status.code().unwrap_or(-1);
    if code == UAC_CANCELLED_EXIT {
        return Err("已取消授权，未执行清理。".to_string());
    }
    if code != 0 {
        return Err(format!("系统清理未完成（退出码 {}），可稍后重试。", code));
    }

    let free_after = c_drive_free();
    Ok(SystemCleanReport {
        freed: free_after.saturating_sub(free_before),
        free_before,
        free_after,
        update_cache_skipped: pending,
    })
}

/// 系统级清理·只读分析：提权量出 Windows\Temp 与更新缓存的当前大小，供用户决定是否值得清。
/// 与清理分离（先分析→展示→用户确认），风险操作不盲点；Windows\Temp 受 ACL 保护需提权才能量准。
pub fn analyze_system_clean() -> Result<SystemAnalyzeReport, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    // 用不可预测的随机文件名（pid+纳秒），避免固定 %TEMP% 路径被同账户进程预置 junction
    // 劫持提权写入（承接 docs/17 的 TOCTOU 加固原则；DEV-STANDARDS §二.8）
    let uniq = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let log = std::env::temp_dir().join(format!("diskbutler-sysclean-{}.txt", uniq));
    let _ = std::fs::remove_file(&log);
    let inner = format!(
        "$t=(Get-ChildItem -LiteralPath \"$env:SystemRoot\\Temp\" -Recurse -Force -File -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum; \
         $d=(Get-ChildItem -LiteralPath \"$env:SystemRoot\\SoftwareDistribution\\Download\" -Recurse -Force -File -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum; \
         \"$([long]$t) $([long]$d)\" | Out-File -LiteralPath '{}' -Encoding ascii",
        log.to_string_lossy().replace('\'', "''")
    );
    let encoded = encode_ps_command(&inner);
    // try/catch 精确捕获 UAC 取消 → 专用码，与「脚本执行返回 1」区分（见 dism_ps_command）。
    let ps = format!(
        "try {{ $p = Start-Process -Verb RunAs -Wait -PassThru -FilePath powershell.exe -ArgumentList '-NoProfile','-EncodedCommand','{}'; exit $p.ExitCode }} catch {{ exit {} }}",
        encoded, UAC_CANCELLED_EXIT
    );
    let status = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("启动分析失败：{}", e))?;

    let code = status.code().unwrap_or(-1);
    if code == UAC_CANCELLED_EXIT {
        return Err("已取消授权，未执行分析。".to_string());
    }
    if code != 0 {
        return Err(format!("分析未完成（退出码 {}），可稍后重试。", code));
    }

    let text = std::fs::read_to_string(&log).map_err(|e| format!("读取分析结果失败：{}", e))?;
    let _ = std::fs::remove_file(&log);
    let mut it = text.split_whitespace();
    let temp_bytes = it.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let update_cache_bytes = it.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    Ok(SystemAnalyzeReport {
        temp_bytes,
        update_cache_bytes,
        update_pending: update_pending(),
    })
}


/// 执行清理。只接受白名单 id，路径由本函数重新解析。
pub fn run(ids: Vec<String>) -> CleanupReport {
    let free_before = c_drive_free();
    let all = candidates();
    let mut results: Vec<ItemResult> = Vec::new();

    for id in &ids {
        if id == "recycle-bin" {
            let before = recycle_bin_size();
            let res = empty_recycle_bin();
            let after = recycle_bin_size();
            results.push(ItemResult {
                id: id.clone(),
                name: "回收站".to_string(),
                freed: before.saturating_sub(after),
                skipped: 0,
                error: res.err(),
            });
            continue;
        }

        let Some(c) = all.iter().find(|c| c.id == *id) else {
            results.push(ItemResult {
                id: id.clone(),
                name: id.clone(),
                freed: 0,
                skipped: 0,
                error: Some("不在白名单中，已拒绝".to_string()),
            });
            continue;
        };

        let mut freed = 0u64;
        let mut skipped = 0u64;
        for p in &c.paths {
            if !p.exists() {
                continue;
            }
            if p.is_file() {
                // 文件级清理项（如 PowerPoint 旧 .tmp）：只删这个文件本身，被占用则跳过
                let before = dir_size(p);
                if std::fs::remove_file(p).is_err() {
                    skipped += 1;
                }
                freed += before.saturating_sub(dir_size(p));
                continue;
            }
            let before = dir_size(p);
            skipped += delete_contents(p);
            let after = dir_size(p);
            freed += before.saturating_sub(after);
        }
        results.push(ItemResult {
            id: id.clone(),
            name: c.name.to_string(),
            freed,
            skipped,
            error: None,
        });
    }

    let free_after = c_drive_free();
    let total_freed = results.iter().map(|r| r.freed).sum();
    CleanupReport {
        results,
        total_freed,
        free_before,
        free_after,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_have_unique_ids() {
        let c = candidates();
        let mut ids: Vec<&str> = c.iter().map(|x| x.id).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n, "candidate id 重复");
    }

    #[test]
    fn base64_encode_matches_known_vectors() {
        // RFC 4648 标准向量，覆盖无补/单补/双补三种情况
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn encode_ps_command_is_utf16le_base64() {
        // -EncodedCommand 期望 UTF-16LE 后 Base64；"A中" => 41 00 2D 4E => "QQAtTg=="
        assert_eq!(encode_ps_command("A中"), "QQAtTg==");
    }

    #[test]
    fn ps_single_quote_escape_doubles_apostrophes() {
        // issue#10 排查实测：不转义时含单引号的 %TEMP% 会截断 PS 单引号串 → 误报「已取消授权」
        assert_eq!(
            ps_single_quote_escape(r"C:\Users\O'Neil\AppData\Local\Temp\d.log"),
            r"C:\Users\O''Neil\AppData\Local\Temp\d.log"
        );
        assert_eq!(ps_single_quote_escape("plain.log"), "plain.log");
    }

    #[test]
    fn dism_ps_command_uses_absolute_path_and_no_raw_apostrophe() {
        let log = std::path::Path::new(r"C:\Users\O'Neil\AppData\Local\Temp\d.log");
        let ps = dism_ps_command("/Online /Cleanup-Image /StartComponentCleanup", log);
        // DISM 走绝对路径（防 PATH/当前目录劫持）；且首字符不得是引号（cmd /c 剥引号规则）
        assert!(ps.contains(r#"%windir%\System32\Dism.exe /Online"#));
        let suffix = format!("'; exit $p.ExitCode }} catch {{ exit {} }}", UAC_CANCELLED_EXIT);
        let body = ps
            .split("'/d','/c','")
            .nth(1)
            .unwrap()
            .strip_suffix(&suffix)
            .unwrap();
        assert!(!body.starts_with('\''), "命令体首字符不得是引号");
        // 日志路径已转义
        assert!(ps.contains(r"C:\Users\O''Neil\AppData\Local\Temp\d.log"));
        // 去掉成对 '' 后不应再有落单单引号（落单的会截断 PS 单引号串）
        let collapsed = body.replace("''", "");
        assert!(!collapsed.contains('\''), "命令体内不应有落单单引号: {body}");
    }

    #[test]
    fn elevated_ps_wraps_uac_cancel_in_try_catch() {
        // 回归：UAC 取消必须走 try/catch 的专用码，与「提权脚本执行返回 1」区分；
        // 否则用户同意授权后脚本的非 0 退出会被误报成「已取消授权」（系统临时文件清理实测 bug）。
        assert_eq!(UAC_CANCELLED_EXIT, 1223);
        let log = std::path::Path::new(r"C:\Temp\d.log");
        let ps = dism_ps_command("/Online", log);
        assert!(ps.starts_with("try {"), "提权脚本应以 try 开头以捕获 UAC 取消");
        assert!(
            ps.ends_with(&format!("catch {{ exit {} }}", UAC_CANCELLED_EXIT)),
            "应以 catch 专用取消码收尾: {ps}"
        );
    }

    #[test]
    fn dism_exit_hint_covers_known_codes_without_guessing() {
        assert!(dism_exit_hint(5).contains("更新收尾"));
        assert!(dism_exit_hint(5).contains("安全软件"));
        assert!(dism_exit_hint(87).contains("参数无效"));
        assert!(dism_exit_hint(87).contains("5~10 分钟"));
        // 未知码不猜原因，只引导反馈
        assert!(dism_exit_hint(12345).contains("反馈给作者"));
    }

    #[test]
    fn parse_dism_progress_extracts_latest_bracket_percent() {
        assert_eq!(parse_dism_progress(b""), None);
        assert_eq!(parse_dism_progress("部署映像服务和管理工具\n版本: 10.0".as_bytes()), None);
        // 正文中的普通 % 不应被误当成进度条
        assert_eq!(parse_dism_progress("空间占用 50% 提示".as_bytes()), None);
        // \r 单行覆写进度应取最后一条
        let cr_stream = b"Version: 10.0\r\n[===      6.0%          ]\r[============ 42.5%      ]\r[==========================100.0%==========================]";
        assert_eq!(parse_dism_progress(cr_stream), Some(100.0));
        let mid_stream = b"[===      6.0%          ]\r[========  18.5%         ]";
        assert_eq!(parse_dism_progress(mid_stream), Some(18.5));
        // UTF-16LE BOM 进度也能正确识别
        let sample = "[========= 63.2%         ]\r\n";
        let mut utf16 = vec![0xFF, 0xFE];
        for u in sample.encode_utf16() {
            utf16.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(parse_dism_progress(&utf16), Some(63.2));
    }

    #[test]
    fn read_dism_log_progress_handles_large_file_tail() {
        let path = std::env::temp_dir().join(format!("diskbutler-dism-prog-{}.log", std::process::id()));
        let mut data = vec![b'x'; 12000];
        data.extend_from_slice(b"\r\n[=========== 77.5% ===========]\r\n");
        std::fs::write(&path, &data).unwrap();
        assert_eq!(read_dism_log_progress(&path), Some(77.5));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn dism_analyze_watchdog_escapes_apostrophe_and_uses_encoded_command() {
        let log = std::path::Path::new(r"C:\Users\O'Neil\Temp\a.log");
        let err = std::path::Path::new(r"C:\Users\O'Neil\Temp\ae.log");
        let flag = std::path::Path::new(r"C:\Users\O'Neil\Temp\cancel.flag");
        let script = dism_analyze_watchdog_script(log, err, flag);
        assert!(script.contains(r"O''Neil\Temp\a.log"));
        assert!(script.contains(r"O''Neil\Temp\ae.log"));
        assert!(script.contains(r"O''Neil\Temp\cancel.flag"));
        assert!(script.contains("-ErrorAction Stop"));
        assert!(script.contains("if ($null -eq $p) { exit -1 }"));
        assert!(script.contains("$null = $p.Handle"));
        assert!(script.contains("Test-Path -LiteralPath $flag"));
        assert!(script.contains(&DISM_ANALYZE_CANCELLED_EXIT.to_string()));
        assert!(!script.contains("TiWorker"), "中止分析只杀 Dism.exe，不可误杀 TiWorker");

        let outer = dism_analyze_ps_command(log, err, flag);
        assert!(outer.contains("'-NoProfile','-EncodedCommand'"));
        assert!(outer.ends_with(&format!("catch {{ exit {} }}", UAC_CANCELLED_EXIT)));
    }

    #[test]
    fn dism_analyze_guard_blocks_concurrent_and_signals_cancel() {
        let base = std::env::temp_dir().join(format!("diskbutler-guard-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&base);
        let log = base.join("a.log");
        let err = base.join("ae.log");
        let flag = base.join("cancel.flag");

        assert_eq!(cancel_deep_analyze().unwrap(), false);
        {
            let guard = DismAnalyzeGuard::acquire(log.clone(), err.clone(), flag.clone()).unwrap();
            assert!(DismAnalyzeGuard::acquire(log.clone(), err.clone(), flag.clone()).is_err());
            assert!(!guard.was_cancelled());
            assert_eq!(cancel_deep_analyze().unwrap(), true);
            assert!(guard.was_cancelled());
            assert!(flag.exists());
        }
        assert!(!flag.exists(), "Drop 后哨兵文件应自动清理");
        assert_eq!(cancel_deep_analyze().unwrap(), false);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn pending_xml_exists_detects_winsxs_pending_file() {
        let base = std::env::temp_dir().join(format!("diskbutler-pending-xml-{}", std::process::id()));
        let winsxs = base.join("WinSxS");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&winsxs).unwrap();
        assert!(!pending_xml_exists(&base));
        std::fs::write(winsxs.join("pending.xml"), b"<pending/>").unwrap();
        assert!(pending_xml_exists(&base));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn dism_display_command_keeps_raw_apostrophe() {
        // 回显版不转义（cmd 实际看到单 '），下发版转义为 ''——两者职责不同，不可合并
        let log = std::path::Path::new(r"C:\Users\O'Neil\AppData\Local\Temp\d.log");
        let shown = dism_display_command("/Online /Cleanup-Image /StartComponentCleanup", log);
        assert!(shown.contains(r"C:\Users\O'Neil\AppData\Local\Temp\d.log"));
        assert!(!shown.contains("O''Neil"));
        assert!(dism_inner_command("/Online", log).contains("O''Neil"));
    }

    #[test]
    fn update_pending_does_not_panic() {
        // 只读注册表探测，任何机器上都不应 panic
        let _ = update_pending();
    }

    #[test]
    fn kind_mapping_is_sensible() {
        assert_eq!(kind_of("temp"), "junk");
        assert_eq!(kind_of("crash-reports"), "junk");
        assert_eq!(kind_of("wps-old-versions"), "junk");
        assert_eq!(kind_of("officeplus-temp"), "junk");
        assert_eq!(kind_of("npm-cache"), "cache");
        assert_eq!(kind_of("electron-cache"), "cache");
        assert_eq!(kind_of("recycle-bin"), "data");
        assert_eq!(kind_of("idm-dwnldata"), "data");
        assert_eq!(kind_of("neatdm-cache"), "data");
        assert_eq!(kind_of("sogoupdf-logs"), "junk");
        assert_eq!(kind_of("meitu-cache"), "cache");
        assert_eq!(kind_of("wondershare-logs"), "junk");
    }

    #[test]
    fn chromium_fingerprint_requires_sibling_caches() {
        let base = std::env::temp_dir().join(format!("db-electron-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);

        // 完整指纹：Cache + Code Cache + GPUCache → 三个都命中
        let full = base.join("full");
        for d in ["Cache", "Code Cache", "GPUCache"] {
            std::fs::create_dir_all(full.join(d)).unwrap();
        }
        let hits = chromium_cache_dirs(&full);
        assert_eq!(hits.len(), 3);

        // 只有单独的 Cache（可能是应用自定义数据）→ 不认
        let lone = base.join("lone");
        std::fs::create_dir_all(lone.join("Cache")).unwrap();
        assert!(chromium_cache_dirs(&lone).is_empty());

        // 只有 Code Cache 没有 Cache → 不认
        let nocache = base.join("nocache");
        std::fs::create_dir_all(nocache.join("Code Cache")).unwrap();
        assert!(chromium_cache_dirs(&nocache).is_empty());

        // 命中结果只含缓存子目录，绝不包含同级其他目录
        let mixed = base.join("mixed");
        for d in ["Cache", "GPUCache", "Local Storage", "blob_storage"] {
            std::fs::create_dir_all(mixed.join(d)).unwrap();
        }
        let hits = chromium_cache_dirs(&mixed);
        assert!(hits.iter().all(|p| {
            let n = p.file_name().unwrap().to_string_lossy().to_string();
            n == "Cache" || n == "GPUCache"
        }));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn wps_stale_dirs_anchor_on_installed_version() {
        let dirs = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // 正常升级：装的是新版，旧版目录是残留
        assert_eq!(
            wps_stale_version_dirs(&dirs(&["12.1.0.26375", "12.1.0.26895"]), "12.1.0.26895"),
            vec!["12.1.0.26375".to_string()]
        );
        // 用户在用旧版（降级/回滚）：残留的反而是更新的那个目录
        assert_eq!(
            wps_stale_version_dirs(&dirs(&["12.1.0.26375", "12.1.0.26895"]), "12.1.0.26375"),
            vec!["12.1.0.26895".to_string()]
        );
        // 注册表版本在目录里找不到（绿色版/异常安装）：一律不清
        assert!(wps_stale_version_dirs(&dirs(&["12.1.0.26375"]), "12.1.0.26895").is_empty());
        // 非版本号命名的目录（如配置目录）永不列入残留
        assert_eq!(
            wps_stale_version_dirs(
                &dirs(&["12.1.0.26375", "12.1.0.26895", "Common", "6.0"]),
                "12.1.0.26895"
            ),
            vec!["12.1.0.26375".to_string(), "6.0".to_string()]
        );
        // 只装了一个版本：没有残留
        assert!(wps_stale_version_dirs(&dirs(&["12.1.0.26895"]), "12.1.0.26895").is_empty());
    }

    #[test]
    fn wps_cache_paths_stay_inside_kingsoft_trees() {
        // 扩充后的 wps-cache 只允许指向 kingsoft/Kingsoft 树内的点名子目录，
        // 防止未来误把无关路径塞进该项
        let c = candidates();
        let wps = c.iter().find(|x| x.id == "wps-cache").expect("wps-cache 应始终存在");
        assert!(!wps.paths.is_empty());
        for p in &wps.paths {
            let s = p.to_string_lossy().to_lowercase().replace('\\', "/");
            assert!(s.contains("/kingsoft/"), "wps-cache 出现树外路径: {}", s);
            assert!(
                s.ends_with("/cache") || s.ends_with("/log"),
                "wps-cache 只允许点名 cache/log 子目录: {}",
                s
            );
        }
    }

    #[test]
    fn browser_cache_never_touches_service_worker_database() {
        // 扩充 Service Worker 缓存后守护：browser-cache 的每条路径必须落在
        // 浏览器 User Data 树内，且绝不碰 SW 注册数据 Database（防未来误扩大）
        let c = candidates();
        if let Some(bc) = c.iter().find(|x| x.id == "browser-cache") {
            assert!(!bc.paths.is_empty());
            for p in &bc.paths {
                let s = p.to_string_lossy().to_lowercase().replace('\\', "/");
                assert!(
                    s.contains("/user data/"),
                    "browser-cache 出现浏览器树外路径: {}",
                    s
                );
                assert!(
                    !s.ends_with("/database") && !s.contains("/database/"),
                    "browser-cache 绝不允许碰 Service Worker 注册数据 Database: {}",
                    s
                );
            }
        }
    }

    #[test]
    fn doubao_item_only_targets_shadercache() {
        // 存在才收录：本机没装豆包时该项缺席属正常；一旦出现，路径必须
        // 精确落在 User Data\ShaderCache，绝不扩大到同级账号/对话数据
        let c = candidates();
        if let Some(item) = c.iter().find(|x| x.id == "doubao-shadercache") {
            assert_eq!(item.paths.len(), 1);
            let s = item.paths[0].to_string_lossy().to_lowercase().replace('\\', "/");
            assert!(s.ends_with("doubao/user data/shadercache"), "路径越界: {}", s);
        }
    }

    #[test]
    fn default_check_logic() {
        // 垃圾：安全且不微小 -> 勾
        assert!(compute_default("junk", "safe", false, false));
        // 微小项永不勾（用户：58MB 的崩溃日志不值得动）
        assert!(!compute_default("junk", "safe", true, true));
        // 缓存：空间充足不勾，紧张才勾
        assert!(!compute_default("cache", "safe", false, false));
        assert!(compute_default("cache", "safe", false, true));
        // 数据类永不默认勾
        assert!(!compute_default("data", "safe", false, true));
        // 谨慎项永不默认勾
        assert!(!compute_default("junk", "caution", false, true));
    }

    #[test]
    fn powerpoint_tmp_age_gate() {
        let now = SystemTime::now();
        let days_ago = |n: u64| now - Duration::from_secs(n * 24 * 3600);
        // 超过 30 天的 .tmp → 列入
        assert!(powerpoint_tmp_is_stale("ppt339F.tmp", Some(days_ago(31)), now));
        assert!(powerpoint_tmp_is_stale("ppt339F.TMP", Some(days_ago(365)), now));
        // 30 天内（正在编辑/刚崩溃待恢复）→ 不列入
        assert!(!powerpoint_tmp_is_stale("ppt339F.tmp", Some(days_ago(29)), now));
        // 非 .tmp（演示文稿本体、备份、其它扩展名）永不被这条规则碰
        assert!(!powerpoint_tmp_is_stale("presentation.pptx", Some(days_ago(400)), now));
        assert!(!powerpoint_tmp_is_stale("ppt339F.tmp.bak", Some(days_ago(400)), now));
        assert!(!powerpoint_tmp_is_stale("ppt339F", Some(days_ago(400)), now));
        // 取不到修改时间 / 修改时间在未来 → 保守不列入
        assert!(!powerpoint_tmp_is_stale("ppt339F.tmp", None, now));
        assert!(!powerpoint_tmp_is_stale(
            "ppt339F.tmp",
            Some(now + Duration::from_secs(3600)),
            now
        ));
        // 分型：垃圾残留 + caution（默认不勾选由 compute_default 的 caution 分支保证）
        assert_eq!(kind_of("powerpoint-tmp"), "junk");
        assert!(!compute_default("junk", "caution", false, true));
    }

    #[test]
    fn dir_size_of_single_file_path() {
        // 文件级清理项（PowerPoint .tmp）依赖 dir_size 对单文件路径也返回文件大小
        let dir = std::env::temp_dir().join(format!("db-filesize-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("ppt1234.tmp");
        std::fs::write(&f, b"12345678").unwrap();
        assert_eq!(dir_size(&f), 8);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn powerpoint_tmp_only_targets_tmp_files() {
        // 本机没装 PowerPoint 时该项缺席属正常；一旦出现，守卫其只指向
        // %APPDATA%\Microsoft\PowerPoint 下的 .tmp 文件，绝不扩大到目录下其它内容
        let c = candidates();
        if let Some(item) = c.iter().find(|x| x.id == "powerpoint-tmp") {
            assert!(!item.paths.is_empty());
            assert_eq!(item.safety, "caution");
            for p in &item.paths {
                let s = p.to_string_lossy().to_lowercase().replace('\\', "/");
                assert!(
                    s.contains("/appdata/roaming/microsoft/powerpoint/"),
                    "越界路径: {}",
                    s
                );
                assert!(s.ends_with(".tmp"), "只允许 .tmp 文件: {}", s);
                assert!(p.is_file(), "只允许文件条目: {}", s);
            }
        }
    }

    #[test]
    fn run_rejects_non_whitelisted_id() {
        let report = run(vec!["c-drive-root".to_string()]);
        assert_eq!(report.results.len(), 1);
        assert!(report.results[0].error.is_some());
        assert_eq!(report.results[0].freed, 0);
    }

    #[test]
    fn delete_contents_keeps_dir_itself() {
        let tmp = std::env::temp_dir().join("disk_butler_test_dc");
        let sub = tmp.join("a").join("b");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("f.txt"), b"x").unwrap();
        let skipped = delete_contents(&tmp);
        assert_eq!(skipped, 0);
        assert!(tmp.exists(), "目录本身应保留");
        assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0, "内容应清空");
        let _ = std::fs::remove_dir(&tmp);
    }

    #[test]
    fn dir_size_of_missing_path_is_zero() {
        assert_eq!(dir_size(Path::new(r"C:\__no_such_dir_disk_butler__")), 0);
    }

    #[test]
    fn parse_dism_analyze_chinese_output() {
        let sample = "\
部署映像服务和管理工具\n\
版本: 10.0.26100.8737\n\
\n\
[==========================100.0%==========================]\n\
组件存储(WinSxS)信息:\n\
\n\
组件存储的实际大小 : 27.76 GB\n\
备份和已禁用的功能 : 19.24 GB\n\
可回收的程序包 : 15\n\
推荐使用组件存储清理 : 是\n\
操作成功完成。\n";
        let r = parse_dism_analyze(sample);
        assert_eq!(r.recommended, Some(true));
        assert!(r.lines.iter().any(|l| l.contains("19.24 GB")));
        // 可清理主体体积应被正确提取
        assert!((r.backup_gb.unwrap() - 19.24).abs() < 0.01);
        // 进度条和版本头应被过滤
        assert!(!r.lines.iter().any(|l| l.contains("100.0%")));
        assert!(!r.lines.iter().any(|l| l.starts_with("版本")));
    }

    fn dism_fixture() -> &'static str {
        "组件存储的实际大小 : 27.76 GB\n\
备份和已禁用的功能 : 19.24 GB\n\
推荐使用组件存储清理 : 是\n"
    }

    #[test]
    fn decode_dism_output_handles_utf8_chinese_bytes() {
        let decoded = decode_dism_output(dism_fixture().as_bytes());
        assert_eq!(decoded, dism_fixture());
        let report = parse_dism_analyze(&decoded);
        assert_eq!(report.recommended, Some(true));
        assert!((report.backup_gb.unwrap() - 19.24).abs() < 0.01);
    }

    #[test]
    fn decode_dism_output_handles_gbk_chinese_bytes() {
        let (bytes, _, _) = encoding_rs::GBK.encode(dism_fixture());
        let decoded = decode_dism_output(bytes.as_ref());
        assert_eq!(decoded, dism_fixture());
        let report = parse_dism_analyze(&decoded);
        assert_eq!(report.recommended, Some(true));
        assert!((report.backup_gb.unwrap() - 19.24).abs() < 0.01);
    }

    #[test]
    fn decode_dism_output_handles_utf16le_bom() {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(
            dism_fixture()
                .encode_utf16()
                .flat_map(|unit| unit.to_le_bytes()),
        );
        let decoded = decode_dism_output(&bytes);
        assert_eq!(decoded, dism_fixture());
        let report = parse_dism_analyze(&decoded);
        assert_eq!(report.recommended, Some(true));
        assert!((report.backup_gb.unwrap() - 19.24).abs() < 0.01);
    }

    #[test]
    fn decode_dism_output_handles_utf16be_bom() {
        let mut bytes = vec![0xFE, 0xFF];
        bytes.extend(
            dism_fixture()
                .encode_utf16()
                .flat_map(|unit| unit.to_be_bytes()),
        );
        assert_eq!(decode_dism_output(&bytes), dism_fixture());
    }

    #[test]
    fn decode_dism_output_handles_utf8_bom() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(dism_fixture().as_bytes());
        assert_eq!(decode_dism_output(&bytes), dism_fixture());
    }

    #[test]
    fn decode_dism_output_handles_english_bytes() {
        let sample = "Actual Size of Component Store : 27.76 GB\n\
Backups and Disabled Features : 19.24 GB\n\
Component Store Cleanup Recommended : Yes\n";
        let decoded = decode_dism_output(sample.as_bytes());
        assert_eq!(decoded, sample);
        let report = parse_dism_analyze(&decoded);
        assert_eq!(report.recommended, Some(true));
        assert!((report.backup_gb.unwrap() - 19.24).abs() < 0.01);
    }

    #[test]
    fn dism_report_score_is_case_insensitive_for_english_markers() {
        assert_eq!(
            dism_report_score("BACKUPS AND DISABLED FEATURES\nCOMPONENT STORE CLEANUP"),
            2
        );
    }

    #[test]
    fn decode_dism_output_prefers_utf8_when_candidate_scores_tie() {
        let sample = "UTF-8 原文 🦀\n";
        let (gbk, _, _) = encoding_rs::GBK.decode(sample.as_bytes());
        assert_eq!(dism_report_score(sample), dism_report_score(&gbk));
        assert_eq!(decode_dism_output(sample.as_bytes()), sample);
    }

    #[test]
    fn decode_dism_output_preserves_utf8_failure_tail() {
        let bytes = "错误：组件存储清理未完成（退出码 87）。".as_bytes();
        let text = decode_dism_output(bytes);
        assert!(text.contains("组件存储清理未完成"));
    }

    #[test]
    fn parse_dism_analyze_not_recommended() {
        let sample = "推荐使用组件存储清理 : 否\n";
        assert_eq!(parse_dism_analyze(sample).recommended, Some(false));
    }
}
