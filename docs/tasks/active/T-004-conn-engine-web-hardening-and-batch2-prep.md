# 任务卡 T-004：五级智能连通引擎 / Web 门户安全对抗压测 / 全原型矩阵与 Batch 2 预就绪简报（`M8–M9`）

- **任务编号**：`T-004`
- **签发日期**：`2026-12-19`
- **基准分支**：`main`
- **目标特性分支**：`feat/t004-conn-engine-web-hardening-and-batch2-prep`
- **对应交接路径**：`docs/handoffs/T-004-handoff.md`

---

## 1. 任务目标与全局作用

- **本步做什么（在 Phase 0 授权与 100% 离线隔离边界内补齐最后两块架构预演拼图并沉淀 Batch 2 移交资产）**：
  1. **工作线 A（`m8-five-tier-conn-engine` + `P0-M8-conn-engine.py`）**：落地 **`DEC-004` 五级智能连通引擎** 本地回环微原型（Tier 0 双栈 IPv4/IPv6 Happy-Eyeballs 竞速回退 → Tier 1 有界直连打洞超时收敛 → Tier 2 Peer Relay 回退 → Tier 3 `TCP/WSS` 风格帧式 Server Relay 回退 → Tier 4 事实/未知分离诊断报告），同步验证 **`tests/e2e-oracle` #7 零公网出口**（无 DNS/STUN/公网 IP）与 **`DEC-016` 路径策略**（仅 Tier 0/1 允许在线聊天，Tier 2/3 返回 `ChatRelayForbidden`）。
  2. **工作线 B（`P0-M9-web-hardening.py`，只读黑盒对抗 `m3a-https`）**：针对现有 `m3a-https` release 二进制执行 **6 项安全与并发边界压测**（并发错 PIN 竞态、非法/重复 `Host`/`Origin`/CRLF 头拒绝、超 `16` 并发 TLS 挂起连接下正常请求零队头阻塞、快速 WebSocket 建连/中止与 `generation` 轮换断连、未确认 HTTP 开关拒绝与开启后关闭立即断连、异常中断后零 `.part` 残留与停服 `tasks=0`）。**默认不修改 `m3a-https` 源码**，如发现真实缺陷须诚实判 `Fail` 并留待总架构师裁决。
  3. **工作线 C（`verify_phase0_prototypes.py` + `P0-B5`/SBOM 扩至 10 原型 + `docs/handoffs/batch2-pre-readiness-brief.md`）**：编写纯标准库只读总控原型核验器 `verify_phase0_prototypes.py`（聚合 `M1–M9` 契约与最新收据，不动 `field-kit/phase0_readiness_dashboard.py`）；将 `m8` 纳入 `P0-B5.py` 与 `generate_notices_and_sbom.py`（**10 个 Cargo 原型 + frontend**）；在 `docs/handoffs/`（**严禁碰锁定的 `docs/specs/`**）撰写精简可执行的《Batch 2 预就绪架构简报》，把 `M1–M9` 实测数据、`Pss=143.692 MiB`/禁 DMABUF `129.838 MiB`、`DEC-016` 及 **`T-003` 独立审阅发现的 7 项 Phase 1 固化提示** 映射至未来 `crates/gridyard-*` 目录结构。
  4. **工作线 D（全量零退化回归）**：依次跑通 `P0-M8`、`P0-M9`、`verify_phase0_prototypes.py --self-test` + 实仓汇总、`P0-B5`（10/10）、`P0-SETUP --safety-only`（18/18，跑完移入归档）、5 个 `field-kit` 自检与 `py_compile`。
- **对全局的作用**：至此 `DEC-001`~`DEC-016` 与 `tests/e2e-oracle` 10 项核心不变量在 Linux 本地微原型层**全部实跑闭环**；一旦负责人补齐跨端/真机/校园实网（`P0-A`、`P0-B1` 4 项、`P0-B4` iOS、`P0-M2/B2/B3` Win+macOS），即可直接凭《Batch 2 预就绪架构简报》极速冻结 `docs/specs/` 并进入 Phase 1。

---

## 2. 强制环境、离线依赖锁与分支约定

1. **分支隔离**：从当前 `main` 新建特性分支 `feat/t004-conn-engine-web-hardening-and-batch2-prep` 施工；**严禁改动 `main`，严禁执行 `git commit / push / merge`**。
2. **Rust / Cargo 隔离环境**（每次执行 `cargo` / `rustc` 必须显式传入）：
   - `PATH=/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:$PATH`
   - `CARGO_HOME=/home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/cargo-home`
3. **零新增依赖与 100% 离线构建铁律**：
   - `m8-five-tier-conn-engine/Cargo.toml` 必须声明独立 `[workspace]`、`edition = "2024"`、`license = "MIT OR Apache-2.0"`、`publish = false`，强制 `[lints.rust] unsafe_code = "forbid"` 与 `[lints.clippy] unwrap_used = "deny"`, `expect_used = "deny"`, `panic = "deny"`。
   - **仅允许复用已离线缓存的精确版本 crate**：`tokio = "=1.54.1"`、`tokio-util = "=0.7.20"`、`serde = "=1.0.230"`、`serde_json = "=1.0.149"`、`blake3 = "=1.8.7"`、`ring = "=0.17.14"`（严禁联网或修改版本）。
   - 使用 `cargo build --release --offline` 生成精确 `Cargo.lock` 后以 `--locked --offline` 复验。
4. **禁止越权**：严禁 `sudo`/`apt`、严禁写入 `~/.cargo` 或 `~/.npm`、严禁修改 `m3a-https`（黑盒只读被测对象）、`m1..m6`/`m3b`/`b1`/`p0-a`、`deny.toml`、`P0-SETUP.py`、`field-kit/`、6 份核心基线文档或 `crates/`/`apps/`/`docs/specs/`/`tests/e2e-oracle/`。

---

## 3. 精简必读指针

1. `AGENTS.md`（v1.5）与 `docs/STATUS.md`
2. 本任务卡 `docs/tasks/active/T-004-conn-engine-web-hardening-and-batch2-prep.md`
3. `docs/adr/ADR-001-architecture.md`（§3 五级智能连通引擎与事实/未知诊断要求）与 `docs/decisions/DECISION-REGISTER.md`（`DEC-004` / `DEC-006` / `DEC-016`）
4. `docs/tasks/archive/T-003-overnight-proto-v2-relay-trust-and-weaknet-prototypes.md` §8（7 项 Phase 1 固化提示）
5. 参考源码：`docs/phase0/workspace/prototypes/m3a-https/src/{lib,server}.rs`、`docs/phase0/workspace/checks/{P0-M3a,P0-B5}.py`、`docs/phase0/workspace/prototypes/b5-license-baseline/generate_notices_and_sbom.py`

---

## 4. 允许修改白名单与只读禁区

- **允许修改白名单**：
  - `docs/phase0/workspace/prototypes/m8-five-tier-conn-engine/`（工作线 A 新建原型）
  - `docs/phase0/workspace/checks/P0-M8-conn-engine.py`（工作线 A 检查器）
  - `docs/phase0/workspace/checks/P0-M9-web-hardening.py`（工作线 B 黑盒压测检查器）
  - `docs/phase0/workspace/checks/verify_phase0_prototypes.py`（工作线 C 只读原型矩阵核验器）
  - `docs/phase0/workspace/checks/P0-B5.py` 与 `docs/phase0/workspace/prototypes/b5-license-baseline/{generate_notices_and_sbom.py,third-party-notices-template.md}`（工作线 C：`CARGO_PROTOTYPES` 9 → **10**，追加 `m8-five-tier-conn-engine`）
  - `docs/handoffs/batch2-pre-readiness-brief.md`（工作线 C 新建，≤160 行）
  - `docs/handoffs/T-004-handoff.md`（本轮新建，≤120 行）
  - `docs/STATUS.md`（仅顶部时间/写入者、§1.3 交接索引及 §2 `P0-B5` 行；不得改 §3 SHA 表）
- **绝对只读禁区（严禁触碰）**：
  - `crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、`docs/tasks/`（严禁修改任务卡）、6 份核心基线文档（含根 `THIRD_PARTY_NOTICES.md`）、`docs/decisions/`、`docs/phase0/workspace/tools/*`、`docs/phase0/workspace/checks/{P0-SETUP,P0-A,P0-B1,P0-B2,P0-B3,P0-B4,P0-M1,P0-M2,P0-M3a,P0-M3b,P0-M4-proto,P0-M5-relay,P0-M6-trust-storage,P0-M7-weaknet}.py`、`docs/phase0/workspace/prototypes/{m1-rpk-yamux,m2-fs-atomic,m3a-https,m3b-resume,m4-proto-v2-state-machine,m5-peer-relay-e2e,m6-trust-pins-and-storage-resilience,b1-tauri-linux,p0-a-net-probe}/`、`deny.toml`、`docs/phase0/field-kit/`、旧仓 `/home/gy_ubuntu/QT_Code_gy/GridYard/GridYard`。

---

## 5. 四条工作线分步实施清单

### 工作线 A：`m8-five-tier-conn-engine` + `P0-M8-conn-engine.py`（五级智能连通引擎与零公网出口）

1. 实现独立 Rust 原型（`#![forbid(unsafe_code)]`，纯 `127.0.0.1` / `[::1]` 回环模拟，零公网地址与 DNS 查询），覆盖 **6 项硬场景**并导出结构化 JSON：
   - **`tier0_dual_stack_happy_eyeballs`**：模拟 IPv6 黑洞/超时（≥200 ms）与 IPv4 可达（≤50 ms），验证 Happy-Eyeballs 竞速在有界时间内选中 Tier 0 IPv4 直连（并验证 IPv6 优先时若 IPv6 可达则直接胜出；若本机无 `[::1]` 可用地址，诚实记录为模拟延迟通道并在 JSON 标注 `ipv6LoopbackAvailable`）。
   - **`tier1_hole_punch_bounded_timeout`**：模拟 AP 隔离下 UDP/直连打洞无响应，验证严格在 `budgetMs`（如 `300 ms`）内终止收敛、零后台泄露任务，自动降级至 Tier 2。
   - **`tier2_peer_relay_and_dec016`**：Tier 0/1 均不可用时回退至 Tier 2 Peer Relay 帧转发，验证文件字节载荷 `blake3` 一致；同时发送聊天帧断言立即返回 `"ChatRelayForbidden"`、`deliveredChatBytes == 0`。
   - **`tier3_server_relay_framed_and_dec016`**：Tier 2 亦不可用时回退至 Tier 3 帧式服务端中继，验证文件载荷 `blake3` 一致、中继零落盘、聊天帧返回 `"ChatRelayForbidden"`；另与 Tier 0 直连聊天成功（`ChatAck`）形成对照。
   - **`tier4_honest_diagnostics_r3`**：全部 4 个传输级（Tier 0–3）均不可达时，引擎必须在有界总时长内停止并输出结构化诊断 JSON：严格分离 `observedFacts`（每级真实观测状态、耗时、错误码）与 `unknowns`（如“无法仅从本地超时区分对端离线、Campus ACL 拦截或 AP 客户端隔离”），严禁编造未实测根因。
   - **`zero_public_egress_audit`**：由外部 `P0-M8-conn-engine.py` 同时执行源码静态扫描（0 公网 STUN/DNS/中继域名或非回环硬编码公网 IP）与运行期 `/proc/<pid>/net/{tcp,tcp6,udp,udp6}`（或退出前快照）检查，确认全部活跃套接字仅绑定回环地址且无外网连接。
2. 编写 `P0-M8-conn-engine.py`：离线 `--release --locked --offline` 构建，运行全部 6 项场景并独立断言结果，输出 `--output-dir/result.json`（`Pass / exit 0`，任一失败 `Fail / exit 20`）。

### 工作线 B：`P0-M9-web-hardening.py`（黑盒对抗 `m3a-https`）

1. 先离线确认 `target/phase0/` 下已有 `m3a-https` release 二进制（若缺失，可 `--manifest-path .../m3a-https/Cargo.toml --release --locked --offline` 构建至隔离 target，**禁止修改 `m3a-https` 源码**）。
2. 在 `target/phase0/t004-runs/m9/` 独立 0700 目录启动 `m3a-https` 服务端，使用纯 Python 标准库（`ssl`、`socket`、`http.client`、`threading`）执行 **6 项黑盒对抗测试**并在结束时核验停服收据：
   - **`concurrent_wrong_pin_race`**：10 线程并发提交错误 PIN，断言**无 500/崩溃**，累计锁定触发 `423` 后第 11 次即便提交**正确 PIN** 仍被拒（`423`），`generation` 准确递增。
   - **`host_origin_and_header_smuggling`**：发送伪造 `Host`、伪造 `Origin`、双 `Host` 头、含 CRLF 异常请求行与缺 `Origin` 的 WebSocket 升级请求，断言全部 `400`/`403` 拒收且未消耗有效 PIN。
   - **`tls_semaphore_hol_isolation`**：占满 16 个半开/挂起 TCP 连接（模拟 slow TLS handshake 攻击，不发送 ClientHello）后，新连接仍可被有界处理或拒绝且服务端不崩溃/不泄漏内存；释放后立即恢复 `200` 正常服务（记录并发槽上限实测行为，绝不虚标）。
   - **`ws_rapid_abort_and_generation_kick`**：建立有效 token 的 WebSocket 连接后连续执行快速断连/重连；再触发 PIN 错锁导致的 `generation` 轮换，断言旧 token 新建 WS 被拒（`401`/`403`）且已建立的旧 WS 被关闭或无法继续业务通信。
   - **`http_compat_ack_and_immediate_close`**：确认 HTTP 默认关闭、空/错误 ACK 串被 `403` 拒绝、精确 ACK 开启后可达、再次关闭后连接立即拒绝（`ConnectionRefusedError` / 非 200）。
   - **`abrupt_upload_cleanup_and_clean_stop`**：上传途中强断 TCP 连接，断言 ≤500 ms 内 `uploads/` 零 `.part` 残留；发送优雅停服信号后核验 `stopped == true`、`tasks == 0`、零残留进程。
3. 若发现 `m3a-https` 存在真实安全缺陷，**禁止私自篡改源码**，须如实输出 `Fail / exit 20`（或标注具体用例发现）并在交接报告中详述复现请求与响应，交总架构师拍板。

### 工作线 C：`verify_phase0_prototypes.py` + `P0-B5` 10 原型 SBOM + `batch2-pre-readiness-brief.md`

1. 新增 `docs/phase0/workspace/checks/verify_phase0_prototypes.py`（纯标准库，safe under `python3 -I`）：
   - 只读聚合全部 micro-prototypes 的构建/存在性与最新本地收据（`M1`、`M2`、`M3a`、`M3b` from `docs/phase0/results/`，`M4`–`M7` from `target/phase0/t003-runs/`，`M8`–`M9` from `target/phase0/t004-runs/`），支持 `--json` 与 `--self-test`（模拟全绿、缺文件、有 `Fail` 三种状态，exit `0`）。
   - **不得修改 `docs/phase0/field-kit/phase0_readiness_dashboard.py`**（核心 12 门禁与辅助微原型清晰分层）。
2. 将 `m8-five-tier-conn-engine` 加入 `P0-B5.py`、`generate_notices_and_sbom.py` 与 `third-party-notices-template.md`（**9 → 10 个 Cargo 原型**），更新 `generate_notices_and_sbom.py --self-test` 断言陈旧 9 原型模板被拒，重新生成模板与 `target/phase0/b5-sbom/phase0-sbom.json`。
3. 编写 `docs/handoffs/batch2-pre-readiness-brief.md`（≤160 行），严格以**预就绪输入草案**身份（注明 `docs/specs/` 仍锁定，待 Phase 0 签收后才正式冻结）包含：
   - 表格映射：`M1`–`M9` + `B1`–`B5` 实测能力 → 未来 `crates/gridyard-{proto,net,core,storage,fs-atomic,web-portal}` 与 `apps/web-ui` / Tauri 2 壳；
   - 已验证的关键量化基线（Linux `Pss=143.692 MiB` / 禁 DMABUF `129.838 MiB` & `483.238 ms`、`lddAudit` 127 `.so`/111 包、`DEC-014` 5 MPL-2.0、`DEC-016` 聊天仅直连、`M5` `deltaHwm=1.14 MiB`）；
   - **逐条闭环 `T-003` 独立审阅提示的 7 项 Phase 1 固化项**（以及本轮 `M8`/`M9` 新发现项，如有）；
   - 剩余人工/真机解锁清单（一句话索引 `P0-A` / `P0-B1` 4 项 / `P0-B4` iOS / `P0-M2,B2,B3` Win+macOS）。

### 工作线 D：全量回归与卫生核验

1. 所有新增/修改 `.py` 执行 `python3 -m py_compile`（exit `0`）。
2. 依次运行并记录退出码：
   - `python3 -I docs/phase0/workspace/checks/P0-M8-conn-engine.py --root "$PWD" --output-dir target/phase0/t004-runs/m8`（`Pass / exit 0`）
   - `python3 -I docs/phase0/workspace/checks/P0-M9-web-hardening.py --root "$PWD" --output-dir target/phase0/t004-runs/m9`（`Pass / exit 0`，若发现真实漏洞则诚实报告）
   - `python3 -I docs/phase0/workspace/checks/verify_phase0_prototypes.py --self-test` 与 `--json`（均 exit `0`）
   - `python3 -I docs/phase0/workspace/prototypes/b5-license-baseline/generate_notices_and_sbom.py --self-test` 与 `--check`（均 exit `0`）
   - `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root "$PWD" --item P0-B5 --attempt 3`（确认 **10/10 Cargo 原型 + frontend + SBOM** 全过，`Pass / exit 0`；旧 `P0-B5` 目录移入 `target/phase0/archive/`）
   - `/usr/bin/python3 -I docs/phase0/workspace/checks/P0-SETUP.py --safety-only --root "$PWD" --output-dir "$PWD/docs/phase0/results/<ts>-P0-SETUP-safety-t004"`（18/18 `Pass / exit 0`，跑完移入 `target/phase0/archive/`）
   - 5 个 `field-kit` 工具 `--self-test` / `--dry-run`（全 exit `0`）

---

## 6. 量化验收标准与诚实五态

- **`P0-M8`（`Pass / exit 0`）**：6/6 场景全过，Rust 顶层 `#![forbid(unsafe_code)]`、零 `unwrap`/`expect`/`panic`、零编译警告、零新增依赖、零公网 IP/DNS/STUN。
- **`P0-M9`（`Pass / exit 0` 或诚实缺陷 `Fail / exit 20`）**：6/6 黑盒安全对抗用例均有明确 HTTP 状态码/时长/残留数实测证据；禁止修改断言凑绿。
- **`verify_phase0_prototypes.py`**：`--self-test` exit `0`，实仓汇总如实输出 `M1–M9` 状态（不篡改核心 12 门禁结论）。
- **`P0-B5`（`Pass / exit 0`）**：`cargoPrototypeCount == 10`，`scanExitCodes == [0]*10`，`npmExit == [0]`，`sbomNoticesCheck.state == "Pass"`，`unapproved == 0`。
- **`P0-SETUP --safety-only`（`Pass / exit 0`）**：18/18 项全过，6 份核心基线 SHA-256 零变动。
- **仓库卫生**：`docs/phase0/results/` 本轮仅保留 1 份最新 `P0-B5` 正式目录（旧 attempt 与 `--safety-only` 归档至 `target/phase0/archive/`）；无残留 `m8`/`m3a` 后台进程。

---

## 7. 交接契约

1. 详细收据写入 `docs/handoffs/T-004-handoff.md`（≤120 行）：分支名、命令与退出码、`M8` 6 场景实测、`M9` 6 项对抗结果、`verify_phase0_prototypes.py` 矩阵摘要、`P0-B5` 10 原型清单、`batch2-pre-readiness-brief.md` 索引与诚实未覆盖项。
2. 仅更新 `docs/STATUS.md` 顶部时间/写入者（`空闲`）、§1.3 交接索引及 §2 `P0-B5` 行；严禁改 §3 SHA 表。
3. 停手汇报，**严禁执行 `git commit / push / merge`**，等待总架构师独立查收。
