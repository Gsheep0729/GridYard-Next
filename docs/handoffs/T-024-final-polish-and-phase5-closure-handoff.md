# T-024 体验重塑 Phase 4/5 终局收官交接单（执行单 #9）

- **日期**：2026-12-25
- **分支 / 基线**：`feat/t024-final-polish-clipboard-card-and-phase5-closure`（切自干净 `main @ a7e1e54`；未执行 `git commit`/`push`/`merge`/`rebase`）
- **总体结论**：**`Pass`**（Stage A–D 全量闭环；根 7 crate + 桌面壳 `19/19` + 单一 `zbus v5.19.0` + 前端 `84/84` G1–G14=0 + `P0-SETUP` 6/6 + `ci.yml` `--locked` + 29 图复评 `0B/0M` 且 T-023 5/5 MINOR 全闭环 + 安全审计 `PASS with minor findings` `0B/0M/5m` + `.deb` `8,587,078 B` SHA `1bbe3c65ae10` + 隔离冒烟 `ok=true`；未执行 `git commit`/`push`/`merge`/`rebase`）

## 1. 分阶段执行矩阵

### Stage A — 剪贴板 `GY1-` 感知 + 品牌几何空态/合成层动效 + 5 项视觉 MINOR：`Pass`
- **剪贴板 `GY1-` 连接名片感知**：
  - 新增纯逻辑模块 `apps/web-ui/desktop/clipboard_card.ts`（零 DOM/React，Node 可测；复用 `shared/connect_card.ts` 的 `decodeCard()`）：校验 `GY1-` 前缀、忽略大小写与空白/连字符归一化去重、排除本机 `selfPeerId`、静音捕获剪贴板异常/无 API 降级。
  - 接入 `apps/web-ui/desktop/main.tsx`：`window` `focus` 与 `document` `visibilitychange`（`visible`）触发只读检测，顶部展示轻量非模态 `.gy-clipboard-card-bar`（「检测到连接名片：<设备名>」+ 次按钮「查看并连接」+ 幽灵按钮「忽略」）；绝不自动建链、绝不自动信任、绝不日志/Toast 原文。
  - `apps/web-ui/desktop/views/ConversationsView.tsx`：移除列表底部重复 `InquiryPreviewCard`，改在右侧 `.gy-timeline-slot` 顶部 `.gy-inquiry-dock` 停靠（空态时保留于引导卡右栏，确保同屏唯一且 `760×540` 可见）。
  - 新增单测 `apps/web-ui/tests/clipboard_card.test.mjs`（5 用例全过）。
- **品牌几何空态与合成层微动效**：
  - `apps/web-ui/desktop/components.tsx` 新增 `EmptyGeoMark`（纯 CSS 语义 Token 几何线框 + 单源 `Icon`，零外链/零 Emoji/G5=G6=0），接入 `ConversationsView`、`FanoutQueueView`（compact）、`FilesView`。
  - `apps/web-ui/desktop/main.tsx` 为 `.gy-view-panel` 增加 `key={state.activeView}`；`apps/web-ui/desktop/styles.css` 增加仅合成层 `gy-view-enter`（`opacity` + `translateY(4px)`，`--gy-dur-fast` / `--gy-ease-standard`），并在独立的 `@media (prefers-reduced-motion: reduce)` 与 `:root[data-reduced-motion="true"]` 规则中降级为无位移 `gy-view-enter-reduced`（保留 `--gy-dur-countdown: 60000ms` 不变）。
- **清零 `T-023` 全部 5 项纯观感 MINOR**：
  1. `PreferencesSection.tsx` + 新增 `desktop/settings/quota_format.ts` + `tests/quota_format.test.mjs`：续传配额改为 `数值 + MiB/GiB` 输入与精确 `BigInt` 换算（零 DTO 变更，拒绝小数/负数/符号/超范围/溢出）。
  2. `FilesView.tsx`：门户运行时在目录路径下补可见行内提示「手机传文件运行中，请先停止后再更改接收目录。」（保留 `title`）。
  3. `RelaySection.tsx`：签发中继邀请行补「已生成一次性邀请码，为防旁观不直接回显」。
  4. `apps/web-ui/portal/{index.html,portal.ts}`：「一期不支持浏览器断点续传」→「当前版本不支持浏览器断点续传」，锁定横幅与登录态文案口语化（去除「会话令牌已作废轮换」/重复词），`desktop/components.tsx:152` 默认 prop `DER SHA-256` → `设备指纹（SHA-256）`。
  5. 执行 `node scripts/typecheck.mjs && node scripts/build.mjs --sync-portal && node scripts/build.mjs --check-portal && node --test ...` → **`84/84 pass`**，G1–G14 = `0`，5 视图最大 `471` 行（`ConversationsView 471 / FanoutQueueView 362 / FilesView 427 / PhonePortalView 380 / SettingsView 149`）。

### Stage B — 安全纵深防御与 CI 细节微调：`Pass`
- `crates/gridyard-core/src/logging.rs`：`SENSITIVE_FIELDS` 增补 `"ticket_id"` 与 `"invite_code"`；`redact()` 增补裸 `GYR1-`（payload base64url ≥ 8 字节）就地替换为 `[REDACTED]`（保留句尾标点、保证幂等、不误伤普通设备名/正常文本）；新增综合单测，`logging::tests` **15/15 pass**。
- `apps/desktop-tauri/src-tauri/src/ipc.rs`：`simplify_windows_verbatim_path` 的 `\\?\UNC\` 分支补 `<= 248` 长度守卫及至少两段非空 `server\share`（拒 `.`/`..`/`/`/`\0`）校验，并补全边界单测，`ipc::tests` **4/4 pass**。
- `.github/workflows/ci.yml`：根 workspace 零 GUI `cargo tree` 断言补 `--locked`，`yaml.safe_load` → **`YAML_OK`**。

### Stage C — Phase 5 归档、`DEC-016` GA 预备草案与 §4.2 失败场景矩阵：`Pass`
- `docs/design/04-ui-polish-backlog.md`：顶部状态已更新为「已由 `T-017`–`T-024` 全量闭环（2026-12-25）」，文末附 P0/P1/P2 闭环对照表。
- `docs/design/dec-drafts/DEC-016-ga-relay-chat-prep.md`：新建 **`47` 行**（≤100 行），明确标 `DRAFT — 待产品负责人裁决`，列出方案 A（GA 前每会话显式开关、默认关、常驻「经中继」徽章）与方案 B（1.0 维持禁聊顺延至 1.x）；未改任何协议/运行时禁聊行为。

### §4.2 失败与边界场景走查矩阵（17 项，`GRIDYARD_NEXT_REFORM_DECISION.md`）

| # | 场景 / 规范码 | 自动化测试 / 截图覆盖证据 | 诚实状态 |
| :--- | :--- | :--- | :--- |
| 1 | 附近无设备 / AP 隔离 / 对方未开 | `ConversationsView.tsx` 引导空态；`desktop-1280-empty-{light,dark}.png`；`t023_full_journey::b1_b2_b3_b14...` | `Pass`（UI/回环）；校园 AP 隔离实网 `Blocked` |
| 2 | 只输 IP 无应答（`no_reply`） | `t023_full_journey::b1_b2_b3_b14...`、`t019_wave1.rs`、`ConversationsView.tsx` 上次询问未应答提示 | `Pass`（回环/单测）；跨网段实网 `NotRun` |
| 3 | 名片格式错 / 公网 IP / 剪贴板降级 | `connect_card.test.mjs`、`clipboard_card.test.mjs`（5/5）、`desktop-1280-clipboard-card-{light,dark}.png` | `Pass` |
| 4 | 身份不一致锁定（`TrustMismatch` / `PersistFailed`） | `components.test.mjs`（webui#18 + G9）、`desktop-1280-mismatch-{light,dark}.png`、`core_e2e.rs` | `Pass` |
| 5 | 配对码不一致 / 3 次失败冷却 60s | `components.test.mjs`（高危流/倒计时）、`t014_core_regressions.rs` | `Pass` |
| 6 | 等待对方确认超时（`120_000 ms`） | `components.test.mjs` 配对弹层状态机、`core_e2e.rs` | `Pass`（单测/状态机）；双人真机人工超时 `NotRun` |
| 7 | 经中继禁聊（`ChatRelayForbidden`） | `chat_relay_policy.rs`、`t023_full_journey::b9_relay_host...`、`components.test.mjs`（`DEC-016`） | `Pass`（1.0 禁聊策略） |
| 8 | 大文件传输中断（`Interrupted`） | `components.test.mjs`、`oracle4_restart.rs`、`t013_wiring.rs` | `Pass`（Linux） |
| 9 | 续传时源文件变化（`SourceChanged` / `CorruptedMeta`） | `P0-M3b`（7/7 3 GiB `SIGKILL`）、`core_e2e.rs` | `Pass`（Linux） |
| 10 | 磁盘不支持防覆盖保存（`DiskPublishUnsupportedFs`） | `components.test.mjs`、`gridyard-fs-atomic` 测试、`P0-M2`（Linux） | `Pass`（Linux）；Win/macOS 实机 `Blocked` |
| 11 | 接收目录无权限 / 不存在 / 磁盘满 | `t014_core_regressions.rs`、`t022_wave2.rs`（Unix 只读降级）、`FilesView.tsx` | `Pass`（Linux） |
| 12 | 配对记录损坏（`StoreCorruptOrUnreadable`） | `components.test.mjs`（G11 + 损坏横幅）、`t014_core_regressions.rs` | `Pass` |
| 13 | 本地服务未响应 / 浏览器只读预览 | `main.tsx` 持久横幅、`bridge.ts` 预览降级、`components.test.mjs` | `Pass` |
| 14 | 门户 PIN 错 5 次锁 60s（`PinLocked60s`） | `panel_fingerprint.test.mjs`、`components.test.mjs`、`portal-390-locked-60s.png` | `Pass`（Linux/Chrome）；iOS Safari `NotRun` |
| 15 | 明文 HTTP 临时模式开启中 | `components.test.mjs`（G12）、`desktop-1280-http-confirm-{light,dark}.png`、`t023_full_journey::b7_...` | `Pass`（Linux） |
| 16 | 门户证书指纹不一致（`CertificateFingerprintMismatch`） | `panel_fingerprint.test.mjs`、`portal-390-fingerprint-mismatch.png`、`tls_security.rs` | `Pass`（Linux/Chrome）；iOS Safari `NotRun` |
| 17 | 群发部分目标失败 | `FanoutQueueView.tsx`、`components.test.mjs`（G11 / 12 选 10） | `Pass`（UI/状态机）；10 台真实物理设备群发 `NotRun` |

### Stage D — 全栈门禁 / 截图复评 / `.deb` 复打冒烟：`Pass`
- **根 7 crate 离线门禁**（`CARGO_HOME="$PWD/target/phase0/cargo-home"`）：
  - `cargo fmt --all -- --check`：`PASS`
  - `cargo clippy --workspace --all-targets --offline -- -D warnings`：`PASS`
  - 3 组 feature clippy（`gridyard-fs-atomic --features audit-guard`、`gridyard-net --features audit-guard`、`gridyard-web-portal --features test-util`）：全 `PASS`
  - `cargo-deny --offline --locked check licenses`：`licenses ok`
  - `cargo tree --offline --locked -e normal`：`ROOT_TREE_ZERO_GUI_OK`
  - `cargo test --workspace --offline`：`PASS`（`103.2s`）
- **桌面壳离线门禁**：`cargo fmt -- --check`、`cargo clippy --all-targets --offline -- -D warnings`、`cargo test --offline` **`19/19 pass`**、`cargo tree --offline --locked -i zbus` = **单一 `zbus v5.19.0`**、`cargo-deny --offline --locked check licenses` = `licenses ok`。
- **前端与门户门禁**：`typecheck.mjs && build.mjs --sync-portal && build.mjs --check-portal && node --test` → **`84/84 pass`**（G1–G14 = `0`，5 视图最大 `471` 行）。
- **基线与 Token 校验**：`P0-SETUP.py` `BASELINES_OK=6/6`；`sync_design_tokens.py --check` `Pass`（311 root vars / 81 dark vars / 7 motion durations）。
- **终局三视口截图与独立只读读图复评**（主会话零读 PNG；`target/p1-meta/t024/screenshots/` **`29/29`** 张，`verify_shots.py` `ok=true, expected=29, present=29, issues=[], extraPng=[]`；复评子代理 `b470d2b8-b3d5-44ec-b803-6383e148128d`）：
  - **T-023 遗留 5 项 MINOR 核验**：**`5 / 5 Closed`**（① 设置页续传配额 `10` + `GiB`；② 文件管理宽/窄窗门户运行禁改目录行内提示；③ 中继签发邀请「已生成一次性邀请码，为防旁观不直接回显」；④ 门户「当前版本不支持浏览器断点续传」；⑤ 门户 60s 锁横幅「此前登录已自动退出…」）。
  - **新特性核验**：剪贴板 `GY1-` 提示条浅/深色清晰无遮挡、无主按钮重复；会话/群发/文件管理几何空态克制无 Emoji/渐变；切换动画无半透明抓拍帧。
  - **总计**：桌面（`1280×800` 22 图 + `760×540` 4 图，共 26 图）**`BLOCKING=0 / MAJOR=0 / MINOR=1`**；门户 `390×844`（3 图）**`BLOCKING=0 / MAJOR=0 / MINOR=0`**。
  - **诚实记录 1 项非阻断新 MINOR**：禁用态「更改目录」链接按钮（`.gy-btn-link:disabled`）仍带淡蓝强调色，后续可补 `color: var(--gy-text-secondary); text-decoration: none;`（当前已有紧邻行内禁用提示缓解）。
- **独立只读安全与门禁审计**（子代理 `7c4df0fb-72c1-4561-b4dd-ccd8047faa20`）：**`PASS with minor findings`（`0B / 0M / 5m`）**——红线全空、`logging.rs` 与 `ipc.rs` UNC 守卫通过、`clipboard_card.ts` 与 `quota_format.ts` 契约严密、`DEC-016` 运行时零改动、零生产 `unwrap`/`expect`/`panic`/新 `unsafe`、零 `"安全"`/G1/G2 泄漏。5 项非阻断纵深建议留后续迭代（① `clipboard_card.ts` 早期长度上限；② 移除未消费字段 `rawText`；③ 剪贴板切为非名片后自动收起提示条；④ 非对齐配额保存 TTL 时提示取整；⑤ `\\?\UNC\` 更深层 `.` 段守卫，下游已由 `sanitize_picked_path` 拦截）。
- **Linux `.deb` 复打与隔离冒烟**（`bash scripts/package_linux.sh`，零警告，exit `0`）：
  - `target/dist/linux/gridyard-desktop_0.1.0_amd64.deb`：**`8,587,078 B`**，SHA-256 **`1bbe3c65ae106bb3ba1ff44a422d518e4f022ac205f1c4424479ffc01d951cf2`**（`1bbe3c65ae10`）。
  - 二进制 SHA-256：`0fc387c858ec7a5098d1275fe2028b766b74d057180ded74ed64fa3c523af91a`（`extractedShaMatch=true`）；`ldd` **`127` 已链 / `0` 缺**；4 图标全 `Pass`；4 合规文档全 `Pass`（`docDirMode=0o755`）。
  - `target/dist/linux/sbom.json`：**`128,700 B`**，SHA-256 `65f8a6cd7450a311b882608487c16828ebf97bca57d0a1988e617c4ef1bcc49b`（`corePackages=164/157 ext`, `tauriPackages=509/502 ext`, `npmChecked=10`, `licenseViolations=[]`, `status=Pass`）。
  - `bash target/p1-meta/t024/smoke.sh` → **`ok=true`**（`1321ms`）：`activate.sock` **`0o600`**、`ipc/` **`0o700`**、单实例二开 exit `0`（`103ms`）、`SIGTERM` 优雅退出 exit `0`（`88ms`）、`strayProcs=0`、`secretLeaked=false`（隔离目录运行，未触碰宿主机用户原有实例）。

### DESLOP_REVIEW 自检回执
- 视口截图核验：1280×800 [Pass]（`0B/0M/1m`） | 760×540 [Pass]（`0B/0M`） | 门户 390×844 [Pass]（`0B/0M/0m`）
- 文案/术语（G1–G3, G9–G10, G14，无“安全”，G2 允许 `/`）：Pass（全仓 G1–G14=0，固定声明与完整 64-hex 核对完好）
- 视觉/Token/图标（G4–G6, G13，单主按钮，G5 允许布局/断点 `px`）：Pass
- 层级/行为（G7–G8, G11–G12，指纹默认折叠，离线不锁死，未配对拖入待发）：Pass
- 文件管理 B18 专项（扁平分区、无主填充按钮、失效诚实态、平铺落盘）：Pass
- 5 类高危异常流覆盖（未做 63 格机械断言）：Pass（见 §4.2 #4/#7/#10/#14/#15/#16）
- 回写 `DESIGN.md` §6 Anti-Patterns 条目：无新增（本轮 5 项均沿既有条目收口）

## 2. 未覆盖 / Blocked / NotRun（诚实五态）
- **Windows 实机（`P0-B2` / `P0-M2`、`balanced` 截图）**、**macOS 实机（`P0-B3` / `P0-M2`、`1.x`、`glass` 截图）**：**`NotRun` / `Blocked`**。
- **校园实网（`P0-A` `NET-01..06`、AP 隔离、10 台物理群发）**、**iOS Safari（`P0-B4`）**、**`dpkg -i` 安装/卸载全流程**、**`DEC-016` GA 每会话聊天开关实现**：**`NotRun` / `Blocked`**（`DEC-016` 已备草案待产品负责人拍板方案 A/B）。
- **交叉目标 `cargo check`**：**`NotRun`**。

## 3. 红线核验与建议提交说明
- 分支 `feat/t024-final-polish-clipboard-card-and-phase5-closure`，`HEAD=a7e1e54`（未执行 `commit`/`push`/`merge`/`rebase`）；红线 `git diff --stat` 为空，`docs/STATUS.md` 仅更新顶部与 §1.3（§2/§3 零改动）。
- **建议总控验收提交说明**：`feat(ui): T-024 clipboard card bar, geometric empty states, 5 MINORs, security redaction, and Phase 5 closure`
