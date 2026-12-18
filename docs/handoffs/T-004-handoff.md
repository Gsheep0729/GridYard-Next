# T-004 交接报告（夜间主控 + 同模型多智能体 4 阶段流水线）

- **任务卡**：[T-004-conn-engine-web-hardening-and-batch2-prep.md](../tasks/archive/T-004-conn-engine-web-hardening-and-batch2-prep.md)（只读未改，已归档）
- **分支 / 基线**：`feat/t004-conn-engine-web-hardening-and-batch2-prep`（基准 `main` @ `2a7c14eaf1f9ee02d9aa78f62a3c9237dff4b9d2`，**未执行 commit / push / merge**）
- **日期**：`2026-12-19`
- **总体结论**：`Stage 0–4` 全部推进完毕，Stage 4 独立只读审计 **`PASS_WITH_HONEST_M9_DEFECT`**（0 阻断项）；**因 `P0-A` / `P0-B1`（4 项）/ `P0-B2` / `P0-B3` / `P0-B4`（iOS）/ `P0-M2`（Win+macOS）仍处 `Blocked` 且 `P0-M9` 检出 `M3A-HTTP-TE-CL-001`，已在硬门停机**。

## 1. 主控与子智能体模型配置核验（`Model: "inherit"` 强制一致）

| 阶段 / 角色 | 会话 ID | 模型配置 | 职责范围与结论 |
| :--- | :--- | :--- | :--- |
| Coordinator | `330c38d4-a685-4e1c-a5eb-a402b5e399c3` | 主控（Gemini Helium (XHigh)） | Stage 0 基线/建分支、Stage 3 串行 `P0-B5`/`P0-SETUP`/`field-kit`、交接停机 |
| `Worker-A-M8` | `f7165606-442a-45f7-95d2-6b1b536a9b13` | `Model: "inherit"`（同主控） | Stage 1A：`m8-five-tier-conn-engine` + `P0-M8-conn-engine.py`（`Pass / exit 0`） |
| `Worker-B-M9` | `b68a270d-279a-44df-a7d6-a121bad041a3` | `Model: "inherit"`（同主控） | Stage 1B：`P0-M9-web-hardening.py` 黑盒对抗 `m3a-https`（诚实 `Fail / exit 20`） |
| `Worker-C-M4M6` | `e3fed1d1-5e1d-4351-9e02-7aabdf35f3d3` | `Model: "inherit"`（同主控） | Stage 1C：`T-003` §8 七项 `M4–M6` 固化 + 回归（均 `Pass / exit 0`） |
| `Worker-D-MatrixDrill` | `f978de5e-efe5-45a8-a966-072b86eb1780` | `Model: "inherit"`（同主控） | Stage 1D：`verify_phase0_prototypes.py`；Stage 2：`P0-M10` + 简报（`Pass / exit 0`） |
| `Auditor` | `9f948025-eb01-4e31-8db8-a699c70553ad` | `Model: "inherit"`（同主控） | Stage 4：独立只读红队审计（`PASS_WITH_HONEST_M9_DEFECT`，0 阻断） |

## 2. 实际执行命令与退出码汇总

| 命令 / 检查 | 退出码 | 状态 / 说明 |
| :--- | :---: | :--- |
| `sha256sum`（6 份核心基线文档） | `0` | 6/6 与 `docs/STATUS.md` §3 完全一致（Stage 0 & Stage 4 双重核验） |
| `python3 -m py_compile`（全部 9 个新增/修改 `.py`） | `0` | 全部语法通过 |
| `cargo test --locked --offline`（`RUSTFLAGS="-D warnings"`，`m4`/`m5`/`m6`） | `0` | `m4` 2/2、`m5` 2/2、`m6` 3/3 通过，零警告 |
| `cargo clippy --all-targets --locked --offline -- -D warnings` | `101` | 离线工具链未安装 `clippy`（改用 `RUSTFLAGS="-D warnings"` + 静态扫描） |
| `python3 -I .../P0-M8-conn-engine.py --root "$PWD" --output-dir target/phase0/t004-runs/m8` | `0` | `Pass`（6/6，零新增 crate） |
| `python3 -I .../P0-M9-web-hardening.py --root "$PWD" --output-dir target/phase0/t004-runs/m9` | `20` | 诚实 `Fail`（5/6 `Pass`，暴露 `M3A-HTTP-TE-CL-001`） |
| `python3 -I .../P0-M4-proto.py --root "$PWD" --output-dir target/phase0/t004-runs/m4` | `0` | `Pass`（5/5，零警告） |
| `python3 -I .../P0-M5-relay.py --root "$PWD" --output-dir target/phase0/t004-runs/m5` | `0` | `Pass`（7/7，零警告） |
| `python3 -I .../P0-M6-trust-storage.py --root "$PWD" --output-dir target/phase0/t004-runs/m6` | `0` | `Pass`（5/5，零警告） |
| `python3 -I .../P0-M10-cross-proto-drill.py --root "$PWD" --output-dir target/phase0/t004-runs/m10` | `0` | `Pass`（5/5，`2031.154 ms`，`lingeringPids=[]`） |
| `python3 -I .../generate_notices_and_sbom.py` / `--self-test` / `--check` | `0` | `Pass`（10 原型，拒陈旧 9 原型模板断言通过） |
| `python3 -I .../verify_phase0_prototypes.py --self-test` | `0` | `Pass`（7/7 模拟用例） |
| `python3 -I .../verify_phase0_prototypes.py --root "$PWD" --json` | `20` | 11/11 齐备、`fallbackCount=0`、`M9=Fail`、`M2=Blocked(linux=Pass)` |
| `/usr/bin/python3 -I .../run_gate.py --root "$PWD" --item P0-B5 --attempt 3` | `0` | `Pass`（10/10 `[0]*10`，npm `[0]`，SBOM `Pass`） |
| `/usr/bin/python3 -I .../P0-SETUP.py --safety-only --root "$PWD" --output-dir ...` | `0` | `Pass`（18/18；已归档 `target/phase0/archive/20261218T192331Z-P0-SETUP-safety-t004`） |
| 5 个 `field-kit` 工具 `--self-test` / `--dry-run` | `0` | 5/5 全过；`phase0_readiness_dashboard.py` 实盘仍判 `BLOCKED` |

## 3. 各工作包实测摘要

### 3.1 `M8` 五级智能连通引擎（`Pass / exit 0`）
- 收据：[result.json](../../target/phase0/t004-runs/m8/result.json) · 二进制：`target/phase0/targets/m8/release/p0-m8-five-tier-conn-engine`（49 外部 crate，相对 449 并集 `new_crates=[]`，`ipv6LoopbackAvailable=true`）。
- 6/6 场景：① `tier0_dual_stack_happy_eyeballs`（真实 `[::1]` 黑洞 `220.938 ms` 超时、IPv4 `51.511 ms` 胜出；双可达 IPv6 `0.288 ms` 胜出）；② `tier1_hole_punch_bounded_timeout`（`budgetMs=300` / `elapsedMs=301.582` / `9` 包 `29.843 pkt/s`，降级 Tier 2）；③ `tier2_peer_relay_and_dec016`（`262144 B` `blake3` 一致、`diskWrites=0`、三层 `ChatRelayForbidden`、`deliveredChatBytes=0`）；④ `tier3_server_relay_framed_and_dec016`（`393216 B` `blake3` 一致、零落盘、`ChatRelayForbidden` 对照 Tier 0 直连 `ChatAck` `22 B`）；⑤ `tier4_honest_diagnostics_r3`（`claimedRootCause=null`，`observedFacts=5` / `unknowns=3`）；⑥ `zero_public_egress_audit`（静态 6 文件 `violationCount=0`、运行期 5 条内核套接字 `nonLoopbackCount=0`）。

### 3.2 `M9` Web 门户黑盒对抗（诚实 `Fail / exit 20`；`m3a-https` 零改动）
- 收据：[result.json](../../target/phase0/t004-runs/m9/result.json) · 二进制：`target/phase0/b4-m3a-build/release/p0-m3a-server`（SHA-256 `6c642345...`）。
- 5/6 `Pass`：`concurrent_wrong_pin_race`（`4×401`/`6×423`/`0×500`，`generation 0→1`，第 11 次真 PIN 仍 `423`）；`tls_semaphore_hol_isolation`（16 路半开拒第 17 次，释放及 5.3s 超时驱逐后均恢复 `200`）；`ws_rapid_abort_and_generation_kick`（20/20 RST 重连，踢旧 WS `43.177 ms`，旧 token 拒 `403`）；`http_compat_ack_and_immediate_close`（默认关、错 ACK `403`、真 ACK `200`、再关即拒）；`abrupt_upload_cleanup_and_clean_stop`（32 MiB RST 后 `3.946 ms` 清理、`stopped=true`/`tasks=0`）。
- 1/6 `Fail`：**`host_origin_and_header_smuggling`**——T-004 基础探测（伪造/双 `Host`/`Origin`、双 `CL`、CRLF、缺 `Origin` WS 升级且未消费 PIN）全过，但额外 RFC 9112 §6.3 `TE+CL` 探测发现 **`M3A-HTTP-TE-CL-001`（medium）**：`GET /health` 双头返 `200`、不完整 chunked `POST /pin` 挂起 `5005.862 ms`、完整 chunked `POST /pin` 双头返 `200` 且消费 PIN（日志与 JSON 已脱敏为 `<VALID_PIN>`，无明文泄漏）。**未改 `m3a-https`，留待总架构师晨间裁决**。

### 3.3 `M4–M6` 固化 `T-003` §8 七项审阅提示（全 `Pass / exit 0`）
- 收据：`target/phase0/t004-runs/{m4,m5,m6}/result.json`（`m5/Cargo.lock` 仅新增本地路径 `p0-m2-fs-atomic-primitive 0.1.0`，零新增外部 crate）。
- ① `m4/src/proto.rs:479` 仅 `(Syncing, TransferDoneAck) => PeerSaved`、`EmptyDirOffer` 经 `Syncing`（`receivingDirectAckRejected=true`）；② `m5/src/relay.rs:147,193-199` `active_sockets` 改 `HashMap<u64, Arc<TcpStream>>` 且全路径移除（收尾 `0`）；③ `m5/src/relay.rs:202` `prune_expired` 淘汰过期 `used_tickets`/`tamper_sessions`/`pending`（`ttl_eviction` 三项 `1→0`）；④ `m5/src/main.rs:248,284` 私有 `0700`/`0600` 随机暂存 + `fs_atomic::publish_once` + `sync_dir`（`Collision` 保原件、`stagingLeftovers=[]`；200 MiB `789.85 MiB/s`、`deltaHwm=1.109 MiB`、`cancelDrainWallMs=2.829`）；⑤ `m6/src/trust.rs:285-290` `MismatchPersistFailed` 保留内存锁定并传播写入错（`0o555` 负向通过）；⑥ `m6/src/trust.rs:70,180,284` `spawn_trust_actor` 单写 + `create_new` 随机 `0600` 临时名 + `constant_time_eq`；⑦ `m6/src/wal.rs:88,96` `.corrupt.<ts_ms>.<seq>` 防撞名（同毫秒双损坏 `.1797621565555.0/.1`、`500/500`、`netDrainMs=3.26`）。

### 3.4 `M10` 联合负向演练与预就绪简报
- `P0-M10`（[result.json](../../target/phase0/t004-runs/m10/result.json)）：串联 `m4`/`m5`/`m6`/`m8`/`m3a` 五步全 `Pass`（未信零越权 → 直连 vs 中继 `DEC-016` → 5 条回环套接字零公网 → 双损坏 WAL 与零私钥备份 → `m3a` 默认 HTTP 关与优雅停机 + `m6` 4 阶段单调停机 `500/500`）。
- 预就绪简报：[batch2-pre-readiness-brief.md](batch2-pre-readiness-brief.md)（`85` 行 ≤160，顶部显式标注 `docs/specs/` 仍锁定）。注：简报于 Stage 2 编写，其中 `cargoPrototypeCount=9` / `uniqueLocalCargoPackages=10` 已在 Stage 3 更新为 **`10` / `11`**。

## 4. `P0-B5` 10 原型清单与仓库卫生

- **正式目录**：`docs/phase0/results/20261218T192322159481Z-P0-B5-attempt-3-4a7888455b30/`（`gate.json` `Pass`，待晨间 `git add -f`；旧 T-003 目录 `20261218T183828932739Z-P0-B5-attempt-3-c928a61edf8c` 已归档至 `target/phase0/archive/`）。
- **10 Cargo 原型**（`scanExitCodes=[0]*10`）：`m1-rpk-yamux`、`m2-fs-atomic`、`m3a-https`、`m3b-resume`、`b1-tauri-linux`、`p0-a-net-probe`、`m4-proto-v2-state-machine`、`m5-peer-relay-e2e`、`m6-trust-pins-and-storage-resilience`、`m8-five-tier-conn-engine` + `frontend`（`license-checker` exit `0`）。
- **SBOM / 模板**：外部去重 **`449`**（零新增）、本地 **`11`**、npm 外部 **`0`**、`unapproved=0`、`gplFamilyRequired=0`、`unknownLicense=0`、`dec014Mpl20=5/5`；SBOM SHA-256 `ecaa12ea6e4e9fc2bd8b63ed29758069edbb6d9da3ee1205a7c131ae4e71dd8b`；模板 SHA-256 `df00e5e7b148615f716d33678daa5d309f8c9822c4d89c2deabd82b42a93c4ed`。
- **进程与禁区**：`pgrep -af 'p0-m(3a|4|5|6|8)'` 无残留；`crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、`docs/tasks/`、`m3a-https/`、6 基线文档零改动。

## 5. Stage 4 审计观察项与诚实未覆盖项

- **非阻断观察项**（0 阻断）：① `verify_phase0_prototypes.py:242-245,266-269` 对父子一致的 `M9=Fail` 仍列入 `consistencyErrorItems: ["M9"]`（不影响 `exitCode=20`，下轮可收紧）；② `batch2-pre-readiness-brief.md:20,41` 保留 Stage 2 的 `9`/`10` 预注（最新为 `10`/`11`）；③ `m6/src/trust.rs:70` `constant_time_eq` 循环上界 `a.len().max(b.len())` 对定长 SPKI hex 可接受。
- **未覆盖 / 外部阻塞**：① 离线工具链缺 `clippy`；② **`M3A-HTTP-TE-CL-001`** 待裁决修复方案并纳入 `gridyard-web-portal`；③ 外部实机/实网门禁仍 `Blocked`（`P0-A` 校园 6 场景、`P0-B1` 4 项、`P0-B2`/`P0-B3` Win+macOS、`P0-B4` iOS Safari、`P0-M2` Win+macOS）；④ `rusqlite`、`docs/specs/` 冻结与 Phase 1 代码尚未解锁。
