# 01 — 协议 v2 线编码、两级代次与四阶段确认（Proto v2 Wire & ACK）

- **文档状态**：**`FROZEN (v1.5, 2026-12-26)`** —— `gridyard-proto`（`T-010`）、`gridyard-net` / `gridyard-core`（`T-011`）与 `gridyard-server`（`Phase 1.5`）的唯一协议基准，亦是 `tests/e2e-oracle/README.md` 独立黑盒验收的对齐基准（v1.3 合入 `DEC-024` B14 存在性询问与 `DEC-026` B9 中继宿主会话级授权/配额/`GYR1-` 整串邀请及 Wave 2 增量夹具口径；§1–§11、`MsgType` 与附录 A 零线协议变更）。
- **v1.5 增量**：§12 扩展 TCP 分区目录、邀请信箱与中继回退，§13 冻结新增夹具。
- **v1.4 增量**：§12 冻结中继聊天的双端授权，§10/§13 明确本机群发回执与新增夹具。
- **依据来源**：`AGENTS.md` §2.1–2.3；`docs/decisions/DECISION-REGISTER.md` v2.6（`DEC-004`/`005`/`016`/`017`/`018`/`019`/`022`/`024`/`026`/`028`/`029`、`OPEN-03`）；`docs/adr/ADR-001-architecture.md` v1.5（§1.2、§3.3、§4 模块 2–4、§5）；`docs/handoffs/batch2-decision-sheet.md` §8 终局签收（`B2-D01`–`D10`）；升格对象 `docs/handoffs/spec-drafts/01-proto-v2-wire-and-ack.draft.md`；`P0-M1`/`M3b`/`M4`/`M5`/`M7`/`M8` 实测收据。
- **变更控制**：本文件任何线字段、码位、常量或状态转移的变更，必须先在 `DECISION-REGISTER.md` 登记并取得用户确认，再修订本文件并递增版本；执行代理严禁擅自变更。
- **收据迁移声明**：`m4`（`18 B` 帧头 / `14 B` 流头）、`m8`（`256 KiB` 帧）、`m3b`（`1,000,000 B` 块）的既有收据基于已被终稿推翻的布局，**不直接迁移**；本文只沿用其语义结论，字节级行为以 §13 金标准向量与重跑 Oracle 为准。

---

## 1. 传输基线、术语与 JSON 标量规则

1. **原生 P2P 传输栈**（一期）：`TCP + TLS 1.3 RFC 7250 Ed25519 Raw Public Key（rustls 0.23）+ yamux`；`PeerId = BLAKE3(Ed25519 公钥 32 B)`，编码为 64 位小写 hex。对端未进入 `trust_pins.json` 的 `TrustedMatch` 前，仅允许 `Hello`、`SessionOpen`/`SessionAccept`、`PairReq`/`PairRsp` 握手帧，其余业务帧零投递、零弹窗、零落库（Oracle #6）。
2. **`yamux` 精确边界**（B5）：只消除应用层多流调度阻塞，不消除 TCP 丢包传输层队头阻塞；`quinn`（QUIC）归 `Phase 2`，`WSS 443` 归 `Phase 1.5`。
3. **术语**：**连接**＝一条 `TCP+TLS+yamux` 会话；**连接会话**＝由 `SessionOpen`/`SessionAccept` 绑定连接级代次 `conn_gen` 的端点会话；**传输会话**＝以 `session_id`（16 B CSPRNG，32 位小写 hex）标识的一次文件/目录传输，`transfer_generation` 单调递增；**条目**＝传输会话中的一个文件或空目录，以 `file_index` 标识；角色上连接分**发起方**（`yamux` 客户端）/**应答方**（服务端），传输分**发送端 `S`**/**接收端 `R`**。
4. **JSON 标量规则**（适用于 §5–§6 全部控制帧）：`u64` 一律为十进制数字符串（与 `DEC-021` 的 IPC 口径统一，规避 2^53 精度丢失）；`u16`/`u32`/`bool`/枚举字符串用 JSON 原生类型；字节串（`session_id`、哈希、公钥、`tx_id`）一律小写 hex；字段名 `snake_case`；UTF-8。

## 2. 帧头（`10 B`，大端，无帧魔数）

```text
偏移   0        2        4        6                      10
       +--------+--------+--------+-----------------------+---------------+
       |  Ver   |  Type  | Flags  |         Len           |    Payload    |
       |  2 B   |  2 B   |  2 B   |         4 B           |   Len 字节    |
       +--------+--------+--------+-----------------------+---------------+
Ver   = 0x0200（高字节主版本 0x02；低字节次版本 = Hello 协商值，v1.0 恒为 0x00）
Type  = MsgType（§4）；Len = Payload 字节数（u32）
Flags : bit0 = COMPRESSED_ZSTD (0x0001)；bit1 = LAST_CHUNK (0x0002)；bit2..15 保留，必须为 0
```

- **`B2-D01`/`B2-D02` 终稿**：帧头不含魔数、不含代次字段；魔数 `GYS2` 仅存在于流头（§3）。
- **解码次序与拒收码**（任一步失败即停止，绝不进入下一步）：
  1. 读满 `10 B`；不足（对端中断或取消）即视为流失同步：立即关闭受影响流/连接并丢弃半帧状态（`AGENTS.md` §2.3 / `C1`），绝不在失同步流上续读；
  2. 校验 `Ver`（`Hello` 帧只校验主版本为 `0x02`；其余帧 ≠ 协商值 → `UnsupportedVersion`）；
  3. 解析 `Type`（未分配码位 → `InvalidMsgType`）；
  4. 校验 `Flags`（`(Flags & 0xFFFC) != 0` → `ProtocolViolation`；`bit0`/`bit1` 仅 `DataChunk` 可置位，其余类型 `Flags != 0` → `ProtocolViolation`）；
  5. **先校验 `Len` 再分配内存**：`Len` 超过该类型上限 → `PayloadTooLarge`，此时禁止任何按 `Len` 申请的缓冲；`DataChunk` 的 `Len < 48` → `ProtocolViolation`；
  6. 通过后才分配 `Len` 字节并读入载荷。
- **载荷上限**：

| 帧类型 | `Len` 上限 | 常量名 |
| :--- | ---: | :--- |
| `Hello` / `DiscoPing` / `DiscoPong` | `1024 B` | `MAX_PROBE_PAYLOAD` |
| `RelayInvite` / `RelayJoin` / `RelayReady` | `4096 B` | `MAX_RELAY_CONTROL_PAYLOAD` |
| 其余控制帧（JSON） | `1,048,576 B`（1 MiB） | `MAX_CONTROL_PAYLOAD` |
| `DataChunk`（`48 B` 子头 + 字节体） | `4,194,352 B`（= 48 + 4 MiB） | `MAX_DATA_PAYLOAD` |

## 3. 流头（定长 `31 B`，大端）与两级 `generation`

```text
偏移   0         4       6       7                         23              31
       +---------+-------+-------+--------------------------+---------------+
       |  GYS2   |  Ver  | Kind  |        session_id        |  generation   |
       |   4 B   |  2 B  |  1 B  |          16 B            |     8 B       |
       +---------+-------+-------+--------------------------+---------------+
Kind  : 0x01 Control | 0x02 FileData | 0x03 Chat | 0x04 Probe
```

- 每个 `yamux` 新流**必须**以且仅以一个流头开始，其后仅承载 §2 帧序列。
- **校验规则**：
  - **R1 结构**：`GYS2` 不符或不足 `31 B` → `BadFrameHeader`；`Ver` ≠ 协商值 → `UnsupportedVersion`（协商完成前的首条 `Control` 流头只校验主版本为 `0x02`）；`Kind ∉ {0x01,0x02,0x03,0x04}` → `InvalidMsgType`。
  - **R2 `FileData`**：`session_id` 必须非零；`(session_id, generation)` 即不可变 `(session_id, transfer_generation)`，必须对应已获 `TransferRsp(accepted=true)` 的活跃传输会话：该 `session_id` 已终态 → `TerminalSession`；会话未打开、代次为 `0`、小于或大于活跃代次 → `StaleGeneration`。流一经建立，绑定在整个生命周期内不可变。
  - **R3 `Control`/`Chat`/`Probe`**：`session_id` 必须全零（非零 → `ProtocolViolation`）；`generation` 即连接级代次 `conn_gen`，必须等于本连接 `SessionAccept` 生效值：`0` 或小于 → `StaleGeneration`，大于 → `ProtocolViolation`。
  - **R4 流类型 × 帧类型白名单**（违者 → `ProtocolViolation`）：`Control` 承载除 `DataChunk`/`ChatMsg`/`ChatAck`/`DiscoPing`/`DiscoPong` 外的全部控制帧；`FileData` 仅 `DataChunk`；`Chat` 仅 `ChatMsg`/`ChatAck`；`Probe` 仅 `DiscoPing`/`DiscoPong`。
  - **R5 `DEC-016`**：中继路径（`Tier2PeerRelay`/`Tier3ServerRelay`）未双向授权时收到 `Kind=0x03 Chat` 流头 → `ChatRelayForbidden` 并重置该流（§12）。
- **两级代次分工**（`B2-D04` 终稿细化）：

| 层级 | 名称 | 取值 | 载体 | 单调域与校验 |
| :--- | :--- | :--- | :--- | :--- |
| 连接级 | `conn_gen` | `u64 ≥ 1` | `Control`/`Chat`/`Probe` 流头 `generation`；`SessionOpen.generation`（发起方提议值）、`SessionAccept.generation`（生效值） | 每对端每进程：应答方要求提议值严格大于已见最高，否则 `NonMonotonicGeneration` |
| 传输级 | `transfer_generation` | `u64 ≥ 1` | `FileData` 流头 `generation`；跨传输控制帧消息体 `transfer_generation` | 每个 `session_id`：严格大于该会话已见最高值（§8） |

- **连接级代次流程**：发起方提议 `g ≥ 1`（实现取本进程对该对端上次成功值 + 1），写入首条 `Control` 流头与 `SessionOpen.generation`；应答方校验 `g` 严格大于已见最高 → 记为已见最高并回 `SessionAccept{generation: g}`，本连接 `conn_gen = g`；否则回 `Error{error_code: NonMonotonicGeneration, detail: 已见最高}` 并关闭连接，发起方以 `detail + 1` 重试一次。迟到旧连接（较小 `conn_gen`）的事件一律 `StaleGeneration` 丢弃。
- **一致性校验**：(a) `FileData` 流头 `generation` 必须等于打开该会话的 `TransferReq.transfer_generation`；(b) 跨传输控制帧消息体 `transfer_generation` 必须等于该 `session_id` 当前活跃代次，否则按 §8 丢弃；(c) `DataChunk` 子头不携带代次（由流头绑定）；(d) 同一连接可复用多条 `Control` 流，其流头 `generation` 全部等于同一 `conn_gen`。

## 4. `MsgType` 完整码表（`u16`，大端；`B2-D03`）

| 分区 | 码位 | 名称 | 类型 | 方向 | 核心字段 | 关键契约 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| `0x00` 发现与探活 | `0x0001` | `Hello` | 控制 | 双向（连接首帧） | `proto_ver` `peer_id` `pubkey` `device_name` `tcp_port` `ipv6_addrs[]` `is_reply` `caps_bitmask` | 唯一宽松解析点；协商次版本与能力（§5） |
| | `0x0002` | `DiscoPing` | 控制 | UDP 宣告 / `Probe` 流 | `tx_id` `sent_at_mono_ns` | 明文未认证宣告，仅用于收集候选 |
| | `0x0003` | `DiscoPong` | 控制 | UDP 单播应答 / `Probe` 流 | `tx_id` `observed_addr` | 同上 |
| `0x00` 配对与信任 | `0x0010` | `PairReq` | 控制 | 发起方→对端 | `method` `peer_id` 可选 `spake2_msg` `key_confirm_mac` | 一期仅 `Sas6`/`Fingerprint` |
| | `0x0011` | `PairRsp` | 控制 | 对端→发起方 | `method` `accepted` 可选 `reason` `error_code` | SAS 单次失败即断会话（`02` §3.3） |
| `0x01`–`0x04` 会话与传输 | `0x0101` | `TransferReq` | 控制 | `S→R` | `session_id` `transfer_generation` `manifest_id` `is_directory` `root_name` `empty_dirs[]` `total_files` `total_bytes` `files[]` | 打开或重开传输会话（阶段①）；代次单调 |
| | `0x0102` | `TransferRsp` | 控制 | `R→S` | `session_id` `transfer_generation` `accepted` 可选 `error_code` `reason`；`resume_offsets[]` | `accepted=false` → `Rejected` |
| | `0x0103` | `SessionOpen` | 控制 | 发起方→应答方 | `generation` `peer_id` `device_name` `path_tier` `chat_relay_policy` | 绑定 `conn_gen`；承载 `DEC-016` 策略开关（默认 `Forbid`） |
| | `0x0104` | `SessionAccept` | 控制 | 握手应答方→发起方，握手后双向 | `generation` `chat_relay_policy` | 回显生效 `conn_gen`，已建立的中继连接上可同步本端意愿（§12） |
| | `0x0105` | `FileOffer` | 控制 | `S→R` | `session_id` `transfer_generation` `file_index` `rel_path` `size` `blake3_root` `chunk_size` | 单文件条目开始；须与清单一致 |
| | `0x0106` | `EmptyDirOffer` | 控制 | `S→R` | `session_id` `transfer_generation` `file_index` `rel_path` | 空目录条目；零数据块 |
| | `0x0107` | `FileEnd` | 控制 | `S→R` | `session_id` `transfer_generation` `file_index` `chunk_count` | 该文件全部数据块已发出 |
| | `0x0201` | `DataChunk` | **数据（二进制）** | `S→R`（仅 `FileData` 流） | 定长 `48 B` 子头 + 原始/`zstd` 字节体 | §7；字节流绝不经 JSON |
| | `0x0301` | `FileVerifyAck` | 控制 | `R→S` | `session_id` `transfer_generation` `file_index` `verified` 可选 `error_code` `reason` | 阶段③：仅无覆盖原子发布且目录项可见后发 `verified=true` |
| | `0x0302` | `TransferDone` | 控制 | `S→R` | `session_id` `transfer_generation` | 全部条目阶段③完成后发出 |
| | `0x0303` | `TransferDoneAck` | 控制 | `R→S` | `session_id` `transfer_generation` `ok` 可选 `error_code` | 阶段④：唯一“对端已保存”终点；空目录亦必经；绝不触发跨文件回滚 |
| | `0x0304` | `FileFailed` | 控制 | `R→S` | `session_id` `transfer_generation` `file_index` `error_code` 可选 `reason` | 单条目失败 → 会话 `Failed`，已发布条目保留 |
| | `0x0401` | `Cancel` | 控制 | 双向 | `session_id` `transfer_generation` 可选 `reason` | → `Cancelled`；`.part` ≤ 500 ms 清理 |
| | `0x0402` | `Reject` | 控制 | `R→S` | `session_id` `transfer_generation` 可选 `reason` | 受理后用户拒收 → `Rejected` |
| | `0x0403` | `Error` | 控制 | 双向 | 可选 `session_id` 可选 `transfer_generation` `error_code` 可选 `detail` | 会话级或连接级致命错误 → `Failed` 或断连 |
| `0x05` 聊天 | `0x0501` | `ChatMsg` | 控制 | 双向（仅 `Chat` 流） | `msg_id` `utc_ms` `content_type` `body` 可选 `reply_to` | `msg_id` 幂等去重。中继路径未获双端授权时拒开（§12） |
| | `0x0502` | `ChatAck` | 控制 | 接收方→发送方（仅 `Chat` 流） | `msg_id` `status` | 仅表“已送达并落库”，绝不表已读 |
| `0x06` 协调与中继 | `0x0601` | `Coord` | 控制 | 端点↔校内服 | `op` + 随 `op` 载荷 | TCP 见 §12，WSS 部署待实测 |
| | `0x0602` | `Dcutr` | 控制 | 端点↔端点/辅助节点 | `op` + 随 `op` 载荷 | 归 `Phase 2`（`T1`） |
| | `0x0603` | `RelayInvite` | 控制 | 中继宿主→受邀端点 | `relay_addr` `ticket` | `T2` 一次性双角色票据 |
| | `0x0604` | `RelayJoin` | 控制 | 端点→中继宿主 | `ticket` `claimed_role` | 票据校验失败回 `Error(Ticket*)` |
| | `0x0605` | `RelayReady` | 控制 | 中继宿主→端点 | `ticket_id` `role` | 发出后中继仅盲转发单层 E2E TLS 密文 |

- `0x0000` 非法；各分区未列出的码位为**保留**，收到即 `InvalidMsgType`。新增码位须走变更控制。
- `DiscoPing`/`DiscoPong` 在 UDP 上为无流头的独立数据报（`10 B` 帧头 + JSON，总长 ≤ `1034 B`，`Flags = 0`），接收方一律视为未认证宣告，不触发任何状态变更。
- 新增的 `0x0003`、`0x0103`–`0x0107`、`0x0304`、`0x0402`、`0x0403`、`0x0502`、`0x0604`、`0x0605` 均落在所属分区内，不改动 `ADR-001` §5.2 既有码位。

## 5. `Hello` 协商（`B2-D06` 前向兼容）

- **位置**：每条连接建立后，发起方在首条 `Control` 流发送 `Hello`，应答方以 `Hello(is_reply=true)` 应答；双方 `Hello` 完成前不得发送其他帧。`Hello` 亦可作为 UDP 宣告使用相同结构——**UDP 宣告为明文未认证报文**（无 TLS RPK 绑定，`M8`），仅作候选线索，严禁触发任何状态变更、信任写入或自动建连。
- **协商规则**：`major = proto_ver >> 8`；`major != 0x02` → `UnsupportedVersion` 并断连；`negotiated_minor = min(本地次版本, 对端次版本)`；`effective_caps = local_caps_bitmask & peer_caps_bitmask`。`Hello` 帧自身与其所在首条 `Control` 流头的 `Ver` 携带发送方自身版本，接收方只校验主版本；协商完成后，所有帧头与流头的 `Ver` 必须等于 `(0x02 << 8) | negotiated_minor`。
- **宽松解析边界**：`Hello` 是唯一忽略未知字段的控制帧（未知字段不得改变任何语义）；但已定义字段的类型、长度与格式必须合法，且 `pubkey` 必须等于 TLS 握手所得 RPK 公钥，否则 `ProtocolViolation` 并断连。除 `Hello` 外全部控制帧启用 `deny_unknown_fields`，未知字段 → `CodecError`。
- **前向兼容纪律**：发送方只发送 `negotiated_minor` 已定义的字段；新字段一律 `Option` 且默认不序列化。
- **`caps_bitmask` 位定义**（未定义位发送 `0`，接收时按 `0` 处理）：`bit0 CAPS_CHUNK_ZSTD`（支持 `Flags.bit0` 压缩块）；`bit1 CAPS_RESUME`（支持 `resume_offsets`）；`bit2 CAPS_RELAY_CHAT`（支持每会话中继聊天开关。旧 α/β 为 `0`，支持方案 A 的连接握手置 `1`，此位不代表授权）；`bit3 CAPS_QUIC`（`Phase 2`，发 `0`）；`bit4 CAPS_SPAKE2`（`Phase 2`，发 `0`）。

## 6. 控制帧字段契约

类型记法：`u64s`＝`u64` 十进制字符串；`hex32`＝16 B 小写 hex；`hex64`＝32 B 小写 hex。除 `Hello` 外全部 `deny_unknown_fields`。

| 消息 | 字段（类型） | 约束 |
| :--- | :--- | :--- |
| `Hello` | `proto_ver`(u16) `peer_id`(hex64) `pubkey`(hex64) `device_name`(string ≤ 64 B) `tcp_port`(u16) `ipv6_addrs`(string[] ≤ 8) `is_reply`(bool) `caps_bitmask`(u32)；可选 `quic_port`(u16，`Phase 2` 前不发) | §5 |
| `SessionOpen` / `SessionAccept` | `generation`(u64s) 和 `chat_relay_policy`(`Forbid` \| `Allow`)，`SessionOpen` 另含 `peer_id`(hex64) `device_name` `path_tier`(`Tier0Direct` \| `Tier1HolePunch` \| `Tier2PeerRelay` \| `Tier3ServerRelay`) | `generation ≥ 1`；握手时恒发 `Forbid`，握手后限同代中继连接显式更新（§12） |
| `PairReq` / `PairRsp` | `method`(`Sas6` \| `Fingerprint` \| `Spake2Pake`) `peer_id`(hex64) 可选 `spake2_msg` `key_confirm_mac`；应答含 `accepted`(bool) 可选 `reason` `error_code` | 收到 `Spake2Pake` 一律 `accepted=false` |
| `TransferReq` | `session_id`(hex32) `transfer_generation`(u64s) `manifest_id`(hex64) `is_directory`(bool) `root_name`(string) `empty_dirs`([{`index`(u32), `rel_path`}]) `total_files`(u32) `total_bytes`(u64s) `files`([{`index`(u32), `rel_path`, `size`(u64s), `blake3_root`(hex64), `chunk_size`(u32)}]) | `total_files == files.len()`；条目 `index` 全会话唯一；`rel_path` 为相对归一化路径、无 `..`、无绝对路径、无平台保留名 |
| `TransferRsp` | `session_id` `transfer_generation` `accepted`(bool) 可选 `error_code` `reason`；`resume_offsets`([{`file_index`(u32), `verified_uncompressed_offset`(u64s)}]) | `accepted=false` 时 `error_code` 必填 |
| `FileOffer` | `session_id` `transfer_generation` `file_index`(u32) `rel_path` `size`(u64s) `blake3_root`(hex64) `chunk_size`(u32) | 与清单同 `file_index` 条目逐字段一致 |
| `EmptyDirOffer` | `session_id` `transfer_generation` `file_index`(u32) `rel_path` | 与清单同 `file_index` 条目一致 |
| `FileEnd` | `session_id` `transfer_generation` `file_index`(u32) `chunk_count`(u32) | `chunk_count == ceil(size / chunk_size)`；消除跨流到达顺序不确定性 |
| `FileVerifyAck` | `session_id` `transfer_generation` `file_index`(u32) `verified`(bool) 可选 `error_code` `reason` | `verified=true` 仅在无覆盖原子发布且父目录 `fsync` 完成后发出；`verified=false` 与 `FileFailed` 同义处理 |
| `FileFailed` | `session_id` `transfer_generation` `file_index`(u32) `error_code` 可选 `reason` | 当前 `.part`/`.part.meta` ≤ 500 ms 清理 |
| `TransferDone` | `session_id` `transfer_generation` | 仅当全部条目均收到 `FileVerifyAck(verified=true)` 后发出 |
| `TransferDoneAck` | `session_id` `transfer_generation` `ok`(bool) 可选 `error_code` | 阶段④唯一终点 |
| `Cancel` / `Reject` | `session_id` `transfer_generation` 可选 `reason` | `Reject` 仅 `R→S` |
| `Error` | 可选 `session_id`(hex32) 可选 `transfer_generation`(u64s) `error_code` 可选 `detail` | 连接级错误两者皆缺；`detail` 不得含秘密、Token 或私有绝对路径 |
| `ChatMsg` / `ChatAck` | `msg_id`(小写带连字符 UUID) `utc_ms`(u64s) `content_type`(v1.0 恒 `text/plain`) `body`(string) 可选 `reply_to`(UUID)；`ChatAck` 含 `status`(`Delivered` \| `Duplicate`) | `body` ≤ `MAX_CONTROL_PAYLOAD` |
| `DiscoPing` / `DiscoPong` | `tx_id`(24 位小写 hex) `sent_at_mono_ns`(u64s)；`DiscoPong` 另含 `observed_addr`(string) | 未认证 |
| `RelayInvite` / `RelayJoin` / `RelayReady` | `relay_addr`(string) `ticket`(`RelayTicket`)；`claimed_role`(`sender` \| `receiver`)；`ticket_id` `role` | `RelayTicket { session_id(hex32) ticket_id(string) role expires_at_ms(u64s) mac_hex(hex64) }`，HMAC-SHA256、一次性 |
| `Coord` / `Dcutr` | `op`(string) + 随 `op` 载荷 | TCP 见 §12 / 归 `Phase 2` |

- **`manifest_id` 定义**：`manifest_id = BLAKE3(清单核心 JSON)`，清单核心为 `TransferReq` 去除 `session_id`、`transfer_generation`、`manifest_id` 三字段后的 serde 序列化结果（结构体字段序固定，`files`/`empty_dirs` 按 `index` 升序）。
- **自由文本字段上限（`DEC-022` / `m7`）**：所有控制帧的 `reason`、`Error.detail` 上限 **`1024 B`**（UTF-8 字节）；`DiscoPong.observed_addr` 上限 **`256 B`**（UTF-8 字节）；超限 → `ProtocolViolation`。兼容发布模式下 `FileVerifyAck(verified=true)` 必须待 `03` §7.3 五步全部完成后发出（`M3`）。
- **清单校验失败**（`chunk_size` 越界或非 4096 倍数、计数不符等）→ `TransferRsp{accepted:false, error_code: ProtocolViolation}`；`rel_path` 不安全 → `TransferRsp{accepted:false, error_code: UnsafePath}`。

## 7. 数据帧：子头、块、哈希与压缩

```text
DataChunk Payload（Len = 48 + body.len()）
偏移 0        4                  12                 16        48
     +--------+------------------+------------------+---------+---------------+
     |file_idx| uncompressed_off | uncompressed_len | chunk_b3|     body      |
     |  u32   |       u64        |       u32        |  32 B   |  Len - 48 B   |
     +--------+------------------+------------------+---------+---------------+
```

- `uncompressed_offset` 恒为未压缩偏移且 `offset % chunk_size == 0`；`uncompressed_len == min(chunk_size, size − offset)` 且 `≥ 1`（零字节文件无数据块）；`chunk_blake3 = BLAKE3(未压缩块)`。
- `Flags.bit1 (LAST_CHUNK)` ⇔ `offset + uncompressed_len == size`；同一文件在 `LAST_CHUNK` 之后再收到 `DataChunk` → `ProtocolViolation`。
- `Flags.bit0 = 0` 时 `body.len() == uncompressed_len`（原样字节）。
- **块长**（`B2-D07` 终稿）：`DEFAULT_CHUNK_SIZE = 1,048,576 B`（1 MiB）；合法区间 `65,536 ≤ chunk_size ≤ 4,194,304` 且**必须是 `4096` 整数倍**；由发送端在 `TransferReq.files[].chunk_size` 声明，接收端只校验不协商。
- **两级哈希**：逐块核对 `chunk_blake3`；整文件 `blake3_root = BLAKE3(h0 ‖ h1 ‖ … ‖ h(n−1))`，其中 `hi` 为第 `i` 块 `chunk_blake3` 的 32 B 原始字节（非 hex 文本），按 `uncompressed_offset` 升序拼接。**零字节文件** `n = 0`，取 `blake3_root = BLAKE3(空输入)`。接收端续传时直接用 `.part.meta` 持久化的块哈希拼接计算，免重读整文件。
- **压缩**（`B2-D08` 修订定稿）：LAN 直连（`T0`/`T1`）默认不压缩；`T2`/`T3` 中继路径默认 `zstd` **1 级**；由发送端逐块决定并以 `Flags.bit0` 如实标识。
  - **跳过名单**：文件后缀或文件头魔数命中已压缩格式时整文件不压缩。后缀（大小写不敏感）：`.zip .jar .apk .rar .7z .gz .bz2 .xz .zst .lz4 .jpg .jpeg .png .gif .webp .heic .mp3 .aac .ogg .opus .flac .m4a .mp4 .mkv .mov .webm .avi .pdf .iso`。魔数（文件起始字节 hex）：`504B0304`（zip）、`526172211A07`（rar）、`377ABCAF271C`（7z）、`1F8B`（gzip）、`425A68`（bzip2）、`FD377A585A00`（xz）、`28B52FFD`（zstd）、`04224D18`（lz4）、`FFD8FF`（jpeg）、`89504E47`（png）、`47494638`（gif）、`664C6143`（flac）、`4F676753`（ogg）、`494433` 与 `FFFB`/`FFF3`/`FFF2`（mp3）、`25504446`（pdf）；容器判定：起始为 `52494646` 且偏移 8 起为 `57454250`（webp）或 `57415645`（wav）；偏移 4 起为 `66747970`（`ftyp`：mp4/m4a/mov/heic）；偏移 `0x8001` 起为 `4344303031`（iso）。
  - **逐块回退**：某块 `zstd` 压缩后长度 `≥` 未压缩长度 → 该块 `Flags.bit0=0` 原样发送，保证永不膨胀。
  - **解压防线**：接收端以 `uncompressed_len` 为输出上限解压；解压失败或输出长度 `≠ uncompressed_len`（含超过，防压缩炸弹）→ `ProtocolViolation`，关闭受影响流并令该条目 `FileFailed(ProtocolViolation)`。
  - 压缩输出字节不是金标准（随 `zstd` 库版本可变），契约只约束解压结果与长度。

## 8. `generation` 不可变与防复活：四条硬拒绝不变量

| # | 错误码 | 触发条件 | 处置 |
| :--- | :--- | :--- | :--- |
| 1 | `NonMonotonicGeneration` | `TransferReq.transfer_generation == 0` 或 `≤` 该 `session_id` 已见最高代次；`SessionOpen.generation == 0` 或 `≤` 应答方已见最高 `conn_gen` | 拒绝打开并计入丢弃；被拒代次永不重试，只允许更高代次或全新会话 |
| 2 | `StaleGeneration` | 帧或流头代次 `== 0`、小于活跃代次，或大于活跃代次且非打开帧 | 静默丢弃（仅脱敏调试日志），零 UI 闪烁；`dropped_stale_frames + 1` |
| 3 | `TerminalSession` | 会话进入**硬终态** `PeerSaved`/`Cancelled`/`Rejected`/`Failed` 后到达的任何帧与新流头（任意代次） | 静默丢弃，终态不变；`dropped_terminal_frames + 1`；复活计数恒为 `0` |
| 4 | `UnsupportedVersion` | 帧头或流头 `Ver` ≠ 协商值 | 关闭连接，零业务帧 |

- 传输会话登记表按 `session_id` 记录最高代次与当前状态；`TransferReq` 命中**已进入硬终态**的 `session_id` → `TerminalSession`（即使代次更高；复活必须换新 `session_id`）。
- **`Interrupted` 为独立可续传非硬终态（`DEC-022` / `F1`/`F4`）**：原生可恢复断网/强杀使会话进入 `Interrupted`；重连后允许以**同一 `session_id` + 严格更高 `transfer_generation`** 的 `TransferReq` 重开（`Interrupted → Accepted`），而硬终态 `PeerSaved`/`Cancelled`/`Rejected`/`Failed` 一律拒绝重开。
- 进入取消、拒绝或失败硬终态后，迟到回调与跨连接旧事件一律按代次丢弃。

## 9. 四阶段 ACK 状态机（无 IO，逐帧按会话序输入）

**状态枚举**：`Idle` / `Accepted` / `Receiving` / `Syncing` / `Interrupted`（可续传非硬终态）/ `PeerSaved` / `Cancelled` / `Rejected` / `Failed`；**硬终态＝后四个**（`PeerSaved` 对应原 `ADR-001` 的 `Completed`，`DEC-022` 统一命名）。

| # | 当前状态 | 事件 | 次态 | 约束 |
| :--- | :--- | :--- | :--- | :--- |
| 1 | `Idle` | `TransferReq` | `Accepted` | 先过 §8 不变量；清单不合法 → 走 #3 |
| 2 | `Accepted` | `TransferRsp(accepted=true)` | `Accepted` | 阶段①完成；续传时携带 `resume_offsets` |
| 3 | `Accepted` | `TransferRsp(accepted=false)` | `Rejected` | `error_code` 必填 |
| 4 | `Accepted` | `FileOffer` | `Receiving` | `file_index` 须在清单内且未处理 |
| 5 | `Accepted` | `EmptyDirOffer` | `Syncing` | 零数据块；不经 `Receiving` |
| 6 | `Accepted` | `TransferDone` | `Syncing` | 置 `done_seen`（零条目会话） |
| 7 | `Accepted` | `Cancel` / `Reject` / `Error` / `FileFailed` | `Cancelled` / `Rejected` / `Failed` / `Failed` | |
| 8 | `Receiving` | `DataChunk` | `Receiving` | 偏移连续递增；`LAST_CHUNK` 后再来 → `ProtocolViolation` |
| 9 | `Receiving` | `FileEnd` | `Syncing` | 零字节文件可无 `DataChunk` 直接 `FileEnd`；否则须已见 `LAST_CHUNK` |
| 10 | `Receiving` | `Cancel` / `Reject` / `Error` / `FileFailed` | `Cancelled` / `Rejected` / `Failed` / `Failed` | 当前 `.part` ≤ 500 ms 清理 |
| 11 | `Receiving` | `TransferDoneAck` / `TransferDone` / `FileOffer` / `EmptyDirOffer` / `FileVerifyAck` | 不变 | `InvalidTransition` |
| 12 | `Syncing` | `FileVerifyAck(verified=true)` | `Accepted` | 阶段③完成；该条目标记 `saved` |
| 13 | `Syncing` | `FileVerifyAck(verified=false)` / `FileFailed` | `Failed` | 当前 `.part` ≤ 500 ms 清理；已发布条目保留 |
| 14 | `Syncing` | `TransferDone` | `Syncing` | 置 `done_seen` |
| 15 | `Syncing` | `TransferDoneAck` | 已置 `done_seen`：`ok=true` → `PeerSaved`，`ok=false` → `Failed`；未置 `done_seen` 不变 | 未置 `done_seen` → `InvalidTransition`；`ok=true` 为阶段④唯一终点，`ok=false` 严禁假报已保存（`F3`） |
| 16 | `Syncing` | `Cancel` / `Reject` / `Error` | `Cancelled` / `Rejected` / `Failed` | |
| 17 | `Syncing` | `DataChunk` / `FileOffer` / `EmptyDirOffer` / `TransferReq` | 不变 | `InvalidTransition` |
| 18 | 任一硬终态 | 任意帧或新流头 | 不变 | 丢弃；`TerminalSession`（不含可续传 `Interrupted`） |
| 19 | `Accepted` / `Receiving` / `Syncing` | `Interrupt`（内部事件：原生可恢复断网/强杀） | `Interrupted` | 已 `saved` 条目保留；在传条目回退 `Pending`；`.part`/`.part.meta` 保留供续传（`DEC-022` / `F1`） |
| 20 | `Interrupted` | `TransferReq`（同 `session_id` + 严格更高 `transfer_generation`） | 清单合法且一致 → `Accepted`；清单非法或不一致 → `Rejected` | 保留既有 `saved` 条目；`Cancel`/`Reject`/`Error`/`FileFailed` 转对应硬终态；其余非打开帧 → `InvalidTransition` |

- **条目严格串行**：发送方收到上一条目的 `FileVerifyAck(verified=true)` 后才发下一 `FileOffer`/`EmptyDirOffer`；同一传输会话同一时刻至多一个条目在传。
- **固化不变量**：`(Receiving, TransferDoneAck) → InvalidTransition`（`T-003` §8 #1）；`EmptyDirOffer` 走 `Accepted → Syncing`（零数据块、`intermediateState = Syncing`），并**必经** `FileVerifyAck(verified=true)` 与 `TransferDone` 后由 `TransferDoneAck(ok=true)` 进入 `PeerSaved`（③/④ 显式分离，空目录同验）。
- **聊天不入传输状态机**：`ChatMsg`/`ChatAck` 属连接级 `Chat` 流，不触发任何传输状态转移；`DEC-016` 守卫在连接级（`RelayChatGuard`）于进入传输状态机前独立执行（§12，`M10`）。
- **零假报**：`PeerSaved` 是唯一允许向用户显示“对端已完整保存”的状态；阶段①–③ 任一可恢复断流原生进 `Interrupted`（可续传）、Web 进 `Failed`；不可恢复错误进 `Failed`。

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Accepted: "TransferReq (代次单调且会话未终态)"
    Accepted --> Accepted: "TransferRsp (accepted=true)"
    Accepted --> Rejected: "TransferRsp (accepted=false)"
    Accepted --> Receiving: "FileOffer"
    Accepted --> Syncing: "EmptyDirOffer (零数据块) / TransferDone (置 done_seen)"
    Receiving --> Receiving: "DataChunk"
    Receiving --> Syncing: "FileEnd"
    Syncing --> Accepted: "FileVerifyAck (verified=true, 阶段③)"
    Syncing --> Failed: "FileVerifyAck (verified=false) / FileFailed"
    Syncing --> Syncing: "TransferDone (置 done_seen)"
    Syncing --> PeerSaved: "TransferDoneAck (done_seen && ok=true, 阶段④)"
    Syncing --> Failed: "TransferDoneAck (done_seen && ok=false)"
    Accepted --> Interrupted: "Interrupt (原生可恢复断流)"
    Receiving --> Interrupted: "Interrupt (原生可恢复断流)"
    Syncing --> Interrupted: "Interrupt (原生可恢复断流)"
    Interrupted --> Accepted: "TransferReq (同 sid + 更高 tg, 清单一致)"
    Interrupted --> Rejected: "TransferReq (清单不合法) / Reject"
    Interrupted --> Cancelled: "Cancel"
    Interrupted --> Failed: "Error / FileFailed"
    Accepted --> Cancelled: "Cancel"
    Receiving --> Cancelled: "Cancel (.part ≤ 500 ms 清理)"
    Syncing --> Cancelled: "Cancel"
    Accepted --> Rejected: "Reject"
    Receiving --> Rejected: "Reject"
    Syncing --> Rejected: "Reject"
    Accepted --> Failed: "Error / FileFailed"
    Receiving --> Failed: "Error / FileFailed"
    Syncing --> Failed: "Error"
    PeerSaved --> [*]
    Cancelled --> [*]
    Rejected --> [*]
    Failed --> [*]
```

## 10. 多文件部分失败保留与 12 选 10 群发隔离

- **部分失败保留（严禁整批回滚）**：多文件传输中某文件盘满、校验失败、路径非法或被取消时，已完成发布的先前文件保持 `saved`，仅删除当前失败文件的 `.part` 与 `.part.meta`（≤ 500 ms）；会话终态 `Failed`，并精确记录 `saved / failed / incomplete` 三段计数（`P0-M4` 实测口径：`5 saved / 1 failed / 4 incomplete`，`.part` 清理 0.423 ms）。`TransferDoneAck` 绝不触发跨文件回滚。
- **群发信息隔离**：12 选 10 群发共享一次准备清单，每个目标独立 `session_id`、独立授权、独立进度与终态；离线目标自动跳过且不虚造历史。因 `manifest_id = BLAKE3(清单核心)` 不含 `session_id`/代次，同内容群发时取值可相同（`M1` 澄清，隔离不以 `manifest_id` 互异为判据）。发往任一接收方的全部报文与 UI 状态严禁携带群发总量或其他接收者标识（`P0-M4` 实测 `leakedIds=[]`、`leakedAddrs=[]`、`countTenInOfferMetadata=false`）。

- **DEC-028b**：`batch_id` 与逐目标启动结果仅在本机 Core 与桌面间传递，禁止进入线帧、清单或对端日志。已启动按真实独立传输会话记账，未启动按设备明确报告既有码，不从事件先后或超时猜测。重试不得重发本批已启动目标。

## 11. 续传、源变更拒绝与半成品生命周期

- **续传握手**：重连后发送端以同一 `session_id`（处于 `Interrupted` 非硬终态）、严格更高 `transfer_generation` 重发 `TransferReq`（`Interrupted → Accepted`）；接收端校验 `.part.meta` 绑定五元组 `(manifest_id, file_index, file_size, chunk_size, blake3_root)` 与本次清单完全一致，一致则在 `TransferRsp.resume_offsets` 返回各文件已校验的未压缩偏移，否则按 `ManifestMismatch` 丢弃旧 `.part`/`.part.meta` 并从 0 重启。
- **源变更防线**：发送端续传重开前必须校验源文件 `(size, mtime_ns)` 与清单创建时一致，变更即拒接旧 `.part`，以新清单、新 `session_id` 从 0 重启。`(size, mtime_ns)` 未变而内容已变的情形由两级哈希兜底：发送端重算 `blake3_root` 发现不一致按 `ManifestMismatch` 处理；否则接收端末块后的整文件 `blake3_root` 核对必然失败 → `DigestMismatch`，拒收并清理 `.part`，发送端作废清单缓存重算后另起新会话。两条路径都保证绝不拼接出错误文件。
- **暂存配额**：原生续传暂存总配额 `10 GiB`（`10 << 30 B`），TTL `86400 s`，超限按 LRU 清理（`ResumeExpired`）。

| 触发事件 | 会话状态 | 原生 P2P `.part` 与 `.part.meta` | Web 门户 `.part` | 对端可观察结果 |
| :--- | :--- | :--- | :--- | :--- |
| 任一方显式 `Cancel` | `Cancelled`（硬终态） | ≤ 500 ms 内删除当前条目；已发布条目保留 | ≤ 500 ms 内删除 | 明确“已取消”，不可续传，绝不复活 |
| 校验失败 / 路径非法 / 源变更 | `Failed`（硬终态） | ≤ 500 ms 内删除当前条目 | ≤ 500 ms 内删除 | 明确报错拒收 |
| 可恢复断网 / 进程强杀 | **`Interrupted`**（原生，可续传非硬终态）/ `Failed`（Web，硬终态） | 保留供续传（受 10 GiB / 24h TTL 约束） | ≤ 500 ms 内删除（一期不支持浏览器续传） | 原生“已中断，可续传”；Web“已清理半成品” |
| 全部条目发布完成 + `TransferDoneAck(ok=true)` | `PeerSaved`（硬终态） | `.part` 已原子改名为最终目标，`.part.meta` 清理 | 同左 | 双方各自展示“对端已保存” |

- `Interrupted` 是原生可续传**在途状态**（允许同 `session_id` + 更高 `transfer_generation` 重开），**不是**硬终态；SQLite 历史库 `transfer_sessions.terminal_state` 仅归档四个硬终态（`PeerSaved`/`Cancelled`/`Rejected`/`Failed`，`DEC-022`）。

## 12. Tier 0–4、一期范围与 `DEC-016` 端点守卫

- **留域底线**（B6/R3）：零公网控制面、零 STUN、零公网中继、零公共 DNS、零遥测；探测仅面向用户选定或获准目标，包速率 ≤ `32 pkt/s`、单次超时 ≤ `3 s`。
- **一期范围**（`DEC-004`/`DEC-017`/`DEC-018`）：实施 **`T0` + `T2` + `T4`**；`T1`（`DCUtR` 与 `quinn`）归 `Phase 2`；`T3`（`gridyard-server`）的可选 TCP 客户端按 DEC-029 解锁。
- **`OPEN-03` 参数初值**（schema 与合法边界已冻结，GA 以 `P0-A` 校准锁定）：单候选连接超时 `3 s`；Happy Eyeballs 交替间隔 `250 ms`；`T0` 总预算 `8 s`；`T2` 建链预算 `10 s`；固定端口 + 小范围回退。
- **T3 校内协调服（v1.5，DEC-029）**。默认关闭，仅连接显式内网或回环 IP 字面量与端口，禁 DNS。沿用纯 TCP Coord 的 Register、List、IssueRelay、Unregister。每次操作默认使用节点 Ed25519 签名 DirectoryPop，兼容服务端可选或强制验签。目录准入口令经 TCP 发送，仅适用于受控校内网络，PoP 不提供通道保密性。续租、查询、轮询均须限频、有界退避，停机有界注销（≤500 ms）并汇合任务。
  - IssueRelay 成功仍返回 RelayPair，同时在 (partition, target_peer_id) 信箱加入记录 `{ peer_id, invite }`（发起节点标识与接收角色邀请）。按签发顺序保留最近 8 条，票据到期即失效，注销或租约到期清空。新增 `PollInvites { partition, auth_token?, peer_id, pop? }` → `PendingInvites { partition, invites }`（op 为 `poll_invites` / `pending_invites`，PoP 操作为 `poll_invites`，空上下文），执行同一分区准入、限流、持有证明与防重放校验后原子取走，禁止跨分区投递。
  - `DiscoverySource::Directory` 编码为 `directory`，目录只作候选来源。ConnectPeer 在 T0 不可达且无 T2 邀请、同分区在线时可自动申请 `Tier3ServerRelay`。两端均须绑定预期对端，沿用 RPK TLS、TrustGate、首次 SAS 和已信指纹校验。只在配置的协调服建中继，禁任意重定向。文件沿用四阶段 ACK，聊天执行下述 DEC-016 方案 A，断连复位。
- **`T2` 中继契约**（沿用 `P0-M5`/`P0-M8` 实测语义）：临时 Peer Relay 须两端均可 TCP 触达且其使用者显式授权开启；配额保护（限速/连接上限/TTL 自动过期，`PENDING_IDLE = 30 s`、清扫周期 `200 ms`、转发缓冲 `64 KiB`）；双角色一次性 HMAC 票据（`RelayTicket`）防重放、错角色与过期（`TicketMalformed`/`TicketInvalid`/`TicketRoleMismatch`/`TicketExpired`/`TicketReplayed`）；`RelayReady` 之后仅盲转发单层 E2E TLS 1.3 密文，零落盘、零明文注入。
- **`DEC-016` 方案 A，端点侧守卫**。本地路径与 `SessionOpen.path_tier` 只要一方为 `Tier2PeerRelay` 或 `Tier3ServerRelay` 即按中继处理。直连行为不变。
  1. 每条新连接的本端和对端意愿均初始化为 `ChatRelayPolicy::Forbid`。握手 `SessionOpen`、首个 `SessionAccept` 均发 `Forbid`，即使收到握手 `Allow` 也不视为用户授权。断连、连接替换、重连后不保留授权，不写历史、偏好或备份。
  2. 先按 §5 核对连接 `Hello` 的 `effective_caps`。未协商到 `CAPS_RELAY_CHAT` 时保持禁聊，开启请求在本端返回 `ChatRelayForbidden`，不发策略更新帧，不影响文件互传。仅在双方支持、连接已建立并通过信任校验时，中继连接可在有序控制流上双向复用 `SessionAccept { generation: conn_gen, chat_relay_policy: Forbid | Allow }` 同步会话内显式意愿。更新仅适用于当前对端、当前连接和同一代次，不重做握手、不改变路径或代次。拒绝旧代及跨连接授权，更新失败不得推定同意。
  3. `RelayChatGuard` 使用 `ChatRelayPolicy::effective(local, peer)`，仅双方均为 `Allow` 时放行。任一方关闭，本端立即收紧，对端收到撤销即收紧。未获双端授权时发送端拒开流并返回 `ChatRelayForbidden`，保留草稿且不自动重试。接收端拒绝并重置 `Kind=0x03` 流，逐帧丢弃 `ChatMsg` / `ChatAck`，计拒绝数，不新增交付字节。
  4. 保持既有限速、正文上限与 E2E 加密。中继节点只盲转密文，不判断类型、不接触明文、不记录正文或凭据。桌面开启后在标题栏与输入区常驻「经中继」徽章，随时可关。IPC 见 `04` §2。
- **`DEFAULT_DISCO_PORT = 35100`（`DEC-024` Wave 1 / `OPEN-03` 初值）**：桌面端启用 `disco_bind = 0.0.0.0:35100`（对齐 §13 `Hello` 金标准样例端口 `35100`，位于非特权区 `1024..=49151` 且避开门户 `8443`；支持 `GY_DISCO_PORT` 开发调试覆盖，GA 随 `P0-A` 校准锁定）。绑定失败时沿用临时端口 `0` 回退策略，并通过 `discovery_state_changed { listening, port_is_default }` 诚实上报。
- **`B1` 有界重扫与 `B2` 只输 IP 单播询问规则（`DEC-024` Wave 1）**：
  - `rescan_peers` 触发固定 `2` 脉冲、间隔 `DISCOVERY_PULSE_INTERVAL = 200 ms`、UI 冷却 `10 s`，全局受 `MAX_DISCOVERY_RESPONSES_PER_SECOND = 32 pkt/s` 与 `MAX_DISCO_TARGETS = 8` 约束；
  - `inquire_peer { address }` 仅接受私网/回环 IPv4/IPv6 字面量（`is_lan_or_loopback`），严禁公网 IP、主机名与 DNS 解析（非法入参同步返回既有 `ProtocolViolation`）；默认目标端口 `DEFAULT_DISCO_PORT = 35100`，单播既有 `Hello`（`is_reply = false`），单次 `≤ 2` 包（间隔 `200 ms`）、等待窗口 `DISCOVERY_RECV_TIMEOUT = 3 s`、UI 冷却 `5 s`；
  - 应答须通过 `peer_id == BLAKE3(pubkey)` 一致性校验后产出 `peer_discovered`（向后兼容可选字段 `source: "broadcast" | "inquiry" | "presence"`）；超时或失败产出 `inquiry_failed { address, reason }`（封闭 4 值 `"no_reply" | "invalid_address" | "rate_limited" | "discovery_unavailable"`，零新错误码）。
- **`B14` 已配对设备存在性询问（`DEC-024` Wave 2，零线协议变更）**：
  - 入口为无字段单元命令 `{"type":"refresh_presence"}`（禁止多余字段），仅探测 `trust_pins.json` 中 `state == Trusted && mismatch_locked == false` 且近 30 天（`2_592_000_000 ms`）内活跃（`last_seen_ms > 0`）的前 `20` 台未认证直连设备（跳过已有认证连接；按 `last_seen_ms DESC, peer_id ASC` 排序）。
  - 每台仅取 `peers_cache.last_addrs[0]` 发往 **UDP 发现端口 `disco_inquiry_port`**（默认 `35100`，严禁使用 `last_tcp_port`）；底层走批量单脉冲 `NetCommand::ProbePresence` / `DiscoCommand::PresenceRound`，每台 `1` 个既有 `Hello`（`is_reply = false`，无 `200 ms` 第二脉冲）、单轮 `≤ 20` 包、`3 s` 汇总窗口、共享 `≤ 32 pkt/s` 预算、single-flight 在途合并。
  - 应答通过 `peer_id == BLAKE3(pubkey)` 校验后复用 `peer_discovered`（`source = "presence"`），轮末重发 `known_peers_snapshot`；`presence` 应答未认证，绝不冒充 TLS 认证 `"online"`。节奏为启动 `1` 次 + 前台每 `60 s` `1` 次（失焦暂停）+ 手动 `5 s` 冷却；关闭 `presence_auto_refresh` 仅停止自动轮询。超时/限速/发现不可用静默跳过，不发 `CoreEvent::Error` 或 `inquiry_failed`。
- **`B9` 临时中继宿主会话级授权、配额与 `GYR1-` 整串邀请（`DEC-026` Wave 2）**：
  - 生产桌面默认 `relay_host_enabled = false`，`NodeCtx.relay_host_authorized: Arc<AtomicBool>` 仅在显式 `start_relay_host` 命令分支原子置位（失败回滚，不落 `app_preferences`、重启归 `false`）；`stop_relay_host` 经内部 oneshot 等待停稳后复位并由 `NodeActor` 单一发射点发出 `NetEvent::RelayHostChanged`。宿主持续运行至 `stop_relay_host`/停机，`RELAY_TICKET_TTL = 60 s` 仅代表单张票据寿命。
  - 配额/TTL 常量固化：`RELAY_TICKET_TTL = 60 s`、`RELAY_MAX_PAIRS = 8`（`16` 条腿）、`MAX_ISSUED_TICKETS = 8192`、`RELAY_PENDING_IDLE = 30 s`、`RELAY_SWEEP_PERIOD = 200 ms`、`RELAY_FORWARD_BUFFER_BYTES = 64 KiB`、`FORWARD_BYTES_PER_SECOND = 32 MiB/s`、邀请投递/前导/`RelayReady` 超时 `≤ 3 s`、`MsgType::RelayInvite = 0x0603`（载荷 `≤ 4096 B`）。
  - `GYR1-` 整串邀请（纯剪贴板/QR 承载，不新增 `MsgType`、不改 `0x0603` 线帧）：`"GYR1-" + base64url_nopad(UTF8(紧凑 JSON))`，扁平六字段 `{"relay_addr","session_id","ticket_id","role","expires_at_ms","mac_hex"}`（`deny_unknown_fields`、`session_id` 非全零 32-hex、`ticket_id` 32-hex、`expires_at_ms` 十进制字符串、`mac_hex` 64-hex）；前端 `shared/relay_invite.ts` 校验后直映射既有 `join_relay`；凭据严禁入日志、`CoreError.detail` 或 Toast。`DEC-016` 未双向授权时仍由端点拒聊并返回 `ChatRelayForbidden`。

## 13. 共享 JSON 契约夹具与金标准向量

- **目录**：`crates/gridyard-proto/tests/fixtures/`（由 `T-010` W3-Proto 落地；实现与 Oracle 共用，Rust 集成测试逐向量断言）。
- **通用结构**：每个文件为 `{ "schemaVersion": 1, "frozen": "FROZEN (v1.1, 2026-12-20)", "vectors": [ { "name": string, "input": object, "expect": object } ] }`；负向向量以 `expect.error` 给出 `02` 中的规范错误码字符串。
- **Wave 1 / Wave 2 增量夹具口径（`DEC-024`–`DEC-027`）**：既有 `crates/gridyard-proto/tests/fixtures/*.v1.json` 与 `crates/gridyard-core/tests/fixtures/core_dtos.{v1,v1_2_ext,v1_3_wave1}.json` 保持零修改；Wave 2 全部新增命令/事件与边界样本统一写入独立夹具 `crates/gridyard-core/tests/fixtures/core_dtos.v1_3_wave2.json`（`schema: "gridyard.core_dto.v1_3_wave2"`）并配独立集成单测校验（`CoreCommand::TAGS = 36`、`CoreEvent::TAGS = 44`）。

- **T-028**：新增 `core_dtos.v1_5_t028.json`，五份旧夹具及协议夹具保持原字节，见 04 §2.2。
- **T-027**：只新增 `crates/gridyard-core/tests/fixtures/core_dtos.v1_4_t027.json`（`schema: "gridyard.core_dto.v1_4_t027"`），覆盖 §10、§12 的增量命令、状态及反例。保留上述四份 Core 夹具及全部协议夹具字节，TAGS 见 `04` §2。

| 文件名 | 覆盖 | `input` / `expect` 要点 |
| :--- | :--- | :--- |
| `wire_frame_header.v1.json` | §2 帧头编解码 | `input`：`ver`/`type`/`flags`/`len`；`expect`：`hex`（10 B）或 `error` |
| `wire_stream_header.v1.json` | §3 流头编解码与校验 | `input`：`magic`/`ver`/`kind`/`session_id`/`generation` 及会话上下文；`expect`：`hex`（31 B）或 `error` |
| `hello_negotiation.v1.json` | §5 宽松解析与协商 | `input`：本地与对端 `Hello` JSON；`expect`：`minor`/`caps` 或 `error` |
| `data_chunk.v1.json` | §7 子头、压缩回退与解压防线 | `input`：`file_index`/`offset`/`uncompressed_len`/`flags`/`body`(hex)；`expect`：帧头与子头 `hex`、解压后明文长度与 `chunk_blake3`，或 `error`（含 `zstd` 膨胀炸弹） |
| `blake3_root.v1.json` | §6 `manifest_id` 与 §7 两级哈希 | `input`：`chunk_size` 与各块明文 hex；`expect`：各块 `chunk_blake3` 与 `blake3_root` |
| `session_state_machine.v1.json` | §9 转移表 | `input`：帧序列（名称 + 关键字段）；`expect`：逐帧状态序列或 `InvalidTransition` |
| `error_codes.v1.json` / `r3_diagnostic.v1.json` | 错误码目录与 R3 诊断 | 结构与断言见 `02` §6 |

- **金标准向量**（BLAKE3 由 `blake3 1.8.7` 实算得出；`zstd` 样例由 `zstd CLI v1.5.5 -1` 产出，仅用于解压互通断言）：

| 向量 | 输入 | 期望 |
| :--- | :--- | :--- |
| 帧头 `control.transfer_req.len42` | `Ver=0x0200 Type=0x0101 Flags=0x0000 Len=42` | `0200010100000000002a` |
| 帧头 `control.hello.len0` | `Type=0x0001 Flags=0x0000 Len=0` | `02000001000000000000` |
| 帧头 `control.chat_msg.len_1mib` | `Type=0x0501 Flags=0x0000 Len=1048576` | `02000501000000100000` |
| 帧头 `data.last_chunk.len56` | `Type=0x0201 Flags=0x0002 Len=56` | `02000201000200000038` |
| 帧头 `data.zstd_last.len77` | `Type=0x0201 Flags=0x0003 Len=77` | `0200020100030000004d` |
| 帧头负向 | `Len=1048577`（控制）→ `PayloadTooLarge`；`Flags=0x0004` → `ProtocolViolation`；`Ver=0x0300` → `UnsupportedVersion`；`Type=0xFFFF` → `InvalidMsgType`；`Type=0x0201 Len=47` → `ProtocolViolation`；`Type=0x0201 Len=4194353` → `PayloadTooLarge`；`Type=0x0101 Flags=0x0001` → `ProtocolViolation` | 对应 `error` |
| 流头 `control.conn_gen_1` | `Kind=0x01 sid=0 gen=1` | `47595332020001000000000000000000000000000000000000000000000001` |
| 流头 `filedata.sid_000102..0f.tg_2` | `Kind=0x02 sid=000102030405060708090a0b0c0d0e0f gen=2` | `47595332020002000102030405060708090a0b0c0d0e0f0000000000000002` |
| 流头 `chat.conn_gen_7` / `probe.conn_gen_7` | `Kind=0x03` / `Kind=0x04`，`sid=0 gen=7` | `47595332020003000000000000000000000000000000000000000000000007` / `47595332020004000000000000000000000000000000000000000000000007` |
| 流头负向 | 魔数 `47595333` → `BadFrameHeader`；`Kind=0x05` → `InvalidMsgType`；`Control` 流 `sid≠0` → `ProtocolViolation`；`FileData` 流 `sid=0` → `StaleGeneration`；协商值为 `0x0200` 时 `Ver=0x0201` → `UnsupportedVersion`；仅 30 B → `BadFrameHeader` | 对应 `error` |
| 哈希 `empty_file` | 零字节，零块 | `blake3_root = af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262` |
| 哈希 `gridyard_1chunk` | `"GridYard"`（8 B），`chunk_size=65536` | 块 `3c33193062386381a119dca5ba4a9cec6861c9aecadfe165efc27a5a9486170a`；根 `7f5d5606988c0cfa9854bb6c97c1fc09e6740eff78cc8eb0c8d9607aa78ae009` |
| 哈希 `zeros_then_gridyard_2chunk` | `65536×0x00 ‖ "GridYard"`，`chunk_size=65536` | 块 `3bdeaf8f8e98780b318106aafdc3ca257f73df123d97b69112b26044c91a7d56` 与 `3c33193062386381a119dca5ba4a9cec6861c9aecadfe165efc27a5a9486170a`；根 `d9e3c6b8f81b203acec6df0008b7f52e322b77a3546fabb146406e6b1cc6a92f` |
| 哈希 `three_chunks` | `65536×0x00 ‖ 65536×0x00 ‖ "01234"`，`chunk_size=65536` | 第三块 `61738610d7030aa376060653747979c62a629adefcc14f1713527414e71a3a69`；根 `9201b021134d2cffe2aa9685e63023c3fdeed28645e11a0cc6c944a27fb69d43` |
| `DataChunk` `gridyard_1chunk` | `file_index=0 offset=0 len=8`，`Flags=LAST_CHUNK` | 帧头 `02000201000200000038`；子头 `00000000` + `0000000000000000` + `00000008` + 块哈希；体 `4772696459617264` |
| `DataChunk` `gridyard_x64.zstd` | 512 B `"GridYard"×64`，`chunk_size=65536`，`Flags=0x0003` | 块 `6201c74e5a52c3a346a2c255e54e6af977df9705017669b29c681ee29bd47acb`；根 `c34e690e057c770fe46b9448819b20bb52716bf8b88ee69a1602e774671b46f2`；`body`（29 B）`28b52ffd6400017d00004047726964596172640100f5530b1720b87c99` |
| `manifest_id` 样例 | 清单核心 JSON（250 B）：`{"is_directory":false,"root_name":"GridYard","empty_dirs":[],"total_files":1,"total_bytes":"8","files":[{"index":0,"rel_path":"GridYard","size":"8","blake3_root":"3c33193062386381a119dca5ba4a9cec6861c9aecadfe165efc27a5a9486170a","chunk_size":65536}]}` | `manifest_id = 00f5f598d206368d02a2df44eb62a914c9f497646522479c26a90c9fdcce95b4` |
| `Hello` 样例 | `{"proto_ver":512,"peer_id":"9515049071ed913149a80d3bb7891fcd4c6c1e3d14ad878939a80f9b9a91e08c","pubkey":"0101010101010101010101010101010101010101010101010101010101010101","device_name":"LAB-PC-04","tcp_port":35100,"ipv6_addrs":[],"is_reply":false,"caps_bitmask":3}` | 本地 `proto_ver=0x0200, caps=3` → `minor=0`、`caps=3`；追加未知字段 `future_field` → 结果不变；`proto_ver=0x0300` → `UnsupportedVersion`；`peer_id` 非 64 位 hex → `ProtocolViolation`；`pubkey` 与 TLS RPK 不符 → `ProtocolViolation` |

- 上表 `Hello` 样例的 `peer_id` 即公钥 `32×0x01` 的 BLAKE3（`PeerId` 口径）。清单核心 JSON 由结构体 `ManifestCore { is_directory, root_name, empty_dirs, total_files, total_bytes, files }` 按此字段序经 serde 紧凑序列化得到（无空白、`u64` 为十进制字符串、`files` 元素字段序 `index, rel_path, size, blake3_root, chunk_size`）。

## 14. 阶段归属与解锁条件表

| 事项 | 阶段归属 | 解锁条件 |
| :--- | :--- | :--- |
| Tier 0–4 端口、回退端口范围与 Happy Eyeballs 超时默认数值锁定 | GA | `P0-A` 校园实网 `NET-01..06` 实测入库（`OPEN-03`） |
| `quinn` QUIC 协商条件、`Hello.quic_port`、`CAPS_QUIC` | `Phase 2` | `quinn` 离线缓存与许可审查 + `P0-A` UDP 可达性数据 |
| `Dcutr`（`0x0602`）载荷细则 | `Phase 2` | `T1` 立项且存在双方可达的获准辅助节点 |
| `Coord`（`0x0601`）的 WSS 443 校园部署与实网配额校准 | `Phase 1.5`（`T3`） | `P0-A` 证实跨 VLAN 仅 443 可达需求（`O4`）且 `OPEN-03` 闭环 |
| `Spake2Pake` 配对方法与 `CAPS_SPAKE2` | `Phase 2` | `spake2` 离线缓存与许可审查 |
| `RelayTicket` MAC 规范串、密钥分发与 `RelayInvite` 传递通道；`.part.meta` 内部编码格式（路径与 `replace_owned_state_file` 不变量已冻结于 `03`） | `T-011`（`gridyard-net` 实现细则，`M7`） | `T-010` 验收合并；线字段补遗须先登记 `DECISION-REGISTER` |
| `chat_relay_policy = Allow` 生效与常驻“经中继”徽章 | GA 前（T-027） | 方案 A 已批准，独立 Oracle 仍按 GA 门禁验收 |
| `mDNS` 发现（`mdns-sd`） | `Phase 2` | `mdns-sd` 离线缓存与许可审查 |

## 附录 A：`GY1-` 连接名片二进制布局、Crockford Base32 与跨平台物理网卡 IP 排序（`DEC-024` Wave 1）

### A.1 文本编码与解码

- 文本格式：`GY1-` + 大写 Crockford Base32（字母表 `0123456789ABCDEFGHJKMNPQRSTVWXYZ`，无 `=` 填充；含前缀共 `78..=230` 字符，落入 QR Alphanumeric 模式，可装入 QR Version 5–9 EC-M）。
- 解码规则：剥离 `GY1-` 前缀后忽略空白与 `-`、大小写不敏感、映射 `I`/`L` → `1` 与 `O` → `0`，拒绝非零尾填充比特。

### A.2 二进制布局（总长 `46..=141 B`，大端序）

| 序号 | 字段 | 长度 | 编码 / 约束 |
| :---: | :--- | :--- | :--- |
| 1 | `version` | `1 B` | `u8`，固定 `0x01` |
| 2 | `peer_id` | `32 B` | 原始 32 字节（非 ASCII hex） |
| 3 | `tcp_port` | `2 B` | `u16` BE，`1..=65535` |
| 4 | `addr_count` | `1 B` | `u8`，`1..=4` |
| 5 | `addrs[i]` | `addr_count × (5 \| 17) B` | `family 1 B`（`0x04` = IPv4 + `4 B`；`0x06` = IPv6 + `16 B`）；私网/链路本地/ULA，禁公网/回环/未指定，去重且按物理网卡优先级排序 |
| 6 | `name_len` | `1 B` | `u8`，`0..=32` |
| 7 | `device_name` | `name_len B` | 有效 UTF-8，禁控制字符 |
| 8 | `crc32` | `4 B` | `u32` BE，IEEE 802.3（`0xEDB88320`）覆盖字段 1–7；仅防手抄错，不具防篡改能力 |

### A.3 消费边界与预览口径

- `apps/web-ui/shared/connect_card.ts` 的 `decodeCard` 经 Zod 严格校验后映射为既有 `DtoTarget` 进入 `start_pairing`；
- 名片预览默认展示设备名（自称）、地址与默认折叠下拉栏（`展开核对完整设备指纹（64 位）`），点击展开完整 4×4 栅格（前 16 与后 16 高亮）零截断；严禁以截断串充当身份，严禁写“安全/已验证”；
- 若该 `peer_id` 已配对，仅更新展示用最近地址，不触碰 `trust_pins.json`。

### A.4 跨平台物理网卡 IP 四档排序（`host.rs`，零新依赖）

- **识别源**：
  - Linux：优先 `ip -o addr show up scope global`（回退 `hostname -I`）+ `ip route show default`（或 `/proc/net/route`）+ `/sys/class/net/<if>/device` 与虚拟前缀表；
  - Windows：按 `ipconfig` 适配器段落头与非空默认网关；
  - macOS：按 `ifconfig` 接口块（`en*` vs `lo*`/`utun*`/`awdl*`/`bridge*`/`vmnet*`/`vboxnet*` 等）+ `route -n get default`。
- **四档确定性排序**：
  1. `recommended`（默认路由物理网卡 RFC1918/ULA，置顶）；
  2. `secondary`（其余物理网卡 RFC1918/ULA）；
  3. `virtual` / `link_local`（Docker `172.17.0.0/16`/WSL/VMware/VirtualBox 与 `169.254.0.0/16`/`fe80::/10`，降权默认折叠）；
  4. **过滤禁入**：公网 IP 严禁进入；`100.64.0.0/10`（Tailscale/CGNAT）与 `198.18.0.0/15`（TUN 代理）排除于 `announced_addrs` 与名片之外；回环不作跨机分享/名片首选。
- `HostEnvDto.lan_candidates` 保留既有 `GY_LAN_ADDRS` 环境变量覆盖。
