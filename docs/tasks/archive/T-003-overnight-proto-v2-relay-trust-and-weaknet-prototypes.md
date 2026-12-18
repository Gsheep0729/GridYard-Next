# 任务卡 T-003（夜间超长深度研发任务）：协议 v2 状态机 / Peer Relay E2E / 信任隔离存储 / 弱网限速微原型（`M4–M7`）

- **任务编号**：`T-003`（夜间超长任务）
- **签发日期**：`2026-12-19`
- **基准分支**：`main`
- **目标特性分支**：`feat/t003-overnight-m4-m7-prototypes`
- **对应交接路径**：`docs/handoffs/T-003-handoff.md`

---

## 1. 任务目标与全局作用

- **本步做什么（在 Phase 0 授权与离线隔离边界内完成 4 项硬核底层预演原型与 9 原型许可闭环）**：
  1. **工作线 A（`m4-proto-v2-state-machine` + `P0-M4-proto.py`）**：验证协议 v2 无 IO 状态机与线帧（`version` / `generation` / `msg_type` / `payload`）、单调代次防复活、4 阶段 `TransferDoneAck` 断流防假成功、多文件部分失败保留语义（10 文件第 6 个注错，前 5 个完整保留 + 第 6 个 `.part` ≤500ms 清理）、12 选 10 群发收端线报文零信息泄漏，以及 **`DEC-016` 在线聊天严格仅直连、中继拒收（`ChatRelayForbidden`）**。
  2. **工作线 B（`m5-peer-relay-e2e` + `P0-M5-relay.py`）**：3 节点本地回环 Tier 2 Peer Relay（`Sender ↔ Relay ↔ Receiver`）与单层端到端 TLS 1.3 RFC 7250 Ed25519 RPK：短时双角色会话票据签发与重放/过期/错角色拒绝、Relay 零落盘（`/proc/<pid>/fd` 零临时文件）与零明文哨兵审计、Relay 主动篡改 1 字节立即触发 TLS AEAD 熔断、200 MiB 并发传输与 `CancellationToken` ≤500ms 全树排空（Relay 峰值 RSS 增量 ≤32 MiB）、以及 Relay 隧道内 `DEC-016` 聊天帧 fail-closed 拒收。
  3. **工作线 C（`m6-trust-pins-and-storage-resilience` + `P0-M6-trust-storage.py`）**：`trust_pins.json` 严格四态（`Untrusted` / `Pending` / `Trusted` / `Revoked` + `Mismatch`）与 WAL 风格 FIFO 历史追加存储（零新增 crate）：未信任态零消息/零通知/零写入、原子写与截断损坏 fail-closed、历史库截断破坏后自动 `.corrupt.<ts>` 备份重建且 `trust_pins.json` 字节完全不变、导出业务备份零私钥/零 `trust_pins.json` 隔离审计、以及 `SIGTERM` 下严格按 `stop_accept -> net_drain(<=2s) -> storage_fifo_drain -> exit` 顺序有序停机（0 丢失已提交记录、0 孤儿任务）。
  4. **工作线 D（`m3b-resume` 弱网限速扩展 + `P0-M7-weaknet.py` + `P0-B5`/SBOM 扩至 9 原型 + 全量回归）**：为 `m3b-resume` 增加向后兼容的可选 `--rate-limit-mbps <N>` 令牌桶限速；新增 `P0-M7-weaknet.py` 实测 16 Mbps 弱网限速下 50 MB 传输至 50% `SIGKILL` 续传、同 `mtime` 改内容拒绝与 `corrupted_meta` 恢复；将 M4/M5/M6 纳入 `P0-B5.py` 与 `generate_notices_and_sbom.py`（9 Cargo 原型 + frontend），重跑 `P0-B5`、`P0-M3b`、`P0-SETUP --safety-only` 与全部 `field-kit` 自检。
- **对全局的作用**：在完全不解锁 `docs/specs/`、不触碰 `crates/` / `apps/` / `tests/e2e-oracle/` 且不引入任何外部依赖的前提下，把独立验收清单 `tests/e2e-oracle/README.md` 10 项核心不变量中的第 2、3、4、5、6、8、9(局部)、10 项与新锁定的 `DEC-016` 全部在 Phase 0 微原型层实跑打穿，让后续 Phase 1 直接复用经过高强度破坏性预演的代码模版与契约，大幅降低 Phase 1 返工风险。

---

## 2. 强制环境、离线依赖锁与分支约定

1. **分支隔离**：从当前 `main` 新建特性分支 `feat/t003-overnight-m4-m7-prototypes` 施工；**严禁改动 `main`，严禁执行 `git commit / push / merge`**。
2. **Rust / Cargo 隔离环境**（每次执行 `cargo` / `rustc` 必须显式传入）：
   - `PATH=/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:$PATH`
   - `CARGO_HOME=/home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/cargo-home`
3. **零新增依赖与 100% 离线构建铁律**：
   - 新增原型 `m4` / `m5` / `m6` 的 `Cargo.toml` 必须各自声明独立 `[workspace]`（与 `m1`/`m3a`/`m3b` 一致）、`edition = "2024"`、`license = "MIT OR Apache-2.0"`、`publish = false`，**顶层与所有源码强制 `#![forbid(unsafe_code)]`** 并继承 `[lints.clippy] unwrap_used = "deny"`, `expect_used = "deny"`, `panic = "deny"`。
   - **仅允许使用以下已在 `target/phase0/cargo-home` 离线缓存的精确锁定版本依赖**（禁止联网下载或引入任何新 crate）：
     - `tokio = "=1.54.1"`、`tokio-util = "=0.7.20"`、`rustls = "=0.23.46"`、`tokio-rustls = "=0.26.6"`、`ring = "=0.17.14"`、`yamux = "=0.13.10"`、`futures = "=0.3.34"`、`blake3 = "=1.8.7"`、`zstd = "=0.13.3"`、`serde = "=1.0.230"`、`serde_json = "=1.0.149"`、`sha2 = "=0.10.9"`，以及本地安全原语 crate `fs-atomic = { path = "../m2-fs-atomic/fs-atomic" }`。
   - 严禁调用 `cargo update` 或联网 `generate-lockfile`；使用 `cargo build --release --offline` 离线生成精确 `Cargo.lock` 后立即纳入原型目录并以 `--locked --offline` 复验。
4. **禁止越权**：严禁 `sudo`/`apt`、严禁写入 `~/.cargo` 或 `~/.npm`、严禁修改 `deny.toml`、`P0-SETUP.py`、任何 `field-kit` 文件、6 份核心基线文档或 `crates/`/`apps/`/`docs/specs/`/`tests/e2e-oracle/`。

---

## 3. 精简必读指针

1. `AGENTS.md`（v1.5）与 `docs/STATUS.md`
2. 本任务卡 `docs/tasks/active/T-003-overnight-proto-v2-relay-trust-and-weaknet-prototypes.md`
3. `tests/e2e-oracle/README.md`（§2 破坏性验收不变量对照）与 `docs/decisions/DECISION-REGISTER.md`（`DEC-005` / `DEC-007` / `DEC-008` / `DEC-016`）
4. 参考已有高质量离线原型与检查器：`prototypes/m1-rpk-yamux/src/{main,tls}.rs`、`prototypes/m2-fs-atomic/fs-atomic/src/lib.rs`、`prototypes/m3b-resume/src/main.rs`、`checks/{P0-M3b,P0-B5}.py`、`prototypes/b5-license-baseline/generate_notices_and_sbom.py`

---

## 4. 允许修改白名单与只读禁区

- **允许修改白名单**：
  - `docs/phase0/workspace/prototypes/m4-proto-v2-state-machine/`（工作线 A 新建原型目录）
  - `docs/phase0/workspace/prototypes/m5-peer-relay-e2e/`（工作线 B 新建原型目录）
  - `docs/phase0/workspace/prototypes/m6-trust-pins-and-storage-resilience/`（工作线 C 新建原型目录）
  - `docs/phase0/workspace/prototypes/m3b-resume/src/main.rs`（工作线 D：仅增加向后兼容的 `--rate-limit-mbps` 可选参数，不得破坏现有 7 组 `P0-M3b` 用例，不得改动 `Cargo.toml`/`Cargo.lock`）
  - `docs/phase0/workspace/checks/P0-M4-proto.py`（工作线 A 检查器）
  - `docs/phase0/workspace/checks/P0-M5-relay.py`（工作线 B 检查器）
  - `docs/phase0/workspace/checks/P0-M6-trust-storage.py`（工作线 C 检查器）
  - `docs/phase0/workspace/checks/P0-M7-weaknet.py`（工作线 D 检查器）
  - `docs/phase0/workspace/checks/P0-B5.py` 与 `docs/phase0/workspace/prototypes/b5-license-baseline/{generate_notices_and_sbom.py,third-party-notices-template.md}`（工作线 D：将 `CARGO_PROTOTYPES` 从 6 扩充为 **9**，纳入 `m4` / `m5` / `m6`）
  - `docs/handoffs/T-003-handoff.md`（本轮新建，≤120 行）
  - `docs/STATUS.md`（仅允许更新顶部时间/写入者与第 2 节**本轮重跑的既有门禁 `P0-B5` / `P0-M3b`** 对应行，或在 §1.3 交接索引追加 `T-003`；不得在 §2 擅自修改核心门禁枚举结构）
- **绝对只读禁区（严禁触碰）**：
  - `crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、`docs/tasks/`（严禁修改本任务卡正文与归档卡！）、6 份核心基线文档（含根目录 `THIRD_PARTY_NOTICES.md`）、`docs/decisions/`、`docs/phase0/workspace/tools/*`、`docs/phase0/workspace/checks/{P0-SETUP,P0-A,P0-B1,P0-B2,P0-B3,P0-B4,P0-M1,P0-M2,P0-M3a,P0-M3b}.py`、`docs/phase0/workspace/prototypes/b5-license-baseline/deny.toml`、`docs/phase0/field-kit/`、`docs/phase0/workspace/{Cargo.toml,Cargo.lock,p0-smoke,frontend}`、旧仓 `/home/gy_ubuntu/QT_Code_gy/GridYard/GridYard`。

---

## 5. 四条夜间深度工作线分步实施清单

### 工作线 A：`m4-proto-v2-state-machine` + `P0-M4-proto.py`（协议 v2 与状态机）

1. 在 `docs/phase0/workspace/prototypes/m4-proto-v2-state-machine/` 实现独立 Rust 原型（`#![forbid(unsafe_code)]`，复用 `fs-atomic` 与 `yamux` + `blake3` + `serde`），导出结构化 JSON 事件供外部检查器审计，包含以下 **5 项硬场景**：
   - **`generation_monotonic`**：会话绑定单调递增 `generation`（数据流头 + 控制帧双向校验）；触发取消/拒绝/失败终态后注入旧代次帧，断言 100% 丢弃且会话状态绝不复活。
   - **`ack_4_stages_and_empty_dir`**：模拟 4 阶段断流注入——① 请求受理后断流、② 本地缓冲未 `flush` 前断流、③ 末块未 `sync_all`+`fs-atomic` 发布前断流、④ `TransferDoneAck` 发送前断流，以及 **0 字节空目录发布**；断言 4 组断流下发送端 `terminalState != "PeerSaved"`（绝不假报完成），且空目录可正确创建并收到 `PeerSaved`。
   - **`partial_failure_preserve`**：10 文件批量目录传输（每文件不同确定性字节）并在第 6 个文件注入摘要错配或模拟落盘故障；断言第 1–5 个文件经 `fs-atomic` 保持已落盘且 `blake3` 完整（绝不整单回滚），第 6 个文件 `.part` 在 **≤500 ms** 内清理完毕，终态摘要精确区分 5 成功 + 1 失败 + 4 未完成。
   - **`fanout_isolation_12_choose_10`**：12 个候选对端中选中 10 个群发，完整捕获发往目标 #1 的真实 `yamux` 线帧字节流；由外部 `P0-M4-proto.py` 独立断言：线帧内**0 次出现**其余 9 个接收方的 Peer ID、地址或群发总人数 `10`。
   - **`dec016_chat_direct_only`**：在 `Direct` 传输模式发送聊天帧成功送达并确认（`Pass`）；在 `Relay` 传输模式发送同一聊天帧，断言接收控制层/中继层立即 fail-closed 拒收并返回精确错误码 `"ChatRelayForbidden"`（0 字节聊天载荷送达）。
2. 编写 `docs/phase0/workspace/checks/P0-M4-proto.py`：离线编译 `--release --locked --offline`，逐项运行以上 5 组用例并断言全部指标，输出收据至 `--output-dir/result.json`（成功 `Pass / exit 0`，任一失败 `Fail / exit 20`）。

### 工作线 B：`m5-peer-relay-e2e` + `P0-M5-relay.py`（Tier 2 三节点 Peer Relay 单层 E2E）

1. 在 `docs/phase0/workspace/prototypes/m5-peer-relay-e2e/` 实现 **3 进程独立 OS 进程模型**（`relay`、`sender`、`receiver`，通过真实本地环回 TCP 建连，避免单进程内存共享自欺）：
   - `sender` 与 `receiver` 持有各自的 Ed25519 RPK 密钥并相互 pin SPKI；`relay` 进程无权访问双方任何私钥，仅签发短时双向角色会话票据（含 `session_id` / `role` / `expires_at`），验证过期、错角色复用与重放票据全部 fail-closed 拒绝；
   - `RelayReady` 握手完成后，在转发字节流上承载真正端到端 TLS 1.3 RFC 7250 RPK 加密传输（`200 MiB` 载荷，分 64 KiB 块流式读写）。
2. `docs/phase0/workspace/checks/P0-M5-relay.py` 对三进程做独立黑盒观测与故障注入（全部 **5 项硬场景**须通过）：
   - **`ticket_negative`**：过期票据、错误角色（sender 持 receiver 票据）与二次重放票据均在 `RelayReady` 前被拒绝。
   - **`relay_zero_disk_and_zero_plaintext`**：向 E2E 负载注入可识别唯一哨兵串 `GRIDYARD_E2E_SECRET_SENTINEL_20261219`，实测扫描 Relay 进程工作目录、`/proc/<relay_pid>/fd`（仅 socket 与标准描述符，0 常规写入文件）及 Relay 自带 wire 抓包转储日志，断言 **0 个临时文件、0 次出现明文哨兵串**。
   - **`relay_tamper_abort`**：在 `RelayReady` 后由 Relay 进程执行一次主动 1-bit 篡改（`--tamper-once`），断言双方 TLS 1.3 AEAD 立即报错中断，Receiver 写入 0 字节损坏应用数据。
   - **`transfer_200mib_and_cancel_drain`**：200 MiB 全量传输校验双方 `blake3` 整文件一致且 Relay 进程 `VmHWM - baseline VmRSS <= 32 MiB`；另测传输途中发送 `SIGTERM` / `CancellationToken`，三节点在 **≤500 ms** 内全部通过 `TaskTracker::wait()` 汇合并干净退出（0 孤儿进程）。
   - **`dec016_relay_chat_rejected`**：尝试经由 `m5` Peer Relay 隧道发送聊天控制帧，断言立即返回 `"ChatRelayForbidden"`，Receiver 0 聊天投递。

### 工作线 C：`m6-trust-pins-and-storage-resilience` + `P0-M6-trust-storage.py`（四态信任隔离 + 存储容错 + 有序停机）

1. 在 `docs/phase0/workspace/prototypes/m6-trust-pins-and-storage-resilience/` 实现纯 Rust 隔离原型（禁止引入 `rusqlite` 等未缓存新 crate，使用同步原子替换写 + FIFO 单写 Tokio Actor + 仅追加 CRC/长度帧 WAL 风格历史存储验证并发与隔离语义）：
   - **`trust_four_states_zero_privilege`**：实现 `Untrusted` / `Pending` / `Trusted` / `Revoked`（含公钥 `Mismatch` 锁定）。在非 `Trusted` 态下向接收路由投喂业务文件请求与聊天帧，断言：**0 条消息投递、0 条通知事件、0 条历史写入**，并立即返回拒绝错误；当且仅当人工确认跃迁至 `Trusted` 后业务帧方可执行。
   - **`trust_pins_atomic_and_fail_closed`**：并发多次更新并断电截断测试 `trust_pins.json`（走 `fs-atomic`/temp+`sync_all` 原子替换），当读取到截断/损坏的 `trust_pins.json` 时必须 fail-closed 报错拒绝信任，绝不静默降级为信任任意新公钥。
   - **`corrupt_history_recovery_and_isolation`**：注入若干已提交历史记录后截断/位翻转损坏历史文件，重开存储：断言自动将损坏库备份为 `history.wal.corrupt.<ts>` 并重建可用干净空库，同时 **`trust_pins.json` 的 SHA-256 与权限保持 100% 不变**。
   - **`backup_export_isolation`**：执行业务备份导出（JSON/归档）并审计全部产物字节与文件名：断言包含已提交历史记录，同时 **0 私钥文件、0 `trust_pins.json`、0 `PRIVATE KEY` / `PKCS8` 关键字**。
   - **`ordered_4_stage_shutdown`**：在活动网络传输（`yamux` 持续流量）与并发 500 条 FIFO 存储写入队列同时压测下发送 `SIGTERM`，按纳秒单调时间戳记录停机事件顺序，断言严格满足 `stop_accept < net_drain (<= 2000 ms) < storage_fifo_drain < exit`，全部已接收提交记录 0 丢失、0 孤儿任务。
2. 编写 `docs/phase0/workspace/checks/P0-M6-trust-storage.py`：离线编译与全 5 项破坏性验证，输出 `--output-dir/result.json`（`Pass / exit 0`）。

### 工作线 D：`m3b-resume` 弱网扩展 + `P0-M7-weaknet.py` + `P0-B5`/SBOM 扩至 9 原型 + 全量回归

1. **弱网限速扩展（`m3b-resume/src/main.rs` + `P0-M7-weaknet.py`）**：
   - 在 `docs/phase0/workspace/prototypes/m3b-resume/src/main.rs` 增加可选 CLI 参数 `--rate-limit-mbps <u64>`（缺省不传时保持全速，100% 向后兼容 `P0-M3b.py`；传正数时使用精确令牌桶按 chunk 限速发送）。
   - 新增 `docs/phase0/workspace/checks/P0-M7-weaknet.py`：以 `16 Mbps`（`2 MiB/s`）限速执行 `50 MiB` 文件传输并在 50% `SIGKILL`，验证 3 组核心续传边界（`same` 续传 + `same_mtime_content` 拒绝 + `corrupted_meta` 恢复），同时校验实测传输期速率落在 `[10.0, 22.0] Mbps` 有效限速区间且最终文件 `blake3_root` 逐字节一致（`Pass / exit 0`）。
2. **`P0-B5` 与 SBOM 扩充至 9 个 Cargo 原型**：
   - 更新 `docs/phase0/workspace/checks/P0-B5.py`、`generate_notices_and_sbom.py` 与 `third-party-notices-template.md`：将 `CARGO_PROTOTYPES` 扩充至 **9 个 Cargo 原型**（在原 6 个基础上追加 `m4-proto-v2-state-machine`、`m5-peer-relay-e2e`、`m6-trust-pins-and-storage-resilience`），并更新 `generate_notices_and_sbom.py --self-test` 校验；
   - 运行 `generate_notices_and_sbom.py` 更新模板与 `target/phase0/b5-sbom/phase0-sbom.json`。
3. **全量夜间验收与零退化回归**：
   - 全部新增/修改 `.py` 文件执行 `python3 -m py_compile`（exit `0`）；
   - 依次执行并全部通过（均须 `Pass / exit 0`）：
     - `/usr/bin/python3 -I docs/phase0/workspace/checks/P0-SETUP.py --safety-only --root "$PWD" --output-dir docs/phase0/results/<ts>-P0-SETUP-safety-t003`（跑完后将该 `--safety-only` 临时目录移入 `target/phase0/archive/` 保持 `results/` 整洁！）
     - `python3 -I docs/phase0/workspace/checks/P0-M4-proto.py --root "$PWD" --output-dir target/phase0/t003-runs/m4`
     - `python3 -I docs/phase0/workspace/checks/P0-M5-relay.py --root "$PWD" --output-dir target/phase0/t003-runs/m5`
     - `python3 -I docs/phase0/workspace/checks/P0-M6-trust-storage.py --root "$PWD" --output-dir target/phase0/t003-runs/m6`
     - `python3 -I docs/phase0/workspace/checks/P0-M7-weaknet.py --root "$PWD" --output-dir target/phase0/t003-runs/m7`
     - `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root "$PWD" --item P0-M3b --attempt 3`（确认向后兼容无退化，`Pass / exit 0`）
     - `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root "$PWD" --item P0-B5 --attempt 3`（确认 **9/9 Cargo 原型 + frontend + SBOM `--check --ensure-sbom`** 全过，`Pass / exit 0`）
     - 5 个 `field-kit` 工具 `--self-test` / `--dry-run` 全 exit `0`（注：仅检查 `verify_field_reports.py`、`phone_b4_launcher.py`、`merge_p0a_survey.py`、`export_portable_bundles.py`、`phase0_readiness_dashboard.py`）。

---

## 6. 量化验收标准与诚实五态

- **`m4` / `m5` / `m6` / `m7`（4 项均须 `Pass / exit 0`）**：全部 Rust 源码顶层 `#![forbid(unsafe_code)]`，无 `unwrap`/`expect`/`panic`（`--offline --locked` 编译无报错无警告），零新增依赖。
- **`P0-M3b`（`Pass / exit 0`）**：原有 7 组 SIGKILL 用例 100% 保持通过。
- **`P0-B5`（`Pass / exit 0`）**：`cargoPrototypeCount == 9`，`scanExitCodes == [0]*9`，`npmExit == [0]`，`sbomNoticesCheck.state == "Pass"`，`unapproved == 0`。
- **`P0-SETUP --safety-only`（`Pass / exit 0`）**：18/18 项全过，6 份核心基线 SHA-256 零变动，只读禁区零修改。
- **仓库卫生**：`docs/phase0/results/` 中本轮重跑的既有门禁（`P0-M3b`、`P0-B5`）各仅保留 1 份最新正式目录（多出的旧 attempt 归档至 `target/phase0/archive/`）；`M4–M7` 运行产物放在 `target/phase0/t003-runs/`，供总架构师查收。

---

## 7. 交接契约

1. 将本轮详细收据写入 `docs/handoffs/T-003-handoff.md`（≤120 行）：包含分支名、全部执行命令与退出码、`M4` 5 用例指标、`M5` 3 节点吞吐/RSS/哨兵审计、`M6` 四态/隔离/4 阶段停机时序、`M7` 弱网限速实测、`P0-B5` 9 原型清单与未覆盖项（诚实注明仅使用本地原子日志模拟 WAL、`rusqlite` 与跨机实网留在 Phase 1 集成）。
2. 仅更新 `docs/STATUS.md` 顶部时间/写入者（`空闲`）、§1.3 交接索引与第 2 节本轮重跑的 `P0-M3b`、`P0-B5` 行；严禁修改第 3 节 SHA 表。
3. 停手汇报，**严禁执行 `git commit / push / merge`**，等待总架构师早晨独立查收。

---

## 8. 总架构师验收评语（2026-12-19）

- **验收结论**：**`Accepted & Merged`**（合入 `main` 并归档；完整证据见 [T-003-handoff.md](../../handoffs/T-003-handoff.md)）。
- **独立源码审阅与收据核验**：全部 4 条夜间工作线均通过独立源码走查与收据核实——`M4`（5/5 `Pass`：真实 TCP/yamux 原始线帧重组与 `DEC-016` 三层 `ChatRelayForbidden`）、`M5`（5/5 `Pass`：3 独立 OS 进程 + 真 RFC 7250 Ed25519 RPK、零落盘/零明文哨兵、1-bit 篡改熔断、200 MiB `769.48 MiB/s` 与 `deltaHwm=1.14 MiB`、排空 `1.421 ms`）、`M6`（5/5 `Pass`：四态零越权、原子 `0600` 与 fail-closed、WAL 损坏隔离恢复、业务备份零密钥、`SIGTERM` 4 阶段单调时序与 `500/500` 无丢失）、`M7`（3/3 `Pass`：16 Mbps × 50 MiB 动态中点 `SIGKILL` 续传/错配/损坏恢复）；`P0-B5` 9/9 原型与 `P0-M3b` 7/7 3 GB 回归均 `Pass / exit 0`，外部 crate 维持 `449`（零新增依赖），6 份核心基线 SHA-256 零变动，所有 Rust 源码 `#![forbid(unsafe_code)]` 且零 `unwrap`/`expect`/`panic`。
- **留待 Phase 1 固化的 7 项源码审阅提示（不阻塞 Phase 0 微原型签收）**：
  1. `m4/src/proto.rs:475`：`(Syncing | Receiving, TransferDoneAck)` 略宽松，Phase 1 须严格限定仅 `Syncing -> PeerSaved`（空目录亦显式经过 `Syncing`）。
  2. `m5/src/relay.rs:160`：`active_sockets` `Vec` 只增不删，Phase 1 改为 `HashMap<u64, Arc<TcpStream>>` 并在连接结束时清理。
  3. `m5/src/relay.rs:270,305,361`：`used_tickets` / `pending` / `tamper_sessions` 缺过期淘汰与配对空闲超时，Phase 1 须补齐 TTL 驱逐。
  4. `m5/src/main.rs:271,295`：接收端按固定 `.part` 名清理并直调 `fs::hard_link`，Phase 1 须改用私有暂存目录随机临时名 + `gridyard-fs-atomic::publish_once` + `sync_dir`。
  5. `m6/src/trust.rs:154`：`let _ = write_pins_atomic(...)` 吞掉了 `mismatch_locked = true` 落盘错误，Phase 1 须保留内存锁定同时向上传播持久化错误。
  6. `m6/src/trust.rs:61`：`.trust_pins.tmp.<pid>` 依赖单写 Actor 串行化，Phase 1 须固化单写 Actor 边界并评估常量时间 SPKI 比对。
  7. `m6/src/wal.rs:114`：`.corrupt.{ts}` 秒级时间戳同秒双崩会撞名，Phase 1 改用毫秒 + 后缀序号。
- **下一步**：上述 7 项提示已纳入任务卡 `T-004` 的《Batch 2 预就绪架构简报》输入，并继续推进五级连通引擎原型（`M8`）、Web 安全压测（`M9`）与全原型汇总核验。
