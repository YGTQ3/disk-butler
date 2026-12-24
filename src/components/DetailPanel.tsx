import { Folder, File, Info, FolderOpen, Settings } from "lucide-react";
import {
  TreeNode,
  CATEGORY_COLOR,
  CATEGORY_LABEL,
  SAFETY_META,
  formatBytes,
  openInExplorer,
  openSystemSettings,
} from "../types";

type SystemSettingsKind = "hibernation" | "virtual_memory";

const SYSTEM_FILE_SETTINGS: Record<
  string,
  { kind: SystemSettingsKind; label: string; hint: string }
> = {
  "hiberfil.sys": {
    kind: "hibernation",
    label: "打开电源选项",
    hint: "关闭休眠：选择电源按钮的功能 → 更改当前不可用的设置",
  },
  "pagefile.sys": {
    kind: "virtual_memory",
    label: "打开虚拟内存设置",
    hint: "会打开 Windows 的虚拟内存对话框，可能先弹 UAC",
  },
};

const ROOT_SYSTEM_FILE = /^[a-zA-Z]:\\(hiberfil|pagefile|swapfile)\.sys$/i;

interface Props {
  node: TreeNode | null;
  /** 根大小，用于计算占比 */
  rootSize: number;
}

export default function DetailPanel({ node, rootSize }: Props) {
  if (!node) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-3 px-6 text-center">
        <Info size={28} className="text-[var(--color-line)]" />
        <p className="text-sm leading-relaxed text-[var(--color-text-secondary)]">
          把鼠标移到左边的方块上
          <br />
          点击查看它的详细说明
        </p>
      </div>
    );
  }

  const safety = SAFETY_META[node.safety];
  const percent = rootSize > 0 ? ((node.size / rootSize) * 100).toFixed(1) : "0";
  const isKnownSystemFile =
    !node.isDir &&
    ROOT_SYSTEM_FILE.test(node.path) &&
    node.category === "systemFile" &&
    node.safety === "keep" &&
    !node.friendlyName.includes("历史遗留");
  const fileName = node.name.toLowerCase();
  const settings = isKnownSystemFile ? SYSTEM_FILE_SETTINGS[fileName] : undefined;
  const isSwapfile = isKnownSystemFile && fileName === "swapfile.sys";

  return (
    <div className="flex h-full flex-col gap-4 p-5">
      {/* 名称与分类 */}
      <div>
        <div className="flex items-center gap-2">
          {node.isDir ? (
            <Folder size={18} style={{ color: CATEGORY_COLOR[node.category] }} />
          ) : (
            <File size={18} style={{ color: CATEGORY_COLOR[node.category] }} />
          )}
          <span className="truncate text-base font-semibold" title={node.name}>
            {node.name}
          </span>
        </div>
        <div className="mt-1 text-sm text-[var(--color-text-secondary)]">{node.friendlyName}</div>
      </div>

      {/* 徽章行 */}
      <div className="flex flex-wrap items-center gap-2">
        <span
          className="rounded-full px-2.5 py-1 text-xs font-medium text-white"
          style={{ background: CATEGORY_COLOR[node.category] }}
        >
          {CATEGORY_LABEL[node.category]}
        </span>
        <span
          className="rounded-full px-2.5 py-1 text-xs font-medium text-white"
          style={{ background: safety.color }}
        >
          {safety.label}
        </span>
      </div>

      {/* 大小 */}
      <div className="rounded-xl bg-[var(--color-bg)] p-4">
        <div className="text-2xl font-bold">{formatBytes(node.size)}</div>
        <div className="mt-0.5 text-xs text-[var(--color-text-secondary)]">
          占当前视图的 {percent}%
        </div>
      </div>

      {/* 说明：这是什么、能不能动 */}
      <div>
        <div className="mb-1.5 text-xs font-medium text-[var(--color-text-secondary)]">
          这是什么？能不能动？
        </div>
        <p className="text-sm leading-relaxed">{node.description}</p>
      </div>

      {/* 系统文件：只跳转到 Windows 自带的修改位置，不代改 */}
      {(settings || isSwapfile) && (
        <div className="rounded-xl border border-[var(--color-line)] bg-[var(--color-bg)] p-3">
          <div className="text-xs font-medium text-[var(--color-text-secondary)]">改哪里？</div>
          {settings ? (
            <>
              <p className="mt-1 text-xs leading-relaxed text-[var(--color-text-secondary)]">
                {settings.hint}
              </p>
              <button
                onClick={() => void openSystemSettings(settings.kind)}
                title="打开 Windows 自带的设置界面，程序不会替你修改"
                className="mt-2 flex w-full items-center justify-center gap-1.5 rounded-xl border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-2 text-xs font-medium text-[var(--color-primary-dark)] transition-colors hover:bg-[var(--color-bg)]"
              >
                <Settings size={14} />
                {settings.label}
              </button>
            </>
          ) : (
            <p className="mt-1 text-xs leading-relaxed text-[var(--color-text-secondary)]">
              由系统自动管理，没有独立开关。
            </p>
          )}
        </div>
      )}

      {/* 路径 */}
      <div className="mt-auto">
        <div className="mb-1 text-xs font-medium text-[var(--color-text-secondary)]">完整路径</div>
        <div
          className="select-text break-all rounded-lg bg-[var(--color-bg)] px-3 py-2 text-xs text-[var(--color-text-secondary)]"
          title={node.path}
        >
          {node.path.replace(/::__others__$/, "（合并的小项目）")}
        </div>
        {!node.path.endsWith("::__others__") && (
          <button
            onClick={() => void openInExplorer(node.path, node.isDir)}
            className="mt-2 flex w-full items-center justify-center gap-1.5 rounded-xl border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-2 text-xs font-medium text-[var(--color-primary-dark)] transition-colors hover:bg-[var(--color-bg)]"
          >
            <FolderOpen size={14} />
            在文件夹中打开
          </button>
        )}
      </div>
    </div>
  );
}
