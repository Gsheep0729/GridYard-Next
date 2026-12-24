# T-015 交接报告（四波次全量收口，待验收与合入）

- **任务卡**：[T-015-dto-v12-packaging-agent-desktop-e2e-and-docs.md](../tasks/active/T-015-dto-v12-packaging-agent-desktop-e2e-and-docs.md)（只读）
- **分支**：`feat/t015-dec023-packaging-desktop-e2e-and-docs`（基于 `main @ 3180d73`；**零 `commit / push / merge`**，`main` 未改动）
- **日期**：`2026-12-25` · **状态**：**四波次收口完成，两维度审查修复后 `0 BLOCKING / 0 未修 MAJOR`**，已停手待审
- **隔离环境**：`CARGO_HOME=$PWD/target/phase0/cargo-home`、根 workspace `target/p1`、桌面壳 `target/p1-tauri`、发行物 `target/dist/linux/`、日志与报告 `target/p1-meta/t015/`（gitignored）；可用磁盘 `130G`（≥ `10 GiB`）

## 1. 四波次完成矩阵

| 波次 | 状态 | 关键证据 |
| :--- | :--- | :--- |
| Wave 1 落地 `DEC-023` | `Pass` | `gridyard-proto` `101/101`、`gridyard-core` `99/99`（含 `core_e2e` `4/4`、`t015_dec023` `3/3`）、`desktop-tauri` `13/13`、`apps/web-ui` + `panel_fingerprint` `41/41` |
| Wave 2 `scripts/` 与真实出包 | `Pass` | `scripts/{render_brand_icons.py,generate_sbom.py,build_server_release.sh,package_linux.sh}` 入仓并实跑，产出最新 `.deb`、`sbom.json` 与 `gridyard-server`（零警告、`licenseViolations=[]`） |
| Wave 3 真窗口点击 E2E | `Pass / Partial` | `agent-desktop 1.3.1` 检出并聚焦真实 `.deb` 窗口（`1280×837`），其 `snapshot`/`system-tray` 受 WebKitGTK/dbusmenu 解析限制如实记 `Blocked`；直连 `AT-SPI` + `gdbus` 实测 6 视图、主题/降动效、HTTP 弹窗/焦点/`Esc`、托盘菜单、单实例与 `SIGTERM` 清理（见 §4） |
| Wave 4 文档翻新 / 终检 / 两维度审查 | `Pass` | `README.md` + `docs/guides/{dev-setup,build-and-packaging,server-deployment}.md` 零死链/零外链/零 `/target/` 链接；全栈门禁全 `exit 0` 零警告；审查 5 项 `MAJOR` 全部修复并复验 |

## 2. `DEC-023` 接线与契约校验摘要

- **`crates/gridyard-proto/src/control/chat.rs`**：新增 `MAX_CHAT_BODY_BYTES = 65_536`，`ChatMsg::validate()` 拒绝 `> 65,536 B` 或含 `\0`（保留空串与多行 `\n`/`\r\n`）；补 `chat_body_limits_and_content_rules`（含精确 65,536 B UTF-8）。
- **`crates/gridyard-core/src/{dto,runtime,runtime/dispatch,pairing_actor}.rs`**：
  - `CoreCommand::SendChat` 增量可选 `correlation_id`（`[A-Za-z0-9_-]{1,128}`）；`CoreEvent::ChatSent` 增量可选 `peer_id`/`correlation_id`（`skip_serializing_if = "Option::is_none"` 保持 `v1` 兼容）。
  - 新增 `CoreEvent` 三变体：`TransferStarted`（`start_fanout_sessions` 发射）、`PeerConnectionChanged`（4 态 `LinkTier` 或 `None`）、`TrustMismatchDetected`（`trust.inspect()` 真实双 64-hex 指纹 + `persist_failed`）；`CoreEvent::TAGS` 29→32，**未改动 `CoreEvent::TrustChanged`**。
  - **只读 `core_e2e.rs:1940` 架构说明**：`core_e2e.rs` 手动步进 `handle_net_event(ConnectionOpened)` 后未 drain `core_events` 即断言下一事件为 `TrustChanged("Pending")`；因此 `PeerConnectionChanged` 统一由 `CoreRuntime::drive()` 的快照 diff（`sync_peer_connection_events`）发射并去重，同时 `JoinRelay` 移除冗余直发、`record_connection()` 增 `last_closed_conn_gen` 防旧代次复活（已在 `handle_net_event` 注释中明示）。
  - 新增 `crates/gridyard-core/tests/fixtures/core_dtos.v1_2_ext.json`（含 `Tier4Unreachable` 与 `!connected && path_tier != null` 负向夹具）与 `crates/gridyard-core/tests/t015_dec023.rs`；`core_dtos.v1.json` 与 `core_e2e.rs` 字节零改动。
- **`apps/desktop-tauri/src-tauri/src/main.rs`**：零依赖 `StderrSubscriber` 复用 `gridyard_core::logging::{is_sensitive_field, redact}`，覆盖 `PIN`/`portalPin`/`Token`/`ticket`/`sig`/`auth`/`Sec-WebSocket-Protocol`/`cookie`/主目录路径/PEM 私钥/`gridyard-portal-token.v1.*`，转义 `\r`/`\n`/控制字符防日志注入，过滤非 `gridyard_*` 的 `INFO/DEBUG/TRACE`，UTF-8 安全截断至 `2_048 B`（`13/13` 单测通过）。
- **`apps/web-ui/`**：同步 `schemas.ts`（32 变体、4 态 `linkTierSchema` + `.refine()`、`send_chat.body` UTF-8 字节/`\0` 校验）、`state.ts`（`webui#1/#2/#4/#18` + `Object.hasOwn` + `Offering` 防覆写）、`components.tsx`（`MismatchRevokeDialog` 双 `FingerprintGrid` + 差异组数 + `TrustMismatchPersistFailed` 横幅）、`views.tsx`（`correlationId` 并发发送、`TransfersView` 发送方向标签）、`main.tsx` 及 `tests/{contract_parity,components}.test.mjs`；`typecheck` / `--check-portal` / `41/41`（含 `panel_fingerprint.test.mjs`）全过。

## 3. `scripts/` 实跑结果与最终发行物（`target/dist/linux/`）

| 产物 / 脚本 | 大小 | SHA-256 | 核验摘要 |
| :--- | ---: | :--- | :--- |
| `scripts/render_brand_icons.py` | — | — | `--check` `Pass`：5 图标全 `0o644`，`32/128/256/256` 8-bit RGBA（`colorType=6`），SVG SHA 匹配 `gridyard-dark.svg`（`2f4152db...`）；自动处理检出 `umask` `0o664` 漂移 |
| `scripts/generate_sbom.py` | `119,472 B` | `d5e65c5ed103baaa2e3e32d22799339509a94e6bbdce4b02380ac3b1d9857191` | `--self-test` `5/5`；递归下降 SPDX 解析（支持括号、`WITH > AND > OR`、预 SPDX `" / "` 别名如 `fnv 1.0.7`）；`core=164/157`、`tauri=460/453`（仅 5 `DEC-014` `MPL-2.0`）、`npm=10/8`（外部 9/9 `MIT`、`missingLockfilePackages=[]`、`licenseViolations=[]`） |
| `scripts/build_server_release.sh` → `gridyard-server` | `4,418,392 B` | `1468db2d4e172b826833430fbe44f5240cd9bc7312d86a8202bba915854f5023` | `exit 0`、零警告（`CARGO_TERM_COLOR=never`），支持 `GY_DIST_DIR`，`ldd` 仅 `libgcc_s`/`libm`/`libc`/`ld-linux` |
| `scripts/package_linux.sh` → `gridyard-desktop_0.1.0_amd64.deb` | `6,969,720 B` | `2018e35a687bb090fdf31f8cccd3f63c49ad7b9966a87e5b498ea149815713fc` | `exit 0`、零警告；内置二进制 `05f40019188ca750b6085a4883ab5e31d831dfd97a13ad4a48c0a0c26252be3f`（`extractedShaMatch=true`）；`ldd 127/0`；4 图标 `0o644`；`docDirMode=0o755`；4 合规文档（`sbom.json`/`THIRD_PARTY_NOTICES.md`/`LICENSE-MIT`/`LICENSE-APACHE`）全 `0o644 Pass` |

## 4. Wave 3 真窗口 E2E 明细（基于最终 `.deb` `2018e35a...`，`target/p1-meta/t015/agent-desktop-e2e.json`）

- **环境备注**：当前父 shell 预设 `NO_AT_BRIDGE=1`；以 `NO_AT_BRIDGE=0 ACCESSIBILITY_ENABLED=1 GTK_MODULES=gail:atk-bridge WEBKIT_DISABLE_DMABUF_RENDERER=1` 启动隔离 `.deb` 二进制（`PID=128670`，`portalPort=41121`，`ipc=0o700`，`sock=0o600`）。
- **`agent-desktop 1.3.1` MCP**：`accessibility: granted`；检出并聚焦主窗口 `GridYard`（`1280×837`，`visible=true`）。但 **`snapshot` 如实记 `Blocked`**（在 WebKitGTK 外层无状态 `filler` 容器处截断：`nodes_observed=4, ref_count=0, subtree_truncated=true`）；**`system-tray` MCP 如实记 `Blocked`**（`dbusmenu GetLayout returned a tree that did not parse`）。
- **直连 `AT-SPI`（`gi.repository.Atspi`）与 `gdbus` 实测**：
  - 主窗口 `frame` 可见、`active/enabled/showing`：**`Pass`**。
  - **6 个导航标签页**逐一点按（`发现与信任` / `传输与群发` / `直连聊天` / `局域网门户` / `备份与偏好` / `设置与诊断`）：6/6 `selected=true`、对应 `heading` 到位、**`safetyWordHits=[]`**（零 `"安全"`）：**`Pass`**。
  - 亮/暗外观切换按钮点击两次成功：**`Pass`**（Rendered CSS 色值变化 AT-SPI 文本树不可见，诚实标 `NotRun`）。
  - 「设置与诊断」→ `动效偏好` combo box：读取 `["跟随系统", "减少动态效果"]` 并点击 `减少动态效果`：**`Pass`**。
  - 「局域网门户」：18 组 4-hex 片段（完整 64-hex 指纹）、6 位 PIN 可见；点击 `临时开启明文 HTTP…` 开关弹出 `alert` 弹窗，**默认焦点 `保持 HTTPS 默认档`（`focused=true`）**、**`确认开启明文 HTTP` 禁用**、零 `"安全"`、**`Esc` 安全关闭**：弹窗 **`Pass`**（**`hasHttpsUrlWithPort: false` / `urlsFound: []`** 如实记 `Partial`——AT-SPI 文本抓取未列出 URL `<span>`，而首轮 `复制` 按钮可见且 `curl -sk https://127.0.0.1:<port>/` 返回 `200 OK`）。
  - DBus `StatusNotifierItem`（`:1.431@/org/ayatana/NotificationItem/tray_icon_tray_app_128670_1`）：`GetLayout -- 0 -1 []` 读出 `["显示主窗口", "退出 GridYard"]`：**`Pass`**。
  - 单实例二开：`secondExitCode=0`（`23.83 ms`），主实例保留：**`Pass`**。
  - `SIGTERM` 停机：`exitCode=0`（`100.15 ms`），`activateSockCleaned=true`，`leftoverProcesses=[]`，`secretsLeakedInStderr=false`，`stderr` 输出 `portal.stopped elapsed_ms=6 tasks=0`：**`Pass`**（测后 `ZERO_GRIDYARD_PROCS`，隔离目录已清理）。

## 5. 文档翻新与全栈最终门禁

- **新增/重写文档**：[README.md](../../README.md)（自适应明暗 `<picture>` Logo、真实状态徽章、架构简图、`T0`–`T4` 诚实矩阵、5 行快速开始、目录与导航、零外链 CDN）、[dev-setup.md](../guides/dev-setup.md)、[build-and-packaging.md](../guides/build-and-packaging.md)、[server-deployment.md](../guides/server-deployment.md)。**链接核查**：`DOC_LINKS_DEAD=[]`、`DOC_LINKS_TARGET=[]`、`DOC_LINKS_EXTERNAL=[]`（不含文档内 `git clone`/`rustup` 命令示例）。

| 门禁 | 结果 | 日志（`target/p1-meta/t015/`） |
| :--- | :--- | :--- |
| 根 7 crate（`fmt` / 4× `clippy -D warnings` / `test` / `deny` / `tree`） | 全 `exit 0` 零警告；raw **`573`** / 去重 **`571 passed / 0 failed / 0 ignored`**（`upload_rss 1.92s`、`core_e2e 4/4`、`t015_dec023 3/3`）；`licenses ok`；零 GUI / 零 `MPL-2.0` | `w4/01..05-*.log`, `w4-fix/02..03-*.log` |
| `apps/web-ui` + `panel_fingerprint.test.mjs` | `typecheck`、`--check-portal`、**`41/41`**（含新 v1.2 负向向量与 UTF-8 校验）、外部 npm 9/9 `MIT` | `w4-fix/06-package-linux.log` |
| `apps/desktop-tauri` | `fmt`、`clippy -D warnings`（0 warnings）、`test` **`13/13`**、`release`（0 warnings）、`cargo-deny`（仅 5 `DEC-014` `MPL-2.0`） | `w4/06..09-*.log`, `w4-fix/04..06-*.log` |
| `scripts/` 与基线卫生 | `py_compile`、`--self-test 5/5`、`render_brand_icons.py --check`、`bash -n`、`GY_DIST_DIR` 检查；`P0-SETUP` 6/6 SHA-256 `mismatches={}`；`FORBIDDEN_DIFF=''`；`replace_owned_state_file` 3 处；零代码 `unsafe` 新增；零 `#[ignore]`；零残留进程 | `w4-fix/01-*.log` + 终端实时核对 |

## 6. 两维度只读审查与收敛结论

- **安全/边界审查**（初始 `0 BLOCKING / 3 MAJOR / 7 MINOR / 6 INFO`）：全部 3 项 `MAJOR` 已修（`generate_sbom.py` 递归下降 SPDX 解析 + 预 SPDX `" / "` 别名 + 扩禁 GUI crate；`desktop-tauri` 复用 `gridyard_core::logging` + 控制字符转义；`JoinRelay` 去冗余直发 + `last_closed_conn_gen`）及 6 项 `MINOR` 已修（`schemas.ts` UTF-8 字节/`\0` 与 4 态 `.refine()`、`state.ts` `Object.hasOwn` 与 `Offering` 守卫、`package_linux.sh` `GY_ONLINE=1`、`CARGO_TERM_COLOR=never`、npm 精确 ID 核对）。
- **架构/规格/文档审查**（初始 `0 BLOCKING / 2 MAJOR / 6 MINOR / 5 INFO`）：全部 2 项 `MAJOR` 已修（文档明示 `typecheck.mjs` 依赖预置 `tsc 7.0.2`；`schemas.ts` 与 `core_dtos.v1_2_ext.json` 对齐 4 态 `linkTierSchema` 与断连不变量）及文档/脚本 `MINOR` 已修（`preface_timeout_ms`、`0600`/`0640`、`GY_LAN_ADDRS` 空白分隔与端口/目录回落、`panel_fingerprint.test.mjs`、`handle_net_event` 注释、`GY_DIST_DIR`）。
- **收敛结论**：**`0 BLOCKING / 0 未修 MAJOR`**（剩余低风险 `INFO`：如 `gridyard-core` `pairing_actor` 已锁定后重复错配仍重发通知、未传 `--check-licenses` 时仅查 npm、`typecheck.mjs` 后续可随授权迁入 `package.json` `devDependencies`）。

## 7. 诚实未覆盖与待办边界

- **未覆盖 / 外部实机门禁**：`P0-A` 校园实网 `NET-01..06`、`P0-B1` 余项（Wayland / KDE / Dolphin / 干净机安装 / `fcitx5` 候选窗与主题色值人工目视）、`P0-B2` Windows、`P0-B3` macOS（`1.x`）、`P0-B4` iOS Safari、`BASE-005`（macOS `ENOTSUP`）、`T3` 桌面端自动接入 `gridyard-server` 协调目录、零代理双浏览器直连门户 E2E（本轮未复跑 `target/p1-meta/t013/browser_e2e_direct.mjs`，但 `portal/` 与 `gridyard-web-portal` 源码本轮零改动）、`Phase 2`（`T1 DCUtR` / `quinn` / `mdns-sd` / `keyring` / `spake2`）。
- **分支纪律**：全部改动保留在 `feat/t015-dec023-packaging-desktop-e2e-and-docs`，**未执行 `git commit / push / merge`**，`main` 未改动。
