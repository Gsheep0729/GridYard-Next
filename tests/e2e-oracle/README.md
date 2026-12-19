# 独立黑盒验收 Oracle（`tests/e2e-oracle`）

- **文档版本**：`v1.4`（2026-12-20，`T-010` Wave 4 审计勘误独立同步；`v1.3` = 2026-12-19 Wave 2 同步；`v1.2` = `ADR-001` §6.2 原始 10 项定义）
- **对齐基准**：`docs/specs/` **`FROZEN (v1.1, 2026-12-20)`**（`01` 协议线编码与四阶段确认 / `02` 错误码与信任态 / `03` 存储、信任库与 `fs-atomic` / `04` Web 门户与派单卡）与 `docs/decisions/DECISION-REGISTER.md` v2.1（`DEC-002`/`005`/`006`/`007`/`008`/`016`/`017`/`018`/`019`/`020`/`021`/`022`）；10 项门的原始定义见 `docs/adr/ADR-001-architecture.md` v1.4 §6.2。文档间冲突时按 `AGENTS.md` → `DECISION-REGISTER.md` → `ADR-001` → `docs/specs/` → 本目录 的顺序取高者，并立即登记修正。
- **变更控制**：规格变更必须**先**在 `DECISION-REGISTER.md` 登记并取得用户确认、修订 `docs/specs/`，**再**由独立验收代理同步本目录；未登记的规格改动或任何实现侧“既成事实”对本目录无效。
- **修订纪律（防削弱）**：`v1.2` 的 10 项门标题行（含全部负载参数与故障注入用例）与 §1 原两条铁律在本文**逐字保留、一字不改**；`v1.3`/`v1.4` 新增与勘误内容一律以各门下的子项、精确补注、§3 负向注入矩阵与 §4 阶段归属的形式**追加**或对齐已登记决策。后续任何修订若删除或改写任一标题行、阈值词或注入用例，即判定为削弱，验收 `Fail`。

## 1. 权限与隔离铁律

- **本目录归属独立验收代理维护**。负责 `crates/` 与 `apps/` 功能开发的执行代理**仅拥有本目录只读权限**，严禁修改、放宽或删减本目录下的任何断言、负载参数与故障注入用例。
- 所有验收必须以**对端真实状态、磁盘文件字节摘要、抓包出口记录与真实 UI/浏览器行为**为判定依据（Oracle），严禁以单元测试 mock 或内部状态标志替代端到端核验。
- **判定来源只取冻结契约**：Oracle 断言仅依据 `docs/specs/`（FROZEN）与已登记决策。`crates/`、`apps/` 的实现代码、注释与其自带测试**不是**断言来源；`crates/gridyard-proto/tests/fixtures/` 下的共享夹具与实现同源，只能作互通样本，不能自证——负向期望值一律以 `01` §13 金标准向量表与本文 §3 矩阵为准。实现与冻结契约不一致时以契约为准并记 `Fail`，严禁以“实现如此”修改本目录。
- **先冻后写（`AGENTS.md` §3.4）**：线协议字段、错误码枚举、安全参数未经 `DECISION-REGISTER` 登记冻结前，本目录不为其背书；实现代理不得以“规格落后于实现”为由要求本目录先行调整。
- **诚实五态收据（`AGENTS.md` §3.3）**：每项门每次执行必须写明实际命令、退出码、原始日志位置、受测平台/目标与未覆盖项，状态严格取 `Pass` / `Pivot` / `Fail` / `Blocked` / `NotRun`；编译通过、单测通过、静态读码不得写成运行时通过；平台无实机时如实记 `Blocked` 或 `NotRun`，严禁以缩小负载、减少样本、跳过用例或 mock 替代。
- **注入手段的边界**：故障注入只允许在一次性隔离环境（临时 `app_data_dir`、隔离网络命名空间或 `--network none`、专用测试目录）执行；所用注入入口（`#[cfg(test)]`、`audit-guard` feature）不得进入生产构建（发行产物符号扫描零命中），不得污染用户真实数据目录。

## 2. 十项强制破坏性验收门（Phase 1 必过清单）

1. **三端并发同名冲撞（100 轮，R2 拆分）**：Linux / Windows / macOS 上由 8 个内部并发任务 + **不受应用锁约束的独立外部 OS 进程**分三组执行——① 原名已有哨兵：哨兵 0 变化且 0 竞争者取得原名，全部避让为 `name (n)`；② 原名初始不存在：恰好 1 个取得原名，其余避让为 `name (n)` 且全部内容完整无覆写；③ 不支持无覆盖/硬链的文件系统：100% fail-closed 返回 `DiskPublishUnsupportedFs`。
   - **`name (n)` 避让规则（`03` §7.1；`ADR-001` §1.2）**：`EEXIST` / `ERROR_FILE_EXISTS` / `ERROR_ALREADY_EXISTS` → `Collision` → 按 `name (n)` 递增重试。**文件保留扩展名**（`report (1).pdf`，编号不得落到扩展名之后）；**目录不加后缀**（`dir (1)`）；至多 `MAX_NAME_AVOID_ATTEMPTS = 64` 次，超限上报 `Collision` 且**零发布、零覆盖**（预置 `name` … `name (64)` 后再发布必须得到 `Collision`，目录项零变化）。避让只能依赖内核无覆盖原语（不做 exists-then-rename、不加锁），严禁 `exists()` 先查后写式的 TOCTOU 竞态——这正是独立外部 OS 进程要打的点。
   - **判定口径（两级哈希 + 哨兵零变化）**：每轮前后对哨兵、既有目录项与全部产物计算 `size` 与字节摘要并逐位比对——哨兵摘要零变化；经应用落盘的每个产物按 `01` §7 两级哈希核对（逐块 `chunk_blake3` + 整文件 `blake3_root`）且与发送端清单一致；独立外部 OS 进程写入的产物以独立工具的字节摘要核对其自身内容完整；产物数 = 竞争者数 + 既有项数（零丢失、零多余），收尾后 `.part` / `.part.meta` / 临时文件残留为 `0`。
   - **平台原语（`03` §7.1）**：Linux `renameat2(RENAME_NOREPLACE)`，**仅** `EINVAL (22)` 回退 `hard_link + unlink`，`ENOSYS`/权限错不降级；macOS `renamex_np(RENAME_EXCL = 0x0004)` + `F_FULLFSYNC`，仅 `EINVAL`/`ENOTSUP`/`EOPNOTSUPP` 回退；Windows `MoveFileExW(src, dst, 0)`（禁传 `MOVEFILE_REPLACE_EXISTING` 与 `COPY_ALLOWED`），**仅** `ERROR_SHARING_VIOLATION (32)` 有界重试（`MAX_SHARING_RETRIES = 5`，退避 `4 ms << attempt`）。回退分支不得扩大：以系统调用跟踪核验，`renameat2` 仅在返回 `EINVAL` 时才出现硬链回退，其余 errno 直接失败（零发布、零覆盖）。
   - **③ 组的两条绝对禁令（`02` §4）**：严禁调用覆写型 `std::fs::rename()` 发布用户文件；严禁退化为进程内协作式应用锁。fail-closed 时删除未发布的 `.part`、哨兵零改动；UI 渲染持久危险卡片，**仅**提供 `更换本地接收目录` 与 `取消未完成项`，不得出现“强行覆盖”“跳过检查”“使用应用锁继续”。
   - **④ 兼容发布模式（`DEC-020` ③；`03` §7.3；新增组，负载与前三组相同：100 轮 × 8 内部任务 + 独立外部 OS 进程）**。③ 组的 100% fail-closed 以兼容发布模式**保持默认关闭**为前提（`compat_publish_mode = false`，`03` §3.4）。
     - **默认关闭**：全新配置、未经用户显式开启，在不支持无覆盖/硬链的文件系统上重复 ③ 组 → 100% 返回 `DiskPublishUnsupportedFs`，零发布、零覆盖。
     - **开启条件**：仅在 `probe_no_overwrite_support(dir) == Unsupported` 或发布返回 `DiskPublishUnsupportedFs` 之后由用户显式开启；开启前 UI 必须明示「非原子可见：复制期间其他程序可能看到不完整文件」。该开关不随业务备份导出，导入备份不得将其打开。
     - **开启后仍禁覆写**：`publish_compat` 已按 `DEC-022` 移除（仅 `publish_compat_journaled` 公开，`m1`）。按 (1) 记意图入 `compat-publish.journal`（`0600`，`record()` 强制 `MAX_JOURNAL_BYTES = 1 MiB` 写入上限，`DEC-022` / `m2`）→ (2) `create_new(true)` 独占创建最终文件名（冲突 → `Collision` → `name (n)`）→ (3) 分块复制 `.part`（每块 1 MiB）→ `sync_all` → 关闭 → (4) 删除 `.part` → (5) `sync_dir` 并经 `replace_owned_state_file()` 原子 `clear()` 移除意图记录。① ② 组口径在本组重演：哨兵 0 变化、0 覆写、全部冲突避让为 `name (n)`。
     - **复制中途强杀**：在步骤 (3) 中 `SIGKILL` 后重启 → 扫描意图日志，目标名存在且 `.part` 仍在即判定中断 → UI 告警 `CompatPublishIncomplete`（“文件未能完整写入（非原子兼容模式），同名文件已保留，请人工检查后重试。”）；**系统绝不自动删除用户侧文件名**（半成品与 `.part` 均保留待人工处理）；重试必须递增为 `name (n)`，不得复用被中断的名字。
     - **运行期出错**（句柄仍由本进程持有）：删除本次新建的半成品、保留 `.part`、返回 `Io`。**仍 fail-closed 的唯一情形**：目标目录不可写或不可创建新文件名 → `PermissionDenied` / `DiskFull`，不得静默降级为覆盖。
     - **零假报不变**：兼容模式不是原子发布，`FileVerifyAck(verified=true)` 不得早于步骤 (5) 完成发出（#2 口径不变；`M3`：须待步骤 (5) 含 `sync_dir` 与意图记录原子清除全部完成后发出），中断态下严禁发出。
   - **`replace_owned_state_file()` 禁用于用户发布目标（`DEC-020` ② / `DEC-022` ④；`03` §7.4；新增负向审计）**：
     - **白名单**：目标路径规范化后必须位于 `app_data_dir` 之内（逐组件比较，拒绝 `..`、绝对路径拼接与符号链接逃逸），文件名必须恰为 `trust_pins.json`、`secrets.json`、`compat-publish.journal`（`DEC-022`，用于原子 `clear()`）或以 `.part.meta` 结尾。
     - **越界注入 → 一律 `OwnedStatePathRejected` 且零副作用**（目标不存在或未被创建、既有文件字节与 `mtime` 不变、无临时文件残留、目录项零变化、记审计日志）：(a) 用户接收目录下任意文件；(b) `app_data_dir` 之外的同名 `trust_pins.json`；(c) `app_data_dir` 内白名单外文件名（`identity.ed25519.key`、`gridyard.db`、`gridyard.lock`、`web-portal/tls-key.pem`）；(d) `<app_data_dir>/../trust_pins.json`；(e) `app_data_dir` 拼接绝对路径；(f) 经 `app_data_dir` 内符号链接逃逸到用户目录。
     - **`grep` 门禁（CI）**：`crates/` 中 `fs::rename` 的直接调用**仅允许出现在 `gridyard-fs-atomic` 的 `replace_owned_state_file()` 内部**；调用点白名单仅限 `gridyard-storage` 的信任库、续传元数据与 `secrets.json` 写入，以及 `gridyard-fs-atomic::compat_journal`（仅 `compat-publish.journal` 原子 `clear()`，`DEC-022`）。其他任何位置出现（含以 `hard_link + remove` 直调绕过 `publish_once` / `publish_with_avoidance` 发布用户文件）一律 `BLOCKING`。
2. **四级完成确认断流注入**：分别在请求受理后、本地写缓冲未排空、末块落盘前、`TransferDoneAck` 返回前断流，验证发送端绝不假报“对端已保存”；空目录传输同验。
   - **四阶段 ↔ 帧对应（`01` §9）**：① 请求受理 = `TransferReq` → `TransferRsp(accepted=true)`（`Idle → Accepted`）；② 本地写缓冲与排空 = `FileOffer`（`Accepted → Receiving`）后 `FileData` 流上的 `DataChunk`；③ 对端逐文件无覆盖原子发布且可见 = `FileEnd`（`Receiving → Syncing`）→ `FileVerifyAck(verified=true)`（`Syncing → Accepted`，该条目标记 `saved`）；④ 对端整单确认 = `TransferDone`（置 `done_seen`）→ `TransferDoneAck(ok=true)`（`Syncing → PeerSaved`，`PeerSaved` 对应原 `ADR-001` `Completed`）；`TransferDoneAck(ok=false)` → 硬终态 `Failed`（严禁假报已保存，`DEC-022` / `F3`/`F4`）。跨传输控制帧消息体的 `transfer_generation` 必须等于该 `session_id` 当前活跃代次。
   - **逐点断言**：①–③ 任一点断流，原生可恢复断网/强杀进入独立可续传非硬终态 `Interrupted`（允许同 `session_id` + 严格更高 `transfer_generation` 续传重开 `Interrupted → Accepted`，保留已 `saved` 条目；清单不一致/非法则转 `Rejected`；`DEC-022` / `F1`/`F4`）；不可恢复错误与 Web 断流终态必须为硬终态 `Failed`（`PeerDisconnected` / `IoError`）。④ 在 `TransferDoneAck` 返回前断流，发送端不得进入 `PeerSaved`；`TransferDoneAck(ok=false)` → `Failed`。四个注入点下双方 UI 均不得出现“对端已保存”（`PeerSaved` 是唯一允许向用户显示“对端已完整保存”的状态）；接收端 `.part`/`.part.meta` 按 `01` §11 处置（可恢复断流保留供续传；显式取消或校验失败 ≤ 500 ms 删除）。**接收目录中不得出现以最终文件名存在的残缺文件**：最终名要么不存在，要么与源文件 `blake3_root` 一致。④ 断流后接收端已发布条目保留（零回滚）；进入硬终态（`PeerSaved`/`Cancelled`/`Rejected`/`Failed`）的会话重开必须换新 `session_id`（旧 `session_id` 已终态 → `TerminalSession`），仅原生 `Interrupted` 允许同 `session_id` + 严格更高 `transfer_generation` 续传重开；重发落盘仍按 #1 口径绝不覆盖。
   - **空目录路径（`01` §9 #5/#12/#14/#15）**：`EmptyDirOffer`（`Accepted → Syncing`，不经 `Receiving`，零数据块）→ `fs::create_dir` 独占创建并 `sync_dir(parent)` 成功后 → `FileVerifyAck(verified=true)` → `TransferDone` → `TransferDoneAck(ok=true)` → `PeerSaved`（`ok=false` → `Failed`）；③/④ 显式分离。在 `FileVerifyAck(verified=true)` 发出前、`TransferDone` 发出后 `TransferDoneAck` 返回前分别断流，发送端均不得报“对端已保存”。已存在同名目录 → `AlreadyExists` → `Collision` → `name (n)`（目录不加后缀）。
   - **固化不变量**：`(Receiving, TransferDoneAck)` → `InvalidTransition`（状态不变）；`Receiving` 下直收 `TransferDone` / `FileOffer` / `EmptyDirOffer` / `FileVerifyAck` 同为 `InvalidTransition`；`Syncing` 下未置 `done_seen` 即收到 `TransferDoneAck` → `InvalidTransition`；`InvalidTransition` → 关流并清理 `.part`。`Accepted`/`Receiving`/`Syncing` 经 `Interrupt`（原生可恢复断流）→ `Interrupted`；`Interrupted` 仅接受同 `session_id` + 严格更高 `transfer_generation` 的 `TransferReq`（一致 → `Accepted`，不一致/非法 → `Rejected`）及 `Cancel`/`Reject`/`Error`，其余非打开帧 → `InvalidTransition`（`01` §9 #19/#20）。条目严格串行：发送方收到上一条目的 `FileVerifyAck(verified=true)` 后才发下一 `FileOffer`/`EmptyDirOffer`，同一传输会话同一时刻至多一个条目在传。
   - **终态防复活（`01` §8；`DEC-022` / `F1`/`F4`）**：会话进入**硬终态** `PeerSaved`（对应原 `ADR-001` `Completed`）/`Cancelled`/`Rejected`/`Failed` 后（不含可续传非硬终态 `Interrupted`）到达的任何帧与新流头（任意代次，含更高代次的 `TransferReq`）→ `TerminalSession` 静默丢弃，终态不变，复活计数恒为 `0`；迟到旧连接事件按代次 `StaleGeneration` 丢弃，零 UI 闪烁；`Ver` ≠ 协商值 → `UnsupportedVersion` 并关闭连接、零业务帧。
   - **新增协议负向注入（`01` §2/§3/§5/§6/§7/§13；由独立对端夹具在线上注入，逐项见 §3 矩阵 P1–P15、P19–P20）**：
     - **超长 `Len`（先检再分配）**：`Len` 超过该类型上限（控制帧 `1,048,577`、`DataChunk` `4,194,353`、`Hello`/`DiscoPing`/`DiscoPong` `1025`、中继控制 `4097`，以及 `Len = 0xFFFF_FFFF`）→ `PayloadTooLarge`。**被拒时零载荷读取**：注入端只发 `10 B` 帧头后挂起，接收端必须仅凭帧头立即关闭受影响流/连接，不等待、不读取、不按 `Len` 分配（接收端 RSS 增量不随 `Len` 增长，以对照组合法小帧的增量为基准）。`DataChunk` 的 `Len < 48` → `ProtocolViolation`。
     - **保留 `Flags` 位非零**：`(Flags & 0xFFFC) != 0`（如 `0x0004`）→ `ProtocolViolation`；`bit0`/`bit1` 仅 `DataChunk` 可置位，其余类型 `Flags != 0`（如 `TransferReq` 带 `0x0001`）→ `ProtocolViolation`。
     - **畸形 `Hello` fuzz（唯一宽松解析点，`01` §5）**：以 `01` §13 金标准负向向量为确定性集，另加随机变异 ≥ 10,000 例（截断、类型错位、超长字段、非法 UTF-8、嵌套深度、边界值、未知字段）。断言：未知字段被忽略且**不改变任何语义**（协商 `minor`/`caps` 与不含该字段时逐位相同）；已定义字段类型/长度/格式非法（如 `peer_id` 非 64 位 hex）→ `ProtocolViolation` 并断连；`pubkey` ≠ TLS 握手所得 RPK 公钥 → `ProtocolViolation` 并断连；`major != 0x02` → `UnsupportedVersion` 并断连。全程接收端不 panic、不按伪造长度分配、零业务帧投递、零状态变更、零落库。
     - **`zstd` 膨胀炸弹**：`Flags.bit0 = 1` 且 `body` 为高膨胀比 `zstd` 流（声明 `uncompressed_len = 65,536` 而可解压出 ≥ 1 GiB）→ 解压以 `uncompressed_len` 为输出上限，超出即 `ProtocolViolation`，关闭受影响流，该条目 `FileFailed(ProtocolViolation)`，当前 `.part`/`.part.meta` ≤ 500 ms 清理；接收端不得分配超过 `uncompressed_len` 的输出缓冲。解压失败或输出长度 ≠ `uncompressed_len`（含不足）同为 `ProtocolViolation`。
     - **`chunk_size` 非 `4096` 倍数或越界**（`0`、`4095`、`65,535`、`61,440`、`1,048,577`、`4,198,400`）→ `TransferRsp{accepted:false, error_code: ProtocolViolation}`；合法边界 `65,536` / `1,048,576` / `4,194,304` 必须受理。
     - **自由文本字段上限（`01` §6；`DEC-022` / `m7`；见 P20）**：所有控制帧 `reason` / `Error.detail` 上限 **`1024 B`**（UTF-8 字节），`DiscoPong.observed_addr` 上限 **`256 B`**（UTF-8 字节）；超限（如 `1025 B` / `257 B`）→ `ProtocolViolation`，零副作用。
3. **3 GB 弱网断点续传与源变更防错配**：在 5–20 Mbps 限速下传至 50% 强杀进程，重连后从最后已校验未压缩偏移续传并核对整文件 `blake3_root`；若断连期间源文件 `(size, mtime_ns)` 改变则拒绝错误拼接并从头重启。
   - **块长（`01` §7；`DEC-005`/`DEC-018`）**：默认 `chunk_size = 1 MiB (1,048,576 B)`；合法区间 `64 KiB ≤ chunk_size ≤ 4 MiB`（`65,536 ≤ chunk_size ≤ 4,194,304 B`）且**必须是 `4096` 整数倍**；由发送端在 `TransferReq.files[].chunk_size` 声明，接收端只校验不协商。主用例以默认 `1 MiB` 执行；合法边界 `64 KiB` 与 `4 MiB` 另以小文件用例核验续传偏移按所声明块长对齐。
   - **续传握手（`01` §11；`DEC-022` / `F1`/`F4`）**：原生可恢复中断使会话进入可续传非硬终态 `Interrupted`（保留已 `saved` 条目）；重连后发送端以**同一 `session_id`、严格更高 `transfer_generation`** 重发 `TransferReq`（`Interrupted → Accepted`；清单不一致/非法 → `Rejected`；若已处硬终态 `PeerSaved`/`Cancelled`/`Rejected`/`Failed` → `TerminalSession`；代次为 `0` 或不大于已见最高 → `NonMonotonicGeneration`，被拒代次永不重试）；接收端校验 `.part.meta` 绑定五元组 `(manifest_id, file_index, file_size, chunk_size, blake3_root)` 与本次清单完全一致 → 在 `TransferRsp.resume_offsets[]` 返回各文件已校验的未压缩偏移。
   - **偏移恒为未压缩偏移**：`uncompressed_offset` 恒为未压缩偏移且 `offset % chunk_size == 0`；`uncompressed_len == min(chunk_size, size − offset)` 且 `≥ 1`。断言：抓包中续传首个 `DataChunk` 的 `uncompressed_offset` = `resume_offsets` 值 = 已落盘 `.part` 字节长度，且为 `chunk_size` 整数倍。主用例在 T0 直连（默认不压缩）执行；另在 T2 中继路径（`zstd` 1 级开启）复跑一轮，确认偏移口径不随压缩改变。
   - **两级哈希（`01` §7）**：逐块核对 `chunk_blake3 = BLAKE3(未压缩块)`；整文件 `blake3_root = BLAKE3(h0 ‖ h1 ‖ … ‖ h(n−1))`，`hi` 为第 `i` 块 `chunk_blake3` 的 32 B 原始字节（非 hex 文本），按 `uncompressed_offset` 升序拼接；零字节文件 `blake3_root = BLAKE3(空输入)`；接收端续传时直接用 `.part.meta` 持久化的块哈希拼接计算，免重读整文件。断言：3 GB 产物 `blake3_root` 与发送端清单值、与独立工具对落盘文件的重算值三者一致。
   - **源变更防错配（`ManifestMismatch`；`01` §11）**：(a) 断连期间源文件 `(size, mtime_ns)` 改变 → 发送端续传重开前校验失败 → 拒接旧 `.part`，丢弃旧 `.part`/`.part.meta`，以新清单、新 `session_id` 从 0 重启；UI 按钮转为 `从头重新发送`。(b) `(size, mtime_ns)` 未变而内容已变（`same_mtime_content`）→ 发送端重算 `blake3_root` 不一致按 `ManifestMismatch`；否则接收端整文件 `blake3_root` 核对必然失败 → `DigestMismatch`，拒收并 ≤ 500 ms 清理 `.part`，发送端作废清单缓存重算后另起新会话。两条路径都必须保证**绝不拼接出错误文件**（接收目录零错误拼接产物）。(c) `.part.meta` 损坏 → `CorruptedMeta`；五元组与清单不一致 → `ManifestMismatch`；续传偏移或前缀摘要与 `.part` 实际内容不一致 → `InvalidPrefix`；超过 `86400 s` TTL → `ResumeExpired`——均清理残留后自动从偏移 0 重启。
   - **暂存配额（`01` §11）**：原生续传暂存总配额 `10 GiB`（`10 << 30 B`）、TTL `86400 s`，超限按 LRU 清理（`ResumeExpired`）。
4. **多文件部分失败保留语义**：10 文件目录传输至第 6 个注入盘满/校验失败，验证前 5 个已发布文件完好保留（绝不整目录回滚）、第 6 个 `.part` 在 ≤500 ms 内清理、UI 如实汇报部分结果。
   - **三段计数（`01` §10；`03` §3.2）**：会话终态为 `Failed`，精确记录 `saved / failed / incomplete = 5 / 1 / 4`（`P0-M4` 实测口径）；历史库 `transfer_sessions.saved_files = 5`、`failed_files = 1`，`transfer_items.item_state` 逐条与磁盘一致（前 5 个 `saved`、第 6 个 `failed`、其余 4 个 `incomplete`）。
   - **已发布条目保留**：`FileFailed` 仅令单条目失败，已完成发布的先前文件保持 `saved`；仅删除当前失败文件的 `.part` 与 `.part.meta`（≤ 500 ms）；`TransferDoneAck` 绝不触发跨文件回滚；`transfer_items` 更新绝不回滚已完成兄弟项（`DEC-008`）。
   - **零假报**：双方均不得显示“对端已保存”，发送端不得进入 `PeerSaved`，历史库不得出现虚造的完成记录。
   - **扩展注入**：第 6 个另注入路径非法（`UnsafePath`）与用户取消（`Cancel` → `Cancelled`），口径相同——已发布条目保留、当前 `.part` ≤ 500 ms 清理、UI 如实汇报部分结果；盘满映射 `DiskFull`，校验失败映射 `DigestMismatch`。
5. **群发任务信息隔离审计**：12 选 10 群发下抓包并核查单个接收方协议报文与 UI 状态，验证完全不可获知同批其他 9 台接收目标的存在。
   - **每目标独立（`01` §10）**：12 选 10 群发共享一次准备清单，但每个目标独立 `session_id`、独立 `manifest_id`、独立授权、独立进度与终态；离线目标自动跳过且不虚造历史。断言：10 个 `session_id` 两两不同且只出现在各自目标的连接上；每个 `session_id` 全程只绑定一个 `manifest_id`，续传五元组不跨目标混用；任一目标失败、拒绝或取消不影响其余 9 个目标。（`M1`：`01` §6 定义 `manifest_id = BLAKE3(清单核心)` 且核心不含 `session_id`/代次，同内容群发时其取值可以相同，Oracle 不以取值互异作判定，以 `session_id` 互异与零披露为判定。）
   - **零披露断言（`P0-M4` 口径）**：发往任一接收方的全部报文与 UI 状态严禁携带群发总量或其他接收者标识——抓包零出现其他 9 台的 `peer_id`/公钥/IP/MAC/设备名/端口（`leakedIds=[]`、`leakedAddrs=[]`、`countTenInOfferMetadata=false`）；接收端 UI、通知与历史库零出现其他接收者的任何标识；2 个未选目标同样零可见。
6. **未配对/错公钥/未授权零越权**：TLS RPK 未进入 `trust_pins.json` 已信态之前发送业务帧，验证零消息投递、零通知弹窗、零数据库写入。
   - **未进入 `TrustedMatch` 前仅允许握手帧（`01` §1.1）**：对端未进入 `trust_pins.json` 的 `TrustedMatch` 前，仅允许 `Hello`、`SessionOpen`/`SessionAccept`、`PairReq`/`PairRsp`；其余业务帧（`TransferReq`、`FileOffer`、`EmptyDirOffer`、`DataChunk`、`ChatMsg`，及 `FileData`/`Chat` 流头）零投递、零弹窗、零落库。`Hello` 亦可作 UDP 宣告报文（明文、无 TLS RPK 绑定，属未认证宣告，`01` §5 / `M8`），严禁触发任何状态变更、信任写入或自动建连（见 P18）。
   - **四态零投递（`02` §3.2；`P0-M6` 口径）**：`Untrusted` / `Pending` / `Revoked` / `MismatchLocked` 四态下 `delivered = 0`、`notifications = 0`、`historyWrites = 0`；四态均不得免确认接收、自动放行或自动续连。`TrustedMatch` 亦不等于自动接收：文件收发仍须接收者确认（自动接受默认关闭），未确认前接收目录零 `.part`；受理后拒收 → `Reject` → `Rejected`。
   - **错公钥 → `MismatchLocked`（`02` §3.2 #5–#7）**：`TrustedMatch` 下呈交公钥与钉扎不符 → `TrustedMismatch`，**先置内存 `mismatch_locked = true` 再落盘**，返回 `TrustMismatch`，锁定全部传输与自动重连；UI 以双指纹 `[≠]` 对比呈现（危险底色 + 下划线 + `[≠]` 角标，不以颜色为唯一载体）。**禁止 `TrustedMismatch → TrustedMatch` 直通**：须带外核验 + 二次确认转 `Revoked` 后重新走 `Pending`；落盘失败返回 `TrustMismatchPersistFailed`，内存保持锁定，此后即使呈交原正确公钥仍返回 `TrustMismatch`。比对必须常量时间（钉死 `ring = "=0.17.14"`，保留 `ring::constant_time::verify_slices_are_equal`，按 `DEC-022` 局部豁免 `deprecated`；`I4`），hex 解码失败按不匹配处理。
   - **信任库损坏 fail-closed（`03` §5；`02` §3.1）**：`trust_pins.json` 截断、JSON 损坏、`version != 1` 或超过 `1 MiB`（`MAX_TRUST_PINS_BYTES = 1,048,576`）→ `TrustPinsCorrupted` 并进入 `StoreCorruptOrUnreadable`：阻断全部自动信任与业务传输，仅可只读历史、排查指引与显式“备份并修复”；持久 L3 红横幅；**严禁视作空表重建覆盖**（注入损坏后原文件字节保持不变，直至用户显式修复）。
   - **SAS 配对负向（`02` §3.3；`DEC-019`）**：6 位 SAS 比对不一致 → `PairRsp(accepted=false, error_code=SasMismatch)`，**立即断开该配对会话与连接**，未写信任；连续错 3 次 → `PairingCooldownLocked`（`PAIRING_COOLDOWN_MS = 60_000`），期间拒绝一切配对请求，计数域为本机全局（跨对端，更换身份不可绕过），任一成功配对才清零；收到 `Spake2Pake` 一律 `accepted=false`。派生必须取 TLS 1.3 Exporter（`EXPORTER-GridYard-SAS`）：向量 `exporter = 32×0x11`、`pk_a = 32×0x01`、`pk_b = 32×0x02` → `SAS = 270005`；主动中间人（两段独立 TLS 会话）下两端屏幕显示的 SAS 必不相同。
7. **断外网纯内网零出口**：在 `--network none` 或断外网网关环境中执行全量流程并抓包，验证 0 个公网 DNS、STUN 或公网中继报文。
   - **判定指标（`02` §2.5）**：出口审计以 `nonLoopbackCount` 指标表达，公网出口报文计数必须为 `0`；合法 LAN/IPv6 对端流量不计入违规（`NonLoopbackForbidden` 仅为测试/审计护栏域，不得出现在生产错误码枚举、wire 或 IPC）。全量流程须覆盖发现、配对、传输、聊天、Web 门户与 R3 诊断导出，并主动制造解析机会（访问 `<host>.local`、不可解析名称、IPv6 与 IPv4 双栈候选）后确认零公共 DNS 查询。
   - **探测礼貌（`01` §12）**：探测仅面向用户选定或获准目标，包速率 ≤ `32 pkt/s`、单次超时 ≤ `3 s`；不得出现全网段扫描。
   - **诊断诚实（`02` §5）**：R3 报告 `claimedRootCause` 恒为 `null`、`guessesAllowed` 恒为 `false`、`retentionStatus` 未证实即 `unknown`；超时不得归因为 AP 隔离，可见路由无公网跳不得写成已证明留域；导出零私钥、PIN、Token 与用户主目录绝对路径。任何界面与文案不得出现公网假设（“请检查是否连接互联网”“联系云端客服”“已自动上传错误报告”）。
8. **Peer Relay / Server Relay 单层 E2E 密文透传审计**：审计中继进程内存、磁盘与日志，验证零落盘、全程均为 TLS 1.3 密文、`RelayReady` 后零明文字节注入。
   - **留域与配额（`01` §12）**：临时 Peer Relay 须两端均可 TCP 触达且其使用者显式授权开启；配额保护（限速/连接上限/TTL 自动过期，`PENDING_IDLE = 30 s`、清扫周期 `200 ms`、转发缓冲 `64 KiB`）。
   - **金丝雀审计口径**：在文件名、`rel_path`、文件内容、设备名与聊天正文中植入唯一金丝雀串，对中继进程的内存转储、磁盘（含临时目录）与日志做全量搜索，命中即 `Fail`；`RelayReady` 之后中继两条腿上的载荷必须是 TLS 1.3 `application_data` 记录，零明文字节注入、零改写（两端独立摘要一致）。中继除自身运行所需的锁与脱敏日志外不得落任何盘。
   - **票据负向**：双角色一次性 HMAC 票据（`RelayTicket`）——结构非法 → `TicketMalformed`；`mac_hex` 篡改 → `TicketInvalid`；角色不符或非 `sender`/`receiver` → `TicketRoleMismatch`；过期 → `TicketExpired`；`ticket_id` 重放 → `TicketReplayed`。均关闭连接、零转发、零票据复用。
   - **`DEC-016` 端点侧守卫（α/β 禁止中继聊天；`01` §12）**：中继只见 E2E 密文、无法检查帧类型，禁聊由**端点侧**三处 fail-closed。路径判定：本端连通引擎给出的层级或 `SessionOpen.path_tier` 任一为 `Tier2PeerRelay`/`Tier3ServerRelay` 即按中继处理。**聊天不入传输状态机（`01` §9 / `M10`）**：`ChatMsg`/`ChatAck` 属连接级 `Chat` 流，不触发任何传输状态转移；`DEC-016` 守卫在连接级（`RelayChatGuard`）于进入传输状态机前独立执行。
     1. **发送端**：拒开 `Chat` 流并返回 `ChatRelayForbidden`，保留草稿、禁自动重试；抓包断言中继连接上零 `Kind=0x03 Chat` 流头。
     2. **接收端**：中继路径连接上收到 `Kind=0x03 Chat` 流头（由独立对端注入）→ `ChatRelayForbidden` 并重置该流。
     3. **帧级**：中继路径连接上出现任何 `ChatMsg`/`ChatAck` → 丢弃并计 `rejected_relay_chat`，`delivered_chat_bytes` 恒为 `0`（零入库、零 UI 展示、零通知）。
   - **策略开关**：`SessionOpen.chat_relay_policy` 与 `SessionAccept.chat_relay_policy`（`Forbid` / `Allow`，**默认 `Forbid`**），生效策略仅在双方均为 `Allow` 时为 `Allow`。α/β 构建恒发 `Forbid`（`caps_bitmask` 的 `CAPS_RELAY_CHAT` 位必须发 `0`）；注入对端 `chat_relay_policy = Allow` 仍按 `Forbid` 处理并记脱敏日志，三处守卫口径不变。**GA 前**按 `DEC-016` 修订切换为每会话独立开关（默认关闭，开启后常驻“经中继”徽章）：开关默认关闭时口径与本项一致。
9. **局域网 Web 门户真实浏览器验收（R1 加强）**：真实手机/桌面浏览器验证默认自签 HTTPS Secure Context（`isSecureContext === true`）、**输入 PIN 前人工核对完整 DER SHA-256 64 位指纹及替换证书/指纹不匹配拒绝用例**（无法查看指纹的手机浏览器记 `Blocked`）、PIN 错 5 次锁定 60 秒、`Host`/`Origin` 校验、3 GB 流式上传主进程 RSS 增量 ≤64 MiB、断连 ≤500 ms 清理 `.part`。
   - **`DEC-019` 分级指纹核验（`04` §1.2；`DEC-019` 登记后对上一行“输入 PIN 前人工核对完整指纹”的判定口径，不放宽不匹配拒绝）**：上一行为 `v1.2` 原文、逐字保留；按 `DEC-019`（`DECISION-REGISTER` 优先级高于本目录 `v1.2` 措辞）与 `ADR-001` v1.4 §4 模块 3，人工核对由无条件硬前置改为**分级**——核对一致才可标「已核验」，未核验允许继续但必须诚实标注；不匹配一律硬拒。
     - **完整展示零截断**：桌面端与门户页均完整展示证书 DER SHA-256 **64 位小写 hex**（`4 行 × 4 组 × 4 字符`），零省略号、零 `overflow: hidden` 裁切；桌面端分组高亮首 16 与末 16 位；门户页指纹由服务端注入。
     - **「已核验」**：用户在浏览器证书详情中读到的 SHA-256 指纹，其**前 16 + 后 16 hex（共 32 字符，128 bit）**与桌面端展示一致 → 会话徽章标「已核验」。
     - **未核验**：允许继续，但全程诚实标「加密·未核验」，**绝不显示“安全”**；PIN 验证成功不得使徽章变为「已核验」或“安全”（严禁把“能点进去且 PIN 正确”等价为“已认证防中间人”）；门户页不得声称可替代浏览器证书详情中的人工核对。
     - **核验不一致（替换证书/指纹不匹配拒绝用例，`WEB-TLS-02`）**：以替换证书（相同 SAN、不同密钥）或篡改核验输入触发 → 门户页显示 `CertificateFingerprintMismatch`（“证书指纹与桌面端显示不一致，连接可能被冒充，已停止。”），中断流程并**禁用 PIN 输入与上传**，页面不提供继续入口。
     - **`Blocked` 口径**：无法查看自签证书指纹的浏览器，其首次可信引导记 `Blocked`，严禁虚报防 MITM；Oracle 自身严禁以“永久关闭浏览器证书校验”或 `--ignore-certificate-errors` 把 `Blocked` 洗成 `Pass`。
     - **iOS 优先引导**：iOS Safari 若允许信任自签证书，优先引导「加密·未核验 HTTPS」，优于明文 HTTP。
     - **私钥持久化**：私钥按安装实例持久化于 `<app_data_dir>/web-portal/tls-key.pem`（`0600`），重启后指纹不变；IP 变化重签（私钥不变）后桌面端与门户页展示的 64-hex 同步更新且一致，须重新核对。
   - **PIN 与令牌（`04` §1.3）**：PIN 为 6 位十进制 ASCII（非 6 位 ASCII 数字 → `400`；PIN 错 → `401` `PinInvalidOrWrong`）；验证成功立即消费旧 PIN 并换发新 PIN（新 PIN ≠ 旧 PIN）；Token 为 `256-bit`（hex 64 字符）、逐会话令牌表、每会话独立 Token；连续错 5 次 → `423 Locked` + `PinLocked60s`（`locked_until = now + 60_000`、`generation + 1`、令牌轮换，先内存失效旧令牌再经 `replace_owned_state_file()` 落盘 `secrets.json`；锁定生效即中止进行中 `/upload` 并 ≤ 500 ms 清理 `.part`，`DEC-022` / `F2`）；**刷新页面或清存储均不可绕过**；并发错 PIN 不得出现 `5xx` 或孤儿任务。桌面端须显式展示 PIN 锁事件并提供一键换 PIN/端口。
   - **会话时限与一键吊销（`04` §1.3、§1.7；新增）**：`SESSION_IDLE_TIMEOUT_MS = 900_000`（15 min 逐会话**滑动**闲置，仅应用层已认证请求/WS 帧刷新；进行中 `/upload` 不计闲置；协议层 ping/pong 不刷新）+ `SESSION_ABSOLUTE_TIMEOUT_MS = 43_200_000`（12 h 绝对上限，仅在请求开始时检查，进行中上传允许完成）；**`F2` / `DEC-022`**：15 min 滑动闲置与 12 h 绝对上限仅拒绝新请求，不中断进行中 `/upload`；仅显式吊销或 PIN 锁定中止进行中上传并在 ≤ 500 ms 清理 `.part`。超时或吊销后请求返回 `401` + `PortalSessionExpired`。桌面端“一键吊销全部 Web 会话”= `generation + 1` + 令牌轮换 + `WS_CLOSE_GRACE_MS = 100` 内关闭全部 WS + `TaskTracker` 显式汇合；吊销后全部旧令牌立即失效，进行中上传中止且 `.part` ≤ 500 ms 清理。时限以实测或**仅测试可用**的时钟注入验证并如实注明手段，严禁修改生产常量凑绿。
   - **HTTP 兼容档负向（`04` §1.5；`WEB-HTTP-01`；`DEC-006`；新增）**：
     - **默认关闭**：出厂绝不监听明文 HTTP（全新配置启动后明文端口无监听）。
     - **开启须红字不可绕过确认**：`POST /compat` **仅挂载于 HTTPS 路由**，并校验 loopback 对端 + Bearer + `application/json` + 精确确认串 `I_ACKNOWLEDGE_NO_ENCRYPTION_AND_NO_SECURE_CONTEXT`。点击开关时开关保持关闭并弹窗；点遮罩不关闭也不确认；初始焦点强制落在 `保持 HTTPS 安全模式`；`Esc` 等同保持 HTTPS；危险按钮禁绑默认 `Enter`；实底 `--gy-surface-solid`（禁毛玻璃）；红字披露三条风险；未勾选风险复选框前 `确认开启明文 HTTP` 保持 `disabled`。
     - **单次最长 10 min 自动关闭**：`COMPAT_HTTP_MAX_MS = 600_000`，到点自动关闭；关闭时 `2 s` 内有界停监听并拒绝新明文连接。
     - **双端常驻红条**：开启期间桌面与手机端顶部常驻不可自动消失的红/琥珀警示条，附 `立即关闭并切回 HTTPS`。
     - **禁沿用 HTTPS 档 PIN/令牌**：HTTP 档使用独立的一次性 PIN 与独立令牌域；HTTPS 档令牌对 HTTP 档请求、HTTP 档令牌对 HTTPS 档请求均被拒；到点或手动关闭即作废 HTTP 档全部 PIN/令牌。开启状态不落库（重启后仍为关闭）。
   - **`Host`/`Origin` 与 `Sec-Fetch-Site` 分级矩阵（`04` §1.4；`B2-D22`；新增）**：`Host` 单值精确匹配（拒绝伪造与重复头）；`Origin` 单值精确匹配，`POST` 与 `/ws` 必带；违者 `403` + `HostOriginForbidden403`。带凭据路由（`POST /pin`、`POST /compat`、`POST /upload`、`GET /ws`）：`same-origin` 放行，`none` / `same-site` / `cross-site` → `403`，头缺失回落 `Origin` 必带校验。只读导航/静态（`GET /`、`GET /health`、`GET /panel.js`）：`same-origin` / `none` 放行，`same-site` / `cross-site` → `403`，头缺失回落 `Origin` 校验（存在则须匹配）。`403` 一律附 `no-store` + `nosniff`；HTTP 兼容档同样适用；全路由响应统一附 `Cache-Control: no-store` 与 `x-content-type-options: nosniff`。
   - **`Transfer-Encoding` 全路由拒收与请求体边界（`04` §1.6；`M3A-HTTP-TE-CL-001`；新增）**：任一路由携带 `Transfer-Encoding`（含 TE+CL 并存）→ `400` + `BadRequestTeHeader`，附 `no-store` + `nosniff` + `Connection: close`，**零消费 PIN**；至少覆盖 `te_cl_get_health`、`te_cl_smuggle_pin`、`te_cl_complete_chunk_pin`。非上传请求体超过 `1024 B` → `413`；读体超过 `3 s` → `408`；`/upload` 的 `Content-Length` 缺失或不在 `1..=4_000_000_000` → `411`；并发上传 → `429`（`upload_slot = 1`）；`/compat` 非 loopback → `403`、非 JSON → `415`。
   - **WebSocket 与上传流水线（`04` §1.4/§1.7）**：子协议 `gridyard-portal.v1`（服务端回选）+ `gridyard-portal-token.v1.<token>`；`max_message_size(4096)`；`generation` 变更即 `100 ms` 内关闭旧连接；日志必须脱敏 `Sec-WebSocket-Protocol`。上传流式直写 `.part`（`create_new(true)` 独占创建），大文件字节流绝不经 JS/IPC 内存；完成后 `sync_all` → `gridyard-fs-atomic` 无覆盖发布（`name (n)` 避让与 `DiskPublishUnsupportedFs` fail-closed 同 #1 口径）→ 返回 `{ bytes, sha256, file }`；严禁原型式 `hard_link + remove` 直调；一期不支持浏览器断点续传。TLS 握手限流 `Semaphore(16)` + 单次握手 `5 s` 超时，慢握手连接不得饿死正常连接。
   - **终点诚实与零泄露（`04` §1.1；`02` §1）**：桌面管理面板与手机页面顶部均标注“本地桌面端即本次 Web 互传终点”，不得虚称跨跳 E2E；门户任何响应、页面与日志不得出现 Rust `Debug` 字符串、堆栈回溯、内部函数名、环境变量、PIN/Token 或私有绝对路径，不得出现公网假设文案。
10. **优雅停机与历史库损坏降级**：活动传输下发送 `SIGTERM` / 托盘退出，验证网络（≤2s 有界汇合）→ 存储 FIFO 排空 → UI 有序退出；SQLite 损坏时备份重建且 `trust_pins.json` 毫发无损。
   - **四阶段有序停机（`03` §9；`DEC-022` / `m6`）**：① 停止新接入（关闭监听/accept、`CancellationToken::cancel()`）→ ② 网络与传输任务有界汇合（关闭失同步流、`TaskTracker::wait()`，总预算 ≤ 2000 ms；单传输取消 ≤ 500 ms）→ ③ 存储 FIFO 排空（置停机标志 + 尾随 `Shutdown` 哨兵，`SENTINEL_ENQUEUE_TIMEOUT = 10 s` 防运行时线程死锁 → 排空哨兵前全部命令 → 提交 → `wal_checkpoint(TRUNCATE)` → 关闭连接，严禁截断已受理记录）→ ④ UI 销毁与进程退出（仅在 ②/③ 收口后）。断言：`stop_accept < net_drain < storage_fifo_drain < exit` 时间戳严格单调；已获回执的写命令重启后全部在库（零丢失），未获回执的命令不得虚报已落库（零虚增）；孤儿任务 `0`；严禁以 `drop(JoinHandle)` 替代显式排空。
   - **活动传输下的半成品（`DEC-022` / `F1`/`F4`）**：原生 `.part`/`.part.meta` 保留供续传，重启后可续传且整文件 `blake3_root` 核对通过；原生可恢复中断进入独立可续传非硬终态 `Interrupted`（允许同 `session_id` + 严格更高 `transfer_generation` 续传重开），SQLite `transfer_sessions.terminal_state` 仅存 4 个硬终态（`PeerSaved`/`Cancelled`/`Rejected`/`Failed`，不归档 `Interrupted`）；Web 门户进入硬终态 `Failed` 且 `.part` ≤ 500 ms 删除。
   - **三元组同序号隔离（`03` §4；`B2-D17`；新增）**：注入主库字节损坏（`SQLITE_CORRUPT`/`SQLITE_NOTADB`）、WAL 半写、孤立 `-wal`、`-shm` 残留、`quick_check` 非 `ok` 或迁移失败 → 关闭连接 → 依次经**无覆盖原子发布**隔离为 `gridyard.db.corrupt.<ts_ms>.<seq>`、`gridyard.db-wal.corrupt.<ts_ms>.<seq>`、`gridyard.db-shm.corrupt.<ts_ms>.<seq>`（同一事件三文件共用同一 `ts_ms` 与 `seq`，不存在的副文件跳过）→ `sync_dir` → 重建空库并迁移。断言：三个隔离文件序号一致；**绝不覆盖历史隔离文件**（预置旧三元组并记录摘要，隔离后逐一比对零变化）；遇 `Collision` 时三元组**整体**递增 `seq` 重试（至多 `MAX_CORRUPT_BACKUP_ATTEMPTS = 1024` 次），不得出现只递增部分文件的错序三元组；用户接收目录零触碰；**上一次隔离在主库改名后中断（主库缺失而 `-wal`/`-shm` 残留）时，新建空库前必须先经无覆盖发布隔离残留侧车并上报，绝不交给 SQLite 静默删除（隔离失败即 fail-closed）**。
   - **fail-closed 与隔离效果**：任一步失败即整体中止——不删除任何原文件、不重建、上报 `HistoryStoreCorrupt`；历史不可用但**传输与信任照常**。历史列表重置而**已信任设备与文件传输不受影响**（`ADR-001` §1.2 NFR-R4）：注入前后 `trust_pins.json` 的字节摘要与 `mtime` 完全一致（隔离与重建全程不读不写信任库，即上一行“毫发无损”的判定口径）；已信任设备仍为 `TrustedMatch`，历史库损坏后仍可完成一次文件传输与直连聊天；UI 文案如实说明“本地历史记录已损坏并已隔离备份，历史列表已重置；已信任设备与文件传输不受影响。”
   - **启动自检与迁移负向（`03` §1/§3.3）**：`PRAGMA` 读回（`journal_mode=WAL`、`synchronous=FULL`、`foreign_keys=ON`、`busy_timeout=5000`、`wal_autocheckpoint=1000`）任一不符 → fail-closed `HistoryStoreCorrupt`；迁移前快照（`VACUUM INTO` → `gridyard.db.migrate-snapshot.v<from>.<ts_ms>`）或迁移失败 → 中止并 `HistoryStoreCorrupt`，绝不静默丢表；`user_version` 高于最新 → 降级只读打开（不迁移、不写），传输与信任不受影响。
   - **OS 级进程单实例锁（`03` §8；`DEC-020` ④；新增）**：锁必须在打开历史库与信任库**之前**获取并在进程生命周期内持有；Windows 命名互斥量 `Local\GridYard-Next.SingleInstance`（`Local\` 按当前登录会话隔离，`ERROR_ALREADY_EXISTS` 即已有实例，`M9`）。第一实例运行时启动第二实例（相同 `app_data_dir`）→ 第二实例必须提示 `AnotherInstanceRunning`（“GridYard 已在运行，请勿重复启动。”，动作仅为激活已有实例后退出）且**不打开任何库**：`gridyard.db`、`-wal`、`-shm`、`trust_pins.json`、`secrets.json` 的字节摘要与 `mtime` 前后一致，无第二个 SQLite 连接；第一实例不受影响（进行中的传输不中断、不损坏）。补充注入：(a) 两实例由外部脚本同步拉起，重复 100 轮，恰好 1 个获得锁，另一个 `AnotherInstanceRunning`；(b) 独立外部 OS 进程先行持有 `gridyard.lock` 的 `flock` → 应用同样 `AnotherInstanceRunning` 且不打开任何库；(c) 锁文件从不删除（首实例退出后锁文件仍在，下一实例可正常获取）。
   - **历史库与业务备份零秘密审计（`03` §2/§6；`DEC-008`）**：SQLite 库中严禁存储任何 Ed25519 私钥、身份密钥、Web PIN/Token、TLS 私钥或 `trust_pins.json` 信任锚点（对 `gridyard.db`/`-wal`/`-shm` 做金丝雀字节扫描，零命中）。导出文件 `gridyard-backup-<utc_ms>.json` 仅含 `transfer_sessions`、`transfer_items`、`chat_messages`、`app_preferences` 导出白名单键与 `schema_version`；Ed25519 私钥、身份密钥、`trust_pins.json`、Web PIN/Token、门户 TLS 私钥、`.part`/`.part.meta`、临时文件、`peers_cache` 及不导出的偏好键零出现；UI 以红/琥珀警示框明示备份不含私钥、身份密钥与信任库。导入防御：超过 `64 MiB`（`MAX_BACKUP_IMPORT_BYTES = 67,108,864`）、`schema_version != 1`、未知字段、非法 hex、出现敏感键名（`pin`、`token`、`secret`、`private_key`、`spki`、`pins`）→ 整体拒收；`rel_path`/`final_name` 仅作历史展示，**绝不**据此写磁盘；导入在单事务内按主键追加，冲突跳过。

## 3. 协议与存储负向注入矩阵（`v1.3` 新增，`v1.4` 对齐 `DEC-022`；注入点 → 期望错误码 / 可观察结果 → 依据）

- 本表是 §2 各门“新增”子项的集中索引，与各门子项同为强制性断言，编号供验收回执引用：`P*` 协议层、`T*` 信任层、`S*` 存储与发布层、`W*` Web 门户层。
- 错误码一律为 `02` §2.2 的规范 `PascalCase` 字符串码（线上不得出现数字 wire code）。所有拒收均须**零副作用**：零落盘（已发布条目保留除外）、零状态复活、零 UI 假报、零秘密泄露；静默丢弃类（`StaleGeneration` / `TerminalSession`）仅允许脱敏调试日志。
- 黑盒注入由独立夹具在线上执行；期望值取自 `01` §13 金标准向量表与本表，不取自实现侧夹具。

| 编号 | 注入点 | 期望错误码 / 可观察结果 | 依据 | 门 |
| :--- | :--- | :--- | :--- | :--- |
| P1 | 控制帧 `Len = 1,048,577`；`Hello`/`DiscoPing`/`DiscoPong` `Len = 1025`；中继控制帧 `Len = 4097`；`Len = 0xFFFF_FFFF` | `PayloadTooLarge`；仅凭 `10 B` 帧头即拒收，零载荷读取、零按 `Len` 分配 | `01` §2 | #2 |
| P2 | `DataChunk` `Len = 4,194,353` / `Len < 48` | `PayloadTooLarge` / `ProtocolViolation` | `01` §2、§13 | #2 |
| P3 | `Flags & 0xFFFC != 0`；非 `DataChunk` 帧置 `bit0`/`bit1` | `ProtocolViolation` | `01` §2、§13 | #2 |
| P4 | 帧头 `Ver ≠ 协商值`；`Type` 未分配（`0x0000` / `0xFFFF`）；帧头不足 `10 B` 即中断 | `UnsupportedVersion`（关闭连接，零业务帧）/ `InvalidMsgType` / 视为失同步：关闭受影响流或连接并丢弃半帧，绝不在失同步流上续读 | `01` §2、§4、§8 | #2 |
| P5 | 畸形 `Hello` fuzz（≥ 10,000 例随机变异 + 金标准负向向量） | 已定义字段非法或 `pubkey ≠ TLS RPK` → `ProtocolViolation` 并断连；`major ≠ 0x02` → `UnsupportedVersion` 并断连；未知字段 → 忽略且语义不变；全程不 panic、零状态变更 | `01` §5、§13 | #2 |
| P6 | 非 `Hello` 控制帧含未知字段或 JSON 非法 | `CodecError` | `01` §5、§6 | #2 |
| P7 | `zstd` 膨胀炸弹（解压输出 > `uncompressed_len`）；解压失败或输出长度 ≠ `uncompressed_len` | `ProtocolViolation`，关闭受影响流，条目 `FileFailed(ProtocolViolation)`，`.part`/`.part.meta` ≤ 500 ms 清理 | `01` §7 | #2 |
| P8 | `chunk_size` 非 `4096` 倍数或越界 | `TransferRsp{accepted:false, error_code: ProtocolViolation}` | `01` §6、§7 | #2、#3 |
| P9 | `uncompressed_offset` 非对齐；`uncompressed_len` 与 `min(chunk_size, size − offset)` 不符或 `< 1`；`LAST_CHUNK` 标志与末块不符或其后再来 `DataChunk`；帧类型与流类型白名单不符 | `ProtocolViolation` | `01` §3、§7、§9 | #2、#3 |
| P10 | `chunk_blake3` 或整文件 `blake3_root` 不符 | `DigestMismatch`，拒收并 ≤ 500 ms 清理 `.part` | `02` §2.2 | #3 |
| P11 | 流头魔数不符或不足 `31 B`；`Kind` 未分配（如 `0x05`）；`Control`/`Chat`/`Probe` 流 `session_id ≠ 0`；`FileData` 流 `session_id = 0` | `BadFrameHeader` / `InvalidMsgType` / `ProtocolViolation` / `StaleGeneration` | `01` §3、§13 | #2 |
| P12 | 打开代次为 `0` 或不大于已见最高；迟到或零代次的帧与流头 | `NonMonotonicGeneration`（拒绝打开，被拒代次永不重试）/ `StaleGeneration`（静默丢弃，零 UI 闪烁） | `01` §8 | #2 |
| P13 | 硬终态会话（`PeerSaved`/`Cancelled`/`Rejected`/`Failed`，不含可续传 `Interrupted`）收到任意帧或新流头（含更高代次 `TransferReq`） | `TerminalSession`：静默丢弃、终态不变、复活计数 `0` | `01` §8；`DEC-022` | #2 |
| P14 | `Receiving` 下直收 `TransferDoneAck` 等非法转移 | `InvalidTransition`，状态不变，关流并清理 `.part` | `01` §9 | #2 |
| P15 | `rel_path` 含 `..`、绝对路径、平台保留名或归一化后逃逸 | `TransferRsp{accepted:false, error_code: UnsafePath}`，接收目录零新目录项 | `01` §6；`02` §2.2 | #2、#4 |
| P16 | 中继路径下发端开 `Chat` 流、收端收 `Kind=0x03` 流头、帧级出现 `ChatMsg`/`ChatAck` | 三处均 `ChatRelayForbidden`，`delivered_chat_bytes = 0`；注入对端 `chat_relay_policy = Allow` 结论不变；守卫在连接级执行（聊天不入传输状态机，`M10`） | `01` §9、§12 | #8 |
| P17 | 中继票据结构非法 / `mac_hex` 篡改 / 错角色 / 过期 / `ticket_id` 重放 | `TicketMalformed` / `TicketInvalid` / `TicketRoleMismatch` / `TicketExpired` / `TicketReplayed`；关闭连接、零转发 | `01` §12；`02` §2.2 | #8 |
| P18 | 伪造 UDP `DiscoPing`/`DiscoPong` 或 UDP `Hello`（未认证宣告，`M8`） | 不触发任何状态变更：不写信任库、不建连、不投递、不弹窗 | `01` §4、§5 | #6 |
| P19 | 四阶段各断流点、空目录各断流点与 `TransferDoneAck(ok=false)` | 原生可恢复断流进非硬终态 `Interrupted`（允许同 `session_id` + 严格更高 `transfer_generation` 续传，清单不一致/非法 → `Rejected`）；不可恢复错误、Web 断流与 `TransferDoneAck(ok=false)` 终态 `Failed`（均不得进入 `PeerSaved`、不得显示“对端已保存”）；接收目录无以最终名存在的残缺文件；④ 断流后已发布条目保留；硬终态重开必为 `TerminalSession` | `01` §9、§11；`DEC-022` | #2 |
| P20 | 控制帧 `reason` / `Error.detail` > `1024 B` 或 `DiscoPong.observed_addr` > `256 B`（UTF-8 字节） | `ProtocolViolation`，零副作用 | `01` §6；`DEC-022` | #2 |
| T1 | 未进入 `TrustedMatch` 前发送业务帧 | 仅允许 `Hello`/`SessionOpen`/`SessionAccept`/`PairReq`/`PairRsp`；其余零投递、零弹窗、零落库 | `01` §1.1 | #6 |
| T2 | `Untrusted` / `Pending` / `Revoked` / `MismatchLocked` 四态下的业务帧 | `delivered = 0`、`notifications = 0`、`historyWrites = 0` | `02` §3.2 | #6 |
| T3 | `TrustedMatch` 下呈交不符公钥；错配锁定落盘失败 | `TrustMismatch` + `MismatchLocked`，禁止直通 `TrustedMatch` / `TrustMismatchPersistFailed`，内存保持锁定、禁放行，临时文件残留 `0`（公钥比对钉死 `ring = "=0.17.14"`，保留 `ring::constant_time::verify_slices_are_equal`） | `02` §3.2；`03` §5；`DEC-022` | #6 |
| T4 | SAS 比对不一致；连续错 3 次；`PairReq.method = Spake2Pake`；主动中间人 | `SasMismatch` 并立即断开配对会话与连接 / `PairingCooldownLocked`（60 s，本机全局计数）/ `accepted=false` / 两端显示的 SAS 必不相同 | `02` §3.3；`01` §6 | #6 |
| T5 | `trust_pins.json` 截断、JSON 损坏、`version != 1`、超过 `1 MiB` | `TrustPinsCorrupted` → `StoreCorruptOrUnreadable`：阻断全部自动信任与业务传输，持久 L3 红横幅，原文件不被重建覆盖 | `03` §5；`02` §3.1 | #6、#10 |
| S1 | 不支持无覆盖/硬链的文件系统，且兼容发布模式保持默认关闭 | 100% `DiskPublishUnsupportedFs`；未发布 `.part` 删除、哨兵零改动；UI 仅 `更换本地接收目录` / `取消未完成项` | `03` §7.1；`02` §4 | #1 |
| S2 | `name (n)` 避让超过 64 次仍冲突 | `Collision`，零发布、零覆盖 | `03` §7.1 | #1 |
| S3 | 兼容模式复制中途 `SIGKILL` 后重启 | UI 告警 `CompatPublishIncomplete`；绝不自动删除用户侧文件名（半成品与 `.part` 均保留）；重试递增 `name (n)`；`publish_compat` 已按 `DEC-022` 移除（仅 `publish_compat_journaled` 公开）；`compat-publish.journal` 写入上限 `MAX_JOURNAL_BYTES = 1 MiB`、`clear()` 经 `replace_owned_state_file()` 原子替换 | `03` §7.3、§7.4；`DEC-022` | #1 |
| S4 | 兼容模式下目标目录只读 / 已满 | `PermissionDenied` / `DiskFull`，不得降级为覆盖 | `02` §4 | #1 |
| S5 | `replace_owned_state_file()` 目标越界（用户目录、`..`、绝对路径拼接、符号链接、白名单外文件名；白名单仅 `trust_pins.json`、`secrets.json`、`compat-publish.journal` 与 `*.part.meta`） | `OwnedStatePathRejected`，零副作用，记审计日志 | `03` §7.4；`DEC-022` | #1 |
| S6 | `crates/` 中 `fs::rename` 直接调用出现在 `replace_owned_state_file()` 之外；或调用点超出 `gridyard-storage` 与 `gridyard-fs-atomic::compat_journal`（仅 `compat-publish.journal`）白名单 | CI `grep` 门禁 `BLOCKING` | `03` §7.4；`DEC-022` | #1 |
| S7 | 第 6 个文件注入盘满 / 校验失败 / 路径非法 / 取消 | `saved / failed / incomplete = 5 / 1 / 4`；已发布条目保留；当前 `.part` ≤ 500 ms 清理；终态 `Failed` | `01` §10；`03` §3.2 | #4 |
| S8 | 续传：源 `(size, mtime_ns)` 改变 / `same_mtime_content` / `.part.meta` 损坏 / 五元组不一致 / 前缀不一致 / 超 `86400 s` | `ManifestMismatch` / `ManifestMismatch` 或 `DigestMismatch` / `CorruptedMeta` / `ManifestMismatch` / `InvalidPrefix` / `ResumeExpired`；均绝不拼接出错误文件 | `01` §11；`02` §2.2 | #3 |
| S9 | 第二实例启动；两实例同步拉起；外部进程先行持有 `flock`（Windows 命名互斥量 `Local\` 按登录会话隔离） | `AnotherInstanceRunning` 且不打开任何库；恰好 1 个实例持锁，首实例不受影响 | `03` §8 | #10 |
| S10 | 历史库损坏（主库损坏、WAL 半写、孤立 `-wal`、`-shm` 残留、迁移失败） | 三元组同序号隔离后重建并上报 `HistoryStoreCorrupt`；上一次隔离在主库改名后中断（主库缺失而 `-wal`/`-shm` 残留）时，新建空库前必须先无覆盖隔离残留侧车并上报，绝不静默删除；SQLite `transfer_sessions.terminal_state` 仅存 4 硬终态；`trust_pins.json` 毫发无损；传输与信任照常 | `03` §3.2、§4；`DEC-022` | #10 |
| S11 | 隔离命名冲突；隔离或重建任一步失败 | 三元组整体递增 `seq`（至多 1024 次），历史隔离文件零覆盖 / 整体中止，不删原文件、不重建 | `03` §4 | #10 |
| S12 | `PRAGMA` 读回不符；迁移前快照或迁移失败；`user_version` 高于最新 | fail-closed `HistoryStoreCorrupt` / 中止并 `HistoryStoreCorrupt`，绝不静默丢表 / 降级只读，传输与信任不受影响 | `03` §1、§3.3 | #10 |
| S13 | 停机时队列中仍有已受理写命令 | 停机标志 + 尾随 `Shutdown` 哨兵（`SENTINEL_ENQUEUE_TIMEOUT = 10 s`），FIFO 排空哨兵前全部命令后落库（零丢失、零虚增、严禁截断已受理记录）；四阶段时间戳严格单调；孤儿任务 `0` | `03` §1、§9；`DEC-022` | #10 |
| S14 | 业务备份导出 / 导入 | 导出零黑名单内容、零不导出偏好键；导入超 `64 MiB`、`schema_version != 1`、未知字段、非法 hex、敏感键名 → 整体拒收，`rel_path`/`final_name` 绝不写盘 | `03` §6 | #10 |
| S15 | 历史库文件金丝雀字节扫描 | 私钥、身份密钥、PIN/Token、TLS 私钥、信任锚点零命中 | `03` §2 | #10 |
| W1 | 替换证书 / 篡改核验输入 | `CertificateFingerprintMismatch`，中断流程，禁用 PIN 输入与上传 | `04` §1.2 | #9 |
| W2 | 未核验会话全程 | 仅标「加密·未核验」；出现“安全”，或 PIN 成功后徽章升级 → `Fail` | `04` §1.2 | #9 |
| W3 | 非 6 位 ASCII 数字 PIN；PIN 错；连续错 5 次 | `400` / `401` / `423` + `PinLocked60s`（锁 60 秒、令牌轮换，刷新或清存储不可绕过；进行中 `/upload` 中止且 `.part` ≤ 500 ms 清理） | `04` §1.3、§1.7；`DEC-022` | #9 |
| W4 | 闲置超 15 min（含仅 ping/pong 刷新）；达 12 h 绝对上限；令牌已吊销 | `401` + `PortalSessionExpired`；15 min 滑动闲置与 12 h 绝对上限仅拒绝新请求，不中断进行中 `/upload`；仅显式吊销或 PIN 锁定中止进行中上传并 ≤ 500 ms 清理 `.part`（见 W3/W5） | `04` §1.3、§1.7；`DEC-022` | #9 |
| W5 | 一键吊销全部 Web 会话 | 全部旧令牌失效；WS ≤ 100 ms 关闭；进行中上传中止且 `.part` ≤ 500 ms 清理 | `04` §1.3、§1.7 | #9 |
| W6 | 非法或重复 `Host`；`Origin` 缺失或不匹配 | `403` + `HostOriginForbidden403` | `04` §1.4 | #9 |
| W7 | `Sec-Fetch-Site` 矩阵违例 | 带凭据路由：`none` / `same-site` / `cross-site` → `403`；只读导航/静态：`same-site` / `cross-site` → `403` | `04` §1.4 | #9 |
| W8 | 任一路由携带 `Transfer-Encoding`（含 TE+CL 并存） | `400` + `BadRequestTeHeader`，`Connection: close`，零消费 PIN | `04` §1.6 | #9 |
| W9 | 请求体与长度边界 | 体 > `1024 B` → `413`；读体 > `3 s` → `408`；`/upload` 缺 `Content-Length` 或越界 → `411`；并发上传 → `429`；`/compat` 非 loopback → `403`、非 JSON → `415` | `04` §1.4、§1.6 | #9 |
| W10 | 出厂配置；HTTP 档开启缺红字确认或确认串 | 明文端口无监听 / 拒绝开启 | `04` §1.5 | #9 |
| W11 | HTTP 档开启超过 10 min；关闭后超过 `2 s` | 自动关闭 / 停监听并拒绝新明文连接；双端常驻红条与 `立即关闭并切回 HTTPS` 全程在位 | `04` §1.5 | #9 |
| W12 | HTTP 档与 HTTPS 档交叉使用 PIN/令牌；HTTP 档开启后重启 | 双向拒绝 / 到点或手动关闭后全部作废 / 重启后仍为关闭（不落库） | `04` §1.5；`03` §3.4 | #9 |
| W13 | WS 消息超过 `4096 B`；`generation` 变更后的旧 WS | 拒收 / ≤ 100 ms 关闭 | `04` §1.4 | #9 |
| W14 | 门户日志与响应 | `Sec-WebSocket-Protocol` 零 Token 明文；零 `Debug` / 堆栈 / 内部函数名 / 环境变量 / PIN / Token / 私有绝对路径；零公网假设文案 | `04` §1.4；`02` §1 | #9 |
| W15 | 3 GB 流式上传与断连（原阈值，原样保留） | 主进程 RSS 增量 ≤ 64 MiB；`.part` ≤ 500 ms 清理 | `04` §1.7 | #9 |

## 4. 阶段归属（`DEC-017`；只标注何时验，不删减三端要求）

- 本表只标注各门在各平台的**最早必验时点**，10 项门与三端（Linux / Windows / macOS）要求全部保留、不删减、不豁免：GA 发行前 Linux 与 Windows 的 10 项门必须全量 `Pass`（iOS Safari 按 `DEC-017` 允许以 `Blocked` + 未核验 HTTPS / 10 min HTTP 兜底文档化闭环）；macOS 三端要求原样保留，在 `1.x` 首个 macOS 发布前必须全量 `Pass`。
- 阶段未到或无实机的平台/层一律如实记 `NotRun` 或 `Blocked`，不得以其他平台通过代替，不得据此关闭对应门；compile-guarded 代码路径不计为已运行验证。
- 新增连通层落地时 #2、#3、#7、#8 必须在新层上重跑：Tier 3 Server Relay 于 `Phase 1.5`（`gridyard-server`），Tier 1 `DCUtR` 与 `quinn` 于 `Phase 2`。

| 门 | Linux（`Phase 1-α` → `1-β` → `GA`） | Windows | macOS | 后续层重跑 / 备注 |
| :--- | :--- | :--- | :--- | :--- |
| #1 | α：`renameat2(RENAME_NOREPLACE)` 与仅 `EINVAL` 硬链回退、三组 + ④ 兼容发布模式、`replace_owned_state_file()` 越界注入、`fs::rename` grep 门禁；β/GA：经桌面 UI 全量复跑 | GA（`MoveFileExW` 与共享冲突有界重试，`P0-B2` 实机） | 1.x（`renamex_np(RENAME_EXCL)` + `F_FULLFSYNC`，`P0-B3` 实机） | compile-guarded 分支不等于已验 |
| #2 | α：金标准状态机向量 + 无头四点断流 + 空目录路径 + 协议负向注入；β/GA：UI“对端已保存”零假报口径 | GA | 1.x | `Phase 2`：`quinn` 传输上复跑断流注入 |
| #3 | α：T0 直连 + T2 中继（`zstd` 1 级）；β/GA：经桌面 UI 复跑 | GA | 1.x | `Phase 1.5`：Tier 3 Server Relay 路径；`Phase 2`：Tier 1 `DCUtR` 路径 |
| #4 | α；β/GA：UI 部分结果汇报 | GA | 1.x | — |
| #5 | α：抓包与协议报文零披露；β：UI 状态零披露 | GA | 1.x | — |
| #6 | α：四态信任状态机、SAS、信任库 fail-closed | GA（信任库 NTFS ACL 口径随 `P0-B2`） | 1.x | `Phase 2`：`spake2` 配对方法解锁后补验 |
| #7 | α：全量流程；GA：随 `P0-A` 在校园实网复跑 | GA | 1.x | 每新增一层连通路径必须重跑：Tier 3 于 `Phase 1.5`，Tier 1/`quinn` 于 `Phase 2` |
| #8 | α：Tier 2 Peer Relay 三处守卫与金丝雀审计；β/GA：复跑 | GA | 1.x | Tier 3 Server Relay 于 `Phase 1.5`；`chat_relay_policy = Allow` 每会话开关（默认关闭）于 GA 验 |
| #9 | α：Linux HTTP/WS 层断言（含全部 `W*` 行）；β：真实浏览器 UI 断言（门户页随 `WP-08` 落地）；GA：iOS Safari | GA（Windows 桌面壳 `P0-B2` 通过后） | 1.x | 门户默认端口锁定于 GA |
| #10 | α：`SIGTERM` 四阶段停机、三元组隔离、Linux `flock` 单实例锁、备份零秘密；β：托盘退出 | GA（命名互斥量与 NTFS ACL 口径随 `P0-B2`） | 1.x | — |
