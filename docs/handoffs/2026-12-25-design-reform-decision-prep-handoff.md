# 交接文档：GridYard-Next 产品级体验重构决策（调研与预分析准备稿）

- **日期**：2026-12-25
- **基准**：`main @ 129c6bb`（工作区另有未跟踪文件 `docs/design/ai_slop.md`，未修改）
- **性质**：只读调研与决策准备工作；**未修改任何业务源码、冻结规格、协议、测试或既有文档**
- **本轮唯一产物**：本交接文档（另仅更新 `docs/STATUS.md` 的写入者状态与索引指针）
- **下一位「决策文档撰写」会话的唯一交付物**：`docs/design/GRIDYARD_NEXT_REFORM_DECISION.md`

> **给下一位会话的三句话**：先读完本文件（仓库证据已全部备好，不必全仓重扫）；再读 `docs/design/ai_slop.md`（注意：原提示词写的 `docs/design/ai-slop-and-agent-ui-guide.md` **不存在**，实际文件是 `ai_slop.md`）；然后只创建 `docs/design/GRIDYARD_NEXT_REFORM_DECISION.md`，其余任何文件都不要动。文末 §7 附有可直接粘贴给好模型的最终提示词，§8 附原始任务的完整要求清单。

---

## 0. 本轮已完成的准备工作清单

1. 通读 `AGENTS.md`、`docs/STATUS.md`、`docs/design/README.md`、`docs/design/ai_slop.md`、`docs/design/04-ui-polish-backlog.md`、`docs/decisions/DECISION-REGISTER.md`、`docs/specs/README.md`、`docs/design/03` 关键章节。
2. 阅读 `apps/web-ui` 全部源码（`desktop/*`、`portal/*`、`shared/*`、`tests/*`、`scripts/*`）。
3. 阅读桌面宿主 `apps/desktop-tauri/src-tauri/src/{main,ipc,host,single_instance,tray}.rs` 实际入口与命令接线；核对 `tauri.conf.json`。
4. 抽查 Rust 核心 7 crate 中与体验直接相关的路径：`gridyard-core/src/{runtime,dispatch,dto,pairing,trust_gate,config,error}`、`gridyard-net/src/{disco,node,relay,config,api}`、`gridyard-storage/src/{schema,trust,prefs,history,model}`、`gridyard-web-portal/src/{routes,pages,config,auth,tls_cert,node}`、`gridyard-proto/src/{error_code,sas}`。
5. 核对了 `docs/design/tokens.css` 的 z-index / 触摸/倒计时 Token、`apps/web-ui/tests/static_hygiene.test.mjs` 全部现有静态门禁。
6. 未运行任何构建/测试（本轮不修改代码，无需运行；所有结论均为静态读码与既有收据，**不得**写成运行时 `Pass`）。

---

## 1. 治理边界、只读禁区与安全铁律（下一位会话必须遵守）

### 1.1 文档效力顺序
`AGENTS.md` → `docs/decisions/DECISION-REGISTER.md` → `docs/adr/ADR-001-architecture.md` → `docs/specs/`（FROZEN v1.1）→ 设计文档。

- 现状：`docs/specs/` **FROZEN v1.1（2026-12-20）**；`DECISION-REGISTER.md` v2.2（已登记到 `DEC-023`）。
- 基线 SHA-256（本轮核对仍为锁定值，下一位会话**不得**破坏）：
  - `AGENTS.md`：`5b2df536d80afc2a81d93f675493219c0528d8498b4ec579e0f93d643d14bbd7`
  - `docs/adr/ADR-001-architecture.md`：`e43cf5336e2a34cb0a15b481df43eb23977726b123bbc402b66063bd3423f9cd`
- 决策文档如果提出**需求口径 / 协议字段 / 错误码 / 安全参数 / 治理规则**变更：必须在文中写明治理路径：**先在 `docs/decisions/DECISION-REGISTER.md` 登记并获用户确认 → 再改对应 specs/ADR → 最后实现**（AGENTS §3.6）。本次任务只是提案，不实施。

### 1.2 只读禁区（本轮与下一位会话都不得修改）
`docs/specs/`、`docs/decisions/`、`docs/adr/`、`docs/reviews/`、`tests/e2e-oracle/`、`THIRD_PARTY_NOTICES.md`、根 `deny.toml`、`docs/design/brand/`、旧仓 `../GridYard/GridYard`、`docs/tasks/`（任务卡正文不可改）。
此外本轮任务性质决定：**任何业务源码（`crates/`、`apps/`）也不得修改**；`docs/design/04-ui-polish-backlog.md` 等既有设计文档也不要在本次决策会话中顺手改写。

### 1.3 必须死守的安全/架构铁律（提案不得削弱）
1. **零公网依赖**：断外网纯内网可用；零公网控制面 / STUN / TURN / 中继 / 外部 DNS / 遥测 / CDN。网络探测仅面向获准对端、有界速率。
2. **原生 P2P 身份与信任**：TCP + TLS 1.3 RFC 7250 Ed25519 RPK + `yamux`；`trust_pins.json` 四态严格 fail-closed；`MismatchLocked` **严禁直通 Trusted**；信任库损坏一律停用自动信任与传输。
3. **原子无覆盖发布**：默认对不支持无覆盖原子发布的文件系统 fail-closed（`DiskPublishUnsupportedFs`），禁止提供“强行覆盖”；兼容发布模式默认关闭、须显式开启、绝不自动删用户文件名。
4. **中继禁聊（DEC-016）**：经中继路径在线聊天由**端点侧**拒收（`ChatRelayForbidden`），草稿保留；不得把它做成可绕过提醒。
5. **Web 门户**：默认自签 HTTPS + 持久化私钥 + 分级指纹（16+16 已核验 / 未核验诚实标注，同时展示完整 64-hex）；PIN 6 位、错 5 次锁 60s、256-bit Token、15min 滑动 / 12h 绝对上限；HTTP 兼容模式默认关闭、10 分钟自动关闭、须精确确认串与红字弹窗、禁沿用 HTTPS 档 PIN；Host / Origin / `Sec-Fetch-Site` 精确校验。
6. **文件字节流不入 JS/IPC 内存**；前端只提交 Command 意图并渲染脱敏快照；路径/授权/覆盖/票据/终态裁决都在 Rust。
7. **数据隔离**：业务备份导出天然排除私钥、身份密钥、`trust_pins.json`；封闭偏好键集；单实例锁。
8. **UI/静态红线**：零外链 URL、零 Emoji 主图标、零 Tailwind、零 `any`；业务 CSS 仅用 `--gy-*` Token（禁裸色值/裸 px 魔法值）；动画仅合成层 `transform/opacity/clip-path`；严禁把 `--gy-dur-countdown: 60000ms` 缩短；用户文案**永不出现“安全”二字**（`static_hygiene.test.mjs` 强制）；64-hex 指纹零截断；R3 诊断必须区分“已观测事实 / 未知”，不得猜根因。
9. **许可**：原创源码 `MIT OR Apache-2.0`；严禁静态链接/vendored GPL/AGPL/LGPL；新 crate / npm 包必须先登记并过 `cargo-deny` / npm 许可审查（当前依赖均已离线缓存/锁定，见根 `Cargo.toml`、`apps/web-ui/package.json`）。
10. **诚实五态**：`Pass / Pivot / Fail / Blocked / NotRun`；编译通过、静态读码不得写成运行时通过。

> **注意**：用户提示词有“不牺牲安全”的授权，但**不是**授予改动冻结规格/协议/错误码枚举的权限；任何此类改动只能作为“提案”写入决策文档，并注明需先走 DEC 登记。

---

## 2. 仓库速查地图（含关键坐标）

### 2.1 架构与入口
```text
apps/desktop-tauri/src-tauri   # Tauri 2 极薄壳（独立 workspace，不属根 Cargo workspace）
  main.rs : 启动入口 / CoreConfig 拼装 / 托盘 / 单实例 / 4 阶段停机 / 事件转发
  ipc.rs  : 6 个 Tauri command（core_command / host_env / portal_snapshot /
            export_backup_summary / pick_files / pick_directory）——均极薄
  host.rs : 平台探测（dmabuf / material / receive_dir / device_name / LAN IP 枚举）
apps/web-ui                    # 共享前端（esbuild 打包，无 Vite、无 Tailwind）
  desktop/ : React 19 桌面 UI（views.tsx、state.ts、components.tsx、icons.tsx、main.tsx、bridge.ts、styles.css）
  portal/  : 零框架严格 TS 手机门户（portal.ts、index.html、icons.ts、styles.css）
  shared/  : Zod v4 schemas、格式、状态纯函数、IME 守卫、toast、transfer reducer、error_catalog
  tests/   : static_hygiene(7) / components(12) / contract_parity(14) 项 describe/it
  scripts/ : build.mjs（拼 tokens.css；--sync-portal / --check-portal）、typecheck.mjs
crates/                        # 根 workspace 7 crate（零 GUI / 零 unsafe 业务）
  gridyard-proto               # 10B 帧头、31B GYS2 流头、状态机、53 错误码、SAS 派生、R3
  gridyard-fs-atomic           # 唯一受审 unsafe 区；无覆盖原子发布；replace_owned_state_file 白名单
  gridyard-storage             # rusqlite bundled WAL + trust_pins.json 物理隔离 + 单实例锁
  gridyard-net                 # T0/T2/T4、UDP 发现、TLS RPK、yamux、续传、R3 Probe
  gridyard-web-portal          # 内嵌 axum HTTPS/PIN 门户（上传）
  gridyard-core                # Tokio Actor 组合根；CoreCommand(24) ↔ CoreEvent(32) 脱敏 DTO
  gridyard-server              # 独立无头目录/盲中继 MVP（客户端自动接线待后续）
docs/design/                   # 01 tokens基础 / 02 动效 / 03 六大界面安全UX / 04 UI深化清单 / ai_slop.md
tests/e2e-oracle/              # 独立黑盒验收（只读）
```

### 2.2 契约规模（用作文档引用）
- `CoreCommand::TAGS`（24）：`start_pairing`, `confirm_pairing`, `report_pairing_mismatch`, `cancel_pairing`, `revoke_trust`, `repair_trust_store`, `send_files`, `broadcast_files`, `accept_transfer`, `reject_transfer`, `cancel_transfer`, `resume_transfer`, `send_chat`, `probe`, `start_relay_host`, `stop_relay_host`, `issue_relay_invites`, `join_relay`, `set_receive_dir`, `web_portal`, `set_compat_publish_mode`, `export_backup_summary`, `shutdown`。
- `CoreEvent`（32）：`started`, `peer_discovered`, `trust_changed`, `trust_mismatch_detected`, `peer_connection_changed`, `pairing_code`, `pairing_completed`, `pairing_failed`, `transfer_offered`, `transfer_started`, `transfer_progress`, `transfer_item_saved`, `transfer_finished`, `transfer_interrupted`, `chat_received`, `chat_sent`, `chat_delivered`, `chat_failed`, `diagnostic_ready`, `relay_host_changed`, `relay_invited`, `web_portal_started`, `web_portal_certificate_changed`, `web_portal_pin_locked`, `web_portal_pin_unlocked`, `web_portal_session_authorized`, `web_portal_upload_completed`, `web_portal_upload_aborted`, `web_portal_compat_changed`, `shutting_down`, `shutdown_finished`, `error`。
- `WebPortalAction`：`revoke_sessions` / `rotate_pin` / `change_port` / `enable_compat_http` / `disable_compat_http` / `refresh_certificate`（**无 start/stop**）。
- 门户路由：`GET /`、`/panel.js`、`/health`、`/authorized`、`POST /pin`、`/upload`、`/compat`（仅 HTTPS 挂载）、`GET /ws`。**只有 `/upload`，没有桌面→手机下载**。
- 规范错误码：53 个（`crates/gridyard-proto/tests/fixtures/error_codes.v1.json`；`error_catalog.ts` 与其双向校验）。常用：`DiskPublishUnsupportedFs`、`ManifestMismatch`、`CorruptedMeta`、`DigestMismatch`、`Collision`、`DiskFull`、`PermissionDenied`、`NoReachablePath`、`TrustRequired`、`TrustMismatch`、`TrustMismatchPersistFailed`、`TrustPinsCorrupted`、`SasMismatch`、`PairingCooldownLocked`、`PinInvalidOrWrong`、`PinLocked60s`、`PortalSessionExpired`、`CertificateFingerprintMismatch`、`ChatRelayForbidden`、`UploadBusy429`、`BodyTooLarge413`、`BadRequestTeHeader`、`CompatPublishIncomplete`。
- PIN/配对常量：`PIN_MAX_FAILURES=5`、`PIN_LOCK_DURATION_MS=60_000`、`COMPAT_HTTP_MAX_MS=600_000`、`SESSION_IDLE_TIMEOUT_MS=900_000`、`SESSION_ABSOLUTE_TIMEOUT_MS=43_200_000`、`MAX_UPLOAD_BYTES=4_000_000_000`、`PAIRING_MAX_FAILURES=3`、`PAIRING_COOLDOWN_MS=60_000`、`PAIRING_WAIT_TIMEOUT_MS=120_000`。
- 端口策略：`ListenConfig.preferred_port` + `LISTEN_FALLBACK_PORTS=8`；桌面 `GY_LISTEN_PORT` 未设时默认 `0`（内核随机分配）。门户默认 `8443`（`GY_PORTAL_PORT` 覆盖）。

### 2.3 当前桌面 UI 精确坐标（`apps/web-ui/desktop/`）
| 视图/部分 | 位置 | 说明 |
| :--- | :--- | :--- |
| 导航定义 `NAV_ITEMS` | `main.tsx:57` | 6 项：发现与信任 / 传输与群发 / 直连聊天 / 局域网门户 / 备份与偏好 / 设置与诊断 |
| `PeersView` | `views.tsx:77` | 设备列表 + 手动 IP:端口表单 + 中继宿主卡 + 票据加入折叠区 |
| `TransfersView` | `views.tsx:508` | 拖拽区 + 12 选 10 群发选择器 + 传输队列 |
| `ChatView` | `views.tsx:957` | 左侧会话对象 + 消息区 + 4 层 IME 守卫 |
| `PortalView` | `views.tsx:1213` | URL/指纹/PIN/端口/刷新证书/兼容 HTTP |
| `BackupView` | `views.tsx:1534` | 导出脱敏摘要 + 封闭偏好键集 |
| `SettingsView` | `views.tsx:1641` | 材质/主题/动效/接收目录/兼容发布模式/R3 诊断卡 |
| 应用壳/全局横幅/模态 | `main.tsx` | 顶栏 pills（纯内网·零公网依赖 / 实色 / DMABUF 已禁用）、全局持久横幅、ToastStack、3 个弹窗 |
| 状态 Store | `state.ts:149`（DesktopState）、`state.ts:1305`（reducer） | 32 个 CoreEvent 全覆盖；所有数据仅内存态 |
| 可复用组件 | `components.tsx` | `TierBadge`、`TrustBadge`、`ProgressBar`、`FingerprintGrid`、`ToastStack`、`HttpCompatAlertDialog`、`SasPairingDialog`、`MismatchRevokeDialog` |
| 桌面图标 | `desktop/icons.tsx`（39 个 `case`） | React 内联 SVG |
| 共享图标 | `shared/icons.ts`（41 个 defs） | DOM 工厂，`portal/icons.ts` 复用之 |
| 桌面样式 | `desktop/styles.css`（1271 行） | 仅 Token；但含硬编码 px 值；z-index Toast 覆盖 Modal |
| 门户样式 | `portal/styles.css`（918 行） | 零框架门户 |
| 静态红线 | `tests/static_hygiene.test.mjs` | 7 项：零 `any` / 零外链 / Token-only CSS+合成层 / 零“安全” / ipc_schemas 退役+60000ms 保留 / IME+toast+relay summary / 品牌图标 test |

### 2.4 既有设计规范与目标界面
- `docs/design/01`：品牌气质、三层 Token、5 级路径色、零外链字体、Liquid Glass 三级降级、同心圆角、对比度表、图标规范（`viewBox="0 0 24 24"`、stroke 1.6、16/20/24 三档）。
- `docs/design/02`：动效哲学、合成层白名单、8 组 GridYard 专属动效配方（雷达入场、拖拽光晕、队列增删、进度 scaleX、PIN 微摇、指纹错配、路径切换、模态 Sheet）。
- `docs/design/03` 定义的**目标 6 界面**与当前 6 Tab **不一致**：
  - 目标：设备雷达、传输队列、信任配对、Web 门户、R3 诊断、设置与备份。
  - 当前：发现与信任（合并雷达+配对+中继）、传输与群发（+群发）、直连聊天（设计独立）、局域网门户、备份与偏好、设置与诊断（R3 塞在设置里）。
- `docs/design/04`（T-017 后 UI 深化 backlog）列出的已知问题，本轮已逐条回源码复核并补充了更多根因。

---

## 3. 已验证的关键事实与致命发现（Evidence Dossier）

### 3.1 最高优先级发现（体验为何“不可用”而不只是“好看不好看”）

| 编号 | 发现（已验证） | 证据（文件:行） | 用户后果 |
| :--- | :--- | :--- | :--- |
| **F1** | **桌面端根本没启用 UDP 局域网发现**：`CoreConfig.disco_bind` 硬编码 `None`，`NetNode::start` 里仅 `Some(configured)` 才绑发现 socket 并启动 `spawn_discovery` / 启动双脉冲 Hello。`CoreEvent::PeerDiscovered` 的唯一来源就是 `disco.rs` 的 UDP 监听（已 grep 全仓确认）。 | `apps/desktop-tauri/src-tauri/src/main.rs:395`；`crates/gridyard-core/src/runtime.rs:185`；`crates/gridyard-net/src/node.rs:320-361`；`crates/gridyard-net/src/disco.rs:266` | “发现与信任”页的“局域网设备列表”在真实桌面运行中**永远为空**（除非手动注入/测试）；所有“同网段自动互见”的产品承诺均未接线。 |
| **F2** | **本机不可被对方连接所需的信息既未完整显示，也无法复制**：本机 `device_id` 仅在 `PeersView` 以 `shortPeerId`（8+…+6 截断）展示；`listen_port` 被写入 state 却**从未渲染**；端口默认 `0`（随机）；全文搜索无本机完整 ID/端口/地址展示面板。而手动连接又强制要求对端 `64-hex peer_id + IP:端口`（`buildManualTarget`）。 | `views.tsx:180`；`state.ts:157-158, 486-487`；`main.rs:370-372`（`listen_port` 默认 0）、`main.rs:389-408`；`views.tsx:79-141`；grep `listenPort` 仅 state | 如果发现挂了，用户**在物理上无法**向同伴提供“我的 64 位 ID + 端口”，手动连接路径形同死路；这也是“找人漏斗”必须先补的核心业务逻辑。 |
| **F3** | **临时中继宿主按钮必败**：桌面配置 `relay_host_enabled: false`，而 `RelayHost::start` 在 `!ctx.config.relay_host_enabled` 时直接返回 `PermissionDenied`（`relay_host_not_authorized`）；UI 的 `开启宿主` 按钮却无条件展示并调用 `start_relay_host`。 | `main.rs:397`；`crates/gridyard-net/src/relay.rs:70-78`；`views.tsx:390-430` | 用户点“开启宿主”永远得到报错，且 `issue_relay_invites` 这个命令**在 UI 中完全没有入口**；T2 作为“AP 隔离兜底”在产品上不可用。 |
| **F4** | **重启即失忆**：`CoreCommand` 无任何历史/设备查询命令；`CoreEvent` 无历史回放；`Storage` 有 `peers_cache` 表但 `upsert_peer_cache` / `list_peer_cache` 仅在存储层与测试中被调用，`gridyard-core` 生产路径从未写/读（grep 已确认）；`chat_messages`/`transfer_sessions` 同理只有写入，没有读取给前端。UI 的 peers、transfers、chatMessages 全部只在 reducer 内存中。 | `crates/gridyard-core/src/dto.rs:190-214` 命令清单；`crates/gridyard-storage/src/schema.rs:74-79`；`crates/gridyard-storage/src/history.rs:360,408`；grep 显示 core 仅测试出现 `list_sessions` | 每次启动左栏空白、无常用设备、无历史会话/传输记录——与“像微信一样”的心智直接冲突；实现统一会话时间线必须先补持久数据链路。 |
| **F5** | **Linux 文件/目录选择器是空壳**：`pick_files()` 返回 `Vec::new()`，`pick_directory()` 返回 `None`；两者是 Tauri command 占位。`main.tsx` 的 `pickFilesAndQueue` / `pickReceiveDir` 在得到空结果时只弹 Toast，提示用户“直接拖入/去设置页手填绝对路径”。`DiskPublishUnsupportedFs` 恢复卡片的唯一按钮“更换本地接收目录”正是调用 `pickReceiveDir()` → 必然弹提示而非选目录。 | `apps/desktop-tauri/src-tauri/src/ipc.rs:231-243`；`main.tsx:279-330`（`pickFilesAndQueue`、`pickReceiveDir`）；`views.tsx:573-590` | 核心恢复路径（换接收目录）与“选择要发送的文件”在 Linux 上不可用；只能拖拽或手填绝对路径（且设置页文案写“手动填写说明”按钮）。 |
| **F6** | **门户生命周期与偏好未接线**：桌面启动时除 `GY_DISABLE_PORTAL=1` 外**总是启动**门户，端口取 `GY_PORTAL_PORT`（默认 8443），完全不读 `app_preferences.web_portal_enabled` / `web_portal_port`；`WebPortalAction` 没有 start/stop；`set_receive_dir` 等变化也不持久化。UI 却有“门户未运行”空态文案与运行徽章。此外接收目录由桌面默认创建并强制注入，而规格 `03` §3.4 里 `receive_dir`“无默认，首次运行由用户选择”。 | `main.rs:365-376, 389-408`；`crates/gridyard-core/src/runtime.rs:199-235`；`crates/gridyard-storage/src/prefs.rs:24-26, 130-131`；`crates/gridyard-core/src/dto.rs:57-81`；`docs/specs/03-storage-sqlite-and-backup.md:135-136` | 用户无法真正启停门户、端口设置不记；门户总是亮着却没有显式开关；与规格默认关闭状态不一致。 |
| **F7** | **门户只有“手机→桌面”上传，没有“桌面→手机”下载**；且手机端需手输 URL；桌面端没有离线二维码。 | `crates/gridyard-web-portal/src/routes.rs:68-80`（无下载路由）；`portal/index.html`；`views.tsx:1213-1330`（PortalView 无 QR）；`docs/specs/04` §1.1“仅 `浏览器 ↔ 本地桌面端` 直传”；`docs/decisions/01` D2 写“扫码 + 6 位 PIN + HTTPS 核验指纹即可收发” | 产品需求表里的“收发”与规格里的单向实现存在口径差；手机端每次要手输 `https://<ip>:<port>`，体验门槛高。 |
| **F8** | **未信任/锁定设备可在群发选择器中被勾选**：`TransfersView` 的 `peers.map` 复选框只根据“已选满 10 台”禁用，完全不看 `peer.trustState`；`selectedTargets` 只过滤地址非空。后端虽然会 fail-closed 拒绝，但 UI 让用户先做无效操作；且 `CLEAR_FINISHED_TRANSFERS` 等操作无确认、无“只移出视图不删文件”的强提示（文案有暗示但不在按钮）。 | `views.tsx:697-760`（复选框）；`state.ts:240-275` 等；`views.tsx:555-570` | 违背“未信任/锁定设备强制置灰不可勾选 + 一键去配对/解除锁定”的体验目标（`ai_slop.md` 第 2 节第 5 项）。 |
| **F9** | **Toast 层级高于 Modal**：`tokens.css` 中 `--gy-z-toast: 400` > `--gy-z-modal: 300`；`gy-toast-stack` 用 `--gy-z-toast`，`gy-modal-backdrop` 用 `--gy-z-modal`。因此任何普通 Toast 都会盖在 `HttpCompatAlertDialog` / `MismatchRevokeDialog` 之上，与 `ai_slop.md` 的“高危模态弹出时普通 Toast 不得覆盖”硬要求相反。 | `docs/design/tokens.css:156-160`；`desktop/styles.css:988-991, 1070-1074` | 使用 `alertdialog` 时若同时触发 Toast（例如命令错误），会压住安全确认区域，违反视觉与无障碍层级。 |
| **F10** | **Toast 实际 TTL 2.6s 与设计规格 4s 不一致**：`TOAST_AUTO_DISMISS_MS = 2600`，而 `docs/design/03` §1.4 明写默认 `4s`。 | `apps/web-ui/shared/toast_queue.ts:4`；`docs/design/03-screens-and-security-ux-spec.md:129` | 轻量回执一闪而过，复制完整指纹等确认难以看清；也是“契约漂移”的证据。 |
| **F11** | **`hasHttpsUrlWithPort` 提示缺口**：`T-015` 实测记录 AT-SPI 抓不到 PortalView 中 URL 文本且 HTTP 兼容弹窗未展示带端口的 HTTPS URL（`docs/handoffs/T-015-handoff.md` 第 46 行、`04-ui-polish-backlog.md`）；当前 `HttpCompatAlertDialog` 文案没有显示 `portal.urls`，无法满足“提供 HTTPS 默认地址一键返回”。 | `docs/design/04-ui-polish-backlog.md:31`；`components.tsx:235-320`（弹窗无 URL 入参）；`docs/handoffs/T-015-handoff.md:46` | 用户开启明文 HTTP 后不知道如何切回；弹窗“保持 HTTPS 默认档”没有给出具体默认 URL。 |
| **F12** | **聊天记录/传输历史在 UI 无导入导出通道**：没有 `load_history` 类命令/事件（`CoreEvent` 无 history 回填）；`CoreRuntime::start` 只发 `Started { history_available }`。因此重启后聊天/传输的历史只存在 SQLite 中，界面不可见。 | `crates/gridyard-core/src/dto.rs` 全文；`runtime.rs:239-248`；`state.ts` 无加载动作 | 无法实现“常用设备 + 历史会话”的微信式左栏；也是“统一时间线”要先解决的根因。 |
| **F13** | **本机 ID 仅显短串**：`shortPeerId` 返回 `peerId.slice(0,8)+"…"+peerId.slice(-6)`；`PeersView` 只显示这个截断版本，无复制按钮、无本机名片。 | `shared/format.ts:64-69`；`views.tsx:180` | 手动配对/给同伴分享本机身份时需要完整 64-hex + 端口，目前必须看日志或翻数据库。 |

### 3.2 当前 6 Tab 与目标界面 / 用户心智的错配（用于模块 2 诊断）
- 顶层导航以“功能模块”切分，而非以“人/设备”为中心：同一台设备在 `PeersView`（列表）、`ChatView`（会话对象栏）、`TransfersView`（群发复选）三处分别出现；文件与消息在运行时是分离的视图。
- 目标设计 `03` 的 6 界面（雷达/队列/配对/门户/R3/设置）在代码中被改写为 6 Tab（发现与信任/传输与群发/直连聊天/门户/备份与偏好/设置与诊断），导致：
  - 信任配对没有独立、完整的仪式空间（散落在 PeersView 卡片 + 弹窗）；
  - R3 诊断从独立界面降级为 Settings 底部卡片，用户难以找到；
  - 备份偏好独立成 Tab，低频配置占用顶级导航；
  - 聊天单独成 Tab，但直接依赖 `selectedPeerForChat`；若 on start 无 peers（真实场景因为 F1），聊天 Tab 永远空态。
- 顶栏常驻三枚“默认态”胶囊（`纯内网 · 零公网依赖`、材质、`DMABUF 已禁用`），占用视觉并引入 `·` 拼词；`TrustBadge` 对“已信任”也用 success 色，违反“正常态不挂彩色 badge，只留给异常”的原则。
- 文案：`views.tsx` 中出现大量工程黑话/内部字段（详见 3.3）。

### 3.3 文案/视觉卫生扫描（可复现证据）
在 `apps/web-ui/desktop`、`portal`、`shared` 中发现（仅用户可见处，不含注释）：
- `DEC-` 出现于 5 个文件；`fail-closed` 7 个；`CoreCommand` 4 个；`u64` 3 个；`R3` 6 个；`observedFacts` 4 个；`pairing_id` 2 个；`ticket_id` 3 个；`mac_hex` 2 个；`expires_at_ms` 7 个；`StoreCorruptOrUnreadable` 5 个；`MismatchLocked` 7 个；` · ` 7 个文件；`::` 5 个。
- 具体坐标（示例）：
  - `views.tsx:123-135` 中继票据校验错误：`pairing_id 须为 32 位小写 hex`、`expires_at_ms 须为十进制 u64 字符串`、`mac_hex 须为 64 位小写 hex`；`views.tsx:433-455` 的 placeholder 直接是 `pairing_id (32 hex)` / `expires_at_ms (u64 字符串)` 等；
  - `views.tsx:163` 副标题“四态 fail-closed 信任管理”；`views.tsx:393` “中继路径下在线聊天强制禁用（DEC-016）”；`views.tsx:1037` “按 DEC-016 路径策略…”；`views.tsx:1678` “R3 诊断（严格分离已观测事实与未知项…）”；`views.tsx:1825` 整段 `CoreCommand::SetCompatPublishMode` / `gridyard-net` / `publish_compat_journaled` 源码说明；`views.tsx:1831-1900` R3 卡片直接展示 `claimedRootCause: null · guessesAllowed: false · redacted: true`、`observedFacts`、`retentionStatus` 等字段名；
  - `main.tsx:445` 顶栏 `纯内网 · 零公网依赖`；`main.tsx:529` `信任库损坏或不可读（StoreCorruptOrUnreadable），已 fail-closed 停用…`；`main.tsx:502` 明文模式横幅含 `·`；
  - `components.tsx:180` `{isDiff ? " [≠]" : ""}` 破坏 4×4 等宽指纹栅格列对齐（`04-ui-polish-backlog.md` 已立案；需注意不能用加载新依赖或截断 64-hex 的方式解决）；
  - 桌面样式 9 处 `style={{...}}` 内联（`views.tsx` 325, 337, 422, 1056, 1364, 1405, 1407, 1421, 1785），其中多处硬编码 `160px/110px/140px/200px`，绕过 Token 与 4/8 栅格。
- 组件/视觉层面：
  - 卡片套娃：SettingsView 在 `gy-card` 内再套 `gy-card-muted`（`views.tsx:1811, 1887`）；整个应用每个视图都是“全宽卡片堆叠”，缺少主次焦点（`04-ui-polish-backlog.md` 已列）；
  - 多样视觉主按钮并存（如 TransfersView 同时有“清除已完成视图记录”+“拖入文件…”+“群发”+每行操作），单选主 CTA 原则未落地；
  - 空状态使用普通线性图标（`Icon name="radar"` 24px）而非品牌几何插图，且多个空态文案仍是工程解释；
  - `FingerprintGrid` 的工具提示/标题仍写“DER SHA-256 指纹（前 16 与后 16 位高亮，零截断）”等实现向描述。

### 3.4 图标双源事实（为模块 5 准备）
- `shared/icons.ts`：41 个图标 defs（DOM 工厂 `createIcon`），含品牌路径；`portal/icons.ts` 复用 shared。`desktop/icons.tsx`：39 个 `case`（React 组件），手写 JSX 几何。
- 名称交集 35；desktop 独有：`chat`、`backup`、`menu`、`chevron-down`；shared 独有：`layers`、`motion`、`monitor`、`phone`、`tier-routed`、`laptop`。同一概念（品牌、shield、tier 等）存在两份独立几何实现，已发生漂移风险。
- `static_hygiene.test.mjs` 当前强制：官方品牌 mono SVG 的 2 条 `<path d>` 必须同时出现在 `shared/icons.ts` 与 `desktop/icons.tsx`；desktop/portal 内联 favicon 不得用 `currentColor`，必须含 `%23FAFAFA` 与 `%2318181B`。重构图标数据源时仍需保留这些安全/品牌断言。

### 3.5 现有自动化门禁盘点（可扩展点）
- `static_hygiene.test.mjs` 已覆盖：零 `any`、零外链 URL、Token-only CSS（禁 `--gy-raw-*` /裸 hex/rgb/hsl）、`[hidden]{display:none}`、禁 `@starting-style opacity:0`、过渡属性白名单、零“安全”、`ipc_schemas.ts` 退役、dist 中保留 `--gy-dur-countdown: 60000ms`、IME 4 层守卫（portal 与 desktop state）、toast 队列语义、relay summary 触控高度、reduced-motion 规则、品牌路径一致性。
- 现有盲区（决策文档应纳入升级）：用户文案源码泄漏、` · ` 拼词、JSX 内联 style、裸 px 尺寸、图标双源漂移、Toast/Modal 层级、未信任设备可勾选、无障碍/焦点回归、空态插画规范、门户页文案同步。
- 其他测试：`components.test.mjs` 12 项（含 reducer、IME、PIN 锁定、Toast 上限、Mismatch 不可直通）；`contract_parity.test.mjs` 14 项（Zod v4 ↔ serde 夹具、DEC-023 扩展、门户 wire、格式助手）；`node scripts/typecheck.mjs`；`node scripts/build.mjs --check-portal`（dist/portal 与 `crates/gridyard-web-portal/src/{index.html,panel.js}` 必须逐字节一致）。
- Rust 测试基线（来自交接，不本轮重跑）：根核心 `571/571`；桌面打包 `.deb` 通过；`P0-SETUP` 6 基线须不变。

### 3.6 其他后端/产品缺口（建议在模块 3 中成列）
1. **发现无法“刷新”**：`NetCommand` 无 rescan；`disco.rs` 只在启动时发 2 个脉冲；没有手动“重新扫描”命令（设计 03 空态要求“重新探测/刷新”，现实中做不到）。
2. **无轻量在线探测**：`Probe` 是重诊断（产出 R3 报告，走连接预算），不是“这台已信任设备现在在不在”的低成本存在性检查；`peer_connection_changed` 只反映已建链状态。
3. **`peers_cache` 空转**：表有 `peer_id, display_name, last_seen_ms, last_tier`，无备注/别名/最近地址/端口；核心未读写。
4. **聊天/传输历史无回填**：`chat_messages`、`transfer_sessions`、`transfer_items` 有读 API（`HistoryHandle`），但无 `CoreCommand`/`CoreEvent` 暴露。
5. **偏好未接线**：存储有 12 个封闭键（`receive_dir`、`compat_publish_mode`、`material_mode`、`appearance`、`motion`、`notification_privacy`、`device_name`、`web_portal_enabled`、`web_portal_port` 等），但 `CoreCommand` 没有 get/set preference；UI 的主题/动效/材质仅内存态，重启丢失；`web_portal_enabled/port` 完全没被读取。
6. **`auto_accept` 固定为 false**：`CoreConfig.auto_accept_incoming` 仅测试可开；没有“可信设备自动接收”命令（若产品要更顺手，需要决策是否增加显式 opt-in，但必须保留接收者知情权底线）。
7. **`open folder` 缺失**：设计 03 §3.3 要求“打开所在目录”；`CoreCommand` 无此命令，Tauri 也没有 opener 插件。
8. **门户下载方向缺失**（见 F7）：若要做“桌面→手机”需新增下载路由/流式响应、权限/令牌校验、可能的范围令牌与会话语义，工作量 L，且需 DEC 登记。
9. **群发选择器上限**：`MAX_FANOUT_RECIPIENTS=10`（12 选 10 的模型）；后端 `broadcast_files` 是否也强制 10 台上限？需核对 `fanout.rs`（`plan_fanout`）；UI 提示“共 N 台超出折叠”。
10. **通知/系统托盘**：`tray.rs` 存在，但所有状态（未读、待确认传输）仅应用内 badge；未做系统通知/角标；设计 03 §1.4 有系统通知隐私要求。当前是否需要（一期）可作为产品范围问题。
11. **新命令/事件必带契约成本**：任何 `CoreCommand`/`CoreEvent` 增量需同步 `struct/fixture`（`crates/gridyard-core/tests/fixtures/core_dtos.v1.json` 及 v1.2 扩展夹具）、`apps/web-ui/shared/schemas.ts` Zod、`contract_parity.test.mjs`、`state.ts` reducer、可能的 `error_catalog`；`DEC-023` 已开过“增量扩展、保持旧夹具兼容”的先例，但**仍必须先走 DEC 登记**、并保持既有字段语义不变。

---

## 4. 六大模块的预分析结论草案（供定稿直接收敛，可改写但须保持拍板明确）

> 用户要求的最终文档必须完整覆盖 6 个模块，最后留「需产品负责人最终拍板的 3~5 个关键分歧点」。以下是基于源码的推荐结论；下一位会话可以直接采用/润色扩写。

### 4.1 模块 1：现状根因诊断（五维，逐条带证据）

**总判断**：当前不是“CSS 不够美”，而是**信息架构以功能模块为中心、缺少“人/设备”这一等公民**；且**三条关键业务链路（发现、本机身份暴露、偏好/历史持久化）在桌面端未接线或为占位**，导致产品在真实使用中无法完成最基本的“找到人→配对上→发东西”闭环。

| 维度 | 致命问题 | 证据 |
| :--- | :--- | :--- |
| 信息架构（IA） | 6 个平铺 Tab 把“对象”（设备/门户）与“功能”（聊天/备份/诊断）并列，设备在 3 个视图中重复出现，聊天与传输被拆成互不相干的视图；低频的“备份偏好”占据一级导航，而“找到设备”这一最高频动作没有主入口。 | `main.tsx:57`；`views.tsx` 6 视图；`docs/design/03` 目标 6 界面与当前 Tab 不一致（§2.4） |
| 心智模型 | 产品把“无账号局域网 P2P”映射成“信任状态机 + 连通层级 + 协议票据”，而不是“设备/联系人 + 会话”；首屏即展示 `IPv4/IPv6`、`64 位 hex`、`Tier` 徽章与 4 态信任术语。 | `views.tsx:163, 180, 220-360, 393, 1037, 1678, 1825`；`components.tsx` 的 Tier/Trust 徽章 |
| 操作路径 | “找人”不可完成：发现未启用（F1）、本机 ID 截断且端口不显示（F2/F13）、配对必须先有目标地址（`start_pairing` 需要 `DtoTarget`）；“换接收目录”在 Linux 是死路（F5）；中继宿主必败（F3）；重启无历史（F4）；门户无启停（F6）；无重新扫描（§3.6-1）。 | `main.rs:395,397`；`ipc.rs:231-243`；`views.tsx:79-141`；`dto.rs:86-214` |
| 视觉/文案卫生 | 工程术语与协议字段大面积直露（§3.3），顶栏默认态胶囊/彩色“已信任”徽章滥用，卡片套娃与全宽堆叠缺少主次焦点，`[≠]` 撑破指纹栅格，Toast 层级高于 Modal（F9），Toast TTL 与规范不符（F10）。 | 见 §3.3 与 F9/F10；`components.tsx:180`；`tokens.css:156-160`；`toast_queue.ts:4` |
| 异常状态 | 全局持久错误横幅直接打印错误码；大量失败仅有 Toast；`MismatchLocked` 恢复要回到设备页；`DiskPublishUnsupportedFs` 恢复按钮无效（F5）；无 IPC 重连/后端未启动的完整态；无离线/重连的诚实状态；`pairing_failed`/`NoReachablePath` 仅弹窗式提示。 | `main.tsx` 横幅；`views.tsx` 各处；`shared/toast_queue.ts`；见 §4.4 |

**可直接引用的关键量化证据**：见 §3.3 词频扫描表；`views.tsx` 1939 行单文件、9 处 inline style；`shared/icons.ts` 41 defs vs `desktop/icons.tsx` 39 case / 35 名称重叠但两份路径。

### 4.2 模块 2：产品心智与 IA 终极决策

#### 推荐方案（明确拍板）：**4 个顶层入口 + 以设备/会话为中心的主从布局**
| 顶层入口 | 内容 | 取代/迁移 |
| :--- | :--- | :--- |
| **会话**（默认首页） | 左侧上方「常用设备 / 已信任」常驻（持久化：备注名、上次可达地址、在线/离线、未读/待接收计数）；下方可折叠「附近设备」（自动发现 + 手动添加）。选中设备后进入**统一时间线**：聊天消息气泡 + 文件传输卡片（发送/接收、进度、续传、保存回执）按时间混排；顶部显示设备名、信任态（仅异常时彩色徽章）、人类可读路径标签、诊断入口；未信任设备就地展示「发起配对」；拖入文件即发给当前设备。 | 合并「发现与信任」「直连聊天」「传输与群发」中的单对单部分 |
| **传输** | 1 拖 N 群发主画布（拖文件 → 勾选最多 10 台**已信任**设备，未信任/锁定设备置灰并给“先配对/解除锁定”入口）+ 全局队列（进行中/已完成/异常三档），每行明确“仅移出视图不删磁盘文件”与“已保存项不回滚”。 | 保留「传输与群发」但去设备管理化、去全宽卡片化 |
| **手机门户** | 大字 PIN + 局域网 HTTPS URL + **离线 SVG 二维码** + 完整 64-hex 指纹（分级核验展示）+ 会话计数/倒计时；显式启停开关；“明文 HTTP 兼容模式”收进折叠高级区（保留红字风险弹窗与 10 分钟倒计时）。 | 保留「局域网门户」，补齐启停、二维码、URL 提示 |
| **设置** | 「外观与行为」（材质/主题/动效，持久化到偏好键、重启保留）/「文件与目录」（接收目录，带可用选择按钮）/「连接诊断」（R3，按设备上下文进入也有入口，严格事实/未知双栏）/「高级与关于」（兼容发布模式、中继宿主、版本、备份与零密钥导出）。 | 合并「备份与偏好」+「设置与诊断」并收敛低频项 |

- **为什么不是保留 6 Tab 只改名**：仍然把“人”拆到三个页面，`聊天` 与 `传输` 永远无法形成同一条对话流；群发与单人会话的割裂也无法解决。
- **为什么不是 5 Tab（保留独立聊天）**：独立聊天意味着聊天无法承载传输卡片；微信/QQ 的核心心智是“和某人的对话里可以发文件/发消息”，不是“两个功能页”。
- **信任配对不单独占顶级入口**：作为设备卡上的一等流程（`发起配对 → 6 位 SAS/64-hex 指纹核对模态 → 确认/报告不匹配`），符合“例外才打扰”的原则。
- **R3 诊断**：默认从设备卡/设置进入；保留严格事实/未知双栏，不把 `R3`、`observedFacts` 等术语暴露给用户。
- **详情/检查器**：可选右侧 320px 检查器（窄窗自动变 Sheet），放设备身份指纹、最近路径事实（人类文案）、传输详情；遵循 03 §1.1 的三栏建议。

#### 找人漏斗（解决“无账号 + 大局域网 + 64-hex ID”）
按优先级 4 级，**推荐全部实现**（均不触碰公网）：
1. **同网段发现**：修复桌面配置 `disco_bind`，启动时发送有界双脉冲 `Hello`；空状态与列表头部提供「重新扫描附近设备」按钮（新增有界 `rescan` 命令，只向 LAN 受限广播/链路本地组播发送固定次数，遵守 `MAX_DISCO_PULSES` 与 `is_allowed_disco_target`）。**发现结果仅作未认证候选**（`PeerDiscovered` 不改变信任态）。
2. **已信任常用设备直连**：把 `peers_cache` 真正写入/读取（含上次地址、端口、备注），左栏常驻；启动时（及用户手动刷新时）仅向**已信任设备**的已知地址做有界单播探测（复用存在性检查或轻量 Probe；预算 ≤32 pkt/s、单次 ≤3s），显示真实在线/最近可见时间，不虚报在线。
3. **跨网段/AP 隔离 → 连接名片**：新增应用层「连接名片」编码（`gy1-` 前缀 + 版本 + `peer_id`(64hex) + 地址列表 + 端口 + 可选昵称 + 校验和），支持一键复制、粘贴自动识别、**离线 SVG 二维码**（桌面展示；手机扫码直达门户 URL 是另一张二维码）。名片是**未认证提示**，连接后仍需 `SAS`/`64-hex` 指纹配对确认后才进入 `Trusted`；名片不替代任何信任校验。若 L3 也不可达 → 走 T2 中继（修复 `relay_host_enabled` 与 `issue_relay_invites` 接线），否则实话说“当前无可达路径”并引导 R3 诊断。
4. **高级手动连接**：保留完整手动表单但收进默认折叠「高级连接」；支持粘贴整张名片/链接自动填充；完整 64-hex ID 始终可显示/复制（不能只在日志里）。

#### 本机身份可见性（必须前置）
- 「我的设备」卡（可在会话页顶部/设置页）：昵称（可改）+ 本机完整 64-hex 设备 ID（复制）+ 监听端口 + 局域网地址列表 + 「复制连接名片」/「显示二维码」。
- 坚决不显示“安全”二字，不使用“扫码即安全”类文案；二维码只承载连接提示。

### 4.3 模块 3：UI 反推的业务逻辑与后端功能补齐清单

按用户要求每项写清 4 部分（用户痛点 / 设计 / 安全核查 / 模块与复杂度 S/M/L）。以下 12 项可直接落文：

| # | 用户痛点场景 | 新增/改造业务功能设计 | 安全底线核查 | 涉及模块 & 复杂度 |
| :--- | :--- | :--- | :--- | :--- |
| B1 | 同网段找不到人、无法手动刷新（F1/§3.6-1） | 桌面 `disco_bind` 启用；启动双脉冲；新增有界 `rescan_peers` 命令（固定发包次数、仅 LAN/广播/链路本地、带速率上限）；启动后若已信任设备无发现再用缓存地址。 | 仅 LAN/loopback/广播/链路本地；UDP Hello 只是未认证候选，不改信任库；不引入 DNS/公网；包速率沿用既有 32 pkt/s 留域。 | `gridyard-core` 新命令（走 DEC）、`gridyard-net` 可复用 `spawn_discovery` / `send_ping`；Tauri/call + UI；**M** |
| B2 | 手动要输入 64-hex ID + IP + 端口，反人类（F2/F13） | 应用层「连接名片」编解码（`gy1-…` 文本 + 离线 SVG 二维码），含 `peer_id`/地址/端口/可选昵称 + 校验和；粘贴解析（`paste`/输入框自动识别）；「我的名片」面板可复制/展示。 | 纯应用层序列化，不改线协议；名片内容按不可信输入用 Zod+后端校验（ID 必须 64hex、IP 字面量、端口范围、路径仅本地）；名片不能建立信任；仍必须 SAS/指纹配对（`TrustRequired` fail-closed）。 | `apps/web-ui/shared` 编解码+单测（S）；`views.tsx` 展示；**S–M** |
| B3 | 重启后设备全丢、没有“常用设备”记忆（F4） | `peers_cache` 写入（`upsert_peer_cache` 在 `PeerDiscovered`/`TrustChanged`/`PairingCompleted`/连接层级变化时）；新增读接口（通过 CoreCommand `list_known_peers` 或 `started` 后回填事件）；增加 `alias` 备注（需扩展表/迁移）与 `last_addrs/last_port`（或复用现有字段扩展）；左栏持久展示。 | `peers_cache` 是展示缓存，不是信任依据（`model.rs:507` 注释）；必须保持 `trust_pins.json` 独立裁决；持久化内容不含密钥/PIN；新列/迁移须按 `DEC` 与 `03` 规格登记。 | `gridyard-storage`（迁移+M）、`gridyard-core`（调用+A新命令）、`apps/web-ui`；**M–L** |
| B4 | 聊天/传输历史重启不可见，无法形成“对话流”（F4/F12） | 新增只读历史查询命令（如 `load_peer_history { peer_id, before?, limit? }`）与回填事件（或 request/response 型快照），从 `transfer_sessions/transfer_items/chat_messages` 读取脱敏数据；`started` 后可先拉最近会话摘要。 | 只读、脱敏（相对路径/最终名，不含绝对路径/密钥）；仍有界分页，防大结果集；历史读取失败要 fail-closed 降级（只读历史不可用，不影响收发）。 | `storage` 已有 `list_sessions/list_chat_messages`；`gridyard-core` 新 DTO；`web-ui` state/reducer；**M–L**（须 DEC + 夹具）。 |
| B5 | 聊天与文件传输分离，不能在同一会话里发文件（IA 核心） | 前端「统一会话时间线」数据结构：同一 peer 下 `chat` 与 `transfer` 事件按时间排序合并；拖入文件/点附件默认发往当前会话对象；传输卡片内联确认/续传/进度；全局队列仅做总览。 | 仍由既有 `send_files`/`send_chat` 命令执行；中继态聊天由后端 `ChatRelayForbidden` 与前端禁用双保险；不伪造“已读”；传输终态仍以 `TransferDoneAck` 为准。 | `apps/web-ui`（state/views 重构，**M**）；依赖 B4 的历史回填 |
| B6 | Linux 文件/目录选择器空壳（F5） | 方案：零新依赖实现 `pick_files/pick_directory` —— ① 已有原生拖拽路径（保持）；② 手动输入路径（保留并改进）；③ Linux 优先探测 `zenity`/`kdialog`（`std::process::Command`，参数安全、只读路径、用户取消返回空），macOS/Windows 用系统原生对话框或后续 `rfd`；新增 `open_receive_dir`（只打开目录，不执行文件）。 | 不引新依赖（避免许可/离线缓存）；路径由后端 `isSafeAbsolutePath` + `validate_receive_dir` 双重校验；不执行收到的文件；进程调用仅传递固定参数、不经 shell；找不到对话框时诚实引导拖拽/手输（不假装已选择）。 | `apps/desktop-tauri` Rust（`std::process`）+ IPC；`apps/web-ui` 调用；**M**（若要跨平台统一引 `rfd`/dialog plugin 需登记并缓存，**L**） |
| B7 | 门户无法启停、端口偏好不落库、启动即暴露（F6） | 新增 `web_portal` 动作 `start` / `stop`（或独立命令），由 `CoreRuntime` 启停 `Portal` 实例；读取/写入 `app_preferences.web_portal_enabled` 与 `web_portal_port`、`receive_dir` 等；`portal_snapshot` 正确反映；上次端口/开关重启生效。 | 启停只改变监听生命周期，不放松 Host/Origin/Sec-Fetch-Site/令牌/PIN 规则；关闭时清空 `.part` ≤500ms；默认按规格关闭，显式开启且展示状态；HTTP 兼容模式逻辑不变。 | `gridyard-core` `WebPortalAction` 增量/新命令、`gridyard-storage` 偏好读写、Tauri/IPC、UI；**M–L**（涉及 DEC + DTO 夹具） |
| B8 | 群发/列表可勾选未信任/锁定设备（F8） | 前端强制：`Untrusted/Pending/Revoked/MismatchLocked/StoreCorruptOrUnreadable` 一律不可勾选/不可发送，行尾给“发起配对 / 解除锁定 / 修复信任库”直达；未信任设备在会话页也先展示配对 CTA；所有发送按钮按信任态禁用并说明原因。 | 与后端 `TrustedMatch` 闸门一致（双保险）；不改变 fail-closed；不提供任何“跳过校验”选项；置灰必须有可读原因（不仅靠颜色）。 | `apps/web-ui`（`views.tsx`/state/选择器）；**S**（纯前端；后端已拦截） |
| B9 | T2 中继宿主不可用、邀请流无入口（F3） | 修正桌面启动配置或新增显式开关（仅用户显式开启时 `relay_host_enabled` 生效）；UI 提供「开启临时中继宿主」+ 停止 + 过期时间；接入 `issue_relay_invites` 与 `relay_invited` 的邀请展示；中继态在聊天区保留禁聊说明与草稿；文件传输允许但说明限速/零落盘。 | 必须仍是显式授权（不能默认开启）；`relay.rs` 的配额/TTL/容量限制不变；`DEC-016` 端点侧拒聊不变；邀请凭据不得落日志/截图泄漏（脱敏）。 | `apps/desktop-tauri` 配置、`gridyard-core` 已有命令、UI 新表单；**M** |
| B10 | 手机门户需要手输长 URL，桌面无二维码（F7） | 纯 TS 离线 QR 编码器（`shared/qr.ts`，遵循已有零依赖约束），生成 SVG；门户页显示 `https://<LAN-IP>:<port>`（带端口）的二维码；桌面 PortalView 显示大号二维码 + PIN + 指纹；连接名片二维码复用同一编码器。 | 零外链/零网络请求（QR 只生成静态 SVG）；二维码内容仅本地 URL（HTTPS 优先；HTTP 兼容模式必须保持红字警示、不得用二维码“美化成正常模式”）；不引入 npm 依赖（避免许可/离线缓存问题）。 | `apps/web-ui/shared` + `portal`/`desktop` UI + 单测；**M**（QR 编码算法复杂度中等） |
| B11 | 主题/动效/接收目录/端口重启丢失 | 新增 `get_preferences`/`set_preference`（或专用命令）读写既有封闭键集；UI 启动读取；仅使用 `PreferenceKey` 白名单；保留“不合法的偏好回退默认值”容错。 | 封闭键集不可扩充随意键；不含密钥；`receive_dir` 走现有校验；存储隔离不变。 | `gridyard-core` 新命令、`storage::prefs`、UI；**S–M** |
| B12 | 状态不完整：无“在线/离线”、无待处理提醒、无历史加载态 | 让 `peer_connection_changed`/存在性探测驱动设备在线圆点与“最近可见”；在启动时先渲染 skeleton/历史加载态；未读/待接收角标由事件计数（不夸大为安全警告）；全局 IPC 断开/预览模式用完整横幅+重试。 | 在线状态只反映观测事实，不猜测原因；不得把未知路径显示成直连；不虚构“已读”；不把 badge 用作唯一安全错误载体。 | `apps/web-ui` state/组件；**S–M** |

> 若产品负责人同意，可将门户「桌面→手机下载」列为独立后续项（需路由、令牌/权限、流式/大小上限、审计与 DEC 登记），**不要**在本轮改造中偷偷加入。

### 4.4 模块 4：异常流优先（Failure-First）与核心状态矩阵

#### 4.4.1 至少 8 个高频失败/边界场景（含目标文案与一步恢复动作）

| 场景 | 触发现象 / 规范码 | 用户现在会看到（源码事实） | 目标用户文案（人话、诚实） | 一步恢复动作 |
| :--- | :--- | :--- | :--- | :--- |
| 1. 无线 AP 隔离 / 广播被抑制 / 对方未启动 | 发现列表为空；探测 `NoReachablePath`（`Probe` 产出 R3 事实） | “当前网段暂未发现其他 GridYard 设备”；提示“无线 AP 可能抑制广播发现”但实际没启用发现（F1）；手动表单仍要求 64hex | “暂时没找到其他设备。可能在同一个网络里没有其他人打开 GridYard，或者当前 Wi-Fi 禁止设备互相发现。” | `重新扫描附近设备` + `改用连接名片/粘贴` + `高级：手动地址`（不猜原因，可展开“连接排查”看事实） |
| 2. 指纹错配锁定 | `trust_mismatch_detected`（`pinned_fingerprint` / `received_fingerprint` / `persist_failed`）；`TrustMismatch` / `MismatchLocked` / `TrustMismatchPersistFailed` | 横幅显示错误码；弹窗可对比双指纹但按钮/文案含 `MismatchLocked`；需回到设备页触发吊销 | 标题：“这台设备的身份和上次记录不一致，已暂停互传”。正文：“为防冒充，已锁定并停止与它的全部连接与自动重连。”按钮：`对比差异` / `解除锁定并吊销`（二次确认，即使写“确认后将要求重新配对”，绝不提供直接信任） | 弹出双指纹对比 → 带外核实 → `解除锁定并吊销`（转 Revoked）→ 重新 `发起配对`；持久化失败时提示“锁定状态写入失败，请先修复存储”，不继续该设备互传 |
| 3. 配对连续失败冷却 | `PairingCooldownLocked`（连续 3 次失败，冷却 60s） | `pairing_failed` 仅 Toast；文案含业务码 | “刚才核对不一致的次数太多了，配对已暂停 60 秒。请先确认双方屏幕内容一致再重试。” | 显示倒计时 + 到期后 `重新发起配对`；禁止绕过 |
| 4. 中继路径聊天被拒 | 路径 `Tier2/Tier3`；`ChatRelayForbidden`（旧别名 `ChatRelayDisallowed` 仅兼容） | 聊天区横幅显示 `tierMeta.disabledReason`（含“按开发期安全策略”）；输入框 disabled，草稿保留 | “当前通过临时中继连接。为保证路径透明，聊天只在直连时可用；文件传输仍可继续。” | 输入框禁用但草稿保留；提供 `查看连接路径` / `切回直连后重试`；若后端返回 `ChatRelayForbidden`，标“未发送（当前路径不支持聊天）”，不伪报成功 |
| 5. GB 级目录传输中断/续传失败 | `Interrupted`；`ManifestMismatch`/`SourceChanged`/`CorruptedMeta`/`DigestMismatch` | 列表有“继续传输”；重启后列表消失（F4）；错误码经 `formatErrorCopy` 有一定人话但副标仍是字段名 | 中断：“连接中断了。已经完成的文件会保留；未完成的临时文件会在你取消或重试时处理。”续传源变更：“源文件在中断后发生了变化，为了不拼坏文件，需要从头重新发送（已保存的文件不受影响）。” | `继续传输`（同会话）或 `从头重新发送`；`取消未完成项`；完成后仅 `对方已完整保存`（四级确认）才显示成功 |
| 6. 目标文件系统不支持原子安全发布 | `DiskPublishUnsupportedFs` | 卡片有“更换本地接收目录”按钮，但 Linux 下 `pick_directory` 返回 None（F5），只能弹 Toast 指路设置页手填 | “这个文件夹所在的磁盘不支持安全的防覆盖保存方式，为了不覆盖原有文件，本次已停止保存。” | `更换本地接收目录`（必须真正可用：目录选择器或明确手输入口）与 `取消未完成项`；绝不提供强行覆盖 |
| 7. 信任库损坏/不可读 | `trust_store_state=corrupt_or_unreadable`；`StoreCorruptOrUnreadable`/`TrustPinsCorrupted` | 横幅直接展示 `StoreCorruptOrUnreadable` + `fail-closed`；按钮 `备份并修复` | “本地信任记录损坏或读不出来。为防止错误信任，自动连接与互传已暂停；历史记录仍可查看。” | `备份并修复`（`repair_trust_store`）→ 恢复后重新配对；所有发送/配对入口禁用并说明原因 |
| 8. 后端未启动 / IPC 失败 / 浏览器预览 | 无规范码；`TAURI_IPC_UNAVAILABLE` / `PREVIEW_MODE_READ_ONLY`；bootstrap 订阅失败仅 Toast | 只读预览横幅存在，但连接失败仅 1 条自动消失的 Toast；无重试按钮；各操作会再次弹 Toast | “桌面本地服务没有响应。当前只能查看预览，无法收发文件或进行配对。” | 顶部持久横幅 + `重试连接本地服务`；重新调用 `getHostEnv`/`portal_snapshot` 并恢复事件订阅；预览模式明确只读不可伪造数据 |
| 9. 门户 PIN 错 5 次锁 60 秒 | `PinLocked60s` / `PinInvalidOrWrong` | 桌面门户页有锁卡与倒计时；手机端有锁横幅与 `lockedUntil` 本地镜像（文本含“会话令牌已作废轮换”） | “PIN 连续输错 5 次，已锁定 60 秒。倒计时结束后，在电脑上查看新的 6 位 PIN 再试。” | 等待 + 桌面端 `一键换 PIN`；刷新页面不绕过（后端锁态为准） |
| 10. 明文 HTTP 兼容模式开启中 | `compat_enabled`，10 分钟自动关闭 | 桌面红/琥珀横幅 + 弹窗；门户红字警示；但弹窗不显示带端口 HTTPS URL（F11） | “当前是明文 HTTP 临时模式，没有加密。10 分钟后会自动关闭。” | `立即关闭并切回 HTTPS` + 展示/复制 `https://<ip>:<port>`；不得弱化红字/风险条目 |
| 11. 接收目录缺失/不可写 | `SetReceiveDir` 校验错误 / `PermissionDenied` / `IoError` | 仅经 `formatErrorCopy` Toast；缺少显式设置引导 | “无法写入这个接收文件夹（不存在、无权限或不可用）。请换一个本地文件夹。” | `选择接收目录`（修复 F5）或 `打开设置`；传输请求被拒时保留待接收列表可重选目录 |
| 12. 门户证书指纹不一致 | `CertificateFingerprintMismatch` | 门户页已有 mismatch 横幅并禁用 PIN/上传 | “证书指纹和电脑上显示的不一致。连接可能被冒充，已停止输入 PIN 与上传。” | 直接关闭页面并回桌面端核对；不提供“继续” |

> 文案统一规则：**不出现**内部枚举/协议术语（`DEC-`、`CoreCommand`、`fail-closed`、`observedFacts`、`R3`、`u64`、`MismatchLocked`、`pairing_id`、`ticket_id`、`mac_hex`、`expires_at_ms`，以及 `StoreCorruptOrUnreadable` 等）；不写“安全”二字；不把“推测的原因”写成事实（R3 仅列观测事实 + 未知项 + 引导）；涉及“未知/无法判断”必须明说。

#### 4.4.2 核心操作 × 状态矩阵（可直接作为定稿表格模板）

状态列：`Idle（常态）` / `Loading·Pending` / `Empty` / `Success` / `Error` / `Disabled` / `Offline`
行（至少覆盖）：设备发现、手动/名片连接、SAS/指纹配对、单人发送与接收、多设备群发、直连聊天、手机门户、连接诊断。

| 操作 | Idle | Loading/Pending | Empty | Success | Error | Disabled | Offline |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 设备发现 | 显示「附近设备」与刷新按钮；仅已信任区常驻 | 刷新中禁点+有界动画（≤3s 窗口，不无限转圈） | 人话空态 + `重新扫描` + `用名片连接` + `高级手动` | 新设备出现在「附近」；未认证提示清晰 | 扫描失败/被系统拦截：展示可读原因与 `看连接排查` | 本地服务未连接时整体禁用 | 后端未启动横幅 + 重试；不伪造列表 |
| 手动/名片连接 | 折叠高级表单；主入口「用名片连接」 | 解析/校验中，按钮 pending | 无名片时提示如何获取 | 解析成功→目标卡片→`探测/发起配对` | 格式错误：就地中文字段级错误（不暴露字段名） | 信任库损坏/离线时禁用配对 | 顶部连接失败提示 + 重试 |
| SAS/指纹配对 | 未信任设备显示 `发起配对` | 等待对端确认：显示 6 位码 + 倒计时/取消 | 无进行中配对时隐藏 | 核对一致→确认信任→`已信任` 徽章 | 不匹配→锁定流程；冷却→倒计时可读 | 已在配对中/冷却/信任库损坏时禁用其他入口 | 后端断连→保留提示、不伪造成功 |
| 单人发送与接收 | 拖入或选择文件→待发清单 | 传输中：进度/字节/当前阶段（受理→传输→校验→保存） | 无传输时引导拖拽/选择 | `对方已完整保存` 仅在四级确认后 | 可读失败原因 + 重试/从头重发；部分失败保留已完成 | 未信任/中继禁聊（仅聊天）/无接收目录时按钮禁用并说明 | 断网→`Interrupted` 可续传；重启后由历史回填 |
| 多设备群发 | 1 拖 N 主画布 | 选择与发送 pending；各目标独立状态 | 无已信任设备时提示先去配对 | 逐台独立终态；隐私隔离（不泄露其他目标） | 单台失败不影响其他；可逐个重试 | 未信任/锁定设备不可勾选 + 去配对；已达 10 台上限提示 | 离线设备自动跳过/置灰并说明 |
| 直连聊天 | 选中设备即可输入 | 发送中（气泡 pending） | 无消息时显示空态与快捷“发个文件” | `已发送`/`已送达`（仅协议可证，不虚报已读） | 中继拒聊/发送失败保留草稿与气泡失败态 | 非直连/未信任时输入禁用 + 原因 + 草稿保留 | 断连显示离线，草稿保留不丢 |
| 手机门户 | 显式开关（默认关闭）与状态徽章 | 启动/切换端口/生成证书 pending | 未开启时显示说明 + `以 HTTPS 开启` | 显示 URL、二维码、PIN、64-hex 指纹（分级） | 端口冲突/证书错误可读提示 + 换端口 | 信任库/接收目录异常时禁止启动上传路径；兼容模式须弹窗 | 与后端失联显示重试，不显示旧 PIN 为有效 |
| 连接诊断 | 从设备卡/设置发起 `探测` | 有界探测中（≤3s、≤32 pkt/s） | 未诊断时说明“仅探测你选的设备” | 事实/未知双栏 + 可执行下一步（不猜根因） | 探测失败仍诚实汇报已观测项 | 目标未选/无效时禁用 | 后端离线不可用，提示重试 |

### 4.5 模块 5：视觉去 Slop 治理与 Agent 工程化防线

#### A. 单一图标数据源（明确拍板）
- **唯一数据源**：新增 `apps/web-ui/shared/icons_data.ts`（纯数据，无 DOM/React）：每个图标 `{ viewBox: 24|256, primitives: [{type:'path', d, fill?} | {type:'circle', ...} | {type:'rect',...}], strokeWidth? }`。
- `shared/icons.ts` 只保留 `createIcon()`（DOM 工厂）并从 `icons_data.ts` 取数；`desktop/icons.tsx` 只保留 React 包装并遍历同一数据；`portal/icons.ts` 继续 re-export。
- 统一集合并集（当前 41+39，去重约 45），`brand` 保留 `viewBox="0 0 256 256"` 与官方两条 path（`docs/design/brand/gridyard-mono.svg`）；普通图标 `viewBox="0 0 24 24"`、`stroke-width: 1.6`、圆头圆角。删除未使用的 `tier-routed` 等或在桌面也补齐（保证名称唯一）。
- 静态测试升级为：① 除 `icons_data.ts` 外禁止出现内联 `d="..."` 路径；② `icons_data` 中必须含官方 brand 两条 path；③ desktop/shared/portal 名称集均来自同一数据（测试可断言）；④ 尺寸档位 16/20/24 与实际用量校验（可选）。

#### B. 自动化反模式门禁升级（写进 `static_hygiene.test.mjs` 或拆分 `copy_hygiene.test.mjs`）
建议新增/升级的确定性规则（每条都可 CI 执行，零外部依赖）：
1. **用户可见文案禁源码泄漏（硬拦截）**：扫描 `desktop/**/*.tsx` 的 JSX 文本与字符串字面量（排除注释与 `*.test.*`），禁止正则：`\bDEC-\d+\b`、`CoreCommand::`、`\bfail-closed\b`、`\bu64\b`、`\bR3\b`、`\bobservedFacts\b`、`\bpairing_id\b`、`\bticket_id\b`、`\bmac_hex\b`、`\bexpires_at_ms\b`、`\bMismatchLocked\b`、`\bStoreCorruptOrUnreadable\b`、`\bPublishCompatJournaled\b` 等。如需在高级诊断中保留技术输出，使用“复制诊断信息”按钮输出 JSON，不把标识符渲染为可见文本；静态测试同时对 `shared` 中会进入 toast 的文案做扫描。
2. **禁分隔符拼词**：用户可见字符串/JSX 文本禁止 `" · "` 与 `" | "` 拼接式短语（注释不计）；用布局层级表达。
3. **禁“安全”**（已有，保留并加 portal 构建产物）；**禁 Emoji 主图标**（扫描用户可见 JSX 文本中的 emoji 区段）。
4. **禁内联样式/裸 px**：`.tsx` 中禁止 `style={{...}}`（例外：仅允许写入 CSS 自定义属性的 `{"--progress": …}` 这种模式，需白名单正则）；CSS 中禁止 Token 外的 px 尺寸（允许 `0`、`1px`/`2px` 边框与已有规范例外；逐步消灭 36px/20px/18px/2px 等魔法值）。现有 9 处 `views.tsx` 内联样式列入整改。
5. **图标单源与品牌一致性**（见 A）。
6. **层级不变量**：断言 `--gy-z-toast < --gy-z-modal`（或 ToastStack 在模态打开时 unmount/降级）；修复现状 `toast=400 > modal=300`（修改 `docs/design/tokens.css` 并同步 `tokens.json`/`tokens.generated.ts`，并确认 `verify_ui_design_system.py` 通过）。
7. **信任态门禁组件测试**：在 `components.test.mjs` 增加“群发选择器中 `Untrusted/Pending/Revoked/MismatchLocked/StoreCorruptOrUnreadable` 一律不可勾选；`trusted` 才可勾”的 reducer/纯函数断言（建议把选择逻辑抽成纯函数 `canSelectFanoutPeer(peer)` 以便测试）。
8. **Toast TTL 契约**：把 `TOAST_AUTO_DISMISS_MS` 对齐设计规范（4s）并在测试中断言 4000；或明确修改规范（需设计决策并同步 03 文档）——推荐对齐 4s。
9. **指纹栅格**：断言 `FingerprintGrid` 不向单元格文本追加 `" [≠]"` 之类的撑宽字符串（或使用独立绝对定位角标/边框）；用 `aria-label` 表达差异；保持 64-hex 零截断。可通过组件/快照或源码正则断言。
10. **`hasHttpsUrlWithPort` 回归测试**：HTTP 兼容确认弹窗（或其承接组件）必须渲染用于切回的 HTTPS URL（带端口）；单测断言传入 `portal.urls` 时出现 `https://…:<port>`。
11. **文案一致性扫描**：检查 `Tier` 徽章/可信徽章在“已信任”默认态不挂彩色徽章（可选：CSS/class 断言或视觉评审）；禁止“安全”“绝对安全”等任何措辞（已有）。
12. **门户产物同步**：保留既有 `build.mjs --check-portal`；新增静态测试确保 `portal/index.html` 中的固定声明（终点诚实句、风险条目、60s 锁定、无“安全”）在 dist 中保留。

#### C. 仓内 Agent 协作契约
- 新增 `docs/design/PRODUCT.md`（产品心智/IA/术语表/失败优先/状态矩阵/文案规则，面向“怎么做决定”）；新增 `docs/design/DESIGN.md`（视觉与交互最高契约：三层 Token、图标单源、4/8 栅格、无嵌套卡片、Badge 仅异常、z-index 层级、无分隔符拼词、无源码泄漏、原型与验收方法、Anti-Patterns 清单持续回写）。
- 在 `AGENTS.md` 顶部加硬指令钩子（**注意**：修改 `AGENTS.md` 会改变其基线 SHA；必须同步更新 `docs/STATUS.md` 指纹与 `P0-SETUP` 基线校验；这是治理动作，需要用户确认后实施）：
  > `Before modifying any user-facing UI, copy, or interaction flow, you MUST read docs/design/PRODUCT.md and docs/design/DESIGN.md.`
- 如存在 `CLAUDE.md`（当前不存在）可镜像同一钩子；ZCode 环境中以 `AGENTS.md` 为准。
- Skill 策略：**只保留 1 个主审查 Skill**。推荐在仓库内沉淀轻量、离线、可审计的 `deslop-ui` 检查清单（可直接演化自 `docs/design/ai_slop.md` 与 `static_hygiene`），不引入需联网安装的 Skill；若后续引入 `Impeccable`（`Operate` 模式）仅作为人工评审步骤，不覆盖 AGENTS/DEC/spec 权威，且禁止同时堆叠多个 UI Skill 造成上下文冲突。
- 视觉评审闭环：Phase 0 用纯静态单文件 HTML 做 2~3 套结构原型试手感；Phase 3 用外部浏览器工具截取 `1280×800`/`760×540` 浅/深 + 门户 `390×844`，由独立干净评审会话语义挑刺，问题须回写 `DESIGN.md` Anti-Patterns。

### 4.6 模块 6：不计成本的分阶段路线图与验证闭环

| 阶段 | 交付物 | 依赖 | 可量化验收 DoD |
| :--- | :--- | :--- | :--- |
| **Phase 0：契约定稿 + 静态原型试手感** | `docs/design/PRODUCT.md`、`docs/design/DESIGN.md` 草案；2–3 套纯静态单文件 HTML 原型（含真实模拟数据：已信任/未信任/锁定/中继/离线/传输中断/空态/门户手机 390×844）；由产品负责人选定 1 套 IA；本决策文档补齐开放决策结论。 | 本交接文档、`ai_slop.md`；无需源码改动 | 3 套原型可离线直接打开并点击主要路径；覆盖 8 类异常态与 2 个视口；产品负责人明确选定目标方案；无新增源码/依赖；决策文档六模块齐全且每个关键维度有明确拍板 |
| **Phase 1：后端/业务逻辑补齐（可并行）** | P1-A：桌面启用发现 + `rescan_peers` + 本机名片（ID/端口/地址）+ 连接名片编解码 + 离线 SVG QR（纯 TS）+ 门户 URL/PIN 二维码；P1-B：`peers_cache` 读写/备注、历史查询回填、偏好读写、门户 start/stop 与持久化、`relay_host_enabled`/邀请接线、Linux 文件/目录选择器与 `open_receive_dir`；所有新增 `CoreCommand/CoreEvent` 先登记 DEC 并同步 DTO 夹具/Zod。 | Phase 0 选定 IA；DEC 登记获批；离线依赖缓存/许可审查（若引新依赖） | `cargo test --workspace` 全绿；`node --test` 全绿（含新增契约夹具 parity）；`node scripts/typecheck.mjs` exit 0；`node scripts/build.mjs --check-portal` exit 0；新增端到端单测覆盖发现/名片/历史/门户启停/目录选择；`P0-SETUP` 6 基线 SHA 零变动（除非治理更新获批） |
| **Phase 2：IA 与核心流程重构** | 4 入口 IA；`views.tsx` 拆分（`desktop/views/{Conversations,Transfers,Portal,Settings}View.tsx` + 共享组件）；统一会话时间线（消息+传输混排）；群发信任门禁；门户显式启停+二维码+HTTPS URL 提示；失败态/恢复动作；移除源码术语与 `·` 拼词；`views.tsx` 单文件拆分完成。 | Phase 1 后端命令稳定；Phase 0 选定的原型与文案清单 | 新增静态测试 `0` 违规（用户文案禁词/内联样式/图标单源/层级/`<4s` TTL/指纹栅格等）；6 个核心操作状态矩阵逐行有对应实现与测试；既有 41 项测试 + 新增测试全绿；独立试玩 10 分钟无“工程调试面板感”阻塞项；无 `安全`/源码术语在用户可见文本 |
| **Phase 3：视觉精修、动效与多端截图闭环** | 视觉层次/留白/字重/主 CTA 收敛；空态品牌几何插图；指纹对齐修正；z-index 修正；动效配方按 `02` 落地（仅合成层）；浅/深色与 `1280×800`/`760×540` 桌面 + `390×844` 门户截图；独立视觉评审报告。 | Phase 2 结构稳定；`tokens.*` 若改需同步校验；可选三端实机/模拟器 | 截图齐全（Linux `solid` 必做；Win/macOS 如不可用如实标 `Blocked`/`NotRun`）；独立视觉评审 `0 BLOCKING`；`static_hygiene` + `typecheck` + `build --check-portal` 全绿；`docs/design/tokens.json`↔`tokens.css`↔`tokens.generated.ts` 校验通过 |
| **Phase 4：回归、打包、文档与治理归档** | Linux `.deb` 重建与冒烟；CI 三端矩阵结果（缺实机如实标注）；`T-017` UI 深化清单逐项关闭/迁移；`PRODUCT.md`/`DESIGN.md` 正式入仓；决策登记与 STATUS/交接更新；Oracle 回归。 | Phase 3 视觉验收；所需平台/权限 | `package_linux.sh` exit 0 且 `ldd`/SBOM 无新增未审依赖；`cargo test`/npm 测试/静态门禁全绿；真实 UI 回归覆盖 8 个失败场景与 6 个状态矩阵；所有权威文档与决策登记一致；诚实五态收据完整 |

**依赖图**：`Phase 0 → (DEC 登记) → Phase 1 → Phase 2 → Phase 3 → Phase 4`；Phase 1 的纯前端子项（名片编解码、QR、文案与状态组件）可与 P1 后端并行，但**任何新 DTO/命令/表结构改动必须等 DEC 登记并同步夹具**，不得先写实现再补规格。

### 4.7 需产品负责人最终拍板的 3~5 个关键分歧点（预填，供定稿润色）

1. **顶层导航是否收敛为 4 个入口（会话 / 传输 / 手机门户 / 设置）并把「直连聊天」并入会话时间线？**
   - 默认推荐：**是**。理由：当前 6 Tab 把人和功能拆散；这是“像微信一样顺手”与“群发/大文件”能共存的唯一信息架构；避免 6→5 的半吊子合并。
2. **是否允许为体验重塑按治理流程做“增量式”后端/DTO/存储扩展？**（新增 `CoreCommand/CoreEvent`、`peers_cache` 写入与备注列、历史查询回填、偏好读写、门户 start/stop 等）
   - 默认推荐：**允许，但严格增量兼容**：不改既有字段语义、不删改错误码枚举、不放松任何 fail-closed 校验；每项先在 `DECISION-REGISTER.md` 登记并同步 `docs/specs/` 与夹具；任何线协议字段变更仍需单独 DEC。若不允许，则本决策中的 B1/B3/B4/B7/B11 只能降级为前端临时方案，会明显损害体验。
3. **Web 门户口径**：默认关闭还是默认开启？是否在本轮加入「桌面→手机」互传？
   - 默认推荐：**默认关闭 + 桌面显式开启并持久化**（对齐规格 `web_portal_enabled=false`）；一期保持「手机→桌面」上传；「桌面→手机」作为独立后续项，不混入本轮（涉及新路由/令牌/流式实现与安全评审）。
4. **Linux 文件/目录选择器方案**：接受“零新依赖的拖拽+手动路径+`zenity`/`kdialog` 探测”先行，还是批准引入 `rfd`/Tauri dialog 插件（需离线缓存 + 许可/体积审查）？
   - 默认推荐：**零新依赖先行**（拖拽+路径输入+探测 zenity/kdialog），失败时诚实引导；待用户确认后再评估跨平台统一对话框。
5. **已信任设备的“静默在线探测/自动重连”边界**：是否允许应用启动/前台时对有历史地址的**已信任设备**做有界单播探测（不含公网/DNS/自动信任）？
   - 默认推荐：**允许且默认开启、可关闭**；仅限已信任设备，启动一次 + 前台每 60s 一次，严格 ≤32 pkt/s、单次 ≤3s，观测到的是“是否可达”而非“已信任”；不浏览/不探测未授权公网目标。若不允许，则以 `PeerConnectionChanged` 被动状态为准、手动刷新触发探测。

---

## 5. 关键证据索引（给下一位会话直接引用）
| 结论 | 位置 |
| :--- | :--- |
| 导航定义 6 项 | `apps/web-ui/desktop/main.tsx:57` |
| 视图函数起止 | `views.tsx:77 / 508 / 957 / 1213 / 1534 / 1641`（总 1939 行） |
| 发现被禁用 | `apps/desktop-tauri/src-tauri/src/main.rs:395`（`disco_bind: None`）；`crates/gridyard-net/src/node.rs:320-361` |
| 中继宿主被禁用 | `main.rs:397`；`crates/gridyard-net/src/relay.rs:70-78` |
| 本机 ID 截断/端口未渲染 | `views.tsx:180`；`shared/format.ts:64-69`；`state.ts:157-158` |
| 手动连接要求 64hex+IP+端口 | `views.tsx:79-141` |
| 历史/设备缓存未接入核心 | `crates/gridyard-core/src/dto.rs:86-214`；`crates/gridyard-storage/src/history.rs:360,408`；`schema.rs:74-79` |
| 文件选择器空壳 | `apps/desktop-tauri/src-tauri/src/ipc.rs:231-243` |
| 门户总是启动且无启停 | `main.rs:365-376, 389-408`；`dto.rs:57-81`；`runtime.rs:199-235` |
| 门户只有上传 | `crates/gridyard-web-portal/src/routes.rs:68-80` |
| 群发不检查信任态 | `views.tsx:697-760` |
| z-index 反转 | `docs/design/tokens.css:156-160`；`desktop/styles.css:988-991, 1070-1074` |
| Toast TTL 不一致 | `shared/toast_queue.ts:4` vs `docs/design/03…md:129` |
| 指纹 `[≠]` 撑宽 | `components.tsx:180` |
| 图标双源 | `shared/icons.ts`（41 defs） vs `desktop/icons.tsx`（39 cases）；重叠 35 |
| 术语泄漏示例 | `views.tsx:123-135,163,393,1037,1678,1825-1900`；`main.tsx:445,502,529` |
| 已信任/正常态徽章误用 | `components.tsx` 的 `TrustBadge`；`main.tsx:444-455` |
| 当前测试门禁 | `apps/web-ui/tests/static_hygiene.test.mjs`（7 项） |
| 规格与目标界面 | `docs/design/03-screens-and-security-ux-spec.md` §1.1、§2–§9 |
| R3 / 错误码映射 | `apps/web-ui/shared/error_catalog.ts`；`crates/gridyard-proto/src/error_code.rs` |

---

## 6. 下一位会话的工作步骤（建议执行顺序）
1. 读本文件 → 读 `docs/design/ai_slop.md` → 需要时抽查 `docs/design/04-ui-polish-backlog.md` 与 `AGENTS.md` 第 2 节（不要重读全仓源码）。
2. 按 §4 的 6 个模块顺序写 `docs/design/GRIDYARD_NEXT_REFORM_DECISION.md`：
   - 开头用 3–5 行给出「最终拍板摘要」；
   - 每个模块给出明确推荐、被弃方案及理由、代码依据（文件:行号或命令/事件名）；
   - 模块 3 使用表格逐项列“痛点/功能设计/安全核查/模块与复杂度”；
   - 模块 4 至少覆盖 §4.4 的 8+ 个场景与完整状态矩阵；
   - 结尾单独「需产品负责人最终拍板的 3~5 个关键分歧点」（采用/修改 §4.7，每个给默认推荐）。
3. 自查：未出现“你可以选 A 也可以选 B”式模糊结论；未削弱安全铁律；未把提案说成已实现；未改动任何文件除目标决策文档；未声称跑过未跑过的测试（本轮不跑测试；若引用既有测试基线注明来自交接文档）。
4. 最后聊天空回复 ≤10 行：文档路径 + 最需优先拍板的几个点。

---

## 7. 可直接粘贴给「好模型」的提示词

```text
你现在的角色是 Staff 级产品架构师 + Principal Design Engineer（设计工程师），为 GridYard-Next 撰写一份不计成本的深度体验重塑决策文档。

开始前请按顺序阅读：
1) docs/handoffs/2026-12-25-design-reform-decision-prep-handoff.md（上一轮已完成的只读调研、证据、6 模块预分析与候选拍板，全部仓库事实已备好）
2) docs/design/ai_slop.md（参考文档；用户原提示词中的 docs/design/ai-slop-and-agent-ui-guide.md 实际是此文件）
3) 仅当需要核对具体文件/行号时抽查源码；不要全仓扫描，不要运行构建/测试。

唯一交付物：在仓库中创建 docs/design/GRIDYARD_NEXT_REFORM_DECISION.md。严禁修改任何业务源码、既有文档、docs/specs/、docs/decisions/、docs/adr/、tests/e2e-oracle/ 或其他只读区；不要 git 提交。

文档必须完整覆盖 6 个模块（标题与内容须齐全）：
1. 现状根因诊断（信息架构、心智模型、操作路径、视觉/文案卫生、异常状态五维，逐条引用具体文件/组件/Rust 命令/行号作为证据）
2. 产品心智模型与信息架构终极决策（顶层导航收敛方案与主视图布局；已信任常用设备 vs 附近发现的左栏组织；单人会话+文件传输流如何融合；群发/全局队列/手机门户/高级诊断归属；大局域网无账号的多级找人漏斗，明确解决不能手输 64-hex ID 的痛点）
3. UI 体验反推的业务逻辑与后端功能补齐清单（每项写：用户痛点场景 / 新增或改造的业务功能设计 / 安全底线核查 / 涉及的后端与前端模块及 S/M/L 复杂度）
4. 异常流优先（Failure-First）与核心状态矩阵（至少 8 种真实失败/边界场景的用户可读文案+一步恢复动作；发现、手动/名片连接、SAS/指纹配对、单人发送与接收、多设备群发、直连聊天、手机门户的完整 UI 状态矩阵：Idle / Loading(Pending) / Empty / Success / Error / Disabled / Offline）
5. 视觉去 Slop 治理与 Agent 工程化防线（单一图标数据源方案；static_hygiene 自动化门禁升级清单；PRODUCT.md / DESIGN.md / AGENTS.md 强制阅读钩子；主审查 Skill 策略且避免上下文冲突）
6. 不计成本的分阶段实施路线图与验证闭环（每阶段：具体交付物、依赖前置条件、可量化验收标准/DoD）

硬性要求：
- 以用户视角为主导；可以且鼓励提出新增/改造后端能力、协议封装与业务功能，但不能破坏纯内网零公网、TLS 1.3 RPK + fail-closed 信任、原子无覆盖落盘、中继禁聊（DEC-016）、HTTP 兼容 10 分钟、64-hex 指纹零截断、无“安全”措辞等底线。
- 每个关键维度必须明确拍板：推荐方案 + 弃选其他方案的理由 + 仓库代码依据；严禁“A 也可以 B 也可以”式和稀泥。
- 任何需要变更需求口径/协议字段/错误码/安全参数/新增依赖的提议，必须写明治理路径：先在 docs/decisions/DECISION-REGISTER.md 登记并获用户确认 → 再改 docs/specs/ADR → 最后实现；docs/specs 已 FROZEN v1.1，不得假装已获批准。
- 事实必须基于仓库真实代码；不要编造未读到的行为；本轮未运行测试，不得把静态读码写成运行时通过。
- 文档末尾单独设「需产品负责人最终拍板的 3~5 个关键分歧点」小节：只列真正需要 Yes/No 或二选一的产品取舍问题，每项附你的默认推荐选项（可直接采用交接单 §4.7 并润色）。

写完后在聊天中 ≤10 行告诉我：文档路径 + 最需要我优先拍板的几个点。
```

---

## 8. 原始任务要求核对清单（供下一位会话逐项勾选）
- [ ] 角色定位：Staff 级产品架构师 + Principal Design Engineer，不是按需求写代码的执行者。
- [ ] 先读参考文档 `docs/design/ai_slop.md`（原提示词路径不存在）。
- [ ] 只读调研/批判性思考/全局决策；只新增 `docs/design/GRIDYARD_NEXT_REFORM_DECISION.md`；不改任何业务源码。
- [ ] 用户视角主导，允许体验反推业务逻辑（新增后端/协议封装/业务功能大胆提出并纳入决策）。
- [ ] 区分安全/架构铁律与可重构产品逻辑；在绝不破坏安全底线的前提下找体验最优解。
- [ ] 明确拍板（推荐方案 + 弃选理由 + 代码依据），禁止模棱两可。
- [ ] 6 个模块完整：根因诊断（五维带证据）/ 心智与 IA / 后端补齐清单（四项结构）/ 异常流+状态矩阵 / 视觉与 Agent 防线 / 分阶段路线图与可量化 DoD。
- [ ] 结尾「需产品负责人最终拍板的 3~5 个关键分歧点」+ 默认推荐。
- [ ] 写完后聊天回复 ≤10 行：文档路径 + 优先拍板点。

---

## 9. 诚实边界与本轮未做事项（`NotRun`）
- 本轮**未**运行 `cargo test`、`npm test`、`typecheck`、`build`、打包脚本或任何 Oracle；所有行为结论来自静态读码与既有收据；不构成运行时验证。
- 本轮**未**修改业务源码；未创建最终决策文档（留给好模型）；未执行 git commit/push（按仓库纪律）。
- 本轮**未**验证三端截图、真实 WebView/WKWebView/WebView2 渲染、iOS Safari 门户行为。
- `docs/design/ai_slop.md` 当前未被 git 跟踪（`git status` 为 `??`）；最终合入前是否纳入版本库由用户决定。
