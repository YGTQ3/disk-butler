import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Boxes, Loader2, FolderOpen, Search, RotateCcw } from "lucide-react";
import { formatAgo, formatBytes, openInExplorer, type SpaceCache } from "../types";

interface ModelEntry {
  source: string;
  name: string;
  path: string;
  size: number;
}
interface ModelScan {
  entries: ModelEntry[];
  totalSize: number;
}

type Phase = "idle" | "scanning" | "done";

/** 来源标签配色（青绿主色系的柔和变体，仅作视觉区分） */
const SOURCE_COLORS: Record<string, string> = {
  "LM Studio": "bg-[var(--color-primary-soft)] text-[var(--color-primary-dark)]",
  Ollama: "bg-[#EAF4FF] text-[#1D4ED8]",
  HuggingFace: "bg-[#FFF4E6] text-[#B45309]",
  GPT4All: "bg-[#F3E8FF] text-[#7E22CE]",
  ModelScope: "bg-[#E7F8F0] text-[#047857]",
};

export default function ModelManager() {
  const [phase, setPhase] = useState<Phase>("idle");
  const [scan, setScan] = useState<ModelScan | null>(null);
  const [error, setError] = useState("");
  const [scannedAt, setScannedAt] = useState<number | null>(null);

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
    return () => {
      alive = false;
    };
  }, []);

  async function start() {
    setPhase("scanning");
    setError("");
    setScan(null);
    try {
      const r = await invoke<ModelScan>("scan_models");
      setScan(r);
      setScannedAt(Math.floor(Date.now() / 1000));
      setPhase("done");
    } catch (e) {
      setError(String(e));
      setPhase("idle");
    }
  }

  return (
    <div className="flex h-full flex-col">
      {/* 顶部标题 */}
      <header className="px-8 pt-6 pb-2">
        <h1 className="text-xl font-semibold">模型管理</h1>
        <p className="mt-0.5 text-sm text-[var(--color-text-secondary)]">
          盘点本地大模型文件（LM Studio / Ollama / HuggingFace 等），看清它们占了多少空间——只检测、不删除，删不删你自己定
        </p>
      </header>

      {/* 控制条 */}
      <div className="mx-8 mt-2 flex items-center gap-4 rounded-2xl bg-[var(--color-surface)] p-5 shadow-[var(--shadow-card)]">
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
            </div>
            </div>
          ) : (
            <div className="text-sm text-[var(--color-text-secondary)]">
              扫描已知的本地模型目录（全程只读，不上传、不删除）
            </div>
          )}
        </div>
        <button
          onClick={start}
          disabled={phase === "scanning"}
          className="flex items-center gap-2 rounded-xl bg-[var(--color-primary)] px-5 py-2.5 text-sm font-medium text-white transition-colors hover:bg-[var(--color-primary-dark)] disabled:opacity-50"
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
                点击“开始盘点”，看看本地的大模型文件都在哪、占了多少。这些通常是你自己下载的，需不需要保留由你决定。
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
                  没在 LM Studio / Ollama / HuggingFace 等常见目录里找到大模型文件。如果你的模型放在别处，本工具暂时看不到。
                </div>
              </div>
            ) : (
              <div className="overflow-hidden rounded-2xl bg-[var(--color-surface)] shadow-[var(--shadow-card)]">
                {scan.entries.map((m, i) => (
                  <div
                    key={m.path}
                    className={[
                      "flex items-center gap-3 px-5 py-3",
                      i > 0 ? "border-t border-[var(--color-line)]" : "",
                    ].join(" ")}
                  >
                    <span
                      className={[
                        "shrink-0 rounded-full px-2.5 py-1 text-[11px] font-medium",
                        SOURCE_COLORS[m.source] ??
                          "bg-[var(--color-bg)] text-[var(--color-text-secondary)]",
                      ].join(" ")}
                    >
                      {m.source}
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-sm font-medium" title={m.name}>
                        {m.name}
                      </div>
                      <div className="truncate text-xs text-[var(--color-text-secondary)]" title={m.path}>
                        {m.path}
                      </div>
                    </div>
                    <span className="shrink-0 text-sm font-medium tabular-nums">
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
