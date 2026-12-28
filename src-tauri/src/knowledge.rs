//! 分类知识库：把一路磁盘优化实战经验沉淀成路径规则。
//! 每条规则将「路径片段」映射到「分类 + 人话名称 + 说明 + 安全等级」，
//! 供前端在 TreeMap 悬停/详情卡中向普通用户解释「这是什么、能不能动」。

use serde::{Deserialize, Serialize};

/// 磁盘占用分类。决定 TreeMap 的色彩语义。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    /// 操作系统本体（蓝）
    System,
    /// 已安装软件（紫）
    Software,
    /// 应用缓存 / 临时文件（橙，暗示可清理）
    Cache,
    /// 个人文件（绿）
    Personal,
    /// 休眠 / 虚拟内存等系统大文件（灰）
    SystemFile,
    /// 未识别（默认中性色）
    Other,
}

/// 安全等级：能否清理。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Safety {
    /// 可安全清理（缓存、临时文件）
    Safe,
    /// 清理有代价，需谨慎（更新备份、断点续传块等）
    Caution,
    /// 请勿删除（系统核心、个人数据）
    Keep,
}

/// 一条命中的知识条目（返回给前端）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeHit {
    pub category: Category,
    /// 人话名称，如「Windows 组件仓库」
    pub friendly_name: String,
    /// 一句话说明「这是什么、能不能动」
    pub description: String,
    pub safety: Safety,
}

struct Rule {
    /// 匹配用的路径片段（小写，使用正斜杠）。命中即采用。
    needle: &'static str,
    category: Category,
    friendly_name: &'static str,
    description: &'static str,
    safety: Safety,
}

/// 规则表：靠前的更具体，优先命中。约 30 条，全部来自实战经验。
const RULES: &[Rule] = &[
    // ---------- 系统本体 ----------
    // 20260811 样本实证：C:\Windows.old 39G（升级残留）。必须排在所有 windows/* 规则之前，
    // 否则其内部子目录会被 winsxs/system32 等规则抢先命中。
    Rule {
        needle: "windows.old",
        category: Category::System,
        friendly_name: "旧系统残留 (Windows.old)",
        description: "升级 Windows 后保留的回滚备份。系统会在升级约 10 天后自动删除；急着腾空间请走“磁盘清理→清理系统文件”，不要手动强删。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "windows/winsxs",
        category: Category::System,
        friendly_name: "Windows 组件仓库 (WinSxS)",
        description: "系统零件仓库与更新备份，会随更新膨胀。请勿手动删除，只能用系统自带的 DISM 工具清理旧备份。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "windows/installer",
        category: Category::System,
        friendly_name: "Windows 安装缓存",
        description: "已安装程序的卸载/修复所需文件。删除可能导致某些软件无法卸载或更新，请勿手动清理。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "windows/system32",
        category: Category::System,
        friendly_name: "系统核心文件 (System32)",
        description: "Windows 运行的核心，绝对不能删除。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "windows/syswow64",
        category: Category::System,
        friendly_name: "32 位兼容核心 (SysWOW64)",
        description: "运行 32 位程序所需的系统文件，不能删除。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "windows/softwaredistribution",
        category: Category::Cache,
        friendly_name: "Windows 更新缓存",
        description: "已下载的更新安装包。更新完成后可通过磁盘清理释放，属于安全清理项。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "windows/temp",
        category: Category::Cache,
        friendly_name: "系统临时文件",
        description: "系统运行产生的临时文件，可安全清理。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "windows/logs",
        category: Category::Cache,
        friendly_name: "系统日志",
        description: "系统运行日志，可安全清理，不影响使用。",
        safety: Safety::Safe,
    },
    // 20260804 样本：C:\Windows\MEMORY.DMP 实测 1GB（崩溃内存转储，仅排查用）
    // 必须排在 windows 兜底规则之前
    Rule {
        needle: "windows/memory.dmp",
        category: Category::SystemFile,
        friendly_name: "内存转储文件 (MEMORY.DMP)",
        description: "系统崩溃时保存的内存快照，只对排查蓝屏问题有用。可手动删除，崩溃后会重新生成，不影响系统运行。",
        safety: Safety::Keep,
    },
    // 20260812 样本实证：C:\Windows\LiveKernelReports 1.54G（DripsWatchdog 硬件看门狗诊断转储）。
    // 与 MEMORY.DMP 同型，必须排在 windows 兜底规则之前。
    Rule {
        needle: "windows/livekernelreports",
        category: Category::SystemFile,
        friendly_name: "内核诊断转储 (LiveKernelReports)",
        description: "Windows 硬件看门狗生成的诊断转储，只对排查硬件/驱动问题有用。可手动删除，问题复现时会重新生成，不影响系统运行。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "windows",
        category: Category::System,
        friendly_name: "Windows 系统",
        description: "操作系统本体文件，除专门的清理工具外请勿手动改动。",
        safety: Safety::Keep,
    },
    // ---------- 系统大文件 ----------
    Rule {
        needle: "hiberfil.sys",
        category: Category::SystemFile,
        friendly_name: "休眠文件",
        description: "保存休眠时的内存快照。如果你使用休眠功能，请保留；关闭休眠可释放此空间。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "pagefile.sys",
        category: Category::SystemFile,
        friendly_name: "虚拟内存 (页面文件)",
        description: "物理内存不足时的补充。可在系统设置中调整大小或迁移到其他分区，不建议直接删除。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "swapfile.sys",
        category: Category::SystemFile,
        friendly_name: "系统交换文件",
        description: "现代应用的内存交换文件，由系统管理，不能手动删除。",
        safety: Safety::Keep,
    },
    // ---------- 应用缓存（AppData） ----------
    Rule {
        needle: "appdata/local/temp",
        category: Category::Cache,
        friendly_name: "临时文件 (Temp)",
        description: "各种程序产生的临时文件，可安全清理，正在使用的文件会自动跳过。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "appdata/local/npm-cache",
        category: Category::Cache,
        friendly_name: "npm 缓存",
        description: "Node.js 包管理器的下载缓存，可用 npm cache clean --force 安全清理。",
        safety: Safety::Safe,
    },
    // 部分环境把 npm 缓存目录配在 %APPDATA%\npm-cache（_cacache），与“全局包”不同，可安全清理。
    // 必须排在 `appdata/roaming/npm`（全局包）之前，否则会被其子串抢先命中误判为 Caution。
    Rule {
        needle: "appdata/roaming/npm-cache",
        category: Category::Cache,
        friendly_name: "npm 缓存",
        description: "Node.js 包管理器的下载缓存（位于 Roaming），可用 npm cache clean --force 安全清理。",
        safety: Safety::Safe,
    },
    // Flutter/Dart 包缓存：pub get 自动重拉，与 npm/pip/maven 同型。排在 `appdata/local` 泛化规则之前。
    Rule {
        needle: "pub/cache",
        category: Category::Cache,
        friendly_name: "Flutter/Dart 包缓存 (Pub Cache)",
        description: "Flutter/Dart 项目下载的依赖包缓存，可安全清理，下次 pub get 会自动重新下载。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "appdata/roaming/npm",
        category: Category::Software,
        friendly_name: "npm 全局包",
        description: "全局安装的 Node 命令行工具，删除会导致对应命令失效，请谨慎。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "appdata/local/pip/cache",
        category: Category::Cache,
        friendly_name: "pip 缓存",
        description: "Python 包管理器的下载缓存，可用 pip cache purge 安全清理。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "appdata/local/jianyingpro",
        category: Category::Cache,
        friendly_name: "剪映缓存/草稿",
        description: "剪映的草稿与素材缓存，占用较大。可在剪映内清理，草稿位置也可迁移到其他分区。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "roaming/idm/dwnldata",
        category: Category::Cache,
        friendly_name: "IDM 下载分块",
        description: "IDM 未完成下载的临时分块。直接删除会丢失断点续传进度，建议在 IDM 内删除无用任务。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "roaming/neatdm",
        category: Category::Cache,
        friendly_name: "NeatDM 下载数据",
        description: "Neat Download Manager 的下载记录与未完成下载分块。直接删除会丢失断点续传进度，建议在软件内删除无用任务。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "appdata/local/jetbrains",
        category: Category::Cache,
        friendly_name: "JetBrains 索引缓存",
        description: "IDE 的代码索引缓存，可在 IDE 内 Invalidate Caches 重建，删除不影响项目。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "appdata/local/ms-playwright",
        category: Category::Software,
        friendly_name: "Playwright 浏览器内核",
        description: "自动化测试用的浏览器内核，删除后相关测试需重新下载。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "appdata/local/microsoft/windows/inetcache",
        category: Category::Cache,
        friendly_name: "IE/系统网页缓存",
        description: "系统网页组件的缓存，可安全清理。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "appdata/local/google/chrome",
        category: Category::Cache,
        friendly_name: "Chrome 数据/缓存",
        description: "Chrome 浏览器缓存与配置，缓存部分可在浏览器内清理。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "appdata/local/microsoft/edge",
        category: Category::Cache,
        friendly_name: "Edge 数据/缓存",
        description: "Edge 浏览器缓存与配置，缓存部分可在浏览器内清理。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "appdata/roaming/tencent",
        category: Category::Cache,
        friendly_name: "腾讯软件数据",
        description: "QQ/微信等腾讯软件的聊天与缓存数据，含聊天记录，清理前请确认。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "appdata/roaming/dingtalk",
        category: Category::Cache,
        friendly_name: "钉钉数据",
        description: "钉钉的缓存与本地数据，含文件缓存，可在钉钉内清理。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "appdata/local/dingtalk",
        category: Category::Cache,
        friendly_name: "钉钉内置浏览器数据",
        description: "钉钉内置浏览器的缓存与页面数据，其中 Cache 部分可由一键清理安全清理。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "appdata/local/wsl",
        category: Category::SystemFile,
        friendly_name: "WSL Linux 子系统磁盘",
        description: "Linux 子系统的虚拟磁盘，内含你的 Linux 环境和文件。请用 wsl 命令管理，不要直接删文件。",
        safety: Safety::Caution,
    },
    // uv 托管的 Python 解释器（`uv python install` 下载到 %APPDATA%\uv\python）——
    // 这是运行时不是缓存，删了会导致依赖它的虚拟环境失效，需 uv 重新下载。
    // 必须排在 `appdata/local/uv`（缓存/Safe）之前，否则 local 下的 uv\python 会被抢先归为可清。
    Rule {
        needle: "uv/python",
        category: Category::Software,
        friendly_name: "uv 托管的 Python 解释器",
        description: "uv 自动下载的 Python 运行环境（cpython），供虚拟环境使用。不是缓存，不建议当垃圾清理；删后依赖它的 venv 会失效，需 `uv python install` 重新下载。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "appdata/local/uv",
        category: Category::Cache,
        friendly_name: "uv 包缓存",
        description: "Python 包管理器 uv 的下载缓存，可用 uv cache clean 安全清理。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "appdata/local/synologydrive",
        category: Category::Software,
        friendly_name: "Synology Drive 客户端数据",
        description: "群晖同步客户端的程序数据（你同步的文件不在这里），其中 log/temp 可由一键清理安全清理。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "appdata/local/google/androidstudio",
        category: Category::Software,
        friendly_name: "Android Studio 数据",
        description: "Android Studio 的缓存与日志（项目不在这里），其中 log/tmp 可由一键清理安全清理。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "radeonsoftware/cache",
        category: Category::Cache,
        friendly_name: "AMD Radeon 软件缓存",
        description: "AMD 显卡管理软件的缓存，可安全清理，会自动重建。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "amdrssrcext/cache",
        category: Category::Cache,
        friendly_name: "AMD Radeon 软件扩展缓存",
        description: "AMD 显卡设置组件（Source Extension）的缓存文件，可安全清理，会自动重建。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "amd/ppc",
        category: Category::Cache,
        friendly_name: "AMD 用户体验计划临时文件",
        description: "AMD 用户反馈计划的待上传遥测暂存文件。可安全清理，删除后 AMD 驱动会重新生成（顺带停止遥测上传）。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "forzahorizon4/cef/cache",
        category: Category::Cache,
        friendly_name: "极限竞速地平线4 网页缓存",
        description: "游戏内网页（商店/活动页）的浏览器缓存，可安全清理，游戏会自动重新下载（存档不在这里）。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "appdata/roaming/code",
        category: Category::Software,
        friendly_name: "VS Code 数据",
        description: "VS Code 的设置与缓存，其中 Cache 类子目录可由一键清理安全清理，设置不受影响。",
        safety: Safety::Caution,
    },
    // PowerPoint 自动保存临时副本（2026-12-28 本机实证：%APPDATA%\Microsoft\PowerPoint 下
    // 66 个 pptXXXX.tmp 共 3.78G）。必须放在泛化规则 appdata/roaming 之前。
    Rule {
        needle: "appdata/roaming/microsoft/powerpoint",
        category: Category::Cache,
        friendly_name: "PowerPoint 自动保存残留",
        description: "PowerPoint 自动保存/崩溃恢复留下的临时副本（.tmp，本质是完整 pptx）。可在「一键清理 · 高级 · PowerPoint 自动保存残留」按天查看、导出或清理；清理前请先关闭 PowerPoint，确认没有要恢复的未保存内容。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "adobe/common/media cache",
        category: Category::Cache,
        friendly_name: "Adobe 媒体缓存",
        description: "Premiere/AE 的预览渲染缓存，可安全清理，打开旧项目时会重新生成。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "com.adobe.dunamis",
        category: Category::Software,
        friendly_name: "Adobe 许可证验证组件",
        description: "Adobe Creative Cloud 的许可证验证服务数据，删除可能导致 Adobe 软件无法启动，请勿清理。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "kingsoft/office6/cache",
        category: Category::Cache,
        friendly_name: "WPS 缓存",
        description: "WPS Office 的运行缓存，可安全清理，文档不受影响。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "kingsoft/office6/log",
        category: Category::Cache,
        friendly_name: "WPS 日志",
        description: "WPS Office 的运行日志，可安全清理，不影响使用。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "kingsoft/pdf/cache",
        category: Category::Cache,
        friendly_name: "WPS PDF 缓存",
        description: "WPS PDF 组件的运行缓存，可安全清理，文档不受影响。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "kingsoft/kupdateui/cache",
        category: Category::Cache,
        friendly_name: "WPS 升级组件缓存",
        description: "WPS 升级程序的界面缓存，可安全清理，会自动重建。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "kingsoft/wpsoffice/cache",
        category: Category::Cache,
        friendly_name: "WPS 程序缓存",
        description: "WPS Office 程序侧的运行缓存，可安全清理，文档不受影响。",
        safety: Safety::Safe,
    },
    // 通用着色器缓存：任何路径含 /shadercache 的目录都是可再生的显卡编译缓存
    // （豆包/元宝等 WebView 应用；浏览器自身的先被上方更具体的浏览器规则命中）
    Rule {
        needle: "/shadercache",
        category: Category::Cache,
        friendly_name: "着色器缓存",
        description: "程序生成的显卡着色器编译缓存，可安全清理，下次启动会自动重建。",
        safety: Safety::Safe,
    },
    // Keil/Arm 芯片支持包：删除后不会自动重建，需在 Pack Installer 手动重装——
    // 不进清理白名单，仅在透视页解释（friend-e 样本，嵌入式开发机常见大头）
    Rule {
        needle: "appdata/local/keil_v5",
        category: Category::Software,
        friendly_name: "Keil MDK 数据 (Keil_v5)",
        description: "Keil 开发工具的芯片支持包与配置。删除后需在 Pack Installer 重新下载安装，请勿当垃圾清理。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "appdata/local/arm/packs",
        category: Category::Software,
        friendly_name: "Arm CMSIS 芯片支持包",
        description: "嵌入式开发的芯片支持包（CMSIS Pack）。删除后编译会报错，需重新下载安装，请勿当垃圾清理。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "appdata/roaming/pcsuite",
        category: Category::Personal,
        friendly_name: "vivo 办公套件数据 (pcsuite)",
        description: "vivo 办公套件同步的云笔记与文档（PDF/PPT/录音等）。云端一般有保留，但删除前请先确认没有只存在本机的文件；软件体检的「残留检查」可引导安全清理。",
        safety: Safety::Keep,
    },
    // friend-f 样本（学术/工程工作站）新增规则
    Rule {
        needle: "islide",
        category: Category::Cache,
        friendly_name: "iSlide PPT 插件日志",
        description: "iSlide PowerPoint 插件的运行日志，可安全清理，不影响使用。",
        safety: Safety::Safe,
    },
    // 20260811/20260812 样本（重度游戏机/柳工办公机）新增规则
    Rule {
        needle: "larkshell",
        category: Category::Personal,
        friendly_name: "飞书桌面版数据 (LarkShell)",
        description: "飞书/Lark 桌面版的聊天记录与协同文档缓存，属于工作数据，请勿删除；仅其 ShaderCache 等图形缓存可安全清理。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "sogoupdf/log",
        category: Category::Cache,
        friendly_name: "搜狗 PDF 日志",
        description: "搜狗 PDF 阅读器的运行日志，可安全清理，软件运行时会自动写新日志。",
        safety: Safety::Safe,
    },
    // 20260812/20260813 双样本实证：美图秀秀 PC 版（MTXXAgent/MTXXPCL/XiuXiu）缓存
    Rule {
        needle: "appdata/local/meitu",
        category: Category::Cache,
        friendly_name: "美图秀秀缓存",
        description: "美图秀秀 PC 版的运行缓存与临时文件，可安全清理；你的图片和作品不在缓存目录里。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "huorong/sysdiag/log",
        category: Category::Cache,
        friendly_name: "火绒诊断日志",
        description: "火绒安全软件的诊断日志，技术上可清，但位于 ProgramData 且属安全软件边界，不建议手动删除，体积一般会自行维持可控。",
        safety: Safety::Caution,
    },
    // 20260812 样本实证：火绒隔离区 2.17G——拦截过的威胁样本，必须 Keep 防用户误删
    Rule {
        needle: "huorong/sysdiag/quarantine",
        category: Category::SystemFile,
        friendly_name: "火绒病毒隔离区",
        description: "火绒拦截并隔离的威胁文件。请勿手动删除；如需释放空间，请在火绒软件内的“隔离区”里确认后再清空。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "miktex",
        category: Category::Cache,
        friendly_name: "MiKTeX 字体与包缓存",
        description: "LaTeX 排版系统 MiKTeX 的字体缓存和包管理日志，可安全清理，编译文档时会自动重建。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "originlab",
        category: Category::Cache,
        friendly_name: "Origin 数据分析临时文件",
        description: "OriginLab 数据分析软件的临时文件目录，可安全清理，软件运行时按需重新创建。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "teamviewer",
        category: Category::Cache,
        friendly_name: "TeamViewer 运行日志",
        description: "TeamViewer 远程协助软件的运行日志，可安全清理，下次连接时会自动写新日志。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "firaxis games",
        category: Category::Cache,
        friendly_name: "文明 VI 游戏日志与缓存",
        description: "文明 VI 的运行日志、崩溃转储和资源缓存，可安全清理，不影响游戏进度。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "daedalic entertainment",
        category: Category::Cache,
        friendly_name: "Daedalic 游戏缓存",
        description: "Daedalic 游戏的运行缓存，可安全清理，不影响游戏进度。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "paradox interactive/launcher",
        category: Category::Cache,
        friendly_name: "Paradox 启动器日志与缓存",
        description: "Paradox 游戏启动器的运行日志和缓存，可安全清理。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "slaythespire2/logs",
        category: Category::Cache,
        friendly_name: "杀戮尖塔 2 运行日志",
        description: "杀戮尖塔 2 的运行日志，可安全清理，不影响游戏进度。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "spiritcity/saved/logs",
        category: Category::Cache,
        friendly_name: "SpiritCity 运行日志",
        description: "SpiritCity 游戏的运行日志，可安全清理，不影响游戏存档。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "pal/saved/logs",
        category: Category::Cache,
        friendly_name: "Pal 运行日志",
        description: "Pal 游戏的运行日志，可安全清理，不影响游戏存档。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "manorlords/saved/logs",
        category: Category::Cache,
        friendly_name: "Manor Lords 运行日志",
        description: "Manor Lords 游戏的运行日志，可安全清理，不影响游戏存档。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "weixin",
        category: Category::Cache,
        friendly_name: "微信数据/缓存",
        description: "微信聊天记录、图片、小程序缓存，占用往往很大。含重要数据，请在微信内清理。",
        safety: Safety::Caution,
    },
    // ---------- 下载/接收类目录：名字像缓存，实为个人数据，必须排在对应的程序缓存规则之前 ----------
    Rule {
        needle: "baidunetdiskdownload",
        category: Category::Personal,
        friendly_name: "百度网盘下载的文件",
        description: "你从百度网盘下载下来的文件，是个人数据而不是缓存，请自行整理，不要当垃圾清理。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "wechat files",
        category: Category::Personal,
        friendly_name: "微信接收的文件",
        description: "聊天中接收的文件/图片/视频。删除后若聊天记录已过期将无法重新下载，谨慎清理。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "xwechat_files",
        category: Category::Personal,
        friendly_name: "微信接收的文件",
        description: "聊天中接收的文件/图片/视频。删除后若聊天记录已过期将无法重新下载，谨慎清理。",
        safety: Safety::Caution,
    },
    // 中文目录名与泛化名：用户自行迁移微信数据到 D:\微信 等目录时也要认得出（泛规则必须排在上方具体规则之后）
    Rule {
        needle: "微信",
        category: Category::Personal,
        friendly_name: "微信数据",
        description: "微信相关数据（聊天记录、接收的文件或迁移过来的存储目录），属于个人数据，请在微信内管理，不要直接删除。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "wechat",
        category: Category::Personal,
        friendly_name: "微信数据",
        description: "微信相关数据（聊天记录、接收的文件或程序数据），含个人数据，请在微信内管理，不要直接删除。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "聊天记录",
        category: Category::Personal,
        friendly_name: "聊天记录备份",
        description: "聊天记录类数据，属于个人数据，请勿删除。",
        safety: Safety::Keep,
    },
    // 创作类个人数据：删了无法找回，一律 Keep
    Rule {
        needle: "jianyingpro drafts",
        category: Category::Personal,
        friendly_name: "剪映草稿",
        description: "剪映的视频工程草稿，是你的创作成果，删了无法找回，请勿删除。",
        safety: Safety::Keep,
    },
    Rule {
        needle: ".minecraft",
        category: Category::Personal,
        friendly_name: "Minecraft 游戏数据",
        description: "我的世界的存档、材质包与模组（saves 里是你亲手搭建的世界），删除无法找回，请勿删除。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "renpy",
        category: Category::Personal,
        friendly_name: "Ren'Py 游戏数据",
        description: "Ren'Py 视觉小说引擎的游戏数据，含各游戏存档（saves）与设置，删了找不回，请勿删除。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "mailmasterdata",
        category: Category::Personal,
        friendly_name: "网易邮箱大师邮件数据",
        description: "本地邮件与附件数据，属于个人数据，请在邮箱大师内管理，不要直接删除。",
        safety: Safety::Keep,
    },
    // 常见中文个人目录名：用户自建目录大量用中文命名，宁可过度保护不可漏保护
    Rule {
        needle: "照片",
        category: Category::Personal,
        friendly_name: "照片",
        description: "照片类个人文件，请自行整理，不要直接删除。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "图片",
        category: Category::Personal,
        friendly_name: "图片",
        description: "图片类个人文件，请自行整理，不要直接删除。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "视频",
        category: Category::Personal,
        friendly_name: "视频文件",
        description: "视频类个人文件，请自行整理，不要直接删除。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "音乐",
        category: Category::Personal,
        friendly_name: "音乐文件",
        description: "音乐类个人文件，请自行整理，不要直接删除。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "备份",
        category: Category::Personal,
        friendly_name: "备份数据",
        description: "备份类数据，删了可能无法找回，请勿删除。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "下载",
        category: Category::Personal,
        friendly_name: "下载的文件",
        description: "下载目录里是你主动获得的文件，属于个人数据，请自行整理。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "文档",
        category: Category::Personal,
        friendly_name: "文档",
        description: "文档类个人文件，请自行整理，不要直接删除。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "thunderdownload",
        category: Category::Personal,
        friendly_name: "迅雷下载的文件",
        description: "你用迅雷下载的文件，属于个人数据，请自行整理。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "baidunetdisk",
        category: Category::Cache,
        friendly_name: "百度网盘程序数据",
        description: "百度网盘客户端的程序数据与传输缓存（注意：你下载的文件不在这里），可在客户端设置中清理。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "-updater",
        category: Category::Cache,
        friendly_name: "软件更新包残留",
        description: "各软件下载的旧版更新包，一般可删除，软件会在需要时重新下载。",
        safety: Safety::Safe,
    },
    // 20260804 样本 + 用户机实证：通义灵码 2026-05-20 改名 Qoder CN 后，IDE 插件数据目录仍为 .lingma（官方 FAQ）
    // 含代码索引/补全缓存/聊天记录，社区报告可膨胀至 10GB+；必须排在 appdata/local 泛化规则之前
    Rule {
        needle: "/.lingma",
        category: Category::Cache,
        friendly_name: "通义灵码/Qoder CN 插件数据",
        description: "Qoder CN（原通义灵码）IDE 插件的本地数据：代码索引、补全缓存和聊天记录。可能很大（社区报告 10GB+），官方排障时会让手动删除；删除后需重新登录并重建索引。",
        safety: Safety::Caution,
    },
    // 2026-10-30 样本 + 本机实测：NuGet 本地 HTTP 包缓存（v3-cache 为实测名，Cache 为样本机名）。
    // 必须排在 appdata/local 泛化规则之前；同级 Migrations 是配置迁移记录，不在此列。
    Rule {
        needle: "appdata/local/nuget/v3-cache",
        category: Category::Cache,
        friendly_name: "NuGet 包缓存",
        description: "NuGet（.NET 包管理器）下载的依赖包缓存。删除后项目还原时会重新下载，首次构建稍慢；项目与已安装的包不受影响。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "appdata/local/nuget/cache",
        category: Category::Cache,
        friendly_name: "NuGet 包缓存",
        description: "NuGet（.NET 包管理器）下载的依赖包缓存。删除后项目还原时会重新下载，首次构建稍慢；项目与已安装的包不受影响。",
        safety: Safety::Safe,
    },
    // 2026-10-30 样本 + 本机实测：Electron/Squirrel 更新临时目录（安装日志与更新包解压中间产物）。
    Rule {
        needle: "appdata/local/squirreltemp",
        category: Category::Cache,
        friendly_name: "Squirrel 更新临时文件",
        description: "Electron 应用自动更新时解压的安装包和临时文件。删除后软件需要更新时会重新下载；正在更新时建议先完成更新。",
        safety: Safety::Safe,
    },
    // 2026-10-30 双样本：Docker Desktop 运行日志（只解释 log 子目录，不动镜像/容器/配置）。
    Rule {
        needle: "appdata/local/docker/log",
        category: Category::Cache,
        friendly_name: "Docker 运行日志",
        description: "Docker Desktop 的运行日志与排障信息。删除后 Docker 会重新写日志，不影响镜像、容器和项目；正在排障时历史日志会丢失。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "appdata/local",
        category: Category::Cache,
        friendly_name: "应用本地数据",
        description: "各软件的本地数据与缓存，多数缓存可清理，但也可能含配置，逐项确认更稳妥。",
        safety: Safety::Caution,
    },
    // friend-f 样本新增：学术/工程软件数据（含个人数据，不可当垃圾清理）
    // 必须排在 appdata/roaming 泛化规则之前
    Rule {
        needle: "appdata/roaming/zotero",
        category: Category::Personal,
        friendly_name: "Zotero 文献管理数据",
        description: "Zotero 文献管理器的本地数据库和附件，含未同步的 PDF 和笔记，属于个人数据，请勿当垃圾清理。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "appdata/roaming/mathworks",
        category: Category::Personal,
        friendly_name: "MATLAB 数据 (MathWorks)",
        description: "MATLAB 的偏好设置、工作区布局和自定义工具栏，属于个人数据，请勿当垃圾清理。",
        safety: Safety::Keep,
    },
    // 20260810 样本：Godot 游戏引擎编辑器数据（含用户项目，不可当缓存清理）
    Rule {
        needle: "appdata/roaming/godot",
        category: Category::Personal,
        friendly_name: "Godot 游戏引擎数据",
        description: "Godot 游戏引擎的编辑器数据，含你的游戏项目、导出预设和素材库，属于个人数据，请勿当垃圾清理。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "appdata/roaming",
        category: Category::Software,
        friendly_name: "应用配置数据",
        description: "软件的配置与账户数据，删除会丢失设置，请谨慎。",
        safety: Safety::Caution,
    },
    // ---------- ProgramData 软件厂商数据（20260804 样本，均只解释不动手） ----------
    Rule {
        needle: "topaz labs",
        category: Category::Software,
        friendly_name: "Topaz 软件数据 (Gigapixel AI)",
        description: "Topaz Gigapixel AI 的 AI 模型与程序数据（ProgramData，可达 15GB）。模型删除后需重新下载，请勿手动清理。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "nvidia app",
        category: Category::Cache,
        friendly_name: "NVIDIA App 更新缓存与日志",
        description: "NVIDIA App 的更新框架缓存与运行日志，可能很大（可达数 GB）。删除后 App 会重新下载更新，不影响显卡驱动。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "lghub",
        category: Category::Cache,
        friendly_name: "罗技 G HUB 缓存",
        description: "Logitech G HUB 的固件与更新下载缓存。删除后重新下载即可，不影响设备设置。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "programdata/ul/3dmark",
        category: Category::Cache,
        friendly_name: "3DMark 基准测试临时文件",
        description: "3DMark 跑分测试的临时数据（ProgramData，可达数 GB）。跑分后残留，可安全清理，不影响已保存的成绩。",
        safety: Safety::Caution,
    },
    // ---------- 游戏/开发/AI 生态 ----------
    Rule {
        needle: "steamapps",
        category: Category::Software,
        friendly_name: "Steam 游戏本体",
        description: "已安装的 Steam 游戏文件。想释放空间请在 Steam 内卸载游戏，不要手动删除。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "epic games",
        category: Category::Software,
        friendly_name: "Epic 游戏本体",
        description: "Epic 平台的游戏文件，请通过 Epic 启动器管理。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "node_modules",
        category: Category::Software,
        friendly_name: "前端项目依赖",
        description: "代码项目的依赖包。删除后需 npm install 重装；不再维护的旧项目可连项目一起处理。",
        safety: Safety::Caution,
    },
    Rule {
        needle: ".nuget/packages",
        category: Category::Cache,
        friendly_name: "NuGet 包缓存",
        description: ".NET 依赖包缓存，删除后构建时重新下载。",
        safety: Safety::Caution,
    },
    Rule {
        needle: ".m2/repository",
        category: Category::Cache,
        friendly_name: "Maven 依赖缓存",
        description: "Java 项目依赖缓存，删除后构建时重新下载（可能很慢）。",
        safety: Safety::Caution,
    },
    Rule {
        needle: ".gradle/caches",
        category: Category::Cache,
        friendly_name: "Gradle 构建缓存",
        description: "Android/Java 构建缓存，可安全删除，下次构建时重新生成。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "go/pkg/mod",
        category: Category::Cache,
        friendly_name: "Go 模块缓存",
        description: "Go 依赖缓存（文件带只读属性），建议用 go clean -modcache 清理。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "yarn/cache",
        category: Category::Cache,
        friendly_name: "Yarn 缓存",
        description: "Node.js 依赖缓存，可安全清理。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "pnpm",
        category: Category::Cache,
        friendly_name: "pnpm 存储",
        description: "pnpm 的全局依赖存储，删除后项目需重新安装依赖。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "huggingface",
        category: Category::Cache,
        friendly_name: "HuggingFace AI 模型缓存",
        description: "AI 模型文件，动辄数 GB。删除后再用时需重新下载大文件。",
        safety: Safety::Caution,
    },
    Rule {
        needle: ".ollama",
        category: Category::Software,
        friendly_name: "Ollama 本地大模型",
        description: "本地大语言模型文件，建议用 ollama rm 命令删除不用的模型。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "conda/pkgs",
        category: Category::Cache,
        friendly_name: "conda 包缓存",
        description: "与已建环境存在硬链接共享，手动删除可能破坏环境！请用 conda clean -p 清理。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "miniconda3/pkgs",
        category: Category::Cache,
        friendly_name: "conda 包缓存",
        description: "与已建环境存在硬链接共享，手动删除可能破坏环境！请用 conda clean -p 清理。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "docker/wsl",
        category: Category::SystemFile,
        friendly_name: "Docker 虚拟磁盘",
        description: "Docker 的镜像与容器数据盘，体积大。请通过 Docker Desktop 清理镜像来瘦身。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "d3dscache",
        category: Category::Cache,
        friendly_name: "DirectX 着色器缓存",
        description: "图形着色器缓存，可安全清理，游戏/应用首次启动时重新生成。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "crashdumps",
        category: Category::Cache,
        friendly_name: "程序崩溃转储",
        description: "程序崩溃时的现场快照，排查问题用，可安全清理。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "windows/wer",
        category: Category::Cache,
        friendly_name: "Windows 错误报告",
        description: "程序出错时的报告存档，可安全清理。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "nvidia/dxcache",
        category: Category::Cache,
        friendly_name: "显卡着色器缓存",
        description: "NVIDIA 着色器缓存，可安全清理，会自动重建。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "nvidia/glcache",
        category: Category::Cache,
        friendly_name: "显卡着色器缓存",
        description: "NVIDIA 着色器缓存，可安全清理，会自动重建。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "$windows.~bt",
        category: Category::Cache,
        friendly_name: "系统升级临时文件",
        description: "Windows 大版本升级的临时文件，升级完成后可用磁盘清理工具安全删除。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "onedrivetemp",
        category: Category::Cache,
        friendly_name: "OneDrive 临时文件",
        description: "OneDrive 同步产生的临时文件，可安全清理。",
        safety: Safety::Safe,
    },

    // ---------- 开发环境 ----------
    Rule {
        needle: "miniconda3",
        category: Category::Software,
        friendly_name: "Miniconda 环境",
        description: "Python 环境与依赖包，删除会破坏 Python 开发环境。",
        safety: Safety::Keep,
    },
    Rule {
        needle: ".cargo",
        category: Category::Cache,
        friendly_name: "Rust 依赖缓存",
        description: "Rust 的依赖包缓存，可用 cargo cache 清理，删除后会重新下载。",
        safety: Safety::Caution,
    },
    Rule {
        needle: ".rustup",
        category: Category::Software,
        friendly_name: "Rust 工具链",
        description: "Rust 编译器工具链，删除会破坏 Rust 开发环境。",
        safety: Safety::Keep,
    },
    // ---------- 个人文件 ----------
    Rule {
        needle: "downloads",
        category: Category::Personal,
        friendly_name: "下载文件夹",
        description: "你下载的文件，建议人工浏览后清理不需要的安装包。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "desktop",
        category: Category::Personal,
        friendly_name: "桌面",
        description: "桌面上的文件，属于个人数据，请自行整理。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "documents",
        category: Category::Personal,
        friendly_name: "文档",
        description: "个人文档，请勿随意清理。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "onedrive",
        category: Category::Personal,
        friendly_name: "OneDrive 云盘",
        description: "OneDrive 本地副本，属于个人数据，删除会触发云端同步变化。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "pictures",
        category: Category::Personal,
        friendly_name: "图片",
        description: "个人图片，请勿随意清理。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "videos",
        category: Category::Personal,
        friendly_name: "视频",
        description: "个人视频，占用可能较大，请自行整理。",
        safety: Safety::Keep,
    },
    // ---------- 已安装软件 ----------
    Rule {
        needle: "program files (x86)",
        category: Category::Software,
        friendly_name: "已安装软件 (32 位)",
        description: "已安装的 32 位软件本体，请通过卸载程序移除，而非手动删除。",
        safety: Safety::Keep,
    },
    Rule {
        needle: "program files",
        category: Category::Software,
        friendly_name: "已安装软件",
        description: "已安装软件的本体，请通过卸载程序移除，而非手动删除。",
        safety: Safety::Keep,
    },
    // 20260810 样本：Cocos Creator 游戏引擎共享数据（ProgramData，含模板/插件/构建产物）
    Rule {
        needle: "programdata/cocos",
        category: Category::Software,
        friendly_name: "Cocos Creator 引擎数据",
        description: "Cocos Creator 游戏引擎的共享数据（模板、插件、构建缓存等），删除后需要重新下载，请勿手动清理。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "programdata",
        category: Category::Software,
        friendly_name: "软件公共数据",
        description: "所有用户共享的软件数据，部分为缓存，删除前请确认。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "$recycle.bin",
        category: Category::Cache,
        friendly_name: "回收站",
        description: "已删除文件的暂存区，清空回收站即可释放。",
        safety: Safety::Safe,
    },
    Rule {
        needle: "system volume information",
        category: Category::SystemFile,
        friendly_name: "系统还原点",
        description: "系统还原点与卷影副本，出问题时可用于恢复。可在系统保护中限制其大小。",
        safety: Safety::Caution,
    },
    Rule {
        needle: "users",
        category: Category::Personal,
        friendly_name: "用户目录",
        description: "你的个人文件与应用数据都在这里，需逐层查看再决定。",
        safety: Safety::Keep,
    },
];

/// 根据完整路径分类。返回最先命中的规则；未命中返回 Other/Keep。
pub fn classify(path: &str) -> KnowledgeHit {
    let lower = path.to_lowercase().replace('\\', "/");
    for rule in RULES {
        if lower.contains(rule.needle) {
            return KnowledgeHit {
                category: rule.category,
                friendly_name: rule.friendly_name.to_string(),
                description: rule.description.to_string(),
                safety: rule.safety,
            };
        }
    }
    KnowledgeHit {
        category: Category::Other,
        friendly_name: "未识别项目".to_string(),
        description: "暂无该项目的说明。如果不确定用途，建议先不要清理。".to_string(),
        safety: Safety::Keep,
    }
}

// ---------- 内容启发式推断：不只看目录名，还看里面装的是什么 ----------

pub const EXT_GROUP_COUNT: usize = 7;
const G_MEDIA: usize = 0; // 视频/图片/音频
const G_DOCS: usize = 1; // 文档/电子书
const G_ARCHIVE: usize = 2; // 压缩包/镜像
const G_PROGRAM: usize = 3; // 可执行/程序库
const G_CODE: usize = 4; // 代码/工程文件
const G_CACHE: usize = 5; // 临时/日志/缓存类
const G_OTHER: usize = 6;

/// 未知扩展名/无扩展名的兑底分组。
pub const EXT_GROUP_OTHER: usize = G_OTHER;

/// 根据文件扩展名归入内容组
pub fn ext_group(path: &std::path::Path) -> usize {
    let Some(ext) = path.extension().map(|e| e.to_string_lossy().to_lowercase()) else {
        return G_OTHER;
    };
    ext_group_of(&ext)
}

/// 同 ext_group，但直接接收已小写的扩展名（MFT 扫描零分配路径使用）
pub fn ext_group_of(ext: &str) -> usize {
    match ext {
        "mp4" | "mkv" | "avi" | "mov" | "flv" | "wmv" | "webm" | "mp3" | "wav" | "flac"
        | "aac" | "m4a" | "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "bmp" | "raw"
        | "psd" => G_MEDIA,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "epub"
        | "mobi" | "csv" => G_DOCS,
        "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "iso" | "img" => G_ARCHIVE,
        "exe" | "dll" | "msi" | "sys" | "ocx" | "so" | "node" | "pyd" | "winmd" | "mui" => G_PROGRAM,
        // ".ts" 归代码组（TypeScript）：MPEG-TS 视频极少用 .ts 单扩展名，开发机样本中 TS 源码远更常见
        "js" | "ts" | "tsx" | "jsx" | "py" | "rs" | "java" | "c" | "cpp" | "h" | "hpp" | "go"
        | "cs" | "json" | "toml" | "yaml" | "yml" | "css" | "html" | "vue" | "lock" => G_CODE,
        "tmp" | "temp" | "log" | "cache" | "db" | "ldb" | "dat" | "etl" | "dmp" | "old" | "bak"
        | "idx" => G_CACHE,
        _ => G_OTHER,
    }
}

/// 对「未识别」目录按内容构成推断分类。
/// 只在体量足够大时才猜；推断结果仅用于展示，永不进入清理白名单。
pub fn profile_classify(profile: &[u64; EXT_GROUP_COUNT]) -> Option<KnowledgeHit> {
    let total: u64 = profile.iter().sum();
    if total < 50 * 1024 * 1024 {
        return None; // 太小的目录不值得猜，也猜不准
    }
    let share = |i: usize| profile[i] as f64 / total as f64;
    let pct = |i: usize| (share(i) * 100.0).round() as u32;

    if share(G_MEDIA) >= 0.6 {
        return Some(KnowledgeHit {
            category: Category::Personal,
            friendly_name: "个人媒体文件（根据内容推断）".to_string(),
            description: format!(
                "里面约 {}% 是视频/图片/音频，更像你的个人文件而不是缓存，请勿当垃圾清理。",
                pct(G_MEDIA)
            ),
            safety: Safety::Keep,
        });
    }
    if share(G_MEDIA) + share(G_DOCS) + share(G_ARCHIVE) >= 0.7 {
        return Some(KnowledgeHit {
            category: Category::Personal,
            friendly_name: "个人文件为主（根据内容推断）".to_string(),
            description: format!(
                "里面主要是媒体({}%)、文档({}%)和压缩包({}%)，更像个人数据，请自行整理而非直接清理。",
                pct(G_MEDIA),
                pct(G_DOCS),
                pct(G_ARCHIVE)
            ),
            safety: Safety::Keep,
        });
    }
    if share(G_PROGRAM) >= 0.6 {
        return Some(KnowledgeHit {
            category: Category::Software,
            friendly_name: "程序目录（根据内容推断）".to_string(),
            description: format!(
                "里面约 {}% 是程序文件，可能是某个软件的安装目录，请通过卸载程序移除而非手动删除。",
                pct(G_PROGRAM)
            ),
            safety: Safety::Keep,
        });
    }
    if share(G_CODE) >= 0.5 {
        return Some(KnowledgeHit {
            category: Category::Software,
            friendly_name: "代码工程（根据内容推断）".to_string(),
            description: format!(
                "里面约 {}% 是代码/工程文件，像是开发项目，请确认不再需要后再处理。",
                pct(G_CODE)
            ),
            safety: Safety::Keep,
        });
    }
    if share(G_CACHE) >= 0.7 {
        return Some(KnowledgeHit {
            category: Category::Cache,
            friendly_name: "疑似缓存（根据内容推断）".to_string(),
            description: format!(
                "里面约 {}% 是临时/日志类文件。这只是推测，清理前请先确认它属于哪个软件。",
                pct(G_CACHE)
            ),
            safety: Safety::Caution,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_cat(path: &str, expected: Category) {
        let hit = classify(path);
        assert_eq!(hit.category, expected, "path={} got={:?}", path, hit.category);
    }

    #[test]
    fn winsxs_is_system_and_caution() {
        let hit = classify(r"C:\Windows\WinSxS");
        assert_eq!(hit.category, Category::System);
        assert_eq!(hit.safety, Safety::Caution);
    }

    #[test]
    fn temp_is_cache_and_safe() {
        let hit = classify(r"C:\Users\l3268\AppData\Local\Temp\abc.tmp");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn npm_cache_is_safe() {
        assert_cat(r"C:\Users\l3268\AppData\Local\npm-cache", Category::Cache);
        assert_eq!(classify(r"C:\Users\l3268\AppData\Local\npm-cache").safety, Safety::Safe);
    }

    #[test]
    fn roaming_npm_cache_is_cache_not_global_package() {
        // %APPDATA%\npm-cache（_cacache）是缓存，须归 Cache/Safe，
        // 不能被更泛的 `appdata/roaming/npm`（全局包/Software/Caution）子串抢先命中。
        let hit = classify(r"C:\Users\x\AppData\Roaming\npm-cache\_cacache");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn pub_cache_is_safe() {
        // Flutter/Dart 包缓存：pub get 自动重拉，归 Cache/Safe，不被泛 appdata/local 规则抢先。
        let hit = classify(r"C:\Users\x\AppData\Local\Pub\Cache");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn uv_managed_python_is_caution_not_cache() {
        // 本机实验确认：%APPDATA%\uv\python 是 uv 托管的 CPython 解释器（运行时），
        // 必须归 Caution 不能被当成可清缓存（区别于 local 下的 uv\cache）。
        let py = classify(r"C:\Users\x\AppData\Roaming\uv\python");
        assert_eq!(py.category, Category::Software);
        assert_eq!(py.safety, Safety::Caution);
        // 而 local 下的 uv\cache 仍应是可清 Cache/Safe（uv/python 规则不应误抢）。
        let cache = classify(r"C:\Users\x\AppData\Local\uv\cache");
        assert_eq!(cache.category, Category::Cache);
        assert_eq!(cache.safety, Safety::Safe);
    }

    #[test]
    fn pip_cache_is_safe() {
        let hit = classify(r"C:\Users\l3268\AppData\Local\pip\cache");
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn jianying_is_cache() {
        assert_cat(r"C:\Users\l3268\AppData\Local\JianyingPro", Category::Cache);
    }

    #[test]
    fn classify_dingtalk_local_versioned_dir() {
        // 目录名带版本号（DingTalk_133）也必须命中 appdata/local/dingtalk 规则
        assert_cat(r"C:\Users\x\AppData\Local\DingTalk_133", Category::Cache);
    }

    #[test]
    fn classify_wsl_is_systemfile_caution() {
        // WSL 虚拟磁盘含用户 Linux 环境，必须 Caution，不可被泛 appdata/local 规则归为可清
        let hit = classify(r"C:\Users\x\AppData\Local\wsl");
        assert_eq!(hit.category, Category::SystemFile);
        assert_eq!(hit.safety, Safety::Caution);
    }

    #[test]
    fn classify_adobe_media_cache_safe() {
        let hit = classify(r"C:\Users\x\AppData\Roaming\Adobe\Common\Media Cache Files");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_chinese_wechat_dir_on_data_drive() {
        // 用户自行迁移到 D 盘的中文命名微信目录必须识别为个人数据/请勿删除
        let hit = classify(r"D:\微信");
        assert_eq!(hit.category, Category::Personal);
        assert_eq!(hit.safety, Safety::Keep);
        let hit2 = classify(r"D:\WeChat");
        assert_eq!(hit2.category, Category::Personal);
        assert_eq!(hit2.safety, Safety::Keep);
    }

    #[test]
    fn classify_creation_and_chinese_personal_dirs() {
        // 创作类与中文个人目录：全部 Personal/Keep
        for p in [
            r"D:\JianyingPro Drafts",
            r"D:\MailMasterData",
            r"D:\备份",
            r"D:\旅行照片",
            r"E:\我的文档",
        ] {
            let hit = classify(p);
            assert_eq!(hit.category, Category::Personal, "path: {p}");
            assert_eq!(hit.safety, Safety::Keep, "path: {p}");
        }
    }

    #[test]
    fn idm_dwnldata_is_caution() {
        let hit = classify(r"C:\Users\l3268\AppData\Roaming\IDM\DwnlData");
        assert_eq!(hit.safety, Safety::Caution);
    }

    #[test]
    fn neatdm_is_caution() {
        let hit = classify(r"C:\Users\l3268\AppData\Roaming\NeatDM");
        assert_eq!(hit.safety, Safety::Caution);
    }

    #[test]
    fn hiberfil_is_system_file() {
        assert_cat(r"C:\hiberfil.sys", Category::SystemFile);
    }

    #[test]
    fn pagefile_is_system_file() {
        assert_cat(r"C:\pagefile.sys", Category::SystemFile);
    }

    #[test]
    fn program_files_is_software() {
        assert_cat(r"C:\Program Files\SomeApp", Category::Software);
        assert_cat(r"C:\Program Files (x86)\SomeApp", Category::Software);
    }

    #[test]
    fn downloads_is_personal() {
        assert_cat(r"C:\Users\l3268\Downloads", Category::Personal);
    }

    #[test]
    fn recycle_bin_is_safe() {
        let hit = classify(r"C:\$Recycle.Bin");
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn updater_residue_is_safe() {
        let hit = classify(r"C:\Users\l3268\AppData\Local\hanako-updater");
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn unknown_defaults_to_keep() {
        let hit = classify(r"C:\SomeRandomFolder\xyz");
        assert_eq!(hit.category, Category::Other);
        assert_eq!(hit.safety, Safety::Keep);
    }

    #[test]
    fn specific_rule_wins_over_generic() {
        // windows/winsxs 应先于泛化的 windows 命中
        let hit = classify(r"C:\Windows\WinSxS\amd64_something");
        assert_eq!(hit.friendly_name, "Windows 组件仓库 (WinSxS)");
    }

    // ---------- 新增规则：下载目录不是缓存 ----------

    #[test]
    fn baidu_download_dir_is_personal_not_cache() {
        let hit = classify(r"C:\Users\x\BaiduNetdiskDownload");
        assert_eq!(hit.category, Category::Personal);
        assert_eq!(hit.safety, Safety::Keep);
    }

    #[test]
    fn baidu_app_data_is_caution_cache() {
        let hit = classify(r"C:\Users\x\AppData\Roaming\BaiduNetdisk");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Caution);
    }

    #[test]
    fn wechat_files_is_personal() {
        assert_eq!(classify(r"D:\WeChat Files\wxid_123\FileStorage").category, Category::Personal);
        assert_eq!(classify(r"D:\Documents\xwechat_files").category, Category::Personal);
    }

    #[test]
    fn steamapps_is_software_keep() {
        let hit = classify(r"D:\Steam\steamapps\common\Game");
        assert_eq!(hit.category, Category::Software);
        assert_eq!(hit.safety, Safety::Keep);
    }

    #[test]
    fn minecraft_is_personal_keep() {
        let hit = classify(r"C:\Users\x\AppData\Roaming\.minecraft\saves");
        assert_eq!(hit.category, Category::Personal);
        assert_eq!(hit.safety, Safety::Keep);
    }

    #[test]
    fn conda_pkgs_is_caution() {
        assert_eq!(classify(r"C:\Users\x\miniconda3\pkgs").safety, Safety::Caution);
    }

    // ---------- 新增规则：friend-e 样本（WPS 边界 / 着色器缓存 / Keil 包） ----------

    #[test]
    fn wps_log_and_pdf_cache_are_safe() {
        let log = classify(r"C:\Users\x\AppData\Roaming\kingsoft\office6\log\wps.log");
        assert_eq!(log.friendly_name, "WPS 日志");
        assert_eq!(log.safety, Safety::Safe);
        let pdf = classify(r"C:\Users\x\AppData\Roaming\kingsoft\PDF\Cache\f.bin");
        assert_eq!(pdf.friendly_name, "WPS PDF 缓存");
        assert_eq!(pdf.safety, Safety::Safe);
    }

    #[test]
    fn kingsoft_local_caches_are_safe() {
        let up = classify(r"C:\Users\x\AppData\Local\Kingsoft\kupdateUI\cache\a.png");
        assert_eq!(up.friendly_name, "WPS 升级组件缓存");
        assert_eq!(up.safety, Safety::Safe);
        let of = classify(r"C:\Users\x\AppData\Local\Kingsoft\wpsoffice\cache\b.dat");
        assert_eq!(of.friendly_name, "WPS 程序缓存");
        assert_eq!(of.safety, Safety::Safe);
    }

    #[test]
    fn shadercache_generic_rule_hits_webview_apps() {
        // 豆包与元宝的非标准布局 ShaderCache 都应命中通用规则
        let db = classify(r"C:\Users\x\AppData\Local\Doubao\User Data\ShaderCache");
        assert_eq!(db.friendly_name, "着色器缓存");
        assert_eq!(db.safety, Safety::Safe);
        let yb = classify(r"C:\Users\x\AppData\Local\com.tencent.yuanbao\EBWebView\ShaderCache");
        assert_eq!(yb.friendly_name, "着色器缓存");
        // 浏览器自己的 ShaderCache 应先被更具体的浏览器规则命中，不落到通用规则
        let ch = classify(r"C:\Users\x\AppData\Local\Google\Chrome\User Data\ShaderCache");
        assert_ne!(ch.friendly_name, "着色器缓存");
    }

    #[test]
    fn pcsuite_is_personal_keep() {
        // 真机反例：vivo 办公套件的 pcsuite 目录藏 2GB 用户文档（云笔记同步），
        // 必须 Personal/Keep，绝不能当缓存/残留建议清理
        let hit = classify(r"C:\Users\x\AppData\Roaming\pcsuite\data\Note\Document\a.pdf");
        assert_eq!(hit.friendly_name, "vivo 办公套件数据 (pcsuite)");
        assert_eq!(hit.category, Category::Personal);
        assert_eq!(hit.safety, Safety::Keep);
    }

    #[test]
    fn keil_and_arm_packs_are_caution_software() {
        let keil = classify(r"C:\Users\x\AppData\Local\Keil_v5\ARM\PACK");
        assert_eq!(keil.category, Category::Software);
        assert_eq!(keil.safety, Safety::Caution);
        let arm = classify(r"C:\Users\x\AppData\Local\Arm\Packs\Keil\STM32F1xx_DFP");
        assert_eq!(arm.friendly_name, "Arm CMSIS 芯片支持包");
        assert_eq!(arm.safety, Safety::Caution);
        // needle 锚定在 arm/packs：不得误伤 Armoury 等 arm 前缀目录
        let armoury = classify(r"C:\Users\x\AppData\Local\ARMOURY CRATE Service");
        assert_ne!(armoury.friendly_name, "Arm CMSIS 芯片支持包");
    }

    // ---------- 内容启发式 ----------

    fn mb(n: u64) -> u64 {
        n * 1024 * 1024
    }

    #[test]
    fn profile_media_dominant_is_personal() {
        let mut p = [0u64; EXT_GROUP_COUNT];
        p[0] = mb(700); // media
        p[6] = mb(100);
        let hit = profile_classify(&p).unwrap();
        assert_eq!(hit.category, Category::Personal);
        assert_eq!(hit.safety, Safety::Keep);
    }

    #[test]
    fn profile_cacheish_is_caution_not_safe() {
        let mut p = [0u64; EXT_GROUP_COUNT];
        p[5] = mb(800); // cache-ish
        p[6] = mb(100);
        let hit = profile_classify(&p).unwrap();
        assert_eq!(hit.category, Category::Cache);
        // 推断出的缓存只能是 Caution，绝不能是 Safe
        assert_eq!(hit.safety, Safety::Caution);
    }

    #[test]
    fn profile_small_dir_returns_none() {
        let mut p = [0u64; EXT_GROUP_COUNT];
        p[0] = mb(10); // 不足 50MB 不猜
        assert!(profile_classify(&p).is_none());
    }

    #[test]
    fn profile_mixed_returns_none() {
        let mut p = [0u64; EXT_GROUP_COUNT];
        for i in 0..EXT_GROUP_COUNT {
            p[i] = mb(100); // 均匀混合，无法判断
        }
        assert!(profile_classify(&p).is_none());
    }

    #[test]
    fn ext_group_basic() {
        use std::path::Path;
        assert_eq!(ext_group(Path::new("a.mp4")), 0);
        assert_eq!(ext_group(Path::new("b.pdf")), 1);
        assert_eq!(ext_group(Path::new("c.zip")), 2);
        assert_eq!(ext_group(Path::new("d.exe")), 3);
        assert_eq!(ext_group(Path::new("e.rs")), 4);
        assert_eq!(ext_group(Path::new("f.tmp")), 5);
        assert_eq!(ext_group(Path::new("noext")), 6);
    }

    // friend-f 样本（学术/工程工作站）新增规则测试
    #[test]
    fn classify_islide_logs_is_safe_cache() {
        let hit = classify(r"C:\Users\x\AppData\Roaming\iSlide\iSlide Tools\Logs");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    // 2026-12-28 本机实证新增：PowerPoint 自动保存残留（压过泛化 appdata/roaming）
    #[test]
    fn classify_powerpoint_tmp_is_caution_cache() {
        let hit = classify(r"C:\Users\x\AppData\Roaming\Microsoft\PowerPoint\ppt339F.tmp");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.friendly_name, "PowerPoint 自动保存残留");
        assert_eq!(hit.safety, Safety::Caution);
        // 目录本身同样命中本规则，而不是落进"应用配置数据"泛化条目
        let dir = classify(r"C:\Users\x\AppData\Roaming\Microsoft\PowerPoint");
        assert_eq!(dir.friendly_name, "PowerPoint 自动保存残留");
    }

    // 20260811/20260812 样本新增规则测试
    #[test]
    fn classify_windows_old_beats_winsxs() {
        // Windows.old 自身及其内部子目录都必须命中 windows.old 条目，
        // 不能被 windows/winsxs、windows/system32 抢先。
        let hit = classify(r"C:\Windows.old");
        assert_eq!(hit.friendly_name, "旧系统残留 (Windows.old)");
        let inner = classify(r"C:\Windows.old\WINDOWS\WinSxS");
        assert_eq!(inner.friendly_name, "旧系统残留 (Windows.old)");
    }

    #[test]
    fn classify_livekernelreports_is_system_file() {
        let hit = classify(r"C:\Windows\LiveKernelReports\DripsWatchdog-20251010-1145.dmp");
        assert_eq!(hit.friendly_name, "内核诊断转储 (LiveKernelReports)");
        assert_eq!(hit.category, Category::SystemFile);
        assert_eq!(hit.safety, Safety::Caution);
    }

    #[test]
    fn classify_larkshell_is_personal_keep() {
        let hit = classify(r"C:\Users\x\AppData\Roaming\LarkShell-ka-salgjx554\sdk_storage");
        assert_eq!(hit.category, Category::Personal);
        assert_eq!(hit.safety, Safety::Keep);
    }

    #[test]
    fn classify_sogoupdf_log_is_safe_cache() {
        let hit = classify(r"C:\Users\x\AppData\Local\sogoupdf\log");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_meitu_is_safe_cache() {
        let hit = classify(r"C:\Users\x\AppData\Local\Meitu\XiuXiu\Cache");
        assert_eq!(hit.friendly_name, "美图秀秀缓存");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_huorong_quarantine_is_keep() {
        let hit = classify(r"C:\ProgramData\Huorong\Sysdiag\Quarantine");
        assert_eq!(hit.friendly_name, "火绒病毒隔离区");
        assert_eq!(hit.safety, Safety::Keep);
    }

    #[test]
    fn classify_miktex_cache_is_safe() {
        let hit = classify(r"C:\Users\x\AppData\Local\MiKTeX\fontconfig\cache");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_originlab_temp_is_safe() {
        let hit = classify(r"C:\Users\x\AppData\Local\OriginLab\102b\TMP");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_teamviewer_logs_is_safe() {
        let hit = classify(r"C:\Users\x\AppData\Local\TeamViewer\Logs");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_civ6_logs_is_safe() {
        let hit = classify(r"C:\Users\x\AppData\Local\Firaxis Games\Sid Meier's Civilization VI\Logs");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_daedalic_cache_is_safe() {
        let hit = classify(r"C:\Users\x\AppData\Local\Daedalic Entertainment GmbH\ShadowTacticsBladesoftheShogun\Cache");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_paradox_launcher_is_safe() {
        let hit = classify(r"C:\Users\x\AppData\Local\Paradox Interactive\launcher-v2\logs");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_slaythespire2_logs_is_safe() {
        let hit = classify(r"C:\Users\x\AppData\Roaming\SlayTheSpire2\logs");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_spiritcity_logs_is_safe() {
        let hit = classify(r"C:\Users\x\AppData\Local\SpiritCity\Saved\Logs");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_pal_logs_is_safe() {
        let hit = classify(r"C:\Users\x\AppData\Local\Pal\Saved\Logs");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_manorlords_logs_is_safe() {
        let hit = classify(r"C:\Users\x\AppData\Local\ManorLords\Saved\Logs");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_zotero_is_personal_keep() {
        let hit = classify(r"C:\Users\x\AppData\Roaming\Zotero");
        assert_eq!(hit.category, Category::Personal);
        assert_eq!(hit.safety, Safety::Keep);
    }

    #[test]
    fn classify_mathworks_is_personal_keep() {
        let hit = classify(r"C:\Users\x\AppData\Roaming\MathWorks");
        assert_eq!(hit.category, Category::Personal);
        assert_eq!(hit.safety, Safety::Keep);
    }

    #[test]
    fn classify_adobe_dunamis_is_software_keep() {
        let hit = classify(r"C:\Users\x\AppData\Roaming\com.adobe.dunamis");
        assert_eq!(hit.category, Category::Software);
        assert_eq!(hit.safety, Safety::Keep);
    }

    // 20260804 样本 + 用户机实证新增规则测试
    #[test]
    fn classify_lingma_home_is_caution_cache() {
        // VSC 插件形态：%USERPROFILE%\.lingma
        let hit = classify(r"C:\Users\x\.lingma\vscode\sharedClientCache");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Caution);
    }

    #[test]
    fn classify_lingma_localappdata_is_caution_cache() {
        // Qoder IDE 形态：%LOCALAPPDATA%\.lingma（必须命中 /.lingma 而非 appdata/local 泛化）
        let hit = classify(r"C:\Users\x\AppData\Local\.lingma\workingSpace");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Caution);
    }

    #[test]
    fn classify_topaz_is_caution_software() {
        let hit = classify(r"C:\ProgramData\Topaz Labs LLC\Topaz Gigapixel AI\models");
        assert_eq!(hit.category, Category::Software);
        assert_eq!(hit.safety, Safety::Caution);
    }

    #[test]
    fn classify_nvidia_app_is_caution_cache() {
        let hit = classify(r"C:\ProgramData\NVIDIA Corporation\NVIDIA App\UpdateFramework");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Caution);
    }

    #[test]
    fn classify_lghub_is_caution_cache() {
        let hit = classify(r"C:\ProgramData\LGHUB\cache");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Caution);
    }

    #[test]
    fn classify_memory_dmp_is_systemfile_keep() {
        let hit = classify(r"C:\Windows\MEMORY.DMP");
        assert_eq!(hit.category, Category::SystemFile);
        assert_eq!(hit.safety, Safety::Keep);
    }

    // 20260807 三样本新增规则测试
    #[test]
    fn classify_amdrssrext_cache_is_safe() {
        let hit = classify(r"C:\Users\abc\AppData\Local\AMD\AMDRSSrcExt\cache\foo.bin");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_amd_ppc_is_safe_cache() {
        let hit = classify(r"C:\Users\abc\AppData\Local\AMD\PPC\temp\A39F24CA.gz");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_3dmark_tmp_is_caution_cache() {
        let hit = classify(r"C:\ProgramData\UL\3DMark\tmp\benchmark");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Caution);
    }

    // 20260810 三样本新增规则测试
    #[test]
    fn classify_godot_is_personal_keep() {
        let hit = classify(r"C:\Users\x\AppData\Roaming\Godot\app_userdata");
        assert_eq!(hit.category, Category::Personal);
        assert_eq!(hit.safety, Safety::Keep);
    }

    #[test]
    fn classify_cocos_is_software_caution() {
        let hit = classify(r"C:\ProgramData\cocos\editors");
        assert_eq!(hit.category, Category::Software);
        assert_eq!(hit.safety, Safety::Caution);
    }

    // 2026-10-30 样本 + 本机实测新增规则
    #[test]
    fn classify_nuget_local_v3_cache_is_safe() {
        let hit = classify(r"C:\Users\x\AppData\Local\NuGet\v3-cache\abc");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_nuget_local_cache_is_safe() {
        let hit = classify(r"C:\Users\x\AppData\Local\NuGet\Cache\abc.nupkg");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_squirreltemp_is_safe() {
        let hit = classify(r"C:\Users\x\AppData\Local\SquirrelTemp\SquirrelSetup.log");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }

    #[test]
    fn classify_docker_log_is_safe() {
        let hit = classify(r"C:\Users\x\AppData\Local\Docker\log\host\docker.log");
        assert_eq!(hit.category, Category::Cache);
        assert_eq!(hit.safety, Safety::Safe);
    }
}
