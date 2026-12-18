# Batch 2 预就绪架构简报（Phase 0 `T-005` 终版输入）

> **门禁声明（必读）**：**`docs/specs/` 仍处于锁定态，本简报仅作预就绪架构输入，非 Phase 1 开工批准。** 未补齐外部实机/校园实网门禁且未获负责人书面批复前，严禁解锁 `docs/specs/` 或修改 `crates/`、`apps/`、`tests/e2e-oracle/`。

- **生成依据**：`docs/STATUS.md`（2026-12-19）、`docs/handoffs/T-002-handoff.md`、`docs/handoffs/T-003-handoff.md`、`docs/handoffs/T-004-handoff.md`、`docs/phase0/results/` 最新正式摘要、`target/phase0/t005-runs/{m9,m10}/result.json`、`target/phase0/t004-runs/{m4,m5,m6,m8}/result.json`、`target/phase0/t003-runs/m7/result.json` 与 `target/phase0/b5-sbom/phase0-sbom.json`。
- **原型总控矩阵**：`verify_phase0_prototypes.py --json` 汇总 **11/11** 齐备（`fallbackCount=0`、`missingCount=0`、`failedItems=[]`、`consistencyErrorItems=[]`、`coreTwelveGatesMutated=false`）：`rawStateCounts={Pass:10, Blocked:1}`（仅 `M2` 三端总门缺 Win/macOS），`linuxPrototypeStateCounts={Pass:11}`，实测 **`Pass / exit 0`**（0 已知软件缺陷）。

---

## 1. `M1–M10` + `B1–B5` → Phase 1 目标模块映射表

| 门禁 / 原型 | 当前诚实五态 | 来源收据 | Phase 1 目标 crate / app | 核心验证摘要 |
| :--- | :---: | :--- | :--- | :--- |
| `P0-SETUP` | `Pass` | `results/...P0-SETUP-full-6846...` | 全仓离线工具链 | 离线隔离构建、`--safety-only` 18/18 全过 |
| `P0-A` | `Blocked` | `results/...P0-A-direct-1` | `gridyard-net`（探针/诊断） | 回环/速率 `14.78 pps≤32`、突发 `14.27 pps≤16` 过；缺校园实网 |
| `P0-B1` | `Blocked` | `results/...P0-B1-attempt-3-3969...` | `apps/desktop-tauri`（Linux） | `.deb`/`lddAudit`/`Pss`/X11 IME/GNOME 托盘/Nautilus 过；余 4 项 |
| `P0-B2` | `Blocked` | `results/...P0-B2-direct-1` | `apps/desktop-tauri`（Windows） | NSIS/便携 zip/TS 严格/`aclContract=Pass`；缺 Win 实机 |
| `P0-B3` | `Blocked` | `results/...P0-B3-direct-1` | `apps/desktop-tauri`（macOS） | Info.plist/`lipo` 自测/TS 严格/`aclContract=Pass`；缺 macOS 实机 |
| `P0-B4` | `Blocked` | `results/...P0-B4-attempt-3-f9a2...` | `apps/web-ui` + `gridyard-web-portal` | Chrome/Firefox + `androidChrome` 过；仅余 `iosSafari=NotRun` |
| `P0-B5` | `Pass` | `results/...P0-B5-attempt-3-bc9a...` | 全仓许可与 SBOM 门禁 | 10/10 原型（含 `m8`）/ `11` 本地包 / 外部 `449`、`unapproved=0` |
| `P0-M1` | `Pass` | `results/...P0-M1-independent-790f...` | `gridyard-net` | `rustls` RPK + `yamux`，16/16 核验，10 任务 `0.113 ms` 汇合 |
| `P0-M2` | `Blocked`（Linux `Pass`） | `results/...P0-M2-attempt-3-d84b...` | `gridyard-fs-atomic` | 核心三端总门 `Blocked`；Linux 100/100/200、406/406 过；缺 Win/macOS |
| `P0-M3a` | `Pass` | `results/...P0-M3a-attempt-3-e9d4...` | `gridyard-web-portal` + `apps/web-ui` | `tlsHolCheck=Pass`（`0.042499 s`），3 GB RSS `+400 KiB`，强断清理 `1.175716 ms` |
| `P0-M3b` | `Pass` | `results/...P0-M3b-attempt-3-5a51...` | `gridyard-core` / `gridyard-net` | 7/7 组 3 GB `SIGKILL` 续传/源变更/损坏元数据回归全过 |
| `P0-M4` | `Pass` | `t004-runs/m4/result.json` | `gridyard-proto` | 5/5 场景（代次单调/4 阶段 ACK/部分失败/12 选 10 隔离/`DEC-016`） |
| `P0-M5` | `Pass` | `t004-runs/m5/result.json` | `gridyard-net` + `gridyard-fs-atomic` | 7/7 场景（3 进程 RPK 中继、零落盘、防覆盖、TTL 驱逐、`DEC-016`） |
| `P0-M6` | `Pass` | `t004-runs/m6/result.json` | `gridyard-storage` + `gridyard-core` | 5/5 场景（四态零越权、原子 `0600`、WAL 恢复、备份隔离、4 阶段停机） |
| `P0-M7` | `Pass` | `t003-runs/m7/result.json` | `gridyard-net` / `gridyard-core` | 3/3 场景（16 Mbps × 50 MiB 动态中点 `SIGKILL` 续传/错配/损坏） |
| `P0-M8` | `Pass` | `t004-runs/m8/result.json` | `gridyard-net` + `gridyard-core` | 6/6 场景（`DEC-004` Tier 0–4、Happy-Eyeballs、`DEC-016`、零公网） |
| `P0-M9` | **`Pass`**（exit `0`） | `t005-runs/m9/result.json` | `gridyard-web-portal` + `apps/web-ui` | 6/6 全过；`M3A-HTTP-TE-CL-001` 已在 `T-005` 闭环（0 发现） |
| `P0-M10` | `Pass` | `t005-runs/m10/result.json` | 跨模块端到端合同 | 5/5 联合负向剧本（`2047.837 ms`，`lingeringPids=[]`） |

> `P0-B-ALT`（Electron 等效复验）为 `NotRun`（仅在 Tauri 宿主触发 `Pivot` 时启用）。

---

## 2. 已实测核心基线（直接采自正式收据）

- **桌面宿主内存与冷启（`P0-B1` 最新 `gate.json`）**：默认渲染器冷启 `1111.352 ms`、`VmRSS=459.977 MiB`、去重 **`Pss=143.692 MiB`**；`WEBKIT_DISABLE_DMABUF_RENDERER=1` 冷启 **`483.238 ms`**、`VmRSS=437.09 MiB`、去重 **`Pss=129.838 MiB`**（对比 `T-002` 初采 `145.046/131.216 MiB` 同量级，`SwapPss=0`、`pssComplete=true`）。
- **Linux `.deb` 依赖闭包（`T-002` `lddAudit`）**：`2,430,136 B`；`ldd` 解析 **`127`** 个 `.so`、归属 **`111`** 个 Debian 包（`DEB_DEPENDS` 传递闭包 `292` 包），`notFound=[]`、`unownedPaths=[]`、`uncoveredPackages=[]`、`appindicatorDeclared=true`。
- **许可与 `DEC-014` 基线（`phase0-sbom.json`）**：**`cargoPrototypeCount=10`**（含 `m8`）、**`uniqueExternalCargoCrates=449`**（零新增）、**`uniqueLocalCargoPackages=11`**、`externalNpmPackages=0`、`unapprovedCargoCount=0`、`gplFamilyRequiredCount=0`、`gplFamilyDualMentionedOnlyCount=2`（`r-efi@{5.3.0,7.2.0}`）、`unknownLicenseCount=0`；**`DEC-014` 5 个 MPL-2.0 crate 全命中且零意外**：`cssparser@0.38.0`、`cssparser-macros@0.7.1`、`dtoa-short@0.3.5`、`option-ext@0.2.0`、`selectors@0.41.0`（SBOM SHA-256 `ecaa12ea6e4e9fc2bd8b63ed29758069edbb6d9da3ee1205a7c131ae4e71dd8b`）。
- **`DEC-016`（聊天仅直连）**：已在 `m4`（协议层三处 `ChatRelayForbidden`）、`m5`（3 进程 E2E `deliveredChatBytes=0`）、`m8`（Tier 2/3 `ChatRelayForbidden` vs Tier 0 `22 B` ACK）及 `m10`（联合剧本）四重实跑闭环。
- **`M5` Peer Relay 200 MiB 性能与内存对比**：`T-003` `769.48 MiB/s` / `relayDeltaHwm=1.140625 MiB` / `cancelDrainWallMs=1.421 ms` → `T-004` **`789.85 MiB/s`**（`253.212 ms`）/ **`relayDeltaHwm=1.109375 MiB`**（`3564→4700 KiB` ≤32 MiB）/ `cancelDrainWallMs=2.829 ms`（`activeSocketsAfter=0`、`orphanTasks=0`）。

---

## 3. `T-003` §8 七项源码审阅提示固化闭环表

| # | 原位置（`T-003` §8） | 固化措施与现代码位置 | `T-004` 验证收据 | 状态 |
| :---: | :--- | :--- | :--- | :---: |
| 1 | `m4/src/proto.rs:475` | 收紧为 `(SessionState::Syncing, MsgType::TransferDoneAck) => PeerSaved`（`proto.rs:479`），空目录经 `Syncing` | `t004-runs/m4/result.json`: `receivingDirectAckRejected=true`, `intermediateState="Syncing"` | `Pass` |
| 2 | `m5/src/relay.rs:160` | `active_sockets` 改 `HashMap<u64, Arc<TcpStream>>`（`relay.rs:147,193,198`），连接结束即 `remove` | `t004-runs/m5/result.json`: 全场景 `activeSocketsAfter=0`, `relayActiveSocketsAfter=0` | `Pass` |
| 3 | `m5/src/relay.rs:270,305,361` | 补齐 `prune_expired`（`relay.rs:202`）对 `used_tickets`/`pending`/`tamper_sessions` 做 TTL 与空闲驱逐 | `t004-runs/m5/result.json`: `ttl_eviction_and_socket_cleanup` 三项均 `1→0`, `pendingSocketClosedEof=true` | `Pass` |
| 4 | `m5/src/main.rs:271,295` | 引入 `StagingPaths`（`main.rs:248`）私有 `0700`/`0600` 随机暂存 + `fs_atomic::publish_once`（`main.rs:284`） | `t004-runs/m5/result.json`: `receiver_collision_no_overwrite` 拒覆写保原件，`stagingLeftovers=[]` | `Pass` |
| 5 | `m6/src/trust.rs:154` | 消除吞错，置 `entry.mismatch_locked = true`（`trust.rs:285`）同时返 `MismatchPersistFailed` | `t004-runs/m6/result.json`: `mismatchMemoryLockPreserved=true`, `mismatchPersistErrorPropagated=true` | `Pass` |
| 6 | `m6/src/trust.rs:61` | 固化 `spawn_trust_actor`（`trust.rs:180`）单写边界 + `constant_time_eq`（`trust.rs:70,284`）比对 SPKI | `t004-runs/m6/result.json`: `singleWriterActorUsed=true`, `constantTimeCompareVerified=true`, `leftoverTempFiles=0` | `Pass` |
| 7 | `m6/src/wal.rs:114` | `quarantine_corrupt_wal`（`wal.rs:88,96`）改 `.corrupt.<ts_ms>.<seq>` 毫秒+序号命名防撞名 | `t004-runs/m6/result.json`: `.1797621565555.0` / `.1`, `distinctBackups=true`, 双备份完好 | `Pass` |

> Stage 1C 报告 `cargo test` 单测新增数量：`m4` 2、`m5` 2、`m6` 3（本简报仅复核源码与 `result.json` 场景证据，未在此处重跑 `cargo test`）。

---

## 4. `M8` / `M9` / `M10` 新发现项与工具链缺口

- **`P0-M8`（`Pass` / 6/6）**：`tier0` IPv6 黑洞（`220.938 ms`）下 `51.511 ms` 回退 IPv4、可达时 IPv6 `0.288 ms` 胜出（`ipv6LoopbackAvailable=true`）；`tier1` `300 ms` 预算 `301.582 ms` 收敛（9 UDP 包，`29.843 pkt/s≤32`）；`tier2`/`tier3` 文件 `blake3` 一致且 `diskWrites=0`、聊天 `ChatRelayForbidden`（对照 Tier 0 直连 `22 B` ACK）；`tier4` `202.014 ms` 停止且 `claimedRootCause=null`；`zero_public_egress_audit` `violationCount=0`、`nonLoopbackCount=0`（5 内核套接字）。
- **`P0-M9`（`Pass` / exit `0`，6/6，`securityFindings=[]`）——`M3A-HTTP-TE-CL-001` 已在 `T-005` 闭环**：
  - 新 `p0-m3a-server` 二进制 SHA-256：**`9e62d7749132248eb0bed9b206b2b0fd5532976a00ec43684b9e018a263be359`**（替代旧 SHA `6c642345...`；`b4-m3a-build` 与 `m3a-build-dev` 一致）。
  - 修复详情（`m3a-https/src/server.rs`）：实测 `hyper 1.13.1` 在含 `Transfer-Encoding` 时会剥离 `Content-Length`，故 `boundary()` 顶层全路由拒绝 `Transfer-Encoding`（`400 Bad Request` + `no-store`/`nosniff`/`Connection: close`）；`POST /pin` 与 `POST /compat` 增 `3 s` 读体超时（`408`）与 `1024 B` 上限（`413`），且 `compat` 先验 loopback/bearer 与 JSON 类型；`/upload` 3 GB 流式路径未变（`deltaKiB=400 KiB`、`cut cleanup=1.175716 ms`）。
  - 复验结果：`te_cl_get_health` `400`（`0.707 ms`）、`te_cl_smuggle_pin` `400`（`0.711 ms`，原挂起 `5005.862 ms`）、`te_cl_complete_chunk_pin` `400`（`1.011 ms`，`pinConsumedByAmbiguousRequest=false`）；其余 5 项全过（强断上传清理 `0.342 ms`、`tasks=0`）。`cargo test` 新增 2 项真实 TCP 回归测试全过。
- **`P0-M10`（`Pass` / 5/5，`2047.837 ms`，`lingeringPids=[]`）**：纯 subprocess 串联 5 个 release 二进制（含重建后的 `m3a-https`）复验全过——四态零越权、跨三层 `DEC-016`、`m8` 5 条回环套接字零公网、WAL 双损坏隔离备份 + `trust_pins.json` 隔离 + 业务备份零秘密、`m3a` 默认 HTTP 拒连与 DER SHA-256 钉扎 `/health=200` + 停机 `1.428 ms`/`tasks=0` + `m6` 四阶段单调停机（`netDrainMs=1.189 ms`、`500/500`、零孤儿）。注：只读脚本 `P0-M10` 的 `notCovered` 字段仍留旧文本注释（实际缺陷已由 `P0-M9` 复验清零）。
- **工具链缺口（`clippy` 未安装）**：离线稳定工具链 `/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/` 仅含 `cargo`/`rustc`/`rustdoc`/`rust-{gdb,gdbgui,lldb}`，**无 `cargo-clippy`**。Phase 0 依赖 `RUSTFLAGS="-D warnings"` 与静态扫描；Phase 1 启 CI 前需离线补齐 `clippy`（及 `rustfmt`）组件。

---

## 5. 剩余解锁清单（全部关闭后方可解冻 `docs/specs/`）

| 阻塞项 | 当前缺口 | 所需条件 / 责任动作 |
| :--- | :--- | :--- |
| **`M3A-HTTP-TE-CL-001`** | **已闭环（`T-005`）** | `P0-M9` `Pass / exit 0`（6/6），`P0-M3a` / `P0-B4` / `P0-M10` / 矩阵均已复验 |
| **`P0-A`** | 缺校园 `NET-01..06` 实网 | 现场用 `target/phase0/field-bundles/campus-p0a-bundle.tar.gz` 实采并经 `merge_p0a_survey.py` 入库 |
| **`P0-B1`（余 4 项）** | `L-IME-02` / `L-TRAY-02` / `L-DND-01`(Dolphin) / `L-PKG-01` | Wayland+KDE 实机、安装 Dolphin 补测拖拽、`rpmbuild`/`appimagetool` + 无开发环境干净机安装 |
| **`P0-B2` / `P0-B3`** | 缺 Windows / macOS 实机 | 用 `windows-field-bundle.zip` / `macos-field-bundle.tar.gz` 完成真机报告并经 `verify_field_reports.py` 入库 |
| **`P0-B4`（余 1 项）** | `iosSafari=NotRun` | 用 `phone_b4_launcher.py` 完成 iOS Safari 真机 HTTPS 完整指纹 + PIN 核验并回填 |
| **`P0-M2`（三端总门）** | 缺 `windows.json` / `macos.json` | 与 `P0-B2`/`P0-B3` 同期采集 NTFS/APFS 原子抢建实机报告并重跑 `P0-M2.py` |
| **Phase 1 外部基线** | `clippy`/`rustfmt` 缺失 / `rusqlite` 未缓存 | `P0-B5` 10 原型已 `Pass`；Batch 2 解冻时离线补齐 `clippy`/`rustfmt` 与 `rusqlite` bundled 许可审查 |

---

## 6. `docs/specs/` 待解锁草案大纲与 Phase 1 CI 前置清单

> **锁定提醒**：以下仅作结构草案与前置预审计划，**当前未触碰 `docs/specs/`、`crates/` 或 `apps/`**。

- **待解锁 `docs/specs/` 4 份契约草案建议边界**：
  1. `01-proto-v2-wire-and-ack.md`：帧头不可变 `generation`、4 阶段 ACK（含 `EmptyDirOffer` 经 `Syncing`）、12 选 10 隔离、独立块续传与 `DEC-016` `ChatRelayForbidden`。
  2. `02-error-codes-and-trust-states.md`：全局错误码枚举、四态 fail-closed（含 `MismatchPersistFailed`）、`DiskPublishUnsupportedFs` 与 `R3` 诊断事实/未知分离。
  3. `03-storage-sqlite-and-backup.md`：`rusqlite` bundled + WAL 单写 FIFO Actor、`.corrupt.<ts_ms>.<seq>` 隔离重建、`trust_pins.json` 物理隔离与零私钥业务备份。
  4. `04-web-portal-security-and-phase1-cards.md`：自签 HTTPS + 完整 DER SHA-256 + 6 位 PIN、`Origin`/`Host`/禁 `TE`+有界超时、红字 HTTP 兼容门禁与 Phase 1 任务卡拆分。
- **Phase 1 CI 与依赖前置补齐**：
  - **离线工具链**：向稳定工具链离线补装 `clippy` 与 `rustfmt`，在 CI 强制执行 `[workspace.lints.clippy]`（`unwrap_used`/`expect_used`/`panic`）。
  - **`rusqlite` bundled 预审**：离线缓存 `rusqlite` + `libsqlite3-sys` 后完成 SQLite C 源码公有领域/许可核验、`deny.toml` 与 SBOM 更新，再纳入 `P0-B5` 门禁。
  - **常量时间与 HTTP 边界延续**：Phase 1 `gridyard-storage`/`core` 将 `m6` 的 `constant_time_eq` 替换为 `ring::constant_time::verify_slices_are_equal`；`gridyard-web-portal` 继承全路由拒 `Transfer-Encoding`、非流式体读超时与 `compat` 鉴权前置策略。
