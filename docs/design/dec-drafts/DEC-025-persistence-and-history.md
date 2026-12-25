# DEC-025（提案）：常用设备持久化、历史回填与偏好读写（批次 B）

## 1. 提案元信息

- **编号**：`DEC-025`（批次 B：持久化与回填）
- **状态**：`Wave 1 已批准（2026-12-25）/ Wave 2 契约已核实落定（2026-12-25，随规格 v1.3 修订生效）`
- **所属波次**：**分波次实施**
  - **Wave 1**：`B3`（`peers_cache v2` 与常用设备查询/别名）、`B12` 基础部分（诚实在线三态 + 启动骨架）
  - **Wave 2**：`B4`（会话历史分页回填与最近会话列表）、`B11`（统一偏好读写命令）、`B12` 完整联动（历史加载态、降级提示与本地服务断开横幅）、**`B18`（已收文件索引查询与磁盘存在性校验）**
- **覆盖范围**：`B3`、`B4`、`B11`、`B12`、`B18`
- **影响范围**：`crates/gridyard-storage`（`schema.rs` / `prefs.rs` / 历史查询接口）、`crates/gridyard-core`（`dto.rs` / `runtime.rs`）、`apps/web-ui/shared/`（`schemas.ts` / `error_catalog.ts`）、桌面前端 `state.ts` reducer 及 `docs/specs/`
- **依据文档**：[GRIDYARD_NEXT_REFORM_DECISION.md](../GRIDYARD_NEXT_REFORM_DECISION.md) 模块 1 §1.1（F4/F12）、模块 3（`B3`/`B4`/`B11`/`B12`/`B18`）及 **附录 C（含 `C.4` 最终定型补充裁决）**；Wave 1（`B3` / `B12` 基础）细则已定点查码与查 `docs/specs/` 核实落定，Wave 2（`B4` / `B11` / `B18` 与 `B12` 完整联动）细则亦已逐条对照现行源码与 `docs/specs/` v1.2 核实落定（未落库的契约细节均在本文件显式定稿，并在 §5 列出 v1.3 规格修订章节）。

> **拟登记至 `DECISION-REGISTER.md` 摘要行（供批准后复制；复制到 `docs/decisions/DECISION-REGISTER.md` 时将权威细则文档路径补为 `../design/dec-drafts/DEC-025-persistence-and-history.md`）**
>
> | 编号 | 决策主题 | 锁定结论 | 核心依据 / 生效范围 | 权威细则文档 |
> | :--- | :--- | :--- | :--- | :--- |
> | **DEC-025** | **常用设备持久化、历史回填、偏好读写、已收文件索引与诚实在线态（批次 B）** | **Wave 1**：**B3** 将 `peers_cache` 无损迁移至 `v2`（`MIGRATIONS` + `VACUUM INTO` 快照，新增 `alias`/`last_addrs_json`/`last_tcp_port`，仅写已配对设备，严禁写未认证候选）并增 `list_known_peers` / `known_peers_snapshot`（上限 `500`）/ `set_peer_alias` / `peer_alias_updated`（零新错误码，`backup.rs` 可选增 `peer_aliases` 映射）；配 **B12 基础**（三值在线态 + 骨架屏）。**Wave 2**：**B4** 新增只读有界 `load_peer_timeline`（`limit ≤ 100`）/ `peer_timeline_page`、`list_recent_conversations`（`limit ≤ 50`）/ `recent_conversations_snapshot` 与 `mark_conversation_read`（内存 `last_viewed_ms` 水位，不改 `delivery_state`、不发对端已读）；**B11** 新增 `get_preferences` / `preferences_snapshot` / `set_preference` / `preference_updated`（封闭键集为现行 13 键 + DEC-024 第 14 键 `presence_auto_refresh` 共 **14 键**，非法键/值显式拒绝返 `ProtocolViolation`，明文 HTTP 兼容档永不落库）；**B18** 新增只读有界 `list_received_files`（`limit ≤ 100`）/ `received_files_page`（覆盖 P2P 接收与手机网页上传已完整保存文件，只取 `direction IN ('recv','web_recv') AND item_state='saved' AND terminal_state='PeerSaved'`，虚拟分类 + 接收目录边界内只读磁盘存在性诚实校验，定位复用 B16）与 `remove_received_records` / `clear_missing_received_records` → `received_records_removed`（仅硬删 `transfer_items` 条目行、不删父会话、**磁盘文件零删除**）；配 **B12 完整**。严守 `DEC-008` SQLite 与 `trust_pins.json` 物理隔离 | 消除“重启即失忆”、无查询命令断点与“文件管理”顶层视图缺口（F4/F12/C.4） | [DEC-025-persistence-and-history.md](DEC-025-persistence-and-history.md) |

---

## 2. 决策背景与用户痛点

依据 `GRIDYARD_NEXT_REFORM_DECISION.md` 模块 1 §1.1 静态读码发现：

1. **核心层零查询命令（F4）**：`crates/gridyard-core/src/dto.rs:256-280` 的 23 个 `CoreCommand` 中没有任何查询类命令；`peers_cache` 表（`crates/gridyard-storage/src/schema.rs:74-79`）存在但核心生产路径从不读写；`chat_messages` / `transfer_sessions` 只写不回读给前端，导致用户每次重启左栏空空荡荡、给同伴起的备注丢失、主题/接收目录/设备名无法持久化读写。
2. **启动无历史回填（F12）**：`crates/gridyard-core/src/runtime.rs:241-246` 启动时仅发送 `Started { history_available }`，前端既无法回看昨天 3GB 资料是否保存成功，也在冷启时闪现空界面，且无“在线 / 最近可见 / 未知”的诚实观测状态。

---

## 3. 明确决策内容

### Wave 1：常用设备持久化与基础在线/骨架态

#### ① B3：`peers_cache` 迁移 `v2` 与常用设备命令

- **表结构无损迁移（已核实 `crates/gridyard-storage/src/schema.rs:74-79, 124-128, 246-335` 与 `docs/specs/03` §3.2–3.3）**：
  - 既有 `v1` 四列：`peer_id TEXT PRIMARY KEY`、`display_name TEXT NOT NULL`（≤ 64 B）、`last_seen_ms INTEGER NOT NULL`、`last_tier TEXT CHECK (last_tier IN ('Tier0Direct','Tier1HolePunch','Tier2PeerRelay','Tier3ServerRelay','Tier4Unreachable'))`。
  - 既有迁移机制：常量表 `MIGRATIONS: &[(u32, &str)]`（现 `&[(1, V1_DDL)]`，`LATEST_SCHEMA_VERSION = 1`），双校验 `PRAGMA user_version == MAX(schema_migrations.version) == LATEST_SCHEMA_VERSION`；`v1 → v2` 前向升级前自动 `VACUUM INTO` 生成 `gridyard.db.migrate-snapshot.v1.<ts_ms>`，单事务执行 `V2_DDL` + 写 `schema_migrations(2, ts_ms)` + 置 `PRAGMA user_version = 2`（失败 fail-closed 报 `HistoryStoreCorrupt`，高版本降级只读）。
  - `V2_DDL` 无损新增三列：
    - `alias TEXT CHECK (alias IS NULL OR length(CAST(alias AS BLOB)) <= 64)`（用户备注，对齐 `prefs.rs:336-343` `DeviceName` 校验：`trim()` 后 UTF-8 `≤ 64 B`、`MAX_PEER_ALIAS_BYTES = 64`，禁 `char::is_control` 与 `\0`；传 `None` 或裁剪后空串 `""` 表示**清除备注**，SQLite 存 `NULL`，前端回退显示 `display_name`）；
    - `last_addrs_json TEXT NOT NULL DEFAULT '[]'`（`≤ 4` 个私网/链路本地/ULA IP 字面量，结合 `DEC-024` 物理网卡 IP 优先级排序与近期成功连接地址维护）；
    - `last_tcp_port INTEGER CHECK (last_tcp_port IS NULL OR (last_tcp_port BETWEEN 1 AND 65535))`（最近监听 TCP 端口）。
- **严格写入门禁**：核心仅在 `PairingCompleted`、`TrustChanged`、`PeerConnectionChanged` 及**已配对设备**的 `PeerDiscovered` 事件时，经存储 FIFO 单写 Actor 执行 `upsert`；**严禁将未认证发现候选写入 `peers_cache`**。
- **增量命令 / 事件（`dto.rs:85, 315` `snake_case` 标签，命令侧 `deny_unknown_fields`，`u64` 十进制字符串）**：
  - `CoreCommand::ListKnownPeers` → `{"type":"list_known_peers"}`；后端硬上限 **`MAX_KNOWN_PEERS_SNAPSHOT = 500`**，按 `last_seen_ms DESC, peer_id ASC`（对齐 `history.rs:872`）；返回 `CoreEvent::KnownPeersSnapshot { peers: Vec<DtoKnownPeer>, truncated: bool }`（`DtoKnownPeer` 含 `peer_id`、`display_name`、`alias: Option<String>`、`visual_state`［**唯一取自 `trust_pins.json`**，取值 `"Trusted"` | `"Revoked"` | `"MismatchLocked"`］、`last_addrs: Vec<String>`［≤ 4］、`last_tcp_port: Option<u16>`、`last_seen_ms: Option<String>`［`u64` 十进制字符串］、`last_tier: Option<String>`、`presence: String`［`"online"` | `"recently_seen"` | `"unknown"`］）。`history_available == false` 时仍以 `trust_pins.json` 为主键集返回已配对/吊销/锁定列表（缓存字段置空、`presence: "unknown"`），严守 `DEC-008` 隔离。
  - `CoreCommand::SetPeerAlias { peer_id: String, alias: Option<String> }` → `{"type":"set_peer_alias","peer_id":"...","alias":"..."}`；入参非法同步返 `ProtocolViolation`；对端不在 `trust_pins.json` 返 `CoreEvent::Error { code: "TrustRequired", ... }`（绝不为未配对设备建行）；历史库不可用返 `HistoryStoreCorrupt`；FIFO Actor 落库成功回执 `CoreEvent::PeerAliasUpdated { peer_id: String, alias: Option<String> }`。
- **备份口径（已核实 `docs/specs/03` §6 与 `crates/gridyard-storage/src/backup.rs:4-8, 121-137`）**：`peers_cache` 现处于 `03` §6 强制黑名单，且 `BackupDocument`（`schema_version = 1`, `deny_unknown_fields`）无备注字段。拟修订方案：保留 `peers_cache` 瞬时展示列（`display_name`/`last_seen_ms`/`last_tier`/`last_addrs_json`/`last_tcp_port`）与全部密钥继续黑名单；在 `03` §6 白名单与 `BackupDocument` 中向后兼容新增可选字段 `peer_aliases: BTreeMap<PeerIdHex64, String>`（`#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]`，`schema_version` 维持 `1`；导入校验每键 64-hex、值 `≤ 64 B` 无控制字符、拒敏感键名，绝不触碰 `trust_pins.json`）。

#### ② B12（Wave 1 基础部分）：诚实在线三态与冷启骨架

- 依赖 `B3`（已配对设备）与 `DEC-024`（`B13`/`B14` 在线询问与建链事件），设备在线态收敛为诚实三值：
  - **在线**：近 `60 s` 内收到有效应答或存在已建立连接；
  - **最近可见**：展示上次观测时间戳；
  - **未知**：无有效近期观测。
- 启动拉取 `known_peers_snapshot` 完成前渲染骨架屏与“正在载入”提示，避免冷启闪空。

### Wave 2：历史回填、统一偏好读写与降级联动

#### ③ B4：会话历史分页回填与最近会话列表（已核实 `history.rs`、`model.rs`、`schema.rs` 与 `03` §3.2/§3.3）

- **复用既有存储能力（不新建平行表、不升 schema 版本）**：当前库已为 `LATEST_SCHEMA_VERSION = 2`（`MIGRATIONS = &[(1, V1_DDL), (2, V2_DDL)]`，`crates/gridyard-storage/src/schema.rs:131-134`），B4 全部读取既有 `v1` 三表与索引：
  - **`transfer_sessions`**（`schema.rs:80-93`；`03` §3.2 `docs/specs/03-storage-sqlite-and-backup.md:70-83`）：`session_id TEXT PRIMARY KEY`（32 位小写 hex）、`peer_id TEXT`（`web_recv` 为 `NULL`，CHECK `(direction = 'web_recv') = (peer_id IS NULL)`）、`direction TEXT CHECK IN ('send','recv','web_recv')`、`generation INTEGER CHECK (>0)`、`transport_tier TEXT CHECK IN ('Tier0Direct','Tier1HolePunch','Tier2PeerRelay','Tier3ServerRelay','WebPortal')`、`terminal_state TEXT CHECK IN ('PeerSaved','Cancelled','Rejected','Failed')`、`total_files`/`saved_files`/`failed_files INTEGER CHECK (>=0)`、`created_at_ms INTEGER NOT NULL`、`finished_at_ms INTEGER`；联合索引 `idx_sessions_peer_time ON transfer_sessions(peer_id, created_at_ms)`（`schema.rs:120`）。
  - **`transfer_items`**（`schema.rs:94-105`；`03` §3.2 `:84-95`）：`id INTEGER PRIMARY KEY AUTOINCREMENT`、`session_id TEXT NOT NULL REFERENCES transfer_sessions(session_id) ON DELETE RESTRICT`、`file_index INTEGER CHECK (>=0)`、`rel_path TEXT NOT NULL`（仅安全相对路径，见 `model.rs:385` 与 `util.rs:204-211`）、`final_name TEXT`（避让后最终名单文件名，`model.rs:388-392`）、`size_bytes INTEGER CHECK (>=0)`、`blake3_root TEXT`（Web 项可空）、`item_state TEXT CHECK IN ('saved','failed','incomplete')`、`error_code TEXT`、`UNIQUE(session_id, file_index)`（自动索引覆盖前缀查询，`03` §3.2 `:113`）。
  - **`chat_messages`**（`schema.rs:106-114`；`03` §3.2 `:96-104`）：`msg_id TEXT PRIMARY KEY`（小写带连字符 UUID）、`peer_id TEXT NOT NULL`、`direction TEXT CHECK IN ('send','recv')`、`path_tier TEXT CHECK IN ('Tier0Direct','Tier1HolePunch','Tier2PeerRelay','Tier3ServerRelay')`、`delivery_state TEXT CHECK IN ('sent','delivered')`（**绝无 `read`**，`model.rs:119-124`）、`body TEXT NOT NULL`、`utc_ms INTEGER NOT NULL`；联合索引 `idx_chat_peer_time ON chat_messages(peer_id, utc_ms)`（`schema.rs:119`）。
- **既有存储函数签名与游标排序（`HistoryHandle` 方法，读查询同样串行经 FIFO Actor，不另开读连接）**：
  - `pub async fn list_sessions(&self, filter: SessionFilter) -> Result<Vec<TransferSession>, StorageError>`（`history.rs:511-518`）；`SessionFilter { pub peer_id: Option<String>, pub before_created_ms: Option<u64>, pub before_session_id: Option<String>, pub limit: u32 }`（`model.rs:561-571`，`Default` 为全 `None` + `limit = DEFAULT_LIST_LIMIT = 100`，`model.rs:35-37, 573-581`）。SQL 为 `WHERE (?1 IS NULL OR peer_id = ?1) AND (?2 IS NULL OR created_at_ms < ?2 OR (?3 IS NOT NULL AND created_at_ms = ?2 AND session_id < ?3)) ORDER BY created_at_ms DESC, session_id DESC LIMIT ?4`（`history.rs:999-1022`）。`filter.validate()`（`model.rs:583-599`）要求 `1 ≤ limit ≤ MAX_LIST_LIMIT (10_000)`（`model.rs:35`）、`peer_id` 为 64 位小写 hex，`before_session_id` 仅在 `before_created_ms` 存在时可带且须 32 位小写 hex，越界 `wide()` 转 `i64` 失败返 `invalid_argument`。
  - `pub async fn list_chat_messages(&self, filter: ChatFilter) -> Result<Vec<ChatMessage>, StorageError>`（`history.rs:541-548`）；`ChatFilter { pub peer_id: Option<String>, pub before_utc_ms: Option<u64>, pub before_msg_id: Option<String>, pub limit: u32 }`（`model.rs:606-617`）。SQL 为 `WHERE (?1 IS NULL OR peer_id = ?1) AND (?2 IS NULL OR utc_ms < ?2 OR (?3 IS NOT NULL AND utc_ms = ?2 AND msg_id < ?3)) ORDER BY utc_ms DESC, msg_id DESC LIMIT ?4`（`history.rs:1052-1075`）；校验规则同构（`before_msg_id` 须小写 UUID，`model.rs:628-645`）。
  - `pub async fn list_transfer_items(&self, session_id: String) -> Result<Vec<TransferItem>, StorageError>`（`history.rs:531-538`），SQL `WHERE session_id = ?1 ORDER BY file_index ASC`（`history.rs:1038-1050`）。模型 `TransferSession`/`TransferItem`/`ChatMessage` 均 `#[serde(deny_unknown_fields)]` 且字段上的 `u64` 已用 `decimal_u64_string` 序列化（`model.rs:237-269, 361-382, 444-471`）。
  - **B4 多类型合并游标**：`list_sessions` 与 `list_chat_messages` 各自只接受单表复合游标（`created_at_ms + session_id` / `utc_ms + msg_id`）。为不修改既有存储函数语义，在 `HistoryHandle` **增量**新增只读方法 `list_peer_timeline(peer_id: String, before_ms: Option<u64>, before_kind: Option<String>, before_id: Option<String>, limit: u32)`（存储层内部 `limit ≤ 101` 用于探 `has_more`；两路各取 `LIMIT limit + 1` 后在 Actor 内按 `(ts DESC, kind_rank DESC, stable_id DESC)` 归并截断至 `limit`，其中 `ts` 分别为 `created_at_ms`/`utc_ms`，同毫秒时 `kind_rank`（`transfer = 1` > `chat = 0`）与 `session_id`/`msg_id` 构成严格全序 tie-break；游标三元组 `(before_ms, before_kind, before_id)` 同有同无）。`load_peer_timeline` 对外入参保持 `{ peer_id, before_ms?, before_kind?, before_id?, limit }`：`before_ms` 为十进制字符串 `u64`（`#[serde(with = "gridyard_proto::json_scalar::u64_decimal_opt")]`，`dto.rs:52`），`before_kind` 封闭取值 `"transfer" | "chat"`，`before_id` 为 `session_id`（32-hex）或 `msg_id`（UUID）；缺省从最新开始，`has_more = 拉取候选数 > limit`。
- **增量只读命令 / 事件**（`CoreCommand` `#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]`，`CoreEvent` `tag = "type"` `snake_case`，`dto.rs:122, 377`；`TAGS` 数组 `dto.rs:309, 740` 同步登记；四份 Wave 2 草案合批后最终计数与增量豁免白名单见审批包 §3.1：`CoreCommand::TAGS=36`、`CoreEvent::TAGS=44`，`V1_2_INCREMENTAL` 位于 `dto.rs:1144-1151`、`V1_2_EVENT_INCREMENTAL` 位于 `:1152-1160`）：
  - `CoreCommand::LoadPeerTimeline { peer_id: String, before_ms: Option<u64>, before_kind: Option<String>, before_id: Option<String>, limit: u32 }` → `{"type":"load_peer_timeline","peer_id":"<64hex>","before_ms":"...","before_kind":"chat","before_id":"...","limit":50}` → `CoreEvent::PeerTimelinePage { peer_id: String, items: Vec<DtoTimelineItem>, has_more: bool, next_before_ms: Option<String>, next_before_kind: Option<String>, next_before_id: Option<String> }`（事件标签 `"peer_timeline_page"`；返回项按 `ts` 倒序，前端时间线正序渲染自行反转；`has_more == true` 时三个 `next_before_*` 回传本页末项游标供续翻）。
    - 强制硬上限 **`1 ≤ limit ≤ 100`**（`MAX_PEER_TIMELINE_LIMIT = 100`；`limit == 0` 或 `> 100` 在 `CoreCommand::validate`（`dto.rs:829`）与存储层双重拒绝）；`peer_id` 须 64 位小写 hex；游标字段成组校验，违者同步返 `ProtocolViolation`。
    - `DtoTimelineItem` 为 `#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]` 封闭枚举：
      - `Chat { msg_id: String, direction: String /* "send" | "recv" */, body: String, delivery_state: String /* "sent" | "delivered" */, path_tier: String, timestamp_ms: u64 }`（`timestamp_ms` 用 `u64_decimal` 序列化为十进制字符串）；
      - `Transfer { session_id: String, direction: String /* "send" | "recv" | "web_recv" */, terminal_state: String /* 4 硬终态 */, transport_tier: String, total_files: u64, saved_files: u64, failed_files: u64, created_at_ms: u64, finished_at_ms: Option<u64>, items: Vec<DtoTimelineFileItem> }`（所有 `u64` 含 `finished_at_ms` 均用 `u64_decimal` / `u64_decimal_opt` 十进制字符串；`items` 为该会话 `list_transfer_items` 子集，`DtoTimelineFileItem` 仅含 `file_index: u32`、`rel_path: String`、`final_name: Option<String>`、`size_bytes: u64`（十进制字符串）、`item_state: String`）。
  - `CoreCommand::ListRecentConversations { limit: u32 }` → `{"type":"list_recent_conversations","limit":50}` → **`CoreEvent::RecentConversationsSnapshot { conversations: Vec<DtoRecentConversation>, truncated: bool }`**（事件标签 **`"recent_conversations_snapshot"`**；强制硬上限 **`1 ≤ limit ≤ 50`**，`MAX_RECENT_CONVERSATIONS_LIMIT = 50`）。
    - **会话聚合口径**：仅统计有持久化互动的 `peer_id`（`peer_id IS NOT NULL` 的 `transfer_sessions` ∪ `chat_messages`）；排除 `web_recv`（`peer_id IS NULL`）。后端用有界 SQL（或按上限窗口分别调用 `list_sessions`/`list_chat_messages` 后在 Actor 内聚合）按每对端取 `MAX(created_at_ms)` / `MAX(utc_ms)` 与未读统计，按 **`last_activity_ms DESC, peer_id ASC`** 排序取前 `limit` 条；总数超 `limit` 时 `truncated = true`。`DtoRecentConversation` 字段：`peer_id: String`、`last_activity_ms: String`（`u64` 十进制字符串）、`last_kind: String`（`"chat" | "transfer"`）、`last_preview: String`（聊天末条 `body` 截断前 80 字符，或传输摘要如 `"文件接收 · PeerSaved"`，不含路径）、`unread_count: String`（`u64` 十进制字符串，避免 JS `2^53` 精度问题，前端转安全整数渲染角标）。
    - **未读计算口径（诚实落定，不伪造已读回执）**：既有 `chat_messages.delivery_state` 只有 `'sent' | 'delivered'`、DDL 无 `read`（`schema.rs:111`，`model.rs:118-124`），且不存在 `last_read_ms` 持久化表。因此 B4 不引入“对端已读”语义，未读严格定义为**本端未查看的入站聊天消息数**：口径 = `COUNT(*) FROM chat_messages WHERE peer_id = ?1 AND direction = 'recv' AND utc_ms > ?2`（`?2` 为本端该会话最近查看水位 `last_viewed_ms`）。`last_viewed_ms` 属易失视图状态，不新建 SQLite 表、不写入 `app_preferences` 14 键之外键：由 `CoreRuntime` 内存维护（重启初始化为 `0`，即重启后按全量未读入站消息计数，与前端 `state.ts` 仅在当前正在查看该对端会话时清零的既有逻辑 `apps/web-ui/desktop/state.ts:1222-1230` 对齐），前端在打开/查看某对端会话时提交 `CoreCommand::MarkConversationRead { peer_id: String }`（标签 `"mark_conversation_read"`，无回执事件，由下一次 `recent_conversations_snapshot` 或实时事件驱动刷新），将内存 `last_viewed_ms` 置为当前 `now_ms()`。本未读口径绝不向对端发送任何已读信号，也不修改 `delivery_state`。
- **脱敏与降级**：返回项仅允许 `rel_path` / `final_name`（存储层已拒绝 `..`、分隔符注入与 NUL，`model.rs:385-392`、`util.rs:204-220`）及聊天正文，**严禁暴露本机绝对路径、密钥、PIN 或会话令牌**（`dto.rs:10-11`）。当 `Started.history_available == false`（`dto.rs:385`；`runtime.rs:316-325` 取自 `open_report.history.is_available()`）或 `history.is_available() == false` 时：查询命令不报错崩壳，回对应空页（`items`/`conversations` 为空、`has_more`/`truncated` 为 `false`）并随附既有 `CoreEvent::Error { code: "HistoryStoreCorrupt", detail: "history unavailable", session_id: None }`（前端按 `code + detail` 去重只弹一次横幅），前端降级为“历史暂不可用”，**绝不阻塞实时收发**（`runtime.rs:1817-1910` 已验证历史写入失败不影响终态）。

#### ④ B11：统一偏好读写命令（已核实 `prefs.rs`、`history.rs`、`dispatch.rs` 与 `03` §3.4 / `04` §1.5）

- **键集核实（现行 13 键，Wave 2 合批后 14 键）**：`crates/gridyard-storage/src/prefs.rs` 现行代码已经包含第 13 键 `listen_port`——`pub enum PreferenceKey` 共 13 个变体（`prefs.rs:91-121`），`KEY_NAMES: [&str; 13]`（`prefs.rs:123-137`），`PreferenceKey::ALL: [Self; 13]`（`prefs.rs:141-155`），并有单测 `closed_set_has_13_keys_with_exact_names` 断言（`prefs.rs:394-420`）；`03` §3.4（`docs/specs/03-storage-sqlite-and-backup.md:134-148`）亦已冻结全部 13 键。**Wave 2 合批锁定**：B11 封闭键集 = 现行 13 键 + `DEC-024` B14 新增第 14 键 `presence_auto_refresh`，共 **14 键**；`prefs.rs` 的 `KEY_NAMES`/`PreferenceKey::ALL` 与单测名/断言、`03` §3.4 表同步扩为 14 键（无 DDL 变更、`LATEST_SCHEMA_VERSION=2` 不变、导出白名单仍 6 键）。
- **14 键值域、JSON 类型、默认值与备份导出（逐键核实 `prefs.rs:91-206, 261-365` 与 `03` §3.4）**：

  | 键名（`key` 字符串） | `value` JSON 类型与合法值域 | 默认值（未设置回显） | 备份导出（`is_exported`） |
  | :--- | :--- | :--- | :---: |
  | `receive_dir` | string：绝对路径，`1..=4096` B（`MAX_RECEIVE_DIR_BYTES = 4096`），禁 `\0`（`prefs.rs:32-33, 335-342`），另须过 Core 安全目录校验 | 无（`default_value() = None`），未设置时快照中该键值为 `null` | 否 |
  | `resume_quota_bytes` | **string**：`u64` 十进制字符串（禁负号/`0x`/前导零，`"0"` 本身除外，见 `util.rs:222-232` 与 `prefs.rs:284-288`），禁传 JSON 数字 | `"10737418240"`（10 GiB，`DEFAULT_RESUME_QUOTA_BYTES`） | 是 |
  | `resume_ttl_hours` | JSON 整数 `u32`（拒绝字符串与浮点），`1..=8760`（`MAX_RESUME_TTL_HOURS = 8760`） | `24` | 是 |
  | `compat_publish_mode` | boolean | `false` | 否 |
  | `material_mode` | string 封闭枚举：`"auto"` \| `"glass"` \| `"solid"`（`MaterialMode`，Linux 强制 `solid` 由上层 UI 处理） | `"auto"` | 是 |
  | `appearance` | string 封闭枚举：`"system"` \| `"light"` \| `"dark"`（`Appearance`） | `"system"` | 是 |
  | `motion` | string 封闭枚举：`"auto"` \| `"reduced"`（`Motion`） | `"auto"` | 是 |
  | `unknown_retention_path_policy` | string 封闭枚举：`"block"` \| `"ask"` \| `"allow"`（`RetentionPathPolicy`） | `"block"` | 否 |
  | `notification_privacy` | string 封闭枚举：`"hide_content"` \| `"show_sender_and_count"`（`NotificationPrivacy`） | `"hide_content"` | 是 |
  | `device_name` | string：非空、`≤ 64` B（`MAX_DEVICE_NAME_BYTES = 64`）、无任何 `char::is_control` 控制字符（`prefs.rs:348-355`） | 常量默认 `None`（上层未设置时取主机名回显） | 否 |
  | `web_portal_enabled` | boolean | `false` | 否 |
  | `web_portal_port` | JSON 整数 `u16`（拒绝字符串），`1024..=65535`（`MIN_WEB_PORTAL_PORT = 1024`） | `8443` | 否 |
  | `listen_port` | JSON 整数 `u16`（拒绝字符串），`1024..=65535`（`MIN_LISTEN_PORT = 1024`） | 无（`None`）；首启由 OS 分配后自动写回落库（`runtime.rs:253-265`） | 否 |
  | `presence_auto_refresh`（B14 新增第 14 键） | boolean（严格 `bool` 反序列化，拒 `"true"`/`1`） | `true`（默认开启） | 否 |

  严格类型由 `PreferenceValue::parse(key, &json)`（`prefs.rs:279-330`）+ `PreferenceValue::validate()`（`prefs.rs:333-365`）执行：**字符串与数字绝不互换**（如 `"24"` 不能给 `resume_ttl_hours`、`8443` 数字不能给 `resume_quota_bytes`），枚举大小写敏感。序列化回显直接用 `PreferenceValue::to_json()`（`prefs.rs:263-276`）：`resume_quota_bytes` 回 `Value::String`，`resume_ttl_hours` 与两个端口回 JSON 数字，布尔回 `Value::Bool`，其余回字符串。
- **增量命令 / 事件与读写契约**（`CoreCommand` `deny_unknown_fields`、`u64` 十进制字符串规则同 `dto.rs:6-9`）：
  - `CoreCommand::GetPreferences` → `{"type":"get_preferences"}` → `CoreEvent::PreferencesSnapshot { values: BTreeMap<String, serde_json::Value> }`（标签 `"preferences_snapshot"`）：固定包含全部 **14 个键**，每键值均为 `PreferenceValue::to_json()` 的结果；未设置且有默认值的键回默认值，未设置且无默认值的键（`receive_dir`；`device_name` 若上层已解析主机名则回解析后的主机名字符串，否则 `null`；`listen_port` 首启写回前）回 `null`。后端读取走既有 `pub async fn get_preference(&self, key: PreferenceKey) -> Result<Option<PreferenceValue>, StorageError>`（`history.rs:494-500`，内部按 `PreferenceValue::parse` 严格反序列化库中 `value_json`）。
  - `CoreCommand::SetPreference { key: String, value: serde_json::Value }` → `{"type":"set_preference","key":"motion","value":"reduced"}` → 落库成功后回 **`CoreEvent::PreferenceUpdated { key: String, value: serde_json::Value }`**（标签 `"preference_updated"`，回显规范化后的 `PreferenceValue::to_json()`；与 Wave 1 `peer_alias_updated` 同构）。落库走既有 `pub async fn set_preference(&self, value: PreferenceValue) -> Result<(), StorageError>`（`history.rs:486-491`，内部 `INSERT ... ON CONFLICT(key) DO UPDATE` 单事务提交后才回执，`history.rs:967-980`）。
- **校验与例外（显式拒绝，绝不静默回退默认值掩盖非法输入）**：
  - **非法键**（不在 `PreferenceKey::parse` 的 14 键内，如 `http_compat_enabled`、`Receive_Dir`，`prefs.rs:163-167, 420-421`）→ 同步返回 `CoreError` 规范码 **`ProtocolViolation`**（与 `CoreCommand::validate` 字段违约一致，`dto.rs:828`），零落库。注意存储层对“库里已有但代码不认识的未知键”采取**保留不删、不导出**（`prefs.rs:5`），而命令入口对未知键**显式拒绝写入**。
  - **非法值 / 类型不匹配 / 超范围**：`PreferenceValue::parse` 内部 JSON 反序列化错误在存储层映射为 `StorageError::Json → CodecError`（`error.rs:189, 193, 301-305`），范围校验 `invalid_argument(field)` 映射为 `StorageError::InvalidArgument → ProtocolViolation`（`error.rs:188, 314-316`）。为统一 IPC 命令面口径并在边界拒绝坏输入，B11 规定在 `CoreCommand::validate` / dispatch 前置解析阶段把 `PreferenceValue::parse` 的任何失败**统一收敛为同步 `ProtocolViolation`**（detail 只含字段名，不回显用户输入原文，遵守 `02` §1 `:13` 零信息泄露）；只有已落库后读取到损坏 `value_json` 的内部错误才保留 `CodecError`。
  - **改革方案冲突裁决**：`GRIDYARD_NEXT_REFORM_DECISION.md` B11 行（`:316`）曾写“非法值回退默认”，本提案按用户任务要求核实代码后**裁决为显式拒绝（`ProtocolViolation`）而非静默回退默认**——理由：`prefs.rs:278` 明确规定“严格解析：键与类型必须严格对应”，静默回退会让前端误以为用户设置已生效并掩盖类型错误，违反 `AGENTS.md` 诚实原则；同时静默回退值若直接回写还会覆盖用户原有效配置。依据效力顺序（已批准 DEC 与冻结 `docs/specs/` > 设计提案文档），以本条为准并在 `03` §3.4 与 `04` §2 同步写明。
  - **用户可见错误事件**：与 Wave 1 `SetPeerAlias`（`dispatch.rs:1153-1159`）一致，边界同步校验失败经命令入口返回 `CoreError { code: ProtocolViolation, .. }`，运行时异步存储失败经 `CoreEvent::Error { code, detail, session_id: None }` 发出（`dto.rs:729-737`）。
  - **`receive_dir` 双重安全校验**：除 `PreferenceValue::validate` 的绝对路径/长度/NUL 检查外，必须复用 `SetReceiveDir` 既有的 `validate_receive_dir`（`dispatch.rs:1216-1230`：`tokio::fs::symlink_metadata` 必须是真实存在的目录、非符号链接，路径非绝对或为符号链接/非目录返回 `UnsafePath`；`symlink_metadata` 失败返回 `PermissionDenied`），并遵守既有约束：**Web 门户运行中禁止切换 `receive_dir`**（`dispatch.rs:372-378` 返回 `ProtocolViolation`），成功后同步更新 `runtime.receive_dir`（对齐 `dispatch.rs:369-385`）。`set_preference { key: "receive_dir", ... }` 在 dispatch 内直接转调与 `SetReceiveDir` 同一处理函数，杜绝绕过运行时目录状态更新。
  - **`device_name` 写入联动**：仅写 `app_preferences` 不改动网络层在线广播属已知边界，B11 落库即回 `preference_updated`；不在 B11 内擅自改 `01` 线协议 `Hello` 字段。
  - **兼容发布模式与门户开关联动**：`compat_publish_mode` 与 `web_portal_enabled` 通过通用 `set_preference` 写入时，除落库外须同步复用既有 `SetCompatPublishMode` 与 `WebPortal` 的运行时切换路径：本决策锁定**先执行既有运行时 handler，成功后再落库并回 `preference_updated`；若落库失败回 `HistoryStoreCorrupt` 并回滚运行时开关**，禁止出现“库里改了、运行时没改”的两张皮状态。`listen_port` 修改后仅落库供下次启动绑定生效（端口热切换会断现有连接），回显值仍为落库值。
  - **密钥与明文 HTTP 兼容档红线**：偏好不含任何密钥、PIN、Token 或 `trust_pins.json` 锚点；**明文 HTTP 兼容档开启状态严格禁止落库**（`prefs.rs:2-6` 键集中根本没有该键，`http_compat_enabled` 被 `parse` 拒绝；`04` §1.5 `docs/specs/04-web-portal-security-and-phase1-cards.md:64-70` 与 `03` §3.4 `:150` 双重冻结，开启仍须走红字 `alertdialog` + 10 min 自动关闭 + 独立 PIN/Token）。
  - **偏好只读降级**：历史库以 `read_only` 打开（更高版本库降级只读）时，`set_preference` 被 `HistoryHandle::writable()` 拒绝（`StorageError::HistoryReadOnly`），IPC 层统一映射为 `HistoryStoreCorrupt`（与 `dispatch.rs:1140-1143, 1157` 既有口径一致），只读快照 `get_preferences` 仍正常返回。

#### ⑤ B12（Wave 2 完整联动）：历史加载、不可用降级与断连横幅

- 衔接 `B4`/`B11` 补齐会话切换历史加载态、历史库不可用降级提示，以及本地服务断开持久横幅与“重试连接本地服务”动作。
- 只陈述观测事实，不推测断连根因，不把未知链路显示为直连，不伪造已读状态。

#### ⑥ B18：已收文件索引查询与磁盘存在性校验（已核实 `schema.rs`、`history.rs`、`ledger.rs`、`runtime.rs` 与 `03` §3.2）

- **覆盖范围与落盘原则**：面向所有已完整保存至指定接收目录的文件（含 P2P 接收与手机网页上传），严格维持**磁盘原子无覆盖落盘 + 应用内多维虚拟分类 + 磁盘存在性诚实校验**，不改动既有原子无覆盖发布路径，不新建分类子目录、不为 B18 新建磁盘落盘格式。
- **数据源核实结论（不新建主表、不改既有表结构，手机网页上传已统一入 SQLite）**：
  - **P2P 接收**：经 `apply_transfer_update` 在收到 `LedgerChange::Terminal` 时调用 `history.insert_session(session)` + 逐条 `history.upsert_transfer_item(item)` 落库（`runtime.rs:923-940`），写入 `transfer_sessions`（`direction = 'recv'`、`peer_id = <64hex>`）与 `transfer_items`（`item_state = 'saved'` 表示已保存，`model.rs:83-90`；落库映射见 `crates/gridyard-core/src/ledger.rs:434-449`）。注意发送方 `direction = 'send'` 即使 `item_state = 'saved'` 表示“对端已确认收到”，**不属于本机已收文件**，B18 必须排除 `send`。
  - **手机网页上传**：**已经统一写入同一 SQLite 索引**——门户 `PortalEvent::UploadCompleted` 触发 `CoreRuntime::archive_web_upload`（`runtime.rs:677-706`），调用 `web_recv_rows(...)`（`crates/gridyard-core/src/ledger.rs:491-529`）生成 `direction = WebRecv ("web_recv")`、`peer_id = None`、`transport_tier = WebPortal`、`terminal_state = PeerSaved`、`total_files = 1`、`saved_files = 1` 的 `transfer_sessions` 行，以及 `file_index = 0`、`rel_path = file_name`、`final_name = Some(file_name)`、`blake3_root = None`、`item_state = ItemState::Saved ("saved")` 的单条 `transfer_items` 行，走同一 `insert_session` + `upsert_transfer_item` FIFO 写入。集成测试 `successful_portal_upload_alone_creates_web_recv_history`（`runtime.rs:1817-1910`）已实测断言：失败/中止上传（`UploadAborted`）与绝对路径上传（返回 `UnsafePath`）**零落库**，仅成功上传写入 `WebRecv` 会话和 `Saved` 条目。
  - **复用表与字段定义（无虚构列）**：完全复用 §③ 已列明的 `transfer_sessions`（`schema.rs:80-93`）与 `transfer_items`（`schema.rs:94-105`）全部既有列及外键 `ON DELETE RESTRICT`。
  - **联合索引核实**：既有联合索引只有 `idx_chat_peer_time ON chat_messages(peer_id, utc_ms)`、`idx_sessions_peer_time ON transfer_sessions(peer_id, created_at_ms)`（`schema.rs:119-120`），以及 `transfer_items` 的 `UNIQUE(session_id, file_index)` 自动索引（`schema.rs:104`）。`transfer_items` **当前没有** `(item_state, session_id)` 或按 `final_name` 的联合索引。B18 查询以 `transfer_items` JOIN `transfer_sessions`（`ON session_id` 主键关联）按 `direction IN ('recv','web_recv') AND item_state = 'saved' AND terminal_state = 'PeerSaved'` 过滤（利用 `transfer_sessions` 主键与 `idx_sessions_peer_time` 扫描有界会话窗口后过滤条目），**不强制升 schema 版本**；若实测全表 JOIN 超预算，走迁移 `v3` 增量 `CREATE INDEX idx_items_saved_session ON transfer_items(item_state, session_id)`（仅在 v1.3 规格评审确认需要时加入 `MIGRATIONS`，B18 本身逻辑不依赖新索引正确性）。
  - **来源设备名/备注来源**：`transfer_sessions.peer_id` 关联 Wave 1 已落库的 `peers_cache.display_name` / `peers_cache.alias`（`history.rs:82-97, 1162-1194` 的 `PeerCacheRecord` 已有 `display_name` 与 `alias`），绝不从 `trust_pins.json` 反推展示名写库（`trust_pins.json` 只在内存校验视觉态时读取）。
- **增量只读命令 / 事件（`deny_unknown_fields`，`tag = "type"` `snake_case`，硬上限 `1 ≤ limit ≤ 100`）**：
  - `CoreCommand::ListReceivedFiles { query: Option<String>, category: String, source: String, peer_id: Option<String>, sort: String, before_sort_key: Option<String>, before_item_id: Option<String>, limit: u32 }` → `{"type":"list_received_files","category":"all","source":"all","sort":"time_desc","limit":50}` → `CoreEvent::ReceivedFilesPage { items: Vec<DtoReceivedFile>, has_more: bool, next_before_sort_key: Option<String>, next_before_item_id: Option<String>, total_matched: String }`（事件标签 `"received_files_page"`，`total_matched` 为 `u64` 十进制字符串，供页脚计数）。
    - **枚举封闭值（全部小写 snake_case 字符串，serde 反序列化严格匹配，未知值同步返 `ProtocolViolation`）**：
      - `category`（7 类标签映射）：`"all"`（全部）| `"document"`（文档）| `"image"`（图片）| `"audio_video"`（音视频）| `"archive"`（压缩包）| `"folder"`（文件夹，对应空目录条目 `size_bytes == 0` 且扩展名缺失/目录记录）| `"other"`（其他）。扩展名映射表在 `04` §2 v1.3 冻结（如 `pdf/doc/docx/txt/md/xls/xlsx/ppt/pptx/csv` → `document`；`jpg/jpeg/png/gif/webp/bmp/svg/heic` → `image`；`mp4/mkv/mov/avi/mp3/flac/wav/ogg/m4a` → `audio_video`；`zip/7z/rar/tar/gz/bz2/xz/zst` → `archive`；其余非空扩展 → `other`），后端统一按最终文件名（`final_name` 优先，回退 `rel_path` 末段）小写扩展名判定，不信任前端传入分类。
      - `source`：`"all"`（全部来源）| `"peer"`（指定设备，此时 `peer_id` **必填** 64 位小写 hex 且 `direction = 'recv'`）| `"web_portal"`（手机传文件，对应 `direction = 'web_recv'`）。当 `source = "all"` 时 `peer_id` 必须为 `None`（防止隐含歧义组合）。
      - `sort`：`"time_desc"`（按时间，默认，`finished_at_ms` 回退 `created_at_ms` 降序）| `"size_desc"`（按大小降序）| `"name_asc"`（按名称升序，Unicode 码点序，大小写不敏感折叠后平局再按原串）。非法排序值拒绝（无隐式猜测）。
      - 游标字段：不用单一 `before_ms`，而采用复合游标对 **`before_sort_key`（`Option<String>`，十进制字符串 `u64` 时间/大小，或 `name_asc` 时的名称串）+ `before_item_id`（`Option<String>`，唯一 item 主键串 `"<session_id>:<file_index>"`）**；同有同无，缺省从首页开始。排序 tie-break 恒以 `item_id ASC` 收尾保证稳定全序；返回 `has_more` 与下一页游标。
    - **`DtoReceivedFile` 精确字段与 IPC `u64` 十进制字符串映射**（`#[serde(deny_unknown_fields)]`；`u64` 字段一律用 `#[serde(with = "gridyard_proto::json_scalar::u64_decimal")]` / `u64_decimal_opt` 序列化为十进制字符串，`dto.rs:6-7, 52-55`；`file_index` 与 `u16` 按 `dto.rs:7` 用 JSON 原生数字）：

      | 字段名 | Rust 类型 | JSON 类型 / 说明 |
      | :--- | :--- | :--- |
      | `item_id` | `String` | 字符串 `"<session_id>:<file_index>"`（稳定定位键） |
      | `session_id` | `String` | 32 位小写 hex |
      | `file_index` | `u32` | JSON 整数 |
      | `file_name` | `String` | 展示文件名：`final_name` 非空取 `final_name`，否则取 `rel_path` 末段 |
      | `rel_path` | `String` | 仅相对路径（脱敏，绝无盘符或 `/home/...`） |
      | `source_kind` | `String` | 封闭 `"p2p"` \| `"web_portal"`（由 `direction` `recv`/`web_recv` 映射） |
      | `peer_id` | `Option<String>` | 64-hex 或 `null`（`web_portal` 恒为 `null`） |
      | `source_label` | `String` | 展示来源名（按 `source_kind` 分支）：`web_portal` 恒为 `"手机网页上传"`；`p2p` 依次回退 `peers_cache.alias` → `peers_cache.display_name` → `peer:<peer_id 前8位>`（无 `peers_cache` 行的 P2P 项绝不回退成 `"手机网页上传"`）；不含路径 |
      | `category` | `String` | 7 类中的具体分类值（非 `"all"`） |
      | `size_bytes` | `u64` | **十进制字符串** |
      | `saved_at_ms` | `u64` | **十进制字符串**（取 `finished_at_ms.unwrap_or(created_at_ms)`） |
      | `exists_on_disk` | `bool` | 接收目录边界内只读元数据检查结论：`true` 存在，`false` 已移动/删除/越界不可见 |

      **严禁返回字段**：绝不返回绝对磁盘路径、`.part` 临时路径、`blake3_root` 以外的内部索引元数据、PIN/Token 或 `trust_pins.json` 内容；磁盘绝对路径只留在后端 Rust 内部用于定位与存在性检查（前端「复制路径」如需绝对路径，另由后端专用受控接口返回或仅复制接收目录内相对路径——本提案 B18 列表默认只给相对路径，「打开所在文件夹」复用 B16 后端直接定位）。
  - **移除记录 / 清除失效记录命令（仅删 SQLite 索引行，严禁触碰磁盘文件）**：
    - 单条/批量移除：`CoreCommand::RemoveReceivedRecords { item_ids: Vec<String> }` → `{"type":"remove_received_records","item_ids":["<session_id>:<file_index>"]}` → `CoreEvent::ReceivedRecordsRemoved { removed_item_ids: Vec<String>, skipped_item_ids: Vec<String> }`（标签 `"received_records_removed"`）。`item_ids` 单批上限 `100`（空或超 100 返 `ProtocolViolation`），格式必须为 `<32hex>:<u32>`。
    - 一键清除失效：`CoreCommand::ClearMissingReceivedRecords` → `{"type":"clear_missing_received_records"}`（无入参字段）→ `CoreEvent::ReceivedRecordsRemoved`（`removed_item_ids` 为本次被清理的项）。**注意**：仅清理当前在接收目录边界内只读检查判定 `exists_on_disk == false` 的 `item_state = 'saved'` 接收条目；磁盘存在但权限不可读导致元数据检查失败的项不自动误删，保守跳过并列入 `skipped_item_ids`。
    - **软删 / 硬删语义裁决（选「数据库行硬删 + 磁盘文件零触碰」，不做软删列）**：
      - **为什么不加软删列**：既有 `transfer_items` DDL 无 `deleted_at`/`hidden` 列（`schema.rs:94-105`），加软删列须迁移 `v3` 改表且与「业务备份导出原样导出 `transfer_items`」冲突（已隐藏项会被备份复活）。而移除一个已完整落盘的历史文件索引行**不是破坏业务事实**（文件仍在磁盘上，只是不在「文件管理」索引视图展示），直接 `DELETE FROM transfer_items WHERE session_id = ? AND file_index = ? AND item_state = 'saved'` 是精确、幂等、零 schema 变更的硬删。
      - **只删 `transfer_items` 条目、不删父 `transfer_sessions` 会话行**：`transfer_items.session_id` 外键是 `ON DELETE RESTRICT`（`schema.rs:96`），删父会话会被 FK 拒绝并破坏 `transfer_sessions` 传输终态账本与 `B4` 时间线完整性。父会话的 `saved_files` 计数与 `terminal_state = 'PeerSaved'` **保持原样不改写**（它们记录的是当时传输终态事实），B18 查询只查 `transfer_items` 现存的行，因此删行后自然不再出现在「文件管理」列表。若某父会话下所有已收条目都被移除，B4 时间线仍可显示该次传输会话（`transfer_items` 为空或部分保留），两者互不污染。
      - **磁盘零副作用铁律**：`RemoveReceivedRecords` 与 `ClearMissingReceivedRecords` 实现路径**禁止调用任何 `std::fs::remove_file` / `fs::remove_dir` / `fs::remove_dir_all` 或 `fs-atomic` 删除接口**，只允许删除磁盘 `.part` 的续传逻辑不在此处调用。所有 `DELETE` 走 `HistoryHandle` FIFO 单写 Actor 的独立 `BEGIN IMMEDIATE` 短事务（`history.rs:878-880`）；当 `history.is_read_only() == true` 或不可用时报 `HistoryStoreCorrupt`（`StorageError::HistoryReadOnly` 经统一映射），绝不降级为直接打开 SQLite 文件写库。
- **磁盘存在性校验与目录定位**：
  - 后端仅在指定接收目录边界内执行只读存在性元数据检查（防 `..` 路径穿越与符号链接逃逸，绝不打开或执行文件）；
  - 磁盘文件已不存在时诚实返回失效标记，前端灰显标注「文件已移动或删除」并禁用打开/转发，提供「清除失效记录」；
  - 「打开所在文件夹」定位动作复用 `DEC-027` B16（只定位不执行）；「转发」由前端带入群发待发列表；历史库不可用时仅降级「文件管理」列表，不阻塞实时收发。

---

## 4. 安全底线与向后兼容承诺

1. **既有 DTO 夹具零修改**：沿用 `DEC-023` 先例，保留 `core_dtos.v1.json` 既有字段、语义与测试不变；本提案所有查询与偏好命令/事件均以增量夹具与 Zod schema 校验。
2. **既有 53 个错误码零删改、Wave 2 零新增错误码（已核实落定）**：`docs/specs/02-error-codes-and-trust-states.md` §2.2（`:25-81`）冻结 53 个规范码，`crates/gridyard-proto/src/error_code.rs:188` 的 `ErrorCode::ALL` 与 `CANONICAL_CODE_COUNT` 绑定 `error_codes.v1.json`（`02` §6 `:220`）双向校验，新增任何错误码都须先登记 DEC 并改冻结夹具。**Wave 2（`B4`/`B11`/`B18`）确定零新增错误码**，全部复用既有规范码（含存储层映射 `crates/gridyard-storage/src/error.rs:175-194` 的既有映射）：
   - 命令入参违约（`limit == 0` 或超上限、`peer_id`/`item_id`/`before_*` 格式错、游标三元组不成组、`category`/`source`/`sort` 非封闭枚举值、未知偏好键或 `listen_port`/`http_compat_enabled` 等禁写键、偏好值类型或范围非法）→ **`ProtocolViolation`**（`CoreCommand::validate` `dto.rs:828` 与 `StorageError::InvalidArgument` `error.rs:188` 一致）；
   - `receive_dir` 路径非真实绝对目录/符号链接逃逸 → **`UnsafePath`**，目录不存在或不可读 → **`PermissionDenied`**（复用 `dispatch.rs:1216-1230`）；
   - 偏好值 JSON 语法损坏（仅库内损坏读出时）→ **`CodecError`**（`StorageError::Json`，`error.rs:193`）；命令入参阶段提前解析统一报 `ProtocolViolation`；
   - 历史库损坏、不可用或只读降级拒绝写入/删除索引 → **`HistoryStoreCorrupt`**（沿用 `dispatch.rs:1140-1143, 1153-1158` 的 IPC 层映射；存储底层 `HistoryReadOnly` 原码为 `IoError`（`error.rs:178`），但在 B11/B18 写命令边界统一收敛为 `HistoryStoreCorrupt`，避免前端把只读降级误解为传输 IO 中断）；
   - 历史库 Actor 停机/通道关闭 → 底层 `StorageError::HistoryActorClosed/Failed` 映射为既有 **`IoError`**（`error.rs:191`）；
   - `B18` 磁盘文件已不存在**不是错误码**，只用 `exists_on_disk: false` 字段表达；磁盘存在性检查严格只读，正常缺失不触发 `IoError` 事件。`error_catalog.ts` 与 `error_codes.v1.json` 零修改。
3. **不放松任何 fail-closed 与数据隔离**：
   - 严格保持 `DEC-008` 物理隔离：**`peers_cache` 仅作展示缓存，信任裁决只读 `trust_pins.json`**，不存密钥/PIN/指纹以外的身份材料；
   - 继续遵守 `DEC-022`：`Interrupted` 属在途可续传态，SQLite `transfer_sessions.terminal_state` 仍仅存 4 个硬终态（`PeerSaved` / `Cancelled` / `Rejected` / `Failed`）；
   - 所有查询只读且强分页有界（`B3: 500` / `B4: 100` & `50` / `B18: 100`），防前端或异常消息触发无界内存放大；`B18` 磁盘存在性检查严守接收目录边界，拦截路径穿越与符号链接逃逸，移除/清除记录绝不删除磁盘文件；
   - 历史库损坏或不可用时仅降级历史与文件管理查询能力，绝不跳过 `trust_pins.json` 校验或放宽写入边界。
4. **工程不变量不变**：除既有唯一受审 FFI crate `gridyard-fs-atomic`（维持 `#![deny(unsafe_op_in_unsafe_fn)]` 且 OS FFI 仅限其内）外，其余业务 crate 维持 `#![forbid(unsafe_code)]`，禁用 `unwrap`/`expect`/`panic`，所有 SQLite 写入走既有 FIFO 单写 Actor（WAL/`FULL`/`foreign_keys=ON`/`busy_timeout=5000`/`autocheckpoint=1000`），保持 OS 级进程单实例锁与核壳解耦；`tests/e2e-oracle/` 保持只读禁改。

---

## 5. 需同步修订的规格与测试夹具清单

- **规格与 ADR**：
  - **Wave 1 精确章节**：`docs/specs/03-storage-sqlite-and-backup.md`（§3.2–3.3 `peers_cache v2` 与迁移、§6 `peer_aliases` 可选导出字段）及 `docs/specs/04-web-portal-security-and-phase1-cards.md`（§2 增量 DTO `list_known_peers` / `known_peers_snapshot` / `set_peer_alias` / `peer_alias_updated`）
  - **Wave 2 精确章节（规格由 `FROZEN (v1.2, 2026-12-25)` 升 `FROZEN (v1.3, <批准日期>)`；同步更新 `docs/specs/README.md:3` 版本横幅与各文件第 3 行文档状态行，先登记 `DECISION-REGISTER.md` 再改 `docs/specs/`）**：
    - `docs/specs/03-storage-sqlite-and-backup.md`：
      - **§3.2**（`:57-125`）：声明 B4/B18 **复用既有 `v1` 三表（`chat_messages`、`transfer_sessions`、`transfer_items`）与既有索引，不新增表、不改 `v2` 列结构**（B18 逻辑不依赖新索引；若后续评审确认加 `(item_state, session_id)` 索引才另立 `v3` 迁移与快照条款）；写明 B18 仅收 `direction IN ('recv','web_recv') AND item_state = 'saved' AND terminal_state = 'PeerSaved'` 条目，以及 `RemoveReceivedRecords` / `ClearMissingReceivedRecords` **只 `DELETE FROM transfer_items` 对应行、严禁删 `transfer_sessions`（遵守 `ON DELETE RESTRICT`）且严禁触碰磁盘文件**；
      - **§3.4**（`:132-150`）：将封闭键集表由 13 键扩为 **14 键**（新增 `presence_auto_refresh`：boolean、默认 `true`、不导出、无 DDL 变更），补明通用命令 `get_preferences` / `set_preference` 的严格值类型与值域表（尤其 `resume_quota_bytes` 为十进制字符串、`resume_ttl_hours` 为 `1..=8760` JSON 整数、两端口为 `1024..=65535` JSON 整数）、未设置默认值回显规则，以及**非法键/非法值一律显式拒绝（IPC 同步返 `ProtocolViolation`），不采用静默回退默认值**（覆盖 `GRIDYARD_NEXT_REFORM_DECISION.md:316` 的旧建议句）；明文 HTTP 兼容档仍永不落库；
      - **§1 / §4**（`:10-25, 152-158`）：补明 B4/B18 只读查询同样串行经 FIFO Actor（`history.rs:2-6`），历史库不可用或只读降级时仅降级历史与文件管理查询（回空快照 + `HistoryStoreCorrupt`），绝不阻塞实时收发与 `trust_pins.json` 校验。
    - `docs/specs/04-web-portal-security-and-phase1-cards.md` **§2「前端与 IPC 边界」**（`:94-106`，紧接 Wave 1 增量 DTO 段 `:104` 之后）新增 **「Wave 2 增量 DTO 边界（`DEC-025` Wave 2，`core_dtos.v1.json` 零修改、零新错误码）」** 小节，逐字冻结以下清单与 `Dto` 字段表：
      - 增量命令标签：`load_peer_timeline { peer_id, before_ms?, before_kind?, before_id?, limit ≤ 100 }`、`list_recent_conversations { limit ≤ 50 }`、`mark_conversation_read { peer_id }`、`get_preferences`、`set_preference { key, value }`、`list_received_files { query?, category, source, peer_id?, sort, before_sort_key?, before_item_id?, limit ≤ 100 }`、`remove_received_records { item_ids ≤ 100 }`、`clear_missing_received_records`；
      - 增量事件标签：`peer_timeline_page { peer_id, items, has_more, next_before_ms, next_before_kind, next_before_id }`、`recent_conversations_snapshot { conversations, truncated }`、`preferences_snapshot { values }`、`preference_updated { key, value }`、`received_files_page { items, has_more, next_before_sort_key, next_before_item_id, total_matched }`、`received_records_removed { removed_item_ids, skipped_item_ids }`；
      - 枚举封闭值：`DtoTimelineItem.kind`（`chat`/`transfer`）、`before_kind`（`chat`/`transfer`）、`category` 7 值（`all`/`document`/`image`/`audio_video`/`archive`/`folder`/`other`）、`source` 3 值（`all`/`peer`/`web_portal`）、`sort` 3 值（`time_desc`/`size_desc`/`name_asc`）、`source_kind`（`p2p`/`web_portal`）、`unread_count` 与 `size_bytes`/`saved_at_ms`/`last_activity_ms` 等所有 `u64` 的十进制字符串规则，以及未读口径（本端 `last_viewed_ms` 水位内存态 + `direction='recv'` 计数，不改 `delivery_state`、不发对端已读回执）与 7 类扩展名映射表。
  - 核对 `docs/decisions/DECISION-REGISTER.md`（批准后再更新）
- **契约夹具与前端校验**：
  - 增量 DTO 夹具（保留 `core_dtos.v1.json` 不变）
  - `apps/web-ui/shared/schemas.ts`（Zod v4，IPC `u64`/时间戳字符串校验）、`contract_parity.test.mjs`、`state.ts` reducer、`error_catalog.ts`
- **Rust 单测与集成测试**：
  - `peers_cache` `v1 → v2` 无损迁移测试；未认证候选不写入断言；`alias` 长度与边界校验
  - `load_peer_timeline` 上限 `100` 与游标翻页、脱敏（无绝对路径/秘密）与 `history_available=false` 降级不影响实时收发
  - `list_recent_conversations` 上限 `50` 与未读计数
  - `list_received_files`（B18）上限 `100`、检索/分类/来源/排序组合、接收目录边界越界与符号链接逃逸拦截、磁盘文件缺失诚实标记、`清除失效记录` 不删除磁盘文件、`history_available=false` 降级
  - `set_preference` 拒绝封闭键集之外键、拒绝明文 HTTP 兼容档落库、非法值处理
- **合规 / 离线缓存清单**：
  - 本提案复用既有 `rusqlite`（bundled SQLite 公有领域，`DEC-009`）与标准文件系统只读元数据检查，零新依赖。

---

## 6. 弃选方案与理由

| 弃选方案 | 拒绝理由 |
| :--- | :--- |
| 将常用设备、备注或偏好存于 WebView `localStorage` | 清理缓存即丢失、无法纳入业务备份导出，且违背后端为唯一事实源与核壳解耦原则 |
| 将未认证发现候选也持久化写入 `peers_cache` | 污染常用设备列表并制造“曾经见过=已经信任”的隐性错觉，增大噪声与隐私面 |
| 合并 `peers_cache` 与 `trust_pins.json` 到同一 SQLite 库 | 直接违反 `DEC-008` 物理隔离红线，导致历史库损坏波及身份信任锚点 |
| 开放无上限历史拉取或自由键值偏好表 | 放大内存/IPC 载荷 DoS 风险，破坏封闭键集审计与输入校验边界 |
| 在历史库不可用时阻断应用启动或收发 | 违背既有 `history_available` 降级设计，破坏用户核心传文件可用性 |
