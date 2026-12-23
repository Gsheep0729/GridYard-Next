# 任务卡 T-011（`Phase 1-α` 收官超长任务 · 100% 离线零新依赖）：`gridyard-net`（T0+T2+T4）+ `gridyard-web-portal` + `gridyard-core` 与全链路 Rust 集成验收

- **任务编号**：`T-011`（**`Phase 1-α` 纯 Rust 后端与 Linux Web 门户收官卡**，逐波落盘检查点防中断）
- **签发日期**：`2026-12-20`
- **基准分支**：`main`（`T-010` 合并后）
- **目标特性分支**：`feat/t011-phase1a-net-web-portal-and-core`
- **对应交接路径**：`docs/handoffs/T-011-handoff.md`

---

## 1. 任务目标与全局作用

- **本步做什么**：在 **100% 离线、零新增外部依赖** 的前提下，依 `docs/specs/01..04.md`（`FROZEN v1.1`）一次性完成 `Phase 1-α` 剩余 3 个核心 crate：
  1. **`WP-04` `crates/gridyard-net`**：`rustls 0.23` RFC 7250 Ed25519 RPK 双向认证 + `yamux` 多路复用 + **仅 `Tier 0` + `Tier 2`（一键临时 Peer Relay 宿主）+ `Tier 4`（事实/未知分离 R3 诊断）** + 独立块续传流水线 + 端点侧 `DEC-016` 禁聊守卫 + 6 位 TLS-exporter SAS 派生/校验 + 零公网出口护栏；
  2. **`WP-05` `crates/gridyard-web-portal`**：`axum 0.8` + `rcgen 0.13` + `rustls 0.23` 本地自签 HTTPS（私钥持久化）+ 分级指纹（16+16 hex / 未核验诚实标注 + 完整 64-hex）+ 一次性 6 位 PIN（`256-bit` Token、5 错锁 60s `423`、`15 min` 滑动 + `12 h` 绝对上限、`F2` 口径不中断进行中 `/upload`）+ `Host`/`Origin`/分级 `Sec-Fetch-Site` + `M3A-HTTP-TE-CL-001` 全路由禁 `TE` 与 `3 s`/`1024 B` 体超时 + `gridyard-portal.v1` WS 子协议 + `10 min` 限时红字 HTTP 兼容档 + `gridyard-fs-atomic` 流式落盘（3 GB/大流 RSS 增量受控、断连 `≤ 500 ms` 清 `.part`）；
  3. **`WP-06` `crates/gridyard-core`**：Tokio Actor 组合根（整合 `proto`/`fs-atomic`/`storage`/`net`/`web-portal`）+ **12 选 10 隐私隔离群发调度器** + **6 位 SAS 配对流程（单错即断线、连错 3 次冷却 `60 s`）** + **零依赖脱敏 `tracing` Layer**（`tracing-subscriber` 未缓存，禁联网拉取！必须脱敏 `Sec-WebSocket-Protocol`、PIN、Bearer、私钥）+ **`TaskTracker` 四阶段有序停机** + 脱敏 Command/Event DTO（`u64` 十进制字符串，对齐 `error_codes.v1.json`）+ **端到端 Rust 集成测试**（对照 `tests/e2e-oracle/README.md` #1–#10 核心断言）。
- **明确不做（严守 `DEC-018` 分期）**：严禁引入 `quinn` / `T1 DCUtR` / `T3 gridyard-server` / `mdns-sd` / `keyring` / `spake2` / `tracing-subscriber` / `tauri` / `wry` / npm 包。
- **全局作用**：完工后 `GridYard-Next` 的 **`Phase 1-α`（全部 6 个核心 Rust crate + Linux Web 门户服务端）即告闭环**，只待 `P0-B2` 与 npm 离线缓存就绪即可直入 `Phase 1-β`（桌面壳 Linux+Win + React 19 前端）。

---

## 2. 分支、离线铁律与工程红线

1. **分支与禁提交红线**：从 `main` 创建并切换到 `feat/t011-phase1a-net-web-portal-and-core`；**严禁改动 `main`，严禁执行 `git commit / push / merge`**，严禁修改 `docs/tasks/` 正文。
2. **100% 离线与零新依赖铁律**：**全程强制 `--offline`（严禁联网、严禁修改 `~/.cargo`）**。已核实 `target/phase0/cargo-home`（523 `.crate`）已缓存全部所需 crate：`axum 0.8.8`、`http 1.6.0`、`http-body-util 0.1.5`、`tower 0.5.3`、`rcgen 0.13.2`、`rustls 0.23.46`、`tokio-rustls 0.26.6`、`tokio-tungstenite 0.28.0`、`yamux 0.13.10`、`tokio-util 0.7.20`、`futures 0.3.34`、`socket2 0.6.7`、`rand 0.9.5`、`uuid 1.29.3`、`tracing 0.1.45`、`ring = "=0.17.14"`、`blake3 1.8`、`zstd 0.13`、`serde`/`serde_json`/`thiserror`/`tokio`；如遇 `cargo` 离线缺失某可选子 feature，用现有已缓存 crate 实现，**严禁联网拉包！**
3. **编排与子智能体无硬限制**：不写死子智能体派发方式、数量、并发上限或模型选择——请按当前运行 harness 的能力与成本策略自由选择单代理串行或多代理并行，**不强制要求子智能体与主对话模型一致**。只需守住“同一模块/文件同一时刻单写入者”与收尾时如实核对磁盘证据与命令退出码。
4. **硬性安全与并发红线**：
   - 3 个新 crate 顶层一律声明 **`#![forbid(unsafe_code)]`**，继承 `[workspace.lints]`（禁 `unwrap_used`/`expect_used`/`panic`/`todo`/`unimplemented`/`exit`）；
   - **`replace_owned_state_file()` 授权扩展（`DEC-020`）**：仅额外允许 `crates/gridyard-web-portal` 在 `<app_data_dir>` 内持久化 `secrets.json` 与 `web-portal/tls-key.pem` 时调用（须带 `#[allow(clippy::disallowed_methods, reason = "DEC-020 …")]`），严禁用于任何用户发布目标；
   - **禁止巨型 `Arc<Mutex<AppState>>` 贯穿异步 IO，禁止跨 `.await` 持 `std::sync::Mutex`**；全部后台任务注册 `TaskTracker`，每个 `tokio::select!` 分支须取消安全或确定性拆除流；
   - **核壳彻底解耦**：零 `tauri`/`wry`/`tao`/`webkit2gtk` 依赖；**严禁触碰 `tests/e2e-oracle/`、`docs/specs/`、`AGENTS.md`、`docs/decisions/`、`docs/adr/`、`P0-SETUP.py`、`docs/phase0/`、`apps/`！**
   - 环境变量：`CARGO_HOME=$PWD/target/phase0/cargo-home`、`CARGO_TARGET_DIR=$PWD/target/p1`；磁盘可用 `< 10 GiB` 立即停建报警；逐波落盘检查点至 `docs/handoffs/T-011-handoff.md`。

---

## 3. 精简必读指针（≤5 个入口）

1. [docs/specs/01-proto-v2-wire-and-ack.md](../../specs/01-proto-v2-wire-and-ack.md)（协议 v2 帧/流头/续传/Tier/DEC-016，FROZEN v1.1）
2. [docs/specs/02-error-codes-and-trust-states.md](../../specs/02-error-codes-and-trust-states.md)（53 规范码/四态/SAS/R3，FROZEN v1.1）
3. [docs/specs/03-storage-sqlite-and-backup.md](../../specs/03-storage-sqlite-and-backup.md)（存储/原子发布/单实例锁/四阶段停机，FROZEN v1.1）
4. [docs/specs/04-web-portal-security-and-phase1-cards.md](../../specs/04-web-portal-security-and-phase1-cards.md)（Web 门户安全基线与 `WP-04`–`WP-06` 边界，FROZEN v1.1）
5. [docs/handoffs/T-010-handoff.md](../../handoffs/T-010-handoff.md)（首批 3 crate 实况、钉死版本与 §9 验收基线）

---

## 4. 允许修改白名单与只读禁区

- **允许修改 / 新增白名单**：
  - 根 `Cargo.toml`、`Cargo.lock`（仅新增 3 成员与已缓存 `workspace.dependencies`；**保留 `ring = "=0.17.14"`、`windows-sys = "=0.61.2"`、`rusqlite = "=0.44.0"` 及全部既有 lint**）、`clippy.toml`（仅如实更新 `replace_owned_state_file` 合法调用方注释包含 `gridyard-web-portal`）
  - `crates/gridyard-net/`（`WP-04`）
  - `crates/gridyard-web-portal/`（`WP-05`）
  - `crates/gridyard-core/`（`WP-06`）
  - `docs/handoffs/T-011-handoff.md`（新建，≤160 行）
  - `docs/STATUS.md`（仅顶部写入者置`空闲`与 §1.3 索引追加；严禁改 §2/§3）
- **绝对只读禁区**：
  - `crates/gridyard-proto/`、`crates/gridyard-fs-atomic/`、`crates/gridyard-storage/`（若发现阻断性接口缺失，须停报或仅记录最小增补请求，严禁静默重写既有实现或破坏 `229` 测试！）、`crates/gridyard-server/`（Phase 1.5）、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、`AGENTS.md`、`docs/decisions/`、`docs/adr/`、`docs/design/`、`docs/reviews/`、`docs/tasks/`、`docs/phase0/`、`THIRD_PARTY_NOTICES.md`、旧仓。

---

## 5. 四波次实施清单

1. **Wave 1 — Workspace 扩容与跨 crate 边界定稿**：
   - 更新根 `Cargo.toml` 纳入 `gridyard-net` / `gridyard-web-portal` / `gridyard-core` 并声明所需已缓存依赖（`--offline` 验证解析零缺包，保留 `deny.toml` 零 `MPL-2.0`）；
   - 创建 3 个最小 crate 骨架（均 `#![forbid(unsafe_code)]`）及清晰公共 trait/DTO 边界注释（`TransportStream`、`RelayTicket`、`PortalConfig`、`PortalHandle`、`CoreCommand`/`CoreEvent`、`RedactingLogSink`），`cargo check --workspace --offline` 通过；
   - 写入 Wave 1 检查点至 `T-011-handoff.md`。
2. **Wave 2 — 构建 `WP-04` `gridyard-net` 与 `WP-05` `gridyard-web-portal`（写集零重叠，可并行或按序）**：
   - **`W2-Net`（`crates/gridyard-net/`）**：
     - `rustls 0.23` RFC 7250 Ed25519 RPK 双向认证（错公钥在握手期零业务字节被拒，导出 `export_keying_material` 供 `gridyard-proto` SAS 派生）；
     - `yamux 0.13` 多流复用（`GYS2` `31 B` 流头绑定、`FileData` 传输代次、`Control`/`Chat` 连接代次、`10 B` 帧头先检 `Len` 再分配、严格 `D06` `Hello` 协商）；
     - **五级连通引擎一期子集（`T0 + T2 + T4`）**：`OPEN-03` 参数化配置（初值：单候选 `3 s`、Happy Eyeballs `250 ms`、T0 总预算 `8 s`、T2 建链 `10 s`、固定端口+小范围回退）；IPv6/IPv4 双栈回环测试；UDP 双脉冲发现（有界速率，零公网地址/DNS/STUN；`NonLoopbackForbidden` 测试护栏仅放 `#[cfg(test)]` / `feature="audit-guard"`）；
     - **`Tier 2` 一键临时 Peer Relay 宿主**：双角色一次性原子票据（防过期/防错角色/防重放）、TTL 与连接配额、`HashMap` 活跃套接字清理、**纯密文透传零落盘**、**端点侧 `DEC-016` 守卫**（中继路径拒开 `Chat` 流返回 `ChatRelayForbidden`，GA 每会话开关默认 `false` 已入结构并可测）；
     - **独立块流水线与续传**：`1 MiB`（`4096` 对齐）+ 两级 `blake3_root` + LAN 默认不压缩 / 中继 `zstd` 1 级（膨胀回退 + `uncompressed_len` 防炸弹）+ `.part.meta` 绑定 `(manifest_id, size, mtime_ns)` + 源变更拒接 + 4 阶段 ACK（含空目录）+ 10 文件第 6 失败保留前 5、`.part` `≤ 500 ms` 清理；
     - **`Tier 4` R3 诊断**：严格输出 `observedFacts` / `unknownItems` / `retentionStatus: "lan" | "unknown"` / `claimedRootCause: null` / `guessesAllowed: false`；
     - 完整单测 + 真实多进程/回环集成测试（含 3 进程 Peer Relay 200 MiB/或可配置大流 `deltaHwm ≤ 32 MiB`、1-bit 篡改拒绝、16 Mbps 限速中点取消续传、`TaskTracker` `≤ 2 s` 汇合、0 孤儿任务）。
   - **`W2-WebPortal`（`crates/gridyard-web-portal/`）**：
     - `rcgen 0.13` + `rustls 0.23` 自签 X.509（SAN 含全部 LAN IP + `<host>.local`；私钥持久化 `<app_data_dir>/web-portal/tls-key.pem` `0600` 经 `replace_owned_state_file()`；IP 变化重签保持私钥不变）+ `Semaphore(16)` & `5 s` 握手超时防 HoL；
     - 分级指纹核验（完整 64-hex `4×4×4` + 首 16 / 末 16 对比 + 不一致 `CertificateFingerprintMismatch` 阻断 + 未核验标「加密·未核验」）；
     - 一次性 6 位无模偏 PIN + `256-bit` 逐会话令牌表 + 5 错锁 60 s（`423 Locked`、先内存失效再 `0600` 落盘 `secrets.json`、桌面锁事件回调 + 一键换 PIN/端口）+ `15 min` 滑动 / `12 h` 绝对上限（`F2` 口径：时限仅拒新请求不中断进行中 `/upload`；仅显式吊销/PIN 锁定中止并 `≤ 500 ms` 清理 `.part`）+ 一键吊销 `100 ms` 关全 WS；
     - 冻结路由表（`/`、`/panel.js`、`/health`、`/pin`、`/authorized`、`/upload`、`/ws`、仅 HTTPS 挂载的 `/compat`）、`Host`/`Origin`/分级 `Sec-Fetch-Site`、`M3A-HTTP-TE-CL-001` 全路由拒 `TE`（`400` + `no-store`/`nosniff`/`Connection: close`）、`/pin` & `/compat` `3 s`/`1024 B` 限体超时、`gridyard-portal.v1` + `gridyard-portal-token.v1.<token>` WS（`max_message_size(4096)`、脱敏日志字段）；
     - `COMPAT_HTTP_MAX_MS = 600_000`（10 min 自动关、`2 s` 停监听、独立 PIN/令牌域、禁沿用 HTTPS PIN、状态不落库、仅精确确认串开启）；
     - 单槽 `upload_slot = 1`（并发 `429`）流式 `BodyStream` 直写 `.part` → `sync_all` → `gridyard-fs-atomic` 无覆盖发布 → 返回 `{ bytes, sha256, file }`；`Part::drop` 断连 `≤ 500 ms` 清理 `.part`；
     - 完整集成测试（全路由 `TE+CL` 偷渡拒绝、慢体 `408`/超体 `413`、5 错 `423` 60s 含重启持久化、分级 `Sec-Fetch-Site` 矩阵、`/compat` 403/415/确认串/独立 PIN/到期自动关闭、TLS HoL 并发测试、进行中 `/upload` 遇 15m/12h 不中断 vs 吊销 `≤ 500 ms` 清理、大流 RSS 增量 ≤ `64 MiB`、原子避让 `name (n)`）。
   - 写入 Wave 2 检查点至 `T-011-handoff.md`。
3. **Wave 3 — `WP-06` `gridyard-core` 组合根与端到端 Rust 集成验收**：
   - Tokio Actor 组合根（有界 `mpsc` + `oneshot`，零巨型锁）：统一编排 `gridyard-storage`（先拿 OS 单实例锁 → 信任库 → 历史库 → 兼容日志）+ `gridyard-net` + `gridyard-web-portal`；
   - **6 位 SAS 配对 Actor**：`BLAKE3(TLS exporter ‖ 排序双公钥)`，**单次比对失败即断开会话，连续错 3 次冷却 `60 s`（`PairingCooldownLocked`）**，通过后写入 `trust_pins.json` 升级 `Trusted`；未入 `Trusted` 前严禁业务帧投递/通知/落库；
   - **12 选 10 隐私隔离群发调度器**：每接收方独立 `session_id` + 独立传输任务 + 离线跳过不造历史；端到端抓包/载荷断言零他机 ID/地址/数量披露；
   - **零依赖脱敏 `tracing` Layer**：结构化脱敏 `Sec-WebSocket-Protocol`、PIN、Bearer token、Ed25519 私钥、TLS 私钥（单测覆盖全部脱敏样本！）；
   - **Command / Event 脱敏 DTO 契约层**：全部 `u64` 为十进制字符串；错误码严格对接 `gridyard-proto` 与 `crates/gridyard-proto/tests/fixtures/error_codes.v1.json`；提供 `core_dtos.v1.json` 夹具供未来 `Phase 1-β` `zod v4` 双向校验；
   - **四阶段有序停机**：停止新接入（含停止 Web 监听）→ 网络/传输任务 `≤ 2 s` 有界汇合（`TaskTracker`）→ 存储 FIFO 排空提交 → 释放句柄，0 孤儿任务；
   - **端到端 Rust 集成验收套件**（映射 `tests/e2e-oracle/README.md` #1–#10 核心层断言：注记真实浏览器与 Win/macOS 实机留后续门禁）。
   - 写入 Wave 3 检查点至 `T-011-handoff.md`。
4. **Wave 4 — 全量离线门禁 + 两维度只读复审 → 硬门停机**：
   - 串行执行（隔离 `CARGO_HOME`、`CARGO_TARGET_DIR=target/p1`、全程 `--offline`）：
     1. `cargo fmt --all -- --check`
     2. `cargo clippy --workspace --all-targets --offline -- -D warnings`
     3. `cargo clippy -p gridyard-fs-atomic --features audit-guard --all-targets --offline -- -D warnings`（及 `gridyard-net` 若含 `audit-guard`）
     4. `cargo test --workspace --offline`（连跑验证稳定性，无 flaky！）
     5. `cargo-deny --manifest-path Cargo.toml --locked --offline check licenses`（确认 0 error / 0 warning / 零 `MPL-2.0` / `unapproved=0`）
     6. `cargo tree --offline -e features --workspace` 确认零 `tauri`/`wry`/`tao`/`webkit2gtk` 命中、零 `quinn`/`mdns-sd`/`keyring`/`spake2`/`tracing-subscriber`
     7. `grep` 核验 `unsafe` 仅在 `crates/gridyard-fs-atomic/`、`fs::rename` 仅在 `replace_owned_state_file`、`replace_owned_state_file` 仅合法调用点
     8. `node --test docs/phase0/workspace/prototypes/ui-design-system-lab/tests/*.test.mjs`（确认 `82/82` 未退化）
     9. `P0-SETUP` 只读核查 6/6 基线 SHA-256 零变动；
   - 完成两维度只读审查（可按当前 harness 自由派发独立子代理或执行结构化自审，不限制模型与并发）：
     - **安全与网络门户审查**：审查 RPK 校验、TLS HoL、`M3A-HTTP-TE-CL-001`、PIN 锁/轮换/15m+12h、`Sec-Fetch-Site`、`/compat` 10m 隔离、`replace_owned_state_file` 越界、SAS 3 错冷却、日志脱敏、Peer Relay 零落盘与端点 `DEC-016`、`zstd` 防炸弹、零公网出口、`select!` 取消安全；
     - **架构与规格审查**：审查 `docs/specs/` v1.1 一致性、核壳解耦、零 GUI/禁入 crate、12 选 10 隔离、四阶段停机、R3 诚实性、只读禁区零改动、测试无弱化或 `#[ignore]` 凑绿；
   - 收敛至 0 `BLOCKING` / 0 未修 `MAJOR` 后定稿 `docs/handoffs/T-011-handoff.md` 并更新 `docs/STATUS.md`，停手汇报。

---

## 6. 量化验收标准与诚实五态

- **Wave 1–3**：6 个核心 Rust crate（`proto`/`fs-atomic`/`storage`/`net`/`web-portal`/`core`）全部离线编译通过、零警告、零 `#![ignore]` 凑绿；既有 `229` 测试零退化。
- **Wave 4**：`fmt`/`clippy`/`clippy audit-guard`/`cargo test --offline`/`cargo-deny`/`zero GUI deps`/`unsafe` 边界/`node --test 82/82` 全部 `exit 0`；6/6 核心基线 SHA-256 零变动；两维度只读审查 0 `BLOCKING`；零残留后台进程。
- **诚实未覆盖声明（必须在交接单列明）**：真实手机/桌面浏览器 UI 联调（归 `WP-08` `Phase 1-β`）、Tauri 壳与 React 19 前端（待 `P0-B2` + npm 离线缓存 + `tsc 7.0.2` 兼容核验）、macOS/Windows 实机与 `P0-A` 校园实网、`T3` `gridyard-server`（Phase 1.5）、`T1`/`quinn`/`mdns-sd`/`keyring`/`spake2`（Phase 2）、3 GB 真磁盘长跑压测（若仅跑百 MiB 级自动化测例须如实注明字节量级）。

---

## 7. 交接契约

1. `docs/handoffs/T-011-handoff.md`（≤160 行）：四波次矩阵、执行方式与分工摘要（若派发了子代理则简列角色，无模型一致性硬要求）、6 crate 测试计数明细、各门禁真实退出码、3 进程中继/流式上传 RSS/清理耗时/停机排空实测指标、两维度审查结论与诚实未覆盖项。
2. 仅更新 `docs/STATUS.md` 顶部写入者（`空闲`）与 §1.3 索引（严禁改 §2/§3）。
3. 停手汇报，**严禁执行 `git commit / push / merge`**。

---

## 8. 总架构师验收评语（2026-12-23）

- **验收结论**：**`Accepted & Merged`**（`Phase 1-α` 全部 6 个核心 Rust crate + Linux Web 门户服务端合入 `main` 并归档；完整证据见 [T-011-handoff.md](../../handoffs/T-011-handoff.md)）。
- **独立核验**：
  - `FORBIDDEN_CLEAN`（`T-010` 三 crate、`docs/specs/`、`tests/e2e-oracle/`、6 份核心基线全部零改动，`P0-SETUP.py BASELINES` 6/6 SHA-256 精确一致）；3 新 crate 均 `#![forbid(unsafe_code)]`，`unsafe`/`fs::rename`/`#[ignore]` 与禁入依赖均 0；`replace_owned_state_file` 全仓仅 3 合法调用点（`storage/trust.rs:445`、`web-portal/auth.rs:675`、`fs-atomic/compat_journal.rs:209`）；
  - 独立重算 `final-gates/04a` 与 `04b` 日志：两轮各 `suites=62 / passed=523 / failed=0 / ignored=0`；独立复跑 `cargo test -p gridyard-core --offline --test core_e2e`（`4/4` pass，`2.99s`）、`cargo fmt --all -- --check`、`cargo-deny check licenses`（`licenses ok`）；`02`/`03a`/`03b`/`03c` clippy、`06-cargo-tree`（`ZERO_FORBIDDEN`）、`08-node-test`（`82/82`）、`09-p0-setup-baseline-sha256`（`6/6`）全部验证通过；
  - 独立核实 `core/src/shutdown.rs::drain_network()` 只 await 一次有界停机 future（带 `PanicOnPoll` 单测）；追认 `web-portal/tls-key.pem` 不走 `replace_owned_state_file()`（独占 `0600` 一次创建永不替换）。
- **已核实的待后续处理项（进入独立模型全仓总审计 #1 与加固卡 `T-012`）**：
  1. `crates/gridyard-storage/src/trust.rs:368-393` 加载既有 `trust_pins.json` 时未核验/收紧 Unix `0600` 权限（已实读确认）；
  2. `crates/gridyard-net/src/link.rs:76-95` `send_confirmed` 与 `DisconnectPeer` 间理论 TCP flush 窗口；
  3. `Oracle #4` 跨进程重启后从磁盘重建接收端 `saved` 集合仍待补测试；
  4. `target/p1-meta/t011/{w2-net,w3-core}/report.md` 仍存旧失败备注；`crates/gridyard-proto/src/lib.rs:3` 注释仍写 `v1.0`；`ADR-001` v1.4 中 `tls-key.pem` / `.part.meta` 不走 `replace_owned_state_file()` 的口径待小修对齐。
