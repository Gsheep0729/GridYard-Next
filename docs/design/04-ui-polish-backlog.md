# UI/UX 深化改进清单（`docs/design/04-ui-polish-backlog.md`）

- **状态**：已由 `T-017`–`T-024` 全量闭环（2026-12-25；Linux 软件与三视口视觉项全 `Pass`，Win/macOS 实机截图诚实标 `NotRun/Blocked`）
- **约束前提**：继续严格遵守 [docs/design/README.md](README.md) 的 6 条视觉/动效强制红线（全 Token 化、零外链/零 Tailwind、仅合成层 `transform`/`opacity`/`clip-path`、`solid` 降级与 `60000ms` 锁定倒计时、图标+文字双表达、高对比度与热区达标）以及 `apps/web-ui/tests/static_hygiene.test.mjs`（零 `"安全"` 绝对化措辞、零 `any`、零裸色值）。

---

## 1. 现状诊断（基于 `apps/web-ui/desktop/` 实码审阅）

| 痛点 | 源码位置 | 具体问题 |
| :--- | :--- | :--- |
| **工程协议字段直露主界面** | `apps/web-ui/desktop/views.tsx`（`PeersView` L77–482） | 首屏直接暴露 `pairing_id`（32-hex）、`ticket_id`、`expires_at_ms`（u64 十进制字符串）、`mac_hex`（64-hex）与“手动 IP + 端口”表单，更像协议调试台而非消费级局域网协作工具 |
| **内部术语泄露进用户文案** | `views.tsx`（各视图副标题与标签） | 如“四态 fail-closed 信任管理”“DEC-016”“u64”“R3”等工程黑话直接呈现给终端用户，信息密度偏高、亲和力不足 |
| **“卡片墙”扁平缺乏主次焦点** | `apps/web-ui/desktop/styles.css`（1,272 行） | 每个视图都堆叠全宽 `.gy-card` 表单块，缺少明确视觉重心（如设备磁贴雷达区、拖拽暂存画布、门户大字 PIN+URL 主卡） |
| **指纹矩阵差异标记破坏对齐** | `apps/web-ui/desktop/components.tsx:180` | `isDiff` 直接拼接 `" [≠]"` 字符串，破坏等宽 4×4 栅格列对齐，扫读体验不够精致 |
| **单文件过大不利于精细迭代** | `apps/web-ui/desktop/views.tsx`（1,939 行） | 6 个视图全部堆在单一文件，样式与交互微调成本高 |
| **门户二维码与跨端视觉复核缺失** | `apps/web-ui/desktop/views.tsx`（`PortalView`）、`portal/` | 局域网门户缺少离线本地生成 SVG 二维码（手机仍需手输 IP:端口）；且尚未在 Windows WebView2 / macOS WKWebView 真实截图复核 `glass` / `balanced` / `solid` 观感 |

---

## 2. 分优先级改进路线（P0 → P2）

### P0 — 信息架构与“去工程感”重塑（先提升第一眼质感）

1. **渐进式披露（Progressive Disclosure）**：
   - `PeersView`：主视觉改为干净的**设备磁贴网格 / 在线雷达区**（名称、系统/类型线性图标、简洁连接档位与信任状态角标、一键「发送文件 / 发消息」主操作）；将“手动 IP + 端口”和“中继票据（`pairing_id`/`ticket_id`/`expires_at_ms`/`mac_hex`）”收进默认折叠的「高级连接 / 粘贴邀请串」面板，并支持**单行粘贴邀请码自动解析**（保留现有 Zod 严格校验与 IP 字面量限制）。
   - `TransfersView`：顶部改为大面积**拖拽投放主画布**（支持多文件/目录投放态动画），下方分离「进行中 / 已完成 / 异常」三档视图切换；把批量选人（12 选 10）做成直观勾选胶囊栏。
   - `PortalView`：打造居中主卡——大号清晰 `PIN`（等宽间距分组）+ 局域网 URL + **零外链离线纯 SVG 二维码**（若新增纯算法二维码模块，须零新 npm 依赖或按许可审批后引入）+ 状态倒计时环；高级网络接口切换收至次级折叠区。
2. **用户文案人话化（保留安全诚实底线）**：
   - 将工程术语转化为自然中文（如“四态 fail-closed”→“仅已确认设备可收发”，“R3 诊断”→“连通排查”，`expires_at_ms`→“有效期”），**同时严格保留** `DEC-016` 中继禁聊说明、64-hex 指纹未核验标注、HTTP 兼容红字警示、已观测/未知诚实区分与零 `"安全"` 字样红线。
   - 顺手闭环 `T-015` 实窗观测项：确认 HTTP 兼容警示弹窗与提示语清晰展示带端口的 HTTPS 默认 URL（`hasHttpsUrlWithPort`）。

### P1 — 视觉层次、组件拆分与微交互打磨

1. **拆分 `views.tsx`（1,939 行）**：按视图拆分为 `apps/web-ui/desktop/views/{Peers,Transfers,Chat,Portal,Backup,Settings}View.tsx` + 共享样式分区，保持 `build.mjs` / `typecheck.mjs` / `41/41` 测试全绿。
2. **指纹对比列对齐优化**：移除 `components.tsx:180` 会撑宽单元格的 `" [≠]"` 文本拼接，改为统一 `border`/下划线 + 角标指示 + 完整 `aria-label`（兼顾色弱可读与 4×4 等宽对齐，且仍不截断任何 64-hex 字符）。
3. **空状态与品牌融合**：结合官方 [gridyard-dark.svg](brand/gridyard-dark.svg) / [gridyard-light.svg](brand/gridyard-light.svg) 设计极简线条几何空状态（设备未发现、暂无传输、暂无消息），强化产品辨识度。
4. **桌面壳 chrome 与动效节奏**：
   - 优化侧栏/顶栏留白、字重层级与 1 个视图 1 个主导主按钮（`--gy-accent-primary`）的视觉克制；
   - 视图切换增加轻微合成层过渡（`opacity` + `translateY(4px)`，受 `prefers-reduced-motion` 自动收缩）；
   - 按压/悬停反馈统一物理曲线，杜绝生硬跳变。
   - `ChatView`：消息气泡对齐现代桌面 IM 间距、时间分组与输入区质感（保持 4 层 IME 防护与中继禁聊保留草稿）。

### P2 — 三端真实截图视觉评审

1. 在 Linux（`solid`）、Windows WebView2（`balanced`）、macOS WKWebView（`glass`）及手机门户（`390×844`）分别采集**浅色 + 深色、宽屏 `1280×800` + 窄屏 `760×540`** 真实截图（仅交由独立读图评审代理返回纯文本改进清单）。
2. 收敛 `0 BLOCKING` 视觉问题（截断、重叠、对比度不足、滚动条遮挡、焦点框被裁切、毛玻璃过重或文字发虚）。

---

## 3. 自动化与门禁护栏（改 UI 必过）

- `cd apps/web-ui && node scripts/typecheck.mjs && node scripts/build.mjs --check-portal && node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs`
- 如改到门户样式或脚本：先跑 `node scripts/build.mjs --sync-portal`，再 `--check-portal`；
- 如改到视觉 Tokens：保持 `docs/design/tokens.json`、`tokens.css` 与 `tokens.generated.ts` 同步；
- 最终必须重新运行对应平台的打包脚本及核心测试，确保不因 UI 改动引入回归。

---

## 4. 闭环对照表（`T-017`–`T-024`，2026-12-25 归档）

| 优先级 / 条目 | 落地位置与关键证据 | 诚实状态 |
| :--- | :--- | :--- |
| P0 #1 渐进式披露（设备/群发/门户主卡 + 离线 SVG 二维码 + 粘贴邀请串） | `T-019`–`T-022`：`ConversationsView.tsx`、`FanoutQueueView.tsx`、`PhonePortalView.tsx`、`shared/qr.ts`、`shared/relay_invite.ts`、`desktop/clipboard_card.ts` | `Pass`（Linux） |
| P0 #2 用户文案人话化（零源码泄漏、零「安全」、HTTPS 带端口提示） | `T-017`/`T-020`/`T-023`/`T-024`：`copy_hygiene.test.mjs`、`static_hygiene.test.mjs`（G1–G14=0）、`components.tsx`、`portal/{index.html,portal.ts}` | `Pass` |
| P1 #1 拆分 `views.tsx`（1,939 行） | `apps/web-ui/desktop/views/{Conversations,FanoutQueue,Files,PhonePortal,Settings}View.tsx`（5 文件均 `≤471` 行） | `Pass` |
| P1 #2 指纹对比 4×4 等宽列对齐（移除 `[≠]`） | `components.tsx` `FingerprintGrid` + G9 单测 | `Pass` |
| P1 #3 几何空状态与品牌融合 | `T-024`：`components.tsx` `EmptyGeoMark`（纯 CSS 语义 Token 几何线框 + 单源 `Icon`，零外链/零 Emoji/G5=G6=0），接入会话/群发/文件管理空态 | `Pass`（Linux） |
| P1 #4 桌面壳 chrome 与合成层动效节奏 | `T-020`/`T-024`：56px 左侧 5 入口导航轨、单主按钮、`styles.css` `.gy-view-panel` `opacity + translateY(4px)`（`prefers-reduced-motion` 与 `data-reduced-motion="true"` 自动降级） | `Pass`（Linux） |
| P2 Linux `solid` + 门户 `390×844` 三视口截图闭环 | `T-021`–`T-024` 独立只读读图复评（`target/p1-meta/t024/screenshots/`） | `Pass`（Linux） |
| P2 Windows WebView2（`balanced`）/ macOS WKWebView（`glass`）实机截图 | 缺 Win/macOS 实机，待跨平台切机 `platform/windows` 与 `1.x` macOS 验收 | `NotRun` / `Blocked` |
