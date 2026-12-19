# 任务卡 T-010（`Phase 1-α` 首卡 · 主控 + 全员 `Model: "inherit"` 多智能体）：4 项离线 P0 补齐 / 安全腾空间 / 冻结 `docs/specs/` + Oracle 同步 / Workspace 与首批 3 核心 Crate

- **任务编号**：`T-010`（**`Phase 1-α` 正式启动卡**，逐波落盘检查点防中断）
- **签发日期**：`2026-12-19`
- **基准分支**：`main`（`5d7e041`）
- **目标特性分支**：`feat/t010-phase1a-kickoff-specs-and-core-crates`
- **对应交接路径**：`docs/handoffs/T-010-handoff.md`

---

## 1. 任务目标与全局作用

- **本步做什么**：按 `DEC-017` 分级解锁，先闭环启动 **`Phase 1-α` 的全部前置动作**（4 项离线 P0 依赖补齐、安全腾出 `target/phase0/` 约 6.5–8 GiB 可重建缓存、冻结 `docs/specs/01..04.md` 并由独立代理同步 `tests/e2e-oracle/README.md`），再一次性落地根 Cargo Workspace 与首批 3 个高内聚核心 crate（`gridyard-proto`、`gridyard-fs-atomic`、`gridyard-storage`）及其测试与 `cargo-deny` 许可闭环。
- **全局作用**：将 GridYard-Next 正式从 Phase 0 筹备切入 `Phase 1-α` 生产实现；完成后仅剩 `gridyard-net`（T0+T2+T4）、`gridyard-web-portal` 与 `gridyard-core`（归 `T-011`）即可跑通完整 `Phase 1-α` 纯 Rust 核心与 Linux Web 门户。

---

## 2. 分支、授权边界、模型一致性与隔离红线

1. **分支与禁提交红线**：仅主控从 `main` 创建并切换到 `feat/t010-phase1a-kickoff-specs-and-core-crates`；**严禁改动 `main`，严禁执行 `git commit / push / merge`**，严禁修改 `docs/tasks/` 正文。
2. **模型一致性铁律**：所有子智能体（含 `Oracle-Sync-T010` 与审计代理）**必须使用与主控完全相同的模型**（宿主支持 `Model` 参数时显式传 `Model: "inherit"`；若原生 `Agent` 无 `model` 参数，须在首行自报系统模型名且严禁降级）。
3. **联网授权（仅限本卡白名单！）**：负责人明确授权本卡**仅下载/安装以下 4 项 P0 缺失件**（若沙箱禁网或失败，诚实记 `Blocked` 并报告精确命令与 stderr，**严禁伪造或私自跳过**）：
   - `rustup component add clippy rustfmt --toolchain stable-x86_64-unknown-linux-gnu`；
   - 在隔离 `CARGO_HOME=$PWD/target/phase0/cargo-home` 中仅拉取 `rusqlite`（`features = ["bundled"]`）+ `libsqlite3-sys` 及其传递依赖（**不得污染 `~/.cargo`，不得擅自引入 `quinn`/`mdns-sd`/`keyring`/`spake2`/`react`/`zod`/`esbuild`！**）。
4. **安全清理红线（严禁误删！）**：
   - **仅准删除** `target/phase0/` 下以下**可重建 Cargo 构建目录**（删除前先记录 `df -h` 与逐项 `du -sh`，删除后再记录并校验保留项字节完整）：
     `targets/`、`b1-tauri-target/`、`m1-rpk-yamux/`、`b4-m3a-build/`、`cargo-deny-build/`、`m3a-build-dev/`、`m3b-build/`、`m4-build/`、`m5-build/`、`m6-build/`、`b1-check/`、`p0-a-cargo-target/`、`p0-a-test-target/`、`cargo-target/`、`m2-*`、`p0-m2-*`（仅目录或 `.log`/`.stderr`/`.jsonl` 构建中间产物，排除任何被 `docs/STATUS.md` 索引的文件）。
   - **绝对禁止删除**（核验清理前后存在且 `cargo-home`/`tools`/`b5-sbom` SHA/数量不变）：
     `cargo-home/`、`tools/`、`tool-installs/`、`b5-sbom/`、`field-bundles/`、`field-reports/`、`field-sessions/`、`archive/`、`t00*-runs/`、`npm-cache/`、`npm-config/`、`serial.lock`。
5. **Oracle 独立分离铁律（`AGENTS.md` §3.1）**：
   - **`Oracle-Sync-T010`** 仅允许读写 `tests/e2e-oracle/README.md`（对 `crates/`、`apps/` 只读）；
   - **所有编码/实现子智能体严禁触碰 `tests/e2e-oracle/`**！
   - **严禁修改 `P0-SETUP.py`**（`tests/e2e-oracle/README.md` 更新后的新 SHA-256 仅记入 `T-010-handoff.md`，由总架构师查收时同步至 `P0-SETUP.py`）。
6. **硬性工程红线**：
   - 全部业务 crate 顶层 `#![forbid(unsafe_code)]`（仅 `gridyard-fs-atomic` 为唯一受审小范围 `unsafe`/OS FFI 例外）；
   - 根 `Cargo.toml` 设 `[workspace.lints.clippy]` 拒绝生产代码 `unwrap_used`、`expect_used`、`panic`（仅 `#[cfg(test)]` 允许）；`[profile.dev] debug = "line-tables-only"`；单一 `CARGO_TARGET_DIR=$PWD/target/p1`；**磁盘可用空间低于 `10 GiB` 立即停建报警**；
   - **核壳彻底解耦**：任何核心 crate 严禁依赖 `tauri`、`wry` 或 Electron/GUI crate；
   - **`docs/phase0/workspace/` 与 6 份核心基线文档（除独立代理获批更新的 `tests/e2e-oracle/README.md` 外）全部只读禁改！**
   - 逐波次落盘检查点至 `docs/handoffs/T-010-handoff.md`。

---

## 3. 精简必读指针（≤5 个入口）

1. [docs/STATUS.md](../../STATUS.md)（阶段、基线 SHA-256 与门禁状态）
2. [docs/decisions/DECISION-REGISTER.md](../../decisions/DECISION-REGISTER.md)（v2.0，`DEC-016`–`DEC-021` 与 `OPEN-02/03`）
3. [docs/adr/ADR-001-architecture.md](../../adr/ADR-001-architecture.md)（v1.3，架构与协议骨架）
4. [docs/handoffs/batch2-decision-sheet.md](../../handoffs/batch2-decision-sheet.md)（已签收 `B2-D01..D26`）
5. [docs/handoffs/spec-drafts/01-proto-v2-wire-and-ack.draft.md](../../handoffs/spec-drafts/01-proto-v2-wire-and-ack.draft.md)（按需连同 `02..04.draft.md` 升格）

---

## 4. 允许修改白名单与只读禁区

- **允许修改 / 新增白名单**：
  - `docs/specs/{01-proto-v2-wire-and-ack,02-error-codes-and-trust-states,03-storage-sqlite-and-backup,04-web-portal-security-and-phase1-cards}.md` 与 `docs/specs/README.md`（Wave 2 冻结）
  - `tests/e2e-oracle/README.md`（**仅限独立子智能体 `Oracle-Sync-T010`**，严格对齐冻结规格与 `DEC-017`–`DEC-021`，禁止削弱断言）
  - 根 `Cargo.toml`、`Cargo.lock`、`deny.toml`、`rustfmt.toml`、`clippy.toml`（如需要）与 `.cargo/config.toml`（仅指向隔离 `cargo-home` / `target/p1` 或离线说明；注意不破坏 `docs/phase0/workspace/`）
  - `crates/gridyard-proto/`、`crates/gridyard-fs-atomic/`、`crates/gridyard-storage/`（含单测/集成测试与共享 JSON 契约夹具 `tests/fixtures/`）
  - `docs/handoffs/T-010-handoff.md`（新建，≤160 行）
  - `docs/STATUS.md`（仅顶部写入者置`空闲`与 §1.3 索引追加；严禁改 §2/§3）
- **绝对只读禁区**：
  - `AGENTS.md`、`docs/decisions/`、`docs/adr/`、`docs/design/`、`docs/phase0/phase0-verification-and-survey.md`、`docs/reviews/`、`docs/tasks/`、`docs/phase0/results/`、`docs/phase0/field-kit/`、`docs/phase0/workspace/`、`docs/handoffs/{T-001..T-009,batch2-*,spec-drafts/}`、`THIRD_PARTY_NOTICES.md`、`apps/`、`crates/{gridyard-net,gridyard-web-portal,gridyard-core,gridyard-server}/`（留待 `T-011`+）、旧仓。

---

## 5. 四波次实施清单

1. **Wave 1 — 离线 P0 解锁 + 安全腾空间 + 磁盘与工具链基线快照**：
   - 先快照 `df -h`、`target/phase0/` 大小及保留目录清单（存 `target/p1-meta/` 或交接摘要）；
   - 按 §2.4 白名单清理可重建构建目录（确认可用空间从 `~22 GiB` 提升至 `~28+ GiB` 且保留目录 100% 完好）；
   - 补装 `clippy` / `rustfmt`（验证 `cargo clippy --version` 与 `cargo fmt --version` `exit 0`）；
   - 核查 `target/phase0/cargo-home` 中 `tokio` 对应的唯一 `windows-sys` 版本与 `libc` 版本；拉取 `rusqlite`（`bundled`）+ `libsqlite3-sys` 进隔离 `cargo-home`（若遇网络限制诚实停报 `Blocked`）；
   - **检查点写入 `T-010-handoff.md`**。
2. **Wave 2 — 冻结 `docs/specs/`（4 份正式契约）+ 独立代理同步 `tests/e2e-oracle/README.md`**：
   - `W2-Spec-Freezer`：将 `docs/handoffs/spec-drafts/01..04.draft.md` 严格按 `DECISION-REGISTER.md` v2.0（`DEC-017`–`021`）、`ADR-001` v1.3 与已签收 `batch2-decision-sheet.md` 升格为正式 `docs/specs/01..04.md` 并更新 `docs/specs/README.md` 状态为 `FROZEN (v1.0, 2026-12-19)`（彻底消除已签收的 `TBD`！特别写清：`10 B` 帧头 + 定长 `31 B GYS2` 流头与连接级/传输级 `generation` 分工、`D06` `Hello` 宽松协商与 `Len` 先检再分配、`1 MiB` `4096` 对齐、两级 `blake3_root`、LAN 不压缩/中继 `zstd` 1 级 + 解压防炸弹上限、`DEC-016` 端点侧拒开 `Chat` 流、分级指纹 + `6 位 SAS` 单次失败断线/3 错冷却、`replace_owned_state_file()` + 兼容发布模式非原子崩溃告警、OS 单实例锁、`React 19 + zod v4 + esbuild` / 门户零框架 + `zod/mini`、`u64` 十进制字符串、`D26` 相对路径）；
   - **`Oracle-Sync-T010`**（独立代理，对 `crates/` 只读）：基于冻结后的 `docs/specs/` 更新 `tests/e2e-oracle/README.md`（同步 `1 MiB` `4096` 对齐块长、两级哈希、兼容发布模式负向用例、端点侧 `DEC-016` 中继禁聊、`DEC-019` 分级指纹与 `10 min` HTTP 兼容、`DEC-020` `replace_owned_state_file()` 禁用于用户目录，**严禁削弱任何既有安全断言**），并记录 `tests/e2e-oracle/README.md` 新 SHA-256 供总架构师后续同步 `P0-SETUP.py`；
   - **检查点写入 `T-010-handoff.md`**。
3. **Wave 3 — 根 Cargo Workspace + 首批 3 核心 Crate（并行 3 Worker，写集零重叠）**：
   - 主控先建根 `Cargo.toml`（3 成员 + `[workspace.lints]` + `debug = "line-tables-only"`）、`deny.toml`（对齐 `DEC-009`/`DEC-014`/`DEC-020`）、`rustfmt.toml`；
   - `W3-Proto`（`crates/gridyard-proto/`，`#![forbid(unsafe_code)]`）：`10 B` 帧头 + `31 B` `GYS2` 流头、ADR §5.2 `u16` `MsgType` 表、`D06` `Hello` 宽松解析与版本协商 + 其余帧 `deny_unknown_fields`、`Len` 先检再分配、`1 MiB` `4096` 对齐校验、两级 `blake3_root`、`zstd` 1 级逐块压缩/回退/防炸弹上限、字符串错误码枚举（含 `Unknown(String)`、`ChatRelayForbidden`、`unknownItems`、`retentionStatus`）、4 阶段 ACK / `EmptyDirOffer` 状态机、端点侧 `DEC-016` 守卫 + **共享 JSON 契约夹具与负向/类 fuzz 测试**（含畸形 `Hello`、超长 `Len`、`zstd` 膨胀炸弹、错 `generation` 丢弃）；
   - `W3-FsAtomic`（`crates/gridyard-fs-atomic/`，唯一受审 `unsafe`/OS FFI）：`libc` + 钉死与 `tokio` 同版本的单一 `windows-sys`；Linux `libc::syscall(libc::SYS_renameat2, ..., RENAME_NOREPLACE)` + `EINVAL`→`hard_link+unlink`；macOS `renamex_np(RENAME_EXCL)`+`F_FULLFSYNC`（compile-guarded）；Windows `MoveFileExW(0)`（compile-guarded）；默认 fail-closed `DiskPublishUnsupportedFs`；默认关闭的显式 **Compat Publish Mode**（`create_new` + copy + unlink，崩溃不删用户文件名、重试递增 `name (n)`）；**`replace_owned_state_file()`**（仅允许应用数据目录，路径校验拒绝对用户目录发布）；Linux **100 轮哨兵 + 空白抢建（8 线程 + 独立外部 OS 子进程）+ 不支持 FS 负向测试 + `replace_owned_state_file` 越界拒绝测试**；
   - `W3-Storage`（`crates/gridyard-storage/`，`#![forbid(unsafe_code)]`）：`rusqlite`（`bundled`）+ `WAL` + `synchronous=FULL` + `foreign_keys=ON` + `busy_timeout=5000` + `wal_autocheckpoint=1000` + FIFO 单写 Actor + `<db>`/`-wal`/`-shm` 三元组 `.corrupt.<ts_ms>.<seq>` 隔离重建；物理隔离 `trust_pins.json`（调用 `gridyard-fs-atomic::replace_owned_state_file()` + 严格四态 fail-closed + `TrustMismatchPersistFailed` + `ring::constant_time` 比对）；封闭白名单 `app_preferences` 与零秘密备份导出；**OS 级进程单实例锁**（Linux `flock` + Windows named mutex compile-guarded）；完整单测/集成测试（含双实例锁拒绝、WAL 损坏不伤 `trust_pins.json`、500 条 FIFO 停机排空）；
   - **检查点写入 `T-010-handoff.md`**。
4. **Wave 4 — 门禁全检 + 独立两轨只读审计 → 停手汇报**：
   - 主控串行执行（`CARGO_HOME=$PWD/target/phase0/cargo-home`、`CARGO_TARGET_DIR=$PWD/target/p1`、`RUSTFLAGS="-D warnings"`）：
     - `cargo fmt --all -- --check`
     - `cargo clippy --workspace --all-targets --offline -- -D warnings`
     - `cargo test --workspace --offline`
     - `target/phase0/tools/bin/cargo-deny check licenses`（核查 `rusqlite` bundled SQLite 公有领域、`windows-sys` 单一版本、`unapproved=0`）
     - `cargo tree -e features -p gridyard-proto -p gridyard-storage | grep -E 'tauri|wry'`（确认零命中！）
     - `grep` 核验 `unsafe` 仅出现在 `crates/gridyard-fs-atomic/`；`node --test docs/phase0/workspace/prototypes/ui-design-system-lab/tests/*.test.mjs` 确认既有资产未退化；
   - 派发 2 轨独立只读审计（`Spec-Oracle-Auditor-T010`、`Security-Code-Auditor-T010`，全员同模型）：审查 `docs/specs/` 与 `DEC-017..021` 一致性、`tests/e2e-oracle/README.md` 零削弱、`unsafe`/`unwrap`/`expect`/`panic` 纪律、`replace_owned_state_file()` 边界、`Hello` fuzz / `Len` / `zstd` 防护、`target/phase0/` 保留目录零误删；
   - 收敛修复后定稿 `docs/handoffs/T-010-handoff.md` 并更新 `docs/STATUS.md`，停手汇报。

---

## 6. 量化验收标准与诚实五态

- **Wave 1**：`clippy`/`rustfmt`/`rusqlite`/`libsqlite3-sys` 均实际安装验证（或诚实报 `Blocked` 停在依赖门）；清理前后 `df -h` 明确且保留目录（`cargo-home`/`tools`/`tool-installs`/`b5-sbom`/`field-bundles`/`archive`）100% 完好；
- **Wave 2**：`docs/specs/01..04.md` 状态 `FROZEN` 且已签收项零遗留 `TBD`；`Oracle-Sync-T010` 独立完成 `tests/e2e-oracle/README.md` 并报告新 SHA-256；
- **Wave 3 & 4**：`cargo fmt --check`、`cargo clippy --all-targets --offline -- -D warnings`、`cargo test --workspace --offline`、`cargo-deny check licenses` 全部 `exit 0`；`gridyard-fs-atomic` Linux 100/100 外部进程竞争测试全过；`gridyard-storage` 双实例锁/WAL 损坏/500 FIFO 排空全过；核心 crate 零 GUI 依赖；`unsafe` 严格隔离于 `gridyard-fs-atomic`；2 轨独立审计 0 `BLOCKING`；**若因无网络导致 Wave 1 `rusqlite`/`clippy` 失败，严禁假绿或跳过门禁，诚实记录 `Blocked` 后只完成 Wave 2（冻结 `docs/specs/` + Oracle 同步）即停手汇报！**

---

## 7. 交接契约

1. `docs/handoffs/T-010-handoff.md`（≤160 行）：四波次矩阵、子智能体清单与模型自报/一致确认、清理前后磁盘空间与保留目录核验、各命令真实退出码、`tests/e2e-oracle/README.md` 新 SHA-256、`windows-sys` 钉死版本号、`cargo-deny` 结果、2 轨审计结论与诚实未覆盖项（明确注明 macOS/Windows `fs-atomic` 仅 compile-guarded/未实机运行）。
2. 仅更新 `docs/STATUS.md` 顶部写入者（`空闲`）与 §1.3 索引（严禁改 §2/§3）。
3. 停手汇报，**严禁执行 `git commit / push / merge`**。

---

## 8. 总架构师验收评语（2026-12-20）

- **验收结论**：**`Accepted & Merged`**（合入 `main` 并归档；完整证据见 [T-010-handoff.md](../../handoffs/T-010-handoff.md) §9）。
- **独立核验**：
  - 6/6 `P0-SETUP.py BASELINES` SHA-256 与盘上文件精确一致；`tests/e2e-oracle/README.md` v1.4 原行零删除（`ORACLE_ZERO_DELETIONS`）；`docs/specs/` 5 文件均 `FROZEN (v1.1, 2026-12-20)` 且零 `TBD`/待冻结/待定；
  - 独立复跑 `fmt` / `clippy` / `clippy --features audit-guard` / `cargo test`（**`229 passed / 0 failed`**，`fs-atomic 58`、`proto 98`、`storage 73`）/ `fs-atomic audit-guard`（`58 passed`）/ `cargo-deny licenses ok` / 零 GUI 依赖树 / `node --test 82/82` 全部 `exit 0`；
  - `unsafe` 严格隔离在 `crates/gridyard-fs-atomic/`，`fs::rename` 全仓恰 `1` 处（`replace_owned_state_file`）；`target/phase0/` 全部保留目录完好，磁盘可用 `161 GiB`；`R2-M1` / `R2-m1..m3` 源码逐条核验闭环。
- **诚实备注与下一棒**：macOS/Windows 分支仍仅 compile-guarded；`crates/gridyard-proto/src/lib.rs:3` 注释仍写 `v1.0`（留后续顺手更新）；立即签发 **`T-011`**（100% 离线，零新依赖）完成 `Phase 1-α` 剩余 3 核心 crate：`gridyard-net`（T0+T2+T4）、`gridyard-web-portal`、`gridyard-core`。
