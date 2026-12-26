# T-027 `DEC-028` / `DEC-016` 方案 A / `DEC-020` 互斥量哈希隔离与 Win/macOS 全栈重构整备（执行单 #12）

- **状态**：已签发，待执行（只读任务卡：依 `AGENTS.md` §3.8，执行代理**严禁修改本文件正文**）
- **基线 / 分支**：从干净 `main`（含 `2c3f8e1` 及本任务卡提交）切出新特性分支 **`feat/t027-dec028-dec016-and-win-mac-overhaul`**
- **执行模式**：主控（Coordinator）+ 派发子智能体，**任意时刻并发严格 `≤ 3`**
- **交接输出**：`docs/handoffs/T-027-dec028-dec016-and-win-mac-overhaul-handoff.md`

---

## 一、已由总架构师代拍板的 4 项权威决策（2026-12-26 授权生效）

项目负责人已明确授权“不计成本优化并由总架构师综合决策”。本任务卡一次性锁定以下 4 项决策，**严格按「先登记后修订规格再施工」顺序落地**：

1. **批准 `DEC-028`（补齐 `T-026` 暂缓的 2 组高价值体验契约）**：
   - **`DEC-028a`（文件管理单文件转发与复制已核验路径，闭合审计 `B16 / V07`）**：在独立桌面壳新增受控纯 Tauri IPC 命令（不进 `CoreCommand`）：
     - `resolve_saved_item_for_forward { session_id, item_index }`：Rust 按记录重查当前生效 `receive_dir` + `transfer_items`（仅限 `direction IN ('recv','web_recv') AND item_state='saved' AND terminal_state='PeerSaved'`）+ `exists_on_disk` + 双 `canonicalize`/`strip_prefix` 防逃逸，返回受控已核验路径仅用于装入群发待发队列；
     - `copy_saved_item_path { session_id, item_index }`：同样经 Rust 重检后写入系统剪贴板或返回受控单条路径供桌面端立即复制（**前端严禁自行拼装路径、严禁执行文件、严禁删磁盘文件、严禁放宽 `capabilities/default.json`**）。
     - 全部失败复用既有六码 `HostCommandError`（`ProtocolViolation`/`HistoryStoreCorrupt`/`PermissionDenied`/`UnsafePath`/`UnsupportedPlatform`/`IoError`），零新增错误码。
   - **`DEC-028b`（群发批次关联与未启动目标逐台重试，闭合审计 `B17`）**：为群发启动命令/事件新增可选增量 `batch_id` 与逐目标启动结果报告（仅新增夹具 `crates/gridyard-core/tests/fixtures/core_dtos.v1_4_t027.json`，既有 `v1`/`v1_2_ext`/`v1_3_wave1`/`v1_3_wave2` 字节零修改），使 `FanoutQueueView` 在部分启动失败时准确列出哪些目标未启动，并提供幂等一键「仅重试未启动的 N 台」。
2. **批准 `DEC-016` 方案 A（经中继每会话显式双端聊天开关）**：
   - 依据 `docs/design/dec-drafts/DEC-016-ga-relay-chat-prep.md`：经中继会话**默认 `Forbid`**，必须**双方在同一会话内各自显式开启**（内存态、断连/重连自动复位 `Forbid`，不落库不跨会话）后 `RelayChatGuard` 才放行；任一方单向开启仍拒返 `ChatRelayForbidden`；开启后输入框与会话标题栏**常驻琥珀色「经中继」徽章**并附一键关闭；中继节点始终仅盲转发 E2E 密文，零明文可见、零新增错误码。
3. **批准 `DEC-020` / `docs/specs/03` §8 方案 A（Windows 单实例互斥量按配置目录哈希隔离）**：
   - Windows 命名互斥量改为按规范化 `app_data_dir` 的 SHA-256 前 16 位十六进制派生：`Local\GridYard-Next.SingleInstance.<hash16>`（与 `single_instance.rs` Windows 命名管道隔离口径彻底对齐），既保持同一配置目录的严格单实例互斥锁，又彻底消除 Windows 上多节点 `CoreRuntime` / 并发 `Storage::open` 测试互抢 `AnotherInstanceRunning`。
4. **范围边界**：
   - `T3` 客户端接线（桌面端接入 `gridyard-server` 分区目录与自动盲中继）保持为独立下一卡 `T-028`，**本单不做**；
   - 产品 `B17`（手机门户「桌面 → 手机」下载）维持排除，**本单不做**。

---

## 二、硬纪律与最小必读白名单

### 硬纪律
1. **并发严格 `≤ 3`**，进入实施阶段时**严禁两个子智能体写入同一文件或同一目录**。
2. **截图卫生**：**主控与非视觉子智能体严禁直接读取 `.png` 截图**；视觉评审交由短生命周期视觉子代理仅返回纯文本清单。
3. **防回退铁律**：保持 **5 入口 56px 左侧导航轨**、**常用/附近双子页签**、**常规 64 位指纹默认折叠**（仅身份不一致锁定弹窗与门户核对区默认展开）、**离线不锁死发送**、**未配对拖入待发**、**手机门户默认关闭**、**零「安全」措辞**、**全仓 G1–G14 = `0`**、**5 视图每文件 `≤ 600` 行**。
4. **Git 严禁越权**：**严禁执行 `git commit`、`git push`、`git merge`、`git rebase` 或切换/修改 `main`、`platform/windows`、`platform/macos` 分支**；全部修改保留在特性分支工作树待总控验收。
5. **跨平台资产合入本分支**：通过 `git show platform/windows:...` 与 `git show platform/macos:...` 只读提取两分支启动脚本与说明后，在本特性分支根目录生成完全重构升级版的 `WINDOWS-START-HERE.md`、`scripts/setup_windows.ps1`、`MACOS-START-HERE.md`、`scripts/setup_macos.sh`（待总控验收后统一合入 `main` 并同步 `platform/*`，杜绝切机返工）。

### 最小必读白名单
- 治理与状态：`AGENTS.md`、`docs/STATUS.md`、`docs/decisions/DECISION-REGISTER.md`、`docs/design/dec-drafts/DEC-016-ga-relay-chat-prep.md`、`docs/handoffs/T-025-ci-3os-green-and-crossplatform-sweep-handoff.md`、`docs/handoffs/T-026-gpt63a-holistic-audit-and-optimization-handoff.md`（重点 §4.9–§6）。
- 设计契约：`docs/design/PRODUCT.md`、`docs/design/DESIGN.md`、`docs/design/DESLOP_REVIEW.md`。
- 规格与 CI：`docs/specs/{README,01,03,04}*.md`、`.github/workflows/{ci,release}.yml`、`scripts/{package_windows.ps1,package_macos.sh,package_linux.sh,generate_sbom.py,render_brand_icons.py}`。
- 跨平台分支只读对照：`git show platform/windows:WINDOWS-START-HERE.md`、`git show platform/windows:scripts/setup_windows.ps1`、`git show platform/macos:MACOS-START-HERE.md`、`git show platform/macos:scripts/setup_macos.sh`。

---

## 三、四阶段执行流程

### Phase 1 — 治理登记与冻结规格升级 `v1.4`（主控串行，先冻后写）
1. 更新 `docs/decisions/DECISION-REGISTER.md` → **`v2.5`**：
   - 更新 `DEC-016` 行（GA 前切换为方案 A：每会话双端显式开启、默认 `Forbid`、断连复位、常驻「经中继」徽章）；
   - 更新 `DEC-020` 行（Windows 命名互斥量按规范化 `app_data_dir` SHA-256 前 16 位派生）；
   - 新增 **`DEC-028`** 行（`DEC-028a` 单文件受控转发/复制路径 + `DEC-028b` 群发 `batch_id` 与逐目标重试）。
2. 更新 `docs/design/dec-drafts/DEC-016-ga-relay-chat-prep.md` 顶部为「已批准方案 A（2026-12-26），由 `T-027` 落地」。
3. 修订 `docs/specs/{README,01-proto-v2-wire-and-ack,03-storage-sqlite-and-backup,04-web-portal-security-and-phase1-cards}.md` 至 **`FROZEN (v1.4, 2026-12-26)`**：
   - `01`：补充 `DEC-016` 方案 A 会话级双端 `ChatRelayPolicy` 协商与复位口径、`DEC-028b` 增量夹具口径；
   - `03` §8：将 Windows 单实例互斥量更新为 `Local\GridYard-Next.SingleInstance.<hash16>`（与命名管道隔离一致）；
   - `04` §2：补充 `DEC-028a` 纯 Tauri IPC `resolve_saved_item_for_forward` / `copy_saved_item_path`、`DEC-028b` 群发 `batch_id` 与逐目标结果、`DEC-016` `SetRelayChatPolicy` 增量 DTO 与 `core_dtos.v1_4_t027.json` 口径。
   - **绝对不动 `docs/specs/02-error-codes-and-trust-states.md`（保持 `FROZEN v1.1`，53 错误码零变更）与四份既有 `core_dtos.{v1,v1_2_ext,v1_3_wave1,v1_3_wave2}.json`。**

### Phase 2 — 三域并行全栈实现与 Win/macOS 深度重构（并发 ≤ 3，写域严格隔离）

1. **`Worker-Rust`（独占 `crates/gridyard-{fs-atomic,storage,net,core}/`、`apps/desktop-tauri/src-tauri/src/`）**
   - **`DEC-020` Windows 互斥量哈希隔离**：修改 `crates/gridyard-fs-atomic/src/platform/windows.rs` 与/或 `process_lock.rs`，提供纯可测函数（Linux 上亦跑单测验证归一化、大小写/末尾分隔符折叠、`<hash16>` 格式与不同目录互斥隔离、同目录碰撞），确认 `crates/gridyard-storage/tests/single_instance_lock.rs` 与多节点并发测试在 Windows 语义下不再互抢。
   - **`DEC-016` 方案 A**：打通 `gridyard-net`（`Session` 每会话 `local_chat_policy` 默认 `Forbid`、通过控制帧/既有策略字段同步双方意愿、`effective(local, peer)` 双向合意、断连/重连自动复位 `Forbid`、一键关闭立即生效，中继节点零检查密文）与 `gridyard-core`（增量命令 `SetRelayChatPolicy` + 状态通知事件 + 单测/集成测试覆盖：单向开仍拒返 `ChatRelayForbidden`、双向开可聊、任一方关即拒、断连重连复位 `Forbid`、中继零明文）。
   - **`DEC-028a` 单文件受控转发与复制路径**：在 `apps/desktop-tauri/src-tauri/src/ipc.rs`（及必要 `wave2.rs` / `history.rs` 只读复用）实现 `resolve_saved_item_for_forward` 与 `copy_saved_item_path`（双 `canonicalize` + `strip_prefix` + `exists_on_disk` + `direction` + 禁 `send` + `spawn_blocking`），返回 `HostCommandError` 六码；补充逃逸/符号链接/已移动/发送方向负例测试。
   - **`DEC-028b` 群发批次关联与逐目标启动结果**：在 `gridyard-core` 新增可选 `batch_id` 与逐目标启动状态事件/字段（保持兼容原有调用与既有夹具），确保部分启动失败时准确区分已启动目标与未启动目标及原因码。
   - 新建 **`crates/gridyard-core/tests/fixtures/core_dtos.v1_4_t027.json`** 与 **`crates/gridyard-core/tests/t027_dec028_dec016.rs`**，更新 `dto.rs` 增量白名单与 `TAGS` 断言（严禁改 `core_e2e.rs` 与既有 4 份夹具）。

2. **`Worker-Desktop-UI`（独占 `apps/web-ui/{desktop/**,shared/**,tests/**}`，禁改 `error_catalog.ts`/`vendor/*`）**
   - 同步 `apps/web-ui/shared/schemas.ts`（Zod v4）与 `tests/contract_parity.test.mjs` 对齐 `core_dtos.v1_4_t027.json` 与新宿主 IPC schema。
   - **`DEC-016` 方案 A 界面**：`ConversationTimelinePane` + `state.ts`：经中继会话默认显示禁聊横幅并保留草稿；旁增次按钮「本会话允许聊天」（内联展开风险说明「聊天内容同样经临时中继转发，仅本次连接有效，断开即恢复关闭」）；单向开启显示「等待对方同意」；双向开启后输入框与标题栏**常驻琥珀色「经中继」徽章**并附一键关闭；断连/重连自动复位 `Forbid`。
   - **`DEC-028a` 文件管理**：`FilesView.tsx` + `bridge.ts`：在已存在（`exists_on_disk === true`）的已收文件行补受控「转发」与「复制路径」动作（失效项诚实置灰禁用并给出原因，绝不在前端拼路径、零主填充按钮）。
   - **`DEC-028b` 群发部分启动重试**：`FanoutQueueView.tsx` + `state.ts`：基于 `batch_id` 展示逐目标启动结果（已启动 / 未启动及原因），提供一键「仅重试未启动的 N 台」按钮（幂等不重发已启动目标）。
   - **顺手闭环 `T-026` 唯一视觉 MINOR**：修复未读数在 `recent_conversations_snapshot` 到达前与导航角标短暂不同步的问题（基于实时事件即时累加与快照到达时以权威值对齐，补单测）。
   - 保持 **5 视图每文件 `≤ 600` 行**、**全仓 G1–G14 = `0`**、**单主按钮**。

3. **`Worker-CrossPlatform`（独占 `WINDOWS-START-HERE.md`、`MACOS-START-HERE.md`、`scripts/{setup_windows.ps1,setup_macos.sh,package_windows.ps1,package_macos.sh}`、`.github/workflows/{ci,release}.yml`；如发现 Win/macOS Rust 真 bug 先记录报主控协调写入，绝不与 `Worker-Rust` 撞文件）**
   - **深度重审并重构 Windows 与 macOS 全部构建/启动/打包资产**：
     - 将两分支启动脚本升级并落入本分支：`scripts/setup_windows.ps1`（修复 `:369` 通配符 bug 为 `Get-ChildItem`、显式设置 `CARGO_NET_OFFLINE=false`、补齐 `tauri-plugin-{dialog,notification,opener}` 核验、WebView2/VS Build Tools/WiX/NSIS 自检、`python3 -I`、根仓零 GUI 检查、新 `Local\GridYard-Next.SingleInstance.<hash16>` 提示）与 `scripts/setup_macos.sh`（显式设置 `CARGO_NET_OFFLINE=false`、Xcode CLT/`hdiutil`/`codesign`/`lipo` 自检、通知中心/Finder 定位/WKWebView `glass` 材质核验指南、`python3 -I`、根仓零 GUI 检查）；
     - 全面刷新 `WINDOWS-START-HERE.md` 与 `MACOS-START-HERE.md`（对接 `T-026`/`T-027` 最新功能、`P0-B2`/`P0-M2`/`P0-A` 实测速查步骤、一键报错收集模板，让切机后真正做到“拉取即跑、零返工”）；
     - 深入审查 `scripts/package_windows.ps1`、`scripts/package_macos.sh`、`.github/workflows/{ci,release}.yml`：排查 PowerShell 编码/路径/退出码传播、macOS Universal/arm64 签名与非公证试点提示、GitHub Actions Node 24 兼容提醒（可按需评估升级 `actions/checkout` / `actions/setup-node`，如无把握保持稳健不破 CI）、Linux/Win/macOS 产物与 `SHA256SUMS.txt` 一致性；
     - 只读全面核查全仓 `#[cfg(windows)]` 与 `#[cfg(target_os = "macos")]` 代码路径（`fs_atomic` Win `MoveFileExW` / macOS `renamex_np` + `F_FULLFSYNC`、`host.rs` `ipconfig`/`ifconfig`、`single_instance.rs` 命名管道、`ipc.rs` verbatim/UNC & `opener`、`tray.rs`、`balanced`/`glass` 材质降级），在交接单给出**逐项跨平台就绪审计表**；发现的任何 Rust 缺陷交由 `Worker-Rust` 在同一轮修复。

### Phase 3 — 全栈集成门禁 + 双轨独立终审（并发 ≤ 2，主控零读 PNG）
1. 主控串行执行全量离线验证（`CARGO_HOME="$PWD/target/phase0/cargo-home"`，PATH 含 rustup stable 与 `target/phase0/tools/bin`）：
   - `cd apps/web-ui && node scripts/typecheck.mjs && node scripts/build.mjs --sync-portal && node scripts/build.mjs --check-portal && node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs`（全仓 G1–G14 = `0`，5 视图 `≤ 600` 行）；
   - 根 7 crate：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --offline -- -D warnings`、3 组 feature clippy、`cargo test --workspace --offline`（含 `t027_dec028_dec016`）、`cargo-deny --offline --locked check licenses`、`cargo tree --offline --locked -e normal` 零 GUI；
   - 桌面壳（进入 `apps/desktop-tauri/src-tauri`）：`cargo fmt -- --check`、`cargo clippy --all-targets --offline -- -D warnings`、`cargo test --offline`、`cargo tree --offline --locked -i zbus`（单一 `zbus v5.19.0`）、`cargo-deny --offline --locked check licenses`；
   - 脚本与基线：`bash -n scripts/*.sh`、`yaml.safe_load` 校验 `ci.yml`/`release.yml`、`python3 -I scripts/render_brand_icons.py --check && python3 -I scripts/render_brand_icons.py --self-test`、`python3 -I scripts/generate_sbom.py --self-test`、`P0-SETUP` 6/6 基线全匹配；若本机装有 `pwsh` 则顺跑 `setup_windows.ps1` / `package_windows.ps1` 语法解析，否则诚实标 `NotRun`。
2. 三视口复拍与双轨终审（并发 = 2）：
   - 复拍关键视图（含 `DEC-016` 默认禁聊 / 单向等待 / 双向开启琥珀「经中继」徽章 / 断连复位、`DEC-028a` `FilesView` 转发与复制路径、`DEC-028b` `FanoutQueueView` 部分启动与仅重试未启动、未读计数同步及门户 `390×844`）至 `target/p1-meta/t027/after/`；
   - 并行派发 **`Final-Visual-Judge`**（独立读图，纯文本 `B/M/m`）与 **`Final-Code-Auditor`**（只读审查全部 `git diff`，确保红线零改动、无新 `unwrap`/`expect`/`panic`/`unsafe`、无 Rust `1.101.0` `Box::pin` 冗余、无 Win/macOS `#[cfg]` 隐患）；
   - 若有 `BLOCKING`/`MAJOR` 必须修复并复跑至 **`0B / 0M`**；新总结视觉教训回写 `docs/design/DESIGN.md` §6。

### Phase 4 — Linux `.deb` 复打 + 隔离冒烟 + 交接
1. `bash scripts/package_linux.sh`（零警告、`ldd` 0 缺失、4 图标与 4 合规文档 Pass、SBOM `licenses ok`）；
2. 隔离目录进程冒烟（`activate.sock 0o600`、`ipc/ 0o700`、二开 exit 0、`SIGTERM` 优雅退出、零残留进程、零秘密泄漏；勿触碰宿主机用户实例）；
3. 定稿 `docs/handoffs/T-027-dec028-dec016-and-win-mac-overhaul-handoff.md`（含 4 决策落地收据、跨平台 Win/macOS 逐项就绪审计表、`DESLOP_REVIEW` 自检回执、全量测试与 `.deb` 收据）；**仅更新 `docs/STATUS.md` 顶部与 §1.3–§1.5**（严禁动 §2/§3 表格）；
4. **严禁执行 `git commit` / `git push` / `git merge` / `git rebase` 或切换至 `main` / `platform/*`**。

---

## 四、允许修改的白名单与绝对红线

- **允许修改 / 新建**：
  - 治理与规格：`docs/decisions/DECISION-REGISTER.md`、`docs/design/dec-drafts/DEC-016-ga-relay-chat-prep.md`、`docs/specs/{README,01-*,03-*,04-*}.md`、`docs/design/DESIGN.md`（仅 §6）、`docs/STATUS.md`（仅顶部与 §1.3–§1.5）、新建 `docs/handoffs/T-027-dec028-dec016-and-win-mac-overhaul-handoff.md`。
  - 跨平台与 CI：`WINDOWS-START-HERE.md`、`MACOS-START-HERE.md`、`scripts/{setup_windows.ps1,setup_macos.sh,package_windows.ps1,package_macos.sh}`、`.github/workflows/{ci,release}.yml`。
  - 代码与测试：`crates/gridyard-{fs-atomic,storage,net,core}/`（含新建 `core_dtos.v1_4_t027.json` 与 `t027_dec028_dec016.rs`，**禁改 `core_e2e.rs` 与既有 4 份 `core_dtos.*.json`**）、`apps/desktop-tauri/src-tauri/src/**`、`apps/web-ui/{desktop/**,shared/**,tests/**}`（**禁改 `shared/error_catalog.ts`、`shared/vendor/*`**）。
- **绝对红线（严禁触碰）**：
  - `AGENTS.md`、`THIRD_PARTY_NOTICES.md`、`docs/phase0/workspace/checks/P0-SETUP.py`、`docs/tasks/active/T-027-dec028-dec016-and-win-mac-overhaul.md`（本任务卡正文）、`docs/specs/02-error-codes-and-trust-states.md`、`crates/gridyard-proto/src/error_code.rs`、`crates/gridyard-proto/tests/fixtures/*`、`crates/gridyard-core/tests/fixtures/core_dtos.{v1,v1_2_ext,v1_3_wave1,v1_3_wave2}.json`、`crates/gridyard-core/tests/core_e2e.rs`、`tests/e2e-oracle/`、`apps/desktop-tauri/src-tauri/{Cargo.toml,Cargo.lock,deny.toml,capabilities/default.json}`、`apps/web-ui/{package*.json,shared/error_catalog.ts,shared/vendor/*,portal/*}`、`crates/gridyard-web-portal/*`、`docs/design/{PRODUCT.md,DESLOP_REVIEW.md,GRIDYARD_NEXT_REFORM_DECISION.md,tokens.*,brand/,prototypes/}`、`docs/STATUS.md` §2/§3、`.gitattributes`。
  - 严禁生产 `unwrap`/`expect`/`panic`、严禁 `gridyard-fs-atomic` 外新增 `unsafe`、严禁删除磁盘用户文件、严禁开放 `B17` 门户下载、严禁在本单实施 `T3` 客户端接线、严禁放宽 G1–G14 正则。
  - **严禁执行 `git commit` / `git push` / `git merge` / `git rebase` 或切换至 `main` / `platform/*`**。

---

## 五、固定 ≤15 行五态汇报模板（严禁超行）

```text
[执行单 #12（T-027）汇报]
- 总体结论：<Pass / Pivot / Fail / Blocked / NotRun>
- 分支与文件卫生：feat/t027-dec028-dec016-and-win-mac-overhaul | 红线 diff=空 | 峰值并发=≤3 | 未 commit/push/merge
- Phase 1 治理与规格：DEC-REGISTER v2.5=<状态> | specs v1.4(02 零改)=<状态> | core_dtos.v1_4_t027=<状态>
- Phase 2 核心功能：DEC-020 互斥量隔离=<状态> | DEC-016A 双端中继聊天=<状态> | DEC-028a 单文件转发/复制=<状态> | DEC-028b 群发批次重试=<状态> | 未读同步=<状态>
- Phase 2 Win/macOS 整备：setup/START-HERE(Win+mac)=<状态> | package/ci/release=<状态> | 全仓 #[cfg] 审计发现并修复=<N>
- Phase 3 全栈门禁：root=<pass/fail> | desktop=<pass/fail> | zbus=<版本> | deny/SBOM=<状态> | web-ui=<pass/fail, G1–G14=0, Views≤600> | P0-SETUP 6/6=<状态>
- 双轨终审：Visual-Judge(截图<N>张)=<桌面 B/M/m | 门户 B/M/m> | Code-Auditor=<B/M/m> | DESIGN §6 新增=<N>
- .deb 与隔离冒烟：size=<B> | SHA-256=<前12> | ldd=<链/缺> | 冒烟=<0o600/二开/SIGTERM/残留>
- 交接单路径：docs/handoffs/T-027-dec028-dec016-and-win-mac-overhaul-handoff.md
- 未覆盖/Blocked/NotRun：<Win/macOS 实机、pwsh 解析(如无)、校园实网 P0-A、iOS Safari、dpkg -i、远端 CI 复跑、T3 接线>
- 需总控注意的异常或待拍板点：<无 / 具体项>
```

---

## 总架构师验收评语（2026-12-26，已归档）

- **裁决**：`Accept & Merge`（特性提交 `e3a8073`，`--no-ff` 合入 `main @ 201a1c9`；同步 `platform/windows` 与 `platform/macos`）。
- **独立复核收据**：红线 `diff` 为空、`P0-SETUP` 6/6 基线全匹配、根仓 617/617（含 `t027_dec028_dec016` 7/7）、桌面壳 23/23 单一 `zbus v5.19.0`、前端 165/165（全仓 G1–G14=0，5 视图 `≤551` 行）、`gates-4` 30/30、`shots-4` 69 图/115 DOM 检查、`.deb` `8,678,930 B`（SHA `7de47fc2e7be`）、`embedded.mjs` Brotli 逐字节一致、隔离冒烟（宿主机 D-Bus 会话）`0o600`/`0o700`/二开 32ms/`SIGTERM` 16ms/0 残留/0 泄密。
- **诚实边界**：第 2 轮独立视觉/代码复审问题已全量修复并回归验证，但 `shots-4` 之后的独立 PNG 读图终审记 `NotRun`；Windows 独立原型 `P0-M2`（`number_of_links()` nightly）待另卡修复；`T3` 客户端接线归下一独立卡 `T-028`，门户下载 `B17` 维持排除。
