/** 与 Rust 端 serde 序列化结构一一对应的类型定义 */

import { invoke } from "@tauri-apps/api/core";
import { openPath, revealItemInDir } from "@tauri-apps/plugin-opener";

export type Category =
  | "system"
  | "software"
  | "cache"
  | "personal"
  | "systemFile"
  | "other";

export type Safety = "safe" | "caution" | "keep";

export interface TreeNode {
  name: string;
  path: string;
  size: number;
  isDir: boolean;
  hasChildren: boolean;
  category: Category;
  friendlyName: string;
  description: string;
  safety: Safety;
  children?: TreeNode[];
}

export interface ScanProgress {
  filesScanned: number;
  bytesScanned: number;
  currentPath: string;
  done: boolean;
  /** 精确百分比（MFT 极速引擎提供；慢速引擎缺省，前端按字节估算） */
  percent?: number;
  /** 阶段文案，如「正在读取文件表（极速）」 */
  phase?: string;
}

export interface DriveInfo {
  letter: string;
  mountPoint: string;
  total: number;
  free: number;
  used: number;
}

export interface PathDetail {
  path: string;
  size: number;
  /** true = 单个文件（清理时删文件本身）；缺省/false = 目录（只清内容、保留目录） */
  isFile?: boolean;
}

export interface CleanupItem {
  id: string;
  name: string;
  description: string;
  impact: string;
  paths: PathDetail[];
  size: number;
  safety: "safe" | "caution";
  kind: "junk" | "cache" | "data";
  negligible: boolean;
  defaultChecked: boolean;
}

export interface CleanupScan {
  items: CleanupItem[];
  free: number;
  spaceTight: boolean;
}

export interface DeepCleanReport {
  freed: number;
  freeBefore: number;
  freeAfter: number;
}

/** 系统级清理报告（Windows\Temp + 更新缓存） */
export interface SystemCleanReport {
  freed: number;
  freeBefore: number;
  freeAfter: number;
  /** 因检测到挂起更新/待重启，已跳过 Windows 更新缓存（只清了系统临时目录） */
  updateCacheSkipped: boolean;
}

/** 系统级清理·只读分析结果 */
export interface SystemAnalyzeReport {
  /** C:\Windows\Temp 当前大小（字节） */
  tempBytes: number;
  /** Windows 更新下载缓存当前大小（字节） */
  updateCacheBytes: number;
  /** 是否有挂起的 Windows 更新（有则清理时会跳过更新缓存） */
  updatePending: boolean;
}

/** 累计清理统计（本地持久化） */
export interface CleanupStats {
  totalFreed: number;
  totalRuns: number;
  lastAt: number;
}

/** 规则采集报告生成结果（「帮它认识更多软件」） */
export interface CollectResult {
  mdPath: string;
  jsonPath: string;
  softwareCount: number;
  dirRows: number;
  driveRows: number;
  elapsedSecs: number;
}

/** 页面文件一致性核验 */
export interface PagefileEntry {
  path: string;
  drive: string;
  initMb: number;
  maxMb: number;
  systemManaged: boolean;
}

export interface ActivePagefile {
  path: string;
  drive: string;
  allocatedMb: number;
}

export interface PagefileCheck {
  autoManaged: boolean;
  configured: PagefileEntry[];
  active: ActivePagefile[];
  /** 为空 = 一切正常 */
  issues: string[];
}

export interface DeepAnalyzeReport {
  lines: string[];
  recommended: boolean | null;
  backupGb: number | null;
  cancelled?: boolean;
}

export interface DismProgress {
  phase: "analyze" | "clean";
  percent: number;
}

export interface ItemResult {
  id: string;
  name: string;
  freed: number;
  skipped: number;
  error: string | null;
}

export interface CleanupReport {
  results: ItemResult[];
  totalFreed: number;
  freeBefore: number;
  freeAfter: number;
}

export interface StartupItem {
  id: string;
  name: string;
  command: string;
  location: string;
  enabled: boolean;
  needsAdmin: boolean;
  memMb: number;
  advice: "disable" | "keep" | "neutral";
  reason: string;
  icon?: string | null;
}

export interface MemoryOverview {
  total: number;
  used: number;
  available: number;
  swapTotal: number;
  swapUsed: number;
}

export interface ProcessGroup {
  name: string;
  friendlyName: string;
  description: string;
  kind: "closable" | "system" | "unknown";
  count: number;
  memory: number;
  icon?: string | null;
}

export interface MemoryReport {
  overview: MemoryOverview;
  groups: ProcessGroup[];
}

export interface ScanCache {
  /** 缓存格式版本（后端旧版缓存直接视为未命中） */
  version: number;
  scannedAt: number;
  root: string;
  tree: TreeNode;
}

/** 空间视图（模型管理 / 大文件）上次扫描结果的本地缓存。 */
export interface SpaceCache<T> {
  version: number;
  scannedAt: number;
  data: T;
}

export interface ModelEntry {
  source: string;
  name: string;
  displayName?: string | null;
  group?: string | null;
  path: string;
  size: number;
  modified: number;
  cliHint?: string | null;
  isOrphan: boolean;
}

export interface ScannedModelDir {
  source: string;
  path: string;
  exists: boolean;
  isCustom: boolean;
}

export interface ModelScan {
  entries: ModelEntry[];
  totalSize: number;
  scannedDirs: ScannedModelDir[];
}

export interface LargeFile {
  name: string;
  path: string;
  size: number;
  modified: number;
  drive: string;
  kind: string;
}

export interface LargeFilesScan {
  entries: LargeFile[];
  totalSize: number;
  matchedCount: number;
  scannedFiles: number;
  excluded: string[];
  minSize: number;
  scannedDrives: string[];
  engine: string;
  cancelled: boolean;
}

export interface LargeFilesProgress {
  drive: string;
  filesScanned: number;
  bytesScanned: number;
  currentPath: string;
  engine: string;
  done: boolean;
}

/** 分类 -> 设计令牌色（与 tokens.css / DESIGN.md 一致） */
export const CATEGORY_COLOR: Record<Category, string> = {
  system: "var(--color-cat-system)",
  software: "var(--color-cat-software)",
  cache: "var(--color-cat-cache)",
  personal: "var(--color-cat-personal)",
  systemFile: "var(--color-cat-system-file)",
  other: "var(--color-cat-other)",
};

export const CATEGORY_LABEL: Record<Category, string> = {
  system: "系统",
  software: "软件",
  cache: "缓存",
  personal: "个人文件",
  systemFile: "系统文件",
  other: "未识别",
};

export const SAFETY_META: Record<Safety, { label: string; color: string }> = {
  safe: { label: "可安全清理", color: "var(--color-safe)" },
  caution: { label: "谨慎操作", color: "var(--color-caution)" },
  keep: { label: "请勿删除", color: "var(--color-keep)" },
};

/** 人性化容量显示：1610612736 -> "1.5 GB" */
export function formatBytes(bytes: number): string {
  if (bytes === 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const i = Math.min(Math.floor(Math.log2(bytes) / 10), units.length - 1);
  const value = bytes / 2 ** (10 * i);
  return `${value >= 100 ? value.toFixed(0) : value.toFixed(1)} ${units[i]}`;
}

/** 在资源管理器中打开：目录进入内部，文件定位选中。失败时明确告知原因，绝不静默。 */
export async function openInExplorer(path: string, isDir: boolean): Promise<void> {
  try {
    if (isDir) {
      await openPath(path);
    } else {
      await revealItemInDir(path);
    }
  } catch (e) {
    alert(`没能打开这个位置：\n${path}\n\n原因：${String(e)}`);
  }
}

/** 打开系统文件对应的 Windows 修改位置（只读跳转，不提权）。 */
export async function openSystemSettings(
  kind: "hibernation" | "virtual_memory",
): Promise<void> {
  try {
    await invoke("open_system_settings", { kind });
  } catch (e) {
    alert(`没能打开系统设置：\n${String(e)}`);
  }
}

/** 人性化数字：12345678 -> "1234.6 万" */
export function formatCount(n: number): string {
  if (n >= 10000) return `${(n / 10000).toFixed(1)} 万`;
  return n.toLocaleString();
}

/** 相对时间：Unix 秒 -> "刚刚 / 5 分钟前 / 3 小时前 / 2 天前" */
export function formatAgo(unixSecs: number): string {
  const diff = Math.max(0, Date.now() / 1000 - unixSecs);
  if (diff < 60) return "刚刚";
  if (diff < 3600) return `${Math.floor(diff / 60)} 分钟前`;
  if (diff < 86400) return `${Math.floor(diff / 3600)} 小时前`;
  return `${Math.floor(diff / 86400)} 天前`;
}
