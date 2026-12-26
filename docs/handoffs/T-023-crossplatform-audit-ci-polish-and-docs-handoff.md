# T-023 跨平台可移植性硬化、CI 修绿、全链路 E2E、视觉微抛光与文档总同步交接单（执行单 #8）

- **日期**：2026-12-25
- **分支 / 基线**：`feat/t023-crossplatform-hardening-ci-e2e-and-docs`（切自干净 `main @ ae387bc`，`HEAD=ae387bc`；未执行 `git commit`/`push`/`merge`/`rebase`）
- **总体结论**：**`Pass`**（Stage A–D 全部闭环，`ws_limits` 30/30，`t023_full_journey` 4/4，根 + 桌面 + 前端全离线门禁全绿，T-022 全部 4 项视觉 MINOR 已闭环且复评 `0 BLOCKING / 0 MAJOR`，双发行物零警告复打与隔离冒烟全 `Pass`，红线 `git diff --stat` 为空）

## 1. 分阶段执行矩阵与验证收据

### Stage A — 跨平台可移植性硬化 + CI/Release 修绿 + `ws_limits` 根治 + 4 项视觉 MINOR：`Pass`
- **环境与交叉目标**：`rustup target list --installed` 仅 `x86_64-unknown-linux-gnu`（未擅自联网安装交叉工具链；非 Linux 目标 `cargo check` 如实标 `NotRun`）。
- **跨平台静态可移植性修复（7 处真实缺陷 / 8 文件，零新增依赖，保留 `#![forbid(unsafe_code)]`）**：
  1. `apps/desktop-tauri/src-tauri/src/single_instance.rs`：`cancel_tx: watch::Sender<bool>` 由 `#[cfg(unix)]` 扩为 `#[cfg(any(unix, windows))]`（修复 Windows 编译阻断）。
  2. `apps/desktop-tauri/src-tauri/src/tray.rs`：`use std::process::Command;` 补 `#[cfg(target_os = "linux")]`（消除 Win/macOS `clippy -D warnings` 未使用导入）。
  3. `apps/desktop-tauri/src-tauri/src/host.rs`：`parse_windows_ipconfig_addrs` 与 `parse_macos_ifconfig_addrs` 由 `#[cfg(any(target_os = ..., test))]` 收紧为 `#[cfg(test)]`（消除 Win/macOS `dead_code`）。
  4. `apps/desktop-tauri/src-tauri/src/ipc.rs`：新增纯安全 `simplify_windows_verbatim_path`（仅对 `open_receive_dir` 的 `#[cfg(windows)]` 生效，去 `\\?\` 与 `\\?\UNC\`，保留超 248 字符长路径与含 `..`/`\0` 原路径）并补单测（`reveal_item_in_dir` 已核验 `tauri-plugin-opener 2.7.3` 内部调 `dunce::simplified`）。
  5. `crates/gridyard-core/src/wave2.rs`：`safe_rel_parent` 跨平台拒绝 `\`；抽离 `is_strictly_inside_canonical_dir` 与 `is_strictly_inside_windows_str`（`#[cfg(any(windows, test))]` 处理 `\\?\`、`\\?\UNC\`、大小写无关与 `/` `\` 混用边界）并补单测。
  6. `crates/gridyard-core/tests/t022_wave2.rs`：`b4_b18_degraded_history_returns_empty_page_and_error` 补 `#[cfg(unix)]`（依赖 Unix `chmod 0o555`；`t014_core_regressions.rs` 同类测试已有 `#[cfg(unix)]`，未改）。
  7. `scripts/package_windows.ps1` 与 `scripts/package_macos.sh`：默认覆盖 `CARGO_NET_OFFLINE=false`（保留调用方显式覆写）；`package_windows.ps1` 修复 PowerShell `tests\*.test.mjs` 不展开问题（改 `Get-ChildItem -Filter *.test.mjs`）。
- **传递依赖条件编译审计（只读核查 `target/phase0/cargo-home`）**：
  - `notify-rust 4.18.2`：`zbus 5` 仅限 `cfg(all(unix, not(target_os = "macos")))`；macOS 走 `mac-notification-sys`；Windows 走 `tauri-winrt-notification`。
  - `tauri-plugin-notification 2.8.1`：`zbus 5` 仅限 Linux/BSD；`notify-rust 4.18` 覆盖桌面四端。
  - `tauri-plugin-opener 2.7.3`：`zbus 5.9` 仅限 Linux/BSD；macOS 走 `objc2-app-kit`；Windows 走 `windows 0.62`。
  - 业务 crate 与桌面壳零无 `#[cfg]` 泄漏 `zbus` 或 `std::os::unix` 到 Win/macOS。
- **CI / Release 工作流修绿（未触碰 `capabilities/default.json` 与任何许可规则）**：
  - `.github/workflows/ci.yml`：顶层 `env` 显式设置 `CARGO_NET_OFFLINE: "false"`；新增统一 SBOM 门禁（`python3 -I scripts/generate_sbom.py --online --output target/ci-sbom.json --check-licenses`）；根 workspace 增零 GUI `cargo tree` 断言；新增 Linux 专属单一 `zbus 5.x` 断言。
  - `.github/workflows/release.yml`：顶层 `env` 显式设置 `CARGO_NET_OFFLINE: "false"`；`package-linux` 增单一 `zbus 5.x` 断言。
  - 验证：`bash -n` 三脚本 + `package_macos.sh --dry-run` + Python `yaml.safe_load` → `YAML_OK`（exit `0`）。
- **根治 `ws_limits` 偶发 TLS `UnexpectedEof`**：
  - **根因**：`crates/gridyard-web-portal/src/ws.rs` 中 `send_frame` 在写入前遇 `generation.changed()` / `shutdown` 直接返回 `false`，`run_session` 直接 `return` 跳过了 `Close(1008)`/`Close(1001)` 优雅关闭帧并丢弃 `TlsStream`；同时 `tests/ws_limits/mod.rs::upload_small` 重复添加了 `Content-Length` 头。
  - **修复**：引入 `SendOutcome { Sent, AbortedBeforeWrite { shutdown }, StreamTornDown }`（写入前中断优雅发 Close 帧；写入中取消仍立即拆除，严守 `AGENTS.md §2.3`）；移除重复 `Content-Length` 并保留 `rejected_ws_handshake` 的 `let mut headers`；在 `revoke_all_sessions()` 前确定性排空 `upload_completed` WS 事件。
  - **验证**：终局 `ws_limits_full_flow_redacts_logs_and_error_responses` 连跑 **30/30**（15 次 `--test-threads=1` + 15 次默认多线程）+ 全量 `tls_security` 53/53 全 `PASS`（`WS_LIMITS_PASS=30/30`，exit `0`）。
- **收口 `T-022` 4 项非阻断视觉 MINOR**：
  1. 桌面 `760×540` `FilesView` 搜索框与「搜索」按钮换行：`FilesView.tsx` + `desktop/styles.css` 新增 `.gy-files-search-group`（`flex-wrap: nowrap; min-width: 0`）与 `.gy-files-search-btn`（等高 `--gy-input-height`），`@media (max-width: 959px)` 改为整组 `flex: 1 1 100%`。
  2. 门户 `390×844` 触控高度：`.gy-btn-compact` 与 `.bar button` 显式保障 `min-height: var(--gy-touch-min)`（44px）。
  3. 门户 `390×844` 边框灰度层次：纯 Layer 2/3 Token（`--gy-border-subtle` 容器 → `--gy-status-unknown-border` 控件静息态 → `--gy-border-strong` 悬停 → `--gy-border-focus` 焦点），禁用按钮改高对比中性灰底。
  4. 门户 `390×844` 文案温和化：`portal/index.html` 与 `portal/portal.ts` 将 `DER SHA-256` 改为「证书指纹（SHA-256）」/「文件校验码（SHA-256）」，经 `build.mjs --sync-portal` 同步至 `crates/gridyard-web-portal/src/{index.html,panel.js}`，保留完整 64-hex 核对与「本地桌面端即本次 Web 互传终点」，零出现「安全」。

### Stage B — `t023_full_journey` E2E 与全仓安全卫生扫描：`Pass`
- **新建 `crates/gridyard-core/tests/t023_full_journey.rs`**（未改 `core_e2e.rs` 与既有 `core_dtos.*.json`），**4/4 pass**（约 `3.02s`）：
  1. `b1_b2_b3_b14_discovery_inquiry_alias_and_presence_refresh`：覆盖 `B1` 发现与 `RescanPeers`、`B2` 单播询问及 `invalid_address`/`discovery_unavailable`、`B3` 信任别名与 `peers_cache v2` 重启持久化、`B14` 离线/禁发现静默刷新不冒充 `"online"`。
  2. `b11_b4_b18_b16_full_journey_preserves_disk_and_delivery_state`：覆盖 `B11` 14 键偏好与拒写 `http_compat_enabled`/未知键（`ProtocolViolation`）、`B4` 分页时间线/最近会话/未读水位（直查 SQLite 断言 `delivery_state` 保持 `Delivered` 不变）、`B18` 接收索引/失效灰态/只删 `transfer_items` 行（断言磁盘文件字节与父 `transfer_sessions` 完好）、`B16` 反斜杠逃逸/发送方向/缺失项/符号链接逃逸拒绝。
  3. `b7_portal_start_stop_cleans_stalled_part_within_500ms`：真实启门户 → 开兼容 HTTP → `POST /pin` + 挂起上传产生 `.part.*` → `Stop` 后 **`≤ 500 ms`** 清理干净且 `portal_handle()` 归空。
  4. `b9_relay_host_gyr1_invite_and_dec016_chat_forbidden`：宿主显式启停中继 → 签发双角色 `GYR1-` 无填充 6 字段邀请 → 双端经中继建链（`Tier2PeerRelay`）→ 端点侧 `SendChat` 拒返 `ChatRelayForbidden`（`DEC-016`）。
- **静态安全与工程卫生扫描**（117 份生产 `.rs` 文件，排除 `tests/` 与 `#[cfg(test)]`）：
  - `UNSAFE_OUTSIDE_FS_ATOMIC`：**`0`**
  - `B18_REMOVE_CALLS`（`wave2.rs` / `wave2_handlers.rs` / `wave2_queries.rs`）：**`0`**
  - `REPLACE_OWNED_STATE_FILE_CALLERS`：**`4`**（定义 `fs-atomic/src/lib.rs:752` + 严格 3 处应用自有状态文件：`compat_journal.rs:263`、`trust.rs:541`、`auth.rs:675`）
  - 生产 `unwrap(` / `expect(` / `panic!(`：**`0`**（脚本输出 6 行均为 `testutil.rs` 或 `#[cfg(all(test, unix))] mod tests`）
  - 日志/Toast 秘密泄漏（`main.rs` / `ipc.rs` / `wave2.rs` / `apps/web-ui/desktop/`）：**`0`**（脚本输出 1 行为 `main.rs:947` 单测验证脱敏）
- **独立只读安全/可移植性复核子代理（`760919d4-886b-4356-bd29-fe75b3dba9e1`）**：**`PASS with minor findings`**（0 阻断、0 活跃秘密泄漏、0 `ws.rs` 半帧取消安全回退；低优纵深防御建议：`logging.rs::redact` 增裸 `GYR1-` 与 `ticket_id`/`invite_code` 字段名，`ipc.rs` `\\?\UNC\` 分支补长度/段数守卫，`ci.yml` 零 GUI `cargo tree` 可补 `--locked`）。

### Stage C — 对外与切机文档总同步：`Pass`
- 已同步 4 份白名单文档（零改 `AGENTS.md` / `docs/specs/*` / `THIRD_PARTY_NOTICES.md` / `docs/decisions/*`）：
  1. `README.md`：`docs/specs` `v1.3`（`02` 保持 `v1.1`）、`DEC-001`–`027`、Wave 1+2 功能、`75/75` 前端、单一 `zbus v5.19.0`、`platform/*` 先 `git merge main` 提示。
  2. `docs/guides/build-and-packaging.md`：补 Wave 2 三新依赖与单一 `zbus 5.x` 校验、Linux D-Bus 运行时降级说明、`CARGO_NET_OFFLINE=false` 说明及 `T-022/T-023` `.deb` 复核命令。
  3. `docs/tasks/active/T-017-cross-platform-bringup-and-ui-polish.md`：仅顶部与 §3 注记轨道 B 已由 `T-017`–`T-022` 完成合入 `main`，轨道 A 全部验收项完好保留。
  4. `docs/handoffs/2026-12-25-cross-platform-switch-handoff.md`：更新 `main` 锚点、`T-023` 跨平台修复与产物摘要，§3 首条动作补 `git merge main`。

### Stage D — 全栈门禁 / 终局三视口复评 / 双发行物复打冒烟：`Pass`
- **根 7 crate 离线门禁**（`CARGO_HOME="$PWD/target/phase0/cargo-home"`）：
  - `cargo fmt --all -- --check`：`PASS`（exit `0`）
  - `cargo clippy --workspace --all-targets --offline -- -D warnings`：`PASS`（exit `0`）
  - 3 组 feature clippy（`gridyard-fs-atomic --features audit-guard`、`gridyard-net --features audit-guard`、`gridyard-web-portal --features test-util`）：全 `PASS`
  - `cargo-deny --offline --locked check licenses`：`licenses ok`
  - `cargo tree --offline -e normal`：`ROOT_TREE_ZERO_GUI_OK`
  - `cargo test --workspace --offline`：全 `PASS`（含 `gridyard-core` 91 unit + 4 `t023_full_journey` + 6 `t022_wave2` + 4 `core_e2e` + `oracle4_restart` + `t013` + `t014` + `t015` + `t019`）
  - `ws_limits` 30 连跑：`WS_LIMITS_PASS=30/30`（exit `0`）
- **桌面壳离线门禁**：`cargo fmt -- --check`、`cargo clippy --all-targets --offline -- -D warnings`、`cargo test --offline` **19/19 pass**、`cargo tree --offline --locked -i zbus` = **单一 `zbus v5.19.0`**、`cargo-deny --offline --locked check licenses` = `licenses ok`。
- **前端与门户门禁**：`typecheck.mjs && build.mjs --check-portal && node --test` → **`75/75 pass`**（exit `0`，**G1–G14 = `0`**）。
- **基线校验**：`P0-SETUP.py` `BASELINES` **`6/6`** 全匹配。
- **终局三视口截图与独立只读视觉复评**（主会话零读 PNG；`target/p1-meta/t023/screenshots/` **25/25** 张，`verify_shots.py` `ok=true, issues=[]`；复评子代理 `49419d3d-6e9b-4581-a197-3e1224e55afc`）：
  - **T-022 遗留 4 项 MINOR 核验**：**`4 / 4 Closed`**（`760×540` `FilesView` 搜索框+「搜索」同行等高；门户 44px 触控高度、三档边框灰度层次与中性禁用态、温和指纹文案均闭环）。
  - **总计**：桌面（`1280×800` + `760×540`，22 图）**`BLOCKING=0 / MAJOR=0 / MINOR=3`**；门户（`390×844`，3 图）**`BLOCKING=0 / MAJOR=0 / MINOR=2`**（零回归）。
  - 其余 5 项新发现纯观感 MINOR（本轮白名单限 4 项未扩改，留后续体验迭代）：
    1. `desktop-1280-settings-light.png`：续传配额以原始字节（`10737418240`）输入，建议后续改为 GiB/MiB。
    2. `desktop-{1280,760}-files-*.png`：门户运行时「更改目录」禁用原因仅在 hover `title`，触控/窄窗建议补行内说明。
    3. `desktop-1280-settings-relay-dark.png`：签发邀请行隐藏密文后中间留白，建议补「已生成，为防旁观不回显」。
    4. `portal-390-*.png`：顶部提示条「一期不支持浏览器断点续传」建议改为「当前版本不支持浏览器断点续传」。
    5. `portal-390-locked-60s.png`：锁定横幅「当前会话令牌已作废轮换」建议改为更口语化提示（另注：`desktop/components.tsx:152` 存在未渲染的默认 prop 文案 `DER SHA-256`）。
- **双发行物复打与隔离冒烟**（零警告）：
  - `target/dist/linux/gridyard-server`：**`4,418,392 B`**，SHA-256 **`1468db2d4e172b826833430fbe44f5240cd9bc7312d86a8202bba915854f5023`**（`1468db2d4e17`）。
  - `target/dist/linux/gridyard-desktop_0.1.0_amd64.deb`：**`8,582,140 B`**，SHA-256 **`0454eb6ee74eb2798dce14e01f36c45392632d981b5e9eb4a6269e0b3aa1b26d`**（`0454eb6ee74e`）；二进制 SHA-256 `3ea53aada4aaebdd6e61d7c52d19d9d8179a243a956b5cbc365e07988c2d4bf0`（`extractedShaMatch=true`）；`ldd` **`127` 已链 / `0` 缺**；4 图标全 `Pass`；4 合规文档全 `Pass`（`docDirMode=0o755`）。
  - `target/dist/linux/sbom.json`：**`128,700 B`**，SHA-256 **`65f8a6cd7450a311b882608487c16828ebf97bca57d0a1988e617c4ef1bcc49b`**（`corePackages=164/157 ext`, `tauriPackages=509/502 ext`, `npmChecked=10`, `status=Pass`）。
  - `bash target/p1-meta/t023/smoke.sh` → **`ok: true`**：`activate.sock` **`0o600`**、`ipc/` **`0o700`**、单实例二开 exit `0`（`103ms`）、`SIGTERM` exit `0`（`24ms`）、残留进程 **`0`**、stderr 零秘密泄漏（未触碰宿主机用户原有实例）。

### DESLOP_REVIEW 自检回执
- 视口截图核验：1280×800 [Pass]（`0B/0M`） | 760×540 [Pass]（`0B/0M`，`FilesView` 搜索行修复确认） | 门户 390×844 [Pass]（`0B/0M/2m`，T-022 遗留 3/3 关闭）
- 文案/术语（G1–G3, G9–G10, G14，无“安全”，G2 允许 `/`）：Pass（全仓 G1–G14=0，固定声明与完整 64-hex 核对完好）
- 视觉/Token/图标（G4–G6, G13，单主按钮）：Pass
- 层级/行为（G7–G8, G11–G12，指纹默认折叠，离线不锁死）：Pass
- 文件管理 B18 专项：Pass（无主填充按钮、仅删记录不删硬盘文件）
- 回写 `DESIGN.md` §6 Anti-Patterns 条目：无新增（本轮 4 项均沿既有条目收口）

## 2. 未覆盖 / Blocked / NotRun（诚实五态）
- **Windows 实机（`P0-B2` / `P0-M2`）**、`windows-latest` CI 实跑：**`NotRun` / `Blocked`**（本机仅 Linux 宿主，未装 Windows 交叉工具链）。
- **macOS 实机（`P0-B3` / `P0-M2`，`1.x`）**、`macos-latest` CI 实跑：**`NotRun` / `Blocked`**。
- **交叉目标 `cargo check`**：**`NotRun`**（`rustup target list --installed` 仅 `x86_64-unknown-linux-gnu`）。
- **校园实网（`P0-A` `NET-01..06`）**、**iOS Safari（`P0-B4`）**、**`dpkg -i` 安装/卸载全流程**：**`NotRun` / `Blocked`**。

## 3. 红线核验与建议提交说明
- `git branch --show-current` = `feat/t023-crossplatform-hardening-ci-e2e-and-docs`；`git log -1 --oneline` = `ae387bc`（未执行 `commit`/`push`/`merge`/`rebase`）。
- 红线 `git diff --stat` 全部为空（含 `AGENTS.md`、`DECISION-REGISTER.md`、`docs/specs/*`、`THIRD_PARTY_NOTICES.md`、`P0-SETUP.py`、`error_code.rs`、`error_catalog.ts`、`core_dtos.*.json`、`core_e2e.rs`、`tests/e2e-oracle/`、`desktop-tauri/src-tauri/Cargo.{toml,lock}`、`capabilities/default.json`、`deny.toml`、`package*.json`、`docs/STATUS.md` §2/§3）。
- **建议总控验收提交说明**：`fix(release): T-023 cross-platform hardening, CI offline override, ws_limits fix, 4 UI MINORs, full-journey E2E, and docs sync`
