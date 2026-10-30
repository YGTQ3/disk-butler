import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { FolderOpen, HardDrive, Info, Loader2, RotateCcw, Search } from "lucide-react";
import { formatAgo, formatBytes, openInExplorer, type SpaceCache } from "../types";

interface LargeFile {
  name: string;
  path: string;
  size: number;
  modified: number;
  drive: string;
  kind: string;
}

interface LargeFilesScan {
  entries: LargeFile[];
  totalSize: number;
  matchedCount: number;
  scannedFiles: number;
  excluded: string[];
}

interface LargeFilesProgress {
  drive: string;
  filesScanned: number;
  bytesScanned: number;
  currentPath: string;
  done: boolean;
}

type Phase = "idle" | "scanning" | "done";

const KIND_COLORS: Record<string, string> = {
  视频: "bg-[#EAF4FF] text-[#1D4ED8]",
  图片: "bg-[#FFF4E6] text-[#B45309]",
  "压缩包/镜像": "bg-[#FEF3C7] text-[#92400E]",
  安装包: "bg-[#F3E8FF] text-[#7E22CE]",
  模型: "bg-[var(--color-primary-soft)] text-[var(--color-primary-dark)]",
  虚拟机: "bg-[#E7F8F0] text-[#047857]",
  数据库: "bg-[#FEE2E2] text-[#B91C1C]",
  文档: "bg-[#F1F5F9] text-[#475569]",
};

function formatDate(unix: number): string {
  if (!unix) return "—";
  return new Date(unix * 1000).toLocaleDateString("zh-CN");
}

export default function LargeFiles({ embedded = false }: { embedded?: boolean }) {
  const [phase, setPhase] = useState<Phase>("idle");
  const [scan, setScan] = useState<LargeFilesScan | null>(null);
  const [progress, setProgress] = useState<LargeFilesProgress | null>(null);
  const [error, setError] = useState("");
  const [scannedAt, setScannedAt] = useState<number | null>(null);
  const [driveFilter, setDriveFilter] = useState("all");
  const [kindFilter, setKindFilter] = useState("all");

  useEffect(() => {
    let alive = true;
    invoke<SpaceCache<LargeFilesScan> | null>("load_large_files_cache")
      .then((c) => {
        if (!alive || !c) return;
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
    setPhase("scanning");
    setError("");
    setScan(null);
    setProgress(null);
    try {
      const r = await invoke<LargeFilesScan>("scan_large_files");
      setScan(r);
      setScannedAt(Math.floor(Date.now() / 1000));
      setPhase("done");
    } catch (e) {
      setError(String(e));
      setPhase("idle");
    }
  }

  const entries = useMemo(() => {
    const list = scan?.entries ?? [];
    return list.filter(
      (x) =>
        (driveFilter === "all" || x.drive === driveFilter) &&
        (kindFilter === "all" || x.kind === kindFilter),
    );
  }, [scan, driveFilter, kindFilter]);

  const drives = useMemo(
    () => [...new Set((scan?.entries ?? []).map((x) => x.drive))].sort(),
    [scan],
  );
  const kinds = useMemo(
    () => [...new Set((scan?.entries ?? []).map((x) => x.kind))],
    [scan],
  );

  return (
    <div className="flex h-full flex-col">
      {!embedded && (
        <header className="px-8 pt-6 pb-2">
          <h1 className="text-xl font-semibold">大文件扫描</h1>
          <p className="mt-0.5 text-sm text-[var(--color-text-secondary)]">
            盘点各盘最大的文件（≥500MB），看看空间都被什么占了——只读、不删除，删不删你自己定
          </p>
        </header>
      )}

      <div className="mx-8 mt-2 rounded-2xl bg-[var(--color-surface)] p-5 shadow-[var(--shadow-card)]">
        <div className="flex items-center gap-4">
          <div className="min-w-0 flex-1">
            {phase === "scanning" && progress ? (
              <div className="space-y-1">
                <div className="text-sm text-[var(--color-text-secondary)]">
                  正在扫描{" "}
                  <span className="font-semibold text-[var(--color-text-main)]">
                    {progress.drive}:
                  </span>
                  {" · "}已遍历{" "}
                  <span className="font-bold text-[var(--color-primary-dark)] tabular-nums">
                    {progress.filesScanned.toLocaleString()}
                  </span>{" "}
                  个文件
                </div>
                <div
                  className="truncate text-xs text-[var(--color-text-secondary)] opacity-70"
                  title={progress.currentPath}
                >
                  {progress.currentPath}
                </div>
              </div>
            ) : scan ? (
              <div>
                <div className="flex items-center gap-6">
                  <div>
                    <div className="text-xs text-[var(--color-text-secondary)]">
                      ≥500MB 的文件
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
                <div className="mt-1 text-xs text-[var(--color-text-secondary)]">
                  下面列出最大的 {scan.entries.length} 个
                  {scannedAt ? ` · 扫描于 ${formatAgo(scannedAt)}` : ""}
                </div>
              </div>
            ) : (
              <div className="text-sm text-[var(--color-text-secondary)]">
                扫描所有盘符（已排除系统目录、程序目录与应用数据目录）；首次全盘扫描可能需要 1~3 分钟
              </div>
            )}
          </div>
          <button
            onClick={start}
            disabled={phase === "scanning"}
            className="flex shrink-0 items-center gap-2 rounded-xl bg-[var(--color-primary)] px-5 py-2.5 text-sm font-medium text-white transition-colors hover:bg-[var(--color-primary-dark)] disabled:opacity-50"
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
        {scan && (
          <div className="mt-3 flex items-center gap-2 border-t border-[var(--color-line)] pt-3 text-xs text-[var(--color-text-secondary)]">
            <Info size={14} className="shrink-0" />
            <span>扫描完成：共遍历 {scan.scannedFiles.toLocaleString()} 个文件</span>
          </div>
        )}
      </div>

      <div className="flex-1 overflow-y-auto p-8 pt-5">
        {error && (
          <div className="rounded-xl bg-[var(--color-surface)] px-6 py-4 text-sm text-[var(--color-caution)] shadow-[var(--shadow-card)]">
            出了点问题：{error}
          </div>
        )}

        {!error && phase === "idle" && (
          <div className="flex h-full flex-col items-center justify-center gap-4">
            <div className="flex h-20 w-20 items-center justify-center rounded-3xl bg-[var(--color-primary-soft)]">
              <HardDrive size={36} className="text-[var(--color-primary)]" />
            </div>
            <div className="text-center">
              <div className="text-base font-medium">还没有扫描结果</div>
              <div className="mt-1 max-w-md text-sm text-[var(--color-text-secondary)]">
                点击“开始扫描”，看看各盘的大文件都在哪、占了多少。它们通常是你的视频、游戏、模型或资料，需不需要保留由你决定。
              </div>
            </div>
          </div>
        )}

        {!error && phase === "scanning" && !progress && (
          <div className="flex h-full flex-col items-center justify-center gap-4">
            <Loader2 size={40} className="animate-spin text-[var(--color-primary)]" />
            <div className="text-sm text-[var(--color-text-secondary)]">正在准备扫描…</div>
          </div>
        )}

        {!error && phase === "scanning" && progress && (
          <div className="flex h-full flex-col items-center justify-center gap-4">
            <Loader2 size={40} className="animate-spin text-[var(--color-primary)]" />
            <div className="text-center">
              <div className="text-sm text-[var(--color-text-secondary)]">
                正在扫描 {progress.drive}:，已遍历 {progress.filesScanned.toLocaleString()} 个文件
              </div>
              <div className="mt-1 max-w-lg truncate text-xs text-[var(--color-text-secondary)] opacity-70">
                {progress.currentPath}
              </div>
            </div>
          </div>
        )}

        {!error && phase === "done" && scan && (
          <>
            <div className="mb-3 flex items-center gap-3">
              <select
                value={driveFilter}
                onChange={(e) => setDriveFilter(e.target.value)}
                className="rounded-lg border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-1.5 text-sm"
              >
                <option value="all">全部盘符</option>
                {drives.map((d) => (
                  <option key={d} value={d}>
                    {d}:
                  </option>
                ))}
              </select>
              <select
                value={kindFilter}
                onChange={(e) => setKindFilter(e.target.value)}
                className="rounded-lg border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-1.5 text-sm"
              >
                <option value="all">全部类型</option>
                {kinds.map((k) => (
                  <option key={k} value={k}>
                    {k}
                  </option>
                ))}
              </select>
              <span className="text-xs text-[var(--color-text-secondary)]">
                当前显示 {entries.length} 个
              </span>
            </div>
            <div className="mb-3 flex items-center gap-1.5 text-xs text-[var(--color-text-secondary)]">
              <Info size={13} className="shrink-0" />
              <span>
                已排除系统、程序与应用数据目录（{scan.excluded.slice(0, 4).join(" / ")} 等）；列出最大的 {scan.entries.length} 个
              </span>
            </div>

            {entries.length === 0 ? (
              <div className="flex h-64 flex-col items-center justify-center gap-3">
                <HardDrive size={36} className="text-[var(--color-text-secondary)]" />
                <div className="text-base font-medium">没有符合条件的文件</div>
                <div className="max-w-md text-center text-sm text-[var(--color-text-secondary)]">
                  当前筛选下没有 ≥500MB 的文件。可以切换盘符或类型再试。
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
                        KIND_COLORS[f.kind] ??
                          "bg-[var(--color-bg)] text-[var(--color-text-secondary)]",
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
