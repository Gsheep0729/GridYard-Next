# T-010 交接（终稿验收版）— `Phase 1-α` 启动卡（离线 P0 / 腾空间 / 冻结 specs v1.1 + Oracle v1.4 / Workspace + 首批 3 crate）

- **任务卡**：`docs/tasks/active/T-010-phase1a-unblock-specs-and-core-crates.md`（只读，正文零改动）
- **分支 / HEAD**：`feat/t010-phase1a-kickoff-specs-and-core-crates` @ `8620134`（**零 `commit`/`push`/`merge`**，全部改动留在工作区待负责人提交与合并入 `main`）
- **受测平台**：`linux/x86_64`（`6.14.0-36-generic`）；`rustc 1.100.1` / `cargo 1.100.1` / `clippy 0.1.100` / `rustfmt 1.11.0-stable`（`stable-x86_64-unknown-linux-gnu`）
- **原始证据目录**：`target/p1-meta/`（gitignored；`w1/` 为磁盘与拉取快照，`w4/` 为门禁与审计日志）
- **续跑验收说明**：前序执行代理暂停于 Wave 4 收敛修复后（第 2 轮安全复审未出结论，规格轨 1 `BLOCKING` 待裁决）。接手后经负责人裁决新增 `DEC-022`，同步升格 `DECISION-REGISTER.md` v2.1、`ADR-001` v1.4、`THIRD_PARTY_NOTICES.md` v1.3、`docs/specs/` v1.1、`tests/e2e-oracle/README.md` v1.4 与 `P0-SETUP.py` `BASELINES`，并完成 3 crate 优化修复、全套门禁复跑与两轨独立只读复审收敛。

## 1. 四波次矩阵（诚实五态：`Pass / Pivot / Fail / Blocked / NotRun`）

| 波次 | 项目 | 状态 | 证据 / 备注 |
| :--- | :--- | :--- | :--- |
| W1 | 安全清理 37 个纯 Cargo 构建目录 | `Pass` | 释放 `6,349,094,912 B`（≈5.91 GiB）；`22.3→28.2 GiB`（当前可用 `161 GiB`）；保留项 19/19 完整 |
| W1 | `clippy` / `rustfmt` 补装 | `Pass` | `cargo clippy --version` / `cargo fmt --version` 均 `exit 0` |
| W1 | `rusqlite(=0.44.0, bundled)` + `libsqlite3-sys(0.41.0)` 隔离拉取 | `Pass` | 隔离 `CARGO_HOME=target/phase0/cargo-home`（内嵌 SQLite `3.55.0`）；`~/.cargo` 零污染 |
| W1 | `windows-sys` / `libc` / `ring` 钉死核查 | `Pass` | `windows-sys = "=0.61.2"`（对齐 `tokio 1.54.x`）、`libc = "0.2.191"`、`ring = "=0.17.14"`（`DEC-022`） |
| W2 | `docs/specs/{README,01..04}.md` 升格冻结 **`FROZEN (v1.1, 2026-12-20)`** | `Pass` | 闭合 `F1`–`F4`、`M1`–`M11` 与 `DEC-022`；`TBD`/待冻结/待定 0 命中；8 份夹具均 `v1.1` 且覆盖 `1..=20` 行 |
| W2 | 独立代理同步 `tests/e2e-oracle/README.md` → **`v1.4`** | `Pass` | 12/12 原标题与铁律逐字保留；§3 矩阵 `P1`–`P20`/`T1`–`T5`/`S1`–`S15`/`W1`–`W15`（55/55）；新 SHA-256 `2a858df2…` |
| W2 | 治理基线与 `P0-SETUP.py` `BASELINES` 同步 | `Pass` | `DECISION-REGISTER` v2.1、`ADR-001` v1.4、`THIRD_PARTY_NOTICES` v1.3；`BASELINES` 6/6 SHA-256 `mismatch=0` |
| W3 | 根 Workspace + `gridyard-proto` / `gridyard-fs-atomic` / `gridyard-storage` | `Pass` | 完成全部优化与 `DEC-022` / R2-M1..m3 修复；默认与 `audit-guard` 均 0 warning |
| W4 | 13 项串行门禁 + `audit-guard` + `BASELINES` 校验 | `Pass` | `fmt`/`clippy`/`test`（**229/0/0**）/`cargo-deny`/`tree`/grep/`node --test`（82/82）全 `exit 0` |
| W4 | 两轨独立只读复审（`0 BLOCKING`） | `Pass` | 规格轨 **`0 BLOCKING / 0 MAJOR / 5 MINOR→全修 / 5 INFO`**；代码安全轨终审 **`0 BLOCKING / 0 MAJOR / 0 MINOR / 7 INFO`** |

## 2. 子智能体清单与模型一致性

- 前序执行阶段（均自报 `GLM-5.4`）：`W2-Spec-Freezer`、`Oracle-Sync-T010`、`W3-FsAtomic`、`W3-Proto`、`W3-Storage`、`Spec-Oracle-Auditor-T010`（R1）、`Security-Code-Auditor-T010`（R1）。
- 本轮验收与收敛阶段（均显式传 `Model: "inherit"`，与主控同模型）：

| 子智能体 | 角色 | 写集 | 结论 |
| :--- | :--- | :--- | :--- |
| `Oracle-Sync-T010-R2` | 独立验收方同步 Oracle `v1.4` | 仅 `tests/e2e-oracle/README.md`（对 `crates/` 只读隔离） | `Pass`，新 SHA `2a858df2…`（含 MINOR-1 两处措辞二次对齐） |
| `Spec-Oracle-Auditor-T010-R2` | 独立只读审计（规格 / Oracle / 夹具 / `BASELINES`） | 无（只读） | `0 BLOCKING / 0 MAJOR / 5 MINOR / 5 INFO`（5 MINOR 已全修） |
| `Security-Code-Auditor-T010-R2` | 独立只读审计（代码安全与回归复核，含定向复核） | 无（只读） | 初审 `0B/1M/3m/8I` → 修复后定向复核 **`0 BLOCKING / 0 MAJOR / 0 MINOR / 7 INFO`** |

## 3. 关键变更与裁决收口（`DEC-022` + 性能优化）

1. **治理与规格基线**：
   - `docs/decisions/DECISION-REGISTER.md` v2.1：新增 `DEC-022`（`F1`–`F4`、`I4`、`m1`/`m2`/`m6`/`m7`、`B1-B6` R1 注记）；
   - `docs/adr/ADR-001-architecture.md` v1.4（SHA-256 `1ed2b9f167c1aef1b8d26ac5aae7cbaf9b532edc6e3c9440ed11fe6d437c6995`）：明确 `Interrupted` 为独立可续传非硬终态、`Completed = PeerSaved`、`PairReq.method` 补 `Sas6`、`compat-publish.journal` 入白名单、`ring = "=0.17.14"`；
   - `THIRD_PARTY_NOTICES.md` v1.3（SHA-256 `41e1611fbb53dda4eb254a0a341ab653f18fe0df5242027c44335080d9a292fc`）：补登 `rusqlite`/`libsqlite3-sys`（SQLite `3.55.0` 公有领域）/`ring`/`libc`/`windows-sys`/`blake3`/`zstd`；
   - `docs/specs/{README,01..04}.md` 升格 `FROZEN (v1.1, 2026-12-20)`；`tests/e2e-oracle/README.md` 升格 `v1.4`（SHA-256 `2a858df2f4656c23f05a1325a794fa24d28b95b0e750970b2359c8bfae01df33`）；`P0-SETUP.py` `BASELINES` 6/6 同步核验 `mismatch=0`。
2. **`gridyard-proto` 优化与修复**：
   - `frame.rs`：`FrameDecoder::read_frame` 帧头读取由 10×1B `read()` 改为批量 `read(&mut raw[got..])`（零越界、零堆分配、1 次系统调用读满头）；更新 `frame_decoder.rs` 断言并补 `header_read_batches_bytes_without_crossing_boundary`；
   - `control/{mod,transfer,pair,disco}.rs`：`reason`/`Error.detail` ≤ `1024 B`、`DiscoPong.observed_addr` ≤ `256 B`（UTF-8 字节）校验与 `free_text_field_bounds_enforced` 单测；
   - `state_machine.rs` + `generation.rs`：新增 `TransferState::Interrupted`（非硬终态、`is_resumable()`）与 `TransferEvent::Interrupt` / `SessionRegistry::interrupt()`，支持同 `session_id` + 严格更高 `transfer_generation` 续传 `Interrupted → Accepted` 并保留 `Saved`；**持久化 `manifest_id`**（修复 R2-M1：篡改 `is_directory`/`root_name`/`rel_path` 一律转 `Rejected`）；任意硬终态返回时显式清零 `active_generation = None`（修复 R2-m1）；`error_code.rs:70` 补 `#[allow]` `reason`（修复 R2-I4）；
   - `tests/fixtures/*.v1.json` 8 份夹具均升 `FROZEN (v1.1, 2026-12-20)`，`session_state_machine.v1.json` 扩至 80 条覆盖 `1..=20` 行并修正向量名 `row20.interrupted_rejects_file_offer_before_resume`。
3. **`gridyard-fs-atomic` 优化与修复**：
   - 彻底移除无日志 `publish_compat`（仅公开 `publish_compat_journaled`），内联简化 `compat_publish`；
   - `compat-publish.journal` 纳入 `OWNED_STATE_FILE_NAMES` 白名单（`DEC-022`）：`clear()` 经 `replace_owned_state_file()` 原子替换，`record()` 写入前强制校验 `MAX_JOURNAL_BYTES = 1 MiB` 防日志自锁死；
   - 纵深防御（R2-m3）：`CompatJournal::{open,record}` Unix 启用 `O_NOFOLLOW`、`restrict_to_owner` 跳过符号链接、`record`/`clear` 校验文件名、`publish_compat_journaled` 拒绝符号链接源并在 `copy_chunks` 启用 `O_NOFOLLOW`；
   - `tests/publish.rs` 全面切至 `publish_compat_journaled` 并补超限 `record()` 与篡改句柄名拒绝断言；`tests/owned_state.rs` 增 `compat-publish.journal` 白名单测试。
4. **`gridyard-storage` 优化与修复**：
   - `actor.rs`：`SENTINEL_ENQUEUE_TIMEOUT` 由 `30 s` 降至 `10 s`（覆盖单次 `busy_timeout = 5 s`）；
   - `open.rs`：`probe()` 改为先读 `user_version` 再执行 `apply_writable_pragmas`，避免改写更高版本非 WAL 数据库文件头，并补 `newer_version_non_wal_database_bytes_are_never_mutated` 回归测试；
   - `backup.rs`：`KeyChecker` 由 `Cow<'de, str>` 改为真正零分配 `KeyNameChecker`（`deserialize_str` + `Visitor::visit_str`，修复 R2-m2）；
   - `trust.rs`：更新两处 `#[allow(deprecated)]` 注释引用 `DEC-022` 与 `ring = "=0.17.14"` 钉死；
   - 延续前序收敛修复：M1 残留侧车隔离 `quarantine_leftover_sidecars`、m4 主库与 `-wal`/`-shm` `0600`、m5 流式有界备份导入、m8 `undocumented_unsafe_blocks = "deny"`。

## 4. 最终门禁结果与真实退出码

汇总自 `target/p1-meta/w4/gates-summary.tsv`（`2026-12-20 02:53:50–02:54:18 +0900`，隔离 `CARGO_HOME` + `--offline`）：

| # | 门禁 | 退出码 / 实测 | 日志（`target/p1-meta/w4/`） |
| :--- | :--- | :--- | :--- |
| 1 | `cargo fmt --all -- --check` | `0` (`PASS`) | `gate-1-fmt.log` |
| 2 | `cargo clippy --workspace --all-targets --offline -- -D warnings` | `0` (`PASS`，0 warning) | `gate-2-clippy.log` |
| 3 | `cargo test --workspace --offline` | `0` (`PASS` → **229 passed / 0 failed / 0 ignored**：`fs-atomic` 58、`proto` 98、`storage` 73；含 100 轮哨兵与空白外部进程竞争、80 向量状态机、1 万次 `Hello` fuzz、双进程 `flock`、WAL 损坏不伤信任库、500 FIFO 排空) | `gate-3-test.log` |
| 4 | `cargo-deny --locked --offline check licenses` | `0` (`PASS` → `licenses ok`) | `gate-4-cargo-deny.log` |
| 5 | `cargo tree` `tauri\|wry` 检查（单包 + 整 workspace） | `0` (`PASS`，命中 `0`，3 成员全在树) | `gate-5-tree{,-workspace}.log` |
| 6 | 源码结构门禁（`unsafe` / `rename(` / `extern`） | `0` (`PASS`：区外 `unsafe` `0`、区外 `rename(` `0`、裸 `extern` `0`；生产 `replace_owned_state_file` 仅 `trust.rs:445` 与 `compat_journal.rs:195`) | `gate-6-*.txt` |
| 7 | `node --test docs/phase0/workspace/prototypes/ui-design-system-lab/tests/*.test.mjs` | `0` (`PASS` → `82/82`) | `gate-7-node-ui-lab.log` |
| 8 | `cargo clippy/test -p gridyard-fs-atomic --features audit-guard --offline` | `0` (`PASS`，0 warning / 58 passed) | 本轮终端实测 |
| 9 | `P0-SETUP.py` `BASELINES` 校验 | `0` (`checked=6 mismatch=0`) | 本轮 Python 实测 |

- **依赖核验**：`Cargo.toml` 钉死 `rusqlite = "=0.44.0"`、`windows-sys = "=0.61.2"`、`ring = "=0.17.14"`；`windows-sys 0.52.0` 仅由 `ring` 在 `aarch64-pc-windows-msvc` 目标间接引入；`quinn`/`mdns-sd`/`keyring`/`spake2`/`tauri`/`wry` 均为 0；`~/.cargo` 零污染；`target/phase0/` 保留项完整（磁盘可用 `161 GiB`）。
- **只读保护核验**：`git status --short docs/tasks/` 为空，任务卡正文零改动。

## 5. 诚实未覆盖项（`NotRun`）与非阻塞 `INFO`

- **未覆盖（`NotRun`）**：
  1. macOS（`renamex_np` + `F_FULLFSYNC`）与 Windows（`MoveFileExW`、`Local\` 具名互斥量）分支**仅 compile-guarded**，本机仅 Linux x86_64，未编译/未实机运行；
  2. exFAT/FAT32 等不支持 `renameat2` 的真实文件系统与兼容发布模式端到端未实机验证（仅故障注入覆盖）；
  3. 生产 `MIGRATIONS` 仅 v1，真实前向迁移未触发（仅合成迁移表单测）；
  4. 信任 Actor 线程 spawn 失败、Actor panic、哨兵入队 10 s 超时回退三条路径未触发；
  5. `tests/e2e-oracle/README.md` 10 项门端到端运行态验收一条未跑（待 `T-011` 落地 `net`/`web-portal`/`core` 后先在 Linux 无头闭环）。
- **遗留非阻塞 `INFO`**：R2-I2（非 `m7` 自由文本仅帧上限或清单校验）、R2-I3（`open_read_only` 未收紧侧车且 `probe` 先 `open_rw`）、R2-I5（撕裂行累计达 1 MiB 后 `record()` 拒写无压缩）、R2-I6/I7（`write_initial` 遇 `Collision` 读盘无上限）、R2-I8（`w4/gate-4-cargo-deny-stats.log` 未随本轮刷新）、R2-I9（`compat_journal::read_lines` 未加 `O_NOFOLLOW` 且 `CompatJournal.path` 仍为 `pub`）；另 `P0-SETUP.py` Phase 0 隔离断言（`crates/` 仅 `.gitkeep`、禁根 `Cargo.toml`）与 Phase 1 源码按设计冲突，后续总架构师可另行归档/适配。
- **下一步**：提交并合并本分支入 `main` 后，签发 **`T-011`**（`gridyard-net` T0+T2+T4、`gridyard-web-portal` Linux、`gridyard-core` 组合根与四阶段停机 + Linux 无头 Oracle 验证）。
