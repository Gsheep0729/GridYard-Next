# GridYard-Next 深度体验重塑决策文档（Reform Decision）

- **日期**：2026-12-25
- **角色**：Staff 级产品架构师 + Principal Design Engineer
- **基准**：`main @ 129c6bb`；证据来自 [决策准备交接单](../handoffs/2026-12-25-design-reform-decision-prep-handoff.md) 与本轮对关键源码坐标的定点抽查（见附录 A）
- **文档性质**：**提案 / 决策建议**。本文不修改任何源码、规格、决策登记或测试；凡涉及需求口径、协议字段、错误码、安全参数、偏好键集、表结构或新增依赖的条目，均标注 `需 DEC`，必须走 **「在 `docs/decisions/DECISION-REGISTER.md` 登记并获用户确认 → 修订 `docs/specs/`（当前 FROZEN v1.1）/ ADR → 再实现」** 的治理路径（`AGENTS.md` §3.6）。**本文任何条目都不代表已获批准。**
- **验证口径**：本轮**未运行**任何构建、测试、打包或 Oracle。文中所有“现状”结论均为**静态读码**；凡引用测试基线（如核心 `571/571`、前端 7+12+14 项）均转述自既有交接收据，状态为 `NotRun（本轮）`。

> [!IMPORTANT]
> **最终拍板摘要（5 行）**
> 1. **根因不是视觉，是“人”不是一等公民 + 三条关键链路没接线**：桌面端 UDP 发现被硬编码关闭（`main.rs:395`）、本机完整身份与端口无处可见（`views.tsx:180`、`format.ts:64-69`）、设备/历史/偏好全部只活在内存（`dto.rs:256-280` 无任何查询命令）。不先补这三条，任何 UI 重排都救不了“找到人→配对→发东西”闭环。
> 2. **IA 收敛为 4 个顶层入口：会话（默认）/ 群发与队列 / 手机传文件 / 设置**；左栏“常用设备（已配对、持久化）+ 附近设备（未认证候选）”双层；单人聊天与文件传输合并为**一条统一时间线**。
> 3. **找人漏斗 6 级，用户永远不需要手输 64 位 ID**：自动发现 → 常用设备静默重连 → **只输对方 IP 的单播询问**（复用既有 `Hello`，零线协议改动）→ 连接名片/离线二维码 → 临时中继邀请 → 高级手动（折叠）。所有路径都只产出“未认证候选”，信任仍只由配对码/指纹核对建立。
> 4. **后端增量补齐 17 项（B1–B17）**，按 4 个 DEC 批次登记（建议编号 `DEC-024`～`DEC-027`），严格向后兼容：不改既有字段语义、不删改 53 个错误码、不放松任何 fail-closed。
> 5. **工程防线**：单一图标数据源 `icons_data.ts`；`static_hygiene` 新增 14 条确定性门禁；`PRODUCT.md`/`DESIGN.md` + `AGENTS.md` 强制阅读钩子（改 `AGENTS.md` 属治理动作，需用户确认并同步 SHA 指纹）；**只保留 1 个仓内主审查清单**，UI 任务期间禁止叠加全局设计类 Skill。

---

## 目录

1. [模块 1：现状根因诊断（五维）](#模块-1现状根因诊断五维)
2. [模块 2：产品心智模型与信息架构终极决策](#模块-2产品心智模型与信息架构终极决策)
3. [模块 3：UI 体验反推的业务逻辑与后端功能补齐清单](#模块-3ui-体验反推的业务逻辑与后端功能补齐清单)
4. [模块 4：异常流优先与核心状态矩阵](#模块-4异常流优先failure-first与核心状态矩阵)
5. [模块 5：视觉去 Slop 治理与 Agent 工程化防线](#模块-5视觉去-slop-治理与-agent-工程化防线)
6. [模块 6：分阶段实施路线图与验证闭环](#模块-6不计成本的分阶段实施路线图与验证闭环)
7. [需产品负责人最终拍板的 5 个关键分歧点](#需产品负责人最终拍板的-5-个关键分歧点)
8. [附录 A：证据索引](#附录-a证据索引) ／ [附录 B：诚实边界](#附录-b诚实边界与本轮未做事项)

---

## 模块 1：现状根因诊断（五维）

### 1.0 总判断

当前产品给人的“工程调试面板感”有两层根因，且**第二层比第一层致命**：

1. **结构层**：信息架构以“功能模块”切分（6 个平铺 Tab），而不是以“人/设备 + 会话”为中心；同一台设备在 3 个视图中重复出现，聊天与传输被拆成互不相干的页面。
2. **链路层**：产品承诺的三条基本链路在桌面端**未接线或是占位**——①局域网自动发现；②本机身份对外暴露；③设备/历史/偏好持久化。因此即使把 UI 打磨得再精致，真实用户依旧“打开软件 → 列表为空 → 不知道怎么让同学连上我”。

> [!WARNING]
> 结论 F1（发现未启用）意味着：当前“发现与信任”页的设备列表在真实桌面运行中**不会有任何自动发现结果**。这一点必须在任何视觉工作之前修复，否则所有截图评审都建立在不可达的数据状态上。

### 1.1 致命发现速览（链路层，已定点核对）

| 编号 | 发现 | 证据 | 用户后果 |
| :--- | :--- | :--- | :--- |
| F1 | 桌面 `CoreConfig.disco_bind` 硬编码 `None`；`NetNode` 仅在 `Some(configured)` 时绑定发现 socket 并 `spawn_discovery` | `apps/desktop-tauri/src-tauri/src/main.rs:395`；`crates/gridyard-net/src/node.rs:320-326, 357-365`；`crates/gridyard-core/src/runtime.rs:185` | 同网段设备永远“找不到” |
| F2 | 本机 `device_id` 仅以 `shortPeerId`（8…6 截断）显示；`listenPort` 写入 state 但从未渲染；监听端口默认 `0`（内核随机） | `views.tsx:180`；`shared/format.ts:64-69`；`state.ts:157-158`；`main.rs:370-373` | 发现失效时，用户**物理上无法**把“我的完整 ID + 端口”告诉同伴；重启后端口还会变 |
| F3 | `relay_host_enabled: false`，而 `RelayHost::start` 在该开关为假时返回 `PermissionDenied(relay_host_not_authorized)`；UI 却无条件展示“开启宿主”；`issue_relay_invites` 在 UI 无入口 | `main.rs:397`；`crates/gridyard-net/src/relay.rs:72-75`；`views.tsx:390-430` | AP 隔离兜底路径（T2）在产品上不可用，按钮必败 |
| F4 | `CoreCommand` 23 个命令中**没有任何查询类命令**；`peers_cache` 表存在但核心生产路径从不读写；`chat_messages`/`transfer_sessions` 只写不回读给前端 | `crates/gridyard-core/src/dto.rs:256-280`（`TAGS`）；`crates/gridyard-storage/src/schema.rs:74-79`；`history.rs:360,408` | 重启即失忆：无常用设备、无会话历史、无传输记录 |
| F5 | `pick_files()` 返回 `Vec::new()`，`pick_directory()` 返回 `None` | `apps/desktop-tauri/src-tauri/src/ipc.rs:233-240`；`main.tsx:279-330` | “选择文件”“更换接收目录”在 Linux 上是死路；`DiskPublishUnsupportedFs` 唯一恢复按钮失效 |
| F6 | 门户除 `GY_DISABLE_PORTAL=1` 外总是启动，端口取环境变量默认 `8443`，完全不读 `app_preferences.web_portal_enabled/web_portal_port`；`WebPortalAction` 无 start/stop | `main.rs:365-376, 401-408`；`dto.rs:57`；`gridyard-storage/src/prefs.rs:24-27` | 门户总是暴露在局域网、无开关、设置不落库；与规格 `03` §3.4 默认关闭口径不一致 |
| F7 | 门户只有上传路由，无“桌面→手机”方向；桌面无二维码 | `crates/gridyard-web-portal/src/routes.rs:68-80`；`views.tsx:1213-1330` | 手机每次手输 `https://<ip>:<port>`；需求文档 D2 的“收发”与规格 `04` §1.1 单向实现存在口径差 |
| F8 | 群发复选框仅按“已满 10 台”禁用，不看 `trustState` | `views.tsx:697-715`（`fanoutSelectedPeerIds.length >= MAX_FANOUT_RECIPIENTS`） | 用户可勾选未配对/锁定设备做无效操作，后端再 fail-closed 拒绝 |
| F9 | `--gy-z-toast: 400` > `--gy-z-modal: 300` | `docs/design/tokens.css:159-160` | 普通 Toast 会盖住指纹错配/明文 HTTP 高危确认弹窗 |
| F10 | `TOAST_AUTO_DISMISS_MS = 2600`，设计规范为 4s | `apps/web-ui/shared/toast_queue.ts:4`；`docs/design/03-screens-and-security-ux-spec.md:129` | 回执一闪而过；契约漂移 |
| F11 | 明文 HTTP 确认弹窗不接收也不渲染 `portal.urls` | `components.tsx:235-320`；`docs/handoffs/T-015-handoff.md:46` | 开启明文模式后用户不知如何切回 HTTPS |
| F12 | 启动只发 `Started { history_available }`，无历史回填事件 | `runtime.rs:241-246` | “微信式左栏 + 历史会话”无数据来源 |
| F13 | 指纹栅格对差异组追加 `" [≠]"` 文本 | `components.tsx:180, 667` | 4×4 等宽栅格被撑歪，核对体验受损 |

### 1.2 五维诊断

#### 维度 ①：信息架构（IA）

| # | 问题 | 证据 | 根因判断 |
| :--- | :--- | :--- | :--- |
| IA-1 | 6 个顶层 Tab 平铺，把“对象”（设备、门户）与“功能”（聊天、备份、诊断）并列 | `main.tsx:57-63`：发现与信任 / 传输与群发 / 直连聊天 / 局域网门户 / 备份与偏好 / 设置与诊断 | 按代码模块而非用户任务切分导航 |
| IA-2 | 同一台设备在 3 处重复：`PeersView` 列表、`ChatView` 会话对象栏、`TransfersView` 群发复选 | `views.tsx:77`、`views.tsx:957`（`selectedPeer` 于 `:975, :1085`）、`views.tsx:697-715` | 缺少“设备”这一贯穿全局的一等实体 |
| IA-3 | 设计目标 6 界面（雷达/队列/配对/门户/诊断/设置与备份）与实际 6 Tab 不一致：配对仪式散落在卡片与弹窗；诊断降级为设置页底部卡片 | `docs/design/03` §1.1；`views.tsx:1641`（`SettingsView`）、`:1678`、`:1831-1900` | 规格与实现双向漂移，无一方被当作权威 |
| IA-4 | 低频的“备份与偏好”占一级导航；最高频的“找人/加人”没有主入口（手动表单藏在设备页卡片中） | `main.tsx:62`；`views.tsx:79-141` | 导航权重与使用频率倒挂 |
| IA-5 | 聊天 Tab 依赖 `selectedPeerForChat`，在 F1 导致设备为空时永远是空态 | `views.tsx:957-1101` | 聊天与设备生命周期强耦合却分处两页 |

#### 维度 ②：心智模型

| # | 问题 | 证据 | 根因判断 |
| :--- | :--- | :--- | :--- |
| MM-1 | 产品向用户暴露的是“信任状态机 + 连通层级 + 协议票据”，而不是“联系人 + 会话” | `views.tsx:163`（“四态 fail-closed 信任管理”）；`components.tsx` 的 `TierBadge`/`TrustBadge` | 实现模型直接投射为用户模型 |
| MM-2 | 无账号产品缺少“熟人安定感”：信任库只用于底层校验，未转化为持久联系人 | `trust_pins.json` 与 `peers_cache` 物理隔离且后者未接线（F4） | 缺少“已配对设备 = 常用联系人”的映射层 |
| MM-3 | 身份表达只有“完整 64-hex 或截断短串”两极：列表用截断串当身份（`shortPeerId`），既不利于识别，又违背“指纹零截断”的精神 | `format.ts:64-69`；`views.tsx:180` | 身份展示规则未定义：何处展示名字、何处展示完整指纹 |
| MM-4 | 中继、门户、兼容发布等“兜底能力”与主流程同权重展示，用户被迫理解它们 | `views.tsx:390-455`（中继宿主卡与票据表单常驻设备页） | 例外能力未“按需浮现” |

#### 维度 ③：操作路径

| 路径 | 当前步骤与断点 | 证据 |
| :--- | :--- | :--- |
| 找人 | 打开 → 列表为空（F1）→ 手动表单要求对方 `64-hex peer_id + IP + 端口`（`buildManualTarget`）→ 对方无处查看自己的完整 ID 与端口（F2）→ **死路** | `views.tsx:96-141`；`dto.rs:30-35`（`DtoTarget{peer_id, addresses, …}`） |
| 配对 | 需先有 `DtoTarget` 才能 `start_pairing`；配对码与指纹核对在卡片与弹窗之间跳转 | `views.tsx:224-293`；`components.tsx` `SasPairingDialog` |
| 发文件给一个人 | 必须切到“传输与群发”，在 12 选 10 群发选择器中勾 1 台——单人发送被建模成“群发的特例” | `views.tsx:508-760` |
| 选择文件/换目录 | 按钮调用空壳命令，只能拖拽或手填绝对路径（F5） | `ipc.rs:233-240` |
| 用 AP 隔离兜底 | “开启宿主”必败（F3）；邀请无入口；加入票据要手填 `pairing_id (32 hex)` 等 4 个字段 | `views.tsx:390-455` |
| 手机传文件 | 门户总开着但无开关（F6）；手机手输 URL（F7） | `main.rs:401-408` |
| 重启后继续 | 设备、会话、传输记录全部清空（F4/F12） | `state.ts:149`（全部内存态） |

#### 维度 ④：视觉 / 文案卫生

| 类别 | 证据（文件:行） |
| :--- | :--- |
| 源码与决策号泄漏 | `views.tsx:123-135`（`pairing_id 须为 32 位小写 hex`、`expires_at_ms 须为十进制 u64 字符串`、`mac_hex …`）；`:163`（`fail-closed`）；`:393`、`:1037`（`DEC-016`）；`:1678`（`R3`）；`:1825`（`CoreCommand::SetCompatPublishMode`、`gridyard-net`、`publish_compat_journaled`）；`:1831-1900`（`claimedRootCause: null · guessesAllowed: false · redacted: true`、`observedFacts`）；`main.tsx:529`（`StoreCorruptOrUnreadable`、`fail-closed`） |
| 分隔符拼词 | `main.tsx:445`（`纯内网 · 零公网依赖`）、`:502`；交接扫描显示 ` · ` 出现于 7 个文件 |
| 默认态徽章滥用 | 顶栏常驻 `纯内网 · 零公网依赖` / 材质 / `DMABUF 已禁用`（`main.tsx:444-455`）；`TrustBadge` 对“已信任”用成功色 |
| 内联样式与魔法数 | `views.tsx` 9 处 `style={{…}}`（325, 337, 422, 1056, 1364, 1405, 1407, 1421, 1785），含 `160px/110px/140px/200px` |
| 卡片套娃与无焦点 | `views.tsx:1811, 1887`（`gy-card` 内套 `gy-card-muted`）；所有视图为全宽卡片堆叠，单屏多个主按钮 |
| 指纹栅格撑歪 | `components.tsx:180`（`" [≠]"`） |
| 图标双源 | `shared/icons.ts` 41 defs vs `desktop/icons.tsx` 39 case，名称交集 35、两份独立几何 |
| 单文件巨型视图 | `views.tsx` 1939 行承载 6 个视图 |

#### 维度 ⑤：异常状态

| # | 问题 | 证据 |
| :--- | :--- | :--- |
| EX-1 | 全局持久横幅直接打印错误码与工程术语 | `main.tsx:485-529` |
| EX-2 | 恢复动作无效：`DiskPublishUnsupportedFs` 的“更换本地接收目录”调用空壳选择器 | `views.tsx:573-590` + `ipc.rs:239-240` |
| EX-3 | 恢复动作必败：中继宿主（F3） | `relay.rs:72-75` |
| EX-4 | 层级错误：Toast 盖住高危确认（F9）；Toast 过短（F10） | `tokens.css:159-160`；`toast_queue.ts:4` |
| EX-5 | 后端未连接/IPC 失败仅 1 条自动消失的 Toast，无持久态与重试 | `main.tsx` bootstrap 路径（交接 §4.4 场景 8） |
| EX-6 | 无“对端离线/最近可见”诚实状态：`peer_connection_changed` 只反映已建链，无存在性观测 | `dto.rs:651`（事件存在）；无存在性探测命令（F4） |
| EX-7 | 明文 HTTP 模式无“切回 HTTPS 地址”（F11） | `components.tsx:235-320` |
| EX-8 | 配对冷却、错配锁定的恢复路径分散在 Toast 与设备卡片，缺少就地倒计时与一步动作 | `views.tsx:276-293`；`state.ts` 中 `pairing_failed` 处理 |

---

## 模块 2：产品心智模型与信息架构终极决策

### 2.1 心智模型拍板

**决策 D2-1：GridYard 的用户心智 = “我的设备通讯录 + 和每台设备的一条对话”，局域网/信任/路径都是这条对话的“状态”，不是导航。**

| 实现概念 | 用户概念（唯一用词） | 何时可见 |
| :--- | :--- | :--- |
| `Trusted` | 已配对 | 常态**不挂彩色徽章**，仅在检查器中以文字出现 |
| `Untrusted` | 未配对 | 附近设备行尾显示“配对”按钮 |
| `Pending` | 配对中 | 行内进度 + 配对码 |
| `Revoked` | 已解除配对 | 灰色文字 + “重新配对” |
| `MismatchLocked` | 身份不一致，已暂停 | 红色徽章（异常，置顶） |
| `StoreCorruptOrUnreadable` | 配对记录读不出来 | 全局持久横幅 |
| SAS 6 位码 | 配对码 | 配对弹层 |
| RPK 指纹（64-hex） | 设备指纹 | 配对弹层、检查器；**永远完整展示** |
| Tier0 直连 | 直连 | 常态不显示；仅在非直连时显示路径 |
| Tier2 中继 | 经中继 | 琥珀徽章（异常态） |
| Tier4 门户 | 手机网页 | 门户页内 |
| R3 诊断 | 连接排查 | 设备检查器“连接排查”入口 |

> 本表即 `PRODUCT.md` 术语表的初版（模块 5）。“信任”一词在用户界面统一替换为“配对”，避免抽象术语；“安全”二字永不出现（既有门禁）。

**决策 D2-2：身份展示二元规则——要么展示名字，要么展示完整 64 位指纹，禁止截断短串作为身份。**
- 列表、时间线标题：只展示设备名（用户备注名优先于对方自报名）。
- 同名冲突时：附加 IP 地址作为区分（不是指纹片段）。
- 配对弹层、检查器、名片预览：完整 64-hex 4×4 栅格，前 16 与后 16 高亮（沿用既有分级展示规则）。
- 依据：`shortPeerId`（`format.ts:64-69`）当前被当作身份展示于 `views.tsx:180`，既无辨识力又与“零截断”相悖。**弃选“保留短串辅助识别”**：短串会诱导用户只核对片段，等于培养错误的核对习惯。

### 2.2 顶层导航终极决策

**决策 D2-3：收敛为 4 个顶层入口。**

| 入口 | 定位 | 吸收的现有视图 |
| :--- | :--- | :--- |
| **会话**（默认首页） | 设备通讯录 + 单设备统一时间线（聊天 + 文件） | `PeersView` 的设备与配对部分、`ChatView` 全部、`TransfersView` 的单人发送 |
| **群发与队列** | 1 拖 N 群发画布 + 全局传输总览 | `TransfersView` 的群发与队列部分 |
| **手机传文件** | 门户开关、二维码、PIN、指纹、会话 | `PortalView` |
| **设置** | 我的设备 / 文件与目录 / 外观 / 连接排查 / 高级（中继宿主、兼容发布、备份导出、关于） | `BackupView` + `SettingsView` + `PeersView` 中的中继宿主卡 |

**被弃方案与理由：**

| 方案 | 弃选理由 | 代码依据 |
| :--- | :--- | :--- |
| 保留 6 Tab 只改名与美化 | 设备仍分裂在 3 页；聊天与文件永远无法成为同一条对话；不解决 IA-2/IA-5 | `views.tsx:77/508/957` 三处各自维护设备列表 |
| 5 Tab（保留独立“聊天”） | 独立聊天页无法承载传输卡片，“和某人对话里发文件”这一核心心智缺失 | `ChatView` 与 `TransfersView` 完全不共享状态切片 |
| 按设计 `03` 的 6 界面（雷达/队列/配对/门户/诊断/设置） | 配对与诊断都是“针对某台设备”的动作，独立成页会让用户脱离对象上下文；雷达页与会话页职责重叠 | `03` §1.1；`start_pairing`/`probe` 均以单个 `DtoTarget` 为参数（`dto.rs:30-35`） |
| 3 入口（群发并入会话） | 1 拖 N + 全局队列是独立任务形态（批量、跨设备监控），塞进会话会污染单设备时间线 | `fanout.rs:17`（`FANOUT_MAX_SELECTED = 10`）是独立调度器 |

> 依赖：本决策要求设计规格 `docs/design/03` 的“目标 6 界面”章节在实施阶段同步改写（设计文档，非冻结规格，无需 DEC，但需在 `PRODUCT.md` 中声明以本决策为准）。

### 2.3 主视图布局

**决策 D2-4：三栏主从布局，窄窗降级为两栏 + Sheet。**

```text
┌──────────┬──────────────────┬──────────────────────────────┬──────────────────┐
│ 导航轨    │ 左栏 280px        │ 主区：统一时间线               │ 检查器 320px      │
│ 56px     │ [我的设备] 一行入口 │ 标题：设备名  路径（仅异常时）   │ （默认收起）       │
│ 会话      │ 搜索/添加设备       │ ──────────────────────────── │ 设备名 / 备注编辑  │
│ 群发与队列 │ ▼ 需要处理 (n)     │  消息气泡 / 传输卡片按时间混排   │ 完整指纹 4×4      │
│ 手机传文件 │ ▼ 常用设备         │  待接收卡片：接收 / 拒绝        │ 最近地址与可达性   │
│ 设置      │ ▶ 附近设备 (n)     │ ──────────────────────────── │ 连接排查          │
│          │                   │ [附件] 输入框……       [发送]    │ 解除配对          │
└──────────┴──────────────────┴──────────────────────────────┴──────────────────┘
```

- 断点：`≥1180px` 三栏；`960–1179px` 检查器变右侧 Sheet；`<960px` 左栏与时间线二选一（返回按钮），检查器为底部 Sheet。验收视口 `1280×800` 与 `760×540`（沿用 T-015/T-017 口径）。
- 每屏**唯一主按钮**：会话页 = “发送”；群发页 = “发送给 N 台设备”；门户页 = “开启手机传文件”/“关闭”；设置页无主按钮。
- 顶栏删除三枚默认态胶囊（`main.tsx:444-455`）。“纯内网”是产品属性，写入“设置 → 关于”；`DMABUF 已禁用` 降为“设置 → 高级 → 渲染”只读事实。

### 2.4 左栏组织：常用设备 vs 附近设备

**决策 D2-5：左栏三段，固定顺序。**

1. **需要处理**（仅当非空时出现）：身份不一致锁定、待接收文件、配对进行中。这是唯一允许彩色徽章聚集的区域。
2. **常用设备**（已配对，持久化，常驻）：按“最近互动时间”排序；每行 = 设备名（备注优先）+ 在线圆点（在线 / 最近可见 “3 小时前” / 离线灰显）+ 未读数 / 待接收数。离线设备仍可点开翻看历史、编辑草稿。
3. **附近设备**（未认证候选，默认展开、可折叠）：来自自动发现、单播询问、名片解析；行尾唯一动作“配对”。附近列表**不持久化**（候选不是关系）。

**被弃方案**：
- *单一列表按信任态排序*：已配对与陌生候选混排，用户无法建立“熟人区”的安定感（`ai_slop.md` §二-3）。
- *附近设备独立成“雷达页”*：发现到配对的路径被页面切换打断。
- *附近设备也持久化*：未认证候选落库会让“曾经出现过的陌生名字”长期占位，并诱导用户把“见过”误解为“认识”；`peers_cache` 的注释也明确它是展示缓存而非信任依据（`gridyard-storage/src/model.rs:507`，交接 §4.3 B3）。

**数据来源**：常用设备 = `trust_pins.json` 中 `Trusted/Revoked/MismatchLocked` 的设备 ∪ `peers_cache` 展示信息（需 B3）；在线状态 = 存在性询问（B13）+ `peer_connection_changed`。**信任裁决永远只读 `trust_pins.json`**，`peers_cache` 只提供名字、备注、最近地址等展示字段。

### 2.5 单人会话与文件传输流融合

**决策 D2-6：统一时间线（Unified Timeline）是会话页唯一主体。**

时间线条目（前端派生模型，不改线协议）：

```ts
type TimelineItem =
  | { kind: "chat"; direction: "in" | "out"; status: "pending" | "sent" | "delivered" | "failed"; ... }
  | { kind: "transfer"; direction: "in" | "out"; phase: "offered" | "accepted" | "transferring"
      | "verifying" | "saved" | "interrupted" | "failed" | "rejected" | "cancelled"; ... }
  | { kind: "system"; event: "paired" | "path_changed" | "identity_mismatch" | "unpaired"; ... };
```

- **来源**：实时事件（`chat_*`、`transfer_*`、`trust_changed`、`peer_connection_changed`）+ 历史回填（B4）。按 `(timestamp, 稳定 ID)` 排序；回填与实时事件按 `session_id`/`msg_id` 去重。
- **交互**：拖入文件到会话页 = 发给当前设备（`send_files`）；附件按钮同理；接收请求以卡片内联“接收 / 拒绝 / 改接收位置”，不再弹窗；进度、续传、从头重发、取消均在卡片内完成；“对方已完整保存”仅在协议四级确认后出现。
- **系统条目**：配对完成、路径从直连变为经中继、身份不一致等以居中细文本插入时间线，让“发生了什么”可追溯。
- **不伪造**：无“已读”；聊天状态止于“已送达”（`chat_delivered`）。

**被弃方案**：*聊天与传输上下分栏*（同屏两个滚动区，时间关系丢失）；*传输以“附件消息”形式内嵌但进度去全局队列看*（单设备场景下来回跳转，违背“在同一条对话里完成”）。

### 2.6 群发 / 全局队列 / 手机门户 / 高级诊断归属

| 能力 | 归属 | 拍板理由 |
| :--- | :--- | :--- |
| 1 拖 N 群发 | 「群发与队列」主画布：拖文件 → 选设备（仅**已配对且未锁定**可勾选，上限 10）→ “发送给 N 台设备” | 与后端 `FANOUT_MAX_SELECTED=10`（`fanout.rs:17`）对齐；未配对/锁定行置灰并给“去配对 / 查看锁定原因”直达 |
| 全局传输队列 | 同页下半区：进行中 / 已完成 / 需要处理 三段；单人传输也在此汇总（只读镜像，操作仍可用） | 会话页回答“和他之间发生了什么”，队列页回答“我所有东西现在怎样了” |
| 手机门户 | 独立顶层入口「手机传文件」 | 它的对象是“我自己的手机/任意浏览器”，不是一台已配对设备；有独立生命周期（开关、PIN、会话） |
| 连接排查（R3） | 主入口：设备检查器 → “连接排查”；次入口：设置 → 连接排查（选择设备后执行） | 诊断永远针对某台获准设备（`probe` 参数为 `DtoTarget`），放进设备上下文最自然；双栏“观察到的事实 / 无法判断”保留，术语不暴露 |
| 临时中继宿主 | 设置 → 高级 → 临时中继；另在“找不到对方”的空态漏斗第 5 级按需浮现 | 低频兜底能力，按需出现（MM-4） |
| 兼容发布模式 | 设置 → 高级 → 文件保存方式（默认关闭，开启需确认） | 例外能力；原子无覆盖为默认铁律 |
| 备份导出 | 设置 → 高级 → 导出摘要 | 低频 |

### 2.7 多级找人漏斗（无账号 + 大局域网 + 不手输 64-hex）

**决策 D2-7：6 级漏斗，逐级自动降级，每级都只产出“未认证候选”，信任只由配对码 + 指纹核对建立。**

```mermaid
flowchart TD
    A["打开会话页"] --> L1{"L1 自动发现：同网段广播 Hello"}
    L1 -- "出现在附近设备" --> P["配对：6 位配对码 + 完整指纹核对"]
    L1 -- "没找到" --> L2{"L2 常用设备：已配对设备的最近地址单播询问"}
    L2 -- "在线" --> S["直接进入会话"]
    L2 -- "不是老朋友 / 没应答" --> L3{"L3 只输对方 IP：单播询问 Hello"}
    L3 -- "对方应答" --> P
    L3 -- "无应答 / 不知道 IP" --> L4{"L4 连接名片：粘贴文本或扫离线二维码"}
    L4 -- "解析成功并可达" --> P
    L4 -- "三层不可达（AP 隔离）" --> L5{"L5 临时中继邀请"}
    L5 -- "加入成功" --> P
    L5 -- "不可用" --> X["诚实告知：当前没有可达路径 + 连接排查"]
    L4 -. "高级用户" .-> L6["L6 高级手动：完整字段表单（默认折叠）"]
    P --> S
```

| 级别 | 用户操作 | 后端机制 | 是否需要手输 ID | 新增能力 |
| :--- | :--- | :--- | :--- | :--- |
| L1 自动发现 | 无（打开即见）；空态“重新扫描” | 启用 `disco_bind`，启动双脉冲 `Hello`；新增有界 `rescan_peers` | 否 | B1 |
| L2 常用设备 | 无 | 对已配对设备的缓存地址做有界单播 `Hello` 询问；依赖**稳定监听端口** | 否 | B3、B13、B14 |
| L3 只输 IP | 输入对方屏幕上“我的设备”显示的 IP（如 `10.12.3.45`） | 向该私网 IP 的发现端口单播 `Hello`（`is_reply` 应答携带 `peer_id/pubkey/device_name/tcp_port`，`hello.rs:40-57`；`disco.rs:249-250` 已校验 `peer_id` 由公钥派生）；复用 `start_with_disco_targets` 的目标白名单（`node.rs:273-282`、`disco.rs:32`） | 否 | B2 |
| L4 连接名片 | “复制我的名片”发给同学；对方粘贴（剪贴板自动识别）或扫二维码 | 应用层名片编解码 → 生成 `DtoTarget` → 既有 `start_pairing` | 否 | B5、B10 |
| L5 中继邀请 | 一方在设置开启临时中继并生成邀请；另一方粘贴邀请（整串识别） | 修复 `relay_host_enabled` 授权接线 + `issue_relay_invites`/`join_relay` UI | 否 | B9 |
| L6 高级手动 | 展开“高级连接”，字段级表单 | 既有 `buildManualTarget` | 是（仅此级） | 文案与校验整改 |

**关键设计决定：**

1. **L3“只输 IP”是本漏斗的胜负手**。它把“64 位 ID + IP + 端口”降到“一个 IP”，且**零线协议改动**：`Hello`/`DiscoPing`/`DiscoPong` 已存在，发现目标白名单已限定回环/私网/链路本地/ULA/受限广播（`disco.rs:31-34`）。前提是双方发现端口为规格既定端口；若本机发现端口被占用而回退到临时端口（`node.rs:240-254`），“我的设备”面板须明确提示“别人无法只用 IP 找到你，请改发名片”。
2. **名片格式拍板**：纯文本令牌 `GY1-` + Crockford Base32（大写，字符集完全落在 QR 字母数字模式内，二维码更小），载荷 = 版本 ‖ `peer_id`(32B) ‖ TCP 端口 ‖ 地址列表（≤4 个 IPv4/IPv6 字面量）‖ 可选自报名（≤32B UTF-8）‖ CRC-32。**弃选 `gy://` URL Scheme**：需要在三平台安装器注册系统协议处理器，引入“网页一点即唤起本地应用”的新攻击面，且与零公网/零外链口径冲突。**弃选 JSON/Base64**：Base64 含小写与 `+/`，QR 只能用字节模式且易被聊天软件误改。CRC 只防手抄错误，**不防篡改**——防冒充由配对码与指纹核对完成，界面不得暗示“名片可验证身份”。
3. **名片预览必须展示完整指纹**：解析后显示“对方自称：张三的笔记本；设备指纹：<完整 64-hex 栅格>”，主按钮“连接并配对”。若该 `peer_id` 已是已配对设备，则仅更新最近地址（展示字段），不触碰信任状态。
4. **所有漏斗出口只能到“配对”或“已配对设备的会话”**：任何级别都不提供“跳过核对”。名片、IP 询问、发现结果被篡改时，最坏结果是连接失败或配对码不一致（`SasMismatch` → 冷却），不会建立错误信任。

### 2.8 「我的设备」面板（漏斗的另一半）

**决策 D2-8：本机身份可见性是漏斗的前置条件，放在左栏顶部一行入口，点开为 Sheet。**

内容：设备名（可改，写 `device_name` 偏好）/ 局域网地址列表（来自 `host.rs` 枚举，可单独复制）/ 监听端口 / **完整 64-hex 设备指纹（4×4 栅格 + 复制）** / “复制我的名片” / “显示名片二维码” / 发现状态（“同网段的人能自动看到你” 或 “自动发现不可用，请发名片”）。

> 依据：F2/F13；`state.ts:157-158` 已持有 `listenPort` 却未渲染——这是纯前端即可先行的第一刀。

---

## 模块 3：UI 体验反推的业务逻辑与后端功能补齐清单

### 3.0 治理批次（建议登记编号，均未获批）

| 批次 | 建议编号 | 范围 | 涉及冻结物 |
| :--- | :--- | :--- | :--- |
| 批次 A：发现与找人 | `DEC-024`（提案） | B1、B2、B5、B13、B14 | `CoreCommand/CoreEvent` 增量、`app_preferences` 新键 `listen_port`、名片交换格式（新规格附录） |
| 批次 B：持久化与回填 | `DEC-025`（提案） | B3、B4、B11、B12 | `peers_cache` 迁移 `v2`（新增列）、查询类命令与回填事件 |
| 批次 C：门户与中继生命周期 | `DEC-026`（提案） | B7、B9、B10 | `WebPortalAction` 增量 `start/stop`；门户默认关闭口径落实；中继宿主显式授权 |
| 批次 D：宿主能力与依赖 | `DEC-027`（提案） | B6、B15、B16 | 新增 Tauri 插件依赖（需 `cargo-deny` 与离线缓存）、`open_receive_dir` 命令 |

> 统一约束（每个批次登记时都须写明）：①只做**增量**，既有 `core_dtos.v1.json` 夹具与语义不改（沿用 `DEC-023` 先例）；②不删改 53 个错误码，如需新码单独列出；③同步 `apps/web-ui/shared/schemas.ts`（Zod v4）、`contract_parity.test.mjs`、`state.ts` reducer 与 `error_catalog.ts`；④`#![forbid(unsafe_code)]`、无 `unwrap/expect/panic`、Actor + 有界通道纪律不变。

### 3.1 补齐清单（B1–B17）

| # | 用户痛点场景 | 新增 / 改造的业务功能设计 | 安全底线核查 | 涉及模块与复杂度 |
| :--- | :--- | :--- | :--- | :--- |
| **B1** 启用发现 + 重新扫描 | 同网段同学打开了软件，我的“附近设备”永远空；空态的“重新扫描”按钮无从实现（F1；`disco.rs` 仅启动时双脉冲） | 桌面组合根把 `disco_bind` 设为规格既定发现端口（绑定失败沿用既有临时端口回退并上报“仅可被名片找到”）；新增命令 `rescan_peers`：每次固定 2 脉冲、间隔 `DISCOVERY_PULSE_INTERVAL`、UI 侧 10s 冷却；新增事件 `discovery_state_changed { listening, port_is_default }` 供“我的设备”面板显示 | 目的地址仍受 `is_allowed_disco_target` 限制（回环/私网/链路本地/ULA/受限广播）；应答速率 ≤32/s（`MAX_DISCOVERY_RESPONSES_PER_SECOND`）；`PeerDiscovered` 仍只是未认证候选，不改信任库；零 DNS/公网 | `apps/desktop-tauri/main.rs`（S）、`gridyard-core` 命令/事件（S）、`gridyard-net` 复用 `spawn_discovery`（S）、UI（S）；合计 **M**；`需 DEC`（批次 A） |
| **B2** 只输 IP 单播询问 | 对方在另一栋楼同一校园网，广播到不了，但他能告诉我他的 IP | 新增命令 `inquire_peer { address: IP 字面量 }`：向该地址发现端口单播 `Hello`（`is_reply=false`），在 3s 窗口内收应答 `Hello`；成功产出 `peer_discovered`（来源标记 `inquiry`），失败产出 `inquiry_failed { reason: no_reply }` | 地址仅接受 IP 字面量且必须通过 `is_lan_or_loopback`（拒绝公网 IP，不解析主机名）；每次 ≤2 包，UI 冷却 5s，全局复用 32 pkt/s 预算；应答 `Hello` 沿用 `peer_id == peer_id_from_pubkey(pubkey)` 一致性校验（`disco.rs:249-250`）；结果是候选，配对仍须核对 | `gridyard-net` 新 `NetCommand`（M）、`gridyard-core`（S）、UI 输入框（S）；**M**；`需 DEC`（批次 A，新增命令；无线协议字段变化） |
| **B3** 常用设备持久化 | 每次打开左栏空空荡荡；给同学起的备注重启就没了（F4） | `peers_cache` 迁移到 `v2`：新增 `alias`（≤64B）、`last_addrs_json`（≤4 个 IP 字面量）、`last_tcp_port`；核心在 `PeerDiscovered`/`PairingCompleted`/`TrustChanged`/`PeerConnectionChanged` 时经存储 FIFO 写 Actor `upsert`；新增命令 `list_known_peers` → 事件 `known_peers_snapshot`；新增命令 `set_peer_alias` | `peers_cache` 只作展示，信任裁决只读 `trust_pins.json`；不存密钥/PIN/指纹以外的身份材料；备份导出纳入 `alias`（非密钥）但仍排除私钥与 `trust_pins.json`；未认证候选**不写入**（仅已配对设备落库） | `gridyard-storage` 迁移+测试（M）、`gridyard-core`（M）、UI（S）；**L**；`需 DEC`（批次 B，表结构 + `docs/specs/03` 修订） |
| **B4** 历史回填 | 昨天发给室友的 3GB 资料是否已保存？重启后完全看不到（F4/F12） | 新增命令 `load_peer_timeline { peer_id, before_ms?, limit ≤ 100 }` → 事件 `peer_timeline_page { items, has_more }`，从 `chat_messages`/`transfer_sessions`/`transfer_items` 读取；新增 `list_recent_conversations { limit ≤ 50 }` 用于左栏排序与未读 | 只读、分页有界；脱敏（相对路径/最终文件名，不含绝对路径、不含密钥）；历史库不可用时降级为“历史暂不可用”，**不影响收发**（与 `history_available` 语义一致，`runtime.rs:241-246`） | `gridyard-storage` 已有 `list_sessions/list_chat_messages`（S）、`gridyard-core` DTO（M）、UI reducer（M）；**L**；`需 DEC`（批次 B） |
| **B5** 连接名片编解码 | 跨网段时要手抄 64 位 ID + IP + 端口（F2） | `apps/web-ui/shared/connect_card.ts`：`encodeCard(self)` / `decodeCard(text)`，格式见 §2.7；输入框与剪贴板粘贴自动识别 `GY1-` 前缀；解析结果 → `DtoTarget` → 既有 `start_pairing` | 名片按不可信输入处理：Zod 校验（`peer_id` 64 位小写 hex、地址必须为私网/链路本地/ULA 字面量、端口 1–65535、名字长度）；后端 `DtoTarget` 既有 `deny_unknown_fields` 校验仍生效；名片不建立信任；界面不出现“验证/保护”类暗示 | `apps/web-ui/shared` + 单测（S）、UI（S）；**S–M**；`需 DEC`（批次 A：新交换格式须写入规格附录，便于未来移动端/CLI 互通） |
| **B6** 真实文件/目录选择器 | Linux 上点“选择文件”“更换接收目录”没反应；磁盘不支持防覆盖保存时唯一恢复按钮失效（F5） | 推荐引入 Tauri 官方对话框插件实现 `pick_files`/`pick_directory`（三平台原生对话框）；批准前的过渡：设置页提供可用的路径输入框 + 即时校验（`set_receive_dir`），按钮文案如实写“输入文件夹路径” | 返回路径仍经前端 `isSafeAbsolutePath` 与后端 `set_receive_dir` 校验；对话框只返回路径，文件字节不经 JS/IPC；插件仅在 `apps/desktop-tauri`（独立 workspace），核心 crate 零 GUI 依赖不变；新依赖须过 `cargo-deny`、许可登记与离线缓存 | `apps/desktop-tauri` `ipc.rs`（S）、依赖治理（M）、UI（S）；**M**；`需 DEC`（批次 D，新增依赖） |
| **B7** 门户启停与偏好落库 | 门户一直开着我也不知道；端口改了重启又变回 8443（F6） | `WebPortalAction` 增量 `start` / `stop`；`CoreRuntime` 按需启停 `Portal` 实例；启动时读 `web_portal_enabled`（默认 `false`）与 `web_portal_port`；开关与端口变更写回偏好；`GY_PORTAL_PORT` 降为开发覆盖 | 启停只改监听生命周期，不放松 Host/Origin/`Sec-Fetch-Site`、PIN（5 次锁 60s）、256-bit Token、15min/12h 会话上限；`stop` 时撤销全部会话、清理 `.part`；HTTP 兼容档不落库（`prefs.rs:6`）且仍 10 分钟自动关闭 | `gridyard-core` runtime（M）、`gridyard-web-portal` 生命周期（M）、`main.rs`（S）、UI（S）；**M–L**；`需 DEC`（批次 C：`WebPortalAction` 增量 + 默认关闭口径落地） |
| **B8** 信任态前置拦截 | 群发时能勾上未配对/锁定的设备，点发送才报错（F8） | 抽出纯函数 `canSelectFanoutPeer(peer)`：仅 `Trusted` 且非锁定、信任库可读时可选；其余置灰 + 行尾“去配对 / 查看锁定原因 / 修复配对记录”；会话页对未配对设备以配对 CTA 替代输入框 | 与后端 `TrustedMatch` 闸门双保险；不提供任何跳过选项；置灰必须附文字原因（不只靠颜色） | `apps/web-ui` 纯前端；**S**；无需 DEC |
| **B9** 临时中继可用化 | AP 隔离时“开启宿主”按钮必败，邀请没有入口（F3） | 新增偏好或会话级显式授权：用户在“设置 → 高级 → 临时中继”打开时，组合根以 `relay_host_enabled=true` 启动宿主（默认关闭、每次启动不自动恢复）；UI 接入 `issue_relay_invites`/`relay_invited`（整串邀请可复制、可二维码）与 `join_relay`（整串粘贴识别，去掉 `pairing_id/expires_at_ms/mac_hex` 字段级表单） | 仍为显式授权、默认关闭；`relay.rs` 配额/TTL/容量不变；`DEC-016` 端点侧拒聊不变；邀请凭据不进日志、不进 Toast 文本；中继只承载端到端加密流 | `apps/desktop-tauri`（S）、`gridyard-core`（S）、UI（M）；**M**；`需 DEC`（批次 C：授权开关语义） |
| **B10** 离线二维码 | 手机每次手输 `https://192.168.x.x:8443`（F7） | `apps/web-ui/shared/qr.ts`：零依赖纯 TS QR 编码器（字节 + 字母数字模式，版本 1–10，纠错 M），输出 SVG；用于门户 HTTPS 地址与连接名片 | 只生成本地 SVG，零网络请求、零外链；**明文 HTTP 兼容档不生成二维码**（必须手动输入，避免把临时明文模式“美化”成常态）；不引入 npm 依赖 | `apps/web-ui/shared` + 金样本单测（M）、门户页/我的设备 UI（S）；**M**；无需 DEC（纯前端，无协议/依赖变化） |
| **B11** 偏好读写 | 主题、动效、接收目录、设备名重启丢失 | 新增 `get_preferences` → `preferences_snapshot`、`set_preference { key, value }`，仅接受既有 12 个封闭键（`prefs.rs:4`）+ 批次 A 的 `listen_port` | 封闭键集不随意扩充；非法值回退默认；不含密钥；`receive_dir` 走既有校验；HTTP 兼容档仍不落库 | `gridyard-core`（S）、`storage::prefs`（S）、UI（S）；**S–M**；`需 DEC`（批次 B） |
| **B12** 诚实在线与加载态 | 不知道对方在不在；启动时界面闪空 | 设备在线状态三值：在线（近 60s 有应答或已建链）/ 最近可见（时间）/ 未知；启动先渲染骨架与“正在载入历史”；本地服务断开持久横幅 + “重试连接本地服务” | 在线只反映观测事实，不推测原因；不把未知路径显示成直连；不伪造已读 | `apps/web-ui`；**S–M**；依赖 B3/B13 |
| **B13** 稳定监听端口 | 端口默认 `0` 随机，每次重启变化，常用设备的缓存地址和名片立刻失效（`main.rs:370-373`） | 新偏好键 `listen_port`：首次启动由内核分配后持久化；之后优先绑定该端口，失败沿用 `LISTEN_FALLBACK_PORTS=8` 回退并更新偏好与“我的设备”面板 | 不开放特权端口；不做 UPnP/端口映射（零公网）；端口变化通过 `Hello.tcp_port` 自然传播 | `main.rs`（S）、`storage::prefs`（S）；**S**；`需 DEC`（批次 A：封闭键集扩充 + `docs/specs/03` §3.4 修订） |
| **B14** 已配对设备存在性询问 | 常用设备列表全是灰的，不知道谁在线 | 新增 `refresh_presence`：仅对**已配对**设备的缓存地址单播 `Hello`；启动 1 次 + 窗口前台时每 60s 1 次 + 用户手动刷新；单轮 ≤3s；应答 `peer_id` 必须与已钉扎设备一致才点亮 | 仅已配对设备、仅私网地址、复用 32 pkt/s 预算；应答未认证，只用于“在线”提示，实际连接仍走 TLS RPK 校验（伪造应答最多导致“显示在线但连接失败”，不会建立信任）；可在设置中关闭 | `gridyard-net`（M）、`gridyard-core`（S）、UI（S）；**M**；`需 DEC`（批次 A） |
| **B15** 系统通知 | 窗口最小化到托盘时，同学发来的文件请求无人知晓，超时失败 | 待接收请求与新消息触发系统通知；内容遵循既有 `notification_privacy` 偏好（隐藏文件名/消息正文）；托盘图标显示待处理数 | 通知文本不含指纹、PIN、路径；不含“安全”措辞；新增通知插件依赖须过许可审查 | `apps/desktop-tauri`（M）、依赖治理（M）；**M**；`需 DEC`（批次 D）；排在 Phase 4 |
| **B16** 打开所在文件夹 | 文件保存了，却要自己去文件管理器找（设计 `03` §3.3 要求“打开所在目录”） | 新增宿主命令 `reveal_saved_item { session_id, item_index }`：后端解析出接收目录内的真实路径后，用系统文件管理器**定位/打开目录** | 只打开目录、不执行文件；路径由后端从会话记录解析，前端不提交路径；目标必须位于接收目录内 | `apps/desktop-tauri`（S–M）、`gridyard-core`（S）；**M**；`需 DEC`（批次 D） |
| **B17** 门户“桌面→手机”下载 | 想把电脑里的文件发到手机 | **本轮不做**，列为独立后续项：需新下载路由、按文件的范围令牌、流式响应、大小上限、审计与红队评审 | 不得在本次改造中顺手加入；单独 DEC + 规格 `04` 修订 | `gridyard-web-portal`（L）；**L**；`需 DEC`（独立） |

### 3.2 明确不做的“体验捷径”（防止后续 Agent 越界）

| 捷径 | 拒绝理由 |
| :--- | :--- |
| 已配对设备“自动接收”默认开启 | 违背接收者知情权；`auto_accept_incoming` 现仅测试可开（`main.rs:400`）。改为：时间线内一键接收 + 系统通知（B15）。若未来要做，必须是逐设备显式开启的独立 DEC |
| 名片/二维码“扫码即信任” | 名片无防篡改能力；信任只由配对码 + 指纹核对建立 |
| 身份不一致时提供“仍然信任” | `MismatchLocked` 严禁直通 `Trusted`；唯一出口是“解除锁定并重新配对” |
| 磁盘不支持防覆盖保存时“强行保存” | 违背原子无覆盖铁律；只给“换文件夹”与（默认关闭的）兼容保存方式 |
| 中继下“临时允许聊天” | `DEC-016`：α/β 禁止；GA 前改为“每会话独立开关、默认关闭、常驻『经中继』徽章”——届时按该 DEC 实施，不在本次提前开放 |
| 用 mDNS/外部 DNS 让“输入设备名”就能找到人 | `mdns-sd` 归 Phase 2（`AGENTS.md` 阶段门禁）；当前以 L3 只输 IP 替代 |

---

## 模块 4：异常流优先（Failure-First）与核心状态矩阵

### 4.1 文案总规则

1. 不出现任何内部枚举、决策号、协议字段：`DEC-`、`CoreCommand`、`fail-closed`、`observedFacts`、`R3`、`u64`、`MismatchLocked`、`StoreCorruptOrUnreadable`、`pairing_id`、`ticket_id`、`mac_hex`、`expires_at_ms` 等。
2. 不出现“安全”二字（既有门禁）；不写“加密保护”“绝对可靠”等承诺式措辞。
3. 只陈述观察到的事实；无法判断时明说“无法判断原因”，不猜根因。
4. 每条错误 = **发生了什么（一句）+ 影响范围（一句，可选）+ 一个主恢复动作**；次要动作最多 1 个。
5. 技术细节通过“复制排查信息”按钮导出（JSON 文本），不渲染为可见文本。

### 4.2 失败与边界场景（14 个）

| # | 场景 / 规范码 | 现状（源码事实） | 目标文案 | 一步恢复动作 |
| :--- | :--- | :--- | :--- | :--- |
| 1 | 附近没有设备 / Wi-Fi 禁止设备互相发现 / 对方没开 | 列表恒空（F1）；空态文案提示“AP 可能抑制广播”但发现根本未启用 | “还没找到其他设备。可能对方没打开 GridYard，或者当前 Wi-Fi 不允许设备互相发现。” | 主：`输入对方的 IP`；次：`用连接名片`（底部小字链接：重新扫描） |
| 2 | 只输 IP 无应答（B2 `no_reply`） | 不存在此能力 | “这个地址 3 秒内没有回应。对方可能没打开 GridYard，或者你们之间的网络不通。” | 主：`改用连接名片`；次：`连接排查` |
| 3 | 名片格式错误 / 地址是公网 IP | 现为字段级 hex 报错（`views.tsx:123-135`） | “这段内容不是有效的连接名片。请让对方重新复制一次。”（公网：“名片里的地址不在局域网内，GridYard 只连接局域网设备。”） | 主：`重新粘贴` |
| 4 | 设备身份不一致（`TrustMismatch` → 锁定；`TrustMismatchPersistFailed`） | 横幅打印错误码；弹窗按钮含内部状态名；需回设备页操作 | 标题：“这台设备的身份和上次配对时不一致，已暂停与它互传。” 正文：“为防止被冒充，已断开连接并停止自动重连。请当面或通过电话确认对方是否重装过系统或更换了设备。”（写入失败追加：“锁定状态未能保存，请先处理配对记录的问题。”） | 主：`对比设备指纹`（并排完整 64-hex）→ 确认后 `解除锁定并重新配对`（二次确认为内联展开，非嵌套弹窗） |
| 5 | 配对码不一致 / 连续 3 次失败冷却 60s（`SasMismatch`、`PairingCooldownLocked`） | 仅 Toast，文案含业务码 | “配对码不一致，本次配对已取消。”／“不一致的次数太多，配对暂停 60 秒。请先确认双方屏幕上的数字完全相同。” | 主：倒计时结束后 `重新配对`（倒计时期间按钮置灰并显示剩余秒数，不可绕过） |
| 6 | 等待对方确认配对超时（`PAIRING_WAIT_TIMEOUT_MS=120_000`） | 弹窗文案未区分超时 | “对方 2 分钟内没有确认，配对已取消。” | 主：`重新配对` |
| 7 | 经中继时聊天被拒（`ChatRelayForbidden`） | 横幅含“按开发期…策略”，输入禁用，草稿保留 | “现在是经中继连接，聊天只在直连时可用，文件可以照常发送。你的草稿已保留。” 发送失败气泡：“未发送：当前连接方式不支持聊天” | 主：`发送文件`；次：`查看连接方式` |
| 8 | 大文件传输中断（`Interrupted`） | 有“继续传输”，但重启后记录消失（F4） | “连接中断了。已完成的文件已保存，其余可以从断点继续。” | 主：`继续传输`；次：`取消未完成部分` |
| 9 | 续传时源文件变化（`SourceChanged`、`ManifestMismatch`、`CorruptedMeta`、`DigestMismatch`） | 副标题出现字段名 | “源文件在中断后被修改过，无法从断点续上。已保存的文件不受影响。” | 主：`重新发送未完成的文件` |
| 10 | 磁盘不支持防覆盖保存（`DiskPublishUnsupportedFs`） | 恢复按钮调用空壳选择器（F5） | “这个文件夹所在的磁盘不支持不覆盖原文件的保存方式，本次接收已停止，没有覆盖任何文件。” | 主：`换一个接收文件夹`（B6 后为原生对话框；过渡期为路径输入框）；绝不提供强行保存 |
| 11 | 接收目录不存在/无权限/磁盘满（`PermissionDenied`、`IoError`、`DiskFull`） | 仅 Toast | “无法写入接收文件夹（不存在、没有权限或空间不足）。”／“磁盘空间不足，还差约 1.2 GB。” | 主：`换一个接收文件夹`；待接收卡片保留，可换目录后再接收 |
| 12 | 配对记录损坏/读不出（`StoreCorruptOrUnreadable`、`TrustPinsCorrupted`） | 横幅含枚举名与 `fail-closed` | “本地配对记录读不出来。为避免连错设备，自动连接和互传已暂停，历史记录仍可查看。” | 主：`备份并重建配对记录`（`repair_trust_store`），完成后提示逐台重新配对；所有发送/配对入口置灰并写明原因 |
| 13 | 本地服务未响应 / IPC 失败 / 浏览器预览 | 1 条自动消失的 Toast | “GridYard 的本地服务没有响应，暂时无法收发文件或配对。” | 主：`重新连接`（重新获取宿主环境与门户快照并恢复事件订阅）；持久横幅，不自动消失 |
| 14 | 手机端 PIN 错 5 次锁 60s（`PinLocked60s`） | 手机端文案含“会话令牌已作废轮换” | 手机：“PIN 连续输错 5 次，请 60 秒后再试。” 桌面：“有人连续输错 PIN，已锁定 60 秒。” | 桌面主：`换一个 PIN`；刷新页面不能绕过（以后端锁态为准） |
| 15 | 明文 HTTP 临时模式开启中 | 弹窗无 HTTPS 地址（F11） | “现在是明文 HTTP 临时模式，传输内容没有加密，10 分钟后自动关闭。” 并展示 `https://<ip>:<port>` | 主：`立即关闭并切回 HTTPS`（同时显示可复制的 HTTPS 地址）；红字风险条目不得删减 |
| 16 | 手机端证书指纹与电脑不一致（`CertificateFingerprintMismatch`） | 门户已禁用 PIN 与上传 | “这个页面的证书和电脑上显示的不一致，可能连到了别的设备，已停止输入 PIN 和上传。” | 主：`关闭此页并回电脑核对`；不提供“继续” |
| 17 | 群发部分目标失败 | 队列逐行失败，无汇总 | “已发给 7 台设备，2 台失败，1 台对方拒绝。” | 主：`重试失败的 2 台`（不影响已成功目标，不泄露其他接收者） |

### 4.3 核心操作 × 状态矩阵

> 列定义：**Idle** 常态；**Pending** 进行中（按钮禁用 + 有界动效，禁止无限转圈）；**Empty** 无数据且用户可行动；**Success** 轻量回执（Toast 4s 或时间线条目）；**Error** 人话 + 一步恢复；**Disabled** 置灰 + 文字原因；**Offline** 分两类——`本地离线`（本地服务未响应，全局横幅）与 `对端离线`（设备未应答）。

#### 4.3.1 设备发现（L1/L2）

| Idle | Pending | Empty | Success | Error | Disabled | Offline |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 左栏“常用设备”常驻；“附近设备”展开；标题右侧“重新扫描”图标按钮 | 扫描期间按钮禁用，标题旁细进度条最多 3s；10s 冷却 | 场景 1 文案 + 主 `输入对方的 IP` + 次 `用连接名片` | 新设备淡入“附近设备”，行尾“配对”；常用设备在线圆点点亮 | 发现端口不可用：“自动发现不可用，别人只能通过名片找到你” + `复制我的名片` | 配对记录损坏时“附近设备”只读、配对按钮置灰并说明 | 本地离线：列表保持上次快照并整体降透明度，横幅 `重新连接`；对端离线：常用设备灰显“最近可见 3 小时前”，仍可打开会话 |

#### 4.3.2 只输 IP / 名片连接（L3/L4）

| Idle | Pending | Empty | Success | Error | Disabled | Offline |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| “添加设备”Sheet：一个输入框，占位“对方的 IP 或连接名片”；自动识别类型 | “正在询问 10.12.3.45…”≤3s；输入框只读 | 剪贴板无内容时提示“请让对方在『我的设备』里复制名片或告诉你 IP” | 预览卡：对方自称名 + 完整指纹栅格 + 主 `连接并配对`；已配对设备则提示“已更新地址”并进入会话 | 场景 2/3 文案；字段级错误只用中文描述（“地址不在局域网内”），不暴露字段名 | 配对记录损坏 / 已在配对中时 `连接并配对` 置灰并写原因 | 本地离线：整个 Sheet 置灰 + `重新连接` |

#### 4.3.3 配对码 / 指纹配对

| Idle | Pending | Empty | Success | Error | Disabled | Offline |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 未配对设备：会话区以配对卡替代输入框，主 `配对` | 配对弹层（单层）：6 位配对码大字 + 完整指纹 + “等待对方确认”与 120s 倒计时 + `取消` | 无进行中配对时不显示任何配对 UI | 时间线插入系统条目“已与 张三的笔记本 配对”；左栏移入“常用设备”；**不显示彩色“已信任”徽章** | 场景 4/5/6；不一致 → 冷却倒计时；锁定 → 对比指纹流程 | 冷却中、已有配对进行中、配对记录损坏时置灰并写明“60 秒后可重试”等原因 | 对端断开：“对方断开了连接，本次配对已取消” + `重新配对`；本地离线：弹层关闭，横幅接管 |

#### 4.3.4 单人发送（会话页）

| Idle | Pending | Empty | Success | Error | Disabled | Offline |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 输入框 + 附件按钮；整个时间线区域可拖放（拖入高亮外框） | 传输卡片四阶段：等待对方接收 → 传输中（字节/速率/剩余时间，tabular-nums）→ 校验 → 保存 | 新会话：“发条消息或拖入文件开始” | 卡片终态“对方已完整保存”（仅四级确认后） | 场景 8/9/11（对方侧）/17；部分失败保留已完成项 | 未配对 / 锁定 / 配对记录损坏：附件与拖放禁用 + 原因 | 对端离线：卡片“等待对方上线”不自动排队（避免静默重试）；`重新发送`；本地离线：横幅 |

#### 4.3.5 单人接收（会话页）

| Idle | Pending | Empty | Success | Error | Disabled | Offline |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 接收请求卡片：文件数/总大小/保存位置 + 主 `接收` + 次 `拒绝` + 链接“改保存位置” | 接收中进度；可 `取消` | 无 | “已保存到 下载/GridYard” + `打开所在文件夹`（B16） | 场景 10/11；`换一个接收文件夹` 后可重新接收 | 未设置接收目录时 `接收` 置灰并提示“先选择接收文件夹” | 中断：可续传；重启后由历史回填（B4）显示为“已中断” |

#### 4.3.6 多设备群发

| Idle | Pending | Empty | Success | Error | Disabled | Offline |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 拖放区 + 设备选择列表（已配对可勾，最多 10）+ 主 `发送给 N 台设备` | 每台独立进度行；总进度条 | 无已配对设备：“先和至少一台设备配对” + `去配对` | 汇总“已发给 10 台设备” | 场景 17；单台失败不影响其他，`重试失败的 N 台` | 未配对/锁定行置灰 + 行尾 `去配对`/`查看原因`；满 10 台后其余置灰并写“单次最多 10 台” | 离线设备默认不勾选且标“离线”；发送时离线则该行“对方不在线” |

#### 4.3.7 直连聊天

| Idle | Pending | Empty | Success | Error | Disabled | Offline |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 时间线底部输入框；IME 4 层守卫保留 | 气泡“发送中”微弱透明度 | 新会话空态（同 4.3.4） | “已送达”（协议可证），无已读 | 发送失败气泡 + `重试`；场景 7 | 经中继：输入禁用、草稿保留、场景 7 文案；未配对：以配对卡替代 | 对端离线：输入可写草稿，发送按钮置灰“对方不在线”；草稿持久保留 |

#### 4.3.8 手机传文件（门户）

| Idle | Pending | Empty | Success | Error | Disabled | Offline |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 关闭态：一句话说明 + 主 `开启手机传文件`（B7 默认关闭） | 启动/换端口/换证书期间按钮 pending | 开启后无会话：“用手机扫描二维码，然后输入 PIN” | 二维码（HTTPS 地址）+ 6 位 PIN 大字 + 完整指纹（分级展示）+ 在线会话数 + 收到文件回执 | 端口占用：“端口 8443 被占用” + `换一个端口`；场景 14/16 | 接收目录不可用时禁止开启并说明；明文 HTTP 档开启需红字确认弹窗（不生成二维码） | 本地离线：隐藏 PIN（不把旧 PIN 当有效展示）+ `重新连接` |

#### 4.3.9 连接排查（R3）

| Idle | Pending | Empty | Success | Error | Disabled | Offline |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 设备检查器“连接排查”按钮 | 有界探测 ≤3s（≤32 pkt/s），显示步骤 | “只会检查你选中的这台设备” | 双栏：“观察到的事实 / 无法判断的部分” + 可执行下一步（如“改用连接名片”）+ `复制排查信息` | 探测本身失败也如实列出已观察项 | 未选设备时禁用 | 本地离线不可用 |

---

## 模块 5：视觉去 Slop 治理与 Agent 工程化防线

### 5.1 单一图标数据源

**决策 D5-1：新增 `apps/web-ui/shared/icons_data.ts` 作为唯一图标几何数据源，桌面 React 与门户 DOM 都只是“渲染器”。**

- 数据结构：`Record<IconName, { viewBox: "0 0 24 24" | "0 0 256 256"; nodes: ReadonlyArray<{ tag: "path" | "circle" | "rect" | "line"; attrs: Readonly<Record<string, string>> }> }>`，纯数据、无 DOM/React 依赖，`IconName` 为字面量联合类型（`noUncheckedIndexedAccess` 下零断言访问）。
- `shared/icons.ts` 只保留 `createIcon()` DOM 工厂；`desktop/icons.tsx` 只保留 `<Icon name size />` 组件遍历同一数据；`portal/icons.ts` 继续复用 shared。
- 集合：现 41 + 39 去重并集（约 45 个）；desktop 独有 `chat/backup/menu/chevron-down` 与 shared 独有 `layers/motion/monitor/phone/tier-routed/laptop` 统一纳入或删除未使用者；同名双几何以**设计规范 `01` 图标规格**为准重绘一次。
- 规格：普通图标 `viewBox 0 0 24 24`、`stroke-width 1.6`、圆头圆角、`currentColor`；尺寸仅 16/20/24 三档；品牌图标 `viewBox 0 0 256 256` 且使用官方两条 path（`docs/design/brand/gridyard-mono.svg`，只读）。
- **弃选“抽取 Lucide path 生成 icons.json”**：引入第三方图形资产需登记 `THIRD_PARTY_NOTICES.md`（只读区）与新 DEC，且与净室原创和既有品牌几何风格不一致；GridYard 图标总量小（<50），自维护成本低于治理成本。**弃选“JSON + 代码生成脚本”**：多一个构建步骤与漂移点，TS 数据模块被 esbuild 直接打包即可，类型系统天然校验名称。

### 5.2 `static_hygiene` 自动化门禁升级清单

保留现有 7 项（零 `any`、零外链、Token-only CSS + 合成层、零“安全”、`ipc_schemas` 退役 + `60000ms` 保留、IME/toast/relay summary、品牌图标），新增：

| # | 门禁 | 规则（确定性、零外部依赖） | 首次落地时的已知违规 |
| :--- | :--- | :--- | :--- |
| G1 | 用户文案禁源码泄漏 | 扫描 `desktop/**/*.tsx`、`portal/**/*.{ts,html}`、`shared/error_catalog.ts` 的 JSX 文本与字符串字面量（剔除注释、import、`className`、事件 `type` 字面量），禁止：`\bDEC-\d+`、`::`、`\bfail-closed\b`、`\bu64\b`、`\bR3\b`、`observedFacts`、`claimedRootCause`、`pairing_id`、`ticket_id`、`mac_hex`、`expires_at_ms`、`MismatchLocked`、`StoreCorruptOrUnreadable`、`gridyard-[a-z-]+`、`Tier\d` | `views.tsx:123-135,163,393,1037,1678,1825-1900`；`main.tsx:529` |
| G2 | 禁分隔符拼词 | 用户可见字符串禁止 ` · `、` \| `、` / `（日期与路径格式化函数白名单除外） | `main.tsx:445,502` 等 7 个文件 |
| G3 | 禁 Emoji 功能图标 | 用户可见文本禁止 Emoji 区段（`\p{Extended_Pictographic}`） | 待扫描 |
| G4 | 禁内联样式 | `.tsx` 禁 `style={{`，唯一白名单：只写 CSS 自定义属性的对象（如 `{"--gy-progress": …}`） | `views.tsx` 9 处 |
| G5 | 禁裸 px 魔法值 | CSS 中 px 仅允许 `0`、`1px`、`2px`（边框/焦点环）；其余尺寸必须 `var(--gy-*)` | `desktop/styles.css`、`portal/styles.css` 存量 |
| G6 | 图标单源 | 除 `icons_data.ts` 外禁止出现 `d="` / `d:` 路径字面量（品牌 favicon data-URI 白名单）；desktop/portal 图标名集合等于 `icons_data` 键集；品牌两条官方 path 必须存在于 `icons_data.ts`；既有 favicon `%23FAFAFA`/`%2318181B` 断言保留 | `desktop/icons.tsx` 全文件 |
| G7 | 层级不变量 | 解析 `tokens.css` 断言 `--gy-z-toast < --gy-z-modal`；ToastStack 在 `alertdialog` 打开时只排队不渲染 | `tokens.css:159-160`（需改为 toast 250） |
| G8 | Toast TTL 契约 | 断言 `TOAST_AUTO_DISMISS_MS === 4000`（对齐 `03` §1.4） | `toast_queue.ts:4` |
| G9 | 指纹栅格不撑宽 | `FingerprintGrid` 单元格文本只能是 4 位 hex；差异用 class + `aria-label` 表达 | `components.tsx:180, 667` |
| G10 | 禁截断身份 | 用户可见渲染路径禁止调用 `shortPeerId`（仅允许日志/测试） | `views.tsx:180` |
| G11 | 群发信任门禁 | `components.test.mjs` 断言 `canSelectFanoutPeer` 仅对 `Trusted` 且信任库可读返回真 | 新函数 |
| G12 | 明文 HTTP 弹窗带 HTTPS 地址 | 组件测试：传入 `portal.urls` 时渲染 `https://…:<port>`；明文档不渲染二维码 | `components.tsx:235-320` |
| G13 | 默认态无彩色徽章 | 断言 `TrustBadge`/`TierBadge` 对 `Trusted`/`Tier0` 不输出 `gy-badge-success`/彩色 class（或不渲染） | `components.tsx`；`main.tsx:444-455` |
| G14 | 门户固定声明保留 | dist 门户产物中保留终点诚实句、风险条目、60s 锁定文案、无“安全”；与 `build.mjs --check-portal` 字节一致校验并存 | 需建立基线 |

> 实施方式：G1–G6、G10、G13、G14 进入 `static_hygiene.test.mjs`（或拆出 `copy_hygiene.test.mjs`，同一 `node --test` 入口）；G7–G9、G11、G12 进入 `components.test.mjs`。**首次引入时以“已知违规清单 + 计数只减不增”模式落地**，在 Phase 3 结束时清零并切换为硬拦截，避免一次性红灯阻塞 T-017 并行工作。

### 5.3 `PRODUCT.md` / `DESIGN.md` / `AGENTS.md` 强制阅读钩子

**决策 D5-2：两份契约 + 一个钩子，职责不重叠。**

| 文件 | 回答的问题 | 核心内容 | 状态 |
| :--- | :--- | :--- | :--- |
| `docs/design/PRODUCT.md` | “该做什么、怎么决定” | 心智模型、4 入口 IA、左栏规则、统一时间线、找人漏斗、术语表（§2.1）、失败优先场景表、状态矩阵、明确不做的捷径（§3.2） | Phase 0 新建（设计文档，无需 DEC） |
| `docs/design/DESIGN.md` | “长什么样、怎么写” | 三层 Token 引用、4/8 栅格、图标单源、Badge 仅异常、单主按钮、无嵌套卡片/弹窗、z-index 层级、文案规则、tabular-nums、零布局抖动、1280×800 首屏、**Anti-Patterns 清单（持续回写）** | Phase 0 新建 |
| `AGENTS.md` 钩子 | “Agent 何时必须读它们” | 在文首阶段门禁块之后加入一行硬指令（中文与仓库风格一致）：“修改任何用户可见界面、文案或交互流程前，必须先读 `docs/design/PRODUCT.md` 与 `docs/design/DESIGN.md`；与二者冲突时以 `AGENTS.md` → `DECISION-REGISTER` → ADR → specs → PRODUCT → DESIGN 的效力顺序裁决。” 并在 §1 路由表增加两行指针 | **治理动作**：改 `AGENTS.md` 会改变锁定 SHA（`5b2df536…`），须用户确认 → 更新 `docs/STATUS.md` 指纹表与 P0-SETUP 基线 → 再提交 |

- 与 `docs/design/01–04` 的关系：`01/02` 继续作为 Token 与动效的细则来源，`DESIGN.md` 只做“规则摘要 + 指针”，不复制数值，防止三处漂移；`03` 的目标界面章节在 Phase 3 按本决策改写；`04` backlog 中已被本决策覆盖的条目在 T-017 交接中标记迁移。
- 不新建 `CLAUDE.md`（当前不存在）；若未来引入，只写一行“以 `AGENTS.md` 为准”。

### 5.4 主审查 Skill 策略

**决策 D5-3：唯一主审查器 = 仓内离线清单 `docs/design/DESLOP_REVIEW.md`（由 `DESIGN.md` Anti-Patterns + `ai_slop.md` §三 + 本文 §5.2 门禁合并而来），UI 任务期间不加载任何全局设计类 Skill。**

- **理由**：当前环境已安装多个全局设计 Skill（如 `frontend-design`、`apple-design`、`emil-design-eng`、`animate`、`design-system` 等），其中 `frontend-design` 鼓励“独特、大胆的美学方向”，与 GridYard“克制中性灰阶 + 颜色专供语义”的 Token 体系直接冲突；多 Skill 叠加会让 Agent 在相互矛盾的规则间摇摆并挤占上下文（`ai_slop.md` §一-2 的社区共识）。
- **弃选“安装 Impeccable 作为主审查”**：需联网安装、规则不可在仓内审计、版本漂移不可控；与“断外网可用、可审计”的工程文化不符。可作为产品负责人个人的人工评审工具，但**不进入仓库工作流**。
- **唯一例外**：Phase 4 动效专项任务卡可显式加载 1 个动效 Skill（`animation-performance`），且任务卡须写明“以 `docs/design/02` 合成层白名单与 `--gy-dur-countdown: 60000ms` 为准，Skill 建议与之冲突时以仓库为准”。
- **评审节奏**：每个 UI 任务卡收尾前，执行者按 `DESLOP_REVIEW.md` 逐条自检并在交接单附勾选表；独立评审会话（见 §6.3）使用同一清单。

---

## 模块 6：不计成本的分阶段实施路线图与验证闭环

### 6.0 与现行治理的衔接

- 当前活跃任务卡为 `T-017`（轨道 A：Win/macOS 实机与 CI；轨道 B：`04` backlog UI 升级）。**建议**：T-017 轨道 B 只收窄做与本决策不冲突的“无争议快修”（F9 层级、F10 TTL、F13 指纹栅格、F11 HTTPS 地址、G1 文案去术语），IA 重构与后端补齐另签新任务卡（建议 `T-018` 起），避免同一模块两个写入者（`AGENTS.md` §3.4）。任务卡正文不可由执行代理修改，此调整需总架构师/用户签发。
- 每个阶段拆为 1–3 张任务卡，在特性分支施工，交接至 `docs/handoffs/T-NNN-handoff.md`；收据遵守 `Pass / Pivot / Fail / Blocked / NotRun` 五态。

### 6.1 阶段总览

```mermaid
flowchart LR
    P0["Phase 0 契约与原型"] --> G1{"DEC-024 至 027 登记并获批"}
    G1 --> P1["Phase 1 规格修订"]
    P0 --> P2a["Phase 2a 纯前端先行"]
    P1 --> P2b["Phase 2b 后端补齐"]
    P2a --> P3["Phase 3 IA 与核心流程重构"]
    P2b --> P3
    P3 --> P4["Phase 4 视觉精修与截图闭环"]
    P4 --> P5["Phase 5 回归打包与归档"]
```

### 6.2 阶段明细

#### Phase 0：契约定稿 + 静态原型试手感

| 项 | 内容 |
| :--- | :--- |
| 交付物 | ① `docs/design/PRODUCT.md`、`docs/design/DESIGN.md`、`docs/design/DESLOP_REVIEW.md` 初稿；② 3 套结构不同的纯静态单文件 HTML 原型（A：本决策 4 入口三栏；B：4 入口但附近设备独立子页；C：会话 + 群发两入口极简版），灌入真实感模拟数据，覆盖：已配对在线/离线、未配对、锁定、配对中、经中继、传输中断、空态、门户 `390×844`；③ 产品负责人试用记录与选型结论；④ `DEC-024`～`DEC-027` 登记草案（交由用户确认） |
| 前置 | 本决策文档；产品负责人对文末分歧点的答复 |
| DoD | 3 套原型断网可直接打开，主路径（找人 → 配对 → 发文件 → 聊天 → 群发 → 手机传文件）可点击；覆盖 §4.2 中 ≥10 个失败场景与 `1280×800`/`760×540` 两个视口；原型零外链、零“安全”、零源码术语（以 G1/G2 规则人工核对）；产品负责人书面选定 1 套；未改动任何源码与冻结文档 |

#### Phase 1：治理登记与规格修订（硬门）

| 项 | 内容 |
| :--- | :--- |
| 交付物 | `DECISION-REGISTER.md` 新增获批条目；`docs/specs/` 增量修订（建议版本 `v1.2`）：命令/事件清单、`peers_cache v2` 迁移、`listen_port` 偏好键、名片交换格式附录、`WebPortalAction` 增量、门户默认关闭口径；新增夹具 `core_dtos.v1.3.json`（或沿用 DEC-023 的扩展夹具命名惯例）；如改 `AGENTS.md` 则同步 STATUS 指纹 |
| 前置 | Phase 0 选型；用户逐条确认 DEC |
| DoD | 每个 B 项（除 B8、B10 纯前端）都能在规格中找到对应条目；既有 `core_dtos.v1.json` 不变；规格修订通过独立复核（非实现者）；STATUS 指纹与 P0-SETUP 基线一致 |

#### Phase 2a：纯前端先行（可与 Phase 1 并行）

| 项 | 内容 |
| :--- | :--- |
| 交付物 | B8 群发信任门禁；B10 `qr.ts`；B5 `connect_card.ts`（编解码与单测先行，UI 接入等 Phase 1）；「我的设备」面板（完整指纹 + 端口 + 地址，纯用既有 state）；F9/F10/F11/F13 快修；G1/G2/G4/G7–G13 门禁以“只减不增”模式落地；`icons_data.ts` 单源迁移（G6） |
| 前置 | 无需 DEC 的项可立即开始；不得新增 DTO |
| DoD | `node --test`（static_hygiene + components + contract_parity + 新增）全绿；`node scripts/typecheck.mjs` exit 0；`node scripts/build.mjs --check-portal` exit 0；`qr.ts` 金样本 ≥10 组（含最长门户 URL 与最长名片）逐模块比对通过，且用 2 台真实手机（iOS 相机 + Android 相机）扫描成功（无实机则标 `Blocked`）；`connect_card` 往返测试 ≥50 组 + 非法输入（公网 IP、错长度、错校验）全部拒绝 |

#### Phase 2b：后端补齐

| 项 | 内容 |
| :--- | :--- |
| 交付物 | B1、B2、B3、B4、B7、B9、B11、B13、B14 实现；B6/B16（若 DEC-027 获批）；每项含 Rust 单测与 core 层集成测试；Zod schema 与 parity 夹具同步 |
| 前置 | Phase 1 对应条目获批；新依赖完成离线缓存与 `cargo-deny` |
| DoD | `cargo test --workspace` 全绿且测试数不低于基线 `571`；`cargo clippy --workspace -- -D warnings` 与 `cargo fmt --check` exit 0；`cargo deny check` exit 0；新增测试至少覆盖：发现启用后 loopback 双节点互见、`inquire_peer` 拒绝公网 IP、`peers_cache` 迁移 v1→v2 无损、历史分页上限 100、门户 `stop` 后端口释放且会话全部撤销、`listen_port` 被占时回退并更新偏好、存在性询问仅对已配对设备发包（包计数断言 ≤32/s）；`#![forbid(unsafe_code)]` 与 `fs-atomic` 隔离不变；`tests/e2e-oracle/` 零修改 |

#### Phase 3：IA 与核心流程重构

| 项 | 内容 |
| :--- | :--- |
| 交付物 | 4 入口导航；`views.tsx` 拆分为 `desktop/views/{Conversations,FanoutQueue,PhonePortal,Settings}View.tsx` + `desktop/timeline/*`；统一时间线（实时 + 回填去重）；左栏三段；添加设备 Sheet（L3/L4/L6）；门户开关 + 二维码；§4.2 全部失败场景文案与恢复动作；§4.3 九张状态矩阵；`docs/design/03` 目标界面章节改写 |
| 前置 | Phase 2a/2b 完成；Phase 0 选定原型 |
| DoD | 单个视图文件 ≤600 行；G1–G14 全部切换为硬拦截且违规数 0；§4.3 每个单元格在 `components.test.mjs` 或 reducer 测试中至少有 1 条断言（共 9×7=63 格，允许“不适用”格显式标注）；§4.2 每个场景有对应组件测试；既有 7+12+14 项测试与新增测试全绿；“找人到发出第一个文件”在 Linux 双机（或 loopback 双实例）手工走查 ≤5 次点击（L1 路径）/ ≤8 次（L3 路径），记录录屏路径 |

#### Phase 4：视觉精修、动效与多端截图闭环

| 项 | 内容 |
| :--- | :--- |
| 交付物 | 视觉层次与留白收敛、单主按钮、空态几何插图（品牌几何，非 Emoji）、动效按 `02` 配方落地（仅 `transform/opacity/clip-path`）；B15 系统通知（若获批）；截图集：桌面 `1280×800` + `760×540` × 浅/深 × {有数据、空态、锁定、经中继、中断、配对弹层、明文 HTTP 弹窗}，门户 `390×844` × {PIN、锁定、指纹不一致、上传中}；独立评审报告 |
| 前置 | Phase 3 结构稳定；`tokens.*` 修改同步 `tokens.json`↔`tokens.css`↔`tokens.generated.ts` |
| DoD | 截图齐全（Linux `solid` 必做；Win/macOS 无条件时如实标 `Blocked/NotRun`）；独立评审 `0 BLOCKING`、`MAJOR ≤ 3` 且均有处置；每条评审问题回写 `DESIGN.md` Anti-Patterns；`verify_ui_design_system`（既有校验脚本）通过；`prefers-reduced-motion` 下所有动效降级 |

#### Phase 5：回归、打包、文档与治理归档

| 项 | 内容 |
| :--- | :--- |
| 交付物 | Linux `.deb` 重建与冒烟；CI 三端矩阵结果；`04` backlog 逐项关闭或迁移；PRODUCT/DESIGN 定稿；STATUS 与交接更新；任务卡归档 |
| 前置 | Phase 4 验收 |
| DoD | `scripts/package_linux.sh` exit 0；`ldd`/SBOM 无未登记依赖；`cargo test`、npm 测试、静态门禁、`--check-portal` 全绿；§4.2 的 17 个场景在真实桌面 UI 中逐一走查并留截图证据（无法构造的场景如实标 `NotRun` 并说明）；Oracle 回归结果由独立验收代理出具；诚实五态收据完整 |

### 6.3 验证闭环机制（贯穿 Phase 2–5）

1. **确定性门禁**：G1–G14 + 既有测试，每次提交运行；失败即红，不靠人工记忆。
2. **契约门禁**：任何 DTO 增量必须同时出现 Rust 夹具、Zod schema、parity 测试三件套，否则 `contract_parity.test.mjs` 失败。
3. **截图门禁**：Phase 3 起每张 UI 任务卡交接单必须附上述截图矩阵中受影响的那几格。
4. **小白评审**：独立干净会话扮演“不懂 TLS、只想把 4GB 资料发给隔壁寝室同学的大学生”，只看截图与原型逐屏挑刺；问题分级 `BLOCKING / MAJOR / MINOR`，`BLOCKING` 必须修复后复评。
5. **反向回写**：每个评审问题修复后，同步一条 Anti-Pattern 到 `DESIGN.md`，能自动化的追加为新 G 规则——护城河只增不减。
6. **实网验证**：找人漏斗 L1–L5 须在校园真实网络（含 AP 隔离网段）各走查一次，按 `docs/phase0` 的实网口径记录；未具备条件标 `Blocked`，不得以 loopback 结果代替。

### 6.4 主要风险与对策

| 风险 | 对策 |
| :--- | :--- |
| DEC 审批周期拖慢后端 | Phase 2a 纯前端先行，保证 Phase 3 开工时已有名片、二维码、门禁、图标单源 |
| 发现端口在部分机器被占用导致 L1/L3 失效 | 面板如实提示“只能通过名片被找到”；L4 名片不依赖发现端口 |
| 校园网禁止 UDP 广播与单播 | L4/L5 兜底；连接排查给出事实；不虚报 |
| 自研 QR 编码正确性 | 金样本 + 实机扫码双验证；版本限定 1–10 降低复杂度 |
| T-017 与重构写入冲突 | §6.0 收窄 T-017 轨道 B；单写入者纪律 |
| 新依赖（对话框/通知插件）许可或离线缓存失败 | 过渡方案（路径输入框）已可用；依赖审查不过则 B6/B15 降级为 `Pivot` 并保留过渡方案 |

---

## 需产品负责人最终拍板的 5 个关键分歧点

> 每项只需 Yes/No 或二选一；括号内为我的默认推荐。

1. **顶层导航是否收敛为 4 个入口（会话 / 群发与队列 / 手机传文件 / 设置），并把「直连聊天」并入会话统一时间线？**
   - **默认推荐：是。** 当前 6 Tab 把同一台设备拆在 3 页（`views.tsx:77/508/957`），聊天与文件无法成为同一条对话；改名或 6→5 都只是半吊子合并。若选“否”，模块 4 的会话页状态矩阵与统一时间线全部作废，需另起方案。

2. **是否授权按治理流程做“增量式”后端/DTO/存储/偏好扩展（`DEC-024`～`DEC-027`：发现与只输 IP 询问、`peers_cache v2`、历史回填、偏好读写、稳定监听端口、门户启停、名片交换格式）？**
   - **默认推荐：授权，但严格增量兼容。** 不改既有字段语义、不删改错误码、不放松任何 fail-closed，每批先登记确认再修规格。若不授权，“常用设备”“历史会话”“只输 IP 找人”都只能降级为纯前端假象（重启即失忆），核心体验目标无法达成。

3. **手机门户：默认关闭 + 用户显式开启并记住，还是保持现状“启动即开启”？是否本轮加入“桌面→手机”下载？**
   - **默认推荐：默认关闭 + 显式开启并持久化**（对齐规格 `web_portal_enabled=false`，也避免软件一启动就在局域网暴露监听端口）；**本轮不加入“桌面→手机”下载**，作为独立后续 DEC（新路由、令牌、流式与红队评审，复杂度 L）。

4. **文件/目录选择器：批准引入 Tauri 官方对话框插件（新依赖，需 `cargo-deny` 与离线缓存），还是坚持零新依赖（拖拽 + 路径输入 + 探测 `zenity`/`kdialog`）？**
   - **默认推荐：批准官方对话框插件。** 三平台原生对话框是“换接收文件夹”这一核心恢复动作可用的唯一稳妥解；`zenity/kdialog` 在 KDE 精简环境或无 GTK 工具的机器上不可预测，且 Win/macOS 仍需另一套方案。插件仅进入 `apps/desktop-tauri`，不触及核心 crate 零 GUI 约束；审批前以路径输入框过渡。

5. **是否允许应用对“已配对设备”的最近地址做有界、默认开启（可关闭）的在线询问（启动 1 次 + 前台每 60 秒 1 次，≤32 包/秒，单轮 ≤3 秒，仅私网地址）？**
   - **默认推荐：允许且默认开启。** 这是“常用设备亮绿点”的唯一信息来源；只对已配对设备、只用既有 `Hello`，伪造应答最多造成“显示在线但连不上”，不会建立信任。若不允许，在线状态只能依赖已建链事件，常用设备大多显示“未知”。

---

## 附录 A：证据索引

| 结论 | 位置（本轮已定点核对 ✔ / 转述交接单 ↺） |
| :--- | :--- |
| 导航 6 项 | `apps/web-ui/desktop/main.tsx:57-63` ✔ |
| 发现被禁用 | `apps/desktop-tauri/src-tauri/src/main.rs:395` ✔；`crates/gridyard-net/src/node.rs:320-326, 357-365` ✔ |
| 中继宿主被禁用 | `main.rs:397` ✔；`crates/gridyard-net/src/relay.rs:72-75` ✔ |
| 自动接收关闭 | `main.rs:400` ✔ |
| 门户端口与启动 | `main.rs:365-376, 401-408` ✔；`gridyard-storage/src/prefs.rs:24-27` ✔ |
| 监听端口默认 0 | `main.rs:370-373` ✔ |
| 文件/目录选择器空壳 | `apps/desktop-tauri/src-tauri/src/ipc.rs:233-240` ✔ |
| `CoreCommand` 23 个、`CoreEvent` 32 个 | `crates/gridyard-core/src/dto.rs:256-280, 648-681` ✔（交接单所记“24 个命令”应为 23） |
| `DtoTarget` 需 `peer_id + addresses` | `dto.rs:27-35` ✔ |
| `Hello` 字段含 `peer_id/pubkey/device_name/tcp_port/is_reply` | `crates/gridyard-proto/src/control/hello.rs:40-57` ✔ |
| 发现目标白名单与 `peer_id` 派生校验 | `crates/gridyard-net/src/disco.rs:25-34, 249-250` ✔；`node.rs:273-282` ✔ |
| 群发上限 10 | `crates/gridyard-core/src/fanout.rs:17` ✔ |
| 群发复选框不看信任态 | `views.tsx:697-715` ✔ |
| 本机 ID 截断 | `apps/web-ui/shared/format.ts:64-69` ✔；`views.tsx:180` ↺ |
| z-index 反转 | `docs/design/tokens.css:156-160` ✔ |
| Toast TTL 2600ms | `apps/web-ui/shared/toast_queue.ts:4` ✔ |
| 指纹 `[≠]` | `apps/web-ui/desktop/components.tsx:180, 667` ✔ |
| 顶栏默认态胶囊与术语横幅 | `main.tsx:445, 455, 529` ✔ |
| 内联样式 9 处 | `views.tsx`（计数 ✔，行号 ↺） |
| `peers_cache` 表结构 | `crates/gridyard-storage/src/schema.rs:74-79` ✔ |
| 偏好 12 个封闭键、兼容档不落库 | `prefs.rs:2-6` ✔ |
| 历史可用性仅随 `Started` 上报 | `crates/gridyard-core/src/runtime.rs:241-246` ✔ |
| `DEC-016` GA 前改为每会话开关 | `docs/decisions/DECISION-REGISTER.md:28` ✔ |
| 门户仅上传路由 | `crates/gridyard-web-portal/src/routes.rs:68-80` ↺ |
| 术语泄漏行号明细 | `views.tsx:123-135,163,393,1037,1678,1825-1900` ↺ |
| 当前活跃任务卡 T-017 | `docs/STATUS.md:4-6` ✔ |

## 附录 B：诚实边界与本轮未做事项

- 本轮**未运行** `cargo test`、`node --test`、`typecheck`、`build`、打包脚本或 Oracle；全部为静态读码，状态 `NotRun`。
- 本轮**未修改**任何源码、规格、决策登记、ADR、测试、任务卡或既有设计文档；唯一新增文件即本文。未执行 git 提交。
- B2/B14 依赖“对端发现端口为规格既定值”的假设；发现端口的具体默认值与回退行为需在 Phase 1 对照 `docs/specs/` 核实后写入 DEC，本文未引用具体端口号。
- B6/B15 所述 Tauri 插件的传递依赖与许可未在本轮核实，须在 `DEC-027` 登记时以 `cargo-deny` 与 `THIRD_PARTY_NOTICES` 审查结论为准。
- 未验证三端真实渲染、iOS/Android 扫码与校园实网行为；相关 DoD 在无条件时必须如实标 `Blocked/NotRun`。

---

## 附录 C：产品负责人拍板与修正裁决（2026-12-25）

> 本附录记录产品负责人对正文提案及文末 5 项分歧点的正式拍板，以及 6 条**覆盖前文冲突处**的修正约束。权威执行口径已浓缩至 [PRODUCT.md](PRODUCT.md) 与 [DESIGN.md](DESIGN.md)。**治理声明**：本附录仅代表产品方向裁决，不替代 `docs/decisions/DECISION-REGISTER.md` 登记流程；本轮未修改任何业务源码、测试、`docs/specs/`（FROZEN v1.1）、`DECISION-REGISTER.md` 或 `THIRD_PARTY_NOTICES.md`。

### C.1 五项最终拍板与实施波次

| # | 拍板事项 | 裁决 | 约束与波次说明 |
| :--- | :--- | :--- | :--- |
| 1 | 顶层导航收敛为 4 入口（会话 / 群发与队列 / 手机传文件 / 设置）+ 统一时间线 | **批准** | 附带执行下方修正约束 #2（离线不锁死发送）与 #3（未配对拖入即触发配对并待发） |
| 2 | 增量后端扩展（`DEC-024`～`DEC-027`） | **批准（分波次）** | **Wave 1（MVP 闭环必做）**：B1（启用发现与重扫）、B2（只输 IP 询问）、B3（常用设备持久化 + 物理网卡 IP 排序）、B5（连接名片）、B6（原生文件/目录选择器）、B13（稳定监听端口）。<br>**Wave 2（闭环跑通后实施）**：B4（历史分页回填）、B7（门户启停与偏好落库）、B9（中继宿主可用化）、B11（通用偏好读写）、B14（已配对存在性询问）、B15（系统通知）、B16（打开所在文件夹）。<br>纯前端配套：B8、B10、B12 同步推进；每批须先完成 `DEC` 登记与规格修订再实现 |
| 3 | 手机门户默认关闭 + 本轮不做“桌面→手机”下载（B17） | **批准** | 对齐 `web_portal_enabled=false` 口径；B17 留作独立后续 `DEC` |
| 4 | 引入 Tauri 官方对话框插件（B6） | **批准** | 仅限 `apps/desktop-tauri`（独立 workspace），不得污染核心 crate 零 GUI 约束；须通过 `cargo-deny` 许可审查与离线缓存 |
| 5 | 已配对设备在线询问（B14） | **批准（默认开启）** | 必须按下方修正约束 #2 缩窄发包上限与目标数量 |

### C.2 六条修正约束（覆盖前文冲突处）

| # | 修正主题 | 强制口径 | 覆盖前文位置 |
| :--- | :--- | :--- | :--- |
| **1** | 多网卡与虚拟 IP 过滤排序 | `host.rs`、「我的设备」面板及连接名片生成时，必须识别并置顶默认路由对应的物理 Wi-Fi/以太网 IP（标为“推荐”）；将 Docker（`172.17.x.x`）、WSL、VMware/VirtualBox、TUN 代理（`198.18.x.x`）、Tailscale（`100.64.x.x`）等虚拟网卡地址降权并默认折叠，避免用户误报不可达 IP | 增补 §2.7 名片地址排序、§2.8「我的设备」及 §3.1 B3/B5 |
| **2** | 离线态不锁死发送 + B14 算术上限 | ① 缓存显示“对端离线”时，聊天发送按钮与发文件入口**不得置灰锁死**；点击发送即时触发一次按需直连/探测，2～3 秒确实连不上再诚实标为“未发送（对方不在线）”并保留草稿。<br>② B14 自动轮询收窄为：每台已配对设备**只探最近成功过的 1 个 IP**，且只自动轮询最近 30 天内活跃的前 **20 台**设备（其余在点开会话时按需探测），单轮 ≤20 包远低于 32 pkt/s 与 3 秒超时红线 | 覆盖 §4.3.4 / §4.3.7“对端离线置灰”、§3.1 B14 及原分歧点 #5 |
| **3** | 未配对设备“拖入即触发配对并待发” | 不降低 fail-closed 底线：允许用户直接把文件拖入未配对设备的会话区，前端暂存待发文件列表并立即拉起 6 位配对码 + 完整 64-hex 指纹核对弹层（提示“完成配对后将立即发送这 N 个文件”）；双方核对通过后自动发起传输请求。**注意**：`MismatchLocked` 与配对记录损坏态仍严禁拖发，群发选择器仍强制禁用未配对/锁定设备 | 覆盖 §4.3.4 Disabled 格“未配对禁用拖放”及 §3.1 B8 会话页条款 |
| **4** | 离线二维码（B10）禁手写纠错 | 采用零运行时依赖的静态单文件引入（Vendor 经过验证的 MIT 极简实现，如 Nayuki `qrcodegen` TypeScript 单文件版），登记至 `THIRD_PARTY_NOTICES.md`，**严禁从零手写 Reed-Solomon 编码逻辑**；明文 HTTP 兼容档仍禁生成二维码 | 覆盖 §3.1 B10“不自引第三方实现”隐含口径、§6.2 Phase 2a 与 §6.4 QR 条目 |
| **5** | 放宽过死静态门禁（G2、G5） | **G2**：仅禁止词间装饰性分隔符（` · `、` \| `），**允许正常使用 `/`**（如 `3 / 10`、`MB/s`、`Wi-Fi/网线`）。<br>**G5**：仅对颜色、圆角、字号、内外部间距（`padding`/`gap`/`margin`）强制 Token 化，**允许布局容器宽度（如 `56px`/`280px`/`320px`）与媒体查询断点使用 `px`** | 覆盖 §5.2 中 G2、G5 原规则 |
| **6** | 测试与原型瘦身 | 不做 63 格机械式全量脆弱断言；测试优先覆盖主路径与高危异常流（身份锁定、断网/离线按需探测、不支持防覆盖的文件系统、中继禁聊、门户 PIN 锁定） | 覆盖 §6.2 Phase 3 DoD“9×7=63 格全覆盖” |

### C.3 下一步治理顺序（不跳步）

1. 先按 Wave 1（B1/B2/B3/B5/B6/B13）起草并经用户确认 `DECISION-REGISTER.md` 登记项，同步修订 `docs/specs/` 对应条款与 `THIRD_PARTY_NOTICES.md`（B10 静态 vendor 条目）。
2. 如需启用强制阅读钩子，经用户确认后在 `AGENTS.md` 文首加入指向 `docs/design/PRODUCT.md` 与 `docs/design/DESIGN.md` 的指令，并同步更新 `docs/STATUS.md` 的 SHA-256 指纹基线。
3. Wave 1 闭环跑通并过主路径 + 5 类高危异常流验证后，再启动 Wave 2（B4/B7/B9/B11/B14/B15/B16/B18）。

### C.4 最终定型补充裁决（5 入口 + 文件管理 B18 + 指纹折叠）

> 本节记录产品负责人完成方案 A/B/C 评审后的**最终定型结论**（2026-12-25），**覆盖 C.1 #1 及前文中与本节冲突的 4 入口、默认常展指纹等旧口径**。同期未触碰任何业务源码、`docs/specs/` 或 `docs/decisions/DECISION-REGISTER.md`。

| # | 定型事项 | 最终裁决 | 覆盖前文 / 关联项 |
| :--- | :--- | :--- | :--- |
| **1** | 顶层导航（淘汰方案 C） | 定型为 **5 入口左侧 56px 独立图标导航轨**，固定顺序：`会话`（默认）/ `群发与队列` / `文件管理`（新增）/ `手机传文件` / `设置`，底部保留外观切换 | 覆盖 C.1 #1 中“4 入口”表述 |
| **2** | 「会话」左栏结构 | 锁定**方案 B 双子页签**（`常用` / `附近`），严格去重（同一设备只出现一次）；`附近` 页签底部常驻跨网段兜底入口（输入对方 IP / 粘贴连接名片） | 固化 §2.4 左栏交互形态 |
| **3** | 首次空状态双向引导 | 空状态卡片同时展示 **本机推荐局域网 IP + 一键复制连接名片**（方便报给对方），以及 **输入对方 IP / 粘贴连接名片**（点击询问后先展示带对方设备名与可展开指纹的预览卡，再进入配对） | 强化 §2.7 / §2.8 首启闭环 |
| **4** | 64 位指纹默认折叠披露 | 常规配对弹层、「我的设备」Sheet、「设备详情」检查器、询问/名片预览卡默认以 **6 位配对码 / 设备名** 为主，完整 64 位指纹收纳至可展开下拉栏（`展开核对完整设备指纹（64 位）`），展开后仍是完整 4×4 栅格、零截断。**例外（保持默认展开）**：`身份不一致锁定` 高危对比弹窗、`手机传文件` 证书核对区 | 修正前文“常规页默认直接展开 4×4 栅格”口径 |
| **5** | 新增「文件管理」顶层视图（**B18**） | 纳入 **`DEC-025`（批次 B）Wave 2**。面向所有已完整保存至指定接收目录的文件（含 P2P 接收与手机网页上传），遵循「磁盘平铺原子落盘 + 应用内多维虚拟分类 + 磁盘存在性诚实校验」。包含顶部接收目录条（当前路径 + `打开下载目录` + `更改目录`）、检索与筛选条（单框搜索文件名与来源/备注、7 类类型标签 `全部 / 文档 / 图片 / 音视频 / 压缩包 / 文件夹 / 其他`、来源筛选、按时间/大小/名称排序）、时间分组主列表（`今天 / 昨天 / 近 7 天 / 更早`）与高频动作（`打开所在文件夹` 只定位不执行、`转发` 带入群发、`复制路径`、`移除记录`），以及失效文件灰显标注 `文件已移动或删除` 与 `清除失效记录` | 新增 **B18（已收文件索引查询与磁盘存在性校验）**，定位复用 B16 |

**B18 关键安全与架构约束**：
- **不改磁盘落盘策略**：继续平铺原子无覆盖落盘，仅在应用层做虚拟分类与筛选。
- **有界只读查询与脱敏**：查询分页强制有界，返回路径严禁越出指定接收目录，不暴露私钥/PIN/令牌；定位操作复用 `DEC-027` B16（只定位不执行）。
- **物理隔离不变**：仅读写历史/索引数据，严禁耦合 `trust_pins.json`；历史库不可用时仅降级「文件管理」列表，不阻塞实时收发。
- **零新增外部依赖**：复用既有 `rusqlite` 与标准文件系统只读元数据检查，具体表字段与索引须待实现前核实 `docs/specs/`。
