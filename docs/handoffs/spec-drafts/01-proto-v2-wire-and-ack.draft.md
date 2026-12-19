# SPEC-01 预稿：协议 v2 线编码、状态机、续传与五级连通

> **状态：DRAFT — PENDING PHASE 0 EXIT GATE（未解锁 docs/specs/；仅作 Phase 0 出门后审核升格预稿）**

- **依据来源**：`docs/adr/ADR-001-architecture.md`（v1.2 §3–§5）、`docs/decisions/DECISION-REGISTER.md`（`DEC-004`/`005`/`016`）、`docs/handoffs/batch2-pre-readiness-brief.md`、`docs/handoffs/{T-003,T-004,T-005}-handoff.md`、`docs/phase0/workspace/prototypes/{m1-rpk-yamux,m3b-resume,m4-proto-v2-state-machine,m5-peer-relay-e2e,m8-five-tier-conn-engine}/src/`。
- **目标归属**：Phase 0 全部门禁签收且负责人批复后，升格为 `docs/specs/SPEC-01-protocol-v2.md`，驱动 `crates/gridyard-proto` 与 `crates/gridyard-net`。

---

## 1. 线协议帧编码与不可变流头

### 1.1 传输承载与复用基线
- **原生 P2P**：TLS 1.3 RFC 7250 Ed25519 RPK 双向认证（`rustls 0.23`），`PeerId = BLAKE3(Ed25519_PubKey_32B)`，未入 `trust_pins.json` 已信态前禁投业务帧。
- **多路复用**：TCP + `rustls` + `yamux` 为主力，UDP 畅通时并发竞争 `quinn`（QUIC），严控出口下挂 `WSS over 443`。
  - **精确边界（B5）**：`yamux` 仅消除应用层多流调度阻塞，**不消除 TCP 丢包传输层队头阻塞（HoL）**；传输层无 HoL 仅在 `quinn` QUIC 路径生效。
- **`P0-M1` 实测基线**（`docs/handoffs/2026-12-14-phase0-m3a-preflight-notrun-m1-receipt.md`）：2 条 1 GiB 模拟大流 `461.91 / 467.08 MiB/s`（达 `≥100 MiB/s`）；2 条 20 ms 小流 P95 RTT `11.01 / 11.08 ms`（`<50 ms`）；10 任务取消汇合 **`0.113455 ms`**（`≤500 ms`），强制 abort `0`、孤儿 `0`。

### 1.2 帧头与流头现状对照（含待冻结差异）

| 维度 | `ADR-001` v1.2 §5.1 骨架 | `m4` 原型（`proto.rs:9-12,172,278`） | `m8` 子集（`frame.rs:17-20,104`） | Phase 1 冻结项 |
| :--- | :--- | :--- | :--- | :--- |
| **帧魔数 / 版本** | 无魔数；`Version(2B: 0x0200)` | `WIRE_MAGIC = "GYP2"` + `PROTO_VERSION = 2(1B)` | `MAGIC = "GYM8"` + `PROTO_VERSION = 2(1B)` | **TBD**：统一魔数+版本宽度 |
| **帧头字节序与长度** | 大端 `10 B`：`Ver(2)\|Type(2)\|Flags(2)\|Len(4)` | 大端 `18 B`：`Magic(4)\|Ver(1)\|Type(1)\|Gen(8)\|Len(4)` | 大端 `18 B`：`Magic(4)\|Ver(1)\|Kind(1)\|Gen(8)\|Len(4)` | **TBD**：统一 `10 B` 流绑定或 `18 B` 显式代次 |
| **流头 `StreamHeader`** | `StreamKind(1B: 0x01 Control\|0x02 FileData\|0x03 Chat\|0x04 Probe)` + 仅 `FileData` 附 `session_id(16B)\|generation(u64)` | `14 B`：`STREAM_HEADER_MAGIC="GYS2"(4)\|Ver(1)\|Kind(1: 1..3)\|Gen(8)` | 无独立 `StreamHeader` | **TBD**：补齐 `session_id(16B)` 与 `Probe` |
| **标志位 / 压缩** | `Flags bit0=COMPRESSED_ZSTD`、`bit1=LAST_CHUNK` | 未编码 `Flags` | 未编码 `Flags` | **TBD**：合入 `Flags` 位域 |
| **载荷上限** | 控制帧 `≤1 MiB`；未压缩数据块 `≤4 MiB` | `MAX_FRAME_PAYLOAD = 4 MiB` | `MAX_FRAME_BYTES = 256 KiB`、`CHUNK_BYTES = 64 KiB` | 按控制 `1 MiB`/数据 `4 MiB` 冻结 |
| **载荷编码** | 未定二进制编码 | `serde_json` | `serde_json`（控制）/ 原始字节（数据） | **TBD**：JSON vs 定长二进制 |

- **有界缓冲与取消安全（C1 / `AGENTS.md` §2.3）**：读取必须先检查 `len <= MAX_FRAME_PAYLOAD` 再分配内存；`CancellationToken` 不使 `tokio::select!` 分支自动取消安全。取消触发时若未采用取消安全帧缓冲封装，必须立即关闭受影响流/连接并丢弃半帧状态（对齐 `m1` 策略 `connection_shutdown_discard_never_resume`），绝不在已失同步流上续读。

---

## 2. 不可变 `generation` 与防复活契约

- 每个会话绑定单调递增 `generation: u64`（`>0`）；`FileData` 数据流绑定于不可变 `StreamHeader`，控制帧显式携带 `generation`（`m4/src/proto.rs:321-457`）。
- **四条硬拒绝不变量**：
  1. `open_session(next)` 若 `next <= highest_generation` → 返回 `NonMonotonicGeneration` 并计入丢弃；
  2. `frame.generation < active_generation` 或 `== 0`，或 `> active_generation` 且非 `SessionOpen` → 丢弃并返回 `StaleGeneration`；
  3. 会话进入任一终态（`PeerSaved`、`Cancelled`、`Rejected`、`Failed`）后，一切迟到帧与新流头 → 返回 `TerminalSession`，绝不复活；
  4. `StreamHeader` 与 `WireFrame` 均校验 `version == PROTO_VERSION`，否则返回 `UnsupportedVersion`。
- **`P0-M4` 实测**（`T-003` §3.1，`t004-runs/m4/result.json`）：3 终态（代次 `1/2/3`）拒收非单调重开 **`9` 次**；注入旧代次与终态迟到帧 **`27/27` 丢弃**，`resurrectionCount=0`、`dataBytesAcceptedAfterTerminal=0`；回环 `yamux` 拒收旧代次与终态 `StreamHeader`。

---

## 3. 四阶段确认 ACK 状态机与 `EmptyDirOffer`

### 3.1 状态枚举与消息骨架
- **`m4` 状态集合**（`proto.rs:64-73`）：`Idle`、`Accepted`、`Receiving`、`Syncing`、`PeerSaved`（终）、`Cancelled`（终）、`Rejected`（终）、`Failed`（终）。
- **核心消息映射**（`ADR-001` §5.2 `0x0001..0x0603` 编号与 `m4` `MsgType 1..13` 需在冻结时二选一，标 **`TBD`**）：

| 四级确认阶段 | `ADR-001` §5.2 消息 | `m4` `MsgType` | 可否宣称“对端已保存” | 关键契约 |
| :--- | :--- | :--- | :---: | :--- |
| ① 请求受理 | `TransferReq(0x0101)` / `TransferRsp(0x0102)` | `SessionOpen(1)` / `SessionAccept(2)` / `FileOffer(3)` | 否 | 校验接收授权、路径穿越、平台保留名；空摘要豁免已取消 |
| ② 本地写缓冲与排空 | `DataChunk(0x0201)` | `FileChunk(4)` / `FileEnd(5)` | 否 | 携带未压缩偏移与 `chunk_blake3(32B)` |
| ③ 对端原子无覆盖发布 | `FileVerifyAck(0x0301)` | `FileEnd(5)` → `Syncing` | 单文件是；整单否 | 仅 `gridyard-fs-atomic` 发布且目录项可见后发出 |
| ④ 对端整单确认 | `TransferDone(0x0302)` / `TransferDoneAck(0x0303)` | `TransferDoneAck(7)` | **是（唯一终点）** | 仅 `(Syncing, TransferDoneAck) => PeerSaved`；绝不触发跨文件回滚 |
| 空目录 / 终止 / 聊天 | `empty_dirs[]` / `Cancel(0x0401)` / `ChatMsg(0x0501)` | `EmptyDirOffer(6)` / `Cancel(8)` / `Reject(9)` / `Error(10)` / `FileFailed(13)` / `ChatText(11)` / `ChatAck(12)` | 按终态 | `EmptyDirOffer` 经 `Syncing` → `PeerSaved`；中继禁聊天 |

- **`T-003` §8 #1 固化（`m4/src/proto.rs:469-481`）**：`(Receiving, TransferDoneAck)` 已被收紧拒收（`InvalidTransition`）；`EmptyDirOffer` 走 `Accepted → Syncing → PeerSaved`（`receivingDirectAckRejected=true`、`intermediateState="Syncing"`、`bytes=0`、`entryCount=1`、`childCount=0`）。
- **`P0-M4` 四阶段断流注入**：阶段 1–3 断流均 `finalFileExists=false`、`partFileExists=false`、`sender=Failed`；阶段 4（已发布但 `TransferDoneAck` 返回前断流）`receiverPublished=true`、`sender=Failed`（零假报完成）。

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Accepted: "SessionOpen (gen > highest)"
    Accepted --> Accepted: "SessionAccept / Direct Chat"
    Accepted --> Receiving: "FileOffer (file_size, blake3_hex)"
    Accepted --> Syncing: "EmptyDirOffer (zero chunks)"
    Receiving --> Receiving: "FileChunk / Direct Chat"
    Receiving --> Syncing: "FileEnd (all chunks + blake3_root ok)"
    Syncing --> PeerSaved: "TransferDoneAck (ok=true, after fs-atomic)"
    Accepted --> Cancelled: "Cancel"
    Receiving --> Cancelled: "Cancel (clean .part <= 500 ms)"
    Syncing --> Cancelled: "Cancel"
    Accepted --> Rejected: "Reject"
    Receiving --> Rejected: "Reject"
    Syncing --> Rejected: "Reject"
    Accepted --> Failed: "Error / FileFailed"
    Receiving --> Failed: "Error / FileFailed"
    Syncing --> Failed: "Error / FileFailed"
    PeerSaved --> [*]
    Cancelled --> [*]
    Rejected --> [*]
    Failed --> [*]
```

---

## 4. 多文件部分失败保留与 12 选 10 群发隔离

- **部分失败保留（严禁整批回滚）**：多文件传输中途某文件盘满、校验失败或取消时，已完成发布的先前文件保持 `saved`，仅在 **`≤500 ms`** 内删除当前失败文件的 `.part` 与 `.part.meta`。
  - **`P0-M4` 实测（`partial_failure_preserve`）**：10 文件第 6 个注错 → 前 5 个经 `fs-atomic` 完整保留（逐字节一致）；`file_06.bin` `.part` 清理耗时 **`0.423 ms`**（`≤500 ms`），`partExistsAfter=false`；终态精确记录 `5 saved / 1 failed / 4 incomplete`。
- **12 选 10 群发信息隔离**：各目标独立 `session_id`、独立接收授权、独立进度与终态；离线目标自动跳过不虚造历史；接收方报文与 UI 严禁携带群发总量或其他接收者标识。
  - **`P0-M4` 实测（`fanout_isolation_12_choose_10`）**：目标 #1 原始 TCP/yamux 线帧 `2605 B`（重组 stream 1 `2509 B`），独立审计 `leakedIds=[]`、`leakedAddrs=[]`、`leakedKeywords=[]`、`countTenInOfferMetadata=false`（诚实注：原始 JSON 中随机 `blake3_hex` 含字符子串 `"10"`，故 `countTenInRawOfferJsonIncludingDigest=true`）。

---

## 5. 原生 P2P 独立块压缩续传与源变更拒绝

- **核心语义（B2）**：
  - `offset` 一律为**未压缩原文件字节偏移**（`0..file_size`，块边界对齐 `offset % chunk_size == 0`）。
  - 独立块 `zstd` 压缩（`ADR-001` 建议 1–3 级且跳过已压缩媒体/归档；`m3b` 原型固定 `Compressor::new(1)`、每块 `CHUNK = 1_000_000 B`、`QUOTA = 10 GiB (10 << 30)`、`TTL = 86400 s (24h)`）。
  - `.part.meta` 绑定 `Manifest { file_index, file_size, mtime_ns, chunk_size, blake3_root, manifest_id }`（`m3b/src/main.rs:71-72`：`manifest_id = blake3("0:{file_size}:{mtime_ns}:{CHUNK}:{blake3_root}")`）；每块核对 `blake3(raw)`，发布前另算整文件 `blake3_root`。
  - **原生 vs Web 差异**：原生断网/强杀保留 `.part`+`.part.meta`（受 10 GiB / 24h TTL 与 LRU 约束）；显式 `Cancel` 或校验失败 `≤500 ms` 删除；Web 一期不支持续传，断连 `≤500 ms` 删 `.part`。

| 回归套件 | 用例 | 文件规模 / 速率 | `SIGKILL` / 断点偏移 | 判定原因 `reason` | 续传起始 `start` | 校验结果 |
| :--- | :--- | :--- | :--- | :--- | ---: | :--- |
| **`P0-M3b`** | `same` | `3,000,000,000 B`（全速） | `-9` @ `1,500,000,000 B` | `resume` | `1,500,000,000` | `byteEqual=true`（`1500` 块 / `compressed=163500`） |
| **`P0-M3b`** | `mtime` / `size` / `content` | `3 GB`（`size` 改 `3,000,000,001 B`） | `-9` @ `1.5 GB` | `manifest_mismatch` | `0` | 拒接旧 `.part`，`byteEqual=true` |
| **`P0-M3b`** | `same_mtime_content` | `3,000,000,000 B`（保 `mtime_ns` 改内容） | `-9` @ `1.5 GB` | `manifest_mismatch` | `0` | 凭 `blake3_root` 识别变更，`byteEqual=true` |
| **`P0-M3b`** | `ttl` | `3,000,000,000 B`（超时 `≥86400s`） | `-9` @ `1.5 GB` | `expired` | `0` | 清理重启，`byteEqual=true` |
| **`P0-M3b`** | `corrupted_meta` | `3,000,000,000 B`（元数据损坏） | `-9` @ `1.5 GB` | `corrupted_meta` | `0` | 安全清理重启，`byteEqual=true` |
| **`P0-M7`** | `same` | `52,428,800 B`（`16 Mbps`） | `-9` @ `26,000,000 B`（`15.895 Mbps`） | `resume` | `26,000,000` | `15.902 Mbps` / `13.296 s` / `byteEqual=true` |
| **`P0-M7`** | `same_mtime_content` | `52,428,800 B`（`16 Mbps`） | `-9` @ `26,000,000 B`（`15.938 Mbps`） | `manifest_mismatch` | `0` | `15.955 Mbps` / `26.289 s` / `byteEqual=true` |
| **`P0-M7`** | `corrupted_meta` | `52,428,800 B`（`16 Mbps`） | `-9` @ `26,000,000 B`（`15.935 Mbps`） | `corrupted_meta` | `0` | `15.955 Mbps` / `26.288 s` / `byteEqual=true` |

---

## 6. `Tier 0–4` 五级连通引擎与 `DEC-016`

- **留域底线（B6 / R3）**：零公网控制面、零 STUN、零公网中继、零公共 pkarr/DNS、零遥测。全局 IPv6 前缀白名单仅属准入政策，不构成物理留域证明；未证实者标 `留域未知`。

| 层级（`DEC-004`） | 协议路径 / 前提 | 探测 / 资源预算 | `P0-M8` / `P0-M5` 实测收据 | 聊天（`DEC-016`） |
| :--- | :--- | :--- | :--- | :---: |
| **`Tier 0`** | 双栈并发直连（Happy Eyeballs）：IPv6 + IPv4，TCP+TLS 1.3+`yamux` / 可选 `quinn` | `m8`：IPv6 黑洞 `250 ms` 预算 | `[::1]` 黑洞 `220.938 ms` → IPv4 `51.511 ms` 胜；双可达 IPv6 `0.288 ms` 胜 | **允许**（`22 B` ACK） |
| **`Tier 1`** | `DCUtR` 协同打洞 + 有界端口探测（须双方可达辅助节点） | `≤32 pkt/s`、`≤3 s`（`m8` 测 `300 ms`） | `301.582 ms` 收敛、`9` UDP 包（`29.843 pkt/s ≤ 32`）降级 Tier 2 | **允许**（直连后） |
| **`Tier 2`** | 临时 Peer Relay（须两端可达且已授权有线宿主）；单层 E2E TLS 密文、零落盘 | TTL/限速/连接上限；`m5`：`PENDING_IDLE=30s`、`SWEEP=200ms` | `m8` `262,144 B` `diskWrites=0`；`m5` `200 MiB` **`789.85 MiB/s`**、`deltaHwm=1.109 MiB`、`cancelDrain=2.829 ms` | **fail-closed 拒收** |
| **`Tier 3`** | 独立 `gridyard-server`（TCP 443 + 可选 WSS 443，分区目录 + 双角色票据） | 一次性 HMAC 票据防重放/错角色/过期 | `m8` `393,216 B` `blake3` 一致、零落盘 | **fail-closed 拒收** |
| **`Tier 4`** | 全部路径耗尽，R3 诚实诊断（事实/未知双分） | `m8` 总耗时 `<2000 ms` | `202.014 ms` 停止，`claimedRootCause=null` | **停用** |

- **双角色中继票据（`m5/src/relay.rs:31-36,358-410`）**：`RelayTicket { session_id, ticket_id, role, expires_at_ms, mac_hex }`，HMAC-SHA256 签名；输入限长 `MAX_LINE=4096 B`；中继缓冲 `RELAY_BUF=64 KiB`（`MAX_WIRE_SAMPLE=256 KiB` 仅测试）；`prune_expired` 周期 `200 ms` 驱逐过期 `used_tickets`/`pending`/`tamper_sessions`。`RelayReady` 后仅盲转发密文，翻转 1 bit 即被 TLS 1.3 AEAD 拦截（`appBytesCommitted=0`）。
- **`DEC-016` 强制约束**：中继态下发端、收端、`StreamKind::Chat` 流头三处均 fail-closed 拒收并返回显式错误（`m4`/`m5`/`m8`/`m10` 四重验证 `deliveredChatBytes=0`）。未来 Phase 2 若重评须同时满足“强路径标识 + 默认关闭开关 + 升级审批”。
- **零公网出口实测**：`m8` 静态 6 文件 `violationCount=0`，运行期 5 条内核套接字 `nonLoopbackCount=0`。

---

## 7. `TBD / 待冻结` 清单（解锁 `docs/specs/` 前收口）
1. 统一最终帧头格式（`ADR-001` `10 B` 无魔数 vs `m4` `18 B` `GYP2`）、载荷序列化（JSON vs 二进制）与 `MsgType` 编号表（`0x0001..0x0603` vs `1..13`）。
2. 统一 `DEC-016` 错误码命名：`ChatRelayForbidden`（`m4`/`m5`/`m8`）vs `ChatRelayDisallowed`（`03-screens-and-security-ux-spec.md` §8.2）。
3. 冻结默认 `chunk_size`（`1,000,000 B` vs `1 MiB` vs `4 MiB`）、`zstd` 跳过已压缩后缀/魔数白名单，以及 `P0-A` 校园实网摸底后的 `Tier 0–4` 端口与 Happy Eyeballs 超时权重。
4. 补齐 `quinn` QUIC 协商条件与 `gridyard-server` WSS 443 帧封装/分区目录配额细节。
