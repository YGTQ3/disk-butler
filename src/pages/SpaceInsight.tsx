import { useState } from "react";
import { Boxes, HardDrive } from "lucide-react";
import ModelManager from "./ModelManager";
import LargeFiles from "./LargeFiles";

type Tab = "models" | "large";

const TABS: { id: Tab; label: string; icon: React.ReactNode }[] = [
  { id: "models", label: "模型管家", icon: <Boxes size={16} /> },
  { id: "large", label: "大文件", icon: <HardDrive size={16} /> },
];

export default function SpaceInsight() {
  const [tab, setTab] = useState<Tab>("models");

  return (
    <div className="flex h-full flex-col">
      <div className="px-8 pt-4">
        <div className="flex gap-1 border-b border-[var(--color-line)]">
          {TABS.map((t) => {
            const active = tab === t.id;
            return (
              <button
                key={t.id}
                onClick={() => setTab(t.id)}
                className={[
                  "flex items-center gap-1.5 border-b-2 px-4 py-2 text-sm transition-colors",
                  active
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
      </div>
      <div className="min-h-0 flex-1">
        <div className={tab === "models" ? "h-full" : "hidden"}>
          <ModelManager />
        </div>
        <div className={tab === "large" ? "h-full" : "hidden"}>
          <LargeFiles />
        </div>
      </div>
    </div>
  );
}
