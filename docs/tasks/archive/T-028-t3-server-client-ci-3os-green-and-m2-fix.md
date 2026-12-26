# T-028 `DEC-029`（`T3` 校内协调服客户端接线）+ 三端 CI Windows 修绿 + `P0-M2` Windows 原型修复（执行单 #13）

- **状态**：已签发，待执行（只读任务卡：依 `AGENTS.md` §3.8，执行代理**严禁修改本文件正文**）
- **基线 / 分支**：从最新 `main`（含 `033c47a`、`AGENTS.md` v1.8 及本任务卡提交）切出新特性分支 **`feat/t028-t3-server-client-ci-3os-green-and-m2-fix`**
- **执行模式**：主控（Coordinator）+ 派发子智能体，**任意时刻并发严格 `≤ 3`**
- **主控轮次护栏**：主控只做阶段编排、集成门禁与收口，重阅读 / 编码 / 测试 / 审图全部下放子智能体以保持主控远低于 100 轮上限；若主控接近 **85 轮**仍未收尾，必须立即触发上下文压缩，或在 `docs/handoffs/T-028-t3-server-client-ci-3os-green-and-m2-fix-handoff.md` 如实写入检查点后暂停，严禁卡死或编造未执行项。
- **交接输出**：`docs/handoffs/T-028-t3-server-client-ci-3os-green-and-m2-fix-handoff.md`

---

## 一、已由总架构师拍板的 4 项权威决策（2026-12-26 生效）

1. **修复 GitHub Actions 三端 CI Windows 唯一阻断项（实测 `Run #24/#25/#26`）**：
   - `2026-12-26` 实测远端 CI：`Linux (ubuntu-24.04)` 全绿、`macOS (macos-latest)` 全绿；`Windows (windows-latest)` Steps 1–10 全过，仅在 Step 11 `cargo clippy --locked --workspace --all-targets -- -D warnings` 止于 **`crates/gridyard-web-portal/src/tls_cert.rs:209`**：`let mut builder = fs::DirBuilder::new();`（非 Unix 下 `unused_mut`，exit `101`）。
   - 修复 `crates/gridyard-web-portal/src/tls_cert.rs:209`（消除非 Unix 下 `unused_mut`），并全仓静态清扫其余 `#[cfg(unix)]` 引发的潜在 Windows `unused_mut` / `unused_variables` / `#[cfg(windows)]` 编译与 clippy 隐患（注：逐项核实 `crates/gridyard-storage/src/util.rs:76` 是否有 `.recursive(true)` 而免误改、`crates/gridyard-fs-atomic/tests/publish.rs:618` 是否已受 `#[cfg(unix)]` 保护）。
   - 同步对齐 `scripts/package_linux.sh`：显式追加 `--features tauri/custom-protocol`（与 `scripts/package_windows.ps1` / `scripts/package_macos.sh` 保持构建口径一致）。
   - 复核 `.github/workflows/{ci,release}.yml`，确保 `ubuntu-24.04` / `windows-latest` / `macos-latest` 三端零新雷。
2. **修复 Windows 独立原型 `P0-M2` 编译阻断（`docs/phase0/workspace/prototypes/m2-fs-atomic/src/harness.rs:158`）**：
   - 去除 `harness.rs:158` 对 nightly-only `MetadataExt::number_of_links()` 的依赖；
   - 在同原型 `docs/phase0/workspace/prototypes/m2-fs-atomic/fs-atomic/src/lib.rs` 中以**零新外部依赖**（`std` + Windows `kernel32` `GetFileInformationByHandle` / `BY_HANDLE_FILE_INFORMATION.nNumberOfLinks`，Unix 沿用 `metadata.nlink()`）提供 `pub fn hard_link_count(path: &Path) -> io::Result<u32>` 并在 `harness.rs` 复用；
   - **严禁修改 `docs/phase0/workspace/prototypes/m2-fs-atomic/{Cargo.toml,fs-atomic/Cargo.toml,Cargo.lock}`**（保证 `P0-B5` 10 原型 SBOM 零漂移）；
   - 同步更新 `WINDOWS-START-HERE.md` 中 `P0-M2` 段落，移除“暂受阻”字样并改为“已完成源码修复，待 Windows 实机运行 `windows.json`”。
3. **批准 `DEC-029`（`T3` 校内协调服桌面客户端接线，默认关闭、零公网红线不动）**：
   - 严守 `DEC-004`/`DEC-017`/`DEC-018`/`OPEN-03`：**默认关闭**、**零硬编码公网地址**、**零 DNS 解析**，仅允许用户显式填写的内网/回环 `IP:端口` 字面量。
   - **`gridyard-server`（增量兼容扩展，零破坏既有 `Register`/`List`/`IssueRelay`/`Unregister` 与 `server_e2e.rs`）**：
     - `IssueRelay` 成功时除返回 `RelayPair` 外，在 `PartitionDirectory` 为 `target_peer_id` 写入有界待领邀请信箱（每目标上限 **8 条**，随票据 TTL 过期清扫，`unregister` 清空）；
     - 新增 `CoordRequest::PollInvites { partition, auth_token, peer_id, pop }` → `CoordResponse::PendingInvites { partition, invites }`（完整走分区准入令牌、限流桶与 `require_directory_pop` 校验，领取后原子移出）。
   - **`gridyard-storage`**：
     - `app_preferences` 增 **3 个不导出键**（`14 → 17` 键）：`coord_server_enabled`（`bool`，默认 `false`）、`coord_server_addr`（`String`，空串或内网/回环 `ip:port` 字面量）、`coord_partition`（`String`，空串或 `1..=64 B` 合规分区名）；
     - **可选访问口令 `auth_token` 仅存本次运行内存态**，绝不落入 `app_preferences` 或备份文件、绝不写入日志；UI 须明示“访问口令仅本次运行有效，重启后需重新填写”。
   - **`gridyard-net`**：
     - `DiscoverySource` 增 `Directory`（线字符串 `"directory"`）；
     - `relay::join` 支持显式传入 `LinkTier`（`Tier2PeerRelay` 或 `Tier3ServerRelay`），确保中继聊天守卫（`DEC-016` 方案 A）完整覆盖 `Tier3ServerRelay`；
     - 新增 `crates/gridyard-net/src/coord_client.rs`：纯 TCP `Coord` 客户端，默认附带节点 Ed25519 `DirectoryPop`（同时兼容 `require_directory_pop = true/false`），周期性 `register` 续租 + `list` 发现同分区设备 + `poll_invites` 领取入站中继邀请（有界频率、退避与并发节流），停机时有界超时（`≤ 500 ms`）发送 `unregister` 并显式 `join` 全部任务；
     - `ConnectPeer` 回退升级：`T0` 直连失败且无 `T2` 邀请时，若已启用并连入同分区 `T3` 协调服且对端在该分区在线，自动调用 `issue_relay` 并以 `LinkTier::Tier3ServerRelay` 建链；收到待领邀请后经**同一 `TrustGate` 管线**完成 RPK TLS（既支持 AP 隔离场景首次 SAS 配对，也支持已信设备一键续传与文件传输，**严禁绕过 `TrustGate`**）。
   - **`gridyard-core`、`apps/desktop-tauri` 与 `apps/web-ui`**：
     - 新增增量命令/事件 `ConfigureCoordServer` / `CoordServerStatusChanged` 与新契约夹具 **`crates/gridyard-core/tests/fixtures/core_dtos.v1_5_t028.json`**（既有 5 份 `v1`/`v1_2_ext`/`v1_3_wave1`/`v1_3_wave2`/`v1_4_t027` 字节零改动）；`logging::redact` 补充覆盖 `auth_token` / `coord_token`；
     - 新增端到端测试 **`crates/gridyard-core/tests/t028_t3_server_relay.rs`**：1 个真实 `gridyard-server`（开启 `require_directory_pop = true` 与分区令牌）+ 2 个模拟 AP 隔离（无可达直连地址）的真实 `CoreRuntime` 节点，端到端实测：**分区发现 → 首次 SAS 配对 → 自动 `Tier3ServerRelay` 文件传输（`PeerSaved` + SHA-256 + 服务端零明文/零落盘）→ `DEC-016` 方案 A 中继聊天（默认拒、双端开后通、断连复位）→ 优雅停机自动 `unregister` 与零残留**；
     - 桌面端「设置」新增平铺「校内协调服（可选，默认关闭）」配置区（独立子组件保持 `SettingsView` 及全部 5 视图每文件 `≤ 600` 行，零主填充按钮越界，全仓 `G1–G14 = 0`）；`Tier3ServerRelay` 与 `DiscoverySource::Directory` 使用人话中文标签（**「校内中继」「同分区目录」**），复用既有琥珀色「经中继」聊天横幅与双端开关。
4. **绝对范围边界**：
   - `docs/specs/02-error-codes-and-trust-states.md` 保持 `FROZEN v1.1`（53 错误码零改动）；
   - **零新增外部 Cargo / npm 依赖**；
   - `T1 DCUtR` / `quinn`、`mdns-sd`、`keyring`、`spake2` 与门户下载 `B17` 仍不在本单范围。

---

## 二、硬纪律与最小必读白名单

### 硬纪律
1. **并发严格 `≤ 3`**，进入实施阶段时**严禁两个子智能体写入同一文件或同一目录**。
2. **截图卫生**：**主控与非视觉子智能体严禁直接读取 `.png` 截图**；视觉评审交由短生命周期视觉子代理仅返回纯文本清单。
3. **防回退铁律**：保持 **5 入口 56px 左侧导航轨**、**常用/附近双子页签**、**常规 64 位指纹默认折叠**、**离线不锁死发送**、**未配对拖入待发**、**手机门户默认关闭**、**校内协调服默认关闭**、**零「安全」措辞**、**全仓 `G1–G14 = 0`**、**5 视图每文件 `≤ 600` 行**。
4. **Git 严禁越权**：**严禁执行 `git commit`、`git push`、`git merge`、`git rebase` 或切换/修改 `main`、`platform/windows`、`platform/macos` 分支**；全部修改保留在特性分支工作树待总控验收。
5. **诚实五态**：严格区分 `Pass / Pivot / Fail / Blocked / NotRun`，未在 Windows/macOS 实机运行的项一律如实标 `NotRun`/`Blocked`。

### 最小必读白名单
- 治理与状态：`AGENTS.md`（v1.8）、`docs/STATUS.md`、`docs/decisions/DECISION-REGISTER.md`、`docs/handoffs/T-027-dec028-dec016-and-win-mac-overhaul-handoff.md`。
- 设计契约：`docs/design/PRODUCT.md`、`docs/design/DESIGN.md`、`docs/design/DESLOP_REVIEW.md`。
- 规格与 CI：`docs/specs/{README,01,03,04}*.md`、`.github/workflows/{ci,release}.yml`、`scripts/package_linux.sh`、`WINDOWS-START-HERE.md`。
- 目标源码按需定位：`crates/gridyard-web-portal/src/tls_cert.rs:188-224`、`docs/phase0/workspace/prototypes/m2-fs-atomic/{src/harness.rs,fs-atomic/src/lib.rs}`、`crates/gridyard-server/src/{directory,relay,config}.rs`、`crates/gridyard-storage/src/prefs.rs`、`crates/gridyard-net/src/{api,relay,node,config}.rs`、`crates/gridyard-core/src/{config,dto,logging,runtime.rs}`、`apps/web-ui/desktop/views/SettingsView.tsx`、`apps/web-ui/desktop/settings/`.

---

## 三、四阶段执行流程

### Phase 1 — 治理登记与冻结规格升级 `v1.5`（主控串行，先冻后写）
1. 更新 `docs/decisions/DECISION-REGISTER.md` → **`v2.6`**：新增 **`DEC-029`** 行（`T3` 校内协调服桌面客户端接线、默认关闭、3 个不导出偏好键、`auth_token` 纯内存态、`PollInvites` 8 条有界信箱、`DirectoryPop` 默认签名、经同一 `TrustGate` 与 `DEC-016A` 中继聊天守卫），并注明 `DEC-017` 中 `T3` 客户端接线由 `T-028` 正式解锁。
2. 修订 `docs/specs/{README,01-proto-v2-wire-and-ack,03-storage-sqlite-and-backup,04-web-portal-security-and-phase1-cards}.md` 至 **`FROZEN (v1.5, 2026-12-26)`**：
   - `01`：补 `PollInvites` / `PendingInvites`、每目标 8 条有界待领信箱、`DiscoverySource::Directory`、`Tier3ServerRelay` 与 `DEC-016A` 对齐说明；
   - `03`：`app_preferences` 扩至 17 键（新增 `coord_server_enabled`/`coord_server_addr`/`coord_partition`，均不导出；`auth_token` 严禁落库）；
   - `04`：补 `ConfigureCoordServer`/`CoordServerStatusChanged` 与 `core_dtos.v1_5_t028.json` 口径。
   - **绝对不动 `docs/specs/02-error-codes-and-trust-states.md`（保持 `FROZEN v1.1`，53 错误码零变更）与既有 5 份 `core_dtos.*.json`。**

### Phase 2 — 三域并行全栈实现（并发 ≤ 3，写域严格隔离）

1. **`Worker-CI-And-M2`（独占 `crates/gridyard-web-portal/src/tls_cert.rs`、`docs/phase0/workspace/prototypes/m2-fs-atomic/{src/harness.rs,fs-atomic/src/lib.rs}`、`scripts/package_linux.sh`、`.github/workflows/{ci,release}.yml`、`WINDOWS-START-HERE.md`）**
   - 修复 `tls_cert.rs:209` 非 Unix `unused_mut` 编译阻断，并全仓只读核查其余 `#[cfg(unix)]` 引发的潜在 Windows `unused_mut`/`unused_variables`（若落在其他 crate 则报主控交 `Worker-T3-Rust` 同轮修清）；
   - 零新依赖修复 `m2-fs-atomic` Windows `hard_link_count(path: &Path) -> io::Result<u32>`（不动 `Cargo.toml`/`Cargo.lock`），在 Linux 本地跑 `cargo clippy --offline --all-targets -- -D warnings` 与 `cargo test --offline`（验证原型构建与单测无警告）；
   - `scripts/package_linux.sh` 显式补齐 `--features tauri/custom-protocol`（同步复核 `--dry-run` 输出）；
   - 更新 `WINDOWS-START-HERE.md` 的 `P0-M2` 段落（说明源码阻断已修，待 Windows 实机采集 `windows.json`）；
   - 复核 `ci.yml` / `release.yml` 语法与三端矩阵。

2. **`Worker-T3-Rust`（独占 `crates/gridyard-{server,storage,net,core}/` 与 `apps/desktop-tauri/src-tauri/src/`）**
   - `gridyard-server`：实现 `PartitionDirectory` 有界待领邀请信箱（每目标上限 8、TTL 清扫、`unregister` 清空）及 `PollInvites` → `PendingInvites`（含 `require_directory_pop` + 分区令牌 + 限流），在 `crates/gridyard-server/tests/server_e2e.rs` 增测信箱上限、过期、跨分区隔离、防重放与 `unregister` 清空；
   - `gridyard-storage`：`prefs.rs` 扩至 17 键（3 个不导出 `coord_*` 键，严校空串或内网/回环 `ip:port` 与合规分区名），增测拒绝公网 IP、拒绝域名、拒绝导出与 `auth_token` 不可寻址；
   - `gridyard-net`：新增 `DiscoverySource::Directory`、`relay::join(..., tier)`、纯 TCP `coord_client.rs`（默认 `DirectoryPop`、周期续租/`list`/`poll_invites`、有界退避与 `≤ 500 ms` `unregister` + 显式 `join`），接入 `ConnectPeer` 在 `T0` 失败且无 `T2` 时的自动 `Tier3ServerRelay` 回退与入站待领邀请经 `TrustGate` 建链；确保 `DEC-016A` 守卫覆盖 `Tier3ServerRelay`；
   - `gridyard-core` & `apps/desktop-tauri`：接通 `ConfigureCoordServer` / `CoordServerStatusChanged`（`auth_token` 仅内存态）、`logging::redact` 覆盖 `auth_token`/`coord_token`、新建 `core_dtos.v1_5_t028.json` 与 `t028_t3_server_relay.rs`（全链路实测 AP 隔离下发现 → SAS 配对 → 自动 `Tier3ServerRelay` 传文件与校验 → `DEC-016A` 聊天开关与断连复位 → `unregister` 停机）；确保根仓 `cargo tree` 零 GUI。

3. **`Worker-T3-UI`（独占 `apps/web-ui/{desktop/**,shared/**,tests/**}`，禁改 `shared/error_catalog.ts`、`shared/vendor/*`、`portal/*`）**
   - 同步 `apps/web-ui/shared/schemas.ts`（Zod v4）与 `tests/contract_parity.test.mjs` 对齐 `core_dtos.v1_5_t028.json`、`DiscoverySource::Directory`、`ConfigureCoordServer` / `CoordServerStatusChanged`；
   - 新增桌面设置子组件 `apps/web-ui/desktop/settings/CoordServerSection.tsx` 接入 `SettingsView.tsx`：默认关闭、开关 + 内网地址（`IP:端口` 占位提示无公网示例）+ 分区名 + 可选访问口令（`type="password"`，明示“仅本次运行有效，重启后需重新填写”，提交后不回显明文、不持久化）+ 实时连接状态与错误信息；
   - 更新连接层级/发现来源人话映射（`Tier3ServerRelay` → 「校内中继」，`DiscoverySource::Directory` → 「同分区目录」），核验琥珀色「经中继」聊天横幅与双端开关兼容 `Tier3ServerRelay`；
   - 严守 5 视图每文件 `≤ 600` 行、全仓 `G1–G14 = 0`、零主填充按钮越界、零「安全」措辞，补齐单测（含口令不落盘提示、公网/域名输入拒收与 `Tier3ServerRelay` 标签）。

### Phase 3 — 全栈离线集成门禁 + 双轨独立终审（并发 ≤ 2，主控零读 PNG）
1. 主控串行执行全量离线验证（`CARGO_HOME="$PWD/target/phase0/cargo-home"`，PATH 含 rustup stable 与 `target/phase0/tools/bin`）：
   - `cd apps/web-ui && node scripts/typecheck.mjs && node scripts/build.mjs --check-portal && node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs`（确认全仓 `G1–G14 = 0`、5 视图 `≤ 600` 行）；
   - 根 7 crate：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --offline -- -D warnings`、3 组 feature clippy、`cargo test --workspace --offline`（含 `t028_t3_server_relay` 与 `server_e2e`）、`cargo-deny --offline --locked check licenses`、`cargo tree --offline --locked -e normal` 零 GUI；
   - 桌面壳（`apps/desktop-tauri/src-tauri`）：`cargo fmt -- --check`、`cargo clippy --all-targets --offline -- -D warnings`、`cargo test --offline`、`cargo tree --offline --locked -i zbus`（单一 `zbus v5.19.0`）、`cargo-deny --offline --locked check licenses`；
   - 独立原型 `m2-fs-atomic`（`docs/phase0/workspace/prototypes/m2-fs-atomic`）：`cargo fmt --all -- --check`、`cargo clippy --all-targets --offline -- -D warnings`、`cargo test --offline`（Windows `kernel32` 分支若本机无交叉工具链则诚实标 `NotRun`）；
   - 脚本与基线：`bash -n scripts/*.sh`、`bash scripts/package_linux.sh --dry-run`、`yaml.safe_load` 校验 `ci.yml`/`release.yml`、`python3 -I scripts/render_brand_icons.py --check && --self-test`、`python3 -I scripts/generate_sbom.py --self-test`、`P0-SETUP` 6/6 基线全匹配。
2. 截图复拍与双轨终审（并发 = 2）：
   - 复拍关键视图（含「设置 → 校内协调服」默认关闭 / 已填写连接态 / 报错态、`Tier3ServerRelay` 会话「校内中继」标签与琥珀色「经中继」聊天横幅、`1280×800`、`760×540` 与门户 `390×844`）至 `target/p1-meta/t028/after/`；
   - 并行派发 **`Final-Visual-Judge`**（独立读图，纯文本 `B/M/m`）与 **`Final-Code-Auditor`**（只读审查全部 `git diff`，确保红线零改动、零新 `unwrap`/`expect`/`panic`/`unsafe`、零 `auth_token` 落盘/泄漏、零公网硬编码/DNS、零跨平台 `unused_mut` 隐患）；
   - 若有 `BLOCKING`/`MAJOR` 必须修复并复跑至 **`0B / 0M`**。

### Phase 4 — 发行物复打 + 隔离冒烟 + 交接
1. `bash scripts/build_server_release.sh` 与 `bash scripts/package_linux.sh`（显式含 `--features tauri/custom-protocol`，零警告、`ldd` 0 缺失、SBOM `licenses ok`）；
2. 隔离目录桌面冒烟（宿主机 D-Bus 会话 + 临时 `HOME`/`XDG`/`GY_APP_DATA_DIR`/`GY_RECEIVE_DIR`，`activate.sock 0o600`、`ipc/ 0o700`、二开 exit 0、`SIGTERM` 优雅退出、零残留、零泄密；勿触碰宿主机用户实例）；
3. 定稿 `docs/handoffs/T-028-t3-server-client-ci-3os-green-and-m2-fix-handoff.md`（含 4 决策落地收据、CI/M2 修复证据、`t028_t3_server_relay` 端到端实测结果、`DESLOP_REVIEW` 回执、全量测试与发行物 SHA）；**仅更新 `docs/STATUS.md` 顶部与 §1.3–§1.5**（严禁动 §2/§3 表格）；
4. **严禁执行 `git commit` / `git push` / `git merge` / `git rebase` 或切换至 `main` / `platform/*`**。

---

## 四、允许修改的白名单与绝对红线

- **允许修改 / 新建**：
  - 治理与规格：`docs/decisions/DECISION-REGISTER.md`、`docs/specs/{README,01-*,03-*,04-*}.md`、`docs/design/DESIGN.md`（仅 §6）、`docs/STATUS.md`（仅顶部与 §1.3–§1.5）、`WINDOWS-START-HERE.md`、新建 `docs/handoffs/T-028-t3-server-client-ci-3os-green-and-m2-fix-handoff.md`。
  - CI、脚本与原型：`scripts/package_linux.sh`、`.github/workflows/{ci,release}.yml`、`docs/phase0/workspace/prototypes/m2-fs-atomic/{src/harness.rs,fs-atomic/src/lib.rs}`（**禁改该原型 `Cargo.toml`/`Cargo.lock`**）。
  - 业务代码与测试：`crates/gridyard-web-portal/src/tls_cert.rs`、`crates/gridyard-{server,storage,net,core}/`（含新建 `coord_client.rs`、`core_dtos.v1_5_t028.json`、`t028_t3_server_relay.rs`，**禁改 `core_e2e.rs` 与既有 5 份 `core_dtos.*.json`**）、`apps/desktop-tauri/src-tauri/src/**`、`apps/web-ui/{desktop/**,shared/**,tests/**}`（**禁改 `shared/error_catalog.ts`、`shared/vendor/*`、`portal/*`**）。
- **绝对红线（严禁触碰）**：
  - `AGENTS.md`、`THIRD_PARTY_NOTICES.md`、`docs/phase0/workspace/checks/P0-SETUP.py`、`docs/tasks/active/T-028-t3-server-client-ci-3os-green-and-m2-fix.md`（本任务卡正文）、`docs/specs/02-error-codes-and-trust-states.md`、`crates/gridyard-proto/src/error_code.rs`、`crates/gridyard-proto/tests/fixtures/*`、`crates/gridyard-core/tests/fixtures/core_dtos.{v1,v1_2_ext,v1_3_wave1,v1_3_wave2,v1_4_t027}.json`、`crates/gridyard-core/tests/core_e2e.rs`、`tests/e2e-oracle/`、`apps/desktop-tauri/src-tauri/{Cargo.toml,Cargo.lock,deny.toml,capabilities/default.json}`、`Cargo.toml`、`Cargo.lock`、`deny.toml`、`docs/phase0/workspace/prototypes/m2-fs-atomic/{Cargo.toml,fs-atomic/Cargo.toml,Cargo.lock}`、`apps/web-ui/{package*.json,shared/error_catalog.ts,shared/vendor/*,portal/*}`、`crates/gridyard-web-portal/src/{index.html,panel.js}`、`docs/design/{PRODUCT.md,DESLOP_REVIEW.md,GRIDYARD_NEXT_REFORM_DECISION.md,tokens.*,brand/,prototypes/}`、`docs/STATUS.md` §2/§3、`.gitattributes`。
  - 严禁生产 `unwrap`/`expect`/`panic`、严禁 `gridyard-fs-atomic`（及 `m2-fs-atomic/fs-atomic`）外新增 `unsafe`、严禁硬编码公网地址或 DNS、严禁 `auth_token` 落盘或入日志、严禁绕过 `TrustGate`、严禁开放 `B17` 门户下载、严禁放宽 G1–G14 正则。
  - **严禁执行 `git commit` / `git push` / `git merge` / `git rebase` 或切换至 `main` / `platform/*`**。

---

## 五、固定 ≤15 行五态汇报模板（严禁超行）

```text
[执行单 #13（T-028）汇报]
- 总体结论：<Pass / Pivot / Fail / Blocked / NotRun>
- 分支与文件卫生：feat/t028-t3-server-client-ci-3os-green-and-m2-fix | 红线 diff=空 | 峰值并发=≤3 | 未 commit/push/merge
- Phase 1 治理与规格：DEC-REGISTER v2.6=<状态> | specs v1.5(02 零改)=<状态> | core_dtos.v1_5_t028=<状态>
- CI 与 M2 修复：tls_cert.rs:209=<状态> | 全仓 unused_mut 清扫=<N> | m2-fs-atomic hard_link_count=<状态> | package_linux custom-protocol=<状态>
- T3 接线（DEC-029）：PollInvites/信箱=<状态> | 17 键偏好(token 仅内存)=<状态> | coord_client+自动 T3 回退=<状态> | 设置 UI=<状态>
- 端到端实测：t028_t3_server_relay(发现/SAS/T3传文件/DEC-016A/unregister)=<pass/fail> | server_e2e=<pass/fail>
- 全栈门禁：root=<pass/fail> | desktop=<pass/fail> | zbus=<版本> | deny/SBOM=<状态> | web-ui=<pass/fail, G1–G14=0, Views≤600> | P0-SETUP 6/6=<状态>
- 双轨终审：Visual-Judge(截图<N>张)=<桌面 B/M/m | 门户 B/M/m> | Code-Auditor=<B/M/m> | DESIGN §6 新增=<N>
- 发行物与冒烟：server=<B/SHA前12> | .deb=<B/SHA前12/ldd> | 冒烟=<0o600/二开/SIGTERM/残留>
- 交接单路径：docs/handoffs/T-028-t3-server-client-ci-3os-green-and-m2-fix-handoff.md
- 未覆盖/Blocked/NotRun：<远端 3-OS CI 复跑、Win/macOS 实机与 P0-M2/B2/B3、校园实网 P0-A、iOS Safari、dpkg -i、T1/quinn/B17>
- 需总控注意的异常或待拍板点：<无 / 具体项>
```

---

## 总架构师验收评语（2026-12-26，已归档）

- **裁决**：`Accept & Merge`（特性提交 `1ac7ba4`，`--no-ff` 合入 `main @ d697a84`，同步 `platform/windows` 与 `platform/macos`）。
- **特批白名单复核**：用户在执行会话中特批 `docs/phase0/workspace/prototypes/m2-fs-atomic/src/{main,digest}.rs`（仅 `rustfmt` 与 2 处等价 `as_chunks` 改写），原清单/锁文件零变动。
- **独立复核收据**：红线 `diff` 为空、`P0-SETUP` `6/6` 基线全匹配、根仓 `622/622`（含 `t028_t3_server_relay` `2/2` 与 `server_e2e` `10/10`）、桌面壳 `24/24` 单一 `zbus v5.19.0`、前端 `174/174`（全仓 `G1–G14 = 0`，5 视图 `≤ 551` 行）、`m2-fs-atomic` `1/1`（Linux `100/100/200` 完整通过）、`Visual-Judge`（`21` 图，桌面 `0B/0M/0m`、门户 `0B/0M/2m` 存量）、`Code-Auditor`（`0B/0M/1m` 静态边缘观察）、`gridyard-server` `4,466,768 B`（SHA `9396939c7148`）、`.deb` `8,757,304 B`（SHA `703bebeef9e0`，`ldd 127/0`）、`embedded.mjs` Brotli 逐字节一致、隔离冒烟（宿主机 D-Bus 会话）`0o600`/`0o700`/二开 `32ms`/`SIGTERM 31ms`/0 残留/0 泄密。
- **诚实边界**：远端三端 CI 待本次推送触发复跑确认；Windows / macOS 实机与 `P0-B2`/`P0-B3`/`P0-M2`、校园实网 `P0-A`、iOS Safari `P0-B4`、`dpkg -i` 仍待实机/实网验证；`T1`/`quinn`/`mdns-sd`/`keyring`/`spake2` 归 `Phase 2`，门户下载 `B17` 维持排除。
