# 任务卡 T-013（Linux 端到端真闭环与抛光）：门户真嵌入 + `CoreCommand` 真接线 + Tauri 宿主加固与零警告

- **任务编号**：`T-013`（Linux 产品级闭环收口卡，逐波落盘检查点）
- **签发日期**：`2026-12-23`
- **基准分支**：`main`（合并 `T-012` 并完成 `ADR-001` v1.5 / `THIRD_PARTY_NOTICES.md` v1.4 同步后）
- **目标特性分支**：`feat/t013-linux-e2e-integration-and-polish`
- **对应交接路径**：`docs/handoffs/T-013-handoff.md`

---

## 1. 任务目标与全局作用

- **本步做什么**：清零 `T-012` 合入后遗留的全部 Linux 跨层“最后一公里”断点，让 **Linux 单机桌面端 + 内嵌 Web 门户 + 核心 7 crate 达到真正零代理、零占位、零警告的端到端闭环**（为后续**独立全仓总审计 #1** 与外部跨平台验收扫清实现欠账）：
  1. **Wave 1 — `gridyard-web-portal` 切换嵌入构建后 `apps/web-ui/portal/` + `boot.mode` 对齐 + 源头清理 `"安全"`**：彻底告别临时本地代理与旧 `panel.js` 尾点问题；
  2. **Wave 2 — `CoreCommand` 真接线（`SetCompatPublishMode` + `ExportBackupSummary`）**：把兼容发布模式真接入 `gridyard-fs-atomic::publish_compat_journaled`，把零秘密备份导出真接入 `gridyard-storage::HistoryHandle`（替代 `AppState` 内存占位）；
  3. **Wave 3 — `apps/desktop-tauri` 与 `gridyard-net` 宿主加固与零警告**：`tasks.rs:76` 消警、`activate.sock` 迁入 `0o700` 目录 + 取消令牌、显式 `on_navigation` 白名单、评估 `pick_files`/`pick_directory`（零新依赖或诚实保持拖放）、重打 `.deb`；
  4. **Wave 4 — Linux 全栈回归 + 直连双浏览器联调 + 桌面端启动流实测 + 两维度只读审查 → 硬门停机**。
- **诚实边界（本卡不伪装完成）**：外部实机/校园实网门禁（`P0-B2` Windows、`P0-B3` macOS `1.x`、`P0-B4` iOS Safari、`P0-A` 校园实网 `NET-01..06`、`P0-B1` Wayland/KDE/Dolphin/干净机与人工 IME/视觉）、`Phase 2`（`T1 DCUtR` / `quinn` / `mdns-sd` / `keyring` / `spake2`）、`gridyard-server` 节点公钥 PoP 升级，以及独立全仓总审计 #1 均留待本卡收口后推进。

---

## 2. 分支、离线约束、编排自由度与只读禁区

1. **分支与禁提交红线**：从 `main` 创建并切换到 `feat/t013-linux-e2e-integration-and-polish`；**严禁改动 `main`，严禁执行 `git commit / push / merge`**。
2. **编排自由度**：不写死子智能体派发方式、数量、并发上限或模型选择——请按当前 harness 自由采用“主控 + 子智能体”并行或按序推进；仅守住“同一文件/目录同一时刻单写入者”与“直接核查磁盘实证和退出码”。
3. **100% 离线、零新增外部依赖**：Rust（`CARGO_HOME=$PWD/target/phase0/cargo-home`、`CARGO_TARGET_DIR=target/p1`、Tauri `target/p1-tauri`）与 `apps/web-ui`（现有 `node_modules/` 与离线 `tsc 7.0.2`）**严禁联网安装新 crate 或新 npm 包**；根核心 workspace 继续严守零 GUI、零 `MPL-2.0`、`#![forbid(unsafe_code)]`（仅 `gridyard-fs-atomic` 例外）；`replace_owned_state_file()` 严禁新增调用点。
4. **只读禁区**：**严禁修改** `AGENTS.md`、`docs/decisions/`、`docs/adr/`、`docs/specs/`、`docs/phase0/`、`docs/reviews/`、`docs/tasks/`、`tests/e2e-oracle/`、`THIRD_PARTY_NOTICES.md`、根 `deny.toml`、`apps/desktop-tauri/src-tauri/deny.toml`、`crates/gridyard-core/tests/fixtures/core_dtos.v1.json`（保持 v1.1 既有契约不变，新增命令写新测试或增量夹具）、`crates/gridyard-core/tests/core_e2e.rs` 与旧仓。确保 `P0-SETUP` 6/6 基线 SHA-256 零变动。
5. **检查点与磁盘红线**：每波收口更新 `docs/handoffs/T-013-handoff.md`；可用磁盘 `< 10 GiB` 停建报警；原始日志放入 `target/p1-meta/t013/`（gitignored）。

---

## 3. 精简必读指针（≤5 个入口）

1. [docs/STATUS.md](../../STATUS.md)
2. [docs/handoffs/T-012-handoff.md](../../handoffs/T-012-handoff.md)（§4 残留清单与门禁基线）
3. [crates/gridyard-web-portal/src/pages.rs](../../../crates/gridyard-web-portal/src/pages.rs) & [routes.rs](../../../crates/gridyard-web-portal/src/routes.rs)
4. [crates/gridyard-core/src/dto.rs](../../../crates/gridyard-core/src/dto.rs) & [crates/gridyard-storage/src/history.rs](../../../crates/gridyard-storage/src/history.rs)
5. [apps/desktop-tauri/src-tauri/src/main.rs](../../../apps/desktop-tauri/src-tauri/src/main.rs) & [ipc.rs](../../../apps/desktop-tauri/src-tauri/src/ipc.rs) & [single_instance.rs](../../../apps/desktop-tauri/src-tauri/src/single_instance.rs)

---

## 4. 允许修改白名单

- `apps/web-ui/`（`scripts/build.mjs`、`shared/error_catalog.ts`、`shared/schemas*.ts`、`desktop/`、`portal/`、`tests/`；禁改 `package.json`/`package-lock.json`）
- `crates/gridyard-web-portal/`（`src/{pages.rs,routes.rs,upload.rs,index.html,panel.js,...}` 及对应测试；确保干净检出 `cargo test` 零外部 `dist/` 依赖）
- `crates/gridyard-net/src/tasks.rs`（仅第 76 行 `#[cfg(any(test, feature = "audit-guard"))]` 消警）
- `crates/gridyard-net/src/transfer/` 与 `crates/gridyard-net/src/node.rs`（仅穿透兼容发布模式开关至 `meta.rs` 接收端落盘，严禁弱化默认 fail-closed 行为！）
- `crates/gridyard-storage/src/history.rs`（仅增只读零秘密业务摘要导出方法，严禁触及私钥或 `trust_pins.json`！）
- `crates/gridyard-core/src/` 与 `crates/gridyard-core/tests/`（禁改 `core_e2e.rs` 与既有 `fixtures/core_dtos.v1.json`；新增 `SetCompatPublishMode` / `ExportBackupSummary` 及集成测试）
- `apps/desktop-tauri/src-tauri/src/`（`main.rs`、`ipc.rs`、`single_instance.rs`、`host.rs` 等；禁改 `Cargo.toml`/`Cargo.lock`/`deny.toml`）
- `docs/handoffs/T-013-handoff.md`（新建，≤160 行）
- `docs/STATUS.md`（仅顶部写入者置`空闲`与 §1.3 索引追加；严禁改 §2/§3）

---

## 5. 四波次实施清单

1. **Wave 1 — `gridyard-web-portal` 真嵌入 `apps/web-ui/portal/` + `boot.mode` 统一 + 清理 `"安全"`**：
   - 改造 `apps/web-ui/scripts/build.mjs` 新增 `--sync-portal` 与 `--check-portal`：构建 `dist/portal/` 后将无外链自包含门户资产同步写入仓库追踪的 `crates/gridyard-web-portal/src/{index.html,panel.js}`（保持 `cargo test` 干净检出零依赖 `apps/web-ui/dist/`，且 `--check-portal` 保证字节级零漂移！）；
   - 更新 `crates/gridyard-web-portal/src/pages.rs:61`（`"http"` → `"http_compat"`），检查并同步 `routes.rs` 与门户现有测试（确保 HTTP 分支渲染 `id="compat-bar"`、淘汰旧 `panel.js` 子协议尾点 bug）；
   - 源头改写 `apps/web-ui/shared/error_catalog.ts` 内 17 处 `"安全"` 字样（改为精准技术描述如“已校验/受保护/未篡改”，保留错误码枚举与语义不变），并加静态测试防回归（门户运行期 `scrubCopy` 可保留作纵深兜底）；
   - 写入 Wave 1 检查点。
2. **Wave 2 — `CoreCommand` 真接线（`SetCompatPublishMode` + `ExportBackupSummary`）**：
   - `gridyard-storage/src/history.rs`：新增只读零秘密导出摘要 API（输出真实持久化会话计数、聊天计数、版本与导出时间戳；天然排除本机私钥、身份密钥与 `trust_pins.json`，配单元测试校验零秘密字段）；
   - `gridyard-net/src/transfer/meta.rs` & `gridyard-web-portal/src/upload.rs`：新增默认关闭的兼容发布模式运行时开关（`false` 时严格走 `publish_with_avoidance` 且保持 `DiskPublishUnsupportedFs` fail-closed；显式开启 `true` 时走 `gridyard-fs-atomic::publish_compat_journaled` 并在结果/事件携带非原子提示与半成品告警）；
   - `gridyard-core`：在 `CoreCommand` 新增 `SetCompatPublishMode { enabled: bool }` 与 `ExportBackupSummary`（含返回摘要的回执通道或 `CoreEvent` 映射，保持既有 `core_dtos.v1.json` 兼容），更新 `runtime.rs` / `dto.rs` 与集成测试（覆盖默认关闭 fail-closed、显式切换、真 DB 写入后导出的计数与零秘密断言）；
   - 同步更新 `apps/web-ui/shared/schemas.ts`、`apps/web-ui/desktop/`（移除 `SettingsView` 中“待核心接线”旧注释）、`apps/desktop-tauri/src-tauri/src/ipc.rs`（移除 `observed_sessions`/`observed_chats` 与孤立 `AtomicBool` 占位，改为真实调用 `CoreCommand`！）；
   - 写入 Wave 2 检查点。
3. **Wave 3 — `apps/desktop-tauri` 与 `gridyard-net` 加固 + 零警告 + `.deb` 重打**：
   - `crates/gridyard-net/src/tasks.rs:76` 补 `#[cfg(any(test, feature = "audit-guard"))]`，验证 `desktop-tauri` `clippy` 与 `release` **零警告**；
   - `apps/desktop-tauri/src-tauri/src/single_instance.rs`：将 `activate.sock` 迁入 `0o700` 专属子目录（消除 `bind`→`chmod 0o600` TOCTOU 窗口，先确保目录权限 `0o700` 再 bind），为 `accept` 循环与 `main.rs:258` `core_events` 转发任务接入 `CancellationToken` 有界退出；
   - `apps/desktop-tauri/src-tauri/src/main.rs`：在 WebView 构建处附加显式 `on_navigation` 白名单（仅放行桌面本地资产 origin，阻断任何外部 URL 或非预期协议跳转），更新文件注释；
   - `pick_files`/`pick_directory`：在零新增未缓存依赖的前提下评估是否可用系统现有工具；若维持纯原生拖放方案，则在桌面 UI 清晰诚实引导拖放操作（不留无说明空点击）；
   - 重打 Linux `.deb` 并执行 `ldd` 闭包核查与 X11 启动/单实例唤起/`SIGTERM` 烟测（记录新 SHA 与指标）。
4. **Wave 4 — 全栈回归、直连双浏览器联调、两维度只读审查 → 硬门停机**：
   - 串行跑通：① 根 7 crate `fmt` / `clippy --workspace --all-targets --offline -- -D warnings` / `audit-guard` & `test-util` clippy / `cargo test --workspace --offline`（0 fail / 0 ignored）/ `cargo-deny licenses ok` / `cargo tree` 零 GUI 与零 `MPL-2.0`；② `apps/web-ui` `typecheck` / `build --check-portal`（零漂移）/ `node --test` / `license-checker`（9/9 `MIT`）/ **Chrome 142 + Firefox 143 直连真实 `gridyard-web-portal`（零临时本地代理！）** 全流程核验（指纹首屏、零“安全”、错配禁用、核验+PIN→`已核验`+WS、上传 `scaleX(1)`+磁盘哈希、中途取消零 `.part`、HTTP `http_compat` `id="compat-bar"` 倒计时、401→423 60s 锁跨刷新）；③ `apps/desktop-tauri` `fmt` / **零警告** `clippy -D warnings` / **零警告** `release` / `cargo-deny` / `.deb` / X11 烟测 + 启动期真实 IPC/门户状态验证（若 GTK 内部鼠标拖拽/IME 无法自动化，诚实记 `Blocked`/`NotRun`）；④ `P0-SETUP` 6/6 基线 SHA-256 零变动与零残留进程检查；
   - 两维度只读审查（安全/边界；架构/规格/UI-动效），收敛至 `0 BLOCKING / 0 未修 MAJOR`；定稿 `docs/handoffs/T-013-handoff.md` 与 `docs/STATUS.md`，停手汇报。

---

## 6. 量化验收标准

- `crates/gridyard-web-portal` 自包含内嵌资产与 `apps/web-ui/portal/` 经 `--check-portal` 字节级零漂移；Chrome 142 + Firefox 143 **直连**真实 `gridyard-web-portal`（零代理）全项 `Pass`。
- `CoreCommand::SetCompatPublishMode` 与 `ExportBackupSummary` 真贯穿 `core` ↔ `storage`/`net`/`web-portal` ↔ `desktop-tauri/ipc.rs`（默认关闭 fail-closed，导出零秘密）；`apps/web-ui/shared/error_catalog.ts` 零 `"安全"` 字样。
- `apps/desktop-tauri` `clippy` 与 `release` **零警告**（`tasks.rs:76` 已清）、`activate.sock` 位于 `0o700` 子目录且无取消泄漏、`on_navigation` 白名单生效、`.deb` + `ldd` + X11 烟测 `Pass`。
- 根 7 crate 与前端门禁全 `exit 0`、`P0-SETUP` 6/6 SHA-256 零变动、零残留进程、诚实列出全部外部实机/实网与 `Phase 2` 未覆盖项。

---

## 7. 交接契约

1. `docs/handoffs/T-013-handoff.md`（≤160 行）：四波次矩阵、各层测试/门禁退出码、直连双浏览器联调结果、`SetCompatPublishMode`/`ExportBackupSummary` 接线验证、零警告构建与 `.deb`/烟测指标、两维度审查结论、诚实未覆盖项。
2. 仅更新 `docs/STATUS.md` 顶部写入者（`空闲`）与 §1.3 索引（严禁改 §2/§3）。
3. 停手汇报，**严禁执行 `git commit / push / merge`**。


---

## 总架构师验收与归档评语（2026-12-23）

- **验收结论**：`Pass`（`0 BLOCKING`，`0` 编译警告，合并提交 `c4497a4`，分支 `feat/t013-linux-e2e-integration-and-polish` → `main`）。
- **独立复验摘要**：只读禁区零改动、`P0-SETUP` 6/6 SHA-256 一致、零残留后台进程、`replace_owned_state_file()` 仍仅限 3 处合法生产调用点、零新增 Rust `unsafe`；`error_catalog.ts` / `index.html` `"安全"` `0/0`、`portal.ts` / `panel.js` 仅留纵深兜底正则 `1` 处；独立重跑 `build.mjs --check-portal`（字节级零漂移）与 `node --test` `30/30`（`172.91 ms`）；原始 `04-test-ws-final2.log` 重算 `suites=70 raw_passed=545 failed=0 ignored=0`（去重 `543`）；`w3-final/02-clippy.log` 与 `04-release.log` `warning:` 计数均为 `0`；`cargo-deny` 双端 `licenses ok`、`npm-licenses-all.json` 9/9 外部包 `MIT`；`06-package-smoke.log`（`.deb` `6,837,862 B`、`ldd 129/0`、`ipcDirMode=0o700`、`activateSockMode=0o600`、`portalProbe 200 OK`、`Pss 152.1 MiB`、`SIGTERM 31.61 ms`）与 `browser-e2e-direct-final.log`（Chrome 142 & Firefox 143 零代理直连全过）核查一致。
- **结构性微差备忘**：§4 略漏列 `gridyard-net/src/api.rs`、`gridyard-storage/src/{backup.rs,lib.rs}`（因 `NetCommand` 与 `BackupSummary` 归属需要），已诚实登记，零越界。
- **转交 `T-014`**：全栈代码质量与可靠性复审、`gridyard-server` 可选节点 Ed25519 身份确认、`single_instance.rs` `uid`/退避与旧 `ipc::set_compat_publish_mode` 清理、3 GB 真实压测/大文件续传/桌面 6 视图双浏览器实测、跨平台可移植性盘点与发行前准备。
