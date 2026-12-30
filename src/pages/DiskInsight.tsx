import { useEffect, useRef, useState, useLayoutEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { motion } from "framer-motion";
import { HardDrive, Search, ChevronRight, ChevronDown, Loader2, RotateCcw, AlertTriangle, Wrench } from "lucide-react";
import { DriveInfo, TreeNode, ScanProgress, ScanCache, formatBytes, formatCount, formatAgo } from "../types";
import CapacityBar from "../components/CapacityBar";
import TreeMap from "../components/TreeMap";
import DetailPanel from "../components/DetailPanel";

type Phase = "idle" | "scanning" | "done";

interface Props {
  /** 页面当前是否可见（保持挂载方案下，重新可见时需重测 TreeMap 尺寸） */
  active?: boolean;
  /** 作为磁盘透视页内的「目录视图」标签时隐藏自身标题，由外层统一出标题 */
  embedded?: boolean;
}

/** 下钻入栈去重：目标路径已在当前路径（含根）时改为跳回该层，绝不追加重复层级——连点/双击在 React 函数式更新下也不会叠出重复面包屑。 */
function stackAfterDrill(rootPath: string | undefined, stack: TreeNode[], target: TreeNode): TreeNode[] {
  if (!rootPath) return stack;
  if (target.path === rootPath) return stack.length === 0 ? stack : [];
  const idx = stack.findIndex((n) => n.path === target.path);
  if (idx >= 0) {
    return idx + 1 === stack.length ? stack : stack.slice(0, idx + 1);
  }
  return [...stack, target];
}

export default function DiskInsight({ active = true, embedded = false }: Props) {
  const [drives, setDrives] = useState<DriveInfo[]>([]);
  const [selected, setSelected] = useState<string>("");
  const [phase, setPhase] = useState<Phase>("idle");
  const [progress, setProgress] = useState<ScanProgress | null>(null);
  const [root, setRoot] = useState<TreeNode | null>(null);
  /** 当前扫描结果属于哪个盘（挂载点）——标题/面包屑跟结果走，不跟下拉框走 */
  const [scannedDrive, setScannedDrive] = useState<string>("");
  /** 结果的扫描时刻（Unix 秒），用于“扫描于 X 前”标注 */
  const [scannedAt, setScannedAt] = useState<number | null>(null);
  /** 当前结果是否来自本地缓存（而非本次会话的新扫描） */
  const [fromCache, setFromCache] = useState(false);
  const [stack, setStack] = useState<TreeNode[]>([]); // 下钻路径栈
  const [selectedNode, setSelectedNode] = useState<TreeNode | null>(null);
  const [error, setError] = useState<string>("");
  /** 秒级加速服务是否缺失（缺失时扫描回退慢速遍历，提示一键修复） */
  const [svcMissing, setSvcMissing] = useState(false);
  const [repairing, setRepairing] = useState(false);
  const [repairMsg, setRepairMsg] = useState<string>("");
  /** 下钻深层剪枝目录的按需统计态（与整盘扫描 phase 隔离） */
  const [drilling, setDrilling] = useState<{ name: string; path: string } | null>(null);
  const [drillProgress, setDrillProgress] = useState<{ files: number; bytes: number } | null>(null);
  const [drillElapsed, setDrillElapsed] = useState(0);
  const [drillError, setDrillError] = useState<string>("");

  const mapAreaRef = useRef<HTMLDivElement>(null);
  const [mapSize, setMapSize] = useState({ w: 640, h: 420 });
  /** 请求序号：取消/跳转/切盘/重扫时递增，用来丢弃迟到的 scan_dir 响应 */
  const drillSeqRef = useRef(0);
  /** 同步互斥标记：连点发生在 React 重渲染前也能立刻拦住 */
  const drillingRef = useRef(false);

  /** 作废正在等待的下钻响应并复位加载态；stopBackend 时通知后端取消遍历 */
  function resetDrill(stopBackend = true) {
    const wasDrilling = drillingRef.current;
    drillSeqRef.current += 1;
    drillingRef.current = false;
    setDrilling(null);
    setDrillProgress(null);
    setDrillElapsed(0);
    if (wasDrilling && stopBackend) {
      void invoke("cancel_scan_dir").catch(() => {});
    }
  }

  /** 尝试加载某盘的本地缓存；命中则直接展示（不自动重扫，更新由用户手动触发） */
  async function tryLoadCache(mount: string): Promise<boolean> {
    try {
      const cache = await invoke<ScanCache | null>("load_scan_cache", { root: mount });
      if (!cache) return false;
      resetDrill(true);
      setDrillError("");
      setRoot(cache.tree);
      setScannedDrive(cache.root);
      setScannedAt(cache.scannedAt);
      setFromCache(true);
      setStack([]);
      setSelectedNode(null);
      setPhase("done");
      return true;
    } catch {
      return false;
    }
  }

  /** 只刷盘符容量列表（不动选中项与扫描结果）：回页/清理后/重扫时用 */
  function refreshDrives() {
    invoke<DriveInfo[]>("get_drives")
      .then(setDrives)
      .catch((e) => setError(String(e)));
  }

  // 加载盘符，并优先恢复默认盘的上次扫描结果
  useEffect(() => {
    invoke<DriveInfo[]>("get_drives")
      .then((ds) => {
        setDrives(ds);
        const c = ds.find((d) => d.letter.toUpperCase() === "C") ?? ds[0];
        if (c) {
          setSelected(c.mountPoint);
          tryLoadCache(c.mountPoint);
        }
      })
      .catch((e) => setError(String(e)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // 页面重新可见时刷新盘符容量（页面常驻挂载不销毁，清理后切回须见新剩余量）；
  // 首次激活由上方初始 effect 负责，跳过避免重复请求
  const firstActiveRef = useRef(true);
  useEffect(() => {
    if (!active) return;
    if (firstActiveRef.current) {
      firstActiveRef.current = false;
      return;
    }
    refreshDrives();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active]);

  // 监听扫描进度
  useEffect(() => {
    const un = listen<ScanProgress>("scan-progress", (e) => {
      setProgress(e.payload);
    });
    return () => {
      un.then((f) => f());
    };
  }, []);

  // 自检秒级加速服务是否在场（缺失多因被安全软件清理，扫描会静默回退慢速遍历）
  useEffect(() => {
    invoke<boolean>("scan_service_available")
      .then((ok) => setSvcMissing(!ok))
      .catch(() => {});
  }, []);

  // 下钻深入统计的独立进度事件（只在下钻进行中接收，避免与整盘扫描进度串扰）
  useEffect(() => {
    const un = listen<{ filesScanned: number; bytesScanned: number }>("scan-dir-progress", (e) => {
      if (drillingRef.current) {
        setDrillProgress({ files: e.payload.filesScanned, bytes: e.payload.bytesScanned });
      }
    });
    return () => {
      un.then((f) => f());
    };
  }, []);

  // 下钻统计已用时心跳（只展示真实经过秒数，不造假百分比）
  useEffect(() => {
    if (!drilling) return;
    const timer = window.setInterval(() => setDrillElapsed((s) => s + 1), 1000);
    return () => window.clearInterval(timer);
  }, [drilling]);

  // 离开磁盘透视页（切到其他一级导航）时中止在途下钻统计，释放 CPU/IO
  useEffect(() => {
    if (!active) resetDrill(true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active]);

  // 组件卸载兜底取消
  useEffect(() => {
    return () => {
      if (drillingRef.current) {
        drillSeqRef.current += 1;
        drillingRef.current = false;
        void invoke("cancel_scan_dir").catch(() => {});
      }
    };
  }, []);

  // 测量 TreeMap 可用区域（页面重新可见时也重测，避免隐藏期间窗口缩放导致尺寸归零）
  useLayoutEffect(() => {
    if (phase !== "done" || !active) return;
    const measure = () => {
      const el = mapAreaRef.current;
      if (el && el.clientWidth > 0) setMapSize({ w: el.clientWidth, h: el.clientHeight });
    };
    measure();
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, [phase, active]);

  const current = stack.length > 0 ? stack[stack.length - 1] : root;
  const currentDrive = drives.find((d) => d.mountPoint === selected);
  const scannedDriveInfo = drives.find((d) => d.mountPoint === scannedDrive);
  /** 后端给了精确百分比（MFT 极速引擎）就直接用；否则按已统计字节 / 磁盘已用空间估算（封顶 100） */
  const exactPct = progress?.percent != null;
  const scanPct = exactPct
    ? Math.min(100, Math.round(progress!.percent!))
    : progress && currentDrive && currentDrive.used > 0
      ? Math.min(100, Math.round((progress.bytesScanned / currentDrive.used) * 100))
      : 0;
  /** 准备阶段（还没有任何真实进度）：进度条改滑动动画，避免看起来卡死 */
  const indeterminate = phase === "scanning" && scanPct === 0;

  async function startScan() {
    if (!selected) return;
    resetDrill(true);
    setDrillError("");
    const target = selected; // 锁定本次扫描目标，避免扫描中切换下拉框干扰
    setPhase("scanning");
    setProgress(null);
    setError("");
    setRoot(null);
    setStack([]);
    setSelectedNode(null);
    refreshDrives(); // 重扫同步拉一次盘符容量，保证水位条反映最新剩余
    try {
      const tree = await invoke<TreeNode>("scan_drive", { root: target });
      setRoot(tree);
      setScannedDrive(target);
      setScannedAt(Math.floor(Date.now() / 1000));
      setFromCache(false);
      setPhase("done");
      refreshDrives(); // 长扫描期间磁盘可能变化，完成后再刷一次
    } catch (e) {
      setError(String(e));
      setPhase("idle");
    }
  }

  /** 一键修复：重装秒级加速服务（提权，弹一次 UAC） */
  async function repairService() {
    setRepairing(true);
    setRepairMsg("");
    try {
      await invoke("repair_scan_service");
      setSvcMissing(false);
      setRepairMsg("秒级加速已恢复 ✓ 下次扫描将自动提速。");
    } catch (e) {
      setRepairMsg(`修复未完成：${String(e)}`);
    } finally {
      setRepairing(false);
    }
  }

  /** 切换盘符：结果视图跟着盘符走——有缓存直接呈现，没有就回到空状态等待扫描 */
  async function onSelectDrive(mount: string) {
    if (phase === "scanning") return; // 扫描中下拉框已禁用，双重保险
    setSelected(mount);
    if (mount === scannedDrive && root) return; // 当前结果就是这个盘，不动
    resetDrill(true);
    setDrillError("");
    const hit = await tryLoadCache(mount);
    if (!hit) {
      // 等待缓存期间用户可能已在旧树上点了下钻：一并取消在途下钻，防止迟到结果写进已清空的新盘栈
      resetDrill(true);
      setDrillError("");
      // 这个盘没有任何结果：清空视图，显示空状态
      setRoot(null);
      setScannedDrive("");
      setScannedAt(null);
      setFromCache(false);
      setStack([]);
      setSelectedNode(null);
      setPhase("idle");
    }
  }

  function drill(node: TreeNode) {
    if (!node.isDir || node.path.endsWith("::__others__")) return;
    // 下钻统计进行中忽略图块点击（遮罩层也会拦截，这里双保险）
    if (drillingRef.current) return;
    setDrillError("");
    setSelectedNode(null);

    // 若下钻目标层级已被剪枝（无 children 但 hasChildren），按需二次扫描
    if ((!node.children || node.children.length === 0) && node.hasChildren) {
      const seq = ++drillSeqRef.current;
      drillingRef.current = true;
      setDrilling({ name: node.name, path: node.path });
      setDrillProgress(null);
      setDrillElapsed(0);
      invoke<TreeNode>("scan_dir", { path: node.path })
        .then((sub) => {
          if (seq !== drillSeqRef.current) return; // 已被取消/跳转/切盘，丢弃迟到响应
          drillingRef.current = false;
          setDrilling(null);
          setDrillProgress(null);
          setStack((s) => stackAfterDrill(root?.path, s, sub));
        })
        .catch((e) => {
          const msg = String(e);
          // 主动取消或已失效请求一律静默，不弹错误提示条（即使迟到取消 IPC 撞上新任务也属取消语义）
          if (seq !== drillSeqRef.current || msg.includes("已取消")) {
            if (seq === drillSeqRef.current) {
              drillingRef.current = false;
              setDrilling(null);
              setDrillProgress(null);
            }
            return;
          }
          drillingRef.current = false;
          setDrilling(null);
          setDrillProgress(null);
          // 不覆盖整页 error：保留下钻前的目录视图，只给可关闭提示
          setDrillError(msg);
        });
    } else {
      setStack((s) => stackAfterDrill(root?.path, s, node));
    }
  }

  function jumpTo(index: number) {
    resetDrill(true);
    setDrillError("");
    // index = -1 表示回到根
    if (index < 0) setStack([]);
    else setStack((s) => s.slice(0, index + 1));
    setSelectedNode(null);
  }

  // 面包屑：根 + 栈
  const crumbs = [root, ...stack].filter(Boolean) as TreeNode[];

  return (
    <div className="flex h-full flex-col">
      {/* 顶部标题 */}
      {!embedded && (
        <header className="px-8 pt-6 pb-2">
          <h1 className="text-xl font-semibold">磁盘透视</h1>
          <p className="mt-0.5 text-sm text-[var(--color-text-secondary)]">
            看清每一寸空间被谁占用，点击方块可以层层深入
          </p>
        </header>
      )}

      {/* 控制条 */}
      <div className="mx-8 mt-2 rounded-2xl bg-[var(--color-surface)] p-5 shadow-[var(--shadow-card)]">
        <div className="flex items-center gap-4">
          {/* 盘符选择 */}
          <div className="relative">
            <select
              value={selected}
              onChange={(e) => onSelectDrive(e.target.value)}
              disabled={phase === "scanning"}
              className="appearance-none rounded-xl border border-[var(--color-line)] bg-[var(--color-bg)] py-2.5 pl-10 pr-8 text-sm font-medium outline-none focus:border-[var(--color-primary)] disabled:opacity-50"
            >
              {drives.map((d) => (
                <option key={d.mountPoint} value={d.mountPoint}>
                  {d.letter} 盘 ({formatBytes(d.total)})
                </option>
              ))}
            </select>
            <HardDrive
              size={18}
              className="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-[var(--color-text-secondary)]"
            />
            <ChevronDown
              size={14}
              className="pointer-events-none absolute right-2.5 top-1/2 -translate-y-1/2 text-[var(--color-text-secondary)]"
            />
          </div>

          {/* 水位条：切盘后缓存异步加载的瞬间，旧盘的树不能拿来给新盘着色（否则比例超 100% 闪现满条） */}
          <div className="flex-1">
            {currentDrive && (
              <CapacityBar
                root={scannedDrive === selected ? root : null}
                total={currentDrive.total}
                free={currentDrive.free}
              />
            )}
          </div>

          {/* 扫描按钮 */}
          <button
            onClick={startScan}
            disabled={phase === "scanning" || !selected}
            className="flex items-center gap-2 rounded-xl bg-[var(--color-primary)] px-5 py-2.5 text-sm font-medium text-white transition-colors hover:bg-[var(--color-primary-dark)] disabled:opacity-50"
          >
            {phase === "scanning" ? (
              <Loader2 size={18} className="animate-spin" />
            ) : phase === "done" ? (
              <RotateCcw size={18} />
            ) : (
              <Search size={18} />
            )}
            {phase === "scanning" ? "扫描中…" : phase === "done" ? "重新扫描" : "开始扫描"}
          </button>
        </div>
      </div>

      {/* 秒级加速服务缺失提示（回退慢速遍历时引导一键修复） */}
      {svcMissing && (
        <div className="mx-8 mt-3 flex items-center gap-3 rounded-xl border border-[var(--color-caution)] bg-[var(--color-surface)] px-4 py-3 text-sm shadow-[var(--shadow-card)]">
          <AlertTriangle size={18} className="shrink-0 text-[var(--color-caution)]" />
          <div className="flex-1 text-[var(--color-text-secondary)]">
            <span className="font-medium text-[var(--color-text-main)]">秒级加速未启用</span>
            ：后台扫描服务不在（常见于被安全软件清理），磁盘扫描已回退到较慢的遍历模式——结果一样准确，只是慢一些。
          </div>
          <button
            onClick={repairService}
            disabled={repairing}
            className="flex shrink-0 items-center gap-1.5 rounded-lg bg-[var(--color-primary)] px-3.5 py-2 text-sm font-medium text-white transition-colors hover:bg-[var(--color-primary-dark)] disabled:opacity-50"
          >
            {repairing ? <Loader2 size={16} className="animate-spin" /> : <Wrench size={16} />}
            {repairing ? "修复中…（需管理员）" : "一键修复"}
          </button>
        </div>
      )}
      {repairMsg && (
        <div className="mx-8 mt-3 rounded-xl bg-[var(--color-primary-soft)] px-4 py-2.5 text-sm text-[var(--color-primary-dark)]">
          {repairMsg}
        </div>
      )}

      {/* 主体区 */}
      <div className="flex flex-1 gap-5 overflow-hidden p-8 pt-5">
        {error && (
          <div className="flex flex-1 items-center justify-center">
            <div className="rounded-xl bg-[var(--color-surface)] px-6 py-4 text-sm text-[var(--color-caution)] shadow-[var(--shadow-card)]">
              出了点问题：{error}
            </div>
          </div>
        )}

        {/* 空状态：这个盘还没有扫描结果 */}
        {!error && phase === "idle" && (
          <div className="flex flex-1 flex-col items-center justify-center gap-4">
            <motion.div
              initial={{ scale: 0.9, opacity: 0 }}
              animate={{ scale: 1, opacity: 1 }}
              className="flex h-20 w-20 items-center justify-center rounded-3xl bg-[var(--color-primary-soft)]"
            >
              <HardDrive size={36} className="text-[var(--color-primary)]" />
            </motion.div>
            <div className="text-center">
              <div className="text-base font-medium">
                {currentDrive ? `${currentDrive.letter} 盘还没有扫描结果` : "选择磁盘，点击“开始扫描”"}
              </div>
              <div className="mt-1 text-sm text-[var(--color-text-secondary)]">
                点击“开始扫描”看清空间去向，扫描完全在本地进行，不上传任何数据
              </div>
            </div>
          </div>
        )}

        {/* 扫描中 */}
        {!error && phase === "scanning" && (
          <div className="flex flex-1 flex-col items-center justify-center gap-5">
            <Loader2 size={40} className="animate-spin text-[var(--color-primary)]" />
            <div className="text-center">
              <div className="text-base font-medium">
                {progress?.phase || "正在扫描"}
                {progress ? ` · 已发现 ${formatCount(progress.filesScanned)} 个文件` : " …"}
              </div>
              <div className="mt-1 max-w-lg truncate text-xs text-[var(--color-text-secondary)]">
                {progress?.currentPath || (exactPct ? "极速模式：直读 NTFS 文件表，无需逐个目录遍历" : "正在准备…")}
              </div>
            </div>
            {/* 进度条：有真实进度时按百分比填充，准备阶段显示滑动加载动画 */}
            <div className="w-full max-w-md">
              <div className="h-2 w-full overflow-hidden rounded-full bg-[var(--color-primary-soft)]">
                {indeterminate ? (
                  <div
                    className="h-full w-1/4 rounded-full bg-[var(--color-primary)]"
                    style={{ animation: "progress-indeterminate 1.2s ease-in-out infinite" }}
                  />
                ) : (
                  <div
                    className="h-full rounded-full bg-[var(--color-primary)] transition-[width] duration-300 ease-out"
                    style={{ width: `${scanPct}%` }}
                  />
                )}
              </div>
              <div className="mt-2 flex justify-between text-xs text-[var(--color-text-secondary)]">
                <span>{progress ? `已统计 ${formatBytes(progress.bytesScanned)}` : "正在准备…"}</span>
                <span>{indeterminate ? "准备中…" : exactPct ? `${scanPct}%` : `约 ${scanPct}%`}</span>
              </div>
            </div>
          </div>
        )}

        {/* 完成：TreeMap + 详情卡 */}
        {!error && phase === "done" && current && (
          <>
            <div className="flex flex-1 flex-col overflow-hidden rounded-2xl bg-[var(--color-surface)] p-5 shadow-[var(--shadow-card)]">
              {/* 面包屑（盘符标签跟扫描结果走）+ 扫描时间标注 */}
              <div className="mb-4 flex flex-wrap items-center gap-1 text-sm">
                {crumbs.map((c, i) => (
                  <div key={`${c.path}#${i}`} className="flex items-center gap-1">
                    {i > 0 && <ChevronRight size={14} className="text-[var(--color-text-secondary)]" />}
                    <button
                      onClick={() => jumpTo(i - 1)}
                      className={[
                        "rounded-lg px-2 py-1 transition-colors hover:bg-[var(--color-bg)]",
                        i === crumbs.length - 1
                          ? "font-medium text-[var(--color-text-main)]"
                          : "text-[var(--color-text-secondary)]",
                      ].join(" ")}
                    >
                      {i === 0 ? `${scannedDriveInfo?.letter ?? ""} 盘` : c.name}
                    </button>
                  </div>
                ))}
                {scannedAt !== null && (
                  <span
                    className="ml-auto rounded-full bg-[var(--color-bg)] px-2.5 py-1 text-[11px] text-[var(--color-text-secondary)]"
                    title={fromCache ? "这是上次扫描保存的结果，点“重新扫描”获取最新数据" : "本次扫描的结果"}
                  >
                    扫描于 {formatAgo(scannedAt)}
                    {fromCache && " · 上次结果"}
                  </span>
                )}
              </div>

              {drillError && (
                <div className="mb-3 flex items-center justify-between gap-3 rounded-xl border border-[var(--color-caution)] bg-[var(--color-surface)] px-4 py-2.5 text-sm shadow-[var(--shadow-card)]">
                  <span className="text-[var(--color-text-secondary)]">
                    深入统计未完成：{drillError}（当前显示内容未受影响，可重新点击目录重试）
                  </span>
                  <button
                    onClick={() => setDrillError("")}
                    className="shrink-0 rounded-lg px-2 py-1 text-xs text-[var(--color-text-secondary)] hover:bg-[var(--color-bg)]"
                  >
                    知道了
                  </button>
                </div>
              )}

              {/* TreeMap 画布 */}
              <div ref={mapAreaRef} className="relative flex-1 overflow-hidden">
                <TreeMap
                  key={current.path}
                  node={current}
                  width={mapSize.w}
                  height={mapSize.h}
                  onDrill={drill}
                  onSelect={setSelectedNode}
                />
                {drilling && (
                  <div className="absolute inset-0 z-30 flex items-center justify-center bg-[var(--color-surface)]/85 backdrop-blur-[1px]">
                    <div className="flex max-w-sm flex-col items-center gap-3 rounded-2xl bg-[var(--color-surface)] px-6 py-5 text-center shadow-[var(--shadow-card)]">
                      <Loader2 size={30} className="animate-spin text-[var(--color-primary)]" />
                      <div className="max-w-full break-all text-base font-medium">
                        正在统计「{drilling.name}」
                      </div>
                      <div className="text-xs leading-relaxed text-[var(--color-text-secondary)]">
                        {drillProgress
                          ? `已检查 ${formatCount(drillProgress.files)} 个文件 · ${formatBytes(drillProgress.bytes)}`
                          : "正在读取目录…"}
                        {` · 已用时 ${drillElapsed} 秒`}
                      </div>
                      <div className="text-xs text-[var(--color-text-secondary)]">
                        文件夹较大时需要一点时间；也可点上方面包屑直接返回
                      </div>
                      <button
                        onClick={() => resetDrill(true)}
                        className="mt-1 rounded-xl border border-[var(--color-line)] bg-[var(--color-bg)] px-4 py-2 text-sm font-medium text-[var(--color-text-main)] transition-colors hover:bg-[var(--color-surface)]"
                      >
                        取消统计
                      </button>
                    </div>
                  </div>
                )}
              </div>
            </div>

            {/* 详情卡 */}
            <div className="w-80 shrink-0 overflow-y-auto rounded-2xl bg-[var(--color-surface)] shadow-[var(--shadow-card)]">
              <DetailPanel node={selectedNode} rootSize={current.size} />
            </div>
          </>
        )}
      </div>
    </div>
  );
}
