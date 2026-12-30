//! 磁盘扫描引擎：并行遍历目录、聚合大小、剪枝生成树，供前端 TreeMap 使用。

use crate::knowledge::{self, Category, Safety};
use jwalk::WalkDir;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

/// 每层保留的子项数量上限，其余聚合为「其他」。
pub const TOP_N_PER_LEVEL: usize = 30;
/// 返回给前端的树的最大深度（从扫描根算起）。
pub const MAX_DEPTH: usize = 4;

/// 树节点，直接序列化给前端（也用于扫描结果缓存的存取）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeNode {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub is_dir: bool,
    /// 该目录是否还有更深内容未展开（前端据此决定能否继续下钻）。
    pub has_children: bool,
    pub category: Category,
    pub friendly_name: String,
    pub description: String,
    pub safety: Safety,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub children: Vec<TreeNode>,
}

/// 扫描进度事件（emit 给前端）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub files_scanned: u64,
    pub bytes_scanned: u64,
    pub current_path: String,
    pub done: bool,
    /// 精确百分比（MFT 引擎提供；慢速引擎为 None，由前端按字节估算）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<f32>,
    /// 阶段文案，如「正在读取文件表（极速）」
    pub phase: String,
}

/// 盘符信息。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveInfo {
    pub letter: String,
    pub mount_point: String,
    pub total: u64,
    pub free: u64,
    pub used: u64,
}

/// 内部：先把整棵目录的大小聚合到一张「路径 -> (自身大小, 是否目录)」的表里。
struct SizeIndex {
    /// 每个目录的递归总大小
    dir_sizes: HashMap<PathBuf, u64>,
    /// 每个目录的直接子项（文件或子目录）
    children: HashMap<PathBuf, Vec<PathBuf>>,
    /// 文件大小
    file_sizes: HashMap<PathBuf, u64>,
    /// 每个目录的内容构成（按扩展名分组的累计字节数），用于未知目录的启发式推断
    dir_profiles: HashMap<PathBuf, [u64; knowledge::EXT_GROUP_COUNT]>,
}

/// 挂载点是否为盘符根目录（形如 `C:\`）。
/// 文件夹挂载卷（如 Windows 沙盒把虚拟磁盘挂到 C 盘下文件夹，issue #6）一律 false。
pub fn is_drive_root(mount: &str) -> bool {
    let bytes = mount.as_bytes();
    matches!(bytes.len(), 2 | 3)
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'\\')
}

/// 枚举系统盘符（只收盘符根目录的卷，按盘符去重）。
pub fn list_drives() -> Vec<DriveInfo> {
    use sysinfo::Disks;
    let disks = Disks::new_with_refreshed_list();
    let mut out = Vec::new();
    for disk in disks.list() {
        let mount = disk.mount_point().to_string_lossy().to_string();
        // 只收盘符根目录的卷：挂载到文件夹的卷（沙盒虚拟磁盘等）不进入盘符列表
        if !is_drive_root(&mount) {
            continue;
        }
        let letter = mount.chars().next().map(|c| c.to_string()).unwrap_or_default();
        let total = disk.total_space();
        let free = disk.available_space();
        out.push(DriveInfo {
            letter,
            mount_point: mount,
            total,
            free,
            used: total.saturating_sub(free),
        });
    }
    // 按盘符去重兜底（同盘符多卷时保留首个，大小写归一），再按挂载点排序
    out.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));
    let mut seen = std::collections::HashSet::new();
    out.retain(|d| seen.insert(d.letter.to_ascii_uppercase()));
    out
}

/// 并行遍历 root，构建大小索引；cancel 置位时中断并返回 None（供下钻统计取消复用）。
/// 复杂度收敛为 O(文件数 + 目录数)：遍历只登记直接文件，再按深度自底向上向父目录汇总一次，
/// 不再逐文件沿父链爬到底并用 Vec::contains 去重。`file_sizes` 只保留展示层（MAX_DEPTH 内目录）的直接文件，
/// 深层文件仍计入目录总大小与 has_children，但不为它们常驻哈希表。
fn build_index(
    root: &Path,
    app: Option<&AppHandle>,
    cancel: Option<&AtomicBool>,
    mut walk_progress: Option<&mut dyn FnMut(u64, u64)>,
) -> Option<(SizeIndex, u64, u64)> {
    let mut files_scanned: u64 = 0;
    let mut bytes_scanned: u64 = 0;
    let mut all_dirs: Vec<(PathBuf, usize)> = Vec::new();
    let mut direct_files: HashMap<PathBuf, Vec<(PathBuf, u64)>> = HashMap::new();

    let mut last_emit = Instant::now();
    let mut last_walk_emit = Instant::now();
    let mut last_path = String::new();

    for entry in WalkDir::new(root)
        .skip_hidden(false)
        .parallelism(jwalk::Parallelism::RayonDefaultPool {
            busy_timeout: Duration::from_secs(5),
        })
        .into_iter()
        .flatten()
    {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return None;
        }

        let path = entry.path();
        if entry.file_type().is_dir() {
            let depth = path
                .strip_prefix(root)
                .map(|rel| rel.components().count())
                .unwrap_or(0);
            all_dirs.push((path.clone(), depth));
        } else if entry.file_type().is_file() {
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if let Some(parent) = path.parent() {
                direct_files
                    .entry(parent.to_path_buf())
                    .or_default()
                    .push((path.clone(), size));
            }
            files_scanned += 1;
            bytes_scanned += size;
            last_path = path.to_string_lossy().to_string();
        }

        // 主扫描每 500ms 上报一次 scan-progress；下钻统计每 200ms 单独回调，避免高频刷事件
        if last_emit.elapsed() >= Duration::from_millis(500) {
            if let Some(app) = app {
                let _ = app.emit(
                    "scan-progress",
                    ScanProgress {
                        files_scanned,
                        bytes_scanned,
                        current_path: last_path.clone(),
                        done: false,
                        percent: None,
                        phase: "正在遍历目录".to_string(),
                    },
                );
            }
            last_emit = Instant::now();
        }
        if last_walk_emit.elapsed() >= Duration::from_millis(200) {
            if let Some(cb) = walk_progress.as_deref_mut() {
                cb(files_scanned, bytes_scanned);
            }
            last_walk_emit = Instant::now();
        }
    }

    // 按深度降序自底向上：处理父目录时其子目录的累计值已就位（聚合阶段同样响应取消，尽快释放守卫槽位）
    all_dirs.sort_by(|a, b| b.1.cmp(&a.1));
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return None;
    }
    let mut dir_sizes: HashMap<PathBuf, u64> = HashMap::with_capacity(all_dirs.len());
    let mut subtree_files: HashMap<PathBuf, usize> = HashMap::with_capacity(all_dirs.len());
    let mut dir_profiles: HashMap<PathBuf, [u64; knowledge::EXT_GROUP_COUNT]> =
        HashMap::with_capacity(all_dirs.len());
    let mut child_dirs: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    let root_buf = root.to_path_buf();

    for (dir, _depth) in &all_dirs {
        let mut dsize = 0u64;
        let mut fcount = 0usize;
        let mut dprof = [0u64; knowledge::EXT_GROUP_COUNT];
        if let Some(fs) = direct_files.get(dir) {
            for (fp, fsz) in fs {
                dsize = dsize.saturating_add(*fsz);
                fcount += 1;
                let g = knowledge::ext_group(fp);
                dprof[g] = dprof[g].saturating_add(*fsz);
            }
        }
        dir_sizes.insert(dir.clone(), dsize);
        subtree_files.insert(dir.clone(), fcount);
        dir_profiles.insert(dir.clone(), dprof);
    }

    // 第二个同序（深度降序）循环：每个目录把已含后代的总量只向父目录累加一次，子写父不回头改子
    for (i, (dir, _depth)) in all_dirs.iter().enumerate() {
        if i % 1024 == 0 && cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return None;
        }
        if dir == &root_buf {
            continue;
        }
        if let Some(parent) = dir.parent() {
            let cur_size = dir_sizes.get(dir).copied().unwrap_or(0);
            let cur_files = subtree_files.get(dir).copied().unwrap_or(0);
            let cur_prof = dir_profiles.get(dir).copied().unwrap_or([0; knowledge::EXT_GROUP_COUNT]);
            if cur_files > 0 {
                if let Some(ps) = dir_sizes.get_mut(parent) {
                    *ps = ps.saturating_add(cur_size);
                }
                if let Some(pf) = subtree_files.get_mut(parent) {
                    *pf += cur_files;
                }
                if let Some(pp) = dir_profiles.get_mut(parent) {
                    for g in 0..knowledge::EXT_GROUP_COUNT {
                        pp[g] = pp[g].saturating_add(cur_prof[g]);
                    }
                }
                child_dirs
                    .entry(parent.to_path_buf())
                    .or_default()
                    .push(dir.clone());
            }
        }
    }

    // 与旧口径一致：整棵子树没有任何文件的目录不进 dir_sizes/children，也不充当 has_children；
    // 0 字节文件计入 file_sizes/children。每个子目录最多入父列表一次，天然无重复。
    let mut out_sizes: HashMap<PathBuf, u64> = HashMap::with_capacity(dir_sizes.len());
    let mut out_profiles: HashMap<PathBuf, [u64; knowledge::EXT_GROUP_COUNT]> = HashMap::new();
    let mut children: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    let mut file_sizes: HashMap<PathBuf, u64> = HashMap::new();

    for (dir, depth) in &all_dirs {
        if subtree_files.get(dir).copied().unwrap_or(0) == 0 {
            continue;
        }
        out_sizes.insert(dir.clone(), dir_sizes[dir]);
        out_profiles.insert(dir.clone(), dir_profiles[dir]);

        let mut kids: Vec<PathBuf> = Vec::new();
        if let Some(fs) = direct_files.get(dir) {
            for (fp, fsz) in fs {
                kids.push(fp.clone());
                if *depth < MAX_DEPTH {
                    file_sizes.insert(fp.clone(), *fsz);
                }
            }
        }
        if let Some(cds) = child_dirs.get(dir) {
            kids.extend(cds.iter().cloned());
        }
        children.insert(dir.clone(), kids);
    }

    Some((
        SizeIndex {
            dir_sizes: out_sizes,
            children,
            file_sizes,
            dir_profiles: out_profiles,
        },
        bytes_scanned,
        files_scanned,
    ))
}

/// 本次开机内核实际启用的页面文件清单（注册表 ExistingPageFiles，形如 `\??\C:\pagefile.sys`）。
/// 读取失败返回 None——此时对 pagefile.sys 一律维持保守的「系统文件·保留」。
fn active_pagefiles() -> Option<Vec<String>> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management")
        .ok()?;
    let entries: Vec<String> = key.get_value("ExistingPageFiles").ok()?;
    Some(
        entries
            .iter()
            .map(|e| e.trim_start_matches(r"\??\").trim().to_lowercase())
            .filter(|e| !e.is_empty())
            .collect(),
    )
}

/// 本次开机时刻（当前时间减去系统运行时长）。
fn boot_time() -> Option<std::time::SystemTime> {
    let uptime_ms = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
    std::time::SystemTime::now().checked_sub(std::time::Duration::from_millis(uptime_ms))
}

/// 孤儿页面文件判定（纯函数，供单测）：
/// 在用的页面文件每次开机都会被内核打开并写入——不在开机启用清单、
/// 且自本次开机以来从未被写过的，即为历史配置遗留的孤儿文件。
/// 证据不足（清单/时间读不到）时返回 false，保守维持「系统文件·保留」。
fn is_orphan_pagefile_by(
    path_lower: &str,
    active: Option<&[String]>,
    last_write: Option<std::time::SystemTime>,
    boot: Option<std::time::SystemTime>,
) -> bool {
    let Some(active) = active else { return false };
    if active.iter().any(|a| a == path_lower) {
        return false;
    }
    match (last_write, boot) {
        (Some(w), Some(b)) => w < b,
        _ => false,
    }
}

/// pagefile.sys 节点的动态精修：孤儿 → 改标「历史遗留」，在用/不确定 → 维持原判。
fn refine_pagefile_hit(path: &Path, hit: &mut knowledge::KnowledgeHit) {
    let lower = path.to_string_lossy().to_lowercase();
    if !lower.ends_with("pagefile.sys") {
        return;
    }
    let active = active_pagefiles();
    let last_write = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    if is_orphan_pagefile_by(&lower, active.as_deref(), last_write, boot_time()) {
        hit.category = knowledge::Category::Cache;
        hit.friendly_name = "孤儿页面文件 (历史遗留)".to_string();
        hit.description = "这不是系统正在使用的虚拟内存文件：它不在本次开机的启用清单里，\
            而且自上次开机前就没再被写过——通常是页面文件挪过位置后留下的旧文件。\
            正在使用的页面文件不会显示此提示。确认后可手动删除（需管理员权限）。"
            .to_string();
        hit.safety = knowledge::Safety::Caution;
    }
}

/// 从索引里构建以 `dir` 为根的树，限制深度与每层数量。
fn build_tree(index: &SizeIndex, dir: &Path, depth: usize) -> TreeNode {
    let path_str = dir.to_string_lossy().to_string();
    let size = index.dir_sizes.get(dir).copied().unwrap_or(0);
    let mut hit = knowledge::classify(&path_str);
    // 名字认不出的目录，按内容构成推断（不只看目录名）
    if hit.category == knowledge::Category::Other {
        if let Some(profile) = index.dir_profiles.get(dir) {
            if let Some(h) = knowledge::profile_classify(profile) {
                hit = h;
            }
        }
    }
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path_str.clone());

    let empty = Vec::new();
    let child_paths = index.children.get(dir).unwrap_or(&empty);
    let has_children = !child_paths.is_empty();

    // 达到最大深度：不再展开，只标记是否还有下级
    if depth >= MAX_DEPTH {
        return TreeNode {
            name,
            path: path_str,
            size,
            is_dir: true,
            has_children,
            category: hit.category,
            friendly_name: hit.friendly_name,
            description: hit.description,
            safety: hit.safety,
            children: Vec::new(),
        };
    }

    // 收集子节点（目录递归，文件直接建叶子）
    let mut kids: Vec<TreeNode> = Vec::new();
    for child in child_paths {
        if index.dir_sizes.contains_key(child) {
            kids.push(build_tree(index, child, depth + 1));
        } else if let Some(fsize) = index.file_sizes.get(child) {
            let cpath = child.to_string_lossy().to_string();
            let mut chit = knowledge::classify(&cpath);
            // pagefile.sys 动态精修：孤儿文件改标「历史遗留」（检测只读，不提供删除）
            refine_pagefile_hit(child, &mut chit);
            let cname = child
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            kids.push(TreeNode {
                name: cname,
                path: cpath,
                size: *fsize,
                is_dir: false,
                has_children: false,
                category: chit.category,
                friendly_name: chit.friendly_name,
                description: chit.description,
                safety: chit.safety,
                children: Vec::new(),
            });
        }
    }

    kids.sort_by(|a, b| b.size.cmp(&a.size));

    // 剪枝：超过 TOP_N 的聚合成「其他」
    if kids.len() > TOP_N_PER_LEVEL {
        let overflow: Vec<TreeNode> = kids.split_off(TOP_N_PER_LEVEL);
        let other_size: u64 = overflow.iter().map(|k| k.size).sum();
        let count = overflow.len();
        if other_size > 0 {
            kids.push(TreeNode {
                name: format!("其他 ({} 项)", count),
                path: format!("{}::__others__", path_str),
                size: other_size,
                is_dir: false,
                has_children: false,
                category: Category::Other,
                friendly_name: format!("其他 {} 个较小项目", count),
                description: "这些项目单个占用较小，已合并显示。".to_string(),
                safety: Safety::Keep,
                children: Vec::new(),
            });
        }
    }

    TreeNode {
        name,
        path: path_str,
        size,
        is_dir: true,
        has_children,
        category: hit.category,
        friendly_name: hit.friendly_name,
        description: hit.description,
        safety: hit.safety,
        children: kids,
    }
}

/// 盘符根目录（如 "C:\\"）且文件系统为 NTFS 时，才能走 MFT 直读。
pub(crate) fn is_ntfs_drive_root(root: &str) -> bool {
    if !is_drive_root(root) {
        return false;
    }
    use sysinfo::Disks;
    let disks = Disks::new_with_refreshed_list();
    disks.list().iter().any(|d| {
        d.mount_point()
            .to_string_lossy()
            .to_uppercase()
            .starts_with(&root[..2].to_uppercase())
            && d.file_system().to_string_lossy().eq_ignore_ascii_case("NTFS")
    })
}

/// MFT 引擎的进度转发：直接携带后端算出的精确百分比与阶段文案。
fn emit_mft_progress(app: Option<&AppHandle>, files: u64, bytes: u64, percent: f32, phase: &str) {
    if let Some(app) = app {
        let _ = app.emit(
            "scan-progress",
            ScanProgress {
                files_scanned: files,
                bytes_scanned: bytes,
                current_path: String::new(),
                done: false,
                percent: Some(percent),
                phase: format!("{}（极速）", phase),
            },
        );
    }
}

/// 扫描一个根目录，返回剪枝后的树。发送进度事件（需要 AppHandle）。
///
/// 三级引擎调度：后台服务 MFT（秒级）→ 本进程 MFT（已提权时）→ jwalk 遍历（永不失败的兜底）。
pub fn scan(root: &str, app: Option<&AppHandle>) -> Result<TreeNode, String> {
    let root_path = PathBuf::from(root);
    if !root_path.exists() {
        return Err(format!("路径不存在：{}", root));
    }

    if is_ntfs_drive_root(root) {
        // 优先让后台服务扫（主程序无需管理员权限）
        let by_service = crate::svc_client::scan_via_service(root, |f, b, p, ph| {
            emit_mft_progress(app, f, b, p, ph)
        });
        let tree = match by_service {
            Ok(tree) => Some(tree),
            // 服务不在：若本进程已提权（开发模式/用户以管理员运行）则直读 MFT
            Err(_) => {
                crate::mft_scan::scan_mft(root, |f, b, p, ph| emit_mft_progress(app, f, b, p, ph))
                    .ok()
            }
        };
        // 空树视为引擎异常（如 MFT 解析边界情况）：宁可落回慢速遍历，也不把空结果当成果
        let tree = tree.filter(|t| t.size > 0 && !t.children.is_empty());
        if let Some(tree) = tree {
            if let Some(app) = app {
                let _ = app.emit(
                    "scan-progress",
                    ScanProgress {
                        files_scanned: 0,
                        bytes_scanned: tree.size,
                        current_path: String::new(),
                        done: true,
                        percent: Some(100.0),
                        phase: String::new(),
                    },
                );
            }
            return Ok(tree);
        }
        // 两条快路径都不可用，落回 jwalk 慢速遍历
    }

    let Some((index, _total, files_total)) = build_index(&root_path, app, None, None) else {
        return Err("扫描已取消".to_string());
    };
    let tree = build_tree(&index, &root_path, 0);

    if let Some(app) = app {
        let _ = app.emit(
            "scan-progress",
            ScanProgress {
                files_scanned: files_total,
                bytes_scanned: tree.size,
                current_path: String::new(),
                done: true,
                percent: None,
                phase: String::new(),
            },
        );
    }
    Ok(tree)
}

/// 下钻进度事件（与主扫描 scan-progress 隔离，避免刷新主扫描状态）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubdirScanProgress {
    pub files_scanned: u64,
    pub bytes_scanned: u64,
}

static ACTIVE_SUBDIR_SCAN: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

struct SubdirScanGuard;

impl SubdirScanGuard {
    /// 单飞获取：若上一次统计尚未退出（如用户刚取消又点了别的目录），标记其取消并在工作线程短暂等它释放
    /// 槽位（最多 2 秒），拿到的是全新 AtomicBool——旧任务 Drop 清空槽位只会发生在新任务占位之前，不会误清新槽位。
    fn acquire() -> Result<(Self, Arc<AtomicBool>), String> {
        for _ in 0..80 {
            {
                let mut slot = ACTIVE_SUBDIR_SCAN.lock().unwrap_or_else(|e| e.into_inner());
                match slot.as_ref() {
                    None => {
                        let flag = Arc::new(AtomicBool::new(false));
                        *slot = Some(flag.clone());
                        return Ok((Self, flag));
                    }
                    Some(prev) => {
                        prev.store(true, Ordering::Relaxed);
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        Err("上一个深入统计仍在收尾，请稍候几秒再试。".to_string())
    }
}

impl Drop for SubdirScanGuard {
    fn drop(&mut self) {
        let mut slot = ACTIVE_SUBDIR_SCAN.lock().unwrap_or_else(|e| e.into_inner());
        *slot = None;
    }
}

/// 取消正在进行的深层目录下钻统计（幂等；无进行中任务返回 false）。
pub fn cancel_subdir_scan() -> bool {
    let slot = ACTIVE_SUBDIR_SCAN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(flag) = slot.as_ref() {
        flag.store(true, Ordering::Relaxed);
        true
    } else {
        false
    }
}

/// 深层剪枝目录的按需只读统计：单飞执行、支持取消与独立进度事件。
pub fn run_subdir_scan(app: &AppHandle, root: &Path) -> Result<TreeNode, String> {
    if !root.exists() {
        return Err(format!("路径不存在：{}", root.display()));
    }
    let (_guard, cancel) = SubdirScanGuard::acquire()?;
    let mut cb = |files: u64, bytes: u64| {
        let _ = app.emit(
            "scan-dir-progress",
            SubdirScanProgress {
                files_scanned: files,
                bytes_scanned: bytes,
            },
        );
    };
    let Some((index, total, files_total)) = build_index(root, None, Some(&cancel), Some(&mut cb)) else {
        return Err("已取消统计".to_string());
    };
    // 补发一次最终计数，确保收尾阶段（建树）界面数字完整
    if cancel.load(Ordering::Relaxed) {
        return Err("已取消统计".to_string());
    }
    let _ = app.emit(
        "scan-dir-progress",
        SubdirScanProgress {
            files_scanned: files_total,
            bytes_scanned: total,
        },
    );
    Ok(build_tree(&index, root, 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, SystemTime};

    struct TempDirGuard(PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_temp_root(tag: &str) -> TempDirGuard {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let p = std::env::temp_dir().join(format!("db-scan-test-{tag}-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&p).expect("create temp root");
        TempDirGuard(p)
    }

    fn find_node<'a>(node: &'a TreeNode, name: &str) -> Option<&'a TreeNode> {
        if node.name == name {
            return Some(node);
        }
        node.children.iter().find_map(|c| find_node(c, name))
    }

    #[test]
    fn build_index_deep_sizes_has_children_and_pruning() {
        let root = make_temp_root("deep");
        // 深度链：d1(1)/d2(2)/d3(3)/d4(4) —— d4 下只放文件，d4 自身在 MAX_DEPTH 层剪枝
        let d4 = root.0.join("d1/d2/d3/d4");
        fs::create_dir_all(&d4).unwrap();
        fs::write(d4.join("deep.bin"), vec![1u8; 100]).unwrap();
        // d4 下还有空子目录、文件在更深 d5 层：d4 依然 has_children=true 且大小包含全部后代
        fs::create_dir_all(d4.join("empty_child")).unwrap();
        fs::create_dir_all(d4.join("d5")).unwrap();
        fs::write(d4.join("d5/deeper.bin"), vec![2u8; 50]).unwrap();

        // 根目录一个 0 字节直接文件 + 一个全空子树目录
        fs::write(root.0.join("zero.dat"), b"").unwrap();
        fs::create_dir_all(root.0.join("empty_tree/child")).unwrap();

        let (index, total, files_total) = build_index(&root.0, None, None, None).expect("not cancelled");
        assert_eq!(total, 150);
        assert_eq!(files_total, 3);

        let tree = build_tree(&index, &root.0, 0);
        assert_eq!(tree.size, 150);
        // 0 字节直接文件保留为子节点；空目录树不占子节点
        assert!(tree.children.iter().any(|c| c.name == "zero.dat" && c.size == 0));
        assert!(!tree.children.iter().any(|c| c.name == "empty_tree"));

        let d4_node = find_node(&tree, "d4").expect("d4 in tree");
        assert_eq!(d4_node.size, 150);
        assert!(d4_node.children.is_empty(), "MAX_DEPTH 层不展开子项");
        assert!(d4_node.has_children, "只含文件的 MAX_DEPTH 目录仍须可下钻");

        // 模拟钻入 d4（scan_dir 视角）：单独以 d4 为根构建时 depth 从 0 起算，直接文件作为叶子出现
        let (sub_idx, _, sub_files) = build_index(&d4, None, None, None).expect("subdir scan");
        assert_eq!(sub_files, 2);
        let sub_tree = build_tree(&sub_idx, &d4, 0);
        assert_eq!(sub_tree.size, 150);
        assert!(sub_tree.children.iter().any(|c| c.name == "deep.bin" && c.size == 100));
        assert!(sub_tree.children.iter().any(|c| c.name == "d5"));
        assert!(!sub_tree.children.iter().any(|c| c.name == "empty_child"));
    }

    #[test]
    fn build_index_ignores_subtree_without_files() {
        let root = make_temp_root("empty");
        fs::create_dir_all(root.0.join("only_empty/a/b")).unwrap();
        let (index, total, files_total) = build_index(&root.0, None, None, None).unwrap();
        assert_eq!(total, 0);
        assert_eq!(files_total, 0);
        let tree = build_tree(&index, &root.0, 0);
        assert_eq!(tree.size, 0);
        assert!(!tree.has_children);
        assert!(tree.children.is_empty());
    }

    #[test]
    fn build_index_cancel_returns_none() {
        let root = make_temp_root("cancel");
        fs::create_dir_all(root.0.join("sub")).unwrap();
        for i in 0..20 {
            fs::write(root.0.join(format!("sub/f{i}.txt")), b"hello").unwrap();
        }
        let flag = AtomicBool::new(true);
        assert!(build_index(&root.0, None, Some(&flag), None).is_none());

        // 预置 false：正常完成（取消响应本身由遍历循环逐项检查保证）
        flag.store(false, Ordering::Relaxed);
        assert!(build_index(&root.0, None, Some(&flag), None).is_some());
    }

    #[test]
    fn subdir_scan_guard_handoff_cancels_previous_and_acquires_after_release() {
        assert!(!cancel_subdir_scan(), "空闲时不应有可取消任务");
        let (guard1, flag1) = SubdirScanGuard::acquire().expect("first guard");

        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            let res = SubdirScanGuard::acquire().map(|(g, f)| {
                let flag2_cancelled = f.load(Ordering::Relaxed);
                (g, flag2_cancelled)
            });
            let _ = tx.send(res.map(|(g, fresh)| {
                drop(g); // 显式释放第二个守卫后再回执
                fresh
            }));
        });

        // 等第二个线程先标记 flag1 取消，再放掉 guard1 让位
        let mut saw_cancel = false;
        for _ in 0..100 {
            if flag1.load(Ordering::Relaxed) {
                saw_cancel = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(saw_cancel, "新任务应请求旧任务取消");
        drop(guard1);

        let got = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("handoff within timeout")
            .expect("second guard acquires after first released");
        assert!(!got, "新任务的取消标志必须是全新的 false");
        handle.join().unwrap();
        assert!(!cancel_subdir_scan(), "全部结束后恢复空闲");
    }

    #[test]
    fn drive_root_judgement() {
        // 盘符根目录：true（含不带尾斜杠、小写盘符）
        assert!(is_drive_root("C:\\"));
        assert!(is_drive_root("D:\\"));
        assert!(is_drive_root("c:"));
        // 文件夹挂载卷（issue #6：沙盒虚拟磁盘挂在 C 盘下文件夹）：false
        assert!(!is_drive_root("C:\\Users\\x\\Sandbox\\base-layer"));
        assert!(!is_drive_root("C:\\sandbox"));
        // 边界输入：false
        assert!(!is_drive_root(""));
        assert!(!is_drive_root(":\\"));
        assert!(!is_drive_root("1:\\"));
        assert!(!is_drive_root("C:\\\\"));
    }

    #[test]
    fn orphan_pagefile_judgement() {
        let active = vec!["c:\\pagefile.sys".to_string()];
        let boot = SystemTime::now() - Duration::from_secs(3600);
        let before_boot = Some(boot - Duration::from_secs(86400 * 30));
        let after_boot = Some(boot + Duration::from_secs(60));

        // 在开机启用清单里：无论时间戳如何，都不是孤儿
        assert!(!is_orphan_pagefile_by(
            "c:\\pagefile.sys",
            Some(&active),
            before_boot,
            Some(boot)
        ));
        // 不在清单 + 开机前就没写过：孤儿（样本机 D 盘 11GB 场景）
        assert!(is_orphan_pagefile_by(
            "d:\\pagefile.sys",
            Some(&active),
            before_boot,
            Some(boot)
        ));
        // 不在清单但开机后被写过：不确定，保守不判孤儿
        assert!(!is_orphan_pagefile_by(
            "d:\\pagefile.sys",
            Some(&active),
            after_boot,
            Some(boot)
        ));
        // 注册表读不到清单：一律保守
        assert!(!is_orphan_pagefile_by(
            "d:\\pagefile.sys",
            None,
            before_boot,
            Some(boot)
        ));
        // 时间证据缺失：一律保守
        assert!(!is_orphan_pagefile_by(
            "d:\\pagefile.sys",
            Some(&active),
            None,
            Some(boot)
        ));
    }
}
