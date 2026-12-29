# 清理白名单规则扩充 SOP（给 AI 与人类贡献者）

> 本文档是可执行规范：**逐字照做即可安全地新增一条清理项，无需自行发挥**。
> 适用文件：`src-tauri/src/cleanup.rs`
> 最高原则：**宁可漏掉 100 个可清理项，不可误伤 1 个用户文件。拿不准 = 不添加。**

---

## -1. 评估前的强制准备（硬性步骤，跳过则整份评估无效）

> 本节来自一次真实的外部模型评估事故：它没读现有代码，交了 40+ 条候选，其中 1/3 早已入库、
> 多条 needle 路径凭空臆造永不命中、还把微软登录令牌目录当成了安全缓存。

1. **先读现有规则**：打开 `src-tauri/src/cleanup.rs`，列出 `candidates()` 中全部现有 id 与路径；打开 `src-tauri/src/knowledge.rs`，列出 RULES 中全部 needle。评估报告开头必须附上这两份清单；
2. **逐条去重**：候选与现有规则重叠的，标注"已入库"并跳过，禁止作为新候选提交；
3. **路径实证**：每条候选必须写出一条真实完整路径（如 `C:\Users\x\AppData\Local\...`）。注意：`ProgramData`、`%USERPROFILE%\.nuget` 等目录**不在 AppData 下**，禁止臆造 `appdata/` 前缀；
4. **禁止通配符**：清理路径禁止用 `*` 通配整个厂商目录（如 `Adobe\*`、`NVIDIA\*`），只允许点名具体子目录；带版本号的目录用代码枚举（参考 `updaters`/`dingtalk-cache` 的写法）。

---

## 0. 开始前的自检（全部回答"是"才能继续）

| # | 问题 | 若答"否" |
|---|---|---|
| 1 | 该目录里的内容是**程序自动生成**的吗（不是用户亲手保存/下载的）？ | ⛔ 停止，禁止添加 |
| 2 | 删掉后程序能**自动重建**它（或按需重新下载）吗？ | ⛔ 停止，禁止添加 |
| 3 | 你能用一句话向完全不懂电脑的人解释"删了会怎样"吗？ | ⛔ 停止，先查资料 |
| 4 | 该路径能通过 `LOCALAPPDATA` / `APPDATA` / `USERPROFILE` 环境变量拼出吗？ | ⛔ 停止（禁止硬编码盘符和用户名） |
| 5 | 该目录**不含**任何账号、密码、聊天记录、文档、照片、下载成品吗？ | ⛔ 停止，禁止添加 |

### 永久黑名单（无论看起来多像缓存，都禁止加入白名单）

- 任何名字含 `download`（下载目录是**成品**，不是缓存）——真实事故：`BaiduNetdiskDownload` 曾被误判为缓存
- `WeChat Files` / `WXWork Files` 等聊天软件数据目录（含聊天记录和收发文件）
- 网盘同步目录（OneDrive / 百度网盘 / 坚果云 等）——**例外**：网盘客户端内嵌浏览器 web cache（Cache/Code Cache/GPUCache 三件套）不在此限。下载成品在独立目录（如 `BaiduNetdiskDownload`/`QuarkDownload`），web cache 可再生；`electron-cache` 规则命中后只清三件套，不碰用户数据/登录凭证（Cookies 在 `Network\` 独立目录）。现网实证：quark-cloud-drive 被 electron-cache 收编 3.3G（0827 样本），跑一个多月无事故
- conda 的 `pkgs` 目录（与环境存在硬链接，删了会损坏环境）
- 浏览器 `User Data` 下除 `Cache`/`Code Cache`/`GPUCache` 以外的任何目录（含密码、Cookie、历史）
- 任何 `Documents` / `Desktop` / `Pictures` / `Videos` 下的路径
- 回收站（已有专门实现，走 Shell API，不走文件白名单）
- **登录凭证与令牌类目录**：`TokenBroker`、`IdentityCache`、`Credentials`、`.ssh`、`.aws` 等——**名字带 Cache 也不许碰**。真实反例：`Microsoft\TokenBroker\Cache` 曾被外部模型判为"安全缓存"，它实为微软账户登录令牌，删除会导致账号登录异常

---

## 1. 三个字段的判定表（照查，不许自创）

### 1.1 `safety`（安全等级，二选一）

| 值 | 判定标准 | 例子 |
|---|---|---|
| `"safe"` | 删除后**用户完全无感**，或最坏情况只是"某软件下次启动稍慢" | Temp、npm 缓存、着色器缓存 |
| `"caution"` | 删除有**用户可感知的代价**（要重新下载大文件 / 丢断点 / 变慢好几分钟） | HuggingFace 模型、IDM 分块、JetBrains 索引 |

> 没有第三个值。觉得比 caution 更危险 = 回到第 0 节 ⛔ 禁止添加。

### 1.2 `kind`（清理分型，改 `kind_of()` 函数）

| 值 | 判定标准 | 默认勾选行为（自动，勿手改） |
|---|---|---|
| `"junk"` | 纯垃圾：残留、报告、过期安装包，**留着没有任何好处** | safe 且非微小 → 默认勾选 |
| `"cache"` | 性能缓存：**留着能让软件跑得更快**，删了要重建 | 仅磁盘空间紧张时默认勾选 |
| `"data"` | 含用户数据或进度（断点、回收站） | **永不默认勾选** |

改法：在 `kind_of()` 的 match 中把新 id 加入对应分支；**不在任何分支里 = 自动归 cache**（这是安全默认，多数新项什么都不用改）。

```rust
fn kind_of(id: &str) -> &'static str {
    match id {
        "temp" | "updaters" | "crash-reports" => "junk",   // junk 加这里
        "idm-dwnldata" | "recycle-bin" => "data",          // data 加这里
        _ => "cache",                                       // 其余自动 cache
    }
}
```

### 1.3 文案（`name` / `description` / `impact`，按句式模板填空）

- `name`：`中文名 (英文原名)`，例：`"Yarn/pnpm 缓存"`、`"临时文件 (Temp)"`
- `description`：一句话回答"**这是什么**"。句式：`「XX 软件/系统的 XX 用途文件」`。禁止术语堆砌，禁止"垃圾""无用"等恐吓词。
- `impact`：回答"**删了会怎样**"，必须以下列三种开头之一：
  - `"没有影响。<顺带说明重建机制>"` —— 仅限 safe
  - `"几乎没有影响。<说明微小代价>"` —— 仅限 safe
  - `"⚠ <具体代价>。<什么情况下不该删>"` —— caution 必须用这种
- 检验：把 description+impact 读给一个想象中的长辈听，他能决策 = 合格。

---

## 2. 添加步骤（复制模板填空）

### 第 1 步：在 `candidates()` 函数中追加

按路径根选择插入位置：`LOCALAPPDATA` 项放 `if let Some(local)` 块内，`APPDATA` 项放 `if let Some(roaming)` 块内，用户主目录项放 `if let Some(home)` 块内。

**模板 A：固定路径（首选）**
```rust
out.push(Candidate {
    id: "xxx-cache",              // 全小写-连字符，全局唯一
    name: "XX 缓存",
    description: "XX 软件的 XX 文件。",
    impact: "没有影响。XX 会在需要时自动重建。",
    safety: "safe",
    paths: vec![local.join("Vendor").join("Cache")],  // 只允许 join 拼接
});
```

**模板 B：路径存在才收录（多个候选位置时用）**
```rust
let mut found: Vec<PathBuf> = Vec::new();
for p in [local.join("A").join("Cache"), local.join("B").join("Cache")] {
    if p.exists() {
        found.push(p);
    }
}
if !found.is_empty() {
    out.push(Candidate { id: "...", /* 同模板 A */ paths: found });
}
```

> 引擎保证（你不用做任何事）：空目录自动隐藏、大小自动计算、只删目录**内容**不删目录本身、使用中文件自动跳过、微小项自动标注。
>
> **例外条款（经用户批准 · 2026-12-29 · 缘由=AppData 空壳根并入「软件残留与数据盘点」高级功能 · docs/07 候选20）**：上述「只删目录内容不删目录本身」只约束常规清理引擎（`cleanup.rs`）。经用户勾选 + 二次确认的独立高级模块（如 `residue.rs` 软件残留与数据盘点）允许删除目录本身；其中**空壳根清理**还必须同时满足：①只对整棵目录 0 文件的空壳根逐级 `remove_dir`（非空即失败，天然并发兜底），不得改用递归删除；②清理时当场重扫确认仍符合收录条件（仍 0 文件、仍过保护名单/年龄门槛），不满足即拒绝并提示重新扫描；③保护名单、≥7 天门槛、默认不勾、二次确认不得省。**（2026-12-29 同日现状：空壳根功能已按用户指示因误删风险隐藏——`residue.rs` 与 `Cleanup.tsx` 的 `EMPTY_ROOT_ENABLED=false`，扫描不收录空壳根、清理拒绝空壳根；本例外条款暂停适用，重新启用前不得删改。）**

### 第 2 步：若是 junk 或 data，更新 `kind_of()`（见 1.2；cache 跳过此步）

### 第 3 步：同步磁盘透视知识库

清理白名单里的每条路径，都应在 `knowledge.rs` 有对应规则（用户在透视页看到它时能得到一致解释）。按《RULES-KNOWLEDGE.md》添加，safety 映射：cleanup 的 `safe`→knowledge 的 `Safe`，`caution`→`Caution`。

---

## 3. 验收（全部通过才能提交）

```powershell
cd src-tauri; cargo test -j 2 -q      # 必须全绿
cd ..; npx tsc --noEmit               # 必须 0 错误（本任务通常不涉及前端）
npm run tauri dev                     # 真机验证
```

真机核对清单：
- [ ] 新项出现在正确分组（垃圾残留/性能缓存/含个人数据）
- [ ] "查看详情"展开的路径与预期完全一致，**没有多出任何意外路径**
- [ ] caution 项显示黄色"谨慎"徽章且未默认勾选
- [ ] 实际执行一次清理，确认只删了列出的位置，且原目录仍存在（空壳保留）

提交信息格式：`feat(cleanup): 新增 XX 清理项（safe/caution, junk/cache/data）`

---

## 4. 完整反例复盘（为什么这些规则长这样）

**事故**：早期版本把 `BaiduNetdiskDownload` 按目录名匹配成"网盘缓存"。它实际是用户从网盘**下载成品的存放目录**——如果它进了清理白名单，用户会丢失所有下载的文件。

**教训固化成的规则**：第 0 节问题 1/5、永久黑名单第一条、以及 knowledge.rs 中"下载类目录一律 Personal/Keep 且规则前置"。

**记住**：目录名像缓存 ≠ 是缓存。判断依据永远是**内容归属**（程序自动生成 vs 用户主动获得），不是名字。

---

## 5. 样本命中统计方法（拿到样本先算这个，不用每次从头想）

**目的**：量化"已有规则帮用户多少"——每个样本的 白名单可清 / 知识库解释 / 红线 三类体量。样本 JSON 只到**目录一级**（name/sizeMB/cacheHits/flags），没有子路径字节，所以一切数字都是**上限**；精确字节唯一途径是真机跑 `list_items()`（逐路径 dir_size）。

**口径（四条铁律，顺序执行）**：

1. **红线先排除**：目录名含 Tencent / QQ / QQEX / Baidu / baidunetdisk / WeChat / xwechat / 微信开发者 / Packages / Package Cache / Programs → 归「红线」，永不进可清。即使 cacheHits 命中解释规则也不代表能清。
2. **ProgramData / USERPROFILE 顶层一律「解释」**：白名单全部基于 LOCALAPPDATA / APPDATA / USERPROFILE 子路径，ProgramData 条目（哪怕 UL\3DMark、Package Cache）只算 knowledge。
3. **白名单可清判定**：目录名 + cacheHits 子串同时匹配下表才对得上规则。**命中子串 ≠ 整目录可删**——白名单只删列出的子路径（如 AMD 14.6G 只删 AMDRSSrcExt\cache + PPC\temp + Radeonsoftware\cache）。
4. **黑名单重叠降级**：命中含 `TokenBroker` / `IdentityCache` / `Credentials` 的条目，即使有其他可清子路径也不上报「可清」（登录凭证风险 > 收益）。

### 目录名 → 清理规则 速查表（按 cleanup.rs 白名单结构）

| 规则 id | 命中条件（目录名 + cacheHits 子串） | 实际可清 |
|---|---|---|
| `temp` | 顶层 `Temp`（localAppData） | 整目录 |
| `updaters` | 目录名含 updater（Quark/123pan/xmind/apifox/scnet/fiddler…） | 整目录，注意排除合法升级保留目录 |
| `crash-reports` / `D3DSCache` | `CrashDumps` / `D3DSCache` | 整目录 |
| `gpu-cache` | local 顶层 `AMD` 含 `AMDRSSrcExt\|PPC\|Radeonsoft`；`Steam` 含 `ShaderCache\|htmlcache`；`D3DSCache` | 只 AMD/Steam 下列出的子路径 |
| `doubao-shadercache` | `Doubao` hits 含 `ShaderCache` | User Data\ShaderCache |
| `androidstudio-logs` | `Google` hits 含 `AndroidStudio` | 各 AndroidStudio*\log、tmp |
| `browser-cache` | `Microsoft\Edge`/`Google\Chrome`/`360Chrome`/`360se6`/`Quark` 等目录，hits 含 `Default\Cache|Code Cache|GPUCache` | **只清 User Data\Default 三件套**；hit 到 \ShaderCache/\temp/\log 不算可清 |
| `wps-cache` | 顶层 `kingsoft`（local 及 roaming）hits 含 `office6\|kupdateUI\|wpsoffice` | 只出 cache/log 子目录 |
| `electron-cache` | 任意非红线目录 hits 含 `blob_storage; Cache; Code Cache`（指纹三件套并存） | 只清三个 Cache 子目录（Chrome 指纹规则） |
| `vscode-cache` | roaming `Code` hits 含 `CachedData` | CachedData、Code Cache、GPUCache 等 |
| `onedrive-logs` | `Microsoft` hits 含 `OneDrive` | 仅 OneDrive\logs（注意命中里别混入 TokenBroker） |
| `islide-logs` | roaming `iSlide` | iSlide Tools\Logs |

### 一句话结论

- 数字上报时**必须先声明口径**：「白名单可清=上限（目录级），真实值请见 list_items」，「知识库解释=只透传解释不可一键清」。
- 红线 + ProgramData + TokenBroker 重叠检出，是每次统计的固定检查项。
