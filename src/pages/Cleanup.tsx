import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { motion, AnimatePresence } from "framer-motion";
import {
  Sparkles,
  Loader2,
  ShieldCheck,
  AlertTriangle,
  CheckCircle2,
  XCircle,
  RotateCcw,
  ChevronDown,
  Trash2,
  Gauge,
  Archive,
  Wrench,
  FolderOpen,
  Box,
  X,
  Terminal,
  Layers,
  Home,
  Copy,
  Lock,
} from "lucide-react";
import {
  CleanupItem,
  CleanupScan,
  CleanupReport,
  CleanupStats,
  DeepCleanReport,
  DeepAnalyzeReport,
  DismProgress,
  SystemCleanReport,
  SystemAnalyzeReport,
  formatBytes,
  openInExplorer,
} from "../types";

type Phase = "loading" | "ready" | "confirm" | "cleaning" | "done";
type DeepPhase = "idle" | "intro" | "analyzing" | "analyzed" | "confirm" | "running" | "done";
type PptPhase = "idle" | "scanning" | "ready" | "confirm" | "exporting" | "cleaning" | "done";
type CondaModalPhase = "idle" | "ready" | "confirm" | "cleaning" | "done";
type ResiduePhase = "idle" | "scanning" | "ready" | "confirm" | "cleaning" | "done";

/** 高级 · conda 环境总览（字段与后端契约对齐） */
interface CondaEnvInfo {
  name: string;
  isBase: boolean;
  path: string;
  sizeBytes: number;
  fileCount: number;
  pythonVersion: string;
  packageCount: number;
  lastChanged: number;
}
interface CondaPkgs {
  path: string;
  sizeBytes: number;
  packageDirCount: number;
  reclaimableBytes: number;
  tarballCount: number;
  tarballBytes: number;
  packageCount: number;
  packageBytes: number;
  indexCacheCount: number;
  tempfileCount: number;
  logfileCount: number;
  dryRunOk: boolean;
  dryRunError: string;
}
interface CondaEnvScan {
  available: boolean;
  condaPath: string;
  condaVersion: string;
  baseDir: string;
  envs: CondaEnvInfo[];
  envsTotalBytes: number;
  pkgs: CondaPkgs | null;
}
interface CondaCleanReport {
  freed: number;
  pkgsBefore: number;
  pkgsAfter: number;
  condaPath: string;
}

/** 高级 · 软件残留与数据盘点（字段与后端契约对齐） */
interface ToolResidueItem {
  id: string;
  group: "cache" | "data";
  name: string;
  tool: string;
  path: string;
  displayPath: string;
  sizeBytes: number;
  lastWrite: number;
  risk: "" | "skills" | "profile" | "history";
  description: string;
  impact: string;
  warn: string;
}
interface ToolResidueScan {
  items: ToolResidueItem[];
  totalCount: number;
  totalSize: number;
  cacheCount: number;
  cacheSize: number;
  dataCount: number;
  dataSize: number;
}
interface AppDataDirInfo {
  root: "Local" | "Roaming";
  name: string;
  relPath: string;
  /** 绝对路径（后端返回，用于打开位置） */
  path: string;
  sizeBytes: number;
  fileCount: number;
  lastWrite: number;
  softwareKey: string;
  software: string;
  category: "in_use" | "residue" | "locked";
  lockedReason: "" | "chat" | "system";
  installRecord: "found" | "not_found";
  /** "empty" = 整根空壳根（0 文件、满 ≥7 天、过保护名单） */
  rootState: "normal" | "empty";
}
interface AppDataInventory {
  dirs: AppDataDirInfo[];
  totalCount: number;
  totalSize: number;
}
interface ResidueCleanReport {
  removed: number;
  freed: number;
  skipped: number;
  errors: string[];
}
interface AppDataGroup {
  key: string;
  software: string;
  dirs: AppDataDirInfo[];
  sizeBytes: number;
  category: "in_use" | "residue" | "locked";
  lockedReason: "" | "chat" | "system";
}
interface ResiduePickMeta {
  id: string;
  label: string;
  sizeBytes: number;
  kind: "cache" | "data" | "appdata";
  risk: "" | "skills" | "profile" | "history" | "inuse";
  empty: boolean;
}

/** 清理 id 规则：工具项 = tool:${id}；AppData 目录 = appdata:${root}:${name} */
function toolItemKey(it: { id: string }): string {
  return `tool:${it.id}`;
}
function appDirKey(d: { root: string; name: string }): string {
  return `appdata:${d.root}:${d.name}`;
}

/** 整根空壳根功能总开关（默认关）：用户 2026-12-29 指示「避免误删风险先隐藏」。
 * 启用需同时打开后端 residue.rs 的 EMPTY_ROOT_ENABLED，否则后端不会返回空壳根。 */
const EMPTY_ROOT_ENABLED = false;

/** 高级 · PowerPoint 自动保存残留 */
interface PptTmpFile {
  name: string;
  size: number;
  modified: number;
}
interface PptTmpScan {
  files: PptTmpFile[];
  totalCount: number;
  totalSize: number;
  dir: string;
  powerpointRunning: boolean;
}
interface PptTmpExportReport {
  exportedCount: number;
  exportedBytes: number;
  destDir: string;
  files: { from: string; to: string }[];
  errors: string[];
}
interface PptTmpCleanReport {
  removed: number;
  freed: number;
  skipped: number;
  errors: string[];
}
interface PptDayGroup {
  date: string;
  files: PptTmpFile[];
  size: number;
  /** 该日落在最近 7 天内 → 可能还在编辑/使用，不建议删 */
  recent: boolean;
}

function localDateKeyOf(sec: number): string {
  const d = new Date(sec * 1000);
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

/** Unix 秒 → 本地日期 YYYY-MM-DD（0/无效值显示 —） */
function fmtDate(sec: number): string {
  return sec > 0 ? localDateKeyOf(sec) : "—";
}

/** Unix 秒 → 本地完整时间 YYYY-MM-DD HH:MM */
function fmtDateTime(sec: number): string {
  if (!sec || sec <= 0) return "—";
  const d = new Date(sec * 1000);
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  return `${localDateKeyOf(sec)} ${hh}:${mm}`;
}

/** 相对时间（本地日历天）：今天 / 昨天 / N 天前 / 约 N 个月前 / 约 N 年前 */
function relTime(sec: number): string {
  if (!sec || sec <= 0) return "";
  const now = new Date();
  const d = new Date(sec * 1000);
  const startToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const startThat = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const days = Math.round((startToday - startThat) / 86400000);
  if (days <= 0) return "今天";
  if (days === 1) return "昨天";
  if (days < 30) return `${days} 天前`;
  if (days < 365) return `约 ${Math.max(1, Math.round(days / 30))} 个月前`;
  return `约 ${Math.max(1, Math.floor(days / 365))} 年前`;
}

/** 按本地日期分组：创建时间越久越靠前（旧→新） */
function buildPptDayGroups(files: PptTmpFile[]): PptDayGroup[] {
  const cutoff = new Date();
  cutoff.setHours(0, 0, 0, 0);
  cutoff.setDate(cutoff.getDate() - 6);
  const cutoffKey = localDateKeyOf(Math.floor(cutoff.getTime() / 1000));
  const map = new Map<string, PptTmpFile[]>();
  for (const f of files) {
    const key = localDateKeyOf(f.modified);
    const arr = map.get(key);
    if (arr) arr.push(f);
    else map.set(key, [f]);
  }
  return [...map.entries()]
    .sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0))
    .map(([date, list]) => {
      list.sort((x, y) => x.modified - y.modified || (x.name < y.name ? -1 : 1));
      return {
        date,
        files: list,
        size: list.reduce((s, f) => s + f.size, 0),
        recent: date >= cutoffKey,
      };
    });
}

const WEEKDAYS = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];

function weekdayOfDate(dateKey: string): string {
  const [y, m, d] = dateKey.split("-").map(Number);
  return WEEKDAYS[new Date(y, m - 1, d).getDay()];
}

function hhmmOf(sec: number): string {
  const d = new Date(sec * 1000);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

/** 导出子文件夹名：同月 → `PPT自动保存恢复_YYYYMM`；跨月 → `PPT自动保存恢复_起始日-结束日` */
function pptExportFolderName(days: PptDayGroup[]): string {
  if (days.length === 0) return "PPT自动保存恢复";
  const from = days[0].date;
  const to = days[days.length - 1].date;
  const ymFrom = from.slice(0, 7).replace("-", "");
  const ymTo = to.slice(0, 7).replace("-", "");
  if (ymFrom === ymTo) return `PPT自动保存恢复_${ymFrom}`;
  return `PPT自动保存恢复_${from.replace(/-/g, "")}-${to.replace(/-/g, "")}`;
}

/** conda 删除环境的官方命令（名称含空格时加引号；只复制，不自动执行） */
function condaRemoveCmd(envName: string): string {
  const arg = /\s/.test(envName) ? `"${envName}"` : envName;
  return `conda env remove -n ${arg}`;
}

/** AppData 孤儿残留（已卸载软件遗留目录） */
interface OrphanEntry {
  path: string;
  appName: string;
  size: number;
  /** 非空 = 含云端同步资产等，删前需用户确认（条目下方醒目展示） */
  note: string;
}
interface OrphanScan {
  confirmed: OrphanEntry[];
}

const KIND_META = {
  junk: {
    title: "垃圾残留",
    icon: <Trash2 size={15} />,
    subtitle: (tight: boolean) => (tight ? "删了纯赚，不影响任何功能" : "删了纯赚，不影响任何功能"),
  },
  cache: {
    title: "性能缓存",
    icon: <Gauge size={15} />,
    subtitle: (tight: boolean) =>
      tight
        ? "磁盘空间紧张，已为你勾选可清理的缓存"
        : "缓存能加快软件运行。当前空间充足，建议留着（默认未勾选）",
  },
  data: {
    title: "含个人数据",
    icon: <Archive size={15} />,
    subtitle: () => "删除有实际代价，看清说明再勾选",
  },
} as const;

// DISM 体验批（0.8.0 #1/#2/#3）：进行中“已用时心跳”格式化 + 卡住软阈值。
// 软阈值＝超过通常区间才提示（不早报狼来了）；仅安心提示，不自动杀进程（真取消属 P2，未做）。
const DEEP_ANALYZE_STUCK_SEC = 300; // 分析通常 1~3 分钟，超 5 分钟提示
const DEEP_CLEAN_STUCK_SEC = 1500; // 清理通常 5~20 分钟，超 25 分钟提示
function fmtElapsed(sec: number): string {
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return m > 0 ? `${m} 分 ${s.toString().padStart(2, "0")} 秒` : `${s} 秒`;
}

export default function Cleanup() {
  const [phase, setPhase] = useState<Phase>("loading");
  const [scan, setScan] = useState<CleanupScan | null>(null);
  const [checked, setChecked] = useState<Set<string>>(new Set());
  const [report, setReport] = useState<CleanupReport | null>(null);
  const [error, setError] = useState("");

  // 高级：系统深度清理（两步式：先分析 → 用户确认 → 再清理）
  const [deepPhase, setDeepPhase] = useState<DeepPhase>("idle");
  const [analyzeReport, setAnalyzeReport] = useState<DeepAnalyzeReport | null>(null);
  const [deepReport, setDeepReport] = useState<DeepCleanReport | null>(null);
  const [deepError, setDeepError] = useState("");
  const [deepNotice, setDeepNotice] = useState("");
  const [deepCancelling, setDeepCancelling] = useState(false);
  const [deepElapsed, setDeepElapsed] = useState(0); // DISM 分析/清理已用时（秒），心跳显示
  const [deepProgress, setDeepProgress] = useState<number | null>(null);
  const [deepUpdatePending, setDeepUpdatePending] = useState(false);
  /** 深度清理完成后的结果弹窗（关闭后卡片内仍保留一行小结） */
  const [showDeepResult, setShowDeepResult] = useState(false);

  // 高级：系统级清理（Windows\Temp + 更新缓存）——引导弹窗 → 分析（只读）→ 结果面板 → 确认弹窗 → 清理 → 完成弹窗
  const [sysPhase, setSysPhase] = useState<
    "idle" | "intro" | "analyzing" | "analyzed" | "confirm" | "running" | "done"
  >("idle");
  const [sysAnalyze, setSysAnalyze] = useState<SystemAnalyzeReport | null>(null);
  const [sysReport, setSysReport] = useState<SystemCleanReport | null>(null);
  const [sysError, setSysError] = useState("");
  const [showSysResult, setShowSysResult] = useState(false);

  async function doSystemAnalyze() {
    setSysPhase("analyzing");
    setSysError("");
    try {
      const r = await invoke<SystemAnalyzeReport>("analyze_system_clean");
      setSysAnalyze(r);
      setSysPhase("analyzed");
    } catch (e) {
      setSysError(String(e));
      setSysPhase("idle");
    }
  }

  async function doSystemClean() {
    setSysPhase("running");
    setSysError("");
    try {
      const r = await invoke<SystemCleanReport>("run_deep_clean_system");
      setSysReport(r);
      setSysPhase("done");
      setShowSysResult(true);
      loadStats();
    } catch (e) {
      setSysError(String(e));
      setSysPhase("analyzed");
    }
  }

  // 累计清理统计（本地持久化的成就感数字）
  const [stats, setStats] = useState<CleanupStats | null>(null);

  // 事故下架（v0.7.11，docs/21）：残留检查曾把在用软件误判"已卸载"（误报，触碰宁漏报不误报），
  // 确定可用前不再上架——入口隐藏 + 后端命令不注册。修复验证后改 true 重新上架。
  const ORPHAN_FEATURE_ENABLED = false;

  // AppData 孤儿残留检查（已卸载软件遗留目录，"回头清存量"）
  const [orphan, setOrphan] = useState<{
    phase: "loading" | "ready" | "confirm";
    report?: OrphanScan;
    checked: Set<string>;
  } | null>(null);
  const [cleaningOrphan, setCleaningOrphan] = useState(false);
  const [orphanMsg, setOrphanMsg] = useState("");

  /** 打开"残留检查"：扫描已卸载软件在 AppData/ProgramData 的遗留目录 */
  async function startOrphanScan() {
    setOrphanMsg("");
    setOrphan({ phase: "loading", checked: new Set() });
    try {
      const report = await invoke<OrphanScan>("scan_orphan_dirs");
      setOrphan({ phase: "ready", report, checked: new Set() });
    } catch (e) {
      setOrphan(null);
      setOrphanMsg(String(e));
    }
  }

  /** 清理勾选的孤儿目录（后端会当场重扫白名单校验，前端选中项不被信任） */
  async function doCleanOrphans() {
    if (!orphan?.report) return;
    setCleaningOrphan(true);
    try {
      const r = await invoke<{ freed: number; errors: string[] }>("clean_orphan_dirs", {
        paths: [...orphan.checked],
      });
      setOrphanMsg(
        r.errors.length > 0 ? `残留清理：${r.errors.join("；")}` : `已清理，释放 ${formatBytes(r.freed)}。`,
      );
      loadStats();
    } catch (e) {
      setOrphanMsg(String(e));
    } finally {
      setCleaningOrphan(false);
      setOrphan(null);
    }
  }

  async function loadStats() {
    try {
      setStats(await invoke<CleanupStats>("get_cleanup_stats"));
    } catch {
      // 统计是锦上添花，失败不打扰用户
    }
  }

  // 高级 · PowerPoint 自动保存残留：卡片只做入口；按天列表/勾选/导出/清理都在独立弹窗里
  const [pptOpen, setPptOpen] = useState(false);
  const [pptPhase, setPptPhase] = useState<PptPhase>("idle");
  const [pptScan, setPptScan] = useState<PptTmpScan | null>(null);
  const [pptChecked, setPptChecked] = useState<Set<string>>(new Set());
  const [pptExpanded, setPptExpanded] = useState<Set<string>>(new Set());
  const [pptExport, setPptExport] = useState<PptTmpExportReport | null>(null);
  const [pptExportOpen, setPptExportOpen] = useState(false);
  const [pptClean, setPptClean] = useState<PptTmpCleanReport | null>(null);
  const [pptMsg, setPptMsg] = useState("");
  const [pptError, setPptError] = useState("");

  async function startPptScan() {
    setPptOpen(true);
    setPptPhase("scanning");
    setPptError("");
    setPptMsg("");
    setPptExport(null);
    setPptExportOpen(false);
    setPptClean(null);
    try {
      const r = await invoke<PptTmpScan>("scan_powerpoint_tmp");
      setPptScan(r);
      setPptChecked(new Set());
      setPptExpanded(new Set());
      setPptPhase("ready");
    } catch (e) {
      setPptError(String(e));
      setPptPhase(pptScan ? "ready" : "idle");
      setPptOpen(false);
    }
  }

  /** 打开已扫描的残留列表弹窗（不重扫、保留勾选） */
  function openPptList() {
    if (!pptScan || pptPhase === "scanning" || pptPhase === "exporting" || pptPhase === "cleaning") return;
    setPptError("");
    setPptOpen(true);
    if (pptPhase !== "confirm" && pptPhase !== "done") setPptPhase("ready");
  }

  function closePptModal() {
    if (pptPhase === "scanning" || pptPhase === "exporting" || pptPhase === "cleaning") return;
    setPptOpen(false);
    setPptExportOpen(false);
    if (pptPhase === "confirm" || pptPhase === "done") setPptPhase(pptScan ? "ready" : "idle");
  }

  const pptDays = useMemo(() => (pptScan ? buildPptDayGroups(pptScan.files) : []), [pptScan]);
  const pptSelectedDays = useMemo(
    () => pptDays.filter((d) => pptChecked.has(d.date)),
    [pptDays, pptChecked],
  );
  const pptSelectedNames = useMemo(
    () => pptSelectedDays.flatMap((d) => d.files.map((f) => f.name)),
    [pptSelectedDays],
  );
  const pptSelectedSize = useMemo(
    () => pptSelectedDays.reduce((s, d) => s + d.size, 0),
    [pptSelectedDays],
  );
  const pptMaxDaySize = useMemo(
    () => Math.max(1, ...pptDays.map((d) => d.size)),
    [pptDays],
  );
  const pptAllSelected = useMemo(
    () => pptDays.length > 0 && pptDays.every((d) => pptChecked.has(d.date)),
    [pptDays, pptChecked],
  );
  const pptBusy = pptPhase === "scanning" || pptPhase === "exporting" || pptPhase === "cleaning";

  function togglePptDay(date: string) {
    setPptChecked((cur) => {
      const s = new Set(cur);
      if (s.has(date)) s.delete(date);
      else s.add(date);
      return s;
    });
  }

  /** 全选 / 取消全选（按天） */
  function togglePptSelectAll() {
    setPptChecked((cur) => {
      const all = pptDays.length > 0 && pptDays.every((d) => cur.has(d.date));
      return all ? new Set() : new Set(pptDays.map((d) => d.date));
    });
  }

  /** 导出所选副本到用户自选位置（后端收进新建子文件夹、重扫白名单校验、改名 .pptx 并附说明清单） */
  async function doPptExport() {
    if (pptSelectedNames.length === 0) return;
    setPptError("");
    setPptMsg("");
    setPptClean(null);
    setPptExportOpen(false);
    const folderName = pptExportFolderName(pptSelectedDays);
    let picked: string | string[] | null = null;
    try {
      picked = await openDialog({
        directory: true,
        multiple: false,
        title: `选择导出位置（将在其中新建「${folderName}」文件夹收纳全部副本）`,
      });
    } catch (e) {
      setPptError(`没能打开文件夹选择框：${String(e)}`);
      return;
    }
    const dest = typeof picked === "string" ? picked : Array.isArray(picked) ? picked[0] : null;
    if (!dest) return;
    setPptPhase("exporting");
    try {
      const r = await invoke<PptTmpExportReport>("export_powerpoint_tmp", {
        names: pptSelectedNames,
        destDir: dest,
        folderName,
      });
      setPptExport(r);
      setPptMsg("");
      setPptExportOpen(true);
      setPptPhase("ready");
    } catch (e) {
      setPptError(String(e));
      setPptPhase("ready");
    }
  }

  /** 清理所选副本（永久删除；后端当场重扫白名单） */
  async function doPptClean() {
    if (pptSelectedNames.length === 0) return;
    setPptPhase("cleaning");
    setPptError("");
    setPptMsg("");
    try {
      const r = await invoke<PptTmpCleanReport>("clean_powerpoint_tmp", {
        names: pptSelectedNames,
      });
      setPptClean(r);
      setPptMsg(
        `已清理 ${r.removed} 个副本，释放 ${formatBytes(r.freed)}` +
          (r.skipped > 0 ? `；${r.skipped} 个被占用已跳过` : "") +
          "。",
      );
      loadStats();
      const s = await invoke<PptTmpScan>("scan_powerpoint_tmp");
      setPptScan(s);
      setPptChecked(new Set());
      setPptExpanded(new Set());
      setPptPhase("done");
    } catch (e) {
      setPptError(String(e));
      setPptPhase("ready");
    }
  }

  // 高级 · conda 环境总览：卡片只做入口；环境列表 / pkgs 包缓存 / 确认 / 结果都在独立弹窗里
  const [condaOpen, setCondaOpen] = useState(false);
  const [condaPhase, setCondaPhase] = useState<CondaModalPhase>("idle");
  const [condaScan, setCondaScan] = useState<CondaEnvScan | null>(null);
  const [condaNoConda, setCondaNoConda] = useState(false);
  const [condaScanning, setCondaScanning] = useState(false);
  const [condaCleanElapsed, setCondaCleanElapsed] = useState(0);
  const [condaError, setCondaError] = useState("");
  const [condaClean, setCondaClean] = useState<CondaCleanReport | null>(null);
  const [condaExpanded, setCondaExpanded] = useState<Set<string>>(new Set(["pkgs"]));
  const [condaCopied, setCondaCopied] = useState("");
  const condaBusy = condaScanning || condaPhase === "cleaning";

  async function startCondaScan() {
    if (condaBusy) return;
    setCondaScanning(true);
    setCondaError("");
    setCondaNoConda(false);
    try {
      const r = await invoke<CondaEnvScan>("scan_conda_envs");
      if (!r.available) {
        setCondaScan(null);
        setCondaNoConda(true);
        setCondaOpen(false);
        setCondaPhase("idle");
        return;
      }
      setCondaScan(r);
      setCondaExpanded(new Set(["pkgs"]));
      setCondaClean(null);
      setCondaPhase("ready");
      setCondaOpen(true);
    } catch (e) {
      setCondaError(String(e));
    } finally {
      setCondaScanning(false);
    }
  }

  async function rescanCondaModal() {
    if (condaBusy) return;
    setCondaScanning(true);
    setCondaError("");
    try {
      const r = await invoke<CondaEnvScan>("scan_conda_envs");
      if (!r.available) {
        setCondaScan(null);
        setCondaNoConda(true);
        setCondaOpen(false);
        setCondaPhase("idle");
        return;
      }
      setCondaScan(r);
      setCondaExpanded((cur) => (cur.has("pkgs") ? cur : new Set(cur).add("pkgs")));
      setCondaPhase("ready");
    } catch (e) {
      setCondaError(String(e));
    } finally {
      setCondaScanning(false);
    }
  }

  function openCondaModal() {
    if (!condaScan || condaBusy) return;
    setCondaError("");
    setCondaOpen(true);
    if (condaPhase !== "confirm" && condaPhase !== "done") setCondaPhase("ready");
  }

  function closeCondaModal() {
    if (condaPhase === "cleaning") return;
    setCondaOpen(false);
    if (condaPhase === "confirm" || condaPhase === "done") setCondaPhase("ready");
  }

  /** 用 conda 官方命令清理包缓存（后端调用 conda clean --all，只清未使用项） */
  async function doCondaClean() {
    if (condaPhase === "cleaning") return;
    setCondaPhase("cleaning");
    setCondaError("");
    try {
      const r = await invoke<CondaCleanReport>("clean_conda_pkgs");
      setCondaClean(r);
      setCondaPhase("done");
      loadStats();
      // 清理后静默重扫，供结果页/主弹窗展示最新数据（失败不影响结果弹窗）
      try {
        const s = await invoke<CondaEnvScan>("scan_conda_envs");
        if (s.available) setCondaScan(s);
      } catch {
        // 忽略：结果弹窗已显示官方返回的数据
      }
    } catch (e) {
      setCondaError(String(e));
      setCondaPhase("ready");
    }
  }

  /** 复制删除环境的官方命令（不代为删除） */
  async function copyCondaRemoveCmd(envName: string) {
    const cmd = condaRemoveCmd(envName);
    try {
      await navigator.clipboard.writeText(cmd);
      setCondaCopied(envName);
      window.setTimeout(() => {
        setCondaCopied((cur) => (cur === envName ? "" : cur));
      }, 1500);
    } catch (e) {
      alert(`没能复制到剪贴板，请手动复制：\n${cmd}\n\n原因：${String(e)}`);
    }
  }

  function toggleCondaExpanded(key: string) {
    setCondaExpanded((cur) => {
      const s = new Set(cur);
      if (s.has(key)) s.delete(key);
      else s.add(key);
      return s;
    });
  }

  const condaMaxEnvSize = useMemo(
    () => Math.max(1, ...(condaScan?.envs.map((e) => e.sizeBytes) ?? [1])),
    [condaScan],
  );
  const condaBars = useMemo(() => {
    if (!condaScan) return [] as { key: string; name: string; tag: string; sizeBytes: number; isPkgs: boolean }[];
    const bars: { key: string; name: string; tag: string; sizeBytes: number; isPkgs: boolean }[] = condaScan.envs.map((e) => ({
      key: `env:${e.name}`,
      name: e.name,
      tag: e.isBase ? "基础环境" : "",
      sizeBytes: e.sizeBytes,
      isPkgs: false,
    }));
    if (condaScan.pkgs) {
      bars.push({ key: "pkgs", name: "pkgs", tag: "共享缓存", sizeBytes: condaScan.pkgs.sizeBytes, isPkgs: true });
    }
    return bars;
  }, [condaScan]);
  const condaBarMax = useMemo(() => Math.max(1, ...condaBars.map((b) => b.sizeBytes)), [condaBars]);

  // 高级 · 软件残留与数据盘点：工具残留 / AppData 双 Tab 盘点，勾选后二次确认永久删除
  const [resOpen, setResOpen] = useState(false);
  const [resPhase, setResPhase] = useState<ResiduePhase>("idle");
  const [resTab, setResTab] = useState<"tool" | "appdata">("tool");
  const [toolScan, setToolScan] = useState<ToolResidueScan | null>(null);
  const [appInv, setAppInv] = useState<AppDataInventory | null>(null);
  const [resChecked, setResChecked] = useState<Set<string>>(new Set());
  const [resExpanded, setResExpanded] = useState<Set<string>>(new Set());
  const [resExpandedGroups, setResExpandedGroups] = useState<Set<string>>(new Set());
  const [resScanElapsed, setResScanElapsed] = useState(0);
  const [resCleanElapsed, setResCleanElapsed] = useState(0);
  const [resClean, setResClean] = useState<ResidueCleanReport | null>(null);
  const [resError, setResError] = useState("");
  const [resRefreshing, setResRefreshing] = useState(false);
  const [adSearch, setAdSearch] = useState("");
  const [adFilter, setAdFilter] = useState<"all" | "residue" | "in_use" | "locked" | "empty">("all");
  const resModalBusy = resPhase === "cleaning";

  async function startResidueScan() {
    if (resPhase === "scanning" || resPhase === "cleaning" || resRefreshing) return;
    setResOpen(true);
    setResPhase("scanning");
    setResError("");
    setResClean(null);
    setResScanElapsed(0);
    try {
      const [t, a] = await Promise.all([
        invoke<ToolResidueScan>("scan_tool_residue"),
        invoke<AppDataInventory>("scan_appdata_inventory"),
      ]);
      setToolScan(t);
      setAppInv(a);
      setResChecked(new Set());
      setResExpanded(new Set());
      setResExpandedGroups(new Set());
      setResPhase("ready");
    } catch (e) {
      setResError(String(e));
      setResPhase(toolScan && appInv ? "ready" : "idle");
      setResOpen(false);
    }
  }

  /** 打开已扫描的盘点弹窗（不重扫、保留勾选） */
  function openResidueModal() {
    if (!toolScan || !appInv || resPhase === "scanning" || resPhase === "cleaning" || resRefreshing) return;
    setResError("");
    setResOpen(true);
    if (resPhase !== "confirm" && resPhase !== "done") setResPhase("ready");
  }

  function closeResidueModal() {
    if (resPhase === "scanning" || resPhase === "cleaning") return;
    setResOpen(false);
    if (resPhase === "confirm" || resPhase === "done") setResPhase("ready");
  }

  /** 清理完成 → 关闭结果弹窗，后台静默重扫刷新卡片摘要 */
  async function finishResidueDone() {
    if (resRefreshing) return;
    setResOpen(false);
    setResClean(null);
    setResChecked(new Set());
    setResPhase("idle");
    setResError("");
    setResRefreshing(true);
    try {
      const [t, a] = await Promise.all([
        invoke<ToolResidueScan>("scan_tool_residue"),
        invoke<AppDataInventory>("scan_appdata_inventory"),
      ]);
      setToolScan(t);
      setAppInv(a);
      setResExpanded(new Set());
      setResExpandedGroups(new Set());
    } catch (e) {
      setResError(String(e));
    } finally {
      setResRefreshing(false);
    }
  }

  async function doResidueClean() {
    if (resPhase === "cleaning" || resChecked.size === 0) return;
    const ids = [...resChecked];
    setResPhase("cleaning");
    setResError("");
    setResClean(null);
    setResCleanElapsed(0);
    try {
      const r = await invoke<ResidueCleanReport>("clean_residue_items", { ids });
      setResClean(r);
      setResPhase("done");
      loadStats();
    } catch (e) {
      setResError(String(e));
      setResPhase("ready");
    }
  }

  /** 批量勾选/取消（传入 id 全部已选 → 全取消，否则全选） */
  function toggleResidueIds(ids: string[]) {
    if (ids.length === 0) return;
    setResChecked((cur) => {
      const all = ids.every((id) => cur.has(id));
      const s = new Set(cur);
      for (const id of ids) {
        if (all) s.delete(id);
        else s.add(id);
      }
      return s;
    });
  }

  function toggleResidueId(id: string) {
    setResChecked((cur) => {
      const s = new Set(cur);
      if (s.has(id)) s.delete(id);
      else s.add(id);
      return s;
    });
  }

  function toggleResidueExpand(key: string) {
    setResExpanded((cur) => {
      const s = new Set(cur);
      if (s.has(key)) s.delete(key);
      else s.add(key);
      return s;
    });
  }

  function toggleResidueGroupExpand(key: string) {
    setResExpandedGroups((cur) => {
      const s = new Set(cur);
      if (s.has(key)) s.delete(key);
      else s.add(key);
      return s;
    });
  }

  /** 可勾选 id → 展示/警告元数据（工具项 + 非 locked 的 AppData 目录） */
  const residuePickMeta = useMemo(() => {
    const m = new Map<string, ResiduePickMeta>();
    for (const it of toolScan?.items ?? []) {
      const id = toolItemKey(it);
      m.set(id, {
        id,
        label: it.displayPath,
        sizeBytes: it.sizeBytes,
        kind: it.group,
        risk: it.risk,
        empty: false,
      });
    }
    for (const d of appInv?.dirs ?? []) {
      if (d.category === "locked") continue;
      const id = appDirKey(d);
      const empty = d.rootState === "empty";
      m.set(id, {
        id,
        label: d.relPath,
        sizeBytes: d.sizeBytes,
        kind: "appdata",
        risk: d.category === "in_use" && !empty ? "inuse" : "",
        empty,
      });
    }
    return m;
  }, [toolScan, appInv]);

  const residueSelected = useMemo(() => {
    const arr: ResiduePickMeta[] = [];
    for (const id of resChecked) {
      const meta = residuePickMeta.get(id);
      if (meta) arr.push(meta);
    }
    return arr;
  }, [resChecked, residuePickMeta]);

  const residueSelectedSize = useMemo(
    () => residueSelected.reduce((s, m) => s + m.sizeBytes, 0),
    [residueSelected],
  );

  const residueWarnCounts = useMemo(() => {
    let data = 0;
    let skills = 0;
    let profile = 0;
    let inuse = 0;
    let cache = 0;
    let empty = 0;
    for (const m of residueSelected) {
      if (m.kind === "data" || m.risk === "history") data += 1;
      if (m.risk === "skills") skills += 1;
      if (m.risk === "profile") profile += 1;
      if (m.risk === "inuse") inuse += 1;
      if (m.kind === "cache") cache += 1;
      if (m.empty) empty += 1;
    }
    return { data, skills, profile, inuse, cache, empty };
  }, [residueSelected]);

  /** AppData 按软件分组（组内任一 locked 则整组 locked；否则任一 in_use 则 in_use；否则 residue） */
  const appDataGroups = useMemo(() => {
    const map = new Map<string, AppDataDirInfo[]>();
    for (const d of appInv?.dirs ?? []) {
      const key = d.softwareKey || d.software || d.name;
      const list = map.get(key);
      if (list) list.push(d);
      else map.set(key, [d]);
    }
    const groups: AppDataGroup[] = [];
    for (const [key, dirs] of map) {
      const sorted = [...dirs].sort((a, b) => b.sizeBytes - a.sizeBytes);
      const locked = sorted.some((d) => d.category === "locked");
      const category: AppDataGroup["category"] = locked
        ? "locked"
        : sorted.some((d) => d.category === "in_use")
          ? "in_use"
          : "residue";
      const lockedReason: AppDataGroup["lockedReason"] = locked
        ? sorted.find((d) => d.category === "locked" && d.lockedReason)?.lockedReason ?? "system"
        : "";
      groups.push({
        key,
        software: sorted[0].software || key,
        dirs: sorted,
        sizeBytes: sorted.reduce((s, d) => s + d.sizeBytes, 0),
        category,
        lockedReason,
      });
    }
    groups.sort((a, b) => b.sizeBytes - a.sizeBytes);
    return groups;
  }, [appInv]);

  const appFilterCounts = useMemo(() => {
    const counts = { all: 0, residue: 0, in_use: 0, locked: 0, empty: 0 };
    for (const g of appDataGroups) {
      counts.all += g.dirs.length;
      counts[g.category] += g.dirs.length;
      counts.empty += g.dirs.filter((d) => d.rootState === "empty").length;
    }
    return counts;
  }, [appDataGroups]);

  const appEmptyCount = useMemo(
    () => (EMPTY_ROOT_ENABLED ? (appInv?.dirs ?? []).filter((d) => d.rootState === "empty").length : 0),
    [appInv],
  );

  const adFilterChips = useMemo(() => {
    const chips: { key: "all" | "residue" | "in_use" | "locked" | "empty"; label: string }[] = [
      { key: "all", label: `全部 ${appFilterCounts.all}` },
      { key: "residue", label: `未找到安装记录 ${appFilterCounts.residue}` },
      { key: "in_use", label: `在用软件 ${appFilterCounts.in_use}` },
      { key: "locked", label: `系统 / 聊天红线 ${appFilterCounts.locked}` },
    ];
    if (EMPTY_ROOT_ENABLED) {
      chips.push({ key: "empty", label: `整根空壳 ${appFilterCounts.empty}` });
    }
    return chips;
  }, [appFilterCounts]);

  const visibleAppGroups = useMemo(() => {
    const q = adSearch.trim().toLowerCase();
    return appDataGroups.filter((g) => {
      if (adFilter === "empty") {
        if (!g.dirs.some((d) => d.rootState === "empty")) return false;
      } else if (adFilter !== "all" && g.category !== adFilter) {
        return false;
      }
      if (!q) return true;
      const hay = [g.software, ...g.dirs.flatMap((d) => [d.name, d.relPath, d.path])].join(" ").toLowerCase();
      return hay.includes(q);
    });
  }, [appDataGroups, adFilter, adSearch]);

  const visibleSelectableAppIds = useMemo(
    () =>
      visibleAppGroups.flatMap((g) =>
        g.dirs
          .filter((d) => d.category !== "locked" && (adFilter !== "empty" || d.rootState === "empty"))
          .map((d) => appDirKey(d)),
      ),
    [visibleAppGroups, adFilter],
  );

  const allVisibleAppSelected = useMemo(
    () => visibleSelectableAppIds.length > 0 && visibleSelectableAppIds.every((id) => resChecked.has(id)),
    [visibleSelectableAppIds, resChecked],
  );

  const items = scan?.items ?? [];

  async function load() {
    setPhase("loading");
    setError("");
    setReport(null);
    try {
      const s = await invoke<CleanupScan>("list_cleanup_items");
      setScan(s);
      setChecked(new Set(s.items.filter((i) => i.defaultChecked).map((i) => i.id)));
      setPhase("ready");
    } catch (e) {
      setError(String(e));
      setPhase("ready");
    }
  }

  useEffect(() => {
    load();
    loadStats();
  }, []);

  const selectedSize = useMemo(
    () => items.filter((i) => checked.has(i.id)).reduce((s, i) => s + i.size, 0),
    [items, checked],
  );
  const selectedItems = items.filter((i) => checked.has(i.id));
  const cautionSelected = selectedItems.filter((i) => i.safety === "caution");

  function toggle(id: string) {
    setChecked((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }

  /** 分组全选/全不选 */
  function setGroup(kind: string, on: boolean) {
    setChecked((prev) => {
      const next = new Set(prev);
      for (const i of items.filter((x) => x.kind === kind)) {
        if (on) next.add(i.id);
        else next.delete(i.id);
      }
      return next;
    });
  }

  async function doClean() {
    setPhase("cleaning");
    try {
      const r = await invoke<CleanupReport>("run_cleanup", { ids: [...checked] });
      setReport(r);
      setPhase("done");
      loadStats();
    } catch (e) {
      setError(String(e));
      setPhase("ready");
    }
  }

  async function doDeepAnalyze() {
    setDeepPhase("analyzing");
    setDeepError("");
    setDeepNotice("");
    setDeepCancelling(false);
    try {
      const r = await invoke<DeepAnalyzeReport>("run_deep_analyze");
      if (r.cancelled) {
        setDeepNotice("已中止本次只读分析，未对系统做任何更改。后台组件服务将在数秒内自行收尾。");
        setDeepPhase(analyzeReport ? "analyzed" : "idle");
        return;
      }
      setAnalyzeReport(r);
      setDeepPhase("analyzed");
    } catch (e) {
      setDeepError(String(e));
      setDeepPhase(analyzeReport ? "analyzed" : "idle");
    } finally {
      setDeepCancelling(false);
    }
  }

  async function doCancelDeepAnalyze() {
    if (deepCancelling) return;
    setDeepCancelling(true);
    try {
      const signalled = await invoke<boolean>("cancel_deep_analyze");
      if (!signalled) {
        setDeepCancelling(false);
      }
    } catch (e) {
      setDeepCancelling(false);
      setDeepError(String(e));
    }
  }

  async function doDeepClean() {
    setDeepPhase("running");
    setDeepError("");
    setDeepNotice("");
    try {
      const r = await invoke<DeepCleanReport>("run_deep_clean");
      setDeepReport(r);
      setDeepPhase("done");
      setShowDeepResult(true);
      loadStats();
    } catch (e) {
      setDeepError(String(e));
      setDeepPhase("idle");
    }
  }

  // DISM 体验批 #1：分析/清理进行中每秒 tick “已用时”（心跳）；进入即清零、离开即停表
  useEffect(() => {
    if (deepPhase !== "analyzing" && deepPhase !== "running") {
      setDeepElapsed(0);
      setDeepProgress(null);
      return;
    }
    setDeepElapsed(0);
    setDeepProgress(null);
    const expectedPhase = deepPhase === "analyzing" ? "analyze" : "clean";
    let cancelled = false;
    const t = setInterval(() => setDeepElapsed((s) => s + 1), 1000);
    const un = listen<DismProgress>("dism-progress", (e) => {
      if (!cancelled && e.payload.phase === expectedPhase) {
        setDeepProgress(e.payload.percent);
      }
    });
    return () => {
      cancelled = true;
      clearInterval(t);
      void un.then((f) => f());
    };
  }, [deepPhase]);

  useEffect(() => {
    if (deepPhase !== "intro" && deepPhase !== "confirm") {
      setDeepUpdatePending(false);
      return;
    }
    let cancelled = false;
    setDeepUpdatePending(false);
    void invoke<boolean>("check_update_pending")
      .then((pending) => {
        if (!cancelled) setDeepUpdatePending(pending);
      })
      .catch(() => {
        if (!cancelled) setDeepUpdatePending(false);
      });
    return () => {
      cancelled = true;
    };
  }, [deepPhase]);

  // 残留盘点：扫描/清理进行中每秒 tick “已用时”；进入即清零、离开即停表
  useEffect(() => {
    if (resPhase !== "scanning") {
      setResScanElapsed(0);
      return;
    }
    setResScanElapsed(0);
    const t = setInterval(() => setResScanElapsed((s) => s + 1), 1000);
    return () => clearInterval(t);
  }, [resPhase]);

  useEffect(() => {
    if (resPhase !== "cleaning") {
      setResCleanElapsed(0);
      return;
    }
    setResCleanElapsed(0);
    const t = setInterval(() => setResCleanElapsed((s) => s + 1), 1000);
    return () => clearInterval(t);
  }, [resPhase]);

  // conda 清理：进行中每秒 tick “已用时”
  useEffect(() => {
    if (condaPhase !== "cleaning") {
      setCondaCleanElapsed(0);
      return;
    }
    setCondaCleanElapsed(0);
    const t = setInterval(() => setCondaCleanElapsed((s) => s + 1), 1000);
    return () => clearInterval(t);
  }, [condaPhase]);

  return (
    <div className="flex h-full flex-col">
      <header className="flex items-start justify-between px-8 pt-6 pb-2">
        <div>
          <h1 className="text-xl font-semibold">一键清理</h1>
          <p className="mt-0.5 text-sm text-[var(--color-text-secondary)]">
            只清理经过验证安全的项目，每一项都告诉你“删了会怎样”
          </p>
        </div>
        {(phase === "ready" || phase === "confirm") && (
          <button
            onClick={load}
            title="重新检查各项当前大小"
            className="flex items-center gap-1.5 rounded-xl border border-[var(--color-line)] bg-[var(--color-surface)] px-3.5 py-2 text-xs font-medium text-[var(--color-text-secondary)] transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)]"
          >
            <RotateCcw size={14} />
            重新检查
          </button>
        )}
      </header>

      {phase === "loading" && (
        <div className="flex flex-1 flex-col items-center justify-center gap-4">
          <Loader2 size={36} className="animate-spin text-[var(--color-primary)]" />
          <div className="text-sm text-[var(--color-text-secondary)]">
            正在计算各项可释放空间…
          </div>
        </div>
      )}

      {phase === "cleaning" && (
        <div className="flex flex-1 flex-col items-center justify-center gap-4">
          <Loader2 size={36} className="animate-spin text-[var(--color-primary)]" />
          <div className="text-sm text-[var(--color-text-secondary)]">
            正在清理选中项目，请稍候…
          </div>
        </div>
      )}

      {phase === "done" && report && (
        <div className="flex flex-1 flex-col items-center gap-6 overflow-y-auto p-8">
          <motion.div
            initial={{ scale: 0.8, opacity: 0 }}
            animate={{ scale: 1, opacity: 1 }}
            className="flex h-20 w-20 items-center justify-center rounded-3xl bg-[var(--color-primary-soft)]"
          >
            <CheckCircle2 size={40} className="text-[var(--color-primary)]" />
          </motion.div>
          <div className="text-center">
            <div className="text-2xl font-bold">释放了 {formatBytes(Math.max(0, report.freeAfter - report.freeBefore))}</div>
            <div className="mt-1 text-sm text-[var(--color-text-secondary)]">
              C 盘剩余空间：{formatBytes(report.freeBefore)} →{" "}
              <span className="font-semibold text-[var(--color-primary-dark)]">
                {formatBytes(report.freeAfter)}
              </span>
            </div>
            {stats && stats.totalRuns > 1 && (
              <div className="mt-2 inline-flex items-center gap-1.5 rounded-full bg-warn-bg-strong px-3.5 py-1.5 text-xs text-warn-text-strong">
                <ShieldCheck size={13} />
                历史累计已释放 <b>{formatBytes(stats.totalFreed)}</b>（第 {stats.totalRuns} 次清理）
              </div>
            )}
          </div>
          <div className="w-full max-w-xl rounded-2xl bg-[var(--color-surface)] p-5 shadow-[var(--shadow-card)]">
            {report.results.map((r) => (
              <div
                key={r.id}
                className="flex items-center gap-3 border-b border-[var(--color-line)] py-2.5 text-sm last:border-0"
              >
                {r.error ? (
                  <XCircle size={16} className="shrink-0 text-[var(--color-caution)]" />
                ) : (
                  <CheckCircle2 size={16} className="shrink-0 text-[var(--color-safe)]" />
                )}
                <span className="flex-1">{r.name}</span>
                {r.skipped > 0 && (
                  <span className="text-xs text-[var(--color-text-secondary)]">
                    {r.skipped} 个使用中已跳过
                  </span>
                )}
                <span className="font-medium">{r.error ? r.error : `+${formatBytes(r.freed)}`}</span>
              </div>
            ))}
          </div>
          <button
            onClick={load}
            className="flex items-center gap-2 rounded-xl border border-[var(--color-line)] bg-[var(--color-surface)] px-5 py-2.5 text-sm font-medium transition-colors hover:border-[var(--color-primary)]"
          >
            <RotateCcw size={16} />
            重新检查
          </button>
        </div>
      )}

      {(phase === "ready" || phase === "confirm") && (
        <>
          <div className="flex-1 overflow-y-auto px-8 pb-4 pt-2">
            {error && (
              <div className="mb-4 rounded-xl bg-[var(--color-surface)] px-4 py-3 text-sm text-[var(--color-caution)] shadow-[var(--shadow-card)]">
                {error}
              </div>
            )}

            {/* 累计清理成就：本地统计，金色盾牌荣誉感 */}
            {stats && stats.totalRuns > 0 && (
              <div className="mb-5 flex items-center gap-3.5 rounded-2xl border border-warn-border bg-gradient-to-r from-warn-bg to-[var(--color-surface)] px-5 py-3.5 shadow-[var(--shadow-card)]">
                <span className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl bg-gradient-to-br from-warn-gradient to-warn-icon shadow-[0_2px_8px_var(--color-warn-glow)]">
                  <ShieldCheck size={21} className="text-white" />
                </span>
                <div className="min-w-0">
                  <div className="text-sm">
                    累计已为你释放{" "}
                    <span className="text-lg font-bold text-warn-text-strong">
                      {formatBytes(stats.totalFreed)}
                    </span>
                  </div>
                  <div className="text-xs text-[var(--color-text-secondary)]">
                    共清理 {stats.totalRuns} 次 · 每一项都是你亲手确认后才动的
                  </div>
                </div>
              </div>
            )}
            {items.length === 0 && !error && (
              <div className="flex flex-col items-center justify-center gap-3 py-16">
                <ShieldCheck size={36} className="text-[var(--color-primary)]" />
                <div className="text-base font-medium">很干净，没有需要清理的项目</div>
              </div>
            )}

            {(["junk", "cache", "data"] as const).map((kind) => {
              const group = items.filter((i) => i.kind === kind);
              if (group.length === 0) return null;
              const meta = KIND_META[kind];
              const allOn = group.every((i) => checked.has(i.id));
              return (
                <div key={kind} className="mb-6">
                  <div className="mb-2 flex items-center gap-2">
                    <span className="flex items-center gap-1.5 text-sm font-semibold">
                      {meta.icon}
                      {meta.title}
                    </span>
                    <span className="text-xs text-[var(--color-text-secondary)]">
                      {meta.subtitle(scan?.spaceTight ?? false)}
                    </span>
                    {/* 分组快捷全选/全不选 */}
                    <button
                      onClick={() => setGroup(kind, !allOn)}
                      className="ml-auto rounded-lg border border-[var(--color-line)] px-2.5 py-1 text-[11px] text-[var(--color-text-secondary)] transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)]"
                    >
                      {allOn ? "全部取消" : "全部选中"}
                    </button>
                  </div>
                  <div className="space-y-2.5">
                    {group.map((i) => (
                      <ItemCard key={i.id} item={i} checked={checked.has(i.id)} onToggle={toggle} />
                    ))}
                  </div>
                </div>
              );
            })}

            {/* 高级 · 系统深度清理 */}
            <div className="mb-6">
              <div className="mb-2 flex items-center gap-2">
                <span className="flex items-center gap-1.5 text-sm font-semibold">
                  <Wrench size={15} />
                  高级 · 系统深度清理
                </span>
                <span className="text-xs text-[var(--color-text-secondary)]">
                  收益大但有代价，看懂说明再用
                </span>
              </div>
              <div className="rounded-2xl bg-[var(--color-surface)] p-4 shadow-[var(--shadow-card)]">
                <div className="flex items-center gap-2">
                  <span className="text-sm font-semibold">清理 Windows 更新旧版本备份 (WinSxS)</span>
                  <span className="rounded-full bg-danger-bg px-2 py-0.5 text-[10px] font-medium text-danger-text">
                    需要管理员
                  </span>
                  <span className="rounded-full bg-[var(--color-bg)] px-2 py-0.5 text-[10px] text-[var(--color-text-secondary)]">
                    约 5~20 分钟
                  </span>
                </div>
                <div className="mt-1 text-xs leading-relaxed text-[var(--color-text-secondary)]">
                  系统每次更新都会保留旧组件用于回滚，日积月累可达数 GB～十几 GB。本操作调用微软官方
                  DISM 工具清理这些备份，与系统自带磁盘清理同源，不会损坏系统。
                </div>
                <div className="mt-0.5 text-xs leading-relaxed">
                  <span className="text-[var(--color-text-secondary)]">删了会怎样：</span>
                  ⚠ 清理后将无法卸载/回滚现有的 Windows 更新（系统运行正常则基本无影响）。
                </div>

                {/* 分析中（0.8.0 DISM 体验批 #1 已用时心跳 + #2 诚实文案 + #3 卡住软阈值 + 只读分析中止） */}
                {deepPhase === "analyzing" && (
                  <>
                    <div className="mt-3 rounded-xl bg-[var(--color-bg)] px-3.5 py-2.5 text-xs leading-relaxed text-[var(--color-text-secondary)]">
                      <div className="flex items-start gap-2">
                        <Loader2 size={14} className="mt-0.5 shrink-0 animate-spin text-[var(--color-primary)]" />
                        <span className="min-w-0 flex-1">
                          正在分析中（只读，不做任何更改）……通常几分钟，系统更新积压多时会更久。
                          <b className="text-[var(--color-text-main)]">
                            已用时 {fmtElapsed(deepElapsed)}
                            {deepProgress !== null ? ` · 进度 ${deepProgress.toFixed(1)}%` : ""}
                          </b>
                          。黑色终端窗口会自己关闭，请不要手动关它。
                        </span>
                        <button
                          onClick={doCancelDeepAnalyze}
                          disabled={deepCancelling}
                          className="shrink-0 rounded-lg border border-[var(--color-line)] bg-[var(--color-surface)] px-2.5 py-1 text-[11px] font-medium text-[var(--color-text-secondary)] transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)] disabled:opacity-50"
                        >
                          {deepCancelling ? "正在中止…" : "中止分析"}
                        </button>
                      </div>
                      {deepProgress !== null && (
                        <div className="mt-2 h-1.5 overflow-hidden rounded-full bg-[var(--color-line)]">
                          <div
                            className="h-full rounded-full bg-[var(--color-primary)] transition-[width] duration-300"
                            style={{ width: `${Math.min(100, Math.max(0, deepProgress))}%` }}
                          />
                        </div>
                      )}
                    </div>
                    {deepElapsed >= DEEP_ANALYZE_STUCK_SEC && (
                      <div className="mt-2 flex flex-wrap items-center justify-between gap-2 rounded-xl bg-warn-bg-strong px-3.5 py-2.5 text-xs leading-relaxed text-warn-text">
                        <span className="min-w-0 flex-1">
                          ⏳ 已运行 {fmtElapsed(deepElapsed)}，比通常久。DISM 多半在啃大量旧组件、或撞上系统更新收尾——
                          <b>它没有死，你可以继续等</b>；分析是只读的，如不想再等，也可点右侧按钮安全中止，稍后重启一次让更新装完再试。
                        </span>
                        <button
                          onClick={doCancelDeepAnalyze}
                          disabled={deepCancelling}
                          className="shrink-0 rounded-lg border border-warn-border bg-[var(--color-surface)] px-3 py-1 text-[11px] font-medium text-warn-text-strong transition-colors hover:bg-warn-bg disabled:opacity-50"
                        >
                          {deepCancelling ? "正在中止…" : "中止分析"}
                        </button>
                      </div>
                    )}
                  </>
                )}

                {(deepPhase === "analyzed" || deepPhase === "confirm") && analyzeReport && (
                  <div className="mt-3 flex gap-3">
                    {/* 左：微软原始报告（专业信息保留） */}
                    <div className="min-w-0 flex-1 rounded-xl bg-[var(--color-bg)] p-3.5">
                      <div className="mb-1.5 text-xs font-medium">📊 微软 DISM 原始报告</div>
                      <div className="select-text space-y-0.5 text-[11px] leading-relaxed text-[var(--color-text-secondary)]">
                        {analyzeReport.lines.map((l, idx) => (
                          <div key={idx}>{l}</div>
                        ))}
                      </div>
                    </div>
                    {/* 右：人话重点标注（大字） */}
                    <div className="flex w-56 shrink-0 flex-col items-center justify-center gap-3 rounded-xl bg-[var(--color-primary-soft)] p-4 text-center">
                      {analyzeReport.backupGb !== null ? (
                        <div>
                          <div className="text-xs text-[var(--color-text-secondary)]">预计可释放</div>
                          <div className="mt-0.5 text-2xl font-bold text-[var(--color-primary-dark)]">
                            约 {(analyzeReport.backupGb * 0.5).toFixed(1)}~
                            {(analyzeReport.backupGb * 0.7).toFixed(1)} GB
                          </div>
                        </div>
                      ) : (
                        <div className="text-sm text-[var(--color-text-secondary)]">
                          未能识别可释放量，请看左侧报告
                        </div>
                      )}
                      {analyzeReport.recommended === true && (
                        <div className="rounded-full bg-[var(--color-safe)] px-4 py-1.5 text-sm font-semibold text-white">
                          微软推荐清理 ✓
                        </div>
                      )}
                      {analyzeReport.recommended === false && (
                        <div className="rounded-full bg-[var(--color-keep)] px-4 py-1.5 text-sm font-semibold text-white">
                          暂不必清理
                        </div>
                      )}
                      <button
                        onClick={() => setDeepPhase("confirm")}
                        className="w-full rounded-xl bg-[var(--color-primary)] py-2.5 text-sm font-semibold text-white transition-colors hover:bg-[var(--color-primary-dark)]"
                      >
                        确认清理…
                      </button>
                    </div>
                  </div>
                )}

                {deepPhase === "running" && (
                  <>
                    <div className="mt-3 rounded-xl bg-[var(--color-bg)] px-3.5 py-2.5 text-xs leading-relaxed text-[var(--color-text-secondary)]">
                      <div className="flex items-start gap-2">
                        <Loader2 size={14} className="mt-0.5 shrink-0 animate-spin text-[var(--color-primary)]" />
                        <span className="min-w-0 flex-1">
                          正在清理系统组件……通常 5~20 分钟，视积压量可能更久。
                          <b className="text-[var(--color-text-main)]">
                            已用时 {fmtElapsed(deepElapsed)}
                            {deepProgress !== null ? ` · 进度 ${deepProgress.toFixed(1)}%` : ""}
                          </b>
                          。进度窗口会自己关闭，请不要手动关它，也请勿关机。
                        </span>
                      </div>
                      {deepProgress !== null && (
                        <div className="mt-2 h-1.5 overflow-hidden rounded-full bg-[var(--color-line)]">
                          <div
                            className="h-full rounded-full bg-[var(--color-primary)] transition-[width] duration-300"
                            style={{ width: `${Math.min(100, Math.max(0, deepProgress))}%` }}
                          />
                        </div>
                      )}
                    </div>
                    {deepElapsed >= DEEP_CLEAN_STUCK_SEC && (
                      <div className="mt-2 rounded-xl bg-warn-bg-strong px-3.5 py-2.5 text-xs leading-relaxed text-warn-text">
                        ⏳ 已运行 {fmtElapsed(deepElapsed)}，比通常久。清理大量旧组件确实可能很慢——
                        <b>请勿关机、别关进度窗，耐心等它自己跑完</b>（清理途中强行断电/关窗有损坏组件存储的风险）。若超过 1 小时仍完全无进展，请把情况反馈给作者，别强行中断。
                      </div>
                    )}
                  </>
                )}
                {deepPhase === "done" && deepReport && (
                  <div className="mt-3 rounded-xl bg-[var(--color-primary-soft)] px-3.5 py-2.5 text-xs">
                    ✅ 深度清理完成，释放{" "}
                    <b>{formatBytes(deepReport.freed)}</b>（C 盘剩余{" "}
                    {formatBytes(deepReport.freeBefore)} → {formatBytes(deepReport.freeAfter)}）
                  </div>
                )}
                {deepNotice && (
                  <div className="mt-3 rounded-xl bg-[var(--color-bg)] px-3.5 py-2.5 text-xs text-[var(--color-text-secondary)]">
                    {deepNotice}
                  </div>
                )}
                {deepError && (
                  <div className="mt-3 rounded-xl bg-warn-bg-strong px-3.5 py-2.5 text-xs text-warn-text">
                    {deepError}
                  </div>
                )}

                {(deepPhase === "idle" || deepPhase === "analyzed") && (
                  <button
                    onClick={() => setDeepPhase("intro")}
                    className="mt-3 rounded-xl border border-[var(--color-line)] px-4 py-2 text-xs font-medium transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)]"
                  >
                    {deepPhase === "analyzed" ? "重新分析" : "分析（只读）"}
                  </button>
                )}
              </div>
            </div>

            {/* 高级 · 系统临时文件 + 更新缓存（单步提权） */}
            <div className="mb-6">
              <div className="mb-2 flex items-center gap-2">
                <span className="flex items-center gap-1.5 text-sm font-semibold">
                  <Wrench size={15} />
                  高级 · 系统临时文件 + 更新缓存
                </span>
                <span className="text-xs text-[var(--color-text-secondary)]">
                  普通清理够不到的系统级垃圾
                </span>
              </div>
              <div className="rounded-2xl bg-[var(--color-surface)] p-4 shadow-[var(--shadow-card)]">
                <div className="flex items-center gap-2">
                  <span className="text-sm font-semibold">清理 Windows 系统临时文件 + 更新下载缓存</span>
                  <span className="rounded-full bg-danger-bg px-2 py-0.5 text-[10px] font-medium text-danger-text">
                    需要管理员
                  </span>
                </div>
                <div className="mt-1 text-xs leading-relaxed text-[var(--color-text-secondary)]">
                  清理 <code>C:\Windows\Temp</code>（系统临时文件，受权限保护、普通清理够不到）和 Windows
                  更新下载缓存（<code>SoftwareDistribution\Download</code>，装完更新残留的安装包）。
                </div>
                <div className="mt-0.5 text-xs leading-relaxed">
                  <span className="text-[var(--color-text-secondary)]">删了会怎样：</span>
                  没有影响，都会按需自动重建；正在使用的文件自动跳过。若检测到有挂起的 Windows
                  更新，会自动只清临时文件、跳过更新缓存，避免打断更新。
                </div>

                {/* 分析中（只读，需一次授权量出系统 Temp 大小） */}
                {sysPhase === "analyzing" && (
                  <div className="mt-3 flex items-center gap-2 rounded-xl bg-[var(--color-bg)] px-3.5 py-2.5 text-xs text-[var(--color-text-secondary)]">
                    <Loader2 size={14} className="animate-spin text-[var(--color-primary)]" />
                    正在分析中（只读，不删任何东西）……需要一次管理员授权来量出系统临时目录大小。
                  </div>
                )}

                {/* 分析结果：左明细 + 右绿色底「预计可释放」大字 + 清理按钮（与系统深度清理同款） */}
                {sysPhase === "analyzed" && sysAnalyze && (
                  <div className="mt-3 flex gap-3">
                    {/* 左：各项当前大小明细（数字加粗更黑，一眼看清） */}
                    <div className="min-w-0 flex-1 rounded-xl bg-[var(--color-bg)] p-3.5">
                      <div className="mb-2 text-xs font-medium">📊 各项当前大小</div>
                      <div className="space-y-1.5 text-xs text-[var(--color-text-secondary)]">
                        <div className="flex items-center justify-between gap-2">
                          <span>系统临时文件（Windows\Temp）</span>
                          <b className="shrink-0 text-sm text-[var(--color-text-main)]">
                            {formatBytes(sysAnalyze.tempBytes)}
                          </b>
                        </div>
                        <div className="flex items-center justify-between gap-2">
                          <span>更新下载缓存（SoftwareDistribution\Download）</span>
                          <b className="shrink-0 text-sm text-[var(--color-text-main)]">
                            {formatBytes(sysAnalyze.updateCacheBytes)}
                          </b>
                        </div>
                        {sysAnalyze.updatePending && (
                          <div className="text-[var(--color-keep)]">· 检测到挂起更新，清理时将跳过更新缓存</div>
                        )}
                      </div>
                    </div>
                    {/* 右：绿色底预计释放 + 清理按钮 */}
                    <div className="flex w-56 shrink-0 flex-col items-center justify-center gap-3 rounded-xl bg-[var(--color-primary-soft)] p-4 text-center">
                      <div>
                        <div className="text-xs text-[var(--color-text-secondary)]">预计可释放</div>
                        <div className="mt-0.5 text-2xl font-bold text-[var(--color-primary-dark)]">
                          {formatBytes(
                            sysAnalyze.tempBytes +
                              (sysAnalyze.updatePending ? 0 : sysAnalyze.updateCacheBytes)
                          )}
                        </div>
                      </div>
                      {sysAnalyze.tempBytes +
                        (sysAnalyze.updatePending ? 0 : sysAnalyze.updateCacheBytes) <
                      50 * 1024 * 1024 ? (
                        <div className="text-xs text-[var(--color-text-secondary)]">
                          目前不多，可以先不清、等攒多了再来
                        </div>
                      ) : null}
                      <button
                        onClick={() => setSysPhase("confirm")}
                        className="w-full rounded-xl bg-[var(--color-primary)] py-2.5 text-sm font-semibold text-white transition-colors hover:bg-[var(--color-primary-dark)]"
                      >
                        确认清理…
                      </button>
                    </div>
                  </div>
                )}

                {sysPhase === "running" && (
                  <div className="mt-3 flex items-center gap-2 rounded-xl bg-[var(--color-bg)] px-3.5 py-2.5 text-xs text-[var(--color-text-secondary)]">
                    <Loader2 size={14} className="animate-spin text-[var(--color-primary)]" />
                    正在清理系统临时文件与更新缓存……授权后稍等片刻，进度窗口会自己关闭，请不要手动关它。
                  </div>
                )}
                {sysPhase === "done" && sysReport && (
                  <div className="mt-3 rounded-xl bg-[var(--color-primary-soft)] px-3.5 py-2.5 text-xs">
                    ✅ 系统清理完成，释放 <b>{formatBytes(sysReport.freed)}</b>（C 盘剩余{" "}
                    {formatBytes(sysReport.freeBefore)} → {formatBytes(sysReport.freeAfter)}）
                    {sysReport.updateCacheSkipped && (
                      <span className="mt-1 block text-[var(--color-text-secondary)]">
                        注：检测到有挂起的 Windows 更新，已跳过更新缓存、只清了临时文件。
                      </span>
                    )}
                  </div>
                )}
                {sysError && (
                  <div className="mt-3 rounded-xl bg-warn-bg-strong px-3.5 py-2.5 text-xs text-warn-text">
                    {sysError}
                  </div>
                )}

                {(sysPhase === "idle" || sysPhase === "analyzed" || sysPhase === "done") && (
                  <button
                    onClick={() => setSysPhase("intro")}
                    className="mt-3 rounded-xl border border-[var(--color-line)] px-4 py-2 text-xs font-medium transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)]"
                  >
                    {sysPhase === "idle" ? "分析（只读，需管理员）" : "重新分析"}
                  </button>
                )}
              </div>
            </div>

            {/* 高级 · conda 环境总览——卡片只做入口，环境列表 / 包缓存清理都在独立弹窗里 */}
            <div className="mb-6">
              <div className="mb-2 flex items-center gap-2">
                <span className="flex items-center gap-1.5 text-sm font-semibold">
                  <Terminal size={15} />
                  高级 · conda 环境总览
                </span>
                <span className="text-xs text-[var(--color-text-secondary)]">
                  看清本机的 conda 环境和包缓存；清理只走官方命令
                </span>
              </div>
              <div className="rounded-2xl bg-[var(--color-surface)] p-4 shadow-[var(--shadow-card)]">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-sm font-semibold">
                    查看本机 conda 环境与包缓存（miniconda / anaconda）
                  </span>
                  <span className="rounded-full bg-[var(--color-good-bg)] px-2 py-0.5 text-[11px] font-semibold text-[var(--color-good-text)]">
                    无需管理员
                  </span>
                  <span className="rounded-full bg-[var(--color-tag-bg)] px-2 py-0.5 text-[11px] font-semibold text-[var(--color-tag-text)]">
                    只看不删
                  </span>
                </div>
                <div className="mt-1.5 text-xs leading-relaxed text-[var(--color-text-secondary)]">
                  不用打开庞大的 Anaconda Navigator：一页看清 conda 装在哪、有哪些 Python
                  环境，以及每个环境的大小、Python 版本、包数量和最近改动时间，方便你判断哪些还用得上。
                  <code className="mx-0.5 rounded bg-[var(--color-bg)] px-1 py-px font-mono text-[11.5px]">pkgs</code>
                  包缓存与环境硬链接共享、不能手删，清理只交给 conda 官方命令。
                </div>
                <div className="mt-0.5 text-xs leading-relaxed">
                  <span className="text-[var(--color-text-secondary)]">查看会怎样：</span>
                  全程只读，不改任何东西。清理只清未使用的压缩包 / 包缓存，不碰在用环境；以后装包时会按需重新下载。
                </div>

                {condaScanning ? (
                  <div className="mt-3 flex items-center gap-2 rounded-xl bg-[var(--color-bg)] px-3.5 py-2.5 text-xs text-[var(--color-text-secondary)]">
                    <Loader2 size={14} className="animate-spin text-[var(--color-primary)]" />
                    正在检查 conda 环境与 pkgs 缓存（只读，不删任何东西）……
                  </div>
                ) : condaNoConda && !condaScan ? (
                  <div className="mt-3 rounded-xl border border-[var(--color-warn-border)] bg-[var(--color-warn-bg)] px-3.5 py-2.5 text-xs leading-relaxed text-[var(--color-warn-text)]">
                    <b>未检测到 conda</b>：在常见位置（用户目录与 ProgramData 下的 miniconda3、anaconda3）都没找到
                    conda.exe。
                    <div className="mt-1 text-[11.5px] text-[var(--color-text-secondary)]">
                      如果装过 Anaconda / Miniconda 但装在别处，可以先手动打开终端确认 conda
                      的位置；本功能只认这几个默认位置。
                    </div>
                  </div>
                ) : condaScan ? (
                  <div className="mt-3 rounded-xl bg-[var(--color-bg)] px-3.5 py-2.5 text-xs leading-relaxed text-[var(--color-text-secondary)]">
                    最近一次扫描：<b className="text-[var(--color-text-main)]">{condaScan.envs.length} 个环境</b> ·
                    环境本体合计{" "}
                    <b className="text-[var(--color-text-main)]">{formatBytes(condaScan.envsTotalBytes)}</b>
                    {condaScan.pkgs && (
                      <>
                        {" "}
                        · 包缓存{" "}
                        <b className="text-[var(--color-text-main)]">{formatBytes(condaScan.pkgs.sizeBytes)}</b>
                      </>
                    )}
                  </div>
                ) : null}
                {condaError && !condaOpen && (
                  <div className="mt-3 rounded-xl bg-[var(--color-warn-bg-strong)] px-3.5 py-2.5 text-xs text-[var(--color-warn-text)]">
                    {condaError}
                  </div>
                )}

                {condaScanning ? null : condaNoConda && !condaScan ? (
                  <button
                    onClick={() => void startCondaScan()}
                    disabled={condaBusy}
                    className="mt-3 rounded-xl border border-[var(--color-line)] px-4 py-2 text-xs font-medium transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)] disabled:opacity-50"
                  >
                    重新检查
                  </button>
                ) : condaScan ? (
                  <button
                    onClick={openCondaModal}
                    disabled={condaBusy}
                    className="mt-3 rounded-xl border border-[var(--color-line)] px-4 py-2 text-xs font-medium transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)] disabled:opacity-50"
                  >
                    打开环境总览（查看 / 清理包缓存）
                  </button>
                ) : (
                  <button
                    onClick={() => void startCondaScan()}
                    disabled={condaBusy}
                    className="mt-3 rounded-xl border border-[var(--color-line)] px-4 py-2 text-xs font-medium transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)] disabled:opacity-50"
                  >
                    开始扫描（只读）
                  </button>
                )}
              </div>
            </div>

            {/* 高级 · 软件残留与数据盘点——卡片只做入口，双 Tab 盘点列表在独立弹窗里 */}
            <div className="mb-6">
              <div className="mb-2 flex items-center gap-2">
                <span className="flex items-center gap-1.5 text-sm font-semibold">
                  <Layers size={15} />
                  高级 · 软件残留与数据盘点
                </span>
                <span className="text-xs text-[var(--color-text-secondary)]">
                  不判断已卸载，只列事实，由你勾选清理
                </span>
              </div>
              <div className="rounded-2xl bg-[var(--color-surface)] p-4 shadow-[var(--shadow-card)]">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-sm font-semibold">
                    盘点工具残留缓存与 AppData 里的软件目录
                  </span>
                  <span className="rounded-full bg-[var(--color-good-bg)] px-2 py-0.5 text-[11px] font-semibold text-[var(--color-good-text)]">
                    无需管理员
                  </span>
                  <span className="rounded-full bg-[var(--color-tag-bg)] px-2 py-0.5 text-[11px] font-semibold text-[var(--color-tag-text)]">
                    只列事实
                  </span>
                  <span className="rounded-full bg-[var(--color-tag-bg)] px-2 py-0.5 text-[11px] font-semibold text-[var(--color-tag-text)]">
                    默认全不勾
                  </span>
                </div>
                <div className="mt-1.5 text-xs leading-relaxed text-[var(--color-text-secondary)]">
                  把已知工具留下的缓存 / 任务数据（opencode、codex、puppeteer…）和 AppData
                  里全部软件目录一次列出来：
                  <b className="text-[var(--color-text-main)]">大小、最近写入、归属</b>
                  都写清楚——不替你判断“已卸载”，也不自动删，由你看完再勾。
                </div>
                <div className="mt-0.5 text-xs leading-relaxed">
                  <span className="text-[var(--color-text-secondary)]">删了会怎样：</span>⚠
                  删除不可恢复：缓存删了会按需重新下载，但
                  <b className="text-[var(--color-text-main)]">历史会话 / 任务 / 自写技能删了就没了</b>
                  。拿不准就先点开目录看看，或者干脆别勾。
                </div>

                {resError && !resOpen && (
                  <div className="mt-3 rounded-xl bg-[var(--color-warn-bg-strong)] px-3.5 py-2.5 text-xs text-[var(--color-warn-text)]">
                    {resError}
                  </div>
                )}

                {toolScan && appInv ? (
                  <>
                    <div className="mt-3 rounded-xl bg-[var(--color-bg)] px-3.5 py-2.5 text-xs leading-relaxed text-[var(--color-text-secondary)]">
                      最近一次扫描：工具残留{" "}
                      <b className="text-[var(--color-text-main)]">
                        {toolScan.totalCount} 项 · {formatBytes(toolScan.totalSize)}
                      </b>
                      ；AppData{" "}
                      <b className="text-[var(--color-text-main)]">
                        {appInv.totalCount} 个目录 · {formatBytes(appInv.totalSize)}
                      </b>
                      {appEmptyCount > 0
                        ? `（含整根空壳 ${appEmptyCount} 个，按软件分组全部列出）`
                        : "（按软件分组全部列出）"}
                    </div>
                    <button
                      onClick={openResidueModal}
                      disabled={resPhase === "scanning" || resPhase === "cleaning" || resRefreshing}
                      className="mt-3 rounded-xl border border-[var(--color-line)] px-4 py-2 text-xs font-medium transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)] disabled:opacity-50"
                    >
                      {resRefreshing ? "正在刷新…" : "打开盘点列表（查看 / 清理）"}
                    </button>
                  </>
                ) : (
                  <button
                    onClick={() => void startResidueScan()}
                    disabled={resPhase === "scanning" || resRefreshing}
                    className="mt-3 rounded-xl border border-[var(--color-line)] px-4 py-2 text-xs font-medium transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)] disabled:opacity-50"
                  >
                    开始扫描（只读）
                  </button>
                )}
              </div>
            </div>

            {/* 高级 · PowerPoint 自动保存残留——卡片只做入口，按天列表/选择放在独立弹窗里 */}
            <div className="mb-6">
              <div className="mb-2 flex items-center gap-2">
                <span className="flex items-center gap-1.5 text-sm font-semibold">
                  <Box size={15} />
                  高级 · PowerPoint 自动保存残留
                </span>
                <span className="text-xs text-[var(--color-text-secondary)]">
                  按天查看自动恢复副本，先导出看看再决定清不清
                </span>
              </div>
              <div className="rounded-2xl bg-[var(--color-surface)] p-4 shadow-[var(--shadow-card)]">
                <div className="text-xs leading-relaxed text-[var(--color-text-secondary)]">
                  PowerPoint 自动保存 / 崩溃恢复会在 <code>%APPDATA%\Microsoft\PowerPoint</code> 留下完整副本（.tmp，本质就是
                  pptx）。先只读扫描，再在弹窗里
                  <b className="text-[var(--color-text-main)]">按天查看和勾选</b>（创建时间越久越靠前），可以先
                  <b className="text-[var(--color-text-main)]">导出成 .pptx</b> 打开看看，再决定要不要清理。
                </div>
                <div className="mt-0.5 text-xs leading-relaxed">
                  <span className="text-[var(--color-text-secondary)]">删了会怎样：</span>
                  ⚠ 删了不影响已经保存的演示文稿；但如果你曾遇到崩溃、想从副本里找回没另存的内容，删了就找不回来了。
                  <b>近期还在编辑 / 使用的不建议删除</b>——建议先导出确认，再回来清理。
                </div>

                {pptScan && (
                  <div className="mt-3 rounded-xl bg-[var(--color-bg)] px-3.5 py-2.5 text-xs leading-relaxed text-[var(--color-text-secondary)]">
                    {pptScan.files.length > 0 ? (
                      <>
                        最近一次扫描：<b className="text-[var(--color-text-main)]">{pptDays.length}</b> 天 ·{" "}
                        <b className="text-[var(--color-text-main)]">{pptScan.totalCount}</b> 个副本 · 合计{" "}
                        <b className="text-[var(--color-text-main)]">{formatBytes(pptScan.totalSize)}</b>
                      </>
                    ) : (
                      "没有发现 PowerPoint 自动保存残留，很干净。"
                    )}
                  </div>
                )}
                {pptMsg && (
                  <div className="mt-3 rounded-xl bg-[var(--color-primary-soft)] px-3.5 py-2.5 text-xs leading-relaxed">
                    {pptMsg}
                  </div>
                )}
                {pptError && !pptOpen && (
                  <div className="mt-3 rounded-xl bg-warn-bg-strong px-3.5 py-2.5 text-xs text-warn-text">
                    {pptError}
                  </div>
                )}

                <button
                  onClick={() => (pptScan && pptScan.files.length > 0 ? openPptList() : void startPptScan())}
                  disabled={pptBusy}
                  className="mt-3 rounded-xl border border-[var(--color-line)] px-4 py-2 text-xs font-medium transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)] disabled:opacity-50"
                >
                  {pptPhase === "scanning"
                    ? "扫描中…"
                    : pptScan && pptScan.files.length > 0
                      ? "打开残留列表（按天查看 / 导出 / 清理）"
                      : pptScan
                        ? "重新扫描（只读）"
                        : "开始扫描（只读）"}
                </button>
              </div>
            </div>

            {/* 高级 · 残留检查（已卸载软件遗留目录）——事故下架：ORPHAN_FEATURE_ENABLED=false 时隐藏 */}
            <div className="mb-6" style={{ display: ORPHAN_FEATURE_ENABLED ? undefined : "none" }}>
              <div className="mb-2 flex items-center gap-2">
                <span className="flex items-center gap-1.5 text-sm font-semibold">
                  <Box size={15} />
                  高级 · 残留检查
                </span>
                <span className="text-xs text-[var(--color-text-secondary)]">
                  找出已卸载软件留在电脑上的文件夹
                </span>
              </div>
              <div className="rounded-2xl bg-[var(--color-surface)] p-4 shadow-[var(--shadow-card)]">
                <div className="text-xs leading-relaxed text-[var(--color-text-secondary)]">
                  有些软件卸载后，会在 AppData/ProgramData 里留下文件夹没删干净，日积月累占空间。这里帮你比对"已安装软件清单"，**只列出确认是已卸载软件遗留的文件夹**——拿不准归属的一律不列，避免误伤在用的软件。
                </div>

                {/* 扫描中 */}
                {orphan?.phase === "loading" && (
                  <div className="mt-3 flex items-center gap-2 rounded-xl bg-[var(--color-bg)] px-3.5 py-2.5 text-xs text-[var(--color-text-secondary)]">
                    <Loader2 size={14} className="animate-spin text-[var(--color-primary)]" />
                    正在比对已装软件与 AppData 目录…
                  </div>
                )}

                {/* 扫描结果：内联展示可勾选清单（与其他高级功能一致，不再用弹窗） */}
                {(orphan?.phase === "ready" || orphan?.phase === "confirm") && orphan.report && (
                  <div className="mt-3">
                    {orphan.report.confirmed.length === 0 ? (
                      <div className="rounded-xl bg-[var(--color-bg)] px-3.5 py-6 text-center text-sm text-[var(--color-text-secondary)]">
                        没有发现已卸载软件的遗留文件夹，很干净 👍
                      </div>
                    ) : (
                      <>
                        <div className="mb-2 text-xs leading-relaxed text-[var(--color-text-secondary)]">
                          这些文件夹的主人已被卸载、文件夹还留着。勾选后可清理；删前可先「打开位置」看看有没有想留的。
                        </div>
                        <ul className="space-y-1.5">
                          {orphan.report.confirmed.map((o) => {
                            const on = orphan.checked.has(o.path);
                            return (
                              <li key={o.path}>
                                <label className="flex cursor-pointer items-start gap-2.5 rounded-xl bg-[var(--color-bg)] px-3.5 py-2.5">
                                  <input
                                    type="checkbox"
                                    checked={on}
                                    onChange={() =>
                                      setOrphan((cur) => {
                                        if (!cur) return cur;
                                        const s = new Set(cur.checked);
                                        on ? s.delete(o.path) : s.add(o.path);
                                        return { ...cur, checked: s, phase: "ready" };
                                      })
                                    }
                                    className="mt-0.5"
                                  />
                                  <span className="min-w-0 flex-1">
                                    <span className="text-[13px] font-medium text-[var(--color-text-main)]">
                                      {o.appName}（已卸载）· {formatBytes(o.size)}
                                    </span>
                                    <span className="block break-all text-xs text-[var(--color-text-secondary)]">{o.path}</span>
                                    {o.note && (
                                      <span className="mt-1.5 flex items-start gap-1.5 rounded-lg bg-warn-bg px-2.5 py-1.5 text-xs leading-relaxed text-warn-text">
                                        <AlertTriangle size={13} className="mt-0.5 shrink-0" />
                                        {o.note}
                                      </span>
                                    )}
                                  </span>
                                  <button
                                    onClick={(ev) => {
                                      ev.preventDefault();
                                      openInExplorer(o.path, true);
                                    }}
                                    className="shrink-0 rounded-lg border border-[var(--color-line)] px-2 py-1 text-xs text-[var(--color-text-secondary)] hover:bg-[var(--color-surface)]"
                                  >
                                    打开位置
                                  </button>
                                </label>
                              </li>
                            );
                          })}
                        </ul>
                        {orphan.phase === "confirm" && (
                          <div className="mt-3 rounded-xl bg-danger-bg-soft px-4 py-3 text-sm leading-relaxed text-danger-text">
                            将永久删除勾选的 {orphan.checked.size} 个文件夹（不进回收站）。确定里面没有要留的东西了吗？
                          </div>
                        )}
                      </>
                    )}
                  </div>
                )}

                {orphanMsg && (
                  <div className="mt-3 rounded-xl bg-[var(--color-primary-soft)] px-3.5 py-2.5 text-xs">{orphanMsg}</div>
                )}

                {/* 操作按钮：检查/重新检查 + 清理所选 + 确认删除 */}
                <div className="mt-3 flex flex-wrap gap-2">
                  {(!orphan || orphan.phase === "ready") && (
                    <button
                      onClick={startOrphanScan}
                      disabled={cleaningOrphan}
                      className="flex items-center gap-1.5 rounded-xl border border-[var(--color-line)] px-4 py-2 text-xs font-medium transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)] disabled:opacity-50"
                    >
                      <Box size={13} />
                      {orphan?.report ? "重新检查" : "开始检查（只读）"}
                    </button>
                  )}
                  {orphan?.phase === "ready" && orphan.report && orphan.report.confirmed.length > 0 && (
                    <button
                      disabled={orphan.checked.size === 0}
                      onClick={() => setOrphan({ ...orphan, phase: "confirm" })}
                      className="rounded-xl bg-[var(--color-primary)] px-4 py-2 text-xs font-semibold text-white transition-colors hover:bg-[var(--color-primary-dark)] disabled:opacity-50"
                    >
                      清理所选（{orphan.checked.size}）
                    </button>
                  )}
                  {orphan?.phase === "confirm" && (
                    <>
                      <button
                        disabled={cleaningOrphan}
                        onClick={() => setOrphan({ ...orphan, phase: "ready" })}
                        className="rounded-xl border border-[var(--color-line)] px-4 py-2 text-xs font-medium transition-colors hover:bg-[var(--color-bg)] disabled:opacity-50"
                      >
                        再想想
                      </button>
                      <button
                        disabled={cleaningOrphan || orphan.checked.size === 0}
                        onClick={doCleanOrphans}
                        className="rounded-xl bg-danger px-4 py-2 text-xs font-semibold text-white transition-colors hover:bg-danger-dark disabled:opacity-50"
                      >
                        {cleaningOrphan ? "清理中…" : "确认删除"}
                      </button>
                    </>
                  )}
                </div>
              </div>
            </div>
          </div>

          {/* 底部操作条 */}
          {items.length > 0 && (
            <div className="border-t border-[var(--color-line)] bg-[var(--color-surface)] px-8 py-4">
              <div className="flex items-center justify-between">
                <div className="text-sm text-[var(--color-text-secondary)]">
                  已选 {selectedItems.length} 项 · 预计可释放{" "}
                  <span className="text-lg font-bold text-[var(--color-primary-dark)]">
                    {formatBytes(selectedSize)}
                  </span>
                </div>
                <button
                  disabled={selectedItems.length === 0}
                  onClick={() => setPhase("confirm")}
                  className="flex items-center gap-2 rounded-xl bg-[var(--color-primary)] px-6 py-2.5 text-sm font-medium text-white transition-colors hover:bg-[var(--color-primary-dark)] disabled:opacity-40"
                >
                  <Sparkles size={17} />
                  清理选中项
                </button>
              </div>
            </div>
          )}

          {/* 常规清理确认弹窗 */}
          <AnimatePresence>
            {phase === "confirm" && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-30 flex items-center justify-center bg-black/30 p-6"
                onClick={() => setPhase("ready")}
              >
                <motion.div
                  initial={{ scale: 0.94, y: 10 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="w-full max-w-lg rounded-2xl bg-[var(--color-surface)] p-6 shadow-[var(--shadow-card-hover)]"
                  onClick={(e) => e.stopPropagation()}
                >
                  <div className="text-base font-semibold">清理前，最后核对一遍</div>
                  <div className="mt-1 text-sm text-[var(--color-text-secondary)]">
                    将清理以下 {selectedItems.length} 项，共约{" "}
                    <b className="text-[var(--color-primary-dark)]">{formatBytes(selectedSize)}</b>
                    。每一项都标注了“清了会怎样”，请扫一眼再确认：
                  </div>

                  {/* 完整清单：谨慎项排前醒目，每项卡片化 = 名称 + 大小 + 影响说明 */}
                  <div className="mt-4 max-h-72 space-y-2 overflow-y-auto pr-1">
                    {[...cautionSelected, ...selectedItems.filter((i) => i.safety !== "caution")].map(
                      (i) => (
                        <div
                          key={i.id}
                          className={[
                            "rounded-xl border p-3",
                            i.safety === "caution"
                              ? "border-warn-border bg-warn-bg"
                              : "border-[var(--color-line)] bg-[var(--color-bg)]",
                          ].join(" ")}
                        >
                          <div className="flex items-center gap-2">
                            {i.safety === "caution" ? (
                              <AlertTriangle size={14} className="shrink-0 text-warn-icon" />
                            ) : (
                              <CheckCircle2 size={14} className="shrink-0 text-[var(--color-primary)]" />
                            )}
                            <span className="text-sm font-medium">{i.name}</span>
                            <span className="ml-auto shrink-0 text-xs font-bold text-[var(--color-primary-dark)]">
                              {formatBytes(i.size)}
                            </span>
                          </div>
                          <div
                            className={[
                              "mt-1 pl-6 text-xs leading-relaxed",
                              i.safety === "caution"
                                ? "text-warn-text"
                                : "text-[var(--color-text-secondary)]",
                            ].join(" ")}
                          >
                            {i.impact}
                          </div>
                        </div>
                      )
                    )}
                  </div>

                  <div className="mt-3 text-[11px] text-[var(--color-text-secondary)]">
                    只删除列出位置里的内容（目录本身保留）；正在使用中的文件会自动跳过。
                  </div>

                  <div className="mt-4 flex gap-3">
                    <button
                      onClick={() => setPhase("ready")}
                      className="flex-1 rounded-xl border border-[var(--color-line)] py-2.5 text-sm font-medium transition-colors hover:bg-[var(--color-bg)]"
                    >
                      再想想
                    </button>
                    <button
                      onClick={doClean}
                      className="flex-1 rounded-xl bg-[var(--color-primary)] py-2.5 text-sm font-medium text-white transition-colors hover:bg-[var(--color-primary-dark)]"
                    >
                      确认清理这 {selectedItems.length} 项
                    </button>
                  </div>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* 分析前预告弹窗：先告知接下来会发生什么，确认后才开始 */}
          <AnimatePresence>
            {deepPhase === "intro" && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-30 flex items-center justify-center bg-black/30 p-6"
                onClick={() => setDeepPhase(analyzeReport ? "analyzed" : "idle")}
              >
                <motion.div
                  initial={{ scale: 0.94, y: 10 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="w-full max-w-lg rounded-2xl bg-[var(--color-surface)] p-7 shadow-[var(--shadow-card-hover)]"
                  onClick={(e) => e.stopPropagation()}
                >
                  <div className="text-lg font-semibold">开始分析前，先看这 3 件事</div>
                  <div className="mt-1 text-xs text-[var(--color-text-secondary)]">
                    这一步只是“体检”，用来告诉你能清理多少
                  </div>

                  <div className="mt-5 space-y-3">
                    <div className="flex items-center gap-3.5 rounded-xl bg-[var(--color-bg)] px-4 py-3">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-[var(--color-primary)] text-sm font-bold text-white">
                        1
                      </span>
                      <span className="min-w-0 text-sm">
                        <span className="font-semibold">弹出系统授权窗口（UAC），请点“是”</span>
                        <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                          这是 Windows 对管理员操作的正常确认
                        </span>
                      </span>
                    </div>
                    <div className="flex items-center gap-3.5 rounded-xl bg-[var(--color-bg)] px-4 py-3">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-[var(--color-primary)] text-sm font-bold text-white">
                        2
                      </span>
                      <span className="min-w-0 text-sm">
                        <span className="font-semibold">会出现黑色终端窗口，它会自己关闭</span>
                        <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                          那是分析进度窗口，请不要手动关它
                        </span>
                      </span>
                    </div>
                    <div className="flex items-center gap-3.5 rounded-xl bg-[var(--color-bg)] px-4 py-3">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-[var(--color-primary)] text-sm font-bold text-white">
                        3
                      </span>
                      <span className="min-w-0 text-sm">
                        <span className="font-semibold">通常约 1~4 分钟，慢时更久</span>
                        <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                          期间可以正常使用电脑
                        </span>
                      </span>
                    </div>
                  </div>

                  {deepUpdatePending && (
                    <div className="mt-4 flex items-start gap-2.5 rounded-xl border border-warn-border bg-warn-bg px-4 py-3 text-xs leading-relaxed text-warn-text">
                      <AlertTriangle size={16} className="mt-0.5 shrink-0 text-warn-icon" />
                      <span>
                        <b>检测到系统有待重启的 Windows 更新</b>
                        ：此时运行 DISM 分析容易报错或长时间卡住。建议先重启电脑，开机后等 5~10
                        分钟让更新收尾再来；如果仍想现在试，也可以直接开始（本步只读）。
                      </span>
                    </div>
                  )}

                  <div className="mt-4 flex items-center gap-2.5 rounded-xl bg-[var(--color-primary-soft)] px-4 py-3">
                    <ShieldCheck size={18} className="shrink-0 text-[var(--color-primary-dark)]" />
                    <span className="text-sm">
                      <b>只读取信息，不删除、不修改任何东西</b>
                      <span className="text-[var(--color-text-secondary)]">，分析完由你决定要不要清理</span>
                    </span>
                  </div>

                  <div className="mt-6 flex gap-3">
                    <button
                      onClick={() => setDeepPhase(analyzeReport ? "analyzed" : "idle")}
                      className="flex-1 rounded-xl border border-[var(--color-line)] py-3 text-sm font-medium transition-colors hover:bg-[var(--color-bg)]"
                    >
                      取消
                    </button>
                    <button
                      onClick={doDeepAnalyze}
                      className="flex-1 rounded-xl bg-[var(--color-primary)] py-3 text-sm font-semibold text-white transition-colors hover:bg-[var(--color-primary-dark)]"
                    >
                      确定开始
                    </button>
                  </div>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* 深度清理确认弹窗 */}
          <AnimatePresence>
            {deepPhase === "confirm" && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-30 flex items-center justify-center bg-black/30 p-6"
                onClick={() => setDeepPhase("analyzed")}
              >
                <motion.div
                  initial={{ scale: 0.94, y: 10 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="w-full max-w-lg rounded-2xl bg-[var(--color-surface)] p-7 shadow-[var(--shadow-card-hover)]"
                  onClick={(e) => e.stopPropagation()}
                >
                  <div className="flex items-center gap-3">
                    <span className="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl bg-danger-bg">
                      <AlertTriangle size={24} className="text-danger" />
                    </span>
                    <span>
                      <span className="block text-lg font-semibold">确认执行系统深度清理？</span>
                      <span className="block text-xs text-[var(--color-text-secondary)]">
                        开始前请看清下面 3 件事
                      </span>
                    </span>
                  </div>

                  <div className="mt-5 space-y-3">
                    <div className="flex items-center gap-3.5 rounded-xl bg-[var(--color-bg)] px-4 py-3">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-[var(--color-primary)] text-sm font-bold text-white">
                        1
                      </span>
                      <span className="min-w-0 text-sm">
                        <span className="font-semibold">弹出系统授权窗口（UAC），请点“是”</span>
                        <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                          之后会出现进度窗口，它会自己关闭，请不要手动关它
                        </span>
                      </span>
                    </div>
                    <div className="flex items-center gap-3.5 rounded-xl border border-danger-border bg-danger-bg-soft px-4 py-3.5">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-danger text-sm font-bold text-white">
                        !
                      </span>
                      <span className="min-w-0">
                        <span className="block text-base font-bold text-danger-dark">
                          通常 5~20 分钟，慢时更久，期间请勿关机
                        </span>
                        <span className="mt-0.5 block text-xs text-danger-dark opacity-80">
                          中途断电可能损坏系统组件，这是唯一需要你保证的事
                        </span>
                      </span>
                    </div>
                    <div className="flex items-center gap-3.5 rounded-xl bg-[var(--color-bg)] px-4 py-3">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-[var(--color-keep)] text-sm font-bold text-white">
                        3
                      </span>
                      <span className="min-w-0 text-sm">
                        <span className="font-semibold">清理后无法卸载/回滚现有的 Windows 更新</span>
                        <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                          系统运行正常的话，这基本没有影响
                        </span>
                      </span>
                    </div>
                  </div>

                  {deepUpdatePending && (
                    <div className="mt-4 flex items-start gap-2.5 rounded-xl border border-warn-border bg-warn-bg px-4 py-3 text-xs leading-relaxed text-warn-text">
                      <AlertTriangle size={16} className="mt-0.5 shrink-0 text-warn-icon" />
                      <span>
                        <b>检测到系统有待重启的 Windows 更新</b>
                        ：此时执行组件清理容易失败（退出码 5 / 87）。强烈建议先重启电脑，开机后等 5~10
                        分钟让更新彻底收尾后再清理。
                      </span>
                    </div>
                  )}

                  <div className="mt-6 flex gap-3">
                    <button
                      onClick={() => setDeepPhase("analyzed")}
                      className="flex-1 rounded-xl border border-[var(--color-line)] py-3 text-sm font-medium transition-colors hover:bg-[var(--color-bg)]"
                    >
                      再想想
                    </button>
                    <button
                      onClick={doDeepClean}
                      className="flex-1 rounded-xl bg-danger py-3 text-sm font-semibold text-white transition-colors hover:bg-danger-dark"
                    >
                      我已了解，开始清理
                    </button>
                  </div>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* 深度清理完成：结果弹窗（大字庆祝，替代原先不起眼的一行小字） */}
          <AnimatePresence>
            {deepPhase === "done" && deepReport && showDeepResult && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-30 flex items-center justify-center bg-black/30 p-6"
                onClick={() => setShowDeepResult(false)}
              >
                <motion.div
                  initial={{ scale: 0.9, y: 14 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="w-full max-w-lg rounded-2xl bg-[var(--color-surface)] p-8 text-center shadow-[var(--shadow-card-hover)]"
                  onClick={(e) => e.stopPropagation()}
                >
                  <motion.div
                    initial={{ scale: 0.6, opacity: 0 }}
                    animate={{ scale: 1, opacity: 1 }}
                    transition={{ delay: 0.1, type: "spring", stiffness: 260 }}
                    className="mx-auto flex h-20 w-20 items-center justify-center rounded-3xl bg-[var(--color-primary-soft)]"
                  >
                    <CheckCircle2 size={44} className="text-[var(--color-primary)]" />
                  </motion.div>

                  <div className="mt-4 text-lg font-semibold">系统深度清理完成 🎉</div>
                  <div className="mt-3 text-xs text-[var(--color-text-secondary)]">本次释放</div>
                  <div className="text-4xl font-bold text-[var(--color-primary-dark)]">
                    {formatBytes(deepReport.freed)}
                  </div>
                  <div className="mt-2 text-sm text-[var(--color-text-secondary)]">
                    C 盘剩余空间：{formatBytes(deepReport.freeBefore)} →{" "}
                    <span className="font-semibold text-[var(--color-primary-dark)]">
                      {formatBytes(deepReport.freeAfter)}
                    </span>
                  </div>

                  {deepReport.freed < 300 * 1024 * 1024 && (
                    <div className="mt-4 rounded-xl bg-[var(--color-bg)] px-4 py-3 text-left text-xs leading-relaxed text-[var(--color-text-secondary)]">
                      💡 本次释放不多，通常是因为距离上次清理不久，系统还没积累多少旧备份——这是正常现象。等
                      Windows 更新攒了几个月，这里一次能清出几个 GB。
                    </div>
                  )}

                  {stats && stats.totalRuns > 0 && (
                    <div className="mt-4 inline-flex items-center gap-1.5 rounded-full bg-warn-bg-strong px-4 py-1.5 text-xs text-warn-text-strong">
                      <ShieldCheck size={13} />
                      历史累计已释放 <b>{formatBytes(stats.totalFreed)}</b>
                    </div>
                  )}

                  <button
                    onClick={() => setShowDeepResult(false)}
                    className="mt-6 w-full rounded-xl bg-[var(--color-primary)] py-3 text-sm font-semibold text-white transition-colors hover:bg-[var(--color-primary-dark)]"
                  >
                    好的，收下了
                  </button>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* 系统清理·分析前引导弹窗 */}
          <AnimatePresence>
            {sysPhase === "intro" && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-30 flex items-center justify-center bg-black/30 p-6"
                onClick={() => setSysPhase(sysAnalyze ? "analyzed" : "idle")}
              >
                <motion.div
                  initial={{ scale: 0.94, y: 10 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="w-full max-w-lg rounded-2xl bg-[var(--color-surface)] p-7 shadow-[var(--shadow-card-hover)]"
                  onClick={(e) => e.stopPropagation()}
                >
                  <div className="text-lg font-semibold">开始分析前，先看这 3 件事</div>
                  <div className="mt-1 text-xs text-[var(--color-text-secondary)]">
                    这一步只是“体检”，用来告诉你能清理多少
                  </div>

                  <div className="mt-5 space-y-3">
                    <div className="flex items-center gap-3.5 rounded-xl bg-[var(--color-bg)] px-4 py-3">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-[var(--color-primary)] text-sm font-bold text-white">
                        1
                      </span>
                      <span className="min-w-0 text-sm">
                        <span className="font-semibold">弹出系统授权窗口（UAC），请点“是”</span>
                        <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                          系统临时目录受权限保护，需要管理员才能量出真实大小
                        </span>
                      </span>
                    </div>
                    <div className="flex items-center gap-3.5 rounded-xl bg-[var(--color-bg)] px-4 py-3">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-[var(--color-primary)] text-sm font-bold text-white">
                        2
                      </span>
                      <span className="min-w-0 text-sm">
                        <span className="font-semibold">会出现黑色终端窗口，它会自己关闭</span>
                        <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                          那是量大小的窗口，请不要手动关它
                        </span>
                      </span>
                    </div>
                    <div className="flex items-center gap-3.5 rounded-xl bg-[var(--color-bg)] px-4 py-3">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-[var(--color-primary)] text-sm font-bold text-white">
                        3
                      </span>
                      <span className="min-w-0 text-sm">
                        <span className="font-semibold">很快，通常几秒到十几秒</span>
                        <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                          期间可以正常使用电脑
                        </span>
                      </span>
                    </div>
                  </div>

                  <div className="mt-4 flex items-center gap-2.5 rounded-xl bg-[var(--color-primary-soft)] px-4 py-3">
                    <ShieldCheck size={18} className="shrink-0 text-[var(--color-primary-dark)]" />
                    <span className="text-sm">
                      <b>只读取信息，不删除、不修改任何东西</b>
                      <span className="text-[var(--color-text-secondary)]">，分析完由你决定要不要清理</span>
                    </span>
                  </div>

                  <div className="mt-6 flex gap-3">
                    <button
                      onClick={() => setSysPhase(sysAnalyze ? "analyzed" : "idle")}
                      className="flex-1 rounded-xl border border-[var(--color-line)] py-3 text-sm font-medium transition-colors hover:bg-[var(--color-bg)]"
                    >
                      取消
                    </button>
                    <button
                      onClick={doSystemAnalyze}
                      className="flex-1 rounded-xl bg-[var(--color-primary)] py-3 text-sm font-semibold text-white transition-colors hover:bg-[var(--color-primary-dark)]"
                    >
                      确定开始
                    </button>
                  </div>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* 系统清理·确认清理弹窗 */}
          <AnimatePresence>
            {sysPhase === "confirm" && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-30 flex items-center justify-center bg-black/30 p-6"
                onClick={() => setSysPhase("analyzed")}
              >
                <motion.div
                  initial={{ scale: 0.94, y: 10 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="w-full max-w-lg rounded-2xl bg-[var(--color-surface)] p-7 shadow-[var(--shadow-card-hover)]"
                  onClick={(e) => e.stopPropagation()}
                >
                  <div className="flex items-center gap-3">
                    <span className="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl bg-[var(--color-primary-soft)]">
                      <Wrench size={22} className="text-[var(--color-primary-dark)]" />
                    </span>
                    <span>
                      <span className="block text-lg font-semibold">确认清理系统临时文件 + 更新缓存？</span>
                      <span className="block text-xs text-[var(--color-text-secondary)]">
                        预计可释放{" "}
                        <b className="text-[var(--color-primary-dark)]">
                          {sysAnalyze
                            ? formatBytes(
                                sysAnalyze.tempBytes +
                                  (sysAnalyze.updatePending ? 0 : sysAnalyze.updateCacheBytes)
                              )
                            : ""}
                        </b>
                      </span>
                    </span>
                  </div>

                  <div className="mt-5 space-y-3">
                    <div className="flex items-center gap-3.5 rounded-xl bg-[var(--color-bg)] px-4 py-3">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-[var(--color-primary)] text-sm font-bold text-white">
                        1
                      </span>
                      <span className="min-w-0 text-sm">
                        <span className="font-semibold">弹出系统授权窗口（UAC），请点“是”</span>
                        <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                          之后会出现进度窗口，它会自己关闭，请不要手动关它
                        </span>
                      </span>
                    </div>
                    <div className="flex items-center gap-3.5 rounded-xl bg-[var(--color-bg)] px-4 py-3">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-[var(--color-primary)] text-sm font-bold text-white">
                        2
                      </span>
                      <span className="min-w-0 text-sm">
                        <span className="font-semibold">会短暂停止 Windows 更新服务，清完自动恢复</span>
                        <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                          用于清理更新下载缓存；有挂起更新时会自动跳过这步、只清临时文件
                        </span>
                      </span>
                    </div>
                    <div className="flex items-center gap-3.5 rounded-xl bg-[var(--color-bg)] px-4 py-3">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-[var(--color-safe)] text-sm font-bold text-white">
                        ✓
                      </span>
                      <span className="min-w-0 text-sm">
                        <span className="font-semibold">没有影响，都会按需自动重建</span>
                        <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                          正在使用的文件自动跳过；很快，通常几秒到几十秒
                        </span>
                      </span>
                    </div>
                  </div>

                  <div className="mt-6 flex gap-3">
                    <button
                      onClick={() => setSysPhase("analyzed")}
                      className="flex-1 rounded-xl border border-[var(--color-line)] py-3 text-sm font-medium transition-colors hover:bg-[var(--color-bg)]"
                    >
                      再想想
                    </button>
                    <button
                      onClick={doSystemClean}
                      className="flex-1 rounded-xl bg-[var(--color-primary)] py-3 text-sm font-semibold text-white transition-colors hover:bg-[var(--color-primary-dark)]"
                    >
                      我已了解，开始清理
                    </button>
                  </div>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* 系统清理·完成庆祝弹窗 */}
          <AnimatePresence>
            {sysPhase === "done" && sysReport && showSysResult && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-30 flex items-center justify-center bg-black/30 p-6"
                onClick={() => setShowSysResult(false)}
              >
                <motion.div
                  initial={{ scale: 0.9, y: 14 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="w-full max-w-lg rounded-2xl bg-[var(--color-surface)] p-8 text-center shadow-[var(--shadow-card-hover)]"
                  onClick={(e) => e.stopPropagation()}
                >
                  <motion.div
                    initial={{ scale: 0.6, opacity: 0 }}
                    animate={{ scale: 1, opacity: 1 }}
                    transition={{ delay: 0.1, type: "spring", stiffness: 260 }}
                    className="mx-auto flex h-20 w-20 items-center justify-center rounded-3xl bg-[var(--color-primary-soft)]"
                  >
                    <CheckCircle2 size={44} className="text-[var(--color-primary)]" />
                  </motion.div>

                  <div className="mt-4 text-lg font-semibold">系统清理完成 🎉</div>
                  <div className="mt-3 text-xs text-[var(--color-text-secondary)]">本次释放</div>
                  <div className="text-4xl font-bold text-[var(--color-primary-dark)]">
                    {formatBytes(sysReport.freed)}
                  </div>
                  <div className="mt-2 text-sm text-[var(--color-text-secondary)]">
                    C 盘剩余空间：{formatBytes(sysReport.freeBefore)} →{" "}
                    <span className="font-semibold text-[var(--color-primary-dark)]">
                      {formatBytes(sysReport.freeAfter)}
                    </span>
                  </div>

                  {sysReport.updateCacheSkipped && (
                    <div className="mt-4 rounded-xl bg-[var(--color-bg)] px-4 py-3 text-left text-xs leading-relaxed text-[var(--color-text-secondary)]">
                      💡 检测到有挂起的 Windows 更新，本次已跳过更新缓存、只清了系统临时文件，避免打断更新。等更新装完再清可释放更多。
                    </div>
                  )}

                  {stats && stats.totalRuns > 0 && (
                    <div className="mt-4 inline-flex items-center gap-1.5 rounded-full bg-warn-bg-strong px-4 py-1.5 text-xs text-warn-text-strong">
                      <ShieldCheck size={13} />
                      历史累计已释放 <b>{formatBytes(stats.totalFreed)}</b>
                    </div>
                  )}

                  <button
                    onClick={() => setShowSysResult(false)}
                    className="mt-6 w-full rounded-xl bg-[var(--color-primary)] py-3 text-sm font-semibold text-white transition-colors hover:bg-[var(--color-primary-dark)]"
                  >
                    好的，收下了
                  </button>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* PowerPoint 自动保存残留 · 扫描中弹窗 */}
          <AnimatePresence>
            {pptOpen && pptPhase === "scanning" && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-30 flex items-center justify-center bg-black/30 p-6"
              >
                <motion.div
                  initial={{ scale: 0.94, y: 10 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="w-full max-w-md rounded-2xl bg-[var(--color-surface)] p-7 text-center shadow-[var(--shadow-card-hover)]"
                >
                  <Loader2 size={26} className="mx-auto animate-spin text-[var(--color-primary)]" />
                  <div className="mt-3 text-sm font-semibold">正在扫描 PowerPoint 数据目录</div>
                  <div className="mt-1 text-xs text-[var(--color-text-secondary)]">
                    只读查看 %APPDATA%\Microsoft\PowerPoint 下的自动保存副本，不删任何东西……
                  </div>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* PowerPoint 自动保存残留 · 按天列表弹窗（内容多 → 独立弹窗承载，按 HTML 设计稿） */}
          <AnimatePresence>
            {pptOpen && pptScan && (pptPhase === "ready" || pptPhase === "exporting" || pptPhase === "cleaning") && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-30 flex items-center justify-center bg-black/30 p-6"
                onClick={closePptModal}
              >
                <motion.div
                  initial={{ scale: 0.94, y: 10 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="flex max-h-[88%] w-full max-w-[860px] flex-col overflow-hidden rounded-3xl bg-[var(--color-surface)] shadow-[var(--shadow-card-hover)]"
                  onClick={(e) => e.stopPropagation()}
                >
                  {/* 头部：图标 + 标题 + 「是什么」一句话 + 重新扫描/关闭 */}
                  <div className="flex items-start gap-3.5 px-7 pt-6 pb-4">
                    <span className="flex h-[46px] w-[46px] shrink-0 items-center justify-center rounded-[14px] bg-[var(--color-primary-soft)] text-[var(--color-primary-dark)]">
                      <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                        <rect x="3" y="4" width="18" height="12" rx="2" />
                        <path d="M8 20h8M12 16v4" />
                        <path d="M7.5 11.5l2.7-2.9 2.1 2 2.4-2.7" />
                      </svg>
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="text-xl font-bold leading-[1.35] tracking-[.2px]">
                        PowerPoint 自动保存残留
                      </div>
                      <div className="mt-0.5 text-[13px] leading-relaxed text-[var(--color-text-secondary)]">
                        异常退出时，PowerPoint 会把正在编辑的文稿
                        <b className="font-semibold text-[var(--color-text-main)]">整份另存一份</b>
                        留在这里——每一份都是完整 PPT，导出成 .pptx 就能直接打开核对。
                      </div>
                    </div>
                    <button
                      onClick={() => void startPptScan()}
                      disabled={pptBusy}
                      title="重新扫描"
                      className="flex h-[34px] w-[34px] shrink-0 items-center justify-center rounded-[10px] text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--color-bg)] hover:text-[var(--color-text-main)] disabled:opacity-50"
                    >
                      <RotateCcw size={17} />
                    </button>
                    <button
                      onClick={closePptModal}
                      disabled={pptBusy}
                      title="关闭"
                      className="flex h-[34px] w-[34px] shrink-0 items-center justify-center rounded-[10px] text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--color-bg)] hover:text-[var(--color-text-main)] disabled:opacity-50"
                    >
                      <X size={18} />
                    </button>
                  </div>

                  {pptScan.powerpointRunning && (
                    <div className="mx-7 mt-3 mb-4 flex items-start gap-2.5 rounded-xl border border-warn-border bg-warn-bg px-4 py-3 text-xs leading-relaxed text-warn-text">
                      <AlertTriangle size={15} className="mt-0.5 shrink-0" />
                      <span>
                        检测到 PowerPoint 正在运行：它可能还在写入或占用自动保存文件。建议先保存并关闭 PowerPoint 再清理（占用中的文件会被自动跳过）。
                      </span>
                    </div>
                  )}

                  {/* 总览：大数字 + 按天分布柱状图（可点柱子选天） */}
                  {pptDays.length > 0 && (
                    <div className="mx-7 flex items-stretch gap-6 rounded-2xl bg-[var(--color-bg)] px-5 py-4">
                      <div className="flex min-w-[172px] flex-col justify-center gap-2.5">
                        <div>
                          <div className="text-2xl font-bold leading-[1.15] tracking-[-.2px]">
                            {formatBytes(pptScan.totalSize)}
                          </div>
                          <div className="mt-0.5 text-xs text-[var(--color-text-secondary)]">合计占用</div>
                        </div>
                        <div className="flex items-baseline gap-2">
                          <div>
                            <span className="text-[15px] font-bold tabular-nums">{pptScan.totalCount}</span>
                            <span className="ml-[3px] text-[11.5px] text-[var(--color-text-secondary)]">份完整副本</span>
                          </div>
                          <span className="text-[var(--color-line)]">·</span>
                          <div>
                            <span className="text-[15px] font-bold tabular-nums">{pptDays.length}</span>
                            <span className="ml-[3px] text-[11.5px] text-[var(--color-text-secondary)]">天</span>
                          </div>
                        </div>
                        <div className="text-xs text-[var(--color-text-secondary)]">
                          {pptDays[0].date} → {pptDays[pptDays.length - 1].date}
                        </div>
                      </div>
                      <div className="flex min-w-0 flex-1 flex-col">
                        <div className="mb-0.5 flex items-baseline justify-between text-[11.5px] text-[var(--color-text-secondary)]">
                          <b className="text-xs font-semibold text-[var(--color-text-main)]">每天的副本总量</b>
                          <span>越靠左越旧 · 点柱子可选中那天</span>
                        </div>
                        <div className="relative flex h-[86px] items-stretch gap-1.5">
                          <span
                            className="pointer-events-none absolute inset-x-0 bottom-[15px] h-px bg-[var(--color-line)] opacity-70"
                            aria-hidden="true"
                          />
                          {pptDays.map((d) => {
                            const on = pptChecked.has(d.date);
                            const h = Math.max(8, Math.round((d.size / pptMaxDaySize) * 62));
                            return (
                              <button
                                key={d.date}
                                onClick={() => togglePptDay(d.date)}
                                disabled={pptBusy}
                                aria-pressed={on}
                                title={`${d.date}（${weekdayOfDate(d.date)}）· 自动保存 ${d.files.length} 次 · ${formatBytes(d.size)}`}
                                className="group flex min-w-0 flex-1 flex-col items-center justify-end gap-1 rounded-lg disabled:cursor-not-allowed"
                              >
                                <span className="flex w-full flex-1 items-end justify-center">
                                  <span
                                    className="w-[62%] min-w-[8px] max-w-[20px] origin-bottom rounded-t-md rounded-b-[3px] transition-all group-hover:scale-y-[1.04]"
                                    style={{
                                      height: `${h}px`,
                                      backgroundColor: on
                                        ? "var(--color-primary-dark)"
                                        : d.recent
                                          ? "var(--color-warn-gradient)"
                                          : "color-mix(in srgb, var(--color-primary) 42%, transparent)",
                                    }}
                                  />
                                </span>
                                <span
                                  className={[
                                    "text-[10.5px] leading-none tabular-nums",
                                    on
                                      ? "font-semibold text-[var(--color-primary-dark)]"
                                      : "text-[var(--color-text-secondary)]",
                                  ].join(" ")}
                                >
                                  {d.date.slice(5).replace("-", "/")}
                                </span>
                              </button>
                            );
                          })}
                        </div>
                      </div>
                    </div>
                  )}

                  {/* 按天列表标题 */}
                  <div className="flex items-center justify-between gap-3 px-7 pt-4 pb-2">
                    <span className="shrink-0 text-[13px] font-semibold">按天查看（越旧的越靠前）</span>
                    <span className="flex min-w-0 items-center gap-2.5">
                      <span className="truncate text-[11.5px] text-[var(--color-text-secondary)]">
                        勾选某一天 = 选中当天全部副本，可点开看每一次保存
                      </span>
                      <button
                        onClick={togglePptSelectAll}
                        disabled={pptBusy || pptDays.length === 0}
                        className="shrink-0 rounded-lg border border-[var(--color-line)] px-2.5 py-1 text-[11.5px] font-medium text-[var(--color-text-secondary)] transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)] disabled:opacity-50"
                      >
                        {pptAllSelected ? "取消全选" : `全选 ${pptDays.length} 天`}
                      </button>
                    </span>
                  </div>

                  {/* 时间轴列表（独立滚动） */}
                  {pptDays.length === 0 ? (
                    <div className="px-7 pb-6 text-center text-[13px] text-[var(--color-text-secondary)]">
                      没有发现 PowerPoint 自动保存残留，很干净。
                    </div>
                  ) : (
                    <div className="min-h-0 flex-1 overflow-y-auto px-7 pb-1.5">
                      {pptDays.map((d, idx) => {
                        const on = pptChecked.has(d.date);
                        const open = pptExpanded.has(d.date);
                        const w = Math.max(6, Math.round((d.size / pptMaxDaySize) * 100));
                        return (
                          <div key={d.date} className="flex gap-2.5">
                            {/* 时间轴导轨 + 圆点 */}
                            <div className="relative w-[18px] shrink-0" aria-hidden="true">
                              {pptDays.length > 1 && (
                                <span
                                  className={[
                                    "absolute left-2 w-0.5 bg-[var(--color-line)]",
                                    idx === 0
                                      ? "top-[26px] bottom-0"
                                      : idx === pptDays.length - 1
                                        ? "top-0 h-[26px]"
                                        : "top-0 bottom-0",
                                  ].join(" ")}
                                />
                              )}
                              <span
                                className="absolute top-[22px] left-1 h-2.5 w-2.5 rounded-full border-2 transition-colors"
                                style={{
                                  borderColor: on
                                    ? "var(--color-primary)"
                                    : d.recent
                                      ? "var(--color-warn-gradient)"
                                      : "var(--color-line)",
                                  backgroundColor: on
                                    ? "var(--color-primary)"
                                    : d.recent
                                      ? "var(--color-warn-bg)"
                                      : "var(--color-surface)",
                                }}
                              />
                            </div>

                            <div
                              className={[
                                "mb-2.5 min-w-0 flex-1 rounded-[14px] border-[1.5px] transition-colors",
                                on
                                  ? "border-[var(--color-primary)]"
                                  : d.recent
                                    ? "border-transparent"
                                    : "border-transparent hover:shadow-[var(--shadow-card)]",
                              ].join(" ")}
                              style={{
                                background: on
                                  ? "color-mix(in srgb, var(--color-primary-soft) 42%, var(--color-surface))"
                                  : "var(--color-bg)",
                                boxShadow: d.recent && !on ? "inset 3px 0 0 var(--color-warn-gradient)" : undefined,
                              }}
                            >
                              <div className="flex items-center gap-3 py-[11px] pr-3 pl-3.5">
                                {/* 自定义复选框：整行任何一处点击都能选；这里只负责勾选 */}
                                <label className="relative block h-5 w-5 shrink-0 cursor-pointer">
                                  <input
                                    type="checkbox"
                                    checked={on}
                                    disabled={pptBusy}
                                    onChange={() => togglePptDay(d.date)}
                                    aria-label={`选中 ${d.date} 的全部副本`}
                                    className="peer absolute inset-0 z-10 m-0 h-full w-full cursor-pointer opacity-0 disabled:cursor-not-allowed"
                                  />
                                  <span
                                    className="pointer-events-none flex h-5 w-5 items-center justify-center rounded-md border-[1.5px] transition-colors peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-[var(--color-primary)]"
                                    style={{
                                      borderColor: on
                                        ? "var(--color-primary)"
                                        : "color-mix(in srgb, var(--color-text-secondary) 40%, transparent)",
                                      backgroundColor: on ? "var(--color-primary)" : "var(--color-surface)",
                                    }}
                                  >
                                    <svg
                                      width="12"
                                      height="12"
                                      viewBox="0 0 24 24"
                                      fill="none"
                                      stroke="currentColor"
                                      strokeWidth="3"
                                      strokeLinecap="round"
                                      strokeLinejoin="round"
                                      className={[
                                        "text-white transition-all",
                                        on ? "scale-100 opacity-100" : "scale-75 opacity-0",
                                      ].join(" ")}
                                      aria-hidden="true"
                                    >
                                      <path d="M5 12.5l4.5 4.5L19 7.5" />
                                    </svg>
                                  </span>
                                </label>

                                <button
                                  onClick={() =>
                                    setPptExpanded((cur) => {
                                      const s = new Set(cur);
                                      if (s.has(d.date)) s.delete(d.date);
                                      else s.add(d.date);
                                      return s;
                                    })
                                  }
                                  aria-expanded={open}
                                  className="flex min-w-0 flex-1 items-center gap-3 border-none bg-transparent p-0 text-left text-inherit"
                                >
                                  <span className="whitespace-nowrap text-[15px] font-bold tracking-[.2px] tabular-nums">
                                    {d.date}
                                  </span>
                                  <span className="-ml-1.5 whitespace-nowrap text-xs text-[var(--color-text-secondary)]">
                                    {weekdayOfDate(d.date)}
                                  </span>
                                  <span className="whitespace-nowrap text-[12.5px] text-[var(--color-text-secondary)]">
                                    自动保存{" "}
                                    <b className="font-bold text-[var(--color-text-main)] tabular-nums">{d.files.length}</b> 次 ·{" "}
                                    <b className="font-bold text-[var(--color-text-main)] tabular-nums">{formatBytes(d.size)}</b>
                                  </span>
                                  {d.recent && (
                                    <span className="shrink-0 whitespace-nowrap rounded-full bg-[var(--color-warn-bg-strong)] px-2 py-0.5 text-[11px] font-semibold text-[var(--color-warn-text)]">
                                      近 7 天有改动 · 先导出看看再决定
                                    </span>
                                  )}
                                  <span
                                    className="ml-auto h-1.5 min-w-[28px] max-w-[150px] flex-1 overflow-hidden rounded-full bg-[var(--color-line)]"
                                    aria-hidden="true"
                                  >
                                    <span
                                      className="block h-full rounded-full transition-all"
                                      style={{
                                        width: `${w}%`,
                                        backgroundColor: on
                                          ? "var(--color-primary)"
                                          : d.recent
                                            ? "var(--color-warn-gradient)"
                                            : "color-mix(in srgb, var(--color-primary) 42%, transparent)",
                                      }}
                                    />
                                  </span>
                                </button>
                                <button
                                  onClick={() =>
                                    setPptExpanded((cur) => {
                                      const s = new Set(cur);
                                      if (s.has(d.date)) s.delete(d.date);
                                      else s.add(d.date);
                                      return s;
                                    })
                                  }
                                  aria-label={`${open ? "收起" : "展开"} ${d.date} 的副本明细`}
                                  className={[
                                    "flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-[var(--color-text-secondary)] transition-all hover:bg-[var(--color-line)]",
                                    open ? "rotate-180" : "",
                                  ].join(" ")}
                                >
                                  <ChevronDown size={15} />
                                </button>
                              </div>

                              {open && (
                                <div className="px-3 pb-3 pl-[46px]">
                                  <div className="rounded-xl border border-[var(--color-line)] bg-[var(--color-surface)] px-3.5 pt-2.5 pb-2">
                                    <div className="pb-1.5 text-[11.5px] text-[var(--color-text-secondary)]">
                                      这一天自动保存了{" "}
                                      <b className="font-semibold text-[var(--color-text-main)]">{d.files.length}</b> 次
                                      —— 每一次都是一份完整副本，点「导出」后可逐个打开核对
                                    </div>
                                    <div className="grid grid-cols-[52px_1fr_auto] items-baseline gap-2.5 border-b border-[var(--color-line)] pb-[5px] text-[11px] text-[var(--color-text-secondary)]">
                                      <span>时刻</span>
                                      <span>文件名</span>
                                      <span className="text-right">大小</span>
                                    </div>
                                    <div className="max-h-[252px] overflow-y-auto pt-1">
                                      {d.files.map((f) => (
                                        <div
                                          key={f.name}
                                          className="grid grid-cols-[52px_1fr_auto] items-baseline gap-2.5 py-[3px] text-[12.5px]"
                                        >
                                          <span className="text-[var(--color-text-secondary)] tabular-nums">
                                            {hhmmOf(f.modified)}
                                          </span>
                                          <span
                                            className="truncate text-xs text-[var(--color-text-main)]"
                                            style={{ fontFamily: "ui-monospace, 'Cascadia Mono', Consolas, monospace" }}
                                          >
                                            {f.name}
                                          </span>
                                          <span className="text-right text-[var(--color-text-secondary)] tabular-nums">
                                            {formatBytes(f.size)}
                                          </span>
                                        </div>
                                      ))}
                                    </div>
                                  </div>
                                </div>
                              )}
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  )}

                  {/* 清理结果等内联反馈（导出完成已改为独立结果弹窗） */}
                  {pptMsg && (
                    <div className="mx-7 mt-1 mb-1 rounded-xl bg-[var(--color-primary-soft)] px-4 py-2.5 text-xs leading-relaxed">
                      {pptMsg}
                    </div>
                  )}
                  {pptError && (
                    <div className="mx-7 mt-1 mb-1 rounded-xl bg-[var(--color-warn-bg-strong)] px-4 py-2.5 text-xs text-[var(--color-warn-text)]">
                      {pptError}
                    </div>
                  )}
                  {(pptPhase === "exporting" || pptPhase === "cleaning") && (
                    <div className="mx-7 mt-1 mb-1 flex items-center gap-2 rounded-xl bg-[var(--color-bg)] px-4 py-2.5 text-xs text-[var(--color-text-secondary)]">
                      <Loader2 size={14} className="animate-spin text-[var(--color-primary)]" />
                      {pptPhase === "exporting"
                        ? `正在导出 ${pptSelectedNames.length} 个副本（${formatBytes(pptSelectedSize)}），大文件请稍等……`
                        : `正在清理 ${pptSelectedNames.length} 个副本……`}
                    </div>
                  )}

                  {/* 底部操作区：已选汇总 + 信任引导 + 导出/清理 */}
                  <div className="flex items-center gap-4 border-t border-[var(--color-line)] bg-[var(--color-surface)] px-7 pt-3.5 pb-[18px]">
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-baseline gap-1.5 text-[13.5px] text-[var(--color-text-secondary)]">
                        {pptSelectedNames.length > 0 ? (
                          <>
                            已选{" "}
                            <b className="text-[15px] font-bold text-[var(--color-text-main)] tabular-nums">
                              {pptSelectedDays.length}
                            </b>{" "}
                            天 ·{" "}
                            <b className="text-[15px] font-bold text-[var(--color-text-main)] tabular-nums">
                              {pptSelectedNames.length}
                            </b>{" "}
                            次保存 ·{" "}
                            <b className="text-[15px] font-bold text-[var(--color-text-main)] tabular-nums">
                              {formatBytes(pptSelectedSize)}
                            </b>
                            {!pptBusy && (
                              <button
                                onClick={() => setPptChecked(new Set())}
                                className="px-0.5 text-xs text-[var(--color-text-secondary)] underline underline-offset-2 hover:text-[var(--color-primary-dark)]"
                              >
                                清空选择
                              </button>
                            )}
                          </>
                        ) : (
                          "勾选某一天，即选中当天全部副本"
                        )}
                      </div>
                      <div className="mt-1 flex items-center gap-1.5 text-xs text-[var(--color-text-secondary)]">
                        <svg
                          width="13"
                          height="13"
                          viewBox="0 0 24 24"
                          fill="none"
                          stroke="currentColor"
                          strokeWidth="2"
                          strokeLinecap="round"
                          strokeLinejoin="round"
                          className="shrink-0 text-[var(--color-primary)]"
                          aria-hidden="true"
                        >
                          <path d="M12 22s8-3.5 8-10V5l-8-3-8 3v7c0 6.5 8 10 8 10z" />
                          <path d="M9 12l2 2 4-4" />
                        </svg>
                        <span>拿不准就先导出：导出的是 .pptx，打开确认后，再回来决定清不清。</span>
                      </div>
                    </div>
                    <div className="flex flex-none gap-2.5">
                      <button
                        onClick={() => void doPptExport()}
                        disabled={pptSelectedNames.length === 0 || pptBusy}
                        className="inline-flex h-11 items-center gap-1.5 rounded-xl bg-[var(--color-primary)] px-[18px] text-[13.5px] font-semibold whitespace-nowrap text-white shadow-[0_6px_14px_rgb(20_184_166/.25)] transition-colors hover:bg-[var(--color-primary-dark)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-primary)] disabled:cursor-not-allowed disabled:bg-[var(--color-tag-bg)] disabled:text-[var(--color-text-secondary)] disabled:opacity-80 disabled:shadow-none"
                      >
                        <svg
                          width="15"
                          height="15"
                          viewBox="0 0 24 24"
                          fill="none"
                          stroke="currentColor"
                          strokeWidth="2"
                          strokeLinecap="round"
                          strokeLinejoin="round"
                          aria-hidden="true"
                        >
                          <path d="M12 3v12M7 10l5 5 5-5" />
                          <path d="M4 21h16" />
                        </svg>
                        {pptSelectedNames.length > 0 ? `导出所选为 .pptx（${pptSelectedNames.length}）` : "导出所选为 .pptx"}
                      </button>
                      <button
                        onClick={() => setPptPhase("confirm")}
                        disabled={pptSelectedNames.length === 0 || pptBusy}
                        className="inline-flex h-11 items-center gap-1.5 rounded-xl border border-[var(--color-danger-border)] bg-[var(--color-danger-bg-soft)] px-[18px] text-[13.5px] font-semibold whitespace-nowrap text-[var(--color-danger-text)] transition-colors hover:bg-[var(--color-danger-bg)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-primary)] disabled:cursor-not-allowed disabled:border-transparent disabled:bg-[var(--color-tag-bg)] disabled:text-[var(--color-text-secondary)] disabled:opacity-80"
                      >
                        <svg
                          width="15"
                          height="15"
                          viewBox="0 0 24 24"
                          fill="none"
                          stroke="currentColor"
                          strokeWidth="2"
                          strokeLinecap="round"
                          strokeLinejoin="round"
                          aria-hidden="true"
                        >
                          <path d="M3 6h18M8 6V4h8v2M19 6l-1 14H6L5 6M10 11v6M14 11v6" />
                        </svg>
                        {pptSelectedNames.length > 0 ? `清理所选…（${pptSelectedNames.length}）` : "清理所选…"}
                      </button>
                    </div>
                  </div>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* PowerPoint 自动保存残留 · 导出完成结果弹窗（与清理完成弹窗同款范式；风格见 docs/ui-reference/ppt-tmp-modal-mock.html） */}
          <AnimatePresence>
            {pptExportOpen && pptExport && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-30 flex items-center justify-center bg-black/30 p-6"
                onClick={() => setPptExportOpen(false)}
              >
                <motion.div
                  initial={{ scale: 0.9, y: 14 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="w-full max-w-lg rounded-2xl bg-[var(--color-surface)] p-8 text-center shadow-[var(--shadow-card-hover)]"
                  onClick={(e) => e.stopPropagation()}
                >
                  {pptExport.exportedCount > 0 ? (
                    <div className="mx-auto flex h-20 w-20 items-center justify-center rounded-3xl bg-[var(--color-primary-soft)]">
                      <CheckCircle2 size={44} className="text-[var(--color-primary)]" />
                    </div>
                  ) : (
                    <div className="mx-auto flex h-20 w-20 items-center justify-center rounded-3xl bg-[var(--color-warn-bg-strong)]">
                      <AlertTriangle size={40} className="text-[var(--color-warn-icon)]" />
                    </div>
                  )}
                  <div className="mt-4 text-lg font-semibold">
                    {pptExport.exportedCount > 0
                      ? `已导出 ${pptExport.exportedCount} 个 PowerPoint 副本`
                      : "没能导出所选副本"}
                  </div>
                  {pptExport.exportedCount > 0 && (
                    <>
                      <div className="mt-3 text-xs text-[var(--color-text-secondary)]">本次导出</div>
                      <div className="text-4xl font-bold text-[var(--color-primary-dark)]">
                        {formatBytes(pptExport.exportedBytes)}
                      </div>
                      <div className="mt-2 text-sm text-[var(--color-text-secondary)]">
                        已放入新建文件夹，副本改名 .pptx 并附 说明.txt 清单 —— 双击就能用 PowerPoint 打开核对
                      </div>
                      <div className="mt-4 rounded-xl bg-[var(--color-bg)] px-4 py-3 text-left">
                        <div className="text-xs text-[var(--color-text-secondary)]">保存位置（新建文件夹）</div>
                        <div className="mt-1 flex items-center gap-2">
                          <FolderOpen size={16} className="shrink-0 text-[var(--color-primary)]" />
                          <span className="min-w-0 flex-1 text-[13px] font-medium break-all text-[var(--color-text-main)]">
                            {pptExport.destDir}
                          </span>
                          <button
                            onClick={() => void openInExplorer(pptExport.destDir, true)}
                            className="inline-flex shrink-0 items-center gap-1 rounded-lg border border-[var(--color-line)] bg-[var(--color-surface)] px-2.5 py-1.5 text-xs font-medium text-[var(--color-text-main)] transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)]"
                          >
                            <FolderOpen size={12} />
                            打开文件夹
                          </button>
                        </div>
                      </div>
                    </>
                  )}
                  {pptExport.errors.length > 0 && (
                    <div className="mt-3 rounded-xl bg-[var(--color-warn-bg-strong)] px-4 py-3 text-left text-xs leading-relaxed text-[var(--color-warn-text)]">
                      {pptExport.errors.join("；")}
                    </div>
                  )}
                  <button
                    onClick={() => setPptExportOpen(false)}
                    className="mt-6 w-full rounded-xl bg-[var(--color-primary)] py-3 text-sm font-semibold text-white transition-colors hover:bg-[var(--color-primary-dark)]"
                  >
                    {pptExport.exportedCount > 0 ? "好的，收下了" : "知道了"}
                  </button>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* PowerPoint 自动保存残留 · 确认清理弹窗（永久删除 → 红色两级确认） */}
          <AnimatePresence>
            {pptOpen && pptPhase === "confirm" && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-30 flex items-center justify-center bg-black/30 p-6"
                onClick={() => setPptPhase("ready")}
              >
                <motion.div
                  initial={{ scale: 0.94, y: 10 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="w-full max-w-lg rounded-2xl bg-[var(--color-surface)] p-7 shadow-[var(--shadow-card-hover)]"
                  onClick={(e) => e.stopPropagation()}
                >
                  <div className="flex items-center gap-3">
                    <span className="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl bg-danger-bg-soft">
                      <AlertTriangle size={22} className="text-danger-text" />
                    </span>
                    <span>
                      <span className="block text-lg font-semibold">
                        确认永久删除这 {pptSelectedNames.length} 个自动保存副本？
                      </span>
                      <span className="block text-xs text-[var(--color-text-secondary)]">
                        共 {pptSelectedDays.length} 天 · 预计释放{" "}
                        <b className="text-danger-text">{formatBytes(pptSelectedSize)}</b>
                      </span>
                    </span>
                  </div>

                  <div className="mt-5 space-y-3">
                    <div className="flex items-center gap-3.5 rounded-xl border border-danger-border bg-danger-bg-soft px-4 py-3 text-danger-text">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-danger text-sm font-bold text-white">
                        !
                      </span>
                      <span className="min-w-0 text-sm">
                        <span className="font-semibold">会永久删除所选副本（不进回收站，删了找不回来）</span>
                        <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                          只会删这 {pptSelectedNames.length} 个 .tmp 文件本身，不会碰其它任何文件
                        </span>
                      </span>
                    </div>
                    <div className="flex items-center gap-3.5 rounded-xl bg-[var(--color-bg)] px-4 py-3">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-[var(--color-primary)] text-sm font-bold text-white">
                        ✓
                      </span>
                      <span className="min-w-0 text-sm">
                        <span className="font-semibold">近期还在使用的不建议删除——可以先导出看看</span>
                        <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                          取消后点「导出所选为 .pptx」，导出到别的文件夹打开确认；确认不需要了，再回来清理
                        </span>
                      </span>
                    </div>
                  </div>

                  <div className="mt-6 flex gap-3">
                    <button
                      onClick={() => setPptPhase("ready")}
                      className="flex-1 rounded-xl border border-[var(--color-line)] py-3 text-sm font-medium transition-colors hover:bg-[var(--color-bg)]"
                    >
                      先导出看看（取消）
                    </button>
                    <button
                      onClick={() => void doPptClean()}
                      className="flex-1 rounded-xl bg-danger py-3 text-sm font-semibold text-white transition-colors hover:bg-danger-dark"
                    >
                      我已确认，永久删除
                    </button>
                  </div>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* PowerPoint 自动保存残留 · 清理完成弹窗 */}
          <AnimatePresence>
            {pptOpen && pptPhase === "done" && pptClean && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-30 flex items-center justify-center bg-black/30 p-6"
                onClick={closePptModal}
              >
                <motion.div
                  initial={{ scale: 0.9, y: 14 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="w-full max-w-lg rounded-2xl bg-[var(--color-surface)] p-8 text-center shadow-[var(--shadow-card-hover)]"
                  onClick={(e) => e.stopPropagation()}
                >
                  <div className="mx-auto flex h-20 w-20 items-center justify-center rounded-3xl bg-[var(--color-primary-soft)]">
                    <CheckCircle2 size={44} className="text-[var(--color-primary)]" />
                  </div>
                  <div className="mt-4 text-lg font-semibold">已清理 PowerPoint 自动保存残留</div>
                  <div className="mt-3 text-xs text-[var(--color-text-secondary)]">本次释放</div>
                  <div className="text-4xl font-bold text-[var(--color-primary-dark)]">
                    {formatBytes(pptClean.freed)}
                  </div>
                  <div className="mt-2 text-sm text-[var(--color-text-secondary)]">
                    删除 {pptClean.removed} 个副本
                    {pptClean.skipped > 0 ? `；${pptClean.skipped} 个被占用已跳过` : ""}
                  </div>
                  {pptClean.errors.length > 0 && (
                    <div className="mt-4 rounded-xl bg-warn-bg-strong px-4 py-3 text-left text-xs leading-relaxed text-warn-text">
                      {pptClean.errors.join("；")}
                    </div>
                  )}
                  {stats && stats.totalRuns > 0 && (
                    <div className="mt-4 inline-flex items-center gap-1.5 rounded-full bg-warn-bg-strong px-4 py-1.5 text-xs text-warn-text-strong">
                      <ShieldCheck size={13} />
                      历史累计已释放 <b>{formatBytes(stats.totalFreed)}</b>
                    </div>
                  )}
                  <button
                    onClick={closePptModal}
                    className="mt-6 w-full rounded-xl bg-[var(--color-primary)] py-3 text-sm font-semibold text-white transition-colors hover:bg-[var(--color-primary-dark)]"
                  >
                    好的，收下了
                  </button>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* 高级 · conda 环境总览 · 主弹窗（环境列表 + pkgs 包缓存） */}
          <AnimatePresence>
            {condaOpen && condaScan && condaPhase !== "idle" && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-30 flex items-center justify-center bg-black/30 p-6"
                onClick={closeCondaModal}
              >
                <motion.div
                  initial={{ scale: 0.94, y: 10 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="flex max-h-[88%] w-full max-w-[860px] flex-col overflow-hidden rounded-3xl bg-[var(--color-surface)] shadow-[var(--shadow-card-hover)]"
                  onClick={(e) => e.stopPropagation()}
                >
                  {/* 头部：图标 + 标题 + 一句话 + 重新扫描 / 关闭 */}
                  <div className="flex items-start gap-3.5 px-7 pt-6 pb-4">
                    <span className="flex h-[46px] w-[46px] shrink-0 items-center justify-center rounded-[14px] bg-[var(--color-primary-soft)] text-[var(--color-primary-dark)]">
                      <Terminal size={24} strokeWidth={1.8} />
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="text-xl font-bold leading-[1.35] tracking-[.2px]">conda 环境总览</div>
                      <div className="mt-0.5 text-[13px] leading-relaxed text-[var(--color-text-secondary)]">
                        本机的 conda 装在哪、有哪些 Python 环境、每个环境多大，都在这一页——
                        <b className="font-semibold text-[var(--color-text-main)]">不用打开庞大的 Anaconda Navigator</b>。
                      </div>
                    </div>
                    <button
                      onClick={() => void rescanCondaModal()}
                      disabled={condaBusy}
                      title="重新扫描"
                      className="flex h-[34px] w-[34px] shrink-0 items-center justify-center rounded-[10px] text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--color-bg)] hover:text-[var(--color-text-main)] disabled:opacity-50"
                    >
                      <RotateCcw size={17} />
                    </button>
                    <button
                      onClick={closeCondaModal}
                      disabled={condaPhase === "cleaning"}
                      title="关闭"
                      className="flex h-[34px] w-[34px] shrink-0 items-center justify-center rounded-[10px] text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--color-bg)] hover:text-[var(--color-text-main)] disabled:opacity-50"
                    >
                      <X size={18} />
                    </button>
                  </div>

                  {/* 概览：左合计 + 右各目录占用对比条 */}
                  <div className="mx-7 flex items-stretch gap-6 rounded-2xl bg-[var(--color-bg)] px-5 py-4">
                    <div className="min-w-0 flex-1">
                      <div className="text-2xl font-bold leading-tight tabular-nums">
                        {formatBytes(condaScan.envsTotalBytes)}
                      </div>
                      <div className="mt-0.5 text-[11.5px] text-[var(--color-text-secondary)]">
                        环境本体合计（不含包缓存）
                      </div>
                      <div className="mt-2.5 flex flex-wrap items-baseline gap-x-4 gap-y-1 text-[11.5px] text-[var(--color-text-secondary)]">
                        <span>
                          <b className="text-[13.5px] font-bold text-[var(--color-text-main)]">
                            {condaScan.envs.length}
                          </b>{" "}
                          个环境
                        </span>
                        <span>
                          <b className="text-[12.5px] font-bold text-[var(--color-text-main)]">
                            {condaScan.condaVersion || "—"}
                          </b>{" "}
                          conda 版本
                        </span>
                      </div>
                      <div className="mt-1 break-all text-[11.5px] text-[var(--color-text-secondary)]">
                        conda 位置：<span className="font-mono text-[11px]">{condaScan.condaPath}</span>
                      </div>
                    </div>
                    <div className="w-[46%] shrink-0">
                      <div className="flex items-baseline justify-between gap-2">
                        <span className="text-xs font-semibold">各目录占用对比</span>
                        <span className="text-[11px] text-[var(--color-text-secondary)]">条形越长占用越大</span>
                      </div>
                      <div className="mt-2 space-y-1.5">
                        {condaBars.map((b) => (
                          <div
                            key={b.key}
                            className="grid grid-cols-[132px_1fr_64px] items-center gap-2 text-[11.5px]"
                          >
                            <span className="flex items-center gap-1 overflow-hidden" title={b.name}>
                              <span className="truncate font-mono text-[11px]">{b.name}</span>
                              {b.tag && (
                                <span
                                  className={[
                                    "shrink-0 rounded-full px-1.5 py-px text-[10px] font-semibold",
                                    b.isPkgs
                                      ? "bg-[var(--color-warn-bg-strong)] text-[var(--color-warn-text)]"
                                      : "bg-[var(--color-tag-bg)] text-[var(--color-tag-text)]",
                                  ].join(" ")}
                                >
                                  {b.tag}
                                </span>
                              )}
                            </span>
                            <span className="h-2 overflow-hidden rounded-full bg-[var(--color-line)]">
                              <span
                                className="block h-full rounded-full"
                                style={{
                                  width: `${Math.max(2, Math.round((b.sizeBytes / condaBarMax) * 100))}%`,
                                  backgroundColor: b.isPkgs
                                    ? "var(--color-warn-gradient)"
                                    : "var(--color-primary)",
                                }}
                              />
                            </span>
                            <span className="text-right font-semibold tabular-nums">
                              {formatBytes(b.sizeBytes)}
                            </span>
                          </div>
                        ))}
                      </div>
                    </div>
                  </div>

                  {/* 环境列表 */}
                  <div className="mt-4 mb-2 flex flex-wrap items-baseline gap-2 px-7">
                    <span className="text-[13px] font-bold">环境列表（{condaScan.envs.length} 个）</span>
                    <span className="text-[11.5px] text-[var(--color-text-secondary)]">
                      点开看详情 · base 是 conda 自带的基础环境，一般别动
                    </span>
                  </div>

                  <div className="min-h-0 flex-1 overflow-y-auto px-7 pb-1.5">
                    {condaScan.envs.length === 0 && (
                      <div className="mb-2.5 rounded-[14px] bg-[var(--color-bg)] px-4 py-6 text-center text-xs text-[var(--color-text-secondary)]">
                        没有发现可列出的 conda 环境。
                      </div>
                    )}
                    {condaScan.envs.map((env) => {
                      const key = `env:${env.name}`;
                      const open = condaExpanded.has(key);
                      return (
                        <div
                          key={key}
                          className="mb-2.5 overflow-hidden rounded-[14px] bg-[var(--color-bg)] transition-shadow hover:shadow-[var(--shadow-card)]"
                        >
                          <button
                            onClick={() => toggleCondaExpanded(key)}
                            className="flex w-full items-center gap-3 py-2.5 pr-3 pl-3.5 text-left"
                          >
                            <span
                              className={[
                                "flex h-[34px] w-[34px] shrink-0 items-center justify-center rounded-[10px]",
                                env.isBase
                                  ? "bg-[var(--color-primary-soft)] text-[var(--color-primary-dark)]"
                                  : "bg-[var(--color-tag-bg)] text-[var(--color-tag-text)]",
                              ].join(" ")}
                            >
                              {env.isBase ? <Home size={18} /> : <Layers size={18} />}
                            </span>
                            <span className="min-w-0 flex-1">
                              <span className="flex flex-wrap items-center gap-1.5">
                                <span className="text-sm font-bold">{env.name}</span>
                                <span className="rounded-full bg-[var(--color-tag-bg)] px-2 py-px text-[10.5px] font-semibold text-[var(--color-tag-text)]">
                                  {env.isBase ? "基础环境" : "命名环境"}
                                </span>
                                {env.pythonVersion && (
                                  <span className="rounded-full bg-[var(--color-primary-soft)] px-2 py-px text-[10.5px] font-semibold text-[var(--color-primary-dark)]">
                                    Python {env.pythonVersion}
                                  </span>
                                )}
                                <span className="text-[11.5px] text-[var(--color-text-secondary)]">
                                  <b className="font-semibold text-[var(--color-text-main)]">{env.packageCount}</b>{" "}
                                  个包 ·{" "}
                                  <b className="font-semibold text-[var(--color-text-main)]">
                                    {formatBytes(env.sizeBytes)}
                                  </b>
                                </span>
                              </span>
                              <span className="mt-0.5 block truncate text-[11.5px] text-[var(--color-text-secondary)]">
                                最近改动 {fmtDate(env.lastChanged)} ·{" "}
                                <span className="font-mono text-[11px]">{env.path}</span>
                              </span>
                            </span>
                            <span className="flex w-[110px] shrink-0 items-center gap-2">
                              <span className="h-1.5 flex-1 overflow-hidden rounded-full bg-[var(--color-line)]">
                                <span
                                  className="block h-full rounded-full bg-[var(--color-primary)]"
                                  style={{
                                    width: `${Math.max(4, Math.round((env.sizeBytes / condaMaxEnvSize) * 100))}%`,
                                  }}
                                />
                              </span>
                              <ChevronDown
                                size={15}
                                className={[
                                  "shrink-0 text-[var(--color-text-secondary)] transition-transform",
                                  open ? "rotate-180" : "",
                                ].join(" ")}
                              />
                            </span>
                          </button>
                          {open && (
                            <div className="px-3 pb-3 pl-[60px]">
                              <div className="rounded-xl border border-[var(--color-line)] bg-[var(--color-surface)] px-3.5 py-3">
                                <div className="grid grid-cols-2 gap-x-5 gap-y-2 text-[11.5px]">
                                  <div>
                                    <div className="text-[var(--color-text-secondary)]">Python 版本</div>
                                    <div className="mt-0.5 font-semibold">{env.pythonVersion || "—"}</div>
                                  </div>
                                  <div>
                                    <div className="text-[var(--color-text-secondary)]">已安装包</div>
                                    <div className="mt-0.5 font-semibold">{env.packageCount} 个</div>
                                  </div>
                                  <div>
                                    <div className="text-[var(--color-text-secondary)]">最近改动</div>
                                    <div className="mt-0.5 font-semibold">
                                      {fmtDateTime(env.lastChanged)}
                                      {env.lastChanged > 0 ? `（${relTime(env.lastChanged)}）` : ""}
                                    </div>
                                  </div>
                                  <div>
                                    <div className="text-[var(--color-text-secondary)]">占用空间</div>
                                    <div className="mt-0.5 font-semibold">
                                      {formatBytes(env.sizeBytes)}（{env.fileCount.toLocaleString()} 个文件）
                                      {env.isBase ? "（不含包缓存）" : ""}
                                    </div>
                                  </div>
                                  <div className="col-span-2">
                                    <div className="text-[var(--color-text-secondary)]">目录</div>
                                    <div className="mt-0.5 break-all font-mono text-[11px]">{env.path}</div>
                                  </div>
                                </div>
                                <div className="mt-2.5 rounded-[10px] bg-[var(--color-bg)] px-3 py-2 text-[11.5px] leading-relaxed text-[var(--color-text-secondary)]">
                                  {env.isBase ? (
                                    "conda 自带的基础环境，conda 本身也装在这里。一般不建议删除；只有确实不用 conda 了才考虑卸载整个 miniconda。"
                                  ) : (
                                    <>
                                      用不上的环境可以在终端用 conda 官方命令删除：
                                      <code className="mx-1 rounded bg-[var(--color-line)] px-1 py-px font-mono text-[11px] text-[var(--color-text-main)]">
                                        {condaRemoveCmd(env.name)}
                                      </code>
                                      （我们不会替你删，也不会动里面的代码和项目）。
                                    </>
                                  )}
                                </div>
                                <div className="mt-2.5 flex flex-wrap items-center gap-2">
                                  <button
                                    onClick={() => void openInExplorer(env.path, true)}
                                    className="inline-flex items-center gap-1.5 rounded-[10px] border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-1.5 text-[11.5px] font-medium transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)]"
                                  >
                                    <FolderOpen size={13} />
                                    打开目录
                                  </button>
                                  {!env.isBase && (
                                    <button
                                      onClick={() => void copyCondaRemoveCmd(env.name)}
                                      className="inline-flex items-center gap-1.5 rounded-[10px] bg-[var(--color-primary-soft)] px-3 py-1.5 text-[11.5px] font-medium text-[var(--color-primary-dark)] transition-colors hover:bg-[var(--color-primary)] hover:text-white"
                                    >
                                      <Copy size={13} />
                                      {condaCopied === env.name ? "已复制" : "复制删除命令"}
                                    </button>
                                  )}
                                </div>
                              </div>
                            </div>
                          )}
                        </div>
                      );
                    })}

                    {/* 包缓存 pkgs（与环境硬链接共享；只清 conda 报告的可清项） */}
                    {(() => {
                      const pkgs = condaScan.pkgs;
                      if (!pkgs) return null;
                      const pOpen = condaExpanded.has("pkgs");
                      return (
                        <>
                          <div className="mt-4 mb-2 flex flex-wrap items-baseline gap-2">
                            <span className="text-[13px] font-bold">包缓存 pkgs（共享目录）</span>
                            <span className="text-[11.5px] text-[var(--color-text-secondary)]">
                              和环境硬链接共享，不能手删，只能交给 conda 官方命令
                            </span>
                          </div>
                          <div className="mb-2 overflow-hidden rounded-[14px] bg-[var(--color-bg)] transition-shadow hover:shadow-[var(--shadow-card)]">
                            <button
                              onClick={() => toggleCondaExpanded("pkgs")}
                              disabled={condaPhase === "cleaning"}
                              className="flex w-full items-center gap-3 py-2.5 pr-3 pl-3.5 text-left disabled:cursor-not-allowed"
                            >
                              <span className="flex h-[34px] w-[34px] shrink-0 items-center justify-center rounded-[10px] bg-[var(--color-warn-bg-strong)] text-[var(--color-warn-icon)]">
                                <Box size={18} />
                              </span>
                              <span className="min-w-0 flex-1">
                                <span className="flex flex-wrap items-center gap-1.5">
                                  <span className="text-sm font-bold">pkgs 包缓存</span>
                                  <span className="rounded-full bg-[var(--color-warn-bg-strong)] px-2 py-px text-[10.5px] font-semibold text-[var(--color-warn-text)]">
                                    只能官方清理
                                  </span>
                                  <span className="text-[11.5px] text-[var(--color-text-secondary)]">
                                    {pkgs.packageDirCount} 个包目录 ·{" "}
                                    <b className="font-semibold text-[var(--color-text-main)]">
                                      {formatBytes(pkgs.sizeBytes)}
                                    </b>
                                  </span>
                                </span>
                                <span className="mt-0.5 block truncate text-[11.5px] text-[var(--color-text-secondary)]">
                                  conda 报告可清{" "}
                                  <b className="font-semibold text-[var(--color-warn-text-strong)]">
                                    ≈ {formatBytes(pkgs.reclaimableBytes)}
                                  </b>{" "}
                                  · <span className="font-mono text-[11px]">{pkgs.path}</span>
                                </span>
                              </span>
                              <span className="flex w-[110px] shrink-0 items-center gap-2">
                                <span className="h-1.5 flex-1 overflow-hidden rounded-full bg-[var(--color-line)]">
                                  <span
                                    className="block h-full rounded-full bg-[var(--color-warn-gradient)]"
                                    style={{
                                      width: `${Math.max(4, Math.round((pkgs.sizeBytes / condaBarMax) * 100))}%`,
                                    }}
                                  />
                                </span>
                                <ChevronDown
                                  size={15}
                                  className={[
                                    "shrink-0 text-[var(--color-text-secondary)] transition-transform",
                                    pOpen ? "rotate-180" : "",
                                  ].join(" ")}
                                />
                              </span>
                            </button>
                            {pOpen && (
                              <div className="px-3 pb-3 pl-[60px]">
                                <div className="rounded-xl border border-[var(--color-line)] bg-[var(--color-surface)] px-3.5 py-3">
                                  <div className="text-[11.5px] leading-relaxed text-[var(--color-text-secondary)]">
                                    conda 自己报告的
                                    <b className="font-semibold text-[var(--color-text-main)]">可清项</b>
                                    （dry-run 只读估算）；其余 pkgs 内容正被在用环境引用，不会动：
                                  </div>
                                  <div className="mt-2 grid grid-cols-2 gap-2">
                                    <div className="rounded-[10px] bg-[var(--color-bg)] px-2.5 py-2">
                                      <div className="text-[11px] text-[var(--color-text-secondary)]">
                                        压缩包 tarballs · {pkgs.tarballCount} 个
                                      </div>
                                      <div className="mt-0.5 text-[12.5px] font-bold tabular-nums">
                                        {formatBytes(pkgs.tarballBytes)}
                                      </div>
                                    </div>
                                    <div className="rounded-[10px] bg-[var(--color-bg)] px-2.5 py-2">
                                      <div className="text-[11px] text-[var(--color-text-secondary)]">
                                        未使用的包 · {pkgs.packageCount} 个
                                      </div>
                                      <div className="mt-0.5 text-[12.5px] font-bold tabular-nums">
                                        {formatBytes(pkgs.packageBytes)}
                                      </div>
                                    </div>
                                    <div className="rounded-[10px] bg-[var(--color-bg)] px-2.5 py-2">
                                      <div className="text-[11px] text-[var(--color-text-secondary)]">索引缓存</div>
                                      <div className="mt-0.5 text-[12.5px] font-bold tabular-nums">
                                        {pkgs.indexCacheCount > 0 ? `${pkgs.indexCacheCount} 处` : "无"}
                                      </div>
                                    </div>
                                    <div className="rounded-[10px] bg-[var(--color-bg)] px-2.5 py-2">
                                      <div className="text-[11px] text-[var(--color-text-secondary)]">
                                        临时文件 / 日志
                                      </div>
                                      <div className="mt-0.5 text-[12.5px] font-bold tabular-nums">
                                        {pkgs.tempfileCount === 0 && pkgs.logfileCount === 0
                                          ? "无"
                                          : `${pkgs.tempfileCount} / ${pkgs.logfileCount}`}
                                      </div>
                                    </div>
                                  </div>
                                  {!pkgs.dryRunOk && pkgs.dryRunError && (
                                    <div className="mt-2 rounded-[10px] bg-[var(--color-warn-bg-strong)] px-3 py-2 text-[11.5px] leading-relaxed text-[var(--color-warn-text)]">
                                      conda 的 dry-run 估算没成功：{pkgs.dryRunError}
                                    </div>
                                  )}
                                  <div className="mt-2.5 flex flex-wrap items-center gap-3 rounded-xl bg-[var(--color-primary-soft)] px-3.5 py-2.5">
                                    <div className="min-w-0 flex-1 text-[11.5px] leading-relaxed">
                                      {pkgs.dryRunOk ? (
                                        <>
                                          预计可释放{" "}
                                          <b className="text-[13.5px] font-bold text-[var(--color-primary-dark)] tabular-nums">
                                            ≈ {formatBytes(pkgs.reclaimableBytes)}
                                          </b>
                                          <span className="text-[var(--color-text-secondary)]">
                                            （以清理后实际为准；可清的不多，可以攒多了再清）
                                          </span>
                                        </>
                                      ) : (
                                        <span className="text-[var(--color-text-secondary)]">
                                          只读估算没成功，暂时无法预估可释放量；可稍后重新扫描再试
                                        </span>
                                      )}
                                    </div>
                                    <button
                                      onClick={() => setCondaPhase("confirm")}
                                      disabled={condaBusy || !pkgs.dryRunOk}
                                      className="shrink-0 rounded-[10px] bg-[var(--color-primary)] px-4 py-2 text-xs font-semibold text-white transition-colors hover:bg-[var(--color-primary-dark)] disabled:cursor-not-allowed disabled:bg-[var(--color-tag-bg)] disabled:text-[var(--color-text-secondary)]"
                                    >
                                      用官方命令清理…
                                    </button>
                                  </div>
                                </div>
                              </div>
                            )}
                          </div>
                        </>
                      );
                    })()}

                  </div>

                  {condaError && (
                    <div className="mx-7 mt-1 mb-2 rounded-xl bg-[var(--color-warn-bg-strong)] px-4 py-2.5 text-xs leading-relaxed text-[var(--color-warn-text)]">
                      {condaError}
                    </div>
                  )}

                  <div className="flex items-center gap-3.5 border-t border-[var(--color-line)] bg-[var(--color-surface)] px-7 pt-3 pb-4">
                    <div className="flex min-w-0 flex-1 items-start gap-1.5 text-[11.5px] leading-relaxed text-[var(--color-text-secondary)]">
                      <ShieldCheck size={13} className="mt-0.5 shrink-0 text-[var(--color-primary)]" />
                      <span>
                        只读查看，不会自动删除任何环境；要删环境请用官方命令{" "}
                        <code className="rounded bg-[var(--color-bg)] px-1 py-px font-mono text-[11px] text-[var(--color-text-main)]">
                          conda env remove -n 名称
                        </code>
                        （在环境详情里可复制）。
                      </span>
                    </div>
                    <button
                      onClick={() => void openInExplorer(condaScan.baseDir, true)}
                      className="inline-flex h-[38px] shrink-0 items-center gap-1.5 whitespace-nowrap rounded-xl border border-[var(--color-line)] bg-[var(--color-surface)] px-3.5 text-xs font-medium transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)]"
                    >
                      <FolderOpen size={13} />
                      打开 conda 目录
                    </button>
                  </div>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* 高级 · conda 环境总览 · 清理中弹窗（居中弹窗，避免状态被长内容滚出视野） */}
          <AnimatePresence>
            {condaOpen && condaPhase === "cleaning" && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-40 flex items-center justify-center bg-black/30 p-6"
              >
                <motion.div
                  initial={{ scale: 0.94, y: 10 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="w-full max-w-md rounded-2xl bg-[var(--color-surface)] p-7 text-center shadow-[var(--shadow-card-hover)]"
                >
                  <Loader2 size={26} className="mx-auto animate-spin text-[var(--color-primary)]" />
                  <div className="mt-3 text-sm font-semibold">正在清理 conda 包缓存</div>
                  <div className="mt-1 text-xs leading-relaxed text-[var(--color-text-secondary)]">
                    正在运行 conda clean --all（官方命令，后台执行、不弹黑窗）；完成后会弹窗告知实际释放量……
                    <br />
                    已用时 {condaCleanElapsed} 秒
                  </div>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* 高级 · conda 环境总览 · 确认清理包缓存（只走官方命令） */}
          <AnimatePresence>
            {condaOpen && condaScan?.pkgs && condaPhase === "confirm" && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-40 flex items-center justify-center bg-black/30 p-6"
                onClick={() => setCondaPhase("ready")}
              >
                <motion.div
                  initial={{ scale: 0.94, y: 10 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="w-full max-w-[560px] rounded-2xl bg-[var(--color-surface)] p-7 shadow-[var(--shadow-card-hover)]"
                  onClick={(e) => e.stopPropagation()}
                >
                  <div className="flex items-center gap-3">
                    <span className="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl bg-[var(--color-primary-soft)] text-[var(--color-primary-dark)]">
                      <ShieldCheck size={22} />
                    </span>
                    <span className="min-w-0">
                      <span className="block text-lg font-semibold">确认用 conda 官方命令清理包缓存？</span>
                      <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                        预计可释放{" "}
                        <b className="text-[13px] text-[var(--color-primary-dark)]">
                          ≈ {formatBytes(condaScan.pkgs.reclaimableBytes)}
                        </b>
                      </span>
                    </span>
                  </div>

                  <div className="mt-[18px] space-y-3">
                    <div className="flex items-center gap-3.5 rounded-xl bg-[var(--color-bg)] px-4 py-3">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-[var(--color-primary)] text-sm font-bold text-white">
                        1
                      </span>
                      <span className="min-w-0 text-sm">
                        <span className="font-semibold">会运行本机 conda 的官方清理命令</span>
                        <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                          命令：conda clean --all（后台执行，不弹黑窗、不用管理员）
                        </span>
                      </span>
                    </div>
                    <div className="flex items-center gap-3.5 rounded-xl bg-[var(--color-bg)] px-4 py-3">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-[var(--color-primary)] text-sm font-bold text-white">
                        2
                      </span>
                      <span className="min-w-0 text-sm">
                        <span className="font-semibold">只清未使用的压缩包、未使用包与索引缓存</span>
                        <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                          不碰正在用的 Python 环境，也不会改你的代码和项目
                        </span>
                      </span>
                    </div>
                    <div className="flex items-center gap-3.5 rounded-xl bg-[var(--color-bg)] px-4 py-3">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-[var(--color-good-text)] text-sm font-bold text-white">
                        ✓
                      </span>
                      <span className="min-w-0 text-sm">
                        <span className="font-semibold">没有影响，以后装包时会按需重新下载</span>
                        <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                          通常几秒到几十秒；完成后会弹窗告诉你实际释放了多少
                        </span>
                      </span>
                    </div>
                  </div>

                  <div className="mt-3 rounded-[10px] bg-[var(--color-bg)] px-3.5 py-2.5 text-[11.5px] leading-relaxed text-[var(--color-text-secondary)]">
                    pkgs 目录共 {formatBytes(condaScan.pkgs.sizeBytes)}，但大部分与在用环境共享不会动；实际释放以 conda
                    清理结果为准。
                  </div>

                  <div className="mt-[22px] flex gap-3">
                    <button
                      onClick={() => setCondaPhase("ready")}
                      className="flex-1 rounded-xl border border-[var(--color-line)] py-3 text-sm font-medium transition-colors hover:bg-[var(--color-bg)]"
                    >
                      再想想
                    </button>
                    <button
                      onClick={() => void doCondaClean()}
                      className="flex-1 rounded-xl bg-[var(--color-primary)] py-3 text-sm font-semibold text-white transition-colors hover:bg-[var(--color-primary-dark)]"
                    >
                      我已了解，开始清理
                    </button>
                  </div>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* 高级 · conda 环境总览 · 清理完成弹窗 */}
          <AnimatePresence>
            {condaOpen && condaClean && condaPhase === "done" && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-40 flex items-center justify-center bg-black/30 p-6"
                onClick={() => setCondaPhase("ready")}
              >
                <motion.div
                  initial={{ scale: 0.9, y: 14 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="w-full max-w-lg rounded-2xl bg-[var(--color-surface)] p-8 text-center shadow-[var(--shadow-card-hover)]"
                  onClick={(e) => e.stopPropagation()}
                >
                  <div className="mx-auto flex h-20 w-20 items-center justify-center rounded-3xl bg-[var(--color-primary-soft)]">
                    <CheckCircle2 size={44} className="text-[var(--color-primary)]" />
                  </div>
                  <div className="mt-4 text-lg font-semibold">conda 包缓存清理完成</div>
                  <div className="mt-3 text-xs text-[var(--color-text-secondary)]">本次释放</div>
                  <div className="text-4xl font-bold text-[var(--color-primary-dark)]">
                    {formatBytes(condaClean.freed)}
                  </div>
                  <div className="mt-2 text-sm text-[var(--color-text-secondary)]">
                    pkgs 目录：{formatBytes(condaClean.pkgsBefore)} →{" "}
                    <b className="text-[var(--color-text-main)]">{formatBytes(condaClean.pkgsAfter)}</b>
                    （其余仍在被在用环境使用）
                  </div>
                  {stats && stats.totalRuns > 0 && (
                    <div className="mt-4 inline-flex items-center gap-1.5 rounded-full bg-[var(--color-warn-bg-strong)] px-4 py-1.5 text-xs text-[var(--color-warn-text-strong)]">
                      <ShieldCheck size={13} />
                      历史累计已释放 <b>{formatBytes(stats.totalFreed)}</b>
                    </div>
                  )}
                  <button
                    onClick={() => setCondaPhase("ready")}
                    className="mt-6 w-full rounded-xl bg-[var(--color-primary)] py-3 text-sm font-semibold text-white transition-colors hover:bg-[var(--color-primary-dark)]"
                  >
                    好的，收下了
                  </button>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* 高级 · 软件残留与数据盘点 · 扫描中弹窗 */}
          <AnimatePresence>
            {resOpen && resPhase === "scanning" && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-30 flex items-center justify-center bg-black/30 p-6"
              >
                <motion.div
                  initial={{ scale: 0.94, y: 10 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="w-full max-w-md rounded-2xl bg-[var(--color-surface)] p-7 text-center shadow-[var(--shadow-card-hover)]"
                >
                  <Loader2 size={26} className="mx-auto animate-spin text-[var(--color-primary)]" />
                  <div className="mt-3 text-sm font-semibold">正在扫描工具残留与 AppData 目录</div>
                  <div className="mt-1 text-xs leading-relaxed text-[var(--color-text-secondary)]">
                    只读统计每个目录的大小和最近写入时间；AppData 较大时可能要几十秒，请稍候……
                    <br />
                    已用时 {resScanElapsed} 秒
                  </div>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* 高级 · 软件残留与数据盘点 · 清理中弹窗（居中弹窗，避免状态被长列表滚出视野） */}
          <AnimatePresence>
            {resOpen && resPhase === "cleaning" && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-40 flex items-center justify-center bg-black/30 p-6"
              >
                <motion.div
                  initial={{ scale: 0.94, y: 10 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="w-full max-w-md rounded-2xl bg-[var(--color-surface)] p-7 text-center shadow-[var(--shadow-card-hover)]"
                >
                  <Loader2 size={26} className="mx-auto animate-spin text-[var(--color-primary)]" />
                  <div className="mt-3 text-sm font-semibold">正在清理所选的项目</div>
                  <div className="mt-1 text-xs leading-relaxed text-[var(--color-text-secondary)]">
                    永久删除、不进回收站；被占用的会跳过。请稍候，完成后会弹窗告知……
                    <br />
                    已用时 {resCleanElapsed} 秒
                  </div>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* 高级 · 软件残留与数据盘点 · 主弹窗（工具残留 / AppData 双 Tab） */}
          <AnimatePresence>
            {resOpen && toolScan && appInv && resPhase !== "idle" && resPhase !== "scanning" && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-30 flex items-center justify-center bg-black/30 p-6"
                onClick={closeResidueModal}
              >
                <motion.div
                  initial={{ scale: 0.94, y: 10 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="flex max-h-[88%] w-full max-w-[860px] flex-col overflow-hidden rounded-3xl bg-[var(--color-surface)] shadow-[var(--shadow-card-hover)]"
                  onClick={(e) => e.stopPropagation()}
                >
                  {/* 头部：图标 + 标题 + 一句话 + 重新扫描 / 关闭 */}
                  <div className="flex items-start gap-3.5 px-7 pt-6 pb-4">
                    <span className="flex h-[46px] w-[46px] shrink-0 items-center justify-center rounded-[14px] bg-[var(--color-primary-soft)] text-[var(--color-primary-dark)]">
                      <Layers size={24} strokeWidth={1.8} />
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="text-xl font-bold leading-[1.35] tracking-[.2px]">软件残留与数据盘点</div>
                      <div className="mt-0.5 text-[13px] leading-relaxed text-[var(--color-text-secondary)]">
                        不判断“已卸载”，只把看到的事实列出来 ——{" "}
                        <b className="font-semibold text-[var(--color-text-main)]">
                          大小、最近写入、归属、可能的后果
                        </b>
                        ；勾选后再二次确认清理。
                      </div>
                    </div>
                    <button
                      onClick={() => void startResidueScan()}
                      disabled={resModalBusy}
                      title="重新扫描"
                      className="flex h-[34px] w-[34px] shrink-0 items-center justify-center rounded-[10px] text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--color-bg)] hover:text-[var(--color-text-main)] disabled:opacity-50"
                    >
                      <RotateCcw size={17} />
                    </button>
                    <button
                      onClick={closeResidueModal}
                      disabled={resModalBusy}
                      title="关闭"
                      className="flex h-[34px] w-[34px] shrink-0 items-center justify-center rounded-[10px] text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--color-bg)] hover:text-[var(--color-text-main)] disabled:opacity-50"
                    >
                      <X size={18} />
                    </button>
                  </div>

                  {/* 双 Tab 切换 */}
                  <div
                    role="tablist"
                    className="mx-7 inline-flex gap-1 self-start rounded-xl bg-[var(--color-bg)] p-1"
                  >
                    <button
                      role="tab"
                      aria-selected={resTab === "tool"}
                      onClick={() => setResTab("tool")}
                      className={[
                        "inline-flex items-center gap-1.5 rounded-[9px] px-3.5 py-[7px] text-[12.5px] transition-colors",
                        resTab === "tool"
                          ? "bg-[var(--color-surface)] font-semibold text-[var(--color-text-main)] shadow-[var(--shadow-card)]"
                          : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-main)]",
                      ].join(" ")}
                    >
                      工具缓存与残留
                      <span className="text-[11px] font-normal text-[var(--color-text-secondary)]">
                        {toolScan.totalCount} 项 · {formatBytes(toolScan.totalSize)}
                      </span>
                    </button>
                    <button
                      role="tab"
                      aria-selected={resTab === "appdata"}
                      onClick={() => setResTab("appdata")}
                      className={[
                        "inline-flex items-center gap-1.5 rounded-[9px] px-3.5 py-[7px] text-[12.5px] transition-colors",
                        resTab === "appdata"
                          ? "bg-[var(--color-surface)] font-semibold text-[var(--color-text-main)] shadow-[var(--shadow-card)]"
                          : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-main)]",
                      ].join(" ")}
                    >
                      AppData 目录盘点
                      <span className="text-[11px] font-normal text-[var(--color-text-secondary)]">
                        {appInv.totalCount} 个 · {formatBytes(appInv.totalSize)}
                      </span>
                    </button>
                  </div>

                  <div className="min-h-0 flex-1 overflow-y-auto px-7 pb-2.5 pt-1.5">
                    {/* Tab A：工具缓存与残留 */}
                    {resTab === "tool" &&
                      (toolScan.items.length === 0 ? (
                        <div className="mt-3 rounded-xl bg-[var(--color-bg)] px-4 py-8 text-center text-xs text-[var(--color-text-secondary)]">
                          没有发现工具残留缓存。
                        </div>
                      ) : (
                        (["cache", "data"] as const).map((grp) => {
                          const list = toolScan.items.filter((it) => it.group === grp);
                          if (list.length === 0) return null;
                          const ids = list.map((it) => toolItemKey(it));
                          const groupSize = list.reduce((s, it) => s + it.sizeBytes, 0);
                          const allOn = ids.length > 0 && ids.every((id) => resChecked.has(id));
                          return (
                            <div key={grp} className="mt-3.5 first:mt-1">
                              <div className="mb-2 flex flex-wrap items-center gap-2">
                                <span className="text-[12.5px] font-bold">
                                  {grp === "cache" ? "可再生缓存" : "任务 / 历史 / 应用数据"}
                                </span>
                                <span className="text-[11.5px] text-[var(--color-text-secondary)]">
                                  {list.length} 项 · {formatBytes(groupSize)} ·{" "}
                                  {grp === "cache"
                                    ? "删了会按需重新下载"
                                    : "删了会话就没了，默认不勾"}
                                </span>
                                <button
                                  onClick={() => toggleResidueIds(ids)}
                                  disabled={resModalBusy}
                                  className="ml-auto rounded px-1 py-0.5 text-[11.5px] font-medium text-[var(--color-primary-dark)] underline underline-offset-2 transition-colors hover:text-[var(--color-primary)] disabled:opacity-50"
                                >
                                  {allOn ? "取消本组" : "全选本组"}
                                </button>
                              </div>
                              {list.map((it) => {
                                const id = toolItemKey(it);
                                const on = resChecked.has(id);
                                const open = resExpanded.has(id);
                                const riskPill =
                                  it.risk === "skills"
                                    ? "含自写 skills 风险"
                                    : it.risk === "profile"
                                      ? "含登录态风险"
                                      : grp === "data"
                                        ? it.id === "data-opencode"
                                          ? "删了历史任务就没了"
                                          : it.id === "data-codex-home"
                                            ? "删了历史会话就没了"
                                            : it.risk === "history"
                                              ? "含历史数据"
                                              : "含历史/配置"
                                        : "";
                                return (
                                  <div
                                    key={id}
                                    className={[
                                      "mb-2.5 rounded-[14px] border-[1.5px] transition-colors",
                                      on
                                        ? "border-[var(--color-primary)]"
                                        : "border-transparent bg-[var(--color-bg)] hover:shadow-[var(--shadow-card)]",
                                    ].join(" ")}
                                    style={
                                      on
                                        ? {
                                            backgroundColor:
                                              "color-mix(in srgb, var(--color-primary-soft) 42%, var(--color-surface))",
                                          }
                                        : undefined
                                    }
                                  >
                                    <div className="flex items-center gap-3 py-2.5 pr-2.5 pl-3.5">
                                      <TriCheckbox
                                        checked={on}
                                        indeterminate={false}
                                        disabled={resModalBusy}
                                        onChange={() => toggleResidueId(id)}
                                        label={`选择 ${it.name}`}
                                      />
                                      <button
                                        onClick={() => toggleResidueExpand(id)}
                                        className="flex min-w-0 flex-1 flex-col text-left"
                                      >
                                        <span className="flex flex-wrap items-center gap-1.5">
                                          <span className="text-sm font-bold">{it.name}</span>
                                          <span className="rounded-full bg-[var(--color-primary-soft)] px-[7px] py-px text-[10.5px] font-semibold text-[var(--color-primary-dark)]">
                                            {it.tool}
                                          </span>
                                          {riskPill && (
                                            <span className="rounded-full bg-[var(--color-warn-bg-strong)] px-[7px] py-px text-[10.5px] font-semibold text-[var(--color-warn-text)]">
                                              {riskPill}
                                            </span>
                                          )}
                                        </span>
                                        <span className="mt-0.5 flex flex-wrap items-center gap-1.5 text-[11.5px] text-[var(--color-text-secondary)]">
                                          <code className="font-mono text-[11.5px]">{it.displayPath}</code>· 最近写入{" "}
                                          {fmtDate(it.lastWrite)}
                                        </span>
                                      </button>
                                      <span className="shrink-0 whitespace-nowrap text-[13.5px] font-bold tabular-nums">
                                        {formatBytes(it.sizeBytes)}
                                      </span>
                                      <button
                                        onClick={() => void openInExplorer(it.path, true)}
                                        title="打开位置"
                                        className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--color-line)]/50 hover:text-[var(--color-primary-dark)]"
                                      >
                                        <FolderOpen size={14} />
                                      </button>
                                      <button
                                        onClick={() => toggleResidueExpand(id)}
                                        title={open ? "收起详情" : "展开详情"}
                                        className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--color-line)]/50 hover:text-[var(--color-text-main)]"
                                      >
                                        <ChevronDown
                                          size={15}
                                          className={[
                                            "transition-transform",
                                            open ? "rotate-180" : "",
                                          ].join(" ")}
                                        />
                                      </button>
                                    </div>
                                    {open && (
                                      <div className="px-3 pb-3 pl-[46px]">
                                        <div className="rounded-xl border border-[var(--color-line)] bg-[var(--color-surface)] px-3.5 py-3">
                                          <div className="text-xs leading-relaxed text-[var(--color-text-secondary)]">
                                            {it.description}
                                          </div>
                                          {it.warn && (
                                            <div className="mt-2 rounded-[10px] bg-[var(--color-warn-bg-strong)] px-3 py-2 text-[11.5px] leading-relaxed text-[var(--color-warn-text)]">
                                              {it.warn}
                                            </div>
                                          )}
                                          <div className="mt-2.5">
                                            <button
                                              onClick={() => void openInExplorer(it.path, true)}
                                              className="inline-flex items-center gap-1.5 rounded-[10px] border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-1.5 text-[11.5px] font-medium transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)]"
                                            >
                                              <FolderOpen size={13} />
                                              打开位置看看
                                            </button>
                                          </div>
                                        </div>
                                      </div>
                                    )}
                                  </div>
                                );
                              })}
                            </div>
                          );
                        })
                      ))}

                    {/* Tab B：AppData 目录盘点 */}
                    {resTab === "appdata" && (
                      <>
                        <div className="mt-3 mb-2 flex flex-wrap items-center gap-2">
                          <input
                            value={adSearch}
                            onChange={(e) => setAdSearch(e.target.value)}
                            placeholder="搜索软件、目录名或路径…"
                            className="min-w-[180px] flex-1 rounded-[10px] border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-1.5 text-xs text-[var(--color-text-main)] outline-none placeholder:text-[var(--color-text-secondary)] focus:border-[var(--color-primary)]"
                          />
                          {adFilterChips.map(({ key, label }) => (
                            <button
                              key={key}
                              onClick={() => setAdFilter(key)}
                              className={[
                                "rounded-full border px-2.5 py-1 text-[11px] font-medium transition-colors",
                                adFilter === key
                                  ? "border-[var(--color-primary)] bg-[var(--color-primary)] text-white"
                                  : "border-[var(--color-line)] bg-transparent text-[var(--color-text-secondary)] hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)]",
                              ].join(" ")}
                            >
                              {label}
                            </button>
                          ))}
                          <button
                            onClick={() => toggleResidueIds(visibleSelectableAppIds)}
                            disabled={resModalBusy || visibleSelectableAppIds.length === 0}
                            className="ml-auto rounded-[10px] border border-[var(--color-line)] px-2.5 py-1 text-[11px] font-medium transition-colors hover:border-[var(--color-primary)] hover:text-[var(--color-primary-dark)] disabled:opacity-50"
                          >
                            {allVisibleAppSelected ? "取消全选" : "全选当前"}
                          </button>
                        </div>
                        <div className="mb-2 mt-0.5 text-[11.5px] leading-relaxed text-[var(--color-text-secondary)]">
                          <b className="font-semibold text-[var(--color-text-main)]">全部显示</b>
                          、按软件分组（默认按占用从大到小）。「找到/未找到安装记录」只陈述扫描到的事实，不代表一定已卸载；系统与聊天数据（微信、QQ、钉钉…）不提供删除，请到软件内清理。
                          {EMPTY_ROOT_ENABLED && (
                            <>
                              <br />
                              <b className="font-semibold text-[var(--color-text-main)]">整根空壳</b>
                              （整棵目录 0 个文件、已 ≥7 天未动）的软件根目录也会列出并标注；删了不释放空间、只图整洁。程序更新器 / 系统占位的空目录已自动排除。
                            </>
                          )}
                        </div>

                        {visibleAppGroups.length === 0 ? (
                          <div className="rounded-xl bg-[var(--color-bg)] px-4 py-8 text-center text-xs text-[var(--color-text-secondary)]">
                            没有匹配的目录，换个关键词或筛选试试。
                          </div>
                        ) : (
                          visibleAppGroups.map((g) => {
                            const gOpen = resExpandedGroups.has(g.key);
                            const shownDirs =
                              EMPTY_ROOT_ENABLED && adFilter === "empty"
                                ? g.dirs.filter((d) => d.rootState === "empty")
                                : g.dirs;
                            const groupAllEmpty =
                              EMPTY_ROOT_ENABLED &&
                              g.dirs.length > 0 &&
                              g.dirs.every((d) => d.rootState === "empty");
                            const selectable = shownDirs.filter((d) => d.category !== "locked");
                            const groupIds = selectable.map((d) => appDirKey(d));
                            const pickedCount = groupIds.filter((id) => resChecked.has(id)).length;
                            const allPicked = groupIds.length > 0 && pickedCount === groupIds.length;
                            const somePicked = pickedCount > 0 && pickedCount < groupIds.length;
                            const shownSize = shownDirs.reduce((s, d) => s + d.sizeBytes, 0);
                            const noteText =
                              g.category === "locked"
                                ? g.lockedReason === "chat"
                                  ? "含聊天记录与个人文件。请到对应软件的「设置 → 存储空间」里清理；这里不提供删除。"
                                  : "系统或厂商共用数据，删了会影响系统/Office/账户登录等；不提供删除。"
                                : groupAllEmpty
                                  ? "空壳根目录：整棵目录只有空文件夹、0 个文件。删了不释放空间，只图整洁；有些软件只是暂时没用这个目录，删后可能被重建——拿不准先点开看看。"
                                  : g.category === "in_use"
                                    ? g.key === "jianyingpro"
                                      ? "⚠ 剪映的数据目录很大，可能混着草稿/素材/缓存；草稿位置因版本而异，删前务必点开确认（草稿丢了找不回来）。"
                                      : g.key === "jetbrains"
                                        ? "⚠ 软件还在用：删了会重置 IDE 配置/索引；要清缓存建议用 IDE 自带的清理或只删 cache 子目录。"
                                        : "⚠ 软件还在用：删了会重置登录状态与本地配置/缓存；拿不准先打开看看。"
                                    : "未找到安装记录，不代表一定已卸载（可能是绿色版或跨系统留存）；拿不准先打开看看，或干脆别勾。";
                            const noteCls =
                              g.category === "in_use" && !groupAllEmpty
                                ? "border-transparent bg-[var(--color-warn-bg-strong)] text-[var(--color-warn-text)]"
                                : "border-[var(--color-line)] bg-[var(--color-surface)] text-[var(--color-text-secondary)]";
                            return (
                              <div
                                key={g.key}
                                className="mb-2.5 overflow-hidden rounded-[14px] border-[1.5px] border-transparent bg-[var(--color-bg)] transition-shadow hover:shadow-[var(--shadow-card)]"
                              >
                                <div className="flex items-center gap-2.5 py-2.5 pr-2.5 pl-3">
                                  {g.category === "locked" ? (
                                    <span
                                      title="不提供删除"
                                      className="flex h-5 w-5 shrink-0 items-center justify-center rounded-md bg-[var(--color-tag-bg)] text-[var(--color-text-secondary)]"
                                    >
                                      <Lock size={11} />
                                    </span>
                                  ) : (
                                    <TriCheckbox
                                      checked={allPicked}
                                      indeterminate={somePicked}
                                      disabled={resModalBusy}
                                      onChange={() => toggleResidueIds(groupIds)}
                                      label={`选择 ${g.software} 全部目录`}
                                    />
                                  )}
                                  <button
                                    onClick={() => toggleResidueGroupExpand(g.key)}
                                    className="flex min-w-0 flex-1 flex-col text-left"
                                  >
                                    <span className="flex flex-wrap items-center gap-1.5">
                                      <span className="text-sm font-bold">{g.software}</span>
                                      {g.category === "locked" ? (
                                        g.lockedReason === "chat" ? (
                                          <span className="rounded-full bg-[var(--color-danger-bg-soft)] px-[7px] py-px text-[10.5px] font-semibold text-[var(--color-danger-text)]">
                                            含聊天数据 · 不提供删除
                                          </span>
                                        ) : (
                                          <span className="rounded-full bg-[var(--color-tag-bg)] px-[7px] py-px text-[10.5px] font-semibold text-[var(--color-tag-text)]">
                                            系统 / 厂商共用 · 不提供删除
                                          </span>
                                        )
                                      ) : g.category === "in_use" ? (
                                        <span className="rounded-full bg-[var(--color-tag-cyan-bg)] px-[7px] py-px text-[10.5px] font-semibold text-[var(--color-tag-cyan-text)]">
                                          在用软件 · 找到安装记录
                                        </span>
                                      ) : (
                                        <span className="rounded-full bg-[var(--color-warn-bg-strong)] px-[7px] py-px text-[10.5px] font-semibold text-[var(--color-warn-text)]">
                                          未找到安装记录
                                        </span>
                                      )}
                                      {groupAllEmpty && (
                                        <span className="rounded-full bg-[var(--color-tag-bg)] px-[7px] py-px text-[10.5px] font-semibold text-[var(--color-tag-text)]">
                                          整根空壳 · 0 文件
                                        </span>
                                      )}
                                    </span>
                                    <span className="mt-px text-[11.5px] text-[var(--color-text-secondary)]">
                                      {shownDirs.length} 个目录 · 例：{shownDirs[0].relPath}
                                      {shownDirs.length > 1 ? " 等" : ""}
                                    </span>
                                  </button>
                                  <span className="shrink-0 whitespace-nowrap text-[13px] font-bold tabular-nums">
                                    {formatBytes(shownSize)}
                                  </span>
                                  <button
                                    onClick={() => toggleResidueGroupExpand(g.key)}
                                    title={gOpen ? "收起目录" : "展开目录"}
                                    className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--color-line)]/50 hover:text-[var(--color-text-main)]"
                                  >
                                    <ChevronDown
                                      size={15}
                                      className={[
                                        "transition-transform",
                                        gOpen ? "rotate-180" : "",
                                      ].join(" ")}
                                    />
                                  </button>
                                </div>
                                {gOpen && (
                                  <div className="px-3 pb-2.5 pl-[42px]">
                                    <div
                                      className={[
                                        "mb-2 rounded-[10px] border px-2.5 py-2 text-[11.5px] leading-relaxed",
                                        noteCls,
                                      ].join(" ")}
                                    >
                                      {noteText}
                                    </div>
                                    {shownDirs.map((d) => {
                                      const id = appDirKey(d);
                                      const locked = d.category === "locked";
                                      const on = !locked && resChecked.has(id);
                                      return (
                                        <div
                                          key={id}
                                          className={[
                                            "flex items-center gap-2.5 rounded-[10px] px-2.5 py-[7px] transition-colors",
                                            on ? "" : "hover:bg-[var(--color-line)]/40",
                                          ].join(" ")}
                                          style={
                                            on
                                              ? {
                                                  backgroundColor:
                                                    "color-mix(in srgb, var(--color-primary-soft) 42%, var(--color-surface))",
                                                }
                                              : undefined
                                          }
                                        >
                                          {locked ? (
                                            <span
                                              title="不提供删除"
                                              className="flex h-5 w-5 shrink-0 items-center justify-center rounded-md bg-[var(--color-tag-bg)] text-[var(--color-text-secondary)]"
                                            >
                                              <Lock size={11} />
                                            </span>
                                          ) : (
                                            <TriCheckbox
                                              checked={on}
                                              indeterminate={false}
                                              disabled={resModalBusy}
                                              onChange={() => toggleResidueId(id)}
                                              label={`选择 ${d.relPath}`}
                                            />
                                          )}
                                          <span className="flex min-w-0 flex-1 flex-col gap-px">
                                            <code className="break-all font-mono text-xs text-[var(--color-text-main)]">
                                              {d.relPath}
                                            </code>
                                            <span className="text-[11px] text-[var(--color-text-secondary)]">
                                              最近写入 {fmtDate(d.lastWrite)}
                                              {EMPTY_ROOT_ENABLED && d.rootState === "empty" ? " · 0 文件" : ""}
                                            </span>
                                          </span>
                                          <span className="shrink-0 whitespace-nowrap text-xs font-semibold tabular-nums">
                                            {formatBytes(d.sizeBytes)}
                                          </span>
                                          <button
                                            onClick={() => void openInExplorer(d.path, true)}
                                            title="打开位置"
                                            className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--color-line)]/50 hover:text-[var(--color-primary-dark)]"
                                          >
                                            <FolderOpen size={14} />
                                          </button>
                                        </div>
                                      );
                                    })}
                                  </div>
                                )}
                              </div>
                            );
                          })
                        )}
                      </>
                    )}
                  </div>
                  {resError && resPhase !== "cleaning" && (
                    <div className="mx-7 mt-1 mb-2 rounded-xl bg-[var(--color-warn-bg-strong)] px-4 py-2.5 text-xs leading-relaxed text-[var(--color-warn-text)]">
                      {resError}
                    </div>
                  )}

                  {/* 底栏：已选汇总 + 信任说明 + 清理按钮 */}
                  <div className="flex items-center gap-3.5 border-t border-[var(--color-line)] bg-[var(--color-surface)] px-7 pt-3 pb-4">
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-baseline gap-1.5 text-[13px] text-[var(--color-text-secondary)]">
                        {residueSelected.length > 0 ? (
                          <>
                            已选{" "}
                            <b className="text-[14.5px] font-bold text-[var(--color-text-main)] tabular-nums">
                              {residueSelected.length}
                            </b>{" "}
                            项 ·{" "}
                            <b className="text-[14.5px] font-bold text-[var(--color-text-main)] tabular-nums">
                              {formatBytes(residueSelectedSize)}
                            </b>
                            {!resModalBusy && (
                              <button
                                onClick={() => setResChecked(new Set())}
                                className="ml-1 rounded px-1 py-0.5 text-[11.5px] font-medium text-[var(--color-primary-dark)] underline underline-offset-2 transition-colors hover:text-[var(--color-primary)]"
                              >
                                清空选择
                              </button>
                            )}
                          </>
                        ) : (
                          "勾选你要清理的项（默认都不勾）"
                        )}
                      </div>
                      <div className="mt-1 flex items-center gap-1.5 text-[11.5px] leading-relaxed text-[var(--color-text-secondary)]">
                        <ShieldCheck size={13} className="shrink-0 text-[var(--color-primary)]" />
                        只列事实，不判断“已卸载”；删除不进回收站，拿不准先点开目录看看。
                      </div>
                    </div>
                    <button
                      onClick={() => setResPhase("confirm")}
                      disabled={residueSelected.length === 0 || resModalBusy}
                      className="inline-flex h-[42px] shrink-0 items-center gap-1.5 whitespace-nowrap rounded-xl border border-[var(--color-danger-border)] bg-[var(--color-danger-bg-soft)] px-[18px] text-[13.5px] font-semibold text-[var(--color-danger-text)] transition-colors hover:bg-[var(--color-danger-bg)] disabled:cursor-not-allowed disabled:border-transparent disabled:bg-[var(--color-tag-bg)] disabled:text-[var(--color-text-secondary)] disabled:opacity-80"
                    >
                      清理所选…{residueSelected.length > 0 ? `（${residueSelected.length}）` : ""}
                    </button>
                  </div>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* 高级 · 软件残留与数据盘点 · 确认永久删除弹窗 */}
          <AnimatePresence>
            {resOpen && resPhase === "confirm" && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-40 flex items-center justify-center bg-black/30 p-6"
                onClick={() => setResPhase("ready")}
              >
                <motion.div
                  initial={{ scale: 0.94, y: 10 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="max-h-[88%] w-full max-w-[560px] overflow-y-auto rounded-2xl bg-[var(--color-surface)] p-7 shadow-[var(--shadow-card-hover)]"
                  onClick={(e) => e.stopPropagation()}
                >
                  <div className="flex items-center gap-3">
                    <span className="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl bg-[var(--color-danger-bg-soft)] text-[var(--color-danger-text)]">
                      <AlertTriangle size={22} />
                    </span>
                    <span className="min-w-0">
                      <span className="block text-lg font-semibold">
                        确认永久删除所选的 {residueSelected.length} 项？
                      </span>
                      <span className="mt-0.5 block text-xs text-[var(--color-text-secondary)]">
                        共{" "}
                        <b className="text-[13px] text-[var(--color-danger-text)]">
                          {formatBytes(residueSelectedSize)}
                        </b>{" "}
                        · 不进回收站，删了找不回来
                      </span>
                    </span>
                  </div>

                  <div className="mt-3.5 max-h-[150px] overflow-y-auto rounded-xl bg-[var(--color-bg)] px-3.5 py-2.5">
                    {residueSelected.map((m) => (
                      <div key={m.id} className="flex items-baseline gap-2.5 py-[3px] text-xs">
                        <code className="min-w-0 flex-1 break-all font-mono text-[11.5px]">{m.label}</code>
                        <span className="shrink-0 tabular-nums text-[var(--color-text-secondary)]">
                          {formatBytes(m.sizeBytes)}
                        </span>
                      </div>
                    ))}
                  </div>

                  <div className="mt-3 space-y-2">
                    {residueWarnCounts.data > 0 && (
                      <div className="rounded-xl bg-[var(--color-danger-bg-soft)] px-3.5 py-2.5 text-xs leading-relaxed text-[var(--color-danger-text)]">
                        ⚠ 含 <b>任务 / 历史数据 {residueWarnCounts.data} 项</b> —— 删了原历史任务 / 会话就找不回来了。
                      </div>
                    )}
                    {residueWarnCounts.skills > 0 && (
                      <div className="rounded-xl bg-[var(--color-danger-bg-soft)] px-3.5 py-2.5 text-xs leading-relaxed text-[var(--color-danger-text)]">
                        ⚠ 含 <b>自写 skills 风险 {residueWarnCounts.skills} 项</b> —— 删前请确认里面没有你自己写的技能。
                      </div>
                    )}
                    {residueWarnCounts.profile > 0 && (
                      <div className="rounded-xl bg-[var(--color-danger-bg-soft)] px-3.5 py-2.5 text-xs leading-relaxed text-[var(--color-danger-text)]">
                        ⚠ 含 <b>登录态风险 {residueWarnCounts.profile} 项</b> —— 删了可能要重新登录。
                      </div>
                    )}
                    {residueWarnCounts.inuse > 0 && (
                      <div className="rounded-xl bg-[var(--color-danger-bg-soft)] px-3.5 py-2.5 text-xs leading-relaxed text-[var(--color-danger-text)]">
                        ⚠ 含 <b>在用软件数据 {residueWarnCounts.inuse} 项</b> —— 删了会重置软件配置 / 登录状态。
                      </div>
                    )}
                    {residueWarnCounts.cache > 0 && (
                      <div className="rounded-[10px] bg-[var(--color-bg)] px-3 py-2 text-[11.5px] leading-relaxed text-[var(--color-text-secondary)]">
                        其中可再生缓存 {residueWarnCounts.cache} 项：删了下次用到时会按需重新下载。
                      </div>
                    )}
                    {EMPTY_ROOT_ENABLED && residueWarnCounts.empty > 0 && (
                      <div className="rounded-[10px] bg-[var(--color-bg)] px-3 py-2 text-[11.5px] leading-relaxed text-[var(--color-text-secondary)]">
                        其中整根空壳目录 {residueWarnCounts.empty} 项：整棵目录 0 个文件，删了不释放空间，只图整洁。
                      </div>
                    )}
                  </div>
                  <div className="mt-3 text-[11.5px] leading-relaxed text-[var(--color-text-secondary)]">
                    如果你不确定，先取消并点开目录看看；拿不准就别勾。删除后不会自动备份。
                  </div>

                  <div className="mt-[22px] flex gap-3">
                    <button
                      onClick={() => setResPhase("ready")}
                      className="flex-1 rounded-xl border border-[var(--color-line)] py-3 text-sm font-medium transition-colors hover:bg-[var(--color-bg)]"
                    >
                      先不删（再想想）
                    </button>
                    <button
                      onClick={() => void doResidueClean()}
                      className="flex-1 rounded-xl bg-[var(--color-danger)] py-3 text-sm font-semibold text-white transition-colors hover:bg-[var(--color-danger-dark)]"
                    >
                      我已确认，永久删除
                    </button>
                  </div>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

          {/* 高级 · 软件残留与数据盘点 · 清理完成弹窗 */}
          <AnimatePresence>
            {resOpen && resPhase === "done" && resClean && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute inset-0 z-40 flex items-center justify-center bg-black/30 p-6"
                onClick={() => void finishResidueDone()}
              >
                <motion.div
                  initial={{ scale: 0.9, y: 14 }}
                  animate={{ scale: 1, y: 0 }}
                  exit={{ scale: 0.94, y: 10 }}
                  className="w-full max-w-lg rounded-2xl bg-[var(--color-surface)] p-8 text-center shadow-[var(--shadow-card-hover)]"
                  onClick={(e) => e.stopPropagation()}
                >
                  <div className="mx-auto flex h-20 w-20 items-center justify-center rounded-3xl bg-[var(--color-primary-soft)]">
                    <CheckCircle2 size={44} className="text-[var(--color-primary)]" />
                  </div>
                  <div className="mt-4 text-lg font-semibold">已清理所选的项目</div>
                  <div className="mt-3 text-xs text-[var(--color-text-secondary)]">本次释放</div>
                  <div className="text-4xl font-bold text-[var(--color-primary-dark)]">
                    {formatBytes(resClean.freed)}
                  </div>
                  <div className="mt-2 text-sm text-[var(--color-text-secondary)]">
                    删除 {resClean.removed} 项 · 跳过 {resClean.skipped} 个被占用的目录
                  </div>
                  {resClean.removed === 0 && resClean.freed === 0 && (
                    <div className="mt-4 rounded-xl bg-[var(--color-bg)] px-4 py-3 text-left text-xs leading-relaxed text-[var(--color-text-secondary)]">
                      没有删除任何项（可能文件正被占用或已不存在），没有可释放的空间。
                    </div>
                  )}
                  {EMPTY_ROOT_ENABLED && resClean.freed === 0 && resClean.removed > 0 && (
                    <div className="mt-4 rounded-xl bg-[var(--color-bg)] px-4 py-3 text-left text-xs leading-relaxed text-[var(--color-text-secondary)]">
                      本次删的是整根空壳目录（0 文件），不释放空间，只图整洁。
                    </div>
                  )}
                  {resClean.errors.length > 0 && (
                    <div className="mt-4 rounded-xl bg-[var(--color-warn-bg-strong)] px-4 py-3 text-left text-xs leading-relaxed text-[var(--color-warn-text)]">
                      {resClean.errors.join("；")}
                    </div>
                  )}
                  {stats && stats.totalRuns > 0 && (
                    <div className="mt-4 inline-flex items-center gap-1.5 rounded-full bg-[var(--color-warn-bg-strong)] px-4 py-1.5 text-xs text-[var(--color-warn-text-strong)]">
                      <ShieldCheck size={13} />
                      历史累计已释放 <b>{formatBytes(stats.totalFreed)}</b>
                    </div>
                  )}
                  <button
                    onClick={() => void finishResidueDone()}
                    className="mt-6 w-full rounded-xl bg-[var(--color-primary)] py-3 text-sm font-semibold text-white transition-colors hover:bg-[var(--color-primary-dark)]"
                  >
                    好的，收下了
                  </button>
                </motion.div>
              </motion.div>
            )}
          </AnimatePresence>

        </>
      )}
    </div>
  );
}

function ItemCard({
  item,
  checked,
  onToggle,
}: {
  item: CleanupItem;
  checked: boolean;
  onToggle: (id: string) => void;
}) {
  const caution = item.safety === "caution";
  const [expanded, setExpanded] = useState(false);
  return (
    <div
      className={[
        "rounded-2xl bg-[var(--color-surface)] p-4 shadow-[var(--shadow-card)] transition-shadow hover:shadow-[var(--shadow-card-hover)]",
        checked ? "ring-2 ring-[var(--color-primary)]" : "",
      ].join(" ")}
    >
      <label className="flex cursor-pointer items-start gap-3.5">
        <input
          type="checkbox"
          checked={checked}
          onChange={() => onToggle(item.id)}
          className="mt-1 h-4 w-4 accent-[var(--color-primary)]"
        />
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <span className="text-sm font-semibold">{item.name}</span>
            {caution && (
              <span className="rounded-full bg-warn-bg-strong px-2 py-0.5 text-[10px] font-medium text-warn-text">
                谨慎
              </span>
            )}
            {item.negligible && (
              <span
                className="rounded-full bg-[var(--color-bg)] px-2 py-0.5 text-[10px] text-[var(--color-text-secondary)]"
                title="占用不到剩余空间的 1%，删了也感觉不到，可以不管它"
              >
                占用很小，可忽略
              </span>
            )}
            <span className="ml-auto text-sm font-bold text-[var(--color-primary-dark)]">
              {formatBytes(item.size)}
            </span>
          </div>
          <div className="mt-1 text-xs leading-relaxed text-[var(--color-text-secondary)]">
            {item.description}
          </div>
          <div className="mt-0.5 text-xs leading-relaxed">
            <span className="text-[var(--color-text-secondary)]">删了会怎样：</span>
            {item.impact}
          </div>
        </div>
      </label>

      <button
        onClick={(e) => {
          e.preventDefault();
          setExpanded((v) => !v);
        }}
        className="mt-2 ml-7 flex items-center gap-1 text-xs font-medium text-[var(--color-primary-dark)] transition-colors hover:text-[var(--color-primary)]"
      >
        <ChevronDown
          size={13}
          className={["transition-transform", expanded ? "rotate-180" : ""].join(" ")}
        />
        {expanded ? "收起详情" : `查看详情（将清理 ${item.paths.length} 个位置）`}
      </button>
      <AnimatePresence>
        {expanded && (
          <motion.div
            initial={{ height: 0, opacity: 0 }}
            animate={{ height: "auto", opacity: 1 }}
            exit={{ height: 0, opacity: 0 }}
            transition={{ duration: 0.2, ease: "easeOut" }}
            className="ml-7 overflow-hidden"
          >
            <div className="mt-2 select-text rounded-xl bg-[var(--color-bg)] p-3">
              <div className="mb-1.5 text-[11px] text-[var(--color-text-secondary)]">
                只删除以下位置里的内容（目录本身保留），不会碰其它任何文件：
              </div>
              <div className="max-h-44 space-y-1 overflow-y-auto">
                {item.paths.map((p) => (
                  <div
                    key={p.path}
                    className="group flex items-baseline justify-between gap-3 text-[11px] leading-relaxed"
                  >
                    <span className="break-all text-[var(--color-text-secondary)]">{p.path}</span>
                    <span className="ml-auto shrink-0 font-medium">{formatBytes(p.size)}</span>
                    <button
                      onClick={() =>
                        item.id === "recycle-bin"
                          ? void invoke("open_recycle_bin").catch((e) =>
                              alert(`没能打开回收站：${String(e)}`),
                            )
                          : void openInExplorer(p.path, true)
                      }
                      title={
                        item.id === "recycle-bin"
                          ? "打开回收站，亲眼看看里面是什么"
                          : "在文件夹中打开，亲眼看看里面是什么"
                      }
                      className="shrink-0 self-center rounded-md p-1 text-[var(--color-text-secondary)] opacity-60 transition-all hover:bg-[var(--color-surface)] hover:text-[var(--color-primary-dark)] hover:opacity-100"
                    >
                      <FolderOpen size={13} />
                    </button>
                  </div>
                ))}
              </div>
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}

/** 三态复选框（全选 / 半选 indeterminate / 未选）——外观沿用项目自绘复选框，支持半选取 */
function TriCheckbox({
  checked,
  indeterminate,
  disabled,
  onChange,
  label,
}: {
  checked: boolean;
  indeterminate: boolean;
  disabled?: boolean;
  onChange: () => void;
  label: string;
}) {
  const ref = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (ref.current) ref.current.indeterminate = indeterminate;
  }, [indeterminate]);
  return (
    <label className="relative block h-5 w-5 shrink-0 cursor-pointer">
      <input
        ref={ref}
        type="checkbox"
        checked={checked}
        disabled={disabled}
        onChange={onChange}
        aria-label={label}
        className="peer absolute inset-0 z-10 m-0 h-full w-full cursor-pointer opacity-0 disabled:cursor-not-allowed"
      />
      <span
        className="pointer-events-none flex h-5 w-5 items-center justify-center rounded-md border-[1.5px] transition-colors peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-[var(--color-primary)]"
        style={{
          borderColor:
            checked || indeterminate
              ? "var(--color-primary)"
              : "color-mix(in srgb, var(--color-text-secondary) 40%, transparent)",
          backgroundColor: checked || indeterminate ? "var(--color-primary)" : "var(--color-surface)",
        }}
      >
        {indeterminate ? (
          <span className="block h-[2.5px] w-[9px] rounded-[2px] bg-white" />
        ) : (
          <svg
            width="12"
            height="12"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="3"
            strokeLinecap="round"
            strokeLinejoin="round"
            className={["text-white transition-all", checked ? "scale-100 opacity-100" : "scale-75 opacity-0"].join(" ")}
            aria-hidden="true"
          >
            <path d="M5 12.5l4.5 4.5L19 7.5" />
          </svg>
        )}
      </span>
    </label>
  );
}
