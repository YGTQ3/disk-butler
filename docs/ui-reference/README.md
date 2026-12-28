# 高级功能 UI 设计基准（新增高级清理类功能一律沿用）

> 参考截图见本目录 PNG。以「系统深度清理(DISM)」「系统临时文件+更新缓存」为范式，新增同类高级功能务必复用此模式，保证体验一致。

## 新功能/可视化功能：先出 HTML 设计稿，确认后再改应用（经用户批准 · 2026-12-28 · 见 DEV-STANDARDS §二.13）
- 全新功能（非复用已有页面微调）或功能重点在可视化展示 → 先用单文件 HTML（可内嵌真实数据）出页面设计稿放本目录存档 → 用户确认视觉/层级/交互后再改 React 应用；要调整也先改 HTML 稿。
- 设计稿必须符合本软件已有风格（引用 `src/styles/tokens.css` 令牌、清新亲和风、沿用现有弹窗圆角/阴影/遮罩/淡入缩放），覆盖关键状态（选中/近期/空/深色）并在浏览器实检（可用无头截图自查）。范例：`ppt-tmp-modal-mock.html`。

## 标准交互流程（状态机）
`idle → intro(引导弹窗) → analyzing(只读分析) → analyzed(结果面板) → confirm(确认弹窗) → running → done(完成弹窗)`

## 三个弹窗（居中遮罩 `absolute inset-0 z-30 bg-black/30`，卡片 `max-w-lg rounded-2xl bg-surface p-7`，framer-motion 缩放入场）
1. **分析前引导弹窗**：标题「开始分析前，先看这 N 件事」+ 编号步骤（圆形序号徽章 `bg-primary`）+ 绿色底安全条「只读取信息，不删除不修改」+ 取消/确定开始。
2. **确认清理弹窗**：左上角图标 + 标题 + 编号要点（真正高危的用红色 `bg-[#FEF2F2]` 强调，低风险的用普通/绿色✓）+ 再想想/开始清理。
3. **完成庆祝弹窗**：`CheckCircle2` 大图标 + 「本次释放」大字(`text-4xl font-bold text-primary-dark`) + C盘剩余变化 + 「历史累计已释放」黄色胶囊 + 好的收下了。

## 结果面板（inline，两列，**核心样式**）
- 外层 `flex gap-3`。
- **左**：`flex-1 rounded-xl bg-bg p-3.5` 明细区。每行 `flex items-center justify-between`，**数字用更黑更粗字体** `<b class="text-sm text-[var(--color-text-main)]">`，标签用 `text-secondary`，形成对比、一眼看清。
- **右**：`w-56 rounded-xl bg-[var(--color-primary-soft)] p-4 text-center` **绿色底面板**，内含「预计可释放」大字 + **清理按钮就放在这个绿框里**（`w-full bg-primary`）。不适用的徽章（如"微软推荐"）按功能取舍，不强加。

## 内容多 ⇒ 独立弹窗承载（经用户要求 · 2026-12-28 · 缘由=PowerPoint 残留卡片内联列表可读性差）
- 高级功能的**额外清单/明细**（如按天分组的文件列表、可展开行、批量勾选）**不要塞进内联卡片**；卡片本体只做「入口 + 摘要 + 一个按钮」，内容一律起独立弹窗。
- 宽弹窗范式：`max-w-2xl` + `flex max-h-[86%] flex-col rounded-2xl bg-surface`（与现有弹窗同圆角/阴影/遮罩/淡入缩放），三段式：**头部**（图标块 + 标题 + 一行总览 + 重扫/关闭图标按钮）→ **主体**（`min-h-0 flex-1 overflow-y-auto` 独立滚动，行内信息用列对齐/等宽字体/选中高亮）→ **底部固定操作条**（`border-t` + 左侧已选汇总 + 右侧操作按钮）。
- 反馈/错误条（导出成功+打开文件夹、告警）放在主体与底部操作条之间；确认清理与完成仍走标准弹窗（红色确认 / 完成庆祝）。

## 操作结果通知 ⇒ 结果弹窗（经用户要求 · 2026-12-28 · 缘由=PowerPoint 导出反馈只用了一行内联绿条，太小易忽略）
- 凡产生实际结果的操作（**导出成功/失败、清理完成、保存/迁移完成**等）一律用**结果弹窗**告知，**不得只留一行内联提示条当通知**。
- 结果弹窗范式（复用「完成庆祝弹窗」结构，`w-full max-w-lg rounded-2xl bg-surface p-8 text-center shadow-card-hover`）：
  1. 大图标块（成功＝`bg-primary-soft` + `CheckCircle2` 44；0 成功/失败＝`bg-warn-bg-strong` + `AlertTriangle`）；
  2. 标题一句话说清结果（如「已导出 10 个 PowerPoint 副本」）；
  3. 主数字（`本次导出` + `text-4xl font-bold text-primary-dark` 大小；或 `本次释放`）；
  4. 一句补充说明（如「副本已改名为 .pptx —— 双击就能用 PowerPoint 打开核对」）；
  5. 详情卡片（`rounded-xl bg-bg px-4 py-3 text-left`：如「保存位置」+ 路径 `break-all` + `打开文件夹` 按钮）；
  6. 部分失败用告警框（`bg-warn-bg-strong text-warn-text`）列出失败项；主按钮「好的，收下了」/「知道了」关闭。
- 轻量 inline 消息或 toast 只用于非关键辅助提示（如「已重新扫描」）；涉及**产物位置/数据变更**的结果必须弹窗确认知情。范例：`ppt-tmp-modal-mock.html?state=exported`。

## 累计记账
所有清理路径（普通/DISM/系统级/新增）后端都必须 `stats::record(&app, freed)`，前端清完 `loadStats()`，让释放量并入历史累计。

## 红线
风险操作不允许"一个按钮直接清"——必须先只读分析给出预计释放量，让用户看清收益再决定；不到阈值(如 50MB)提示"可先不清"。
