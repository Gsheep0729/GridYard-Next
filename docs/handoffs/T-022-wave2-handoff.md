# T-022 Wave 2 全栈闭环与门户清零交接单（执行单 #7）

- **日期**：2026-12-25
- **分支 / 基线**：`feat/t022-wave2-full-implementation-and-portal-sweep`（切自干净 `main @ 79717f9`，`HEAD=79717f9`；未执行 `git commit`/`push`/`merge`/`rebase`）
- **依据**：[WAVE2-APPROVAL-PACK.md](../design/dec-drafts/WAVE2-APPROVAL-PACK.md)（2026-12-25 全量批准，含 §7.3 `02` 裁决 A）
- **总体结论**：**`Pass`**（Stage A–D 全部闭环，桌面 + 门户独立读图复评均 **`0 BLOCKING / 0 MAJOR`**，全仓 G1–G14 = `0`，`.deb` 复打审计与新二进制进程冒烟全 `Pass`，红线 `git diff --stat` 为空）

## 1. 分阶段执行矩阵与验证收据

### Stage A — 治理升格 + B15/B16 依赖预热 + 门户清零：`Pass`
- `docs/decisions/DECISION-REGISTER.md` → **v2.4**（替换 `DEC-024`–`DEC-027` 四行，逐字对齐审批包 §2）；四份 `docs/design/dec-drafts/DEC-02*.md` 头部状态更新为 `Wave 1 + Wave 2 已批准（2026-12-25）`。
- `docs/specs/{README,01-proto-v2-wire-and-ack,03-storage-sqlite-and-backup,04-web-portal-security-and-phase1-cards}.md` → **`FROZEN (v1.3, 2026-12-25)`**；`docs/specs/02-error-codes-and-trust-states.md` **零字节改动**（裁决 A）。
- `docs/guides/dev-setup.md:172-174` 同步修正为门户默认关闭、读 `web_portal_enabled`、`GY_DISABLE_PORTAL` 最高优先、`GY_PORTAL_PORT` 仅开发覆盖。
- B15/B16 依赖预热（仅 `apps/desktop-tauri/src-tauri/Cargo.toml`，零新增 npm 包，`capabilities/default.json` 零修改）：
  - `tauri-plugin-notification = "2"` → `2.8.1`（`Apache-2.0 OR MIT`）
  - `notify-rust = "=4.18.2"` → `4.18.2`（`MIT OR Apache-2.0`）
  - `tauri-plugin-opener = "2"` → `2.7.3`（`Apache-2.0 OR MIT`）
  - 传递依赖 `open` → `5.4.5`（`MIT`）
  - `cargo tree --offline --locked --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml -i zbus` → **单一 `zbus v5.19.0`**（零 `zbus 6.x`）
  - `cargo-deny --offline --locked check licenses`（根 + 桌面双仓）→ **`licenses ok`**（exit `0`，`deny.toml` 零修改）
  - `python3 scripts/generate_sbom.py --offline --output target/p1-meta/t022/sbom.json --check-licenses` → exit `0`，`Pass`，`corePackages=164 (157 ext)`、`tauriPackages=509 (502 ext)`、`npmChecked=10`、`npmLockNonOptional=8`、`npmExternalAllMit=true`、`licenseViolations=[]`、SBOM SHA-256 `65f8a6cd7450a311b882608487c16828ebf97bca57d0a1988e617c4ef1bcc49b`
  - `THIRD_PARTY_NOTICES.md` → **v1.6**（SHA-256 `0357c7869126149c0363bbc48cd2fea053756ae64d259acb47eaca41e9066930`）；仅同步更新 `P0-SETUP.py` `BASELINES["THIRD_PARTY_NOTICES.md"]`，校验 **6/6** 全匹配。
- 门户清零：`pages.rs`（`:14`, `:36`）、`apps/web-ui/portal/{index.html,portal.ts,styles.css}` 清零全部 `G2=15`、`G5=2` 及 `CertificateFingerprintMismatch` 英文枚举泄漏；收敛锁定态隐藏剩余次数/`剩余 60 秒后可重试` 与指纹不一致态唯一横幅 + 禁用关联控件 + 三段式主恢复动作（`enterMismatch` 统一追加 `请关闭本页并回到电脑端核对地址与证书指纹，切勿输入 PIN。`）；页脚加 `text-wrap: balance;` 并保留固定声明「本地桌面端即本次 Web 互传终点」。`加密·未核验`（无空格）属 `DEC-019`/`ADR-001`/`04`/`WAVE2-APPROVAL-PACK §6.3`/`tls_security.rs:89` 冻结字面量，0 G2 违规。`node scripts/build.mjs --sync-portal && --check-portal` 逐字节同步。

### Stage B — 后端 / 存储 / 网络 / IPC / 契约：`Pass`
- `crates/gridyard-storage`：`prefs.rs` 扩至 **14 键**（新增 `presence_auto_refresh`，默认 `true`，不导出，无 DDL 迁移、`LATEST_SCHEMA_VERSION=2`）；新增 `wave2_queries.rs`（B4/B18/B16）；`history.rs`/`lib.rs` 导出 6 方法；`preferences_backup.rs` 更新至 14 键；全套单测与集成测试通过。
- `crates/gridyard-net`：新增 `NetCommand::ProbePresence` / `DiscoCommand::PresenceRound`（single-flight、≤20 目标、3 s 窗口、共享 `32 pkt/s`）；`StopRelayHost` 增 `reply` oneshot 等待停稳；`NodeCtx.relay_host_authorized` 会话级原子位；60 单测与集成测试通过。
- `crates/gridyard-web-portal/src/node.rs`：`Actor::shutdown` 先 `generation.synchronize().await` + `auth.revoke_all()` 并推进双代次。
- `crates/gridyard-core`：新增 `wave2.rs`（`GYR1-` 编码与 B18/B16 路径防逃逸边界校验，已切 `as_chunks::<3>()` 零 clippy 警告）、`runtime/wave2_handlers.rs`、`dto.rs`（`CoreCommand::TAGS=36`、`CoreEvent::TAGS=44`，`RefreshPresence {}` 确保 serde `deny_unknown_fields` 真正拒收多余字段）、`runtime.rs`（`DesktopStartOptions`/`start_desktop`/动态门户句柄槽/`HostQuery`）；`core_e2e.rs` 与三份既有 DTO 夹具零修改。新增 `fixtures/core_dtos.v1_3_wave2.json`、`fixtures/host_ipc.v1_3_wave2.json` 与 `tests/t022_wave2.rs`（**6/6 pass**）。
- `apps/desktop-tauri/src-tauri`：`host.rs`（可选 `portal_disabled_by_env`/`portal_port_override`）、`tray.rs`（`TrayHandle::update_pending`）、`ipc.rs`（动态 `portal_handle`/`receive_dir`、`async host_env -> Result`、`NotificationTracker`、`HostCommandError` 六码脱敏、`reveal_saved_item`/`open_receive_dir` 外包 `spawn_blocking`）、`main.rs`（`start_desktop`、注册 `notification`/`opener` 插件、B15 隐私脱敏与聚焦清零未读）。`capabilities/default.json` 零修改。
- `apps/web-ui`：新增 `shared/relay_invite.ts` 与 `tests/relay_invite.test.mjs`（含最长 IPv6 ULA `GYR1-` QR `ecc='M'` 金样本）；更新 `shared/schemas.ts` 与 `tests/contract_parity.test.mjs`。

### Stage C — 5 入口前端 Wave 2 联调：`Pass`
- `bridge.ts`：修复 `sendPortalLifecycleCommand(running, port?)`（`{ start: {} | { port } }` / `"stop"`）、`revealSavedItem(sessionId, itemIndex)`（校验 `revealSavedItemArgsSchema` 并返 `HostActionResult`）、`openReceiveDir()`（解析 `HostCommandError`）。
- `state.ts`：新增 14 键 `preferences`、`recentConversations`、`peerTimelineCursorByPeer`、`receivedFiles`（分页/过滤/排序/加载态）、瞬态 `issuedRelayInvites`（零日志/零 Toast）、去重 `historyDegradedNotice`、`lastPresenceRefreshAtMs`，并完整归约全部 8 个 Wave 2 事件。
- `main.tsx`：接入启动期加载、前台 60 s 自动 `presence_auto_refresh`（失焦暂停、聚焦补采）、B12 降级横幅及新 `ViewActions`；`views/types.ts` 同步扩充。
- 5 入口视图与拆分组件（`views/*.tsx` 全部 **`≤ 464` 行**，低于 `600` 行上限）：`ConversationsView.tsx`（464 行）、`FanoutQueueView.tsx`（358 行）、`FilesView.tsx`（420 行左右，完整 B18+B16、零主填充按钮、时间分组 `今天/昨天/近 7 天/更早`、失效灰显与「仅移除记录，不删除硬盘文件」内联确认）、`PhonePortalView.tsx`（380 行，B7 启停/端口持久化/`GY_DISABLE_PORTAL`/`GY_PORTAL_PORT`）、`SettingsView.tsx`（149 行）+ `settings/{PreferencesSection,RelaySection}.tsx`（B11 14 键偏好与 B9 会话级中继/`GYR1-` 整串邀请+二维码）。
- `styles.css`：修复 T-021 `.gy-nav-badge` 切边隔离环与 `.gy-inspector-addr` 左对齐，新增 `.gy-file-row-missing`/`.gy-badge-muted`/`.gy-badge-info` 纯 token 样式。

### Stage D — 全栈离线门禁 / 三视口独立复评 / `.deb` 冒烟：`Pass`
- **根 7 crate**：`cargo fmt --all -- --check` PASS、`cargo clippy --workspace --all-targets --offline -- -D warnings` PASS、3 组 feature clippy（`gridyard-fs-atomic --features audit-guard`、`gridyard-net --features audit-guard`、`gridyard-web-portal --features test-util`）PASS、`cargo test --workspace --offline` PASS（`gridyard-core` 89 unit + 6 `t022_wave2` + 4 `core_e2e` + 1 `oracle4_restart` + 1 `t013_wiring` + 2 `t014_core_regressions` + 3 `t015_dec023` + 4 `t019_wave1`；`gridyard-web-portal` 69 unit + 53 integration + 1 `upload_rss` + 1 doctest；注：JS 改后重跑 `tls_security` 时 `ws_limits_full_flow_redacts_logs_and_error_responses` 偶发 1 次 TLS `UnexpectedEof`，立即单跑复绿 `0.09s`）、`cargo-deny --offline --locked check licenses` `licenses ok`、`cargo tree --offline -e normal` = `ZERO_GUI_IN_ROOT`。
- **桌面壳**：`cargo test` **18/18 pass**、`cargo clippy --all-targets -- -D warnings` PASS、`cargo tree -i zbus` = **单一 `zbus v5.19.0`**、`cargo-deny check licenses` = `licenses ok`。
- **前端与门户**：`cd apps/web-ui && node scripts/typecheck.mjs && node scripts/build.mjs --check-portal && node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs` → **75/75 pass**（exit `0`，**全仓 desktop+shared+portal G1–G14 = 0**）。
- **基线校验**：`P0-SETUP.py` `BASELINES` **6/6 pass**（仅更新 `THIRD_PARTY_NOTICES.md` v1.6）。
- **三视口截图与独立只读读图复评**（主会话零读 PNG；`target/p1-meta/t022/screenshots/` **25/25** 张，`verify_shots.py` `ok=true, issues=[]`，全部 `overflow=False`）：
  - 首轮：桌面端 `BLOCKING=0 / MAJOR=4 / MINOR=8`；门户 `390×844` `BLOCKING=1 / MAJOR=1 / MINOR=5`。
  - 修复后复拍复评：**桌面端 `BLOCKING=0 / MAJOR=0 / MINOR=1`**（仅余非阻断 `760×540` 文件页搜索框与「搜索」按钮在极窄时换行，留后续微调不破坏已验证 `.deb`）；**门户 `390×844` `BLOCKING=0 / MAJOR=0 / MINOR=3`**（`enterMismatch` 三段式恢复动作、`剩余 60 秒后可重试`、页脚均衡折行、`CertificateFingerprintMismatch` 彻底清零均确认闭环）。
  - `docs/design/DESIGN.md` §6 Anti-Patterns 新增 **2** 条。
- **最终 `.deb` 复打与新二进制冒烟**（含最终 `portal.ts:784` 修复产物）：
  - `target/dist/linux/gridyard-desktop_0.1.0_amd64.deb`：**`8,585,168 B`**，SHA-256 **`e9c669d2d22184d3f47d129d24c7f67620aee35223d9dd4f7bca163ccb76b94a`**；二进制 SHA-256 `b65c9614cc94eedf4305f6ac774096c2094068a4caa3419e4a616e929021a8a6`（`extractedShaMatch=true`）；`ldd` **`127` 已链 / `0` 缺**；4 图标全 `Pass`；4 合规文档全 `Pass`（`docDirMode=0o755`）；SBOM SHA-256 `65f8a6cd7450a311b882608487c16828ebf97bca57d0a1988e617c4ef1bcc49b`。
  - `target/p1-meta/t022/smoke.sh` → `ok: true`：`activate.sock` **`0o600`**、`ipc/` **`0o700`**、单实例二开 exit `0`（`103ms`）、`SIGTERM` 优雅退出 exit `0`（`107ms`）、残留进程 **`0`**（注：宿主机原本运行的 `/home/gy_ubuntu/.local/bin/gridyard-desktop` PID `150021` 启动于本轮前 18:21，未触碰）、stderr 零秘密泄漏。

### DESLOP_REVIEW 自检回执
- 视口截图核验：1280×800 [Pass]（`0B/0M`） | 760×540 [Pass]（`0B/0M/1m`） | 门户 390×844 [Pass]（`0B/0M/3m`）
- 文案/术语（G1–G3, G9–G10, G14，无“安全”）：Pass（全仓 desktop+shared+portal 0 违规；`CertificateFingerprintMismatch` 清零；`加密·未核验` 属冻结规范）
- 视觉/Token/图标（G4–G6, G13，单主按钮）：Pass（`FilesView`/`SettingsView` = 0 主填充按钮，`PhonePortalView` = 1，`portal` `1.5px→1px` 清零）
- 层级/行为（G7–G8, G11–G12，指纹默认折叠，离线不锁死）：Pass（`DeviceInspector` 默认折叠，离线发送不锁死）
- 文件管理 B18 专项：Pass（时间分组、失效灰显+`清除失效记录`、内联确认「仅移除记录，不删除硬盘文件」、零绝对路径、B16 `session_id+item_index` 定位）
- 回写 `DESIGN.md` §6 Anti-Patterns：新增 **2** 条

## 2. 未覆盖 / NotRun / 后续微调项
- **外部实机与实网**：Windows 实机（`P0-B2`）、macOS 实机（`P0-B3`）、校园实网（`P0-A`）、iOS Safari（`P0-B4`）与 `dpkg -i` 安装/卸载全流程均为 `NotRun`/`Blocked`。
- **非阻断视觉微调（MINOR）**：桌面端 `760×540` 文件页搜索框与「搜索」按钮在极窄时换行（须给内层 flex 组加 `flex-wrap: nowrap` 与 `min-width: 0`）；门户 `390×844` 3 项非阻断（触控高度/边框灰度/`DER SHA-256` 温和措辞）。

## 3. 红线核验与建议提交说明
- `git branch --show-current` = `feat/t022-wave2-full-implementation-and-portal-sweep`；`git log -1 --oneline` = `79717f9`（未执行 `commit`/`push`/`merge`/`rebase`）。
- 红线 `git diff --stat`（`AGENTS.md`、`docs/specs/02-*`、`error_code.rs`、`error_catalog.ts`、`core_dtos.{v1,v1_2_ext,v1_3_wave1}.json`、`core_e2e.rs`、`tests/e2e-oracle/`、`capabilities/default.json`、`package*.json`、`PRODUCT.md`、`DESLOP_REVIEW.md`、`GRIDYARD_NEXT_REFORM_DECISION.md`、`tokens.*`、`docs/STATUS.md` §2/§3）**全部为空**。
- **建议总控验收提交说明**：`feat(wave2): implement T-022 full-stack Wave 2 (B4/B7/B9/B11/B14/B15/B16/B18), portal sweep, specs v1.3, and Linux .deb`
