import { useState } from "react";
import { FolderTree, HardDrive } from "lucide-react";
import DiskInsight from "./DiskInsight";
import LargeFiles from "./LargeFiles";

type Tab = "tree" | "large";

const TABS: { id: Tab; label: string; hint: string; icon: React.ReactNode }[] = [
  {
    id: "tree",
    label: "磁盘视图",
    hint: "看清每一寸空间被谁占用，点击方块可以层层深入",
    icon: <FolderTree size={16} />,
  },
  {
    id: "large",
    label: "大文件扫描",
    hint: "按单文件盘点大文件（支持选盘、阈值切换与 MFT 秒级加速），只读、不删除，删不删你自己定",
    icon: <HardDrive size={16} />,
  },
];

export default function InsightShell({ active }: { active: boolean }) {
  const [tab, setTab] = useState<Tab>("tree");
  const current = TABS.find((t) => t.id === tab)!;

  return (
    <div className="flex h-full flex-col">
      <div className="px-8 pt-4">
        <div className="flex items-center gap-1 border-b border-[var(--color-line)]">
          {TABS.map((t) => {
            const selected = tab === t.id;
            return (
              <button
                key={t.id}
                onClick={() => setTab(t.id)}
                className={[
                  "flex items-center gap-1.5 border-b-2 px-4 py-2 text-sm transition-colors",
                  selected
                    ? "border-[var(--color-primary)] font-medium text-[var(--color-primary-dark)]"
                    : "border-transparent text-[var(--color-text-secondary)] hover:text-[var(--color-text-main)]",
                ].join(" ")}
              >
                {t.icon}
                {t.label}
              </button>
            );
          })}
        </div>
        <p className="mt-2 text-sm text-[var(--color-text-secondary)]">{current.hint}</p>
      </div>
      <div className="min-h-0 flex-1">
        <div className={tab === "tree" ? "h-full" : "hidden"}>
          <DiskInsight active={active && tab === "tree"} embedded />
        </div>
        <div className={tab === "large" ? "h-full" : "hidden"}>
          <LargeFiles embedded />
        </div>
      </div>
    </div>
  );
}
