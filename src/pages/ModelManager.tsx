import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Boxes,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  FolderOpen,
  FolderPlus,
  Loader2,
  Plus,
  RotateCcw,
  Search,
  Trash2,
} from "lucide-react";
import {
  formatAgo,
  formatBytes,
  openInExplorer,
  type ModelEntry,
  type ModelScan,
  type SpaceCache,
} from "../types";

type Phase = "idle" | "scanning" | "done";
type SortBy = "size" | "oldest" | "newest";

type DisplayRow =
  | { kind: "single"; entry: ModelEntry }
  | {
      kind: "group";
      key: string;
      source: string;
      group: string;
      entries: ModelEntry[];
      totalSize: number;
      modified: number;
    };

const SOURCE_COLORS: Record<string, string> = {
  "LM Studio": "bg-[var(--color-primary-soft)] text-[var(--color-primary-dark)]",
  Ollama: "bg-info-bg text-info-text",
  HuggingFace: "bg-warn-bg-strong text-warn-text-strong",
  GPT4All: "bg-tag-indigo-bg text-tag-indigo-text",
  ModelScope: "bg-good-bg text-good-text",
  Jan: "bg-tag-cyan-bg text-tag-cyan-text",
  AnythingLLM: "bg-tag-indigo-bg text-tag-indigo-text",
  "Cherry Studio": "bg-danger-bg text-danger-text",
  ComfyUI: "bg-tag-cyan-bg text-tag-cyan-text",
  自定义: "bg-tag-bg text-tag-text",
};

function formatDate(unix: number): string {
  if (!unix) return "—";
  return new Date(unix * 1000).toLocaleDateString("zh-CN");
}

export default function ModelManager() {
  const [phase, setPhase] = useState<Phase>("idle");
  const [scan, setScan] = useState<ModelScan | null>(null);
  const [error, setError] = useState("");
  const [scannedAt, setScannedAt] = useState<number | null>(null);

  const [sourceFilter, setSourceFilter] = useState("all");
  const [keyword, setKeyword] = useState("");
  const [sortBy, setSortBy] = useState<SortBy>("size");
  const [expandedGroups, setExpandedGroups] = useState<Set<string>>(new Set());
  const [copiedCmd, setCopiedCmd] = useState<string | null>(null);

  const [showDirs, setShowDirs] = useState(false);
  const [customDirs, setCustomDirs] = useState<string[]>([]);
  const [newDirInput, setNewDirInput] = useState("");
  const [dirError, setDirError] = useState("");
  const scanSeqRef = useRef(0);

  useEffect(() => {
    let alive = true;
    invoke<SpaceCache<ModelScan> | null>("load_models_cache")
      .then((c) => {
        if (!alive || !c) return;
        setScan(c.data);
        setScannedAt(c.scannedAt);
        setPhase("done");
      })
      .catch(() => {});
    invoke<string[]>("get_model_custom_dirs")
      .then((dirs) => {
        if (alive) setCustomDirs(dirs);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  async function start() {
    const seq = ++scanSeqRef.current;
    setPhase("scanning");
    setError("");
    setScan(null);
    try {
      const r = await invoke<ModelScan>("scan_models");
      if (seq !== scanSeqRef.current) return;
      setScan(r);
      setScannedAt(Math.floor(Date.now() / 1000));
      setPhase("done");
    } catch (e) {
      if (seq !== scanSeqRef.current) return;
      setError(String(e));
      setPhase("idle");
    }
  }

  async function handleAddDir() {
    if (phase === "scanning") return;
    setDirError("");
    try {
      const next = await invoke<string[]>("add_model_custom_dir", { path: newDirInput });
      setCustomDirs(next);
      setNewDirInput("");
      void start();
    } catch (e) {
      setDirError(String(e));
    }
  }

  async function handleRemoveDir(path: string) {
    if (phase === "scanning") return;
    setDirError("");
    try {
      const next = await invoke<string[]>("remove_model_custom_dir", { path });
      setCustomDirs(next);
      if (phase === "done") {
        void start();
      }
    } catch (e) {
      setDirError(String(e));
    }
  }

  function copyCliHint(cmd: string) {
    void navigator.clipboard
      .writeText(cmd)
      .then(() => {
        setCopiedCmd(cmd);
        setTimeout(() => {
          setCopiedCmd((cur) => (cur === cmd ? null : cur));
        }, 1800);
      })
      .catch(() => {});
  }

  function toggleGroup(key: string) {
    setExpandedGroups((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  }

  const sources = useMemo(
    () => [...new Set((scan?.entries ?? []).map((x) => x.source))],
    [scan],
  );
  const effectiveSourceFilter =
    sourceFilter === "all" || sources.includes(sourceFilter) ? sourceFilter : "all";

  const filteredEntries = useMemo(() => {
    const q = keyword.trim().toLowerCase();
    return (scan?.entries ?? []).filter((m) => {
      if (effectiveSourceFilter !== "all" && m.source !== effectiveSourceFilter) return false;
      if (!q) return true;
      return (
        m.name.toLowerCase().includes(q) ||
        m.path.toLowerCase().includes(q) ||
        (m.displayName ?? "").toLowerCase().includes(q) ||
        (m.group ?? "").toLowerCase().includes(q)
      );
    });
  }, [scan, effectiveSourceFilter, keyword]);

  const filteredTotalSize = useMemo(
    () => filteredEntries.reduce((sum, e) => sum + e.size, 0),
    [filteredEntries],
  );

  const rows: DisplayRow[] = useMemo(() => {
    const byGroup = new Map<string, ModelEntry[]>();
    const singles: ModelEntry[] = [];
    for (const entry of filteredEntries) {
      if (entry.group) {
        const key = `${entry.source}::${entry.group}`;
        const list = byGroup.get(key) ?? [];
        list.push(entry);
        byGroup.set(key, list);
      } else {
        singles.push(entry);
      }
    }

    const out: DisplayRow[] = singles.map((entry) => ({ kind: "single", entry }));
    for (const [key, list] of byGroup) {
      if (list.length === 1) {
        out.push({ kind: "single", entry: list[0] });
      } else {
        const sorted = [...list].sort((a, b) => b.size - a.size);
        const totalSize = sorted.reduce((s, e) => s + e.size, 0);
        const modified = sorted.reduce((max, e) => Math.max(max, e.modified), 0);
        out.push({
          kind: "group",
          key,
          source: sorted[0].source,
          group: sorted[0].group!,
          entries: sorted,
          totalSize,
          modified,
        });
      }
    }

    const rowSize = (r: DisplayRow) => (r.kind === "single" ? r.entry.size : r.totalSize);
    const rowMod = (r: DisplayRow) => (r.kind === "single" ? r.entry.modified : r.modified);
    out.sort((a, b) => {
      if (sortBy === "oldest") {
        const ma = rowMod(a) || Number.MAX_SAFE_INTEGER;
        const mb = rowMod(b) || Number.MAX_SAFE_INTEGER;
        return ma - mb || rowSize(b) - rowSize(a);
      }
      if (sortBy === "newest") {
        return rowMod(b) - rowMod(a) || rowSize(b) - rowSize(a);
      }
      return rowSize(b) - rowSize(a);
    });
    return out;
  }, [filteredEntries, sortBy]);

  const activeDirCount = useMemo(
    () => (scan?.scannedDirs ?? []).filter((d) => d.exists).length,
    [scan],
  );

  return (
    <div className="flex h-full flex-col">
      <header className="px-8 pt-6 pb-2">
        <h1 className="text-xl font-semibold">模型管理</h1>
        <p className="mt-0.5 text-sm text-[var(--color-text-secondary)]">
          盘点本地大模型文件（LM Studio / Ollama / HuggingFace / ModelScope / ComfyUI / 自定义目录），看清空间去向——只读、不删除
        </p>
      </header>

      {/* 控制条 */}
      <div className="mx-8 mt-2 rounded-2xl bg-[var(--color-surface)] p-5 shadow-[var(--shadow-card)]">
        <div className="flex items-center gap-4">
          <div className="min-w-0 flex-1">
            {scan ? (
              <div>
                <div className="flex items-center gap-6">
                  <div>
                    <div className="text-xs text-[var(--color-text-secondary)]">本地模型文件</div>
                    <div className="mt-0.5 text-2xl font-bold text-[var(--color-primary-dark)] tabular-nums">
                      {scan.entries.length} 个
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
                  {scannedAt ? `盘点于 ${formatAgo(scannedAt)}` : ""}
                  {(scan.scannedDirs ?? []).length > 0 ? ` · 已命中 ${activeDirCount} 个模型目录` : ""}
                </div>
              </div>
            ) : (
              <div className="text-sm text-[var(--color-text-secondary)]">
                自动识别环境变量、官方配置、常见目录与自定义目录（全程只读，不上传、不删除）
              </div>
            )}
          </div>
          <button
            onClick={() => setShowDirs((v) => !v)}
            className="flex shrink-0 items-center gap-1.5 rounded-xl border border-[var(--color-line)] px-3.5 py-2.5 text-xs font-medium text-[var(--color-text-secondary)] transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)]"
          >
            <FolderPlus size={15} />
            扫描目录{customDirs.length > 0 ? `（+${customDirs.length}）` : ""}
          </button>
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
            {phase === "scanning" ? "盘点中…" : phase === "done" ? "重新盘点" : "开始盘点"}
          </button>
        </div>

        {showDirs && (
          <div className="mt-4 border-t border-[var(--color-line)] pt-4">
            <div className="flex gap-2">
              <input
                type="text"
                value={newDirInput}
                onChange={(e) => setNewDirInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void handleAddDir();
                }}
                placeholder="输入自定义模型目录完整路径，例如 D:\AI\Models"
                className="min-w-0 flex-1 rounded-xl border border-[var(--color-line)] bg-[var(--color-bg)] px-3.5 py-2 text-xs text-[var(--color-text-main)] outline-none focus:border-[var(--color-primary)]"
              />
              <button
                onClick={() => void handleAddDir()}
                disabled={phase === "scanning"}
                className="flex shrink-0 items-center gap-1 rounded-xl bg-[var(--color-primary)] px-3.5 py-2 text-xs font-medium text-white transition-colors hover:bg-[var(--color-primary-dark)] disabled:opacity-50"
              >
                <Plus size={14} />
                添加并盘点
              </button>
            </div>
            {dirError && <div className="mt-2 text-xs text-danger-text">{dirError}</div>}

            {customDirs.length > 0 && (
              <div className="mt-3 space-y-1.5">
                <div className="text-[11px] font-medium text-[var(--color-text-secondary)]">
                  已添加的自定义目录
                </div>
                {customDirs.map((dir) => (
                  <div
                    key={dir}
                    className="flex items-center justify-between gap-2 rounded-lg bg-[var(--color-bg)] px-3 py-1.5 text-xs"
                  >
                    <span className="min-w-0 truncate" title={dir}>
                      {dir}
                    </span>
                    <button
                      onClick={() => void handleRemoveDir(dir)}
                      disabled={phase === "scanning"}
                      className="flex shrink-0 items-center gap-1 text-[11px] text-[var(--color-text-secondary)] hover:text-danger-text disabled:opacity-50"
                    >
                      <Trash2 size={12} />
                      移除
                    </button>
                  </div>
                ))}
              </div>
            )}

            {scan && (scan.scannedDirs ?? []).length > 0 && (
              <div className="mt-3">
                <div className="mb-1.5 text-[11px] font-medium text-[var(--color-text-secondary)]">
                  本次检查的全部目录（绿点 = 存在）
                </div>
                <div className="max-h-36 space-y-1 overflow-y-auto pr-1 text-[11px] text-[var(--color-text-secondary)]">
                  {(scan.scannedDirs ?? []).map((d) => (
                    <div key={d.path} className="flex items-center gap-2">
                      <span
                        className={[
                          "h-1.5 w-1.5 shrink-0 rounded-full",
                          d.exists ? "bg-[var(--color-safe)]" : "bg-[var(--color-line)]",
                        ].join(" ")}
                      />
                      <span className="w-24 shrink-0 font-medium text-[var(--color-text-main)]">
                        {d.source}
                      </span>
                      <span className="min-w-0 flex-1 truncate" title={d.path}>
                        {d.path}
                      </span>
                    </div>
                  ))}
                </div>
              </div>
            )}
          </div>
        )}
      </div>

      {/* 主体区 */}
      <div className="flex-1 overflow-y-auto p-8 pt-5">
        {error && (
          <div className="rounded-xl bg-[var(--color-surface)] px-6 py-4 text-sm text-[var(--color-caution)] shadow-[var(--shadow-card)]">
            出了点问题：{error}
          </div>
        )}

        {!error && phase === "idle" && (
          <div className="flex h-full flex-col items-center justify-center gap-4">
            <div className="flex h-20 w-20 items-center justify-center rounded-3xl bg-[var(--color-primary-soft)]">
              <Boxes size={36} className="text-[var(--color-primary)]" />
            </div>
            <div className="text-center">
              <div className="text-base font-medium">还没有盘点结果</div>
              <div className="mt-1 max-w-md text-sm text-[var(--color-text-secondary)]">
                点击“开始盘点”，看看本地的大模型文件都在哪、占了多少。模型放 D 盘时会自动读取环境变量，也可以点上方“扫描目录”手动添加。
              </div>
            </div>
          </div>
        )}

        {!error && phase === "scanning" && (
          <div className="flex h-full flex-col items-center justify-center gap-4">
            <Loader2 size={40} className="animate-spin text-[var(--color-primary)]" />
            <div className="text-sm text-[var(--color-text-secondary)]">正在盘点本地模型目录…</div>
          </div>
        )}

        {!error && phase === "done" && scan && (
          <>
            {scan.entries.length === 0 ? (
              <div className="flex h-full flex-col items-center justify-center gap-3">
                <Boxes size={36} className="text-[var(--color-text-secondary)]" />
                <div className="text-base font-medium">没有发现本地大模型文件</div>
                <div className="max-w-md text-center text-sm text-[var(--color-text-secondary)]">
                  没在已知目录与环境变量位置找到 ≥50MB 的模型权重。如果你的模型存放在自定义文件夹，请点右上角“扫描目录”添加路径后重新盘点。
                </div>
              </div>
            ) : (
              <>
                <div className="mb-3 flex flex-wrap items-center gap-2.5">
                  <select
                    value={effectiveSourceFilter}
                    onChange={(e) => setSourceFilter(e.target.value)}
                    className="rounded-lg border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-1.5 text-xs"
                  >
                    <option value="all">全部来源</option>
                    {sources.map((s) => (
                      <option key={s} value={s}>
                        {s}
                      </option>
                    ))}
                  </select>
                  <select
                    value={sortBy}
                    onChange={(e) => setSortBy(e.target.value as SortBy)}
                    className="rounded-lg border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-1.5 text-xs"
                  >
                    <option value="size">按体积从大到小</option>
                    <option value="oldest">按最久未修改</option>
                    <option value="newest">按最近修改</option>
                  </select>
                  <input
                    type="text"
                    value={keyword}
                    onChange={(e) => setKeyword(e.target.value)}
                    placeholder="搜索模型名或路径…"
                    className="w-56 rounded-lg border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-1.5 text-xs text-[var(--color-text-main)] outline-none focus:border-[var(--color-primary)]"
                  />
                  <span className="ml-auto text-xs text-[var(--color-text-secondary)] tabular-nums">
                    当前筛选 {filteredEntries.length} 个文件 · 合计{" "}
                    <b className="text-[var(--color-text-main)]">{formatBytes(filteredTotalSize)}</b>
                  </span>
                </div>

                {rows.length === 0 ? (
                  <div className="flex h-56 flex-col items-center justify-center gap-2 text-sm text-[var(--color-text-secondary)]">
                    没有匹配当前筛选条件的模型文件
                  </div>
                ) : (
                  <div className="overflow-hidden rounded-2xl bg-[var(--color-surface)] shadow-[var(--shadow-card)]">
                    {rows.map((row, idx) => {
                      if (row.kind === "group") {
                        const expanded = expandedGroups.has(row.key);
                        return (
                          <div
                            key={row.key}
                            className={idx > 0 ? "border-t border-[var(--color-line)]" : ""}
                          >
                            <div
                              onClick={() => toggleGroup(row.key)}
                              className="flex cursor-pointer items-center gap-3 px-5 py-3 transition-colors hover:bg-[var(--color-bg)]"
                            >
                              {expanded ? (
                                <ChevronDown size={15} className="shrink-0 text-[var(--color-text-secondary)]" />
                              ) : (
                                <ChevronRight size={15} className="shrink-0 text-[var(--color-text-secondary)]" />
                              )}
                              <span
                                className={[
                                  "shrink-0 rounded-full px-2.5 py-1 text-[11px] font-medium",
                                  SOURCE_COLORS[row.source] ?? "bg-tag-bg text-tag-text",
                                ].join(" ")}
                              >
                                {row.source}
                              </span>
                              <div className="min-w-0 flex-1">
                                <div className="flex items-center gap-2">
                                  <span className="truncate text-sm font-medium" title={row.group}>
                                    {row.group}
                                  </span>
                                  <span className="shrink-0 rounded-full bg-tag-bg px-2 py-0.5 text-[10px] text-tag-text">
                                    {row.entries.length} 个分片
                                  </span>
                                </div>
                                <div className="truncate text-xs text-[var(--color-text-secondary)]">
                                  点击{expanded ? "收起" : "展开"}查看各分片文件与位置
                                </div>
                              </div>
                              <span className="shrink-0 text-xs text-[var(--color-text-secondary)]">
                                {formatDate(row.modified)}
                              </span>
                              <span className="w-20 shrink-0 text-right text-sm font-semibold tabular-nums">
                                {formatBytes(row.totalSize)}
                              </span>
                            </div>
                            {expanded && (
                              <div className="border-t border-[var(--color-line)] bg-[var(--color-bg)]/50">
                                {row.entries.map((m) => (
                                  <div
                                    key={m.path}
                                    className="flex items-center gap-3 border-b border-[var(--color-line)]/60 py-2.5 pl-12 pr-5 last:border-0"
                                  >
                                    <div className="min-w-0 flex-1">
                                      <div className="truncate text-xs font-medium" title={m.displayName ?? m.name}>
                                        {m.displayName ?? m.name}
                                      </div>
                                      <div
                                        className="truncate text-[11px] text-[var(--color-text-secondary)]"
                                        title={m.path}
                                      >
                                        {m.path}
                                      </div>
                                    </div>
                                    <span className="shrink-0 text-xs text-[var(--color-text-secondary)]">
                                      {formatDate(m.modified)}
                                    </span>
                                    <span className="w-20 shrink-0 text-right text-xs font-medium tabular-nums">
                                      {formatBytes(m.size)}
                                    </span>
                                    <button
                                      onClick={() => void openInExplorer(m.path, false)}
                                      title="在文件夹中打开，亲眼看看"
                                      className="flex shrink-0 items-center gap-1 rounded-lg px-2 py-1 text-xs text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--color-surface)] hover:text-[var(--color-text-main)]"
                                    >
                                      <FolderOpen size={14} />
                                      打开位置
                                    </button>
                                  </div>
                                ))}
                              </div>
                            )}
                          </div>
                        );
                      }

                      const m = row.entry;
                      const primaryTitle = m.displayName ?? m.name;
                      return (
                        <div
                          key={m.path}
                          className={[
                            "flex items-center gap-3 px-5 py-3",
                            idx > 0 ? "border-t border-[var(--color-line)]" : "",
                          ].join(" ")}
                        >
                          <span
                            className={[
                              "shrink-0 rounded-full px-2.5 py-1 text-[11px] font-medium",
                              SOURCE_COLORS[m.source] ?? "bg-tag-bg text-tag-text",
                            ].join(" ")}
                          >
                            {m.source}
                          </span>
                          <div className="min-w-0 flex-1">
                            <div className="flex items-center gap-2">
                              <span className="truncate text-sm font-medium" title={primaryTitle}>
                                {primaryTitle}
                              </span>
                              {m.group && (
                                <span className="shrink-0 rounded-full bg-tag-bg px-2 py-0.5 text-[10px] text-tag-text">
                                  {m.group}
                                </span>
                              )}
                              {m.isOrphan && (
                                <span className="shrink-0 rounded-full bg-warn-bg-strong px-2 py-0.5 text-[10px] text-warn-text-strong">
                                  孤儿权重
                                </span>
                              )}
                            </div>
                            <div
                              className="truncate text-xs text-[var(--color-text-secondary)]"
                              title={m.path}
                            >
                              {m.displayName && m.displayName !== m.name ? `${m.name} · ` : ""}
                              {m.path}
                            </div>
                          </div>
                          {m.cliHint && (
                            <button
                              onClick={() => copyCliHint(m.cliHint!)}
                              title={`复制卸载命令：${m.cliHint}`}
                              className="flex shrink-0 items-center gap-1 rounded-lg border border-[var(--color-line)] px-2.5 py-1 text-[11px] text-[var(--color-text-secondary)] transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)]"
                            >
                              {copiedCmd === m.cliHint ? (
                                <>
                                  <Check size={12} className="text-[var(--color-safe)]" />
                                  已复制
                                </>
                              ) : (
                                <>
                                  <Copy size={12} />
                                  复制 rm 命令
                                </>
                              )}
                            </button>
                          )}
                          <span className="shrink-0 text-xs text-[var(--color-text-secondary)]">
                            {formatDate(m.modified)}
                          </span>
                          <span className="w-20 shrink-0 text-right text-sm font-medium tabular-nums">
                            {formatBytes(m.size)}
                          </span>
                          <button
                            onClick={() => void openInExplorer(m.path, false)}
                            title="在文件夹中打开，亲眼看看"
                            className="flex shrink-0 items-center gap-1 rounded-lg px-2.5 py-1.5 text-xs text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--color-bg)] hover:text-[var(--color-text-main)]"
                          >
                            <FolderOpen size={15} />
                            打开位置
                          </button>
                        </div>
                      );
                    })}
                  </div>
                )}
              </>
            )}
            <p className="mt-4 text-center text-xs text-[var(--color-text-secondary)]">
              本页只做检测与展示，不会删除任何文件。Ollama 模型建议复制官方 rm 命令卸载，其余模型可点“打开位置”自行确认后处理。
            </p>
          </>
        )}
      </div>
    </div>
  );
}
