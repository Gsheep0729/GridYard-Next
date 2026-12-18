# 交接报告：T-003（夜间 `M4–M7` 微原型、9 原型许可闭环与全量回归）

- **任务卡**：[T-003-overnight-proto-v2-relay-trust-and-weaknet-prototypes.md](../tasks/archive/T-003-overnight-proto-v2-relay-trust-and-weaknet-prototypes.md)（只读未改，已归档）
- **分支 / 基准**：`feat/t003-overnight-m4-m7-prototypes`（源自 `main @ 546bf64`；`main` 未改，**未执行 `git commit / push / merge`**）
- **受测平台 / 工具链**：`linux/x86_64` · `rustc 1.100.1 (20ddd0171 2026-11-25)` · `cargo` 离线隔离（`target/phase0/cargo-home`）
- **总体结论**：4 条夜间工作线（`M4` / `M5` / `M6` / `M7`）、`P0-B5`（9/9 Cargo 原型）、`P0-M3b`（7/7 3 GB `SIGKILL` 回归）、`P0-SETUP --safety-only`（18/18）及 5 个 `field-kit` 自检全部 **`Pass / exit 0`**，所有新建/修改 Rust 原型零警告、`#![forbid(unsafe_code)]`、零 `unwrap`/`expect`/`panic`、零新增外部依赖（去重外部 crate 维持 `449`）。

---

## 1. 新增与修改清单（严格位于 §4 白名单）

- **新建原型**：
  - `docs/phase0/workspace/prototypes/m4-proto-v2-state-machine/{Cargo.toml,Cargo.lock,src/{main,proto,scenarios}.rs}`
  - `docs/phase0/workspace/prototypes/m5-peer-relay-e2e/{Cargo.toml,Cargo.lock,src/{main,relay,tls}.rs}`
  - `docs/phase0/workspace/prototypes/m6-trust-pins-and-storage-resilience/{Cargo.toml,Cargo.lock,src/{main,trust,wal}.rs}`
- **新建检查器**：`docs/phase0/workspace/checks/{P0-M4-proto,P0-M5-relay,P0-M6-trust-storage,P0-M7-weaknet}.py`
- **增量扩展**：
  - `docs/phase0/workspace/prototypes/m3b-resume/src/main.rs`（仅加可选 `--rate-limit-mbps <u64>` GCRA 令牌桶与动态中点；`Cargo.toml`/`Cargo.lock` 未改）
  - `docs/phase0/workspace/checks/P0-B5.py`、`docs/phase0/workspace/prototypes/b5-license-baseline/{generate_notices_and_sbom.py,third-party-notices-template.md}`（扩充至 **9** 个 Cargo 原型，`--self-test` 增拒陈旧 6 原型模板）
- **禁区核验**：6 份核心基线 SHA-256 全部零变动（`AGENTS.md` `9c6dff69...`、`ADR-001` `79239c43...`、`phase0-verification-and-survey.md` `03ef264b...`、`B1-B6-closure-matrix.md` `218e638a...`、`tests/e2e-oracle/README.md` `5609c980...`、`THIRD_PARTY_NOTICES.md` `ef5348c6...`）；`crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、`docs/tasks/`、`docs/decisions/`、`deny.toml`、`P0-SETUP.py`、`field-kit/` 均未触碰。

---

## 2. 执行命令与退出码

| 检查 / 命令 | 退出码 | 状态 | 产物路径 |
| :--- | :---: | :---: | :--- |
| `python3 -I docs/phase0/workspace/checks/P0-M4-proto.py --root "$PWD" --output-dir target/phase0/t003-runs/m4` | `0` | `Pass` | `target/phase0/t003-runs/m4/result.json` |
| `python3 -I docs/phase0/workspace/checks/P0-M5-relay.py --root "$PWD" --output-dir target/phase0/t003-runs/m5` | `0` | `Pass` | `target/phase0/t003-runs/m5/result.json` |
| `python3 -I docs/phase0/workspace/checks/P0-M6-trust-storage.py --root "$PWD" --output-dir target/phase0/t003-runs/m6` | `0` | `Pass` | `target/phase0/t003-runs/m6/result.json` |
| `python3 -I docs/phase0/workspace/checks/P0-M7-weaknet.py --root "$PWD" --output-dir target/phase0/t003-runs/m7` | `0` | `Pass` | `target/phase0/t003-runs/m7/result.json` |
| `python3 -I .../generate_notices_and_sbom.py` + `--self-test` + `--check` | `0` | `Pass` | `target/phase0/b5-sbom/phase0-sbom.json` |
| `python3 -m py_compile`（6 个新增/修改 `.py`）+ Rust `forbid(unsafe_code)` / 零 `unwrap`/`expect`/`panic` 扫描 | `0` | `Pass` | 见工作树源码 |
| `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root "$PWD" --item P0-B5 --attempt 3` | `0` | `Pass` | `docs/phase0/results/20261218T183828932739Z-P0-B5-attempt-3-c928a61edf8c/gate.json` |
| `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root "$PWD" --item P0-M3b --attempt 3` | `0` | `Pass` | `docs/phase0/results/20261218T184051898835Z-P0-M3b-attempt-3-5a51a8f457c4/gate.json` |
| `/usr/bin/python3 -I docs/phase0/workspace/checks/P0-SETUP.py --safety-only --root "$PWD" --output-dir "$PWD/docs/phase0/results/20261218T183843Z-P0-SETUP-safety-t003"`（已移入归档） | `0` | `Pass` | `target/phase0/archive/20261218T183843Z-P0-SETUP-safety-t003/` |
| 5 个 `field-kit` `--self-test` / `--dry-run`（`verify_field_reports` / `phone_b4_launcher` / `merge_p0a_survey` / `export_portable_bundles` / `phase0_readiness_dashboard`） | `0` | `Pass` | 标准输出全绿（424 ms） |

---

## 3. 四条工作线核心实测指标

### 3.1 `P0-M4`（协议 v2 状态机，5/5 `Pass`，零编译警告）
- **`generation_monotonic`**：3 终态（`Cancelled` / `Rejected` / `Failed`，代次 1/2/3）；非单调重开拒收 `9` 次；注入旧代次与终态迟到帧 `27/27` 丢弃、`resurrectionCount=0`、`dataBytesAcceptedAfterTerminal=0`；回环 `yamux` 旧代次与终态 `StreamHeader` 均拒收。
- **`ack_4_stages_and_empty_dir`**：阶段 1–3 断流均 `finalFileExists=false`、`partFileExists=false`、`senderTerminalState=Failed`；阶段 4（已发布但 `TransferDoneAck` 发送前断流）`receiverPublished=true`、`finalFileExists=true`、`senderTerminalState=Failed`（零假报完成）；`emptyDir` 获 `PeerSaved`（`bytes=0`, `entryCount=1`, `childCount=0`）。
- **`partial_failure_preserve`**：10 文件第 6 个注错；前 5 个经 `fs-atomic` 保留且 Python 独立逐字节核验一致；`file_06.bin` `.part` 清理耗时 **`0.423 ms`**（≤500 ms），`partExistsAfter=false`；终态精确区分 5 成功 + 1 失败 + 4 未完成。
- **`fanout_isolation_12_choose_10`**：12 选 10 真实送达；捕获目标 #1 原始 TCP/yamux 线帧 `2605 B`（重组 stream 1 `2509 B`）；独立审计其余 9 台及排除 2 台 `leakedIds=[]`、`leakedAddrs=[]`、`leakedKeywords=[]`、`countTenInOfferMetadata=false`（注：原始 JSON 含随机 `blake3_hex` 子串，故 `countTenInRawOfferJsonIncludingDigest=true`）。
- **`dec016_chat_direct_only`**：`Direct` 送达 `1` 条（`60 B`）并收 `ChatAck`；`Relay` 发送端、接收端与 `StreamKind::Chat` 流头均返回 `"ChatRelayForbidden"`，`deliveredCount=0`、`deliveredBytes=0`。

### 3.2 `P0-M5`（Tier 2 三独立 OS 进程 Peer Relay E2E，5/5 `Pass`，零编译警告）
- **`ticket_negative`**：过期（`TicketExpired`）、错角色（`TicketRoleMismatch`）与重放（`TicketReplayed`）均在 `RelayReady` 前拒收。
- **`relay_zero_disk_and_zero_plaintext`**：内存控制口导出 `262144 B` 线样（零落盘）；`sentinelInReceiverPlaintext=true`、`sentinelInRelayWire=false`、`relayCwdFiles=[]`、`relayRegularFdsObserved=[]`（仅 `pts/pipe/anon_inode/socket`）。
- **`relay_tamper_abort`**：`RelayReady` 后翻转 1 bit，接收端 TLS 1.3 AEAD 报错 `cannot decrypt peer's message`（exit 20），`finalFileExists=false`、`partFileExists=false`、`appBytesCommitted=0`。
- **`transfer_200mib_and_cancel_drain`**：`200 MiB`（`209,715,200 B`）耗时 **`259.91 ms`**（**`769.48 MiB/s`**），双端 `blake3` 一致（`2c99a93c...`）；Relay `baselineRss=3516 KiB`、`peakHwm=4684 KiB`、**`deltaHwm=1.14 MiB`**（≤32 MiB）；三进程并发 `SIGTERM` 总排空 **`1.421 ms`**（`sender=0.110 ms` / `receiver=0.577 ms` / `relay=0.002 ms`，全 `orphanTasks=0`）。
- **`dec016_relay_chat_rejected`**：中继 E2E 隧道内发聊天帧，双端返回 `"ChatRelayForbidden"`，`deliveredChatCount=0`、`deliveredChatBytes=0`、`appBytesCommitted=0`。

### 3.3 `P0-M6`（四态信任隔离 / 存储容错 / 4 阶段停机，5/5 `Pass`，零编译警告）
- **`trust_four_states_zero_privilege`**：`Untrusted` / `Pending` / `Revoked` 与 `Trusted` 错 SPKI（`TrustMismatch` 锁定）下 `delivered=0`、`notifications=0`、`historyWrites=0`；人工确认转 `Trusted` 后 `2/2/2` 正常执行。
- **`trust_pins_atomic_and_fail_closed`**：20 并发单写更新落盘 `0600` 无撕裂；截断 JSON 与脏字节（`{broken`）均 fail-closed 返回 `TrustPinsCorrupted`。
- **`corrupt_history_recovery_and_isolation`**：位翻转+截断 `history.wal` 后重开自动备份至 `history.wal.corrupt.1797619034` 并重建可写空库；`trust_pins.json` SHA-256（`e97d0e8f...`）与权限（`0600`）100% 不变。
- **`backup_export_isolation`**：独立审计仅导出 `business_backup.json`（`12` 条记录），`0` 私钥/`trust_pins.json`、`secretsFound=0`。
- **`ordered_4_stage_shutdown`**：`500` 条 FIFO 压测下 `committedAtSigterm=11` 时收 `SIGTERM`，单调纳秒时序 `stop_accept (22.64 ms) < net_drain (24.85 ms, delta 2.21 ms ≤ 2000 ms) < storage_fifo_drain (1049.28 ms, delta 1024.43 ms) < exit (1049.51 ms)`；`drainedCount=500`、独立重扫 `independentWalFrameCount=500`、`orphanNetTasks=0`、`orphanStorageTasks=0`。

### 3.4 `P0-M7`（16 Mbps 弱网限速断点续传，3/3 `Pass`）与 `P0-B5`/`P0-M3b` 回归
- **`P0-M7`**（`50 MiB = 52,428,800 B`，中点 `26,000,000 B`，区间 `[10.0, 22.0] Mbps`）：
  - `same`：interrupt `15.895 Mbps`（`13.086 s`）→ recover `15.902 Mbps`（`13.296 s`），`reason=resume`，`start=26,000,000`，`byteEqual=true`。
  - `same_mtime_content`：interrupt `15.938 Mbps` → recover `15.955 Mbps`（`26.289 s`），`reason=manifest_mismatch`，`start=0`，`byteEqual=true`。
  - `corrupted_meta`：interrupt `15.935 Mbps` → recover `15.955 Mbps`（`26.288 s`），`reason=corrupted_meta`，`start=0`，`byteEqual=true`。
- **`P0-M3b`**：`Pass / exit 0`（零警告，7/7 3 GB `SIGKILL` 用例全过，向后兼容无退化）。
- **`P0-B5`**：`Pass / exit 0`，`cargoPrototypeCount=9`（`m1-rpk-yamux`、`m2-fs-atomic`、`m3a-https`、`m3b-resume`、`b1-tauri-linux`、`p0-a-net-probe`、`m4-proto-v2-state-machine`、`m5-peer-relay-e2e`、`m6-trust-pins-and-storage-resilience`），`scanExitCodes=[0]*9`，`npmExit=[0]`，`sbomNoticesCheck=Pass`，`uniqueExternalCargoCrates=449`，`uniqueLocalCargoPackages=10`，`unapproved=0`，`gplFamilyRequired=0`，`unknownLicense=0`，`dec014Mpl20=5/5`，`gitInvariance` 为 `true`。

---

## 4. 仓库卫生、未覆盖项与遗留说明

- **仓库卫生**：`target/phase0/archive/` 已归档本轮 `20261218T183843Z-P0-SETUP-safety-t003` 与一次并发抢槽产生的 `20261218T183953001427Z-P0-M3b-attempt-3-9b8753d81ef3`（`serial-slot-busy`）；`docs/phase0/results/` 仅新增 1 份最新 `P0-B5` 与 1 份最新 `P0-M3b` 正式目录（未触碰历史已追踪摘要）；无残留 `p0-m*` 后台进程。
- **诚实未覆盖项**：
  1. `M6` 使用本地仅追加 BLAKE3 帧日志（`history.wal`）模拟 WAL 语义，真实 `rusqlite` bundled SQLite 引擎留在 Phase 1 集成；`trust_pins.json` 为内部单写状态文件采用临时文件+`sync_all`+原子替换（非用户接收文件，初次创建走 `fs-atomic`），Windows NTFS ACL 与 macOS Keychain 留待跨端实测。
  2. `M4`–`M7` 均为 Linux 本地回环验证；跨机校园隔离 AP 转发、QUIC/WSS 443 Tier 3 服务端中继、真实无线丢包/抖动（无 `sudo` 未启用 `tc netem`）及 3 GB 全量弱网耗时未覆盖（3 GB 全速由 `P0-M3b` 覆盖）。
  3. 本轮未触碰既有的 `Blocked` 跨端/真机/校园实网门禁（`P0-A` / `P0-B1` / `P0-B2` / `P0-B3` / `P0-B4` / `P0-M2`）。
- **待总架构师动作**：审阅 `feat/t003-overnight-m4-m7-prototypes` 上的源码与收据，确认后合入 `main` 并归档任务卡 `T-003`。
