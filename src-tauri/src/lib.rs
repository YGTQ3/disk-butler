// bloatware 模块始终编译：孤儿残留检测(scan/clean_orphans)已搬到「一键清理」属发布功能、依赖本模块；
// 「软件体检」相关命令仍由 feature_bloatware 门控是否注册（默认不注册=UI 不可达）。
// feature 关时软件体检那部分函数未被调用，允许 dead_code 以免告警。
#[cfg_attr(not(feature_bloatware), allow(dead_code))]
mod bloatware;
mod cache;
mod cleanup;
mod collector;
mod conda_env;
pub mod icon;
pub mod knowledge;
mod large_files;
mod memory;
pub mod mft_scan;
mod models;
mod ppt_tmp;
mod residue;
pub mod scan;
mod space_cache;
mod startup;
mod stats;
pub mod svc;
mod svc_client;

use cache::ScanCache;
use cleanup::{CleanupReport, CleanupScan, DeepAnalyzeReport, DeepCleanReport, SystemAnalyzeReport, SystemCleanReport};
use memory::MemoryReport;
use scan::{DriveInfo, TreeNode};
use startup::StartupItem;
use stats::CleanupStats;

/// 枚举系统盘符及容量。
#[tauri::command]
fn get_drives() -> Vec<DriveInfo> {
    scan::list_drives()
}

/// 空间洞察：只读盘点本地大模型文件（不删除）；结果落缓存供下次启动秒开。
#[tauri::command]
async fn scan_models(app: tauri::AppHandle) -> Result<models::ModelScan, String> {
    let custom_dirs = models::load_custom_dirs(&app);
    let scan = tauri::async_runtime::spawn_blocking(move || models::scan_models(&custom_dirs))
        .await
        .map_err(|e| format!("盘点模型失败：{}", e))?;
    space_cache::save(&app, "models", &scan);
    Ok(scan)
}

/// 读取模型管理用户自定义扫描目录。
#[tauri::command]
fn get_model_custom_dirs(app: tauri::AppHandle) -> Vec<String> {
    models::load_custom_dirs(&app)
}

/// 添加模型管理自定义扫描目录（仅校验存在性与持久化，不改写目标目录）。
#[tauri::command]
fn add_model_custom_dir(app: tauri::AppHandle, path: String) -> Result<Vec<String>, String> {
    models::add_custom_dir(&app, &path)
}

/// 移除模型管理自定义扫描目录。
#[tauri::command]
fn remove_model_custom_dir(app: tauri::AppHandle, path: String) -> Result<Vec<String>, String> {
    models::remove_custom_dir(&app, &path)
}

/// 空间洞察：只读扫描各盘大文件（不删除）；支持选盘、阈值与取消；完成时落缓存。
#[tauri::command]
async fn scan_large_files(
    app: tauri::AppHandle,
    drives: Option<Vec<String>>,
    min_size_mb: Option<u64>,
) -> Result<large_files::LargeFilesScan, String> {
    let scan_app = app.clone();
    let scan = tauri::async_runtime::spawn_blocking(move || {
        large_files::scan_large_files(Some(&scan_app), drives, min_size_mb)
    })
    .await
    .map_err(|e| format!("扫描大文件失败：{}", e))??;
    if !scan.cancelled {
        space_cache::save(&app, "large-files", &scan);
    }
    Ok(scan)
}

/// 取消正在进行的大文件扫描。
#[tauri::command]
fn cancel_large_files_scan() -> bool {
    large_files::cancel_scan()
}

/// 读取模型管理上次扫描缓存（无则 None）。
#[tauri::command]
fn load_models_cache(app: tauri::AppHandle) -> Option<space_cache::SpaceCache<models::ModelScan>> {
    space_cache::load(&app, "models")
}

/// 读取大文件上次扫描缓存（无则 None）。
#[tauri::command]
fn load_large_files_cache(
    app: tauri::AppHandle,
) -> Option<space_cache::SpaceCache<large_files::LargeFilesScan>> {
    space_cache::load(&app, "large-files")
}

/// 扫描指定根目录（如 "C:\\"），后台线程执行并推送进度事件，完成后自动写入本地缓存。
#[tauri::command]
async fn scan_drive(app: tauri::AppHandle, root: String) -> Result<TreeNode, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let tree = scan::scan(&root, Some(&app))?;
        cache::save(&app, &root, &tree);
        Ok(tree)
    })
    .await
    .map_err(|e| format!("扫描任务失败：{}", e))?
}

/// 读取某盘上次扫描的本地缓存（无则返回 null）。
#[tauri::command]
async fn load_scan_cache(app: tauri::AppHandle, root: String) -> Option<ScanCache> {
    tauri::async_runtime::spawn_blocking(move || cache::load(&app, &root))
        .await
        .ok()
        .flatten()
}

/// 按需下钻：扫描更深层目录（独立 scan-dir-progress 进度事件、支持取消、单飞防并发重扫）。
#[tauri::command]
async fn scan_dir(app: tauri::AppHandle, path: String) -> Result<TreeNode, String> {
    tauri::async_runtime::spawn_blocking(move || {
        scan::run_subdir_scan(&app, std::path::Path::new(&path))
    })
        .await
        .map_err(|e| format!("扫描任务失败：{}", e))?
}

/// 取消正在进行的下钻深入统计（只读，幂等）。
#[tauri::command]
fn cancel_scan_dir() -> bool {
    scan::cancel_subdir_scan()
}

/// 枚举白名单清理项及当前大小 + 磁盘空间水位（含磁盘扫描，后台线程执行）。
#[tauri::command]
async fn list_cleanup_items() -> Result<CleanupScan, String> {
    tauri::async_runtime::spawn_blocking(cleanup::list_items)
        .await
        .map_err(|e| format!("扫描清理项失败：{}", e))
}

/// 只读检测系统是否有挂起更新/待重启（供 DISM 分析/清理前预警，不提权）。
#[tauri::command]
fn check_update_pending() -> bool {
    cleanup::update_pending()
}

/// 高级：DISM 只读分析（需 UAC 授权，通常 1~4 分钟，不做任何更改）。
#[tauri::command]
async fn run_deep_analyze(app: tauri::AppHandle) -> Result<DeepAnalyzeReport, String> {
    use tauri::Emitter;
    tauri::async_runtime::spawn_blocking(move || {
        cleanup::deep_analyze(|percent| {
            let _ = app.emit(
                "dism-progress",
                cleanup::DismProgress {
                    phase: "analyze",
                    percent,
                },
            );
        })
    })
    .await
    .map_err(|e| format!("分析任务失败：{}", e))?
}

/// 中止正在进行的只读 DISM 分析（不接受路径参数，写后端独占随机哨兵文件）。
#[tauri::command]
fn cancel_deep_analyze() -> Result<bool, String> {
    cleanup::cancel_deep_analyze()
}

/// 高级：系统深度清理（DISM 组件存储，需 UAC 授权，耗时 5~20 分钟）。
#[tauri::command]
async fn run_deep_clean(app: tauri::AppHandle) -> Result<DeepCleanReport, String> {
    use tauri::Emitter;
    tauri::async_runtime::spawn_blocking(move || {
        let app_emit = app.clone();
        let r = cleanup::deep_clean(|percent| {
            let _ = app_emit.emit(
                "dism-progress",
                cleanup::DismProgress {
                    phase: "clean",
                    percent,
                },
            );
        })?;
        stats::record(&app, r.freed);
        Ok(r)
    })
    .await
    .map_err(|e| format!("深度清理任务失败：{}", e))?
}

/// 执行清理（只接受白名单 id，路径由后端重新解析）。
#[tauri::command]
async fn run_cleanup(app: tauri::AppHandle, ids: Vec<String>) -> Result<CleanupReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let r = cleanup::run(ids);
        // 记账用实际磁盘变化（而非各项 freed 之和），保证累计数字与用户可观测的 C 盘剩余空间一致
        stats::record(&app, r.free_after.saturating_sub(r.free_before));
        r
    })
    .await
    .map_err(|e| format!("清理任务失败：{}", e))
}

/// 高级 · PowerPoint 自动保存残留：只读扫描（按天分组展示交给前端）。
#[tauri::command]
async fn scan_powerpoint_tmp() -> Result<ppt_tmp::PptTmpScan, String> {
    tauri::async_runtime::spawn_blocking(ppt_tmp::scan)
        .await
        .map_err(|e| format!("扫描失败：{}", e))
}

/// 高级 · PowerPoint 自动保存残留：导出所选副本到用户指定位置
/// （收进新建子文件夹 folder_name，改名为 .pptx，并附 说明.txt 清单）。
#[tauri::command]
async fn export_powerpoint_tmp(
    names: Vec<String>,
    dest_dir: String,
    folder_name: String,
) -> Result<ppt_tmp::PptTmpExportReport, String> {
    tauri::async_runtime::spawn_blocking(move || ppt_tmp::export(&names, &dest_dir, &folder_name))
        .await
        .map_err(|e| format!("导出任务失败：{}", e))?
}

/// 高级 · PowerPoint 自动保存残留：永久删除所选副本（后端当场重扫白名单，不接受路径）。
#[tauri::command]
async fn clean_powerpoint_tmp(
    app: tauri::AppHandle,
    names: Vec<String>,
) -> Result<ppt_tmp::PptTmpCleanReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let r = ppt_tmp::clean(&names)?;
        if r.freed > 0 {
            stats::record(&app, r.freed);
        }
        Ok(r)
    })
    .await
    .map_err(|e| format!("清理任务失败：{}", e))?
}

/// 高级 · conda 环境总览：只读扫描本机 conda 环境与 pkgs 包缓存（不改任何东西）。
#[tauri::command]
async fn scan_conda_envs() -> Result<conda_env::CondaEnvScan, String> {
    tauri::async_runtime::spawn_blocking(conda_env::scan)
        .await
        .map_err(|e| format!("扫描 conda 环境失败：{}", e))
}

/// 高级 · conda 包缓存清理：只运行 conda 官方 `conda clean --all`（后台执行，不弹黑窗）。
#[tauri::command]
async fn clean_conda_pkgs(app: tauri::AppHandle) -> Result<conda_env::CondaCleanReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let r = conda_env::clean()?;
        if r.freed > 0 {
            stats::record(&app, r.freed);
        }
        Ok(r)
    })
    .await
    .map_err(|e| format!("清理 conda 包缓存失败：{}", e))?
}

/// 高级 · 工具残留：只读盘点固定清单内的工具缓存 / 数据目录（只返回存在的目录）。
#[tauri::command]
async fn scan_tool_residue() -> Result<residue::ToolResidueScan, String> {
    tauri::async_runtime::spawn_blocking(residue::scan_tool_residue)
        .await
        .map_err(|e| format!("扫描工具残留失败：{}", e))
}

/// 高级 · AppData 盘点：只读统计 Local / Roaming 顶层 ≥10 MB 的软件目录（只列事实）。
#[tauri::command]
async fn scan_appdata_inventory() -> Result<residue::AppDataInventory, String> {
    tauri::async_runtime::spawn_blocking(residue::scan_appdata_inventory)
        .await
        .map_err(|e| format!("盘点 AppData 目录失败：{}", e))
}

/// 高级 · 软件残留清理：只接受前端传来的 id（工具 catalog id / AppData 根+目录名），
/// 路径由后端按固定清单与安全规则重解析校验后再整目录删除。
#[tauri::command]
async fn clean_residue_items(
    app: tauri::AppHandle,
    ids: Vec<String>,
) -> Result<residue::ResidueCleanReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let r = residue::clean_items(&ids)?;
        if r.freed > 0 {
            stats::record(&app, r.freed);
        }
        Ok(r)
    })
    .await
    .map_err(|e| format!("清理任务失败：{}", e))?
}

/// 累计清理统计（本地持久化，仅用于成就感展示）。
#[tauri::command]
fn get_cleanup_stats(app: tauri::AppHandle) -> CleanupStats {
    stats::load(&app)
}

/// 高级：系统级清理（清系统临时目录 + Windows 更新下载缓存，需 UAC 授权，单次提权）。
#[tauri::command]
async fn run_deep_clean_system(app: tauri::AppHandle) -> Result<SystemCleanReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let r = cleanup::deep_clean_system()?;
        stats::record(&app, r.freed);
        Ok(r)
    })
    .await
    .map_err(|e| format!("系统清理任务失败：{}", e))?
}

/// 高级：系统级清理·只读分析（提权量出临时目录 + 更新缓存大小，不做任何更改）。
#[tauri::command]
async fn analyze_system_clean() -> Result<SystemAnalyzeReport, String> {
    tauri::async_runtime::spawn_blocking(cleanup::analyze_system_clean)
        .await
        .map_err(|e| format!("分析任务失败：{}", e))?
}

/// 枚举启动项（注册表 Run + 启动文件夹，含建议标签与运行内存）。
#[tauri::command]
async fn list_startup_items() -> Result<Vec<StartupItem>, String> {
    tauri::async_runtime::spawn_blocking(startup::list_items)
        .await
        .map_err(|e| format!("枚举启动项失败：{}", e))
}

/// 切换启动项启用/禁用（与任务管理器等效、可逆）。
#[tauri::command]
async fn set_startup_enabled(id: String, enabled: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || startup::set_enabled(&id, enabled))
        .await
        .map_err(|e| format!("切换失败：{}", e))?
}

/// 内存体检报告（水位 + 进程分组 Top20）。
#[tauri::command]
async fn memory_report() -> Result<MemoryReport, String> {
    tauri::async_runtime::spawn_blocking(memory::report)
        .await
        .map_err(|e| format!("内存体检失败：{}", e))
}

/// 页面文件一致性核验（注册表配置 vs 本次开机实际启用）。
#[tauri::command]
async fn pagefile_check() -> Result<memory::PagefileCheck, String> {
    tauri::async_runtime::spawn_blocking(memory::pagefile_check)
        .await
        .map_err(|e| format!("页面文件核验失败：{}", e))
}

/// 打开系统回收站窗口（虚拟目录，走 shell: 协议而非文件路径）。
#[tauri::command]
fn open_recycle_bin() -> Result<(), String> {
    cleanup::open_recycle_bin()
}

/// 生成规则采集报告（写到桌面，由用户自主决定是否分享）。
#[tauri::command]
async fn collect_rules(include_drives: bool) -> Result<collector::CollectResult, String> {
    tauri::async_runtime::spawn_blocking(move || collector::collect(include_drives))
        .await
        .map_err(|e| format!("采集失败：{}", e))?
}

/// 自检：后台 MFT 秒扫服务是否已注册。false = 已被移除、扫描将回退慢速遍历。
#[tauri::command]
fn scan_service_available() -> bool {
    svc_client::service_installed()
}

/// 一键修复：重装扫描服务恢复秒级加速（提权，弹一次 UAC）。
#[tauri::command]
async fn repair_scan_service() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(svc_client::repair_service)
        .await
        .map_err(|e| format!("修复任务失败：{}", e))?
}

/// 软件体检：陈述软件的客观行为（开机自启/后台常驻/占用较大），不定性、不点名（只读）。
#[cfg(feature_bloatware)]
#[tauri::command]
async fn scan_bloatware(app: tauri::AppHandle, include_all: bool) -> Result<bloatware::BloatwareScan, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let ignored = bloatware::load_ignored(&app);
        bloatware::scan(&ignored, include_all)
    })
    .await
    .map_err(|e| format!("软件体检失败：{}", e))
}

/// 一键卸载：运行指定软件自带的官方卸载程序（后端据 id 重读卸载命令）。
#[cfg(feature_bloatware)]
#[tauri::command]
async fn uninstall_software(id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || bloatware::uninstall(&id))
        .await
        .map_err(|e| format!("卸载任务失败：{}", e))?
}

/// 卸载后残留全景扫描：安装目录 + 各安装根下同名数据目录 + HKCU 注册表键（严格白名单）。
#[cfg(feature_bloatware)]
#[tauri::command]
async fn scan_residue(
    name: String,
    publisher: String,
    install_location: String,
) -> Result<bloatware::ResidueScanReport, String> {
    tauri::async_runtime::spawn_blocking(move || bloatware::scan_residue(&name, &publisher, &install_location))
        .await
        .map_err(|e| format!("残留扫描失败：{}", e))
}

/// 清理残留（目录+注册表键）：允许集合由后端当场重新推导，前端选中项必须命中才执行。
#[cfg(feature_bloatware)]
#[tauri::command]
async fn clean_residue(
    name: String,
    publisher: String,
    install_location: String,
    dirs: Vec<String>,
    reg_keys: Vec<String>,
) -> Result<bloatware::ResidueReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        bloatware::clean_residue(&name, &publisher, &install_location, dirs, reg_keys)
    })
    .await
    .map_err(|e| format!("清理残留失败：{}", e))
}

/// 软件体检白名单：记录/取消用户"不再提醒"某软件（本地持久化）。
#[cfg(feature_bloatware)]
#[tauri::command]
async fn bloatware_set_ignored(app: tauri::AppHandle, key: String, ignored: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || bloatware::set_ignored(&app, key, ignored))
        .await
        .map_err(|e| format!("更新失败：{}", e))
}

/// 打开 Windows「应用和功能」设置页（无卸载命令的软件兜底）。
#[tauri::command]
fn open_apps_settings() -> Result<(), String> {
    std::process::Command::new("explorer")
        .arg("ms-settings:appsfeatures")
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("打开设置失败：{}", e))
}

/// 系统文件修改入口：只接受白名单 kind，返回固定的 System32 组件与参数。
fn system_settings_target(
    kind: &str,
    system_root: &std::path::Path,
) -> Result<(std::path::PathBuf, &'static str), String> {
    let system32 = system_root.join("System32");
    match kind {
        "hibernation" => Ok((system32.join("control.exe"), "powercfg.cpl")),
        "virtual_memory" => Ok((system32.join("SystemPropertiesPerformance.exe"), "/pagefile")),
        _ => Err("不支持的设置入口".into()),
    }
}

/// 打开系统文件对应的 Windows 修改位置（只读跳转，不代改）。
/// 走后台线程：pagefile 入口会等用户处理 UAC，不能阻塞 UI。
#[tauri::command]
async fn open_system_settings(kind: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || open_system_settings_blocking(&kind))
        .await
        .map_err(|e| format!("打开系统设置失败：{e}"))?
}

fn open_system_settings_blocking(kind: &str) -> Result<(), String> {
    let system_root = std::env::var_os("SystemRoot").ok_or("找不到系统目录")?;
    let (program, arg) = system_settings_target(kind, std::path::Path::new(&system_root))?;
    if !program.is_file() {
        return Err("系统里没找到这个设置入口".into());
    }
    match kind {
        // Power Options 是 asInvoker，直接拉起即可，不弹 UAC。
        "hibernation" => std::process::Command::new(program)
            .arg(arg)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("没能打开系统设置：{e}")),
        // SystemPropertiesPerformance 是 highestAvailable，CreateProcess 会报 740；
        // 必须走 ShellExecute，让 Windows 自己弹 UAC，用户可取消。
        "virtual_memory" => shell_execute(&program, arg),
        _ => Err("不支持的设置入口".into()),
    }
}

fn shell_execute(program: &std::path::Path, arg: &str) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let verb: Vec<u16> = "open\0".encode_utf16().collect();
    let file: Vec<u16> = program.as_os_str().encode_wide().chain(Some(0)).collect();
    let params: Vec<u16> = format!("{arg}\0").encode_utf16().collect();
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            params.as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if result <= 32 {
        return Err(match result {
            5 => "需要管理员权限，已取消".into(),
            code => format!("没能打开系统设置（错误码 {code}）"),
        });
    }
    Ok(())
}

/// 停止某软件的后台服务与进程（提权，破占用/自我保护）。后端据 id 重读安装目录，不信任前端直传路径。
#[cfg(feature_bloatware)]
#[tauri::command]
async fn stop_software(id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || bloatware::stop_software(&id))
        .await
        .map_err(|e| format!("停止失败：{}", e))?
}

/// 强力卸载预览：列出将删除的安装目录/服务/计划任务/注册表项。
#[cfg(feature_bloatware)]
#[tauri::command]
async fn bloatware_force_preview(id: String) -> Result<bloatware::ForcePlan, String> {
    tauri::async_runtime::spawn_blocking(move || bloatware::force_preview(&id))
        .await
        .map_err(|e| format!("预览失败：{}", e))
}

/// 强力卸载：停/删服务、计划任务、进程、安装目录、注册表项（单次提权）。
#[cfg(feature_bloatware)]
#[tauri::command]
async fn force_uninstall_software(id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || bloatware::force_uninstall(&id))
        .await
        .map_err(|e| format!("强力卸载任务失败：{}", e))?
}

/// 设置主窗口是否始终置顶（卸载期间置顶，遮盖厂商弹窗）。
#[tauri::command]
fn set_always_on_top(window: tauri::Window, on: bool) -> Result<(), String> {
    window.set_always_on_top(on).map_err(|e| e.to_string())
}

/// 提权操作是否已真正开始（UAC 已授权）——供前端进度条从"授权"推进到"执行中"。
#[cfg(feature_bloatware)]
#[tauri::command]
fn op_started() -> bool {
    bloatware::op_started()
}

/// 前台打开软件自带的官方卸载程序（安全软件等自我保护软件走引导，不提权/不静默）。
#[cfg(feature_bloatware)]
#[tauri::command]
async fn open_official_uninstaller(id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || bloatware::open_official_uninstaller(&id))
        .await
        .map_err(|e| format!("打开失败：{}", e))?
}

/// AppData 孤儿残留扫描：已卸载软件的遗留目录（知识库确证可清 + 未知只列出）。
/// 事故下架（v0.7.11，docs/21）：误报在用软件，确定可用前不再上架——不注册进 invoke_handler。
#[allow(dead_code)]
#[tauri::command]
async fn scan_orphan_dirs() -> Result<bloatware::OrphanScan, String> {
    tauri::async_runtime::spawn_blocking(bloatware::scan_orphans)
        .await
        .map_err(|e| format!("残留检查失败：{}", e))
}

/// 清理孤儿残留目录：只接受后端当场重扫确证的白名单路径。
/// 事故下架（v0.7.11，docs/21）：随 scan_orphan_dirs 一并下架，不注册进 invoke_handler。
#[allow(dead_code)]
#[tauri::command]
async fn clean_orphan_dirs(paths: Vec<String>) -> Result<bloatware::ResidueReport, String> {
    tauri::async_runtime::spawn_blocking(move || bloatware::clean_orphans(paths))
        .await
        .map_err(|e| format!("清理失败：{}", e))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init());

    // 「软件体检」为未定稿大类功能：其命令仅在编译期开关 feature_bloatware 开启时注册，
    // 默认（公开包）不注册，与前端 __FEATURE_BLOATWARE__ 门控由同一环境变量驱动。
    #[cfg(feature_bloatware)]
    let builder = builder.invoke_handler(tauri::generate_handler![
        get_drives,
        scan_models,
        get_model_custom_dirs,
        add_model_custom_dir,
        remove_model_custom_dir,
        scan_large_files,
        cancel_large_files_scan,
        load_models_cache,
        load_large_files_cache,
        scan_drive,
        scan_dir,
        cancel_scan_dir,
        load_scan_cache,
        list_cleanup_items,
        run_cleanup,
        scan_powerpoint_tmp,
        export_powerpoint_tmp,
        clean_powerpoint_tmp,
        scan_conda_envs,
        clean_conda_pkgs,
        scan_tool_residue,
        scan_appdata_inventory,
        clean_residue_items,
        check_update_pending,
        run_deep_analyze,
        cancel_deep_analyze,
        run_deep_clean,
        run_deep_clean_system,
        analyze_system_clean,
        get_cleanup_stats,
        list_startup_items,
        set_startup_enabled,
        memory_report,
        pagefile_check,
        open_recycle_bin,
        collect_rules,
        scan_service_available,
        repair_scan_service,
        open_apps_settings,
        open_system_settings,
        set_always_on_top,
        scan_bloatware,
        uninstall_software,
        scan_residue,
        clean_residue,
        bloatware_set_ignored,
        stop_software,
        bloatware_force_preview,
        force_uninstall_software,
        op_started,
        open_official_uninstaller
    ]);
    #[cfg(not(feature_bloatware))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        get_drives,
        scan_models,
        get_model_custom_dirs,
        add_model_custom_dir,
        remove_model_custom_dir,
        scan_large_files,
        cancel_large_files_scan,
        load_models_cache,
        load_large_files_cache,
        scan_drive,
        scan_dir,
        cancel_scan_dir,
        load_scan_cache,
        list_cleanup_items,
        run_cleanup,
        scan_powerpoint_tmp,
        export_powerpoint_tmp,
        clean_powerpoint_tmp,
        scan_conda_envs,
        clean_conda_pkgs,
        scan_tool_residue,
        scan_appdata_inventory,
        clean_residue_items,
        check_update_pending,
        run_deep_analyze,
        cancel_deep_analyze,
        run_deep_clean,
        run_deep_clean_system,
        analyze_system_clean,
        get_cleanup_stats,
        list_startup_items,
        set_startup_enabled,
        memory_report,
        pagefile_check,
        open_recycle_bin,
        collect_rules,
        scan_service_available,
        repair_scan_service,
        open_apps_settings,
        open_system_settings,
        set_always_on_top
    ]);

    builder
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::system_settings_target;

    #[test]
    fn system_settings_target_is_whitelisted() {
        let root = std::path::Path::new(r"C:\Windows");

        let (program, arg) = system_settings_target("hibernation", root).unwrap();
        assert_eq!(program, root.join("System32").join("control.exe"));
        assert_eq!(arg, "powercfg.cpl");

        let (program, arg) = system_settings_target("virtual_memory", root).unwrap();
        assert_eq!(
            program,
            root.join("System32").join("SystemPropertiesPerformance.exe")
        );
        assert_eq!(arg, "/pagefile");

        assert!(system_settings_target("other", root).is_err());
    }
}
