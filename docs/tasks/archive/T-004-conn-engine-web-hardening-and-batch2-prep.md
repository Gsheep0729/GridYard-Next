# 任务卡 T-004（`/teamwork` 夜间主控+多智能体推进版）：五级连通引擎 / Web 安全对抗 / `M4–M6` 固化 / 跨原型演练与 Batch 2 预就绪

- **任务编号**：`T-004`（`/teamwork` 主控 + 子智能体多阶段流水线）
- **签发日期**：`2026-12-19`
- **基准分支**：`main`
- **目标特性分支**：`feat/t004-conn-engine-web-hardening-and-batch2-prep`
- **对应交接路径**：`docs/handoffs/T-004-handoff.md`

---

## 1. 任务目标与全局作用

- **本步做什么（按开发路线在 Phase 0 授权与 100% 离线边界内，用“主控 + 并行子智能体 + 串行集成 + 独立只读审计”一口气跑完 4 个递进阶段，免去夜间反复人工复制提示词）**：
  1. **阶段 1（并行开发 — 零冲突分域）**：
     - **`M8` 五级智能连通引擎**（`m8-five-tier-conn-engine` + `P0-M8-conn-engine.py`）：`DEC-004` Tier 0 双栈 Happy-Eyeballs 竞速回退 → Tier 1 有界直连打洞超时 → Tier 2 Peer Relay 回退 → Tier 3 帧式 Server Relay 回退 → Tier 4 事实/未知分离诊断（`R3`），叠加 **`DEC-016` 聊天仅直连** 与 **`tests/e2e-oracle` #7 零公网出口**审计。
     - **`M9` Web 门户安全与并发对抗**（`P0-M9-web-hardening.py`）：只读黑盒压测现有 `m3a-https` 二进制（6 项对抗用例，绝不擅改被测源码）。
     - **`M4–M6` 7 项源码审阅提示闭环固化**：原地修复 `T-003` 总架构师验收评语 §8 点名的 7 项微原型隐患并补充回归断言（严禁删减/放宽既有断言），重跑 `P0-M4`/`P0-M5`/`P0-M6`。
     - **原型总控矩阵初稿**：新建纯标准库只读汇总器 `verify_phase0_prototypes.py`（聚合 `M1–M10`）。
  2. **阶段 2（跨原型联合演练 + Batch 2 预就绪简报）**：
     - 新增 **`P0-M10-cross-proto-drill.py`**（纯 Python 编排 `m4`/`m5`/`m6`/`m8`/`m3a` 现有二进制，不新增 Cargo 依赖），串演“四态未信零越权 → 直连/中继 `DEC-016` 判别 → 零公网出口 → 损坏恢复与备份隔离 → 停机汇合”联合负向剧本。
     - 在 `docs/handoffs/batch2-pre-readiness-brief.md`（≤160 行，严禁触碰锁定的 `docs/specs/`）沉淀 `M1–M10` + `B1–B5` 实测数据、7 项固化闭环状态及未来 `crates/gridyard-*` 映射表。
  3. **阶段 3（主控独占串行门禁与许可闭环）**：
     - 将 `m8-five-tier-conn-engine` 纳入 `P0-B5.py`、`generate_notices_and_sbom.py` 与 `third-party-notices-template.md`（**9 → 10 个 Cargo 原型**），重新生成 SBOM（如 `m5` 添加本地 `fs-atomic` 依赖，同步复验 10/10 离线扫描），串行运行 `P0-B5`、`P0-SETUP --safety-only`、`verify_phase0_prototypes.py` 与 5 个 `field-kit` 自检。
  4. **阶段 4（独立只读审计员闭环复核 → 诚实停机交接）**：
     - 由独立只读审计子智能体执行红队核查（6 基线 SHA、只读禁区、零伪造断言、零 `unsafe`/`unwrap`/`expect`/`panic`、零残留进程、结果目录卫生）；如发现问题，由主控派回对应责任智能体修复（最多 2 轮收敛）并复验后停手交接。
- **对全局的作用**：`T-004` 收口后，`DEC-001`~`DEC-016` 与 `tests/e2e-oracle` 全部 10 项核心不变量在 Linux 微原型层实现 **100% 实跑闭环 + 7 项源码隐患清零**；负责人补齐跨端/真机/校园实网（`P0-A`、`P0-B1` 4 项、`P0-B4` iOS、`P0-M2/B2/B3` Win+macOS）后即可零返工进入 Batch 2 规格冻结与 Phase 1。

---

## 2. 分支、隔离环境与 `/teamwork` 硬红线

1. **分支隔离**：仅**主控（Coordinator）**负责在开局从 `main` 创建并切换到 `feat/t004-conn-engine-web-hardening-and-batch2-prep`；所有子智能体在主控建好分支后按分域白名单并行施工。**严禁改动 `main`，严禁执行 `git commit / push / merge`**。
2. **Rust / Cargo 隔离环境**（每次执行 `cargo`/`rustc` 必须显式传入）：
   - `PATH=/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:$PATH`
   - `CARGO_HOME=/home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/cargo-home`
   - 为防并行编译写冲突，各子智能体构建时**必须显式指定独立 `CARGO_TARGET_DIR`**（如 `target/phase0/targets/m8`、`.../m4`、`.../m5`、`.../m6`）。
3. **零新增外部依赖与 100% 离线构建**：
   - `m8-five-tier-conn-engine/Cargo.toml` 须声明独立 `[workspace]`、`edition = "2024"`、`license = "MIT OR Apache-2.0"`、`publish = false`，强制 `[lints.rust] unsafe_code = "forbid"` 与 `[lints.clippy] unwrap_used = "deny"`, `expect_used = "deny"`, `panic = "deny"`。
   - **仅允许复用已离线缓存的精确版本 crate**：`tokio = "=1.54.1"`、`tokio-util = "=0.7.20"`、`serde = "=1.0.230"`、`serde_json = "=1.0.149"`、`blake3 = "=1.8.7"`、`ring = "=0.17.14"`（`m5` 可额外引用本地路径 crate `fs-atomic = { package = "p0-m2-fs-atomic-primitive", path = "../m2-fs-atomic/fs-atomic", version = "=0.1.0" }`）。严禁联网、严禁 `cargo update`。
4. **模型一致性铁律（主控 + 子智能体同模型）**：主控派发的**每一个**子智能体（`Worker-A/B/C/D`、`Auditor` 及返工补修子智能体）**必须使用与主控完全相同的模型**（`invoke_subagent` 强制传 `Model: "inherit"`；`/teamwork` / `swarm` 留空 `model` 继承主控自身模型或显式指定同一模型名），严禁私自降级为更小模型；最终交接报告须列出各子智能体实际模型配置。
5. **串行锁与防冲突铁律（`/teamwork` 必守）**：
   - **`target/phase0/serial.lock` 全局互斥**：子智能体**严禁**调用 `run_gate.py`、`with_env.py` 或 `P0-SETUP.py --safety-only`！所有共享串行槽门禁与 `docs/STATUS.md`、`P0-B5.py`、`generate_notices_and_sbom.py`、`docs/handoffs/T-004-handoff.md` **仅限主控在阶段 3/4 独占执行**。
   - **动态端口隔离**：所有回环测试一律绑定 `127.0.0.1:0`（或 `[::1]:0`）及各自独立输出目录（`target/phase0/t004-runs/{m4,m5,m6,m8,m9,m10}/`），禁止硬编码端口或互删目录。
6. **Phase 0 绝对停止门**：哪怕全部阶段提前跑完，**严禁进入 Phase 1**（严禁触碰 `crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`），必须诚实停在 `T-004` 交接态等待总架构师查收与用户补齐外部硬件门禁。

---

## 3. 精简必读指针（按角色分发，勿全仓塞入上下文）

- **主控必读**：`AGENTS.md`（v1.5）、`docs/STATUS.md`、本任务卡、`docs/tasks/archive/T-003-overnight-proto-v2-relay-trust-and-weaknet-prototypes.md` §8。
- **Worker-A（`M8`）**：本卡 §5 阶段 1A、`docs/adr/ADR-001-architecture.md` §3、`docs/decisions/DECISION-REGISTER.md`（`DEC-004`/`DEC-016`）。
- **Worker-B（`M9`）**：本卡 §5 阶段 1B、`docs/phase0/workspace/prototypes/m3a-https/src/{lib,server}.rs`、`docs/phase0/workspace/checks/P0-M3a.py`。
- **Worker-C（`M4–M6` 固化）**：本卡 §5 阶段 1C、`docs/tasks/archive/T-003-*.md` §8、对应 `m4/m5/m6` 与 `P0-M4/M5/M6` 源码。
- **Worker-D（矩阵与简报）**：本卡 §5 阶段 1D/2、`docs/handoffs/T-003-handoff.md`、`docs/phase0/workspace/checks/P0-B5.py`。
- **Auditor（独立只读审计）**：`AGENTS.md` §2–§3、`docs/STATUS.md` §3 SHA 表、本卡 §4/§6。

---

## 4. 严格分域白名单与只读禁区（Single-Writer 矩阵）

| 角色 | 唯一可写路径（严禁越界） |
| :--- | :--- |
| **主控（Coordinator）** | 建分支、`docs/phase0/workspace/checks/P0-B5.py`、`docs/phase0/workspace/prototypes/b5-license-baseline/{generate_notices_and_sbom.py,third-party-notices-template.md}`、`docs/handoffs/T-004-handoff.md`、`docs/STATUS.md`（仅顶部时间/写入者、§1.3 索引、§2 `P0-B5` 行） |
| **Worker-A（`M8` 工程师）** | `docs/phase0/workspace/prototypes/m8-five-tier-conn-engine/`、`docs/phase0/workspace/checks/P0-M8-conn-engine.py` |
| **Worker-B（`M9` 安全对抗）** | `docs/phase0/workspace/checks/P0-M9-web-hardening.py` |
| **Worker-C（`M4–M6` 固化）** | `docs/phase0/workspace/prototypes/{m4-proto-v2-state-machine,m5-peer-relay-e2e,m6-trust-pins-and-storage-resilience}/`、`docs/phase0/workspace/checks/{P0-M4-proto,P0-M5-relay,P0-M6-trust-storage}.py`（仅允许追加回归断言，严禁放宽/删除既有断言） |
| **Worker-D（矩阵/演练/简报）** | `docs/phase0/workspace/checks/{verify_phase0_prototypes,P0-M10-cross-proto-drill}.py`、`docs/handoffs/batch2-pre-readiness-brief.md` |
| **Auditor（只读验收官）** | **无写权限（严格只读审查 + 只读校验命令）** |

- **全员绝对只读禁区**：`crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、`docs/tasks/`（严禁修改本任务卡正文）、6 份核心基线文档（含根 `THIRD_PARTY_NOTICES.md`）、`docs/decisions/`、`docs/phase0/workspace/tools/*`、`docs/phase0/workspace/checks/{P0-SETUP,P0-A,P0-B1,P0-B2,P0-B3,P0-B4,P0-M1,P0-M2,P0-M3a,P0-M3b,P0-M7-weaknet}.py`、`docs/phase0/workspace/prototypes/{m1-rpk-yamux,m2-fs-atomic,m3a-https,m3b-resume,b1-tauri-linux,p0-a-net-probe}/`、`deny.toml`、`docs/phase0/field-kit/`、旧仓 `/home/gy_ubuntu/QT_Code_gy/GridYard/GridYard`。

---

## 5. `/teamwork` 四阶段分步执行流水线

### 阶段 1：并行施工（主控同时派发 Worker-A / B / C / D；全部完成后再进阶段 2）

- **1A — Worker-A：`m8-five-tier-conn-engine` + `P0-M8-conn-engine.py`（6 项硬场景）**
  1. `tier0_dual_stack_happy_eyeballs`：模拟 IPv6 黑洞超时（≥200 ms）+ IPv4 可达（≤50 ms）在有界时间内选中 IPv4 直连；另测 IPv6 可达优先胜出（本机无 `[::1]` 则诚实标注 `ipv6LoopbackAvailable=false` 并用模拟通道验证状态机）。
  2. `tier1_hole_punch_bounded_timeout`：AP 隔离无响应时严格在 `budgetMs`（如 `300 ms`）内终止收敛、零后台任务泄露，自动降级至 Tier 2。
  3. `tier2_peer_relay_and_dec016`：Tier 0/1 失败后回退 Tier 2，校验文件 `blake3` 一致；聊天帧返 `"ChatRelayForbidden"`、`deliveredChatBytes == 0`。
  4. `tier3_server_relay_framed_and_dec016`：Tier 2 失败后回退 Tier 3 帧式服务端中继，校验文件 `blake3` 一致、零落盘、聊天返 `"ChatRelayForbidden"`；另与 Tier 0 直连 `ChatAck` 对照。
  5. `tier4_honest_diagnostics_r3`：Tier 0–3 全不可达时有界停止，输出严格分离的 `observedFacts` 与 `unknowns`，严禁编造未实测根因。
  6. `zero_public_egress_audit`：`P0-M8-conn-engine.py` 静态扫描（0 公网 STUN/DNS/中继域名或非回环硬编码公网 IP）+ 运行期套接字回环检查，全部 `Pass / exit 0`。

- **1B — Worker-B：`P0-M9-web-hardening.py`（只读黑盒对抗 `m3a-https`，6 项用例）**
  - 先离线定位或构建 `m3a-https` release 二进制至隔离 target（**禁止改 `m3a-https` 源码**），使用纯 Python 标准库在 `target/phase0/t004-runs/m9/` 执行：
    1. `concurrent_wrong_pin_race`（10 并发错 PIN 无 500/崩溃，触发 `423` 后第 11 次正确 PIN 仍拒，`generation` 递增）；
    2. `host_origin_and_header_smuggling`（伪造 `Host`/`Origin`、双 `Host`、CRLF 请求行、缺 `Origin` WS 升级均 `400`/`403` 且未消费有效 PIN）；
    3. `tls_semaphore_hol_isolation`（占满 16 个半开挂起 TCP 连接不发 ClientHello，验证服务端不崩/不泄漏且释放后立即恢复 `200`）；
    4. `ws_rapid_abort_and_generation_kick`（WS 连续速断重连 + `generation` 轮换后旧 token 新建 WS 被拒且旧 WS 失效）；
    5. `http_compat_ack_and_immediate_close`（默认关、错 ACK `403`、真 ACK 可达、再关立即拒连）；
    6. `abrupt_upload_cleanup_and_clean_stop`（上传强断 ≤500 ms 零 `.part` 残留，停服 `stopped=true` / `tasks=0`）。
  - 若暴露 `m3a-https` 真实安全缺陷，**禁止改源码凑绿**，如实判 `Fail / exit 20` 并记录精确复现请求与响应。

- **1C — Worker-C：原地固化 `T-003` §8 的 7 项源码审阅提示 + 回归验证**
  1. `m4/src/proto.rs:475`：收紧 `TransferDoneAck` 仅允许从 `Syncing` 转移（`EmptyDirOffer` 显式经 `Syncing`）；补负向断言确认 `Receiving` 直收 `TransferDoneAck` 被拒。
  2. `m5/src/relay.rs:160`：`active_sockets` 改 `HashMap<u64, Arc<TcpStream>>` 并在连接结束时移除；导出指标证明连接完成后 map 清空。
  3. `m5/src/relay.rs:270,305,361`：补齐 `used_tickets` 过期淘汰、`pending` 配对空闲超时与 `tamper_sessions` 清理；补用例验证超时清理生效。
  4. `m5/src/main.rs:271-296`：改用私有暂存目录随机临时名 + 本地 `fs-atomic::publish_once` + `sync_dir`（`m5/Cargo.toml` 加本地路径依赖 `fs-atomic` 并离线更新 `Cargo.lock`）。
  5. `m6/src/trust.rs:154`：拒绝 `let _ = write_pins_atomic(...)` 静默吞错——保持内存 `mismatch_locked = true` 同时向上传播持久化错误；补只读目录/不可写路径负向测试。
  6. `m6/src/trust.rs:61`：固化单写 Actor 约束与临时文件安全命名，并在 `authorize` 中采用常量时间字节比对（复用 `ring` 或零依赖异或累积函数）验证 SPKI。
  7. `m6/src/wal.rs:114`：`.corrupt.<ts>` 改毫秒 + 后缀序号；补“同秒连续两次损坏恢复不撞名”测试。
  - 完成后分别运行 `P0-M4-proto.py`、`P0-M5-relay.py`、`P0-M6-trust-storage.py` 输出至 `target/phase0/t004-runs/{m4,m5,m6}/`（全部须 `Pass / exit 0` 且零警告）。

- **1D — Worker-D（阶段 1 部分）：编写 `verify_phase0_prototypes.py`**
  - 纯标准库（safe under `python3 -I`），只读聚合 `M1`/`M2`/`M3a`/`M3b`（`docs/phase0/results/`）、`M4–M6`（优先 `t004-runs/` 回退 `t003-runs/`）、`M7`（`t003-runs/`）、`M8–M10`（`t004-runs/`），支持 `--json` 与 `--self-test`（模拟全绿/缺件/有 Fail 三态）；**不动 `field-kit/phase0_readiness_dashboard.py`**。

### 阶段 2：跨原型联合演练与 Batch 2 预就绪简报（依赖阶段 1 产出，由 Worker-D 完成）

1. 新增并运行 `docs/phase0/workspace/checks/P0-M10-cross-proto-drill.py --root "$PWD" --output-dir target/phase0/t004-runs/m10`：串联现有 `m4`/`m5`/`m6`/`m8`/`m3a` 可执行文件执行联合负向剧本（四态未信拒绝 → Tier 0 直连聊天成功 & Tier 2/3 `ChatRelayForbidden` → 零公网出口 → 损坏 WAL 隔离重建 + 业务备份零私钥 → 优雅停机零残留），严格报告每步真实退出码与 JSON 证据。
2. 撰写 `docs/handoffs/batch2-pre-readiness-brief.md`（≤160 行，显式标注 `docs/specs/` 仍锁定）：
   - `M1–M10` + `B1–B5` → `crates/gridyard-{proto,net,core,storage,fs-atomic,web-portal}` 与前端/壳映射表；
   - 已实测核心基线（`Pss=143.692 MiB`/禁 DMABUF `129.838 MiB` & `483.238 ms`、`lddAudit` 127 `.so`/111 包、`DEC-014` 5 MPL-2.0、`DEC-016`、`M5` `deltaHwm=1.14 MiB`）；
   - `T-003` §8 的 7 项固化闭环表（代码位置 + 验证收据）与 `M8`/`M9`/`M10` 新发现项；
   - 剩余人工/真机/校园实网解锁清单。

### 阶段 3：主控独占串行门禁与许可闭环（严禁并发！）

1. 主控更新 `P0-B5.py`、`generate_notices_and_sbom.py`（`--self-test` 增拒陈旧 9 原型模板）与 `third-party-notices-template.md`，将 `CARGO_PROTOTYPES` 从 **9 扩至 10**（追加 `m8-five-tier-conn-engine`）。
2. 主控对全部新增/修改 `.py` 跑 `python3 -m py_compile`（exit `0`）。
3. 主控**严格串行**依次执行（每步记录退出码）：
   - `python3 -I docs/phase0/workspace/prototypes/b5-license-baseline/generate_notices_and_sbom.py` + `--self-test` + `--check`（exit `0`）
   - `python3 -I docs/phase0/workspace/checks/verify_phase0_prototypes.py --self-test` 与 `--json`（exit `0`）
   - `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root "$PWD" --item P0-B5 --attempt 3`（`Pass / exit 0`，**10/10**；旧 `P0-B5` 移入 `target/phase0/archive/`）
   - `/usr/bin/python3 -I docs/phase0/workspace/checks/P0-SETUP.py --safety-only --root "$PWD" --output-dir "$PWD/docs/phase0/results/<ts>-P0-SETUP-safety-t004"`（18/18 `Pass / exit 0`，跑完移入 `target/phase0/archive/`）
   - 5 个 `field-kit` 工具 `--self-test` / `--dry-run`（全 exit `0`）

### 阶段 4：独立只读审计员闭环验收 → 停机交接

1. 主控启动 **Auditor（只读子智能体）** 独立复核：
   - 6 份核心基线 SHA-256 与 `docs/STATUS.md` §3 完全一致；
   - `git diff --stat` 与未跟踪文件严格落在 §4 白名单，零禁区修改、零 `crates/`/`apps/`/`docs/specs/`/`tests/e2e-oracle/` 写入；
   - 全部新增/修改 Rust 文件 `#![forbid(unsafe_code)]`、零 `unwrap`/`expect`/`panic`、零未审新增外部 crate；
   - 核对 `target/phase0/t004-runs/{m4,m5,m6,m8,m9,m10}/result.json` 与 `P0-B5` `gate.json`，确认无假断言、无残留 `m3a`/`m5`/`m8` 进程、`docs/phase0/results/` 仅增 1 份最新 `P0-B5` 正式目录。
2. 如 Auditor 提出阻断缺陷，主控派回原分域 Worker 修复并重跑受影响检查与阶段 3/4（最多 2 轮收敛；仍存 `M9` 被测 `m3a-https` 原生缺陷则诚实保留 `Fail` 供总架构师裁决）。
3. 主控写入 `docs/handoffs/T-004-handoff.md`（≤120 行）并更新 `docs/STATUS.md`（顶部时间/写入者置`空闲`、§1.3 索引、§2 `P0-B5` 行），**停手等待总架构师查收，严禁 commit/push/merge**。

---

## 6. 量化验收标准与诚实五态

- **`P0-M8`（`Pass / exit 0`）**：6/6 场景全过，零警告、零新增依赖、零公网 IP/DNS/STUN。
- **`P0-M9`（`Pass / exit 0` 或诚实缺陷 `Fail / exit 20`）**：6/6 黑盒用例具实测 HTTP 状态码/耗时/残留证据；严禁改断言或改 `m3a-https` 凑绿。
- **`P0-M4` / `P0-M5` / `P0-M6`（均 `Pass / exit 0`）**：原有全部用例无退化 + `T-003` §8 的 **7 项固化点全部带新断言通过**，零警告、零新增外部 registry crate。
- **`P0-M10` 与 `verify_phase0_prototypes.py`（均 `Pass / exit 0`）**：跨原型联合演练全过，矩阵汇总与磁盘收据 100% 一致（不篡改核心 12 门禁结论）。
- **`P0-B5`（`Pass / exit 0`）**：`cargoPrototypeCount == 10`，`scanExitCodes == [0]*10`，`npmExit == [0]`，`sbomNoticesCheck.state == "Pass"`，`unapproved == 0`，外部去重 crate 维持 `449`（零新增）。
- **`P0-SETUP --safety-only`（`Pass / exit 0`）**：18/18 项全过，6 基线 SHA-256 零变动。
- **仓库卫生**：`docs/phase0/results/` 本轮仅增 1 份最新 `P0-B5` 正式目录；无残留后台进程。

---

## 7. 交接契约

1. `docs/handoffs/T-004-handoff.md`（≤120 行）：分支名、`/teamwork` 各阶段/角色产出与审计结论、全部命令与退出码、`M8` 6 场景、`M9` 6 项对抗、`M4–M6` 7 项固化证据、`M10` 联合演练、`P0-B5` 10 原型清单、`batch2-pre-readiness-brief.md` 索引与诚实未覆盖项。
2. 仅更新 `docs/STATUS.md` 顶部时间/写入者（`空闲`）、§1.3 交接索引及 §2 `P0-B5` 行；严禁改 §3 SHA 表。
3. 停手汇报，**严禁执行 `git commit / push / merge`**，等待总架构师早晨独立查收。

---

## 8. 总架构师验收评语与综合决策（2026-12-19）

- **验收结论**：**`Accepted & Merged`**（合入 `main` 并归档；完整证据见 [T-004-handoff.md](../../handoffs/T-004-handoff.md)）。
- **多智能体与代码核验**：全员 `Model: "inherit"`（Coordinator + 4 并行 Worker + 独立只读 Auditor）；6 份核心基线 SHA-256 零变动；`M4/M5/M6/M8` 全源码扫描零 `unsafe`/`unwrap`/`expect`/`panic`；`M8`（6/6 `Pass`、真 `[::1]` 双栈与 5 条回环套接字零公网）、`M4/M5/M6`（7 项审阅提示全部带单测/回归闭环）、`M10`（5/5 `Pass`）、`P0-B5`（10/10 原型、`449` 外部去重零新增、本地 `11`、`unapproved=0`）与 `P0-SETUP --safety-only`（18/18）全部实证通过；`M9` 未篡改 `m3a-https` 而是诚实检出真实缺陷 **`M3A-HTTP-TE-CL-001`**，严格守住 `DEC-010` 诚实五态纪律。
- **综合架构决策（已交 `T-005` 闭环）**：
  1. **`M3A-HTTP-TE-CL-001`：裁决在 Phase 0 原型期立即修补 `m3a-https`**（而非留债至 Phase 1）——拒绝 `Transfer-Encoding + Content-Length` 组合（`400`）、非 `/upload` 路由拒绝 `Transfer-Encoding`（`400`）、非 `/upload` 请求体增加有界读超时（`408`），并同步复验 `P0-M3a`、`P0-B4`（保留 `androidChrome=Pass`）、`P0-M9` 与 `P0-M10`，确保参考原型与 `verify_phase0_prototypes.py` 达成零软件缺陷（`exit 0`）。
  2. **`verify_phase0_prototypes.py` 观察项**：裁决修补一致性检查逻辑，仅在父子状态冲突（如父 `Pass` 子 `Fail`）或非法状态时记 `consistencyErrorItems`。
  3. **`batch2-pre-readiness-brief.md` 同步更新**：在 `T-005` 中刷新为 `10` Cargo 原型 / `11` 本地包 / `M9 Pass` 并附 `docs/specs/` 草案目录大纲与 Phase 1 依赖预审清单（`docs/specs/` 仍锁定）。
  4. **离线 `clippy` 缺失与 `constant_time_eq` 观察项**：Phase 0 维持 `RUSTFLAGS="-D warnings"` + 静态扫描，将补齐离线 `clippy`/`rustfmt` 与 `rusqlite` bundled 许可审查列为 Batch 2/Phase 1 CI 前置项；`m6/src/trust.rs:70` 维持现状（定长 SPKI hex 可接受，Phase 1 改用 `ring::constant_time::verify_slices_are_equal`）。
