# T-011 交接（终稿）— `Phase 1-α` 收官卡（`gridyard-net` + `gridyard-web-portal` + `gridyard-core`，100% 离线零新依赖）

- **任务卡**：`docs/tasks/active/T-011-phase1a-net-web-portal-and-core.md`（只读，正文零改动）
- **分支 / 基线**：`feat/t011-phase1a-net-web-portal-and-core`（自 `main @ a209bc2` 新建）；交接时实测 `git rev-parse HEAD`=`a209bc2ea794abbf990c98783978631264424dc7`、`git branch --show-current`=`feat/t011-phase1a-net-web-portal-and-core`；**全部改动留在工作区，零 `commit`/`push`/`merge`**（本会话只跑只读 git 命令）。
- **受测平台**：`linux/x86_64`（`6.14.0-36-generic`）；`rustc/cargo 1.100.1`、`clippy 0.1.100`、`rustfmt 1.11.0`、`node v22.18.0`
- **原始证据**：`target/p1-meta/t011/`（gitignored），隔离 `CARGO_HOME=target/phase0/cargo-home`、`CARGO_TARGET_DIR=target/p1`、全程 `--offline`；最终门禁日志在 `target/p1-meta/t011/final-gates/`
- **只读禁区零改动**：本会话 `git status --porcelain` 对 `crates/gridyard-{proto,fs-atomic,storage}/`、`crates/gridyard-server/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、`AGENTS.md`、`docs/{decisions,adr,design,reviews,tasks,phase0}/`、`THIRD_PARTY_NOTICES.md`、`deny.toml` 输出为空。

## 1. 四波次矩阵（诚实五态：`Pass / Pivot / Fail / Blocked / NotRun`）

| 波次 | 项目 | 状态 | 证据 / 备注 |
| :--- | :--- | :--- | :--- |
| W1 | 根 `Cargo.toml` 扩容、3 crate 骨架/边界、离线依赖解析 | `Pass` | 6 成员、零新增外部 crate；缓存依赖 `rustls 0.23.46`/`tokio-rustls`/`yamux 0.13.10`/`axum 0.8.8`/`rcgen 0.13.2` 等，`ring`/`windows-sys`/`rusqlite` 钉死与 lint 保留 |
| W2 | `WP-04` `gridyard-net`（T0+T2+T4） | `Pass` | `w2-net/report.md`；P0-1 任务所有权树+有界停机、P1 `RefreshTrust` 回执；最终净包 passed/0 failed（见 §4.2），默认/`audit-guard` clippy 与 fmt 均 exit 0 |
| W2 | `WP-05` `gridyard-web-portal` | `Pass` | `w2-portal/report.md`；`portal-test.log` 64 lib+52 tls_security+1 upload_rss+1 doc=118 passed/0 failed；fmt/clippy(`test-util`) exit 0 |
| W3 | `WP-06` `gridyard-core` + 端到端 Rust 集成 | `Pass` | Oracle #6–#10 SAS reject 按根因修复（`core-sas-reject-stability-20x.log`=20/20）；`core-test.log` 84 lib+4 e2e=88、`04a` 补测后 86 lib+4 e2e=90，均 passed/0 failed；4 个 e2e 覆盖 Oracle #1–#10 核心可观察子集 |
| W4 | 9 项串行离线门禁 + 全工作区测试两轮 | `Pass` | `04a`=`04b` 逐条 `test result` 一致，合计 **523 passed/0 failed/0 ignored**（见 §4.2 说明）；fmt/clippy/audit-guard/cargo-deny/cargo-tree/node 82/82/P0-SETUP 6 SHA 全 exit 0；只读禁区零改动 |
| W4 | 两维度只读审查（安全网络门户 / 架构规格） | `Pass`（写集内）| 写集内 0 BLOCKING / 0 未修 MAJOR，`open=[]`；`auditItems=48`，残留 3 项见 §5（含上游只读 `storage/trust.rs:368` BLOCKING） |

## 2. 契约冲突裁决（沿用；审查员按此判定，零改 T-010 crate）

1. **门户 TLS 私钥不经 `replace_owned_state_file()`**：规格 `03` §7.4 白名单仅 `trust_pins.json`/`secrets.json`/`compat-publish.journal`/`*.part.meta`，Oracle S5(c) 要求 `tls-key.pem` 拒绝；私钥以 `create_new(true)`+`0600`+`fsync` 一次独占创建、永不替换（IP 变化重签沿用同一私钥）。
2. **`.part.meta` 不经 `replace_owned_state_file()`**：net 以不可变快照 + 无覆盖发布落盘；保留为最小增补请求，非阻断。
3. **`secrets.json`**：由 `gridyard-web-portal` 唯一调用 `replace_owned_state_file`（带 `#[allow(clippy::disallowed_methods, reason = "DEC-020 …")]`，实测唯一生产调用点 `src/auth.rs:675`）。
4. **`rcgen` 无 `pem` feature**：PKCS#8 DER + `base64 0.22` 自封装 PEM 外壳。
5. 其他主控已裁定：`OutboundTap` 公共 API（默认 `None`）；`NetNode` 最小启动 API；`local_pubkey()` 为 SAS 必要只读 API；`SendTransferWithSession`/`TransferStart` 为群发台账增量 API；`TransferUpdate` 等不重命名。详见 `t011-brief.md` C/H 节。

## 3. 执行与子智能体摘要

- 动态工作流多轮迭代：规划员盘点、每步一名施工员（net/portal 各 10 步、core 10 步）+ 收尾员写报告 + 定向修复工程师 + 安全/规格两维度只读审查员；后续修复改为小批量新上下文修复员。全部已完成步骤的缓存/磁盘证据在 `target/p1-meta/t011/`。
- 已知过程缺口：Portal `progress.md` 曾被一次整文件重写、原始历史不可恢复；按主控裁定在 `w2-portal/progress.md:312-316` 记 `Blocked / NotRun` 完整性事件，当前 1–4 步为压缩重述，未伪造原始历史。

## 4. 最新门禁、6 crate 测试计数与实测指标

### 4.1 Wave 4 九项门禁（本会话复核 `final-gates/` 日志，均 exit 0）

| # | 命令 | 退出码 | 证据 |
| :-- | :--- | :-- | :--- |
| ① | `cargo fmt --all -- --check` | 0 | `01-fmt.log`（0 字节，无输出）|
| ② | `cargo clippy --workspace --all-targets --offline -- -D warnings` | 0 | `02-clippy-workspace.log`（Finished，无诊断）|
| ③a/③b/③c | `clippy -p gridyard-fs-atomic --features audit-guard` / `-p gridyard-net --features audit-guard` / `-p gridyard-web-portal --features test-util`（均 `--all-targets -- -D warnings`） | 0/0/0 | `03a-*`/`03b-*`/`03c-*.log` |
| ④ | `cargo test --workspace --offline` 第 1/2 轮 | 0/0 | `04a-*`/`04b-*.log`（见 4.2）|
| ⑤ | `cargo-deny … check licenses` | 0 | `05-…log`：`licenses ok` |
| ⑥ | `cargo tree --offline -e features --workspace` 禁入词零命中 | 0 | `06-cargo-tree.log`（grep `tauri/wry/tao/webkit2gtk/quinn/mdns-sd/keyring/spake2/tracing-subscriber` 无命中）|
| ⑦ | grep `unsafe`/`fs::rename`/`replace_owned_state_file`/`#[ignore]` 边界 | 0 | 本会话实跑（无独立日志）：`#[ignore]` 新 crate 0 处；实际 `unsafe` 块 0（仅 `#![forbid(unsafe_code)]`）；`fs::rename` 仅 `crates/gridyard-fs-atomic/src/lib.rs:706`；`replace_owned_state_file` 生产调用仅 `storage/trust.rs:445`、`web-portal/auth.rs:675`（secrets.json）、`fs-atomic/compat_journal.rs:209` |
| ⑧ | `node --test …/ui-design-system-lab/tests/*.test.mjs` | 0 | `08-node-test.log`：`# tests 82 # pass 82 # fail 0` |
| ⑨ | `P0-SETUP` 6/6 基线 SHA-256 | 0 | `09-…log`：`checked=6 mismatch=0 []` |

### 4.2 6 crate 测试三态计数（`04a`=`04b` 两轮，逐条 `test result` 一致；已定义=已执行=已通过）

| crate | 已定义 | 已执行 | 已通过 | failed/ignored | 构成 |
| :--- | --: | --: | --: | :-: | :--- |
| `gridyard-core` | 90 | 90 | 90 | 0/0 | 86 lib + 4 `core_e2e` |
| `gridyard-proto` | 98 | 98 | 98 | 0/0 | 53 lib + 45 集成 |
| `gridyard-fs-atomic` | 58 | 58 | 58 | 0/0 | 22 lib + 36 集成 |
| `gridyard-storage` | 73 | 73 | 73 | 0/0 | 38 lib + 35 集成 |
| `gridyard-net` | 86 | 86 | 86 | 0/0 | 50 lib + 36 集成 |
| `gridyard-web-portal` | 118 | 118 | 118 | 0/0 | 64 lib + 52 `tls_security` + 1 `upload_rss` + 1 doc |
| **合计** | **523** | **523** | **523** | **0/0** | |

> **诚实口径说明**：按 `04a/04b` 62 条 `test result: ok` 逐行重算，每轮为 **523 passed**。主控简报汇总的 `641`（及 p1 分项 `portal 236`/`core 176`、p0 `core --lib 164`）约为日志实测的 2×（`641=523+118`，恰多计一轮 web-portal 全量 118），疑为重复计数；本表按日志实测，未采用双计值。独立 `progress.md`/`report.md` 记录的 net 85、core 88、portal 118 与日志一致（`04a` 中 net 86、core 90 系门禁前又补少量测试）。

### 4.3 关键实测指标（Linux，隔离环境；出处见各 crate 报告与 `final-gates`）

| 指标 | 实测 | 阈值/口径 | 出处 |
| :--- | :--- | :--- | :--- |
| 3 进程 Peer Relay 200 MiB 峰值 RSS 增量 | 1,454,080 B；流量 209,715,200 B；耗时 10,558 ms；宿主转发 210,537,239 B | ≤32 MiB | `w2-net/report.md` §5、`step8-*` |
| 显式取消 `.part`/`.part.meta` 清理 | 9.916 ms | ≤500 ms | `w2-net/report.md` §5 |
| `NetNode::shutdown` 汇合（`live_task_count()==0` 断言） | 0.532 ms | ≤2000 ms | `w2-net/report.md` §5 |
| Portal TLS HoL 健康请求（15 个停滞握手） | 2353 us | ≤1000 ms | `step2-tls-hol.json` |
| Portal 128 MiB 上传整进程 RSS 增量 | 1,445,888 B | ≤67,108,864 B（非 3 GiB）| `step4-upload-rss.json` |
| Portal 5 错锁定 | failures=5 / lock_ms=60000 / restart_preserved=true | 规格 04 §1.3 | `step3-pin-lock.json` |
| Portal 断连清理 `.part` / 停机 | `part_removed=true` 0 ms；`orphan_tasks=0`、`shutdown_us=448` | ≤500 ms | `step4-upload-abort.json`、`step3-shutdown.json` |
| Core 四阶段停机（真实 `Duration`） | stop_accept 1.830673 ms / net_drain 406.732 µs / storage_fifo_drain 13.514171 ms / exit_release 114.642 µs；history 26/26/0；wal_checkpoint true；orphan_tasks 0 | net_drain≤2 s | `w3-core/report.md` §4 |

### 4.4 P0/P1 修复摘要（均有回归与收据）

- **P0-1 net 有界停机**：新增 `src/tasks.rs::TaskOwner` 统一所有权树（`TaskTracker`+`AbortHandle`+有界 `drain`），`NetNode::shutdown()`/`shutdown_with_budget(Duration)`/`wait()` 可 abort+显式 join，超预算/blocking 未 join 返回明确 `NetError`；node/link/relay/meta/receiver/sender 全纳管道；补 4 类回归并按根因修 `CancelTransfer` 取消丢失、`LinkClosed` 陈旧关闭按 `link_sequence` 代次丢弃两处间歇竞态。
- **P0-1 core**：`shutdown.rs` 删除超时后对同一 net shutdown future 的二次无界 await，改调 net 有界 `shutdown_with_budget(剩余预算)` 且只 await 一次，超预算映射为明确 `CoreError`；保持四阶段顺序、失败仍排空 Storage 并释放锁。
- **P1 `RefreshTrust` 可确认回执**：`NetCommand::RefreshTrust` 增 `reply: oneshot::Sender<Result<(), NetError>>`；core `complete_pairing` 仅确认连接被重裁为 `TrustedMatch` 才报配对完成，链路不存在/队列满/对端拒绝/超时 fail-closed。审查另修 `PeerDiscovered` 派发链路与 `orphan_tasks` 真实账本断言。

## 5. 未解决审查发现 / 待处理事项（诚实披露）

1. **（BLOCKING，只读禁区）** `crates/gridyard-storage/src/trust.rs:368`：既有 `trust_pins.json` 加载时未核验/收紧 Unix 权限至 `0600`，可能保留过宽权限。属 T-010 只读 crate，`out_of_scope_readonly`，本轮零改动，交 T-010 归属方评估；故"写集内 0 BLOCKING"成立，但上游只读区仍记 1 条 BLOCKING。
2. **（残留时序窗口，未实施）** `send_confirmed` 回执仅覆盖到"写入 yamux 连接发送通道"；`DisconnectPeer` 走取消→`yamux::Connection::drop` 不 flush，"最后一跳 TCP flush 前被断连丢弃"的理论窗口仍在（当前 Oracle 只断言发送侧 Tap，无法复现）。彻底修需在 yamux 取消路径做有界优雅 `poll_close`，会改动全局停机时序，留作 net 停机时序专项。
3. **（报告陈旧，需刷新）** `w2-net/report.md:131,217-218` 与 `w3-core/report.md:162,194` 的 mtime 早于 `final-gates/core-test.log`，其中仍记旧 FAIL/缺口；实际 clippy 全 0、`core_e2e` 4 passed，本交接已按最新日志校正，报告本体待刷新（非可写 crate 代码缺陷）。
4. **（未覆盖，另一议题）** Oracle #4 跨进程重启后从磁盘重建接收端 saved 集合仍无端到端覆盖；本进程内 `item_state`↔磁盘↔`ItemSaved` 一致性已由 `core_e2e` 覆盖通过。
5. **两维度审查为只读静态判定**：审查员未自行执行全工作区门禁与整包测试（由主控 `final-gates` 统一跑），且未逐行通读大文件（`net/node.rs`、`net/session.rs`、portal `auth.rs/routes.rs/node.rs` 等按引用点抽查）；运行时证据均来自主控日志，审查结论不含独立运行时复跑。

## 6. 诚实未覆盖项（`NotRun` / `Blocked`）

- 真实手机/桌面浏览器 HTTPS 指纹/PIN/上传 UI 联调、`WP-08` React 19 前端与 Tauri 壳（待 `Phase 1-β`/`P0-B2`）；`panel.js` 事件分支与服务端事件不完全对应（已知瑕疵，不影响 Rust 侧断言）。
- Windows/macOS 实机、`P0-A` 校园实网、iOS/Android 真机、3 GB 真磁盘长跑（实测仅 200 MiB Relay / 128 MiB 上传，如实注明量级）、`DiskPublishUnsupportedFs` 真盘注入、`T3 gridyard-server`、`T1`/`quinn`/`mdns-sd`/`keyring`/`spake2`（归后续阶段/外部门禁）。
- Oracle #8 未做中继进程内存/磁盘/日志金丝雀全量审计与 receiver/frame 级 Chat 注入；Oracle #9 Core 侧仅公开 Portal 事件适配，非浏览器 HTTP/TLS/PIN 实传。
