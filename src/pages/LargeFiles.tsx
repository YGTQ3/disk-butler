import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { FolderOpen, HardDrive, Info, Loader2, RotateCcw, Search, Square, Zap } from "lucide-react";
import {
  formatAgo,
  formatBytes,
  openInExplorer,
  type DriveInfo,
  type LargeFilesProgress,
  type LargeFilesScan,
  type SpaceCache,
} from "../types";

type Phase = "idle" | "scanning" | "done";
type SortBy = "size" | "oldest" | "newest";

const KIND_COLORS: Record<string, string> = {
  视频: "bg-info-bg text-info-text",
  图片: "bg-warn-bg-strong text-warn-text-strong",
  "压缩包/镜像": "bg-warn-bg text-warn-text",
  安装包: "bg-tag-indigo-bg text-tag-indigo-text",
  模型: "bg-[var(--color-primary-soft)] text-[var(--color-primary-dark)]",
  虚拟机: "bg-good-bg text-good-text",
  游戏资源: "bg-tag-cyan-bg text-tag-cyan-text",
  数据库: "bg-danger-bg text-danger-text",
  文档: "bg-tag-bg text-tag-text",
};

const THRESHOLD_OPTIONS = [
  { mb: 100, label: "≥ 100 MB" },
  { mb: 500, label: "≥ 500 MB" },
  { mb: 1024, label: "≥ 1 GB" },
] as const;

function formatDate(unix: number): string {
  if (!unix) return "—";
  return new Date(unix * 1000).toLocaleDateString("zh-CN");
}

function engineLabel(engine?: string): string {
  if (engine === "mft") return "极速 MFT";
  if (engine === "hybrid") return "MFT 混合加速";
  return "标准遍历";
}

export default function LargeFiles({ embedded = false }: { embedded?: boolean }) {
  const [phase, setPhase] = useState<Phase>("idle");
  const [scan, setScan] = useState<LargeFilesScan | null>(null);
  const [progress, setProgress] = useState<LargeFilesProgress | null>(null);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [cancelling, setCancelling] = useState(false);
  const [scannedAt, setScannedAt] = useState<number | null>(null);

  const [allDrives, setAllDrives] = useState<DriveInfo[]>([]);
  const [scanTargetDrive, setScanTargetDrive] = useState("all");
  const [minSizeMb, setMinSizeMb] = useState<number>(500);

  const [driveFilter, setDriveFilter] = useState("all");
  const [kindFilter, setKindFilter] = useState("all");
  const [sortBy, setSortBy] = useState<SortBy>("size");
  const [keyword, setKeyword] = useState("");

  const scanSeqRef = useRef(0);

  useEffect(() => {
    let alive = true;
    invoke<DriveInfo[]>("get_drives")
      .then((list) => {
        if (alive) setAllDrives(list.filter((d) => d.total > 0));
      })
      .catch(() => {});
    invoke<SpaceCache<LargeFilesScan> | null>("load_large_files_cache")
      .then((c) => {
        if (!alive || !c || scanSeqRef.current !== 0) return;
        setScan(c.data);
        setScannedAt(c.scannedAt);
        setPhase("done");
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => {
    const un = listen<LargeFilesProgress>("large-files-progress", (e) => {
      setProgress(e.payload);
    });
    return () => {
      void un.then((f) => f());
    };
  }, []);

  async function start() {
    if (phase === "scanning") return;
    const seq = ++scanSeqRef.current;
    const prevScan = scan;
    setPhase("scanning");
    setError("");
    setNotice("");
    setCancelling(false);
    setProgress(null);
    try {
      const drivesArg = scanTargetDrive === "all" ? null : [scanTargetDrive];
      const r = await invoke<LargeFilesScan>("scan_large_files", {
        drives: drivesArg,
        minSizeMb,
      });
      if (seq !== scanSeqRef.current) return;
      if (r.cancelled) {
        setNotice(prevScan ? "已取消本次扫描，已为你保留上次扫描结果。" : "已取消本次扫描。");
        setPhase(prevScan ? "done" : "idle");
        return;
      }
      setScan(r);
      setDriveFilter("all");
      setKindFilter("all");
      setScannedAt(Math.floor(Date.now() / 1000));
      setPhase("done");
    } catch (e) {
      if (seq !== scanSeqRef.current) return;
      setError(String(e));
      setPhase(prevScan ? "done" : "idle");
    } finally {
      if (seq === scanSeqRef.current) {
        setCancelling(false);
      }
    }
  }

  async function handleCancel() {
    if (cancelling) return;
    setCancelling(true);
    try {
      const ok = await invoke<boolean>("cancel_large_files_scan");
      if (!ok) setCancelling(false);
    } catch {
      setCancelling(false);
    }
  }

  const drives = useMemo(
    () => [...new Set((scan?.entries ?? []).map((x) => x.drive))].sort(),
    [scan],
  );
  const kinds = useMemo(
    () => [...new Set((scan?.entries ?? []).map((x) => x.kind))],
    [scan],
  );

  const effectiveDriveFilter =
    driveFilter === "all" || drives.includes(driveFilter) ? driveFilter : "all";
  const effectiveKindFilter =
    kindFilter === "all" || kinds.includes(kindFilter) ? kindFilter : "all";

  const entries = useMemo(() => {
    const q = keyword.trim().toLowerCase();
    const list = (scan?.entries ?? []).filter((x) => {
      if (effectiveDriveFilter !== "all" && x.drive !== effectiveDriveFilter) return false;
      if (effectiveKindFilter !== "all" && x.kind !== effectiveKindFilter) return false;
      if (!q) return true;
      return x.name.toLowerCase().includes(q) || x.path.toLowerCase().includes(q);
    });
    return [...list].sort((a, b) => {
      if (sortBy === "oldest") {
        const ma = a.modified || Number.MAX_SAFE_INTEGER;
        const mb = b.modified || Number.MAX_SAFE_INTEGER;
        return ma - mb || b.size - a.size;
      }
      if (sortBy === "newest") {
        return b.modified - a.modified || b.size - a.size;
      }
      return b.size - a.size;
    });
  }, [scan, effectiveDriveFilter, effectiveKindFilter, keyword, sortBy]);

  const filteredTotalSize = useMemo(
    () => entries.reduce((sum, x) => sum + x.size, 0),
    [entries],
  );

  const scanThresholdText = scan?.minSize ? `≥${formatBytes(scan.minSize)}` : `≥${minSizeMb} MB`;

  return (
    <div className="flex h-full flex-col">
      {!embedded && (
        <header className="px-8 pt-6 pb-2">
          <h1 className="text-xl font-semibold">大文件扫描</h1>
          <p className="mt-0.5 text-sm text-[var(--color-text-secondary)]">
            盘点各盘最大的文件（支持选盘、阈值切换与 MFT 秒级加速），只读、不删除，删不删你自己定
          </p>
        </header>
      )}

      <div className="mx-8 mt-2 rounded-2xl bg-[var(--color-surface)] p-5 shadow-[var(--shadow-card)]">
        <div className="flex flex-wrap items-center gap-4">
          <div className="min-w-0 flex-1">
            {phase === "scanning" && progress ? (
              <div className="space-y-1">
                <div className="flex items-center gap-2 text-sm text-[var(--color-text-secondary)]">
                  <span>
                    正在扫描{" "}
                    <span className="font-semibold text-[var(--color-text-main)]">
                      {progress.drive}:
                    </span>
                    {" · "}已遍历{" "}
                    <span className="font-bold text-[var(--color-primary-dark)] tabular-nums">
                      {progress.filesScanned.toLocaleString()}
                    </span>{" "}
                    个文件
                  </span>
                  <span className="rounded-full bg-[var(--color-primary-soft)] px-2 py-0.5 text-[10px] font-medium text-[var(--color-primary-dark)]">
                    {engineLabel(progress.engine)}
                  </span>
                </div>
                <div
                  className="truncate text-xs text-[var(--color-text-secondary)] opacity-75"
                  title={progress.currentPath}
                >
                  {progress.currentPath || "正在读取目录…"}
                </div>
              </div>
            ) : scan ? (
              <div>
                <div className="flex items-center gap-6">
                  <div>
                    <div className="text-xs text-[var(--color-text-secondary)]">
                      {scanThresholdText} 的文件
                    </div>
                    <div className="mt-0.5 text-2xl font-bold text-[var(--color-primary-dark)] tabular-nums">
                      {scan.matchedCount} 个
                    </div>
                  </div>
                  <div className="h-9 w-px bg-[var(--color-line)]" />
                  <div>
                    <div className="text-xs text-[var(--color-text-secondary)]">合计占用</div>
                    <div className="mt-0.5 text-2xl font-bold text-[var(--color-primary-dark)] tabular-nums">
                      {formatBytes(scan.totalSize)}
                    </div>
                  </div>
                </div>
                <div className="mt-1 flex flex-wrap items-center gap-2 text-xs text-[var(--color-text-secondary)]">
                  <span>
                    列出各盘靠前的 {scan.entries.length} 个
                    {scannedAt ? ` · 扫描于 ${formatAgo(scannedAt)}` : ""}
                  </span>
                  <span className="inline-flex items-center gap-1 rounded-full bg-tag-bg px-2 py-0.5 text-[10px] font-medium text-tag-text">
                    {scan.engine === "mft" || scan.engine === "hybrid" ? <Zap size={10} /> : null}
                    {engineLabel(scan.engine)}
                  </span>
                </div>
              </div>
            ) : (
              <div className="text-sm text-[var(--color-text-secondary)]">
                可选择单盘或全盘扫描，自动优先走 MFT 秒级加速（无服务时回退标准遍历）
              </div>
            )}
          </div>

          <div className="flex shrink-0 flex-wrap items-center gap-2">
            <select
              value={scanTargetDrive}
              onChange={(e) => setScanTargetDrive(e.target.value)}
              disabled={phase === "scanning"}
              title="选择扫描盘符范围"
              className="rounded-xl border border-[var(--color-line)] bg-[var(--color-bg)] px-3 py-2 text-xs disabled:opacity-50"
            >
              <option value="all">全部盘符</option>
              {allDrives.map((d) => (
                <option key={d.letter} value={d.letter}>
                  仅 {d.letter}:
                </option>
              ))}
            </select>
            <select
              value={minSizeMb}
              onChange={(e) => setMinSizeMb(Number(e.target.value))}
              disabled={phase === "scanning"}
              title="选择大文件体积阈值"
              className="rounded-xl border border-[var(--color-line)] bg-[var(--color-bg)] px-3 py-2 text-xs disabled:opacity-50"
            >
              {THRESHOLD_OPTIONS.map((opt) => (
                <option key={opt.mb} value={opt.mb}>
                  {opt.label}
                </option>
              ))}
            </select>

            {phase === "scanning" ? (
              <button
                onClick={() => void handleCancel()}
                disabled={cancelling}
                className="flex items-center gap-1.5 rounded-xl border border-[var(--color-line)] bg-[var(--color-surface)] px-4 py-2.5 text-sm font-medium text-[var(--color-text-main)] transition-colors hover:border-danger hover:text-danger-text disabled:opacity-50"
              >
                <Square size={14} />
                {cancelling ? "正在取消…" : "取消扫描"}
              </button>
            ) : (
              <button
                onClick={() => void start()}
                className="flex items-center gap-2 rounded-xl bg-[var(--color-primary)] px-5 py-2.5 text-sm font-medium text-white transition-colors hover:bg-[var(--color-primary-dark)]"
              >
                {phase === "done" ? <RotateCcw size={18} /> : <Search size={18} />}
                {phase === "done" ? "重新扫描" : "开始扫描"}
              </button>
            )}
          </div>
        </div>

        {scan && phase === "done" && (
          <div className="mt-3 flex flex-wrap items-center gap-2 border-t border-[var(--color-line)] pt-3 text-xs text-[var(--color-text-secondary)]">
            <Info size={14} className="shrink-0" />
            <span>
              扫描完成（{(scan.scannedDrives ?? []).map((d) => `${d}:`).join(" / ") || "全盘"}）：共遍历{" "}
              {scan.scannedFiles.toLocaleString()} 个文件
            </span>
          </div>
        )}
      </div>

      <div className="flex-1 overflow-y-auto p-8 pt-5">
        {notice && (
          <div className="mb-4 rounded-xl bg-[var(--color-surface)] px-5 py-3 text-xs text-[var(--color-text-secondary)] shadow-[var(--shadow-card)]">
            {notice}
          </div>
        )}
        {error && (
          <div className="mb-4 rounded-xl bg-warn-bg-strong px-5 py-3.5 text-sm text-warn-text shadow-[var(--shadow-card)]">
            出了点问题：{error}
          </div>
        )}

        {phase === "idle" && (
          <div className="flex h-full flex-col items-center justify-center gap-4">
            <div className="flex h-20 w-20 items-center justify-center rounded-3xl bg-[var(--color-primary-soft)]">
              <HardDrive size={36} className="text-[var(--color-primary)]" />
            </div>
            <div className="text-center">
              <div className="text-base font-medium">还没有扫描结果</div>
              <div className="mt-1 max-w-md text-sm text-[var(--color-text-secondary)]">
                选好盘符和阈值后点击“开始扫描”，看看各盘的大文件都在哪、占了多少（含 AppData 下的 WSL / Docker 虚拟磁盘）。
              </div>
            </div>
          </div>
        )}

        {phase === "scanning" && (
          <div className="flex h-full flex-col items-center justify-center gap-4">
            <Loader2 size={40} className="animate-spin text-[var(--color-primary)]" />
            <div className="text-center">
              <div className="text-sm text-[var(--color-text-secondary)]">
                {progress
                  ? `正在扫描 ${progress.drive}:，已遍历 ${progress.filesScanned.toLocaleString()} 个文件（${engineLabel(progress.engine)}）`
                  : "正在准备扫描…"}
              </div>
              {progress?.currentPath && (
                <div className="mt-1 max-w-lg truncate text-xs text-[var(--color-text-secondary)] opacity-75">
                  {progress.currentPath}
                </div>
              )}
            </div>
          </div>
        )}

        {phase === "done" && scan && (
          <>
            <div className="mb-3 flex flex-wrap items-center gap-2.5">
              <select
                value={effectiveDriveFilter}
                onChange={(e) => setDriveFilter(e.target.value)}
                className="rounded-lg border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-1.5 text-xs"
              >
                <option value="all">全部盘符</option>
                {drives.map((d) => (
                  <option key={d} value={d}>
                    {d}:
                  </option>
                ))}
              </select>
              <select
                value={effectiveKindFilter}
                onChange={(e) => setKindFilter(e.target.value)}
                className="rounded-lg border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-1.5 text-xs"
              >
                <option value="all">全部类型</option>
                {kinds.map((k) => (
                  <option key={k} value={k}>
                    {k}
                  </option>
                ))}
              </select>
              <select
                value={sortBy}
                onChange={(e) => setSortBy(e.target.value as SortBy)}
                className="rounded-lg border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-1.5 text-xs"
              >
                <option value="size">按体积从大到小</option>
                <option value="oldest">按最久未修改（久未使用）</option>
                <option value="newest">按最近修改</option>
              </select>
              <input
                type="text"
                value={keyword}
                onChange={(e) => setKeyword(e.target.value)}
                placeholder="搜索文件名或路径…"
                className="w-56 rounded-lg border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-1.5 text-xs text-[var(--color-text-main)] outline-none focus:border-[var(--color-primary)]"
              />
              <span className="ml-auto text-xs text-[var(--color-text-secondary)] tabular-nums">
                当前显示 {entries.length} 个 · 合计{" "}
                <b className="text-[var(--color-text-main)]">{formatBytes(filteredTotalSize)}</b>
              </span>
            </div>
            <div className="mb-3 flex items-center gap-1.5 text-xs text-[var(--color-text-secondary)]">
              <Info size={13} className="shrink-0" />
              <span>
                已排除系统、程序与常规应用数据目录（单独保留 WSL / Docker 虚拟磁盘）；各盘最多保留前 100 个（单盘 200 个）
              </span>
            </div>

            {entries.length === 0 ? (
              <div className="flex h-64 flex-col items-center justify-center gap-3">
                <HardDrive size={36} className="text-[var(--color-text-secondary)]" />
                <div className="text-base font-medium">没有符合条件的文件</div>
                <div className="max-w-md text-center text-sm text-[var(--color-text-secondary)]">
                  当前筛选下没有 {scanThresholdText} 的文件。可以调整盘符、类型、关键词或降低阈值重新扫描。
                </div>
              </div>
            ) : (
              <div className="overflow-hidden rounded-2xl bg-[var(--color-surface)] shadow-[var(--shadow-card)]">
                {entries.map((f, i) => (
                  <div
                    key={f.path}
                    className={[
                      "flex items-center gap-3 px-5 py-3",
                      i > 0 ? "border-t border-[var(--color-line)]" : "",
                    ].join(" ")}
                  >
                    <span
                      className={[
                        "shrink-0 rounded-full px-2.5 py-1 text-[11px] font-medium",
                        KIND_COLORS[f.kind] ?? "bg-tag-bg text-tag-text",
                      ].join(" ")}
                    >
                      {f.kind}
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-sm font-medium" title={f.name}>
                        {f.name}
                      </div>
                      <div
                        className="truncate text-xs text-[var(--color-text-secondary)]"
                        title={f.path}
                      >
                        {f.path}
                      </div>
                    </div>
                    <span className="shrink-0 text-xs text-[var(--color-text-secondary)]">
                      {formatDate(f.modified)}
                    </span>
                    <span className="w-20 shrink-0 text-right text-sm font-medium tabular-nums">
                      {formatBytes(f.size)}
                    </span>
                    <button
                      onClick={() => void openInExplorer(f.path, false)}
                      title="在文件夹中打开，亲眼看看"
                      className="flex shrink-0 items-center gap-1 rounded-lg px-2.5 py-1.5 text-xs text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--color-bg)] hover:text-[var(--color-text-main)]"
                    >
                      <FolderOpen size={15} />
                      打开位置
                    </button>
                  </div>
                ))}
              </div>
            )}
            <p className="mt-4 text-center text-xs text-[var(--color-text-secondary)]">
              本页只做检测与展示，不会删除任何文件。要清理请点“打开位置”自行确认后手动删除。
            </p>
          </>
        )}
      </div>
    </div>
  );
}
