//! MFT 直读扫描引擎（WizTree 同款原理）：一次性载入 NTFS 主文件表，
//! rayon 并行解析记录 + 记录号稠密数组聚合（无哈希、无逐记录堆分配），
//! 名字只在剪枝后的少量节点上按需读取，全盘统计秒级完成。
//! 需要管理员权限（打开 `\\.\C:` 裸卷句柄是系统硬性要求）。

use crate::knowledge::{self, Category, Safety};
use crate::scan::{TreeNode, MAX_DEPTH, TOP_N_PER_LEVEL};
use ntfs_reader::{
    Mft, NtfsAttributeType, NtfsFile, NtfsFileName, NtfsFileNamespace, Volume, FIRST_NORMAL_RECORD,
    ROOT_RECORD,
};
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// 上溯父链的最大深度（防御 MFT 数据损坏导致的环）。
const MAX_PARENT_DEPTH: usize = 1024;
/// 并行解析的分块大小（记录条数）。
const PAR_CHUNK: usize = 8192;

/// 无父记录的哨兵值。
const NO_PARENT: u64 = u64::MAX;
/// 非目录记录在稠密目录索引中的哨兵值。
const NOT_DIR: u32 = u32::MAX;

/// 全部 MFT 记录提炼出的信息（按记录号索引的稠密数组）。
struct Records {
    /// 记录号 -> 父目录记录号（NO_PARENT = 无效/未使用记录）
    parent: Vec<u64>,
    /// 记录号 -> 文件自身大小（目录为 0）
    size: Vec<u64>,
    /// 记录号 -> 是否目录
    is_dir: Vec<bool>,
    /// 记录号 -> 文件内容组（knowledge::ext_group 语义）
    ext: Vec<u8>,
}

/// 校验并规范化根路径："C:\" / "c:" -> ('C', "C:\")。
fn parse_root(root: &str) -> Result<(char, String), String> {
    let bytes = root.as_bytes();
    if bytes.len() < 2 || bytes.len() > 3 || bytes[1] != b':' || !bytes[0].is_ascii_alphabetic() {
        return Err(format!("MFT 扫描只支持盘符根目录：{}", root));
    }
    if bytes.len() == 3 && bytes[2] != b'\\' {
        return Err(format!("MFT 扫描只支持盘符根目录：{}", root));
    }
    let letter = (bytes[0] as char).to_ascii_uppercase();
    Ok((letter, format!("{}:\\", letter)))
}

/// 从 NtfsFileName 提取扩展名并归组。ntfs-reader 0.5 的 NtfsFileName 不再暴露原始 UTF-16
/// 字节（名字是内部私有数组），零堆分配的手写扫描不再可行，改走 to_os_string 一次分配 +
/// Path::extension（与其余三个已迁移仓库的做法一致）。
fn ext_group_of_name(name: &NtfsFileName) -> u8 {
    let os = name.to_os_string();
    let ext = std::path::Path::new(&os)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext {
        Some(e) => knowledge::ext_group_of(&e) as u8,
        None => knowledge::EXT_GROUP_OTHER as u8,
    }
}

struct RecInfo {
    parent: u64,
    is_dir: bool,
    size: u64,
    ext: u8,
}

/// 单条记录的单遍属性解析：一次遍历同时拿 $FILE_NAME（父目录/命名空间/扩展名）与 $DATA 大小。
/// attributes() 已覆盖属性列表指向的扩展记录（非驻留列表、reparse 名字、DOS-only 记录都在
/// 0.5.0 一并修好，见 CHANGELOG Fixed），此前为绕过这些库缺陷手写的三级取名
/// （best_file_name_raw/follow_resident_attr_list/resolve_name）不再需要。
fn parse_record(f: &NtfsFile) -> Option<RecInfo> {
    let mut parent: Option<u64> = None;
    let mut best_rank = 0u8; // 0=未找到 1=Posix 2=Win32
    let mut ext = knowledge::EXT_GROUP_OTHER as u8;

    for att in f.attributes() {
        match att.attribute_type() {
            Some(NtfsAttributeType::FileName) => {
                if best_rank >= 2 {
                    continue;
                }
                let Some(n) = att.file_name() else {
                    continue;
                };
                let rank = match n.namespace() {
                    Some(NtfsFileNamespace::Dos) => continue, // DOS 短名是硬链接别名，跳过防止重复计数
                    Some(NtfsFileNamespace::Win32 | NtfsFileNamespace::Win32AndDos) => 2,
                    _ => 1,
                };
                if rank > best_rank {
                    best_rank = rank;
                    parent = Some(n.parent_number());
                    ext = ext_group_of_name(&n);
                }
            }
            _ => {}
        }
    }

    let parent = match parent {
        Some(p) => p,
        None => {
            // 没有非 DOS 名字（罕见）：退回库的 best_name
            let n = f.best_name()?;
            ext = ext_group_of_name(&n);
            n.parent_number()
        }
    };

    // 默认（未命名）$DATA 流的大小：改走 data_streams()，而不是手动扫 $DATA 属性判断
    // att.name().is_some()——name() 对「确实无名」和「声明了名字但读不出（记录损坏）」
    // 都返回 None，两者无法用 name() 本身区分，会把损坏的命名流（ADS）错当成默认流计入大小。
    // data_streams() 内部能看到属性头的原始 name_length，正确排除后一种情况。
    let size = f
        .data_streams()
        .find(|s| s.name.is_none())
        .map(|s| s.size)
        .unwrap_or(0);

    Some(RecInfo { parent, is_dir: f.is_directory(), size, ext })
}

/// 第一遍：rayon 并行解析全部 MFT 记录。
/// progress(已发现文件数, 已统计字节数, 精确百分比)
fn collect_records<F: FnMut(u64, u64, f32)>(mft: &Mft, progress: &mut F) -> Records {
    let cap = mft.record_count() as usize;
    let mut parent = vec![NO_PARENT; cap];
    let mut size = vec![0u64; cap];
    let mut is_dir = vec![false; cap];
    let mut ext = vec![knowledge::EXT_GROUP_OTHER as u8; cap];

    let files_cnt = AtomicU64::new(0);
    let bytes_cnt = AtomicU64::new(0);
    let recs_done = AtomicU64::new(0);
    let finished = AtomicBool::new(false);

    std::thread::scope(|s| {
        let worker = s.spawn(|| {
            parent
                .par_chunks_mut(PAR_CHUNK)
                .zip(size.par_chunks_mut(PAR_CHUNK))
                .zip(is_dir.par_chunks_mut(PAR_CHUNK))
                .zip(ext.par_chunks_mut(PAR_CHUNK))
                .enumerate()
                .for_each(|(chunk_no, (((pc, sc), dc), ec))| {
                    let base = chunk_no * PAR_CHUNK;
                    let mut local_files = 0u64;
                    let mut local_bytes = 0u64;
                    for i in 0..pc.len() {
                        let number = (base + i) as u64;
                        // 系统元记录（$MFT/$Bitmap 等，<24）不进树，与目录遍历行为一致
                        if number < FIRST_NORMAL_RECORD || !mft.is_allocated(number) {
                            continue;
                        }
                        let Some(f) = mft.record(number) else {
                            continue;
                        };
                        // 扩展记录归属基记录，跳过避免重复计数
                        if !f.is_used() || f.is_extension() {
                            continue;
                        }
                        let Some(info) = parse_record(&f) else {
                            continue;
                        };
                        pc[i] = info.parent;
                        sc[i] = info.size;
                        dc[i] = info.is_dir;
                        ec[i] = info.ext;
                        if !info.is_dir {
                            local_files += 1;
                            local_bytes += info.size;
                        }
                    }
                    files_cnt.fetch_add(local_files, Ordering::Relaxed);
                    bytes_cnt.fetch_add(local_bytes, Ordering::Relaxed);
                    recs_done.fetch_add(pc.len() as u64, Ordering::Relaxed);
                });
            finished.store(true, Ordering::SeqCst);
        });

        // 主线程轮询原子计数器上报进度（rayon 工作线程内不便回调 FnMut）
        while !finished.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(100));
            progress(
                files_cnt.load(Ordering::Relaxed),
                bytes_cnt.load(Ordering::Relaxed),
                (recs_done.load(Ordering::Relaxed) as f32 / cap.max(1) as f32) * 100.0,
            );
        }
        let _ = worker.join();
    });
    progress(
        files_cnt.load(Ordering::Relaxed),
        bytes_cnt.load(Ordering::Relaxed),
        100.0,
    );

    let mut rec = Records { parent, size, is_dir, ext };
    // 根目录（记录号 5）强制兑底：files()/记录范围都不含它，且部分卷上根的 $FILE_NAME
    // 无法常规解析；根缺失会导致整棵树为空
    let r = ROOT_RECORD as usize;
    if r < rec.parent.len() {
        rec.parent[r] = ROOT_RECORD;
        rec.is_dir[r] = true;
    }
    rec
}

/// 第二遍产物：稠密目录索引（无哈希查找）。
struct DirIndex {
    /// 记录号 -> 稠密目录序号（NOT_DIR = 非目录）
    dir_idx: Vec<u32>,
    /// 目录序号 -> 递归总大小
    total_size: Vec<u64>,
    /// 目录序号 -> 直接子项记录号列表（目录 + 非空文件）
    children: Vec<Vec<u32>>,
    /// 目录序号 -> 递归内容构成（按扩展名分组）
    total_profile: Vec<[u64; knowledge::EXT_GROUP_COUNT]>,
}

fn aggregate(rec: &Records) -> DirIndex {
    let cap = rec.parent.len();

    // 目录稠密编号
    let mut dir_idx = vec![NOT_DIR; cap];
    let mut ndirs = 0u32;
    for i in 0..cap {
        if rec.is_dir[i] && rec.parent[i] != NO_PARENT {
            dir_idx[i] = ndirs;
            ndirs += 1;
        }
    }
    let n = ndirs as usize;
    let mut direct_size = vec![0u64; n];
    let mut direct_profile = vec![[0u64; knowledge::EXT_GROUP_COUNT]; n];
    let mut children: Vec<Vec<u32>> = vec![Vec::new(); n];

    // 一遍挂父子 + 累计各目录的「直接」大小与内容构成
    for i in 0..cap {
        let parent = rec.parent[i];
        if parent == NO_PARENT || i as u64 == ROOT_RECORD {
            continue;
        }
        let pd = if (parent as usize) < cap { dir_idx[parent as usize] } else { NOT_DIR };
        if pd == NOT_DIR {
            continue; // 父记录不是有效目录（孤儿），无法挂树
        }
        let pdi = pd as usize;
        if rec.is_dir[i] {
            children[pdi].push(i as u32);
        } else if rec.size[i] > 0 {
            children[pdi].push(i as u32);
            direct_size[pdi] += rec.size[i];
            direct_profile[pdi][rec.ext[i] as usize] += rec.size[i];
        }
    }

    // 每个目录把「直接量」沿父链上溯（O(目录数 × 深度)，远小于按文件上溯）
    let mut total_size = direct_size.clone();
    let mut total_profile = direct_profile.clone();
    for i in 0..cap {
        let di = dir_idx[i];
        if di == NOT_DIR || i as u64 == ROOT_RECORD {
            continue;
        }
        let (ds, dp) = (direct_size[di as usize], direct_profile[di as usize]);
        if ds == 0 {
            continue;
        }
        let mut cur = rec.parent[i];
        for _ in 0..MAX_PARENT_DEPTH {
            let c = cur as usize;
            if c >= cap {
                break;
            }
            let cdi = dir_idx[c];
            if cdi == NOT_DIR {
                break;
            }
            total_size[cdi as usize] += ds;
            let tp = &mut total_profile[cdi as usize];
            for g in 0..knowledge::EXT_GROUP_COUNT {
                tp[g] += dp[g];
            }
            if cur == ROOT_RECORD {
                break;
            }
            let next = rec.parent[c];
            if next == cur {
                break; // 防环
            }
            cur = next;
        }
    }

    DirIndex { dir_idx, total_size, children, total_profile }
}

/// 第三遍：从根出发建剪枝树。每层先按大小排序取 Top-N，
/// 只为保留下来的节点取名字、拼路径、做知识库分类。
fn build_tree(
    rec: &Records,
    index: &DirIndex,
    resolve_name: &dyn Fn(u64) -> String,
    number: u64,
    name: String,
    path: &str,
    depth: usize,
) -> TreeNode {
    let di = index.dir_idx[number as usize] as usize;
    let size = index.total_size[di];
    let mut hit = knowledge::classify(path);
    if hit.category == Category::Other {
        if let Some(h) = knowledge::profile_classify(&index.total_profile[di]) {
            hit = h;
        }
    }

    let child_recs = &index.children[di];
    let has_children = !child_recs.is_empty();

    // 达到最大深度：不再展开，只标记是否还有下级
    if depth >= MAX_DEPTH {
        return TreeNode {
            name,
            path: path.to_string(),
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

    // 先按大小剪枝，再为保留项构建节点（避免为海量被剪掉的子项取名/分类）
    let mut cand: Vec<(u32, u64)> = child_recs
        .iter()
        .map(|&c| {
            let cdi = index.dir_idx[c as usize];
            let csize = if cdi != NOT_DIR {
                index.total_size[cdi as usize]
            } else {
                rec.size[c as usize]
            };
            (c, csize)
        })
        .collect();
    cand.sort_by(|a, b| b.1.cmp(&a.1));

    let overflow_count = cand.len().saturating_sub(TOP_N_PER_LEVEL);
    let overflow_size: u64 = cand.iter().skip(TOP_N_PER_LEVEL).map(|&(_, s)| s).sum();
    cand.truncate(TOP_N_PER_LEVEL);

    let mut kids: Vec<TreeNode> = Vec::with_capacity(cand.len() + 1);
    for (c, csize) in cand {
        let crec = c as u64;
        let cname = resolve_name(crec);
        let child_path = if path.ends_with('\\') {
            format!("{}{}", path, cname)
        } else {
            format!("{}\\{}", path, cname)
        };
        if rec.is_dir[c as usize] {
            kids.push(build_tree(rec, index, resolve_name, crec, cname, &child_path, depth + 1));
        } else {
            let chit = knowledge::classify(&child_path);
            kids.push(TreeNode {
                name: cname,
                path: child_path,
                size: csize,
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

    if overflow_count > 0 && overflow_size > 0 {
        kids.push(TreeNode {
            name: format!("其他 ({} 项)", overflow_count),
            path: format!("{}::__others__", path),
            size: overflow_size,
            is_dir: false,
            has_children: false,
            category: Category::Other,
            friendly_name: format!("其他 {} 个较小项目", overflow_count),
            description: "这些项目单个占用较小，已合并显示。".to_string(),
            safety: Safety::Keep,
            children: Vec::new(),
        });
    }

    TreeNode {
        name,
        path: path.to_string(),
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

/// MFT 直读扫描入口。root 形如 "C:\\"。
/// progress(已发现文件数, 已统计字节数, 精确百分比 0~100, 阶段文案)
pub fn scan_mft<F: FnMut(u64, u64, f32, &str)>(
    root: &str,
    mut progress: F,
) -> Result<TreeNode, String> {
    let (letter, root_norm) = parse_root(root)?;
    // 载入整张 MFT（可达 GB 级）
    progress(0, 0, 0.0, "正在载入文件表");
    let volume = Volume::new(format!("\\\\.\\{}:", letter))
        .map_err(|e| format!("打开卷失败（需要管理员权限）：{:?}", e))?;
    let mft = Mft::new(volume).map_err(|e| format!("读取 MFT 失败：{:?}", e))?;

    let mut last = (0u64, 0u64);
    let rec = collect_records(&mft, &mut |f, b, p| {
        last = (f, b);
        progress(f, b, p, "正在统计文件");
    });

    progress(last.0, last.1, 100.0, "正在汇总目录");
    let index = aggregate(&rec);

    // 名字仅为最终保留的少量节点解析（best_name 兼容属性列表等边界）；
    // #<记录号> 兜底只留给真正损坏的记录，并告警使残留可见
    let resolve = |n: u64| -> String {
        mft.record(n)
            .and_then(|f| f.best_name())
            .map(|nm| nm.to_string())
            .unwrap_or_else(|| {
                eprintln!("[mft_scan] 记录 {n} 取名失败，回退 #{n}");
                format!("#{}", n)
            })
    };
    Ok(build_tree(&rec, &index, &resolve, ROOT_RECORD, root_norm.clone(), &root_norm, 0))
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MftLargeFilesResult {
    pub entries: Vec<crate::large_files::LargeFile>,
    pub total_size: u64,
    pub matched_count: u64,
    pub scanned_files: u64,
}

fn reconstruct_path(
    mft: &Mft,
    root_norm: &str,
    parent_rec: u64,
    file_name: &str,
    dir_cache: &mut std::collections::HashMap<u64, Option<(u64, String)>>,
) -> Option<(String, Vec<String>)> {
    let mut anc_dirs: Vec<String> = Vec::new();
    let mut cur = parent_rec;
    for _ in 0..MAX_PARENT_DEPTH {
        if cur == ROOT_RECORD {
            anc_dirs.reverse();
            let mut full = String::from(root_norm);
            for d in &anc_dirs {
                full.push_str(d);
                full.push('\\');
            }
            full.push_str(file_name);
            return Some((full, anc_dirs));
        }
        let info = dir_cache
            .entry(cur)
            .or_insert_with(|| {
                let rec = mft.record(cur)?;
                if !rec.is_used() || !rec.is_directory() {
                    return None;
                }
                let n = rec.best_name()?;
                Some((n.parent_number(), n.to_string()))
            })
            .clone()?;
        if info.0 == cur {
            return None; // 防环
        }
        anc_dirs.push(info.1);
        cur = info.0;
    }
    None
}

fn should_keep_mft_large_file(full_path: &str, anc_dirs: &[String], file_name: &str) -> bool {
    if crate::large_files::is_system_file(file_name) {
        return false;
    }
    if anc_dirs.iter().any(|d| d.starts_with('$')) {
        return false;
    }
    let skipped: Vec<&str> = anc_dirs
        .iter()
        .map(|s| s.as_str())
        .filter(|d| crate::large_files::skip_dir_name(d))
        .collect();
    if skipped.is_empty() {
        return true;
    }
    // 仅当被跳过的祖先目录全部都是 AppData 时，才允许 WSL / Docker 虚拟磁盘例外放行
    if skipped.iter().all(|d| d.eq_ignore_ascii_case("appdata")) {
        return crate::large_files::is_appdata_virtual_disk_exception(std::path::Path::new(
            full_path,
        ));
    }
    false
}

/// MFT 秒级大文件扫描：并行过滤出 >= min_size 的候选文件，再按需重建父路径并应用与 jwalk 一致的过滤口径。
pub fn scan_large_files_mft<F: FnMut(u64, u64, f32, &str)>(
    root: &str,
    min_size: u64,
    top_n: usize,
    cancel: Option<&AtomicBool>,
    mut progress: F,
) -> Result<MftLargeFilesResult, String> {
    let (letter, root_norm) = parse_root(root)?;
    let drive_str = letter.to_string();
    progress(0, 0, 0.0, "正在载入文件表");
    let volume = Volume::new(format!("\\\\.\\{}:", letter))
        .map_err(|e| format!("打开卷失败（需要管理员权限）：{:?}", e))?;
    let mft = Mft::new(volume).map_err(|e| format!("读取 MFT 失败：{:?}", e))?;

    let cap = mft.record_count() as usize;
    let files_cnt = AtomicU64::new(0);
    let bytes_cnt = AtomicU64::new(0);
    let recs_done = AtomicU64::new(0);
    let finished = AtomicBool::new(false);

    struct RawCandidate {
        parent: u64,
        size: u64,
        name: String,
    }

    let chunks = (cap + PAR_CHUNK - 1) / PAR_CHUNK;
    let mut candidates: Vec<RawCandidate> = Vec::new();

    std::thread::scope(|s| {
        let worker = s.spawn(|| {
            let chunk_hits: Vec<Vec<RawCandidate>> = (0..chunks)
                .into_par_iter()
                .map(|chunk_no| {
                    let mut local_hits = Vec::new();
                    if cancel.map(|c| c.load(Ordering::Relaxed)).unwrap_or(false) {
                        return local_hits;
                    }
                    let start = chunk_no * PAR_CHUNK;
                    let end = (start + PAR_CHUNK).min(cap);
                    let mut local_files = 0u64;
                    let mut local_bytes = 0u64;
                    for idx in start..end {
                        let number = idx as u64;
                        if number < FIRST_NORMAL_RECORD || !mft.is_allocated(number) {
                            continue;
                        }
                        let Some(f) = mft.record(number) else {
                            continue;
                        };
                        if !f.is_used() || f.is_extension() || f.is_directory() {
                            continue;
                        }
                        let size = f
                            .data_streams()
                            .find(|ds| ds.name.is_none())
                            .map(|ds| ds.size)
                            .unwrap_or(0);
                        local_files += 1;
                        local_bytes += size;
                        if size >= min_size {
                            if let Some(bn) = f.best_name() {
                                local_hits.push(RawCandidate {
                                    parent: bn.parent_number(),
                                    size,
                                    name: bn.to_string(),
                                });
                            }
                        }
                    }
                    files_cnt.fetch_add(local_files, Ordering::Relaxed);
                    bytes_cnt.fetch_add(local_bytes, Ordering::Relaxed);
                    recs_done.fetch_add((end - start) as u64, Ordering::Relaxed);
                    local_hits
                })
                .collect();
            finished.store(true, Ordering::SeqCst);
            chunk_hits
        });

        while !finished.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(100));
            progress(
                files_cnt.load(Ordering::Relaxed),
                bytes_cnt.load(Ordering::Relaxed),
                (recs_done.load(Ordering::Relaxed) as f32 / cap.max(1) as f32) * 100.0,
                "正在筛选大文件",
            );
        }
        if let Ok(parts) = worker.join() {
            for p in parts {
                candidates.extend(p);
            }
        }
    });

    let scanned_files = files_cnt.load(Ordering::Relaxed);
    let scanned_bytes = bytes_cnt.load(Ordering::Relaxed);
    if cancel.map(|c| c.load(Ordering::Relaxed)).unwrap_or(false) {
        return Ok(MftLargeFilesResult {
            entries: Vec::new(),
            total_size: 0,
            matched_count: 0,
            scanned_files,
        });
    }

    progress(scanned_files, scanned_bytes, 100.0, "正在整理路径");

    let mut dir_cache = std::collections::HashMap::new();
    let mut entries = Vec::new();
    let mut total_size = 0u64;
    let mut matched_count = 0u64;

    for cand in candidates {
        if cancel.map(|c| c.load(Ordering::Relaxed)).unwrap_or(false) {
            break;
        }
        let Some((full_path, anc_dirs)) =
            reconstruct_path(&mft, &root_norm, cand.parent, &cand.name, &mut dir_cache)
        else {
            continue;
        };
        if !should_keep_mft_large_file(&full_path, &anc_dirs, &cand.name) {
            continue;
        }
        let p = std::path::Path::new(&full_path);
        let modified = match std::fs::symlink_metadata(p) {
            Ok(m) => {
                if m.file_type().is_symlink() {
                    continue;
                }
                m.modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0)
            }
            Err(_) => 0,
        };
        let ext = p
            .extension()
            .map(|x| x.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        matched_count += 1;
        total_size += cand.size;
        entries.push(crate::large_files::LargeFile {
            name: cand.name,
            path: full_path,
            size: cand.size,
            modified,
            drive: drive_str.clone(),
            kind: crate::large_files::kind_of(&ext).to_string(),
        });
    }

    entries.sort_by(|a, b| b.size.cmp(&a.size));
    entries.truncate(top_n);

    Ok(MftLargeFilesResult {
        entries,
        total_size,
        matched_count,
        scanned_files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造一个最小目录结构：根(5) └ Windows(6) └ a.exe(7, 100B)，另有根下散文件 b.txt(8, 50B)
    fn sample_records() -> Records {
        let cap = 9;
        let mut rec = Records {
            parent: vec![NO_PARENT; cap],
            size: vec![0; cap],
            is_dir: vec![false; cap],
            ext: vec![knowledge::EXT_GROUP_OTHER as u8; cap],
        };
        rec.parent[5] = 5;
        rec.is_dir[5] = true; // 根（collect_records 保证的兑底状态）
        rec.parent[6] = 5;
        rec.is_dir[6] = true;
        rec.parent[7] = 6;
        rec.size[7] = 100;
        rec.parent[8] = 5;
        rec.size[8] = 50;
        rec
    }

    fn test_resolver(n: u64) -> String {
        match n {
            6 => "Windows".into(),
            7 => "a.exe".into(),
            8 => "b.txt".into(),
            _ => format!("#{}", n),
        }
    }

    #[test]
    fn aggregate_rolls_file_sizes_up_to_root() {
        let rec = sample_records();
        let index = aggregate(&rec);
        let root_di = index.dir_idx[5] as usize;
        let win_di = index.dir_idx[6] as usize;
        assert_eq!(index.total_size[root_di], 150, "根应汇总全部文件大小");
        assert_eq!(index.total_size[win_di], 100);
        assert_eq!(index.children[root_di].len(), 2);
    }

    #[test]
    fn build_tree_produces_non_empty_root() {
        let rec = sample_records();
        let index = aggregate(&rec);
        let tree = build_tree(&rec, &index, &test_resolver, ROOT_RECORD, "C:\\".into(), "C:\\", 0);
        assert_eq!(tree.size, 150);
        assert_eq!(tree.children.len(), 2);
        let win = tree.children.iter().find(|c| c.name == "Windows").unwrap();
        assert_eq!(win.size, 100);
        assert_eq!(win.path, "C:\\Windows");
        assert_eq!(win.children[0].name, "a.exe");
    }

    /// 回归锁：根记录未能从 MFT 解析出信息时（曾导致扫出空树），
    /// 只要按 collect_records 的兑底逻辑补齐根记录，聚合就不丢数据。
    #[test]
    fn root_fallback_keeps_tree_intact() {
        let rec = sample_records(); // parent[5]/is_dir[5] 即兑底状态
        let index = aggregate(&rec);
        let tree = build_tree(&rec, &index, &test_resolver, ROOT_RECORD, "C:\\".into(), "C:\\", 0);
        assert!(tree.size > 0 && !tree.children.is_empty());
    }

    #[test]
    fn should_keep_mft_large_file_matches_jwalk_rules() {
        assert!(should_keep_mft_large_file(
            r"D:\Videos\movie.mkv",
            &["Videos".into()],
            "movie.mkv"
        ));
        assert!(!should_keep_mft_large_file(
            r"C:\pagefile.sys",
            &[],
            "pagefile.sys"
        ));
        assert!(!should_keep_mft_large_file(
            r"C:\Windows\System32\big.dat",
            &["Windows".into(), "System32".into()],
            "big.dat"
        ));
        assert!(!should_keep_mft_large_file(
            r"C:\Users\me\AppData\Local\App\cache.bin",
            &["Users".into(), "me".into(), "AppData".into(), "Local".into(), "App".into()],
            "cache.bin"
        ));
        assert!(should_keep_mft_large_file(
            r"C:\Users\me\AppData\Local\Packages\Ubuntu\LocalState\ext4.vhdx",
            &[
                "Users".into(),
                "me".into(),
                "AppData".into(),
                "Local".into(),
                "Packages".into(),
                "Ubuntu".into(),
                "LocalState".into()
            ],
            "ext4.vhdx"
        ));
    }

    #[test]
    fn parse_root_accepts_drive_roots_only() {
        assert!(parse_root("C:\\").is_ok());
        assert!(parse_root("d:").is_ok());
        assert!(parse_root("C:\\Windows").is_err());
        assert!(parse_root("\\\\server\\share").is_err());
    }
}
