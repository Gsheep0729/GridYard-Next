# T-013 交接文档（Linux 端到端真闭环与抛光）

- **任务卡**：[T-013-linux-e2e-integration-and-polish.md](../tasks/active/T-013-linux-e2e-integration-and-polish.md)（只读，正文零改动）
- **分支**：`feat/t013-linux-e2e-integration-and-polish`（自 `main @ 8e411c9` 检出；**零 `commit / push / merge`**，`main` 未改动）
- **隔离环境**：`CARGO_HOME=$PWD/target/phase0/cargo-home`、根工作区 `CARGO_TARGET_DIR=target/p1`、桌面壳 `target/p1-tauri`、工具 `target/phase0/tools/bin/{cargo-deny,license-checker}`、原始日志 `target/p1-meta/t013/`（gitignored）；可用磁盘 `133G`
- **结论**：四波次与两维度只读审查及修复后全量回归全部 `Pass / exit 0`（`0 BLOCKING / 0 未修 MAJOR`），已停手待独立验收合并

## 1. 四波次进度矩阵

| 波次 | 范围 | 状态 | 证据 / 备注 |
| :--- | :--- | :--- | :--- |
| Wave 1 | `gridyard-web-portal` 真嵌入 `apps/web-ui/portal/` + `boot.mode` 对齐 `"http_compat"` + 清理 `"安全"` | `Pass` | `build.mjs` 新增 `--sync-portal` / `--check-portal`（字节级零漂移）；`pages.rs` 切 `"http_compat"`、补 `id="compat-bar"`、`escape_html_attr`、`escape_json_for_script` 与 `compatExpiresAtMs`；`error_catalog.ts` 17 处 `"安全"` 全清（0/0）；`static_hygiene.test.mjs` 防回归；`panel_fingerprint.test.mjs` `6/6` |
| Wave 2 | `CoreCommand` 真接线（`SetCompatPublishMode` + `ExportBackupSummary`） | `Pass` | 穿透 `storage` → `net` / `web-portal` → `core` ↔ `desktop-tauri/ipc.rs`；移除 `observed_sessions` / `observed_chats` 与孤立 `AtomicBool` 占位；`core_dtos.v1.json` 零改动；`t013_wiring.rs` 与 `dto::tests` 覆盖默认值、切换同步、真 SQLite 计数、零秘密与半成品启动告警 |
| Wave 3 | `desktop-tauri` 与 `gridyard-net` 加固 + 零警告 + `.deb` 重打 | `Pass` | `tasks.rs:76` 补 `#[cfg(any(test, feature = "audit-guard"))]`；`activate.sock` 迁入非符号链接 `0o700` `ipc/` 子目录（`0o600` socket + `watch` 取消 + `shutdown()`）；`nav-guard` `on_navigation` 白名单收紧；`pick_files`/`pick_directory` 诚实保持拖放+手输路径；`clippy` 与 `release` **0 warnings**，`.deb`/`ldd`/X11 烟测 `Pass` |
| Wave 4 | 全栈回归、直连双浏览器联调、两维度只读审查 | `Pass` | 根 7 crate 去重 `543/543`、前端 `30/30`、桌面壳 `3/3`、Chrome 142 & Firefox 143 零代理直连 `gy-portal-e2e-harness` 全项 `Pass`；审查发现 `5 MAJOR` 已全部修复并重跑全链路验证 |

## 2. 全栈门禁与测试收据（最终修复后实测）

| 检查项 | 关键指标 | 退出码 / 状态 | 日志 |
| :--- | :--- | :--- | :--- |
| 前端构建与校验 | `build.mjs --sync-portal` + `--check-portal`（字节级零漂移）+ `typecheck.mjs` | `0` / `Pass` | `target/p1-meta/t013/w4/01-webui-final.log` |
| 前端单测与门户脚本 | `node --test apps/web-ui/tests/*.test.mjs crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs`：`30 passed / 0 failed` | `0` / `Pass` | `target/p1-meta/t013/w4/01-webui-final.log` |
| npm 许可核查 | `total=10`：9 个外部依赖全 `MIT`，仅本地包 `gridyard-web-ui@0.1.0` 为 `UNLICENSED` | `0` / `Pass` | `target/p1-meta/t013/w4/npm-licenses-all.json` |
| 根 7 crate 格式与 lint | `cargo fmt --all -- --check`；4× `clippy --all-targets --offline -- -D warnings`（`ws`、`fs-atomic audit-guard`、`net audit-guard`、`web-portal test-util`） | `0` / `Pass` | `target/p1-meta/t013/w4/02-fmt-final.log`、`03{a..d}-*.log` |
| 根 7 crate 测试 | `cargo test --workspace --offline`：raw `545`，去重 **`543 passed / 0 failed / 0 ignored`**（`oracle4_restart` 2 次子进程重复块去重；含 `core` `87+4+1+1`、`fs-atomic` `22+1+5+6+21+3`、`net` `52+27`、`proto` `53+45`、`server` `3+0+7`、`storage` `39+37`、`web-portal` `66+52+1+1 doc`） | `0` / `Pass` | `target/p1-meta/t013/w4/04-test-ws-final2.log` |
| 根 7 crate 许可与依赖树 | `cargo-deny --locked --offline check licenses`：`licenses ok`；`cargo tree`：`TREE_FORBIDDEN hits=[]` | `0` / `Pass` | `target/p1-meta/t013/w4/05-deny-root-final.log`、`06-tree-final.log` |
| 桌面壳门禁与零警告构建 | `fmt --check`、`clippy -D warnings`（**0 warnings**）、`test`（`3/3`）、`release`（**0 warnings**）、`cargo-deny`（`licenses ok`） | `0` / `Pass` | `target/p1-meta/t013/w3-final/0{1..5}-*.log` |
| 直连双浏览器 E2E | `gy-portal-e2e-harness`（release）+ `browser_e2e_direct.mjs`（`zeroProxy=true`）：Chrome 142 与 Firefox 143 均 `Pass` | `0` / `Pass` | `target/p1-meta/t013/w4/browser-e2e-direct-final.log` |
| 基线与卫生 | `P0-SETUP` `BASELINES checked=6 mismatch=0 []`、`FORBIDDEN_EDITS=[]`、`#[ignore]` `0`、残留进程 `NONE` | `0` / `Pass` | 终端实时复核 |

- **“安全”字样清理核查**：`apps/web-ui/shared/error_catalog.ts` `raw=0 / esc=0`（17 处全清）；`crates/gridyard-web-portal/src/index.html` `raw=0 / esc=0`；`apps/web-ui/portal/portal.ts` 与 `crates/gridyard-web-portal/src/panel.js` `raw=0 / esc=1`（仅保留纵深兜底正则 `/\u5b89\u5168/g`）。
- **直连双浏览器分项（Chrome 142 / Firefox 143，零临时代理）**：`fingerprintInitial=Pass`、`fingerprintMismatch=Pass`、`pinLoginAndWs=Pass`（徽章 `"已核验"` / `"实时通道已连接"`）、`streamingUpload=Pass`（`"scaleX(1)"`）、`abortCleanup=Pass`（`partLeftovers=0`、`abortPublished=0`）、`httpCompatBar=Pass`（`bootMode="http_compat"`、倒计时 `"9:58"` / `"9:57"`）、`pinLockout423Reload=Pass`（`"1:00"`）。

## 3. `CoreCommand` 接线、`zenity` 评估与 `.deb`/X11 烟测

- **`SetCompatPublishMode` 与 `ExportBackupSummary` 真接线**：
  - `gridyard-storage`（`backup.rs`、`history.rs`、`lib.rs`）抽取 `export_preferences()` 并新增只读零秘密 `BackupSummary` 与 `HistoryHandle::export_backup_summary()`（不含私钥、`trust_pins.json`）；`core` 在 `BackupSummaryDto` 上叠加运行时 `device_name`/`compat_publish_mode`/`receive_dir` 以兼容既有 `backupManifestSchema`。
  - `gridyard-net`（`api.rs`、`node.rs`、`transfer/meta.rs`、`transfer/receiver.rs`）与 `gridyard-web-portal`（`handle.rs`、`node.rs`、`upload.rs`）默认关闭 `compat_publish_mode=false`（严格走 `publish_with_avoidance` fail-closed）；显式开启 `true` 时走 `publish_compat_journaled`，`NetCommand::SetCompatPublishMode` 携带 `oneshot::Sender<()>` 确认回执与失败回滚 `tracing::error!` 日志。
  - `gridyard-core`（`dto.rs`、`lib.rs`、`runtime.rs`、`runtime/dispatch.rs`）扩展 `CoreCommand::TAGS`（`21` → `23`），保持 `core_dtos.v1.json` 不变；启动时对非空 `interrupted_compat_publishes` 及 `compat_journal_scan_failed=true` 均发送 `CoreEvent::Error(CompatPublishIncomplete)` 且绝不删除用户文件。
  - `crates/gridyard-core/tests/t013_wiring.rs` 验证默认 `false`、与 `PortalHandle` 切换同步、真 SQLite 会话/聊天写入后重启导出计数与零秘密、半成品日志启动告警不删用户文件。
- **`pick_files` / `pick_directory` 与 `zenity` 评估**：本地存在 `/usr/bin/zenity`，但按零未声明 `.deb` 运行时/PATH 依赖与安全边界要求**未**调用外部 `zenity` 子进程；维持纯原生拖放 + 手动绝对路径输入，并在桌面 UI 补齐诚实文案与 Toast 引导（零无说明空点击）。
- **Linux `.deb` 与 X11 烟测（`target/p1-meta/t013/w3-final/06-package-smoke.log`）**：
  - `.deb` 路径：`target/p1-meta/t013/w3/gridyard-desktop_0.1.0_amd64.deb`（`6,837,862 B`，`Installed-Size: 27939`）
  - `.deb` SHA-256：`4583ba1788b000ea0179bc51bbaeaadcab7d31c2287dbc7e845a18030dc16169`
  - 内置二进制 SHA-256：`435c6d3d8d266a4549d5b9341d22cc5413c16be7d613679981d60583370e02f5`（`extractedShaMatch=true`）
  - `ldd` 闭包：`129` 已链接 / `0` 缺失
  - X11 烟测（`DISPLAY=:0`，`dmabufDisabled=true`）：`Pass`；`ipcDirMode="0o700"`、`activateSockMode="0o600"`、`activateSockReadyMs=200.96`；实时 `portalProbe`：`HTTP/1.1 200 OK`、`bootMode="https"`、`hasFingerprint=true`、`hasSafetyWord=false`、`hasEmbeddedStyles=true`；3 进程、`totalRssMiB=471.363`、`totalPssMiB=152.1`；第二实例唤起退出 `0`（`21.16 ms`）；`SIGTERM` 退出 `0`（`31.61 ms`）、`childReapMs=50.27`、`activateSockCleaned=true`、`blockedNavWarnings=false`、`remainingChildren=[]`。
- **关键边界复核**：`replace_owned_state_file()` 生产调用点仍仅 3 处（`compat_journal.rs:209`、`trust.rs:541`、`auth.rs:675`，零新增）；`crates/` 与 `desktop-tauri` 零新增 Rust `unsafe`；无 `tauri.conf.json` 修改（`on_navigation` 通过 `nav-guard` 插件注册，`desktop-tauri` 取消信号用 `tokio::sync::watch` 零新依赖）。

## 4. 两维度只读审查结论与修复收敛

- **安全/权限/边界审查**（`c68bd6a4-607e-49df-a3fa-d5ea1eca2444`）：初审 `0 BLOCKING / 2 MAJOR / 8 MINOR` → 已修清全部 `2 MAJOR` 与多项 `MINOR`。
- **架构/规格/UI-动效审查**（`d3036a7e-0b09-41a5-893b-dc687f0bb848`）：初审 `0 BLOCKING / 3 MAJOR / 7 MINOR` → 已修清全部 `3 MAJOR` 与多项 `MINOR`。
- **已修复明细（均已重跑第 2 节全量回归验证）**：
  1. `nav-guard` `on_navigation`（`main.rs`）：拒绝 userinfo、password、port、`cannot_be_a_base`、无 host 的 `tauri:`，并把 `http`/`https://tauri.localhost` 门控到 `#[cfg(any(target_os = "windows", target_os = "android"))]`（同步更新单测）。
  2. `PublishedButSourceRetained` 契约（`receiver.rs`、`upload.rs`）：接收端遇该码跳过删除 `.part` 并回传 `reason: Some("publish_source_retained")`；门户 HTTP 500 返回诚实文案 `"文件已写入目标目录，但临时文件未能移除，请人工核查"`。
  3. 启动/停机竞态（`ipc.rs`、`main.rs`）：`activate_listener` 与 `event_forward_task` 改用 `std::sync::Mutex`（不跨 `.await` 持锁）并在 `setup()` 同步赋值后再起信号监听任务。
  4. WS `upload_completed` 覆盖非原子提示（`portal.ts` + `--sync-portal`）：增加 `lastCompatUploadKey` 防护，阻止后到的 WS 事件覆盖 `#upload-status` 中的 `non_atomic_warning`。
  5. `SetCompatPublishMode` 同步与回滚（`api.rs`、`node.rs`、`dispatch.rs`）：增加 `oneshot::Sender<()>` 回执，应用与回滚均等待确认并记录 `tracing::error!`。
  6. 附加 `MINOR` 加固：`pages.rs` 新增 `escape_json_for_script`（转义 `<`、`>`、`&`、U+2028/U+2029）并将无 JS `COMPAT_BAR` 链接改为 `"切回 HTTPS（关闭兼容档请在桌面端操作）"`；`runtime.rs` 在 `compat_journal_scan_failed=true` 时发射 `CompatPublishIncomplete` 告警；`host.rs` 对 `HOSTNAME`/`COMPUTERNAME` 截断 64 字符；`single_instance.rs` 的 `socket_path_for_connect` 校验 `(mode & 0o077) == 0` 与 `is_socket()`。
- **诚实说明 — 任务卡 §4 文件名微差与未修低优先级 `MINOR`**：
  - `crates/gridyard-net/src/api.rs`（§4 字面列 `node.rs`/`transfer/`）、`crates/gridyard-storage/src/backup.rs` 与 `lib.rs`（§4 字面列 `history.rs`）因 `NetCommand` 与 `BackupSummary` 归属需要做了最小结构性修改，零越界触及任何只读禁区。
  - 未修低优先级 `MINOR`：`ipc::set_compat_publish_mode` 作为薄转发兼容命令保留（前端 `bridge.ts` 已走 `core_command`）；`single_instance.rs` 的 `ensure_private_ipc_dir` 未额外交验 `meta.uid()`（纯 `#![forbid(unsafe_code)]` 路径操作）及历史 `accept()` 瞬态报错直接退出分支；进行中传输/上传在进入发布门前采样一次 `compat_publish_mode`；JS 启动后移除 SSR `id="compat-bar"` 并由 `#compat-banner` 接管倒计时（无 JS 保留 SSR 条）。

## 5. 诚实未覆盖项（本卡不伪装完成）

- **外部实机/实网 GA 门禁**：`P0-B2`（Windows）、`P0-B3`（macOS `1.x`）、`P0-B4`（iOS Safari）、`P0-A`（校园实网 `NET-01..06`）、`P0-B1` 余项（Wayland / KDE / Dolphin / 干净机安装 / 人工中文 IME 与视觉审查 / GTK 窗口内拖拽自动化）。
- **后续工程阶段**：独立全仓总审计 #1、`Phase 2`（`T1 DCUtR` / `quinn` / `mdns-sd` / `keyring` / `spake2`）、`gridyard-server` 节点公钥 PoP 升级。
