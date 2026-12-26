# 03 — SQLite 存储、信任库隔离、业务备份与跨平台原子发布（Storage, Trust Pins & fs-atomic）

- **文档状态**：**`FROZEN (v1.5, 2026-12-26)`** —— `gridyard-storage` 与 `gridyard-fs-atomic`（`T-010`）的唯一实现依据，亦是 `gridyard-core` / `gridyard-web-portal`（`T-011`）调用二者时的契约（v1.3 合入 `DEC-024`–`DEC-027` Wave 2：`B4`/`B18` 复用既有三表与 FIFO 只读查询、硬删 `transfer_items` 零磁盘副作用、`app_preferences` 扩为 **14 键**［新增 `presence_auto_refresh`］、`B11` 严格校验显式 `ProtocolViolation`、`B7` 门户启停与端口落库、`B15` 两档通知脱敏矩阵与 `B16` 只读路径解析；迁移表保持 `LATEST_SCHEMA_VERSION = 2` 与导出白名单 6 键不变）。
- **v1.5 增量**：§3.4 扩至 17 键，保持原有导出白名单。
- **v1.4 增量**：§8 冻结按目录派生的 Windows 单实例名称，§3 明确已收记录的路径授权条件。
- **依据来源**：`AGENTS.md` §2.2、§2.3、§2.5；`docs/decisions/DECISION-REGISTER.md` v2.6（`DEC-007`/`008`/`009`/`017`/`018`/`020`/`022`/`024`–`029`）；`docs/adr/ADR-001-architecture.md` v1.5（§1.2、§4 模块 4–5）；`docs/handoffs/batch2-decision-sheet.md` §8（`B2-D16`–`D19`）；`docs/design/03-screens-and-security-ux-spec.md` §7.1；升格对象 `docs/handoffs/spec-drafts/03-storage-sqlite-and-backup.draft.md`；`P0-M2`/`M6` 实测收据与 `T-010` Wave 1/4 实测。
- **变更控制**：表结构、迁移策略、PRAGMA、隔离命名、信任库格式与 `fs-atomic` API 签名的变更，必须先在 `DECISION-REGISTER.md` 登记并取得用户确认。
- **关联规格**：错误码见 `02`；`.part` 生命周期与续传语义见 `01` §11。

---

## 1. 依赖、PRAGMA 与 FIFO 单写 Actor

- **依赖（Wave 1 实测落定）**：`rusqlite = "=0.44.0"`，`features = ["bundled"]`；`libsqlite3-sys 0.41.0`，内嵌 SQLite **`3.55.0`**（C 源码公有领域；`rusqlite`/`libsqlite3-sys` 声明 `MIT`）。已在本机隔离 `cargo-home` 离线编译通过（`rustc 1.100.1`）。
- **PRAGMA（`B2-D16` 定稿）**：每条连接打开后按序执行，并在启动自检中读回断言；任一读回不符即 fail-closed（`HistoryStoreCorrupt`）。

| PRAGMA | 值 | 作用域 |
| :--- | :--- | :--- |
| `journal_mode` | `WAL` | 持久（写入库头） |
| `synchronous` | `FULL` | 每连接 |
| `foreign_keys` | `ON` | 每连接 |
| `busy_timeout` | `5000`（ms） | 每连接 |
| `wal_autocheckpoint` | `1000`（页） | 每连接 |

- **FIFO 单写 Actor**：历史库仅由一个 `StorageActor` 访问；`Connection` 由 Actor 在**专用阻塞线程**上独占持有，Tokio 侧经有界 `tokio::sync::mpsc::channel(STORAGE_QUEUE_CAPACITY = 512)` 投递命令、以 `oneshot` 回传结果。**严禁**以 `Arc<Mutex<AppState>>` 贯穿异步 IO，**严禁**跨 `.await` 持有 `std::sync::Mutex`。读查询（含 Wave 2 `B4`/`B18` 全部只读分页与聚合查询）同样经 Actor 命令串行，不另开读连接。Unix 下新建或既有 `gridyard.db` 及其 `-wal`/`-shm` 侧车均收紧为 `0600`。
- **受理语义**：写命令在被 Actor 成功提交（事务 `COMMIT` 返回）后才回执成功；未获回执的命令视为未受理，停机时不得虚报已落库。
- **事务边界（`DEC-008`）**：成功才落库——未获发送成功写出或对端保存终态前不虚造完成历史；聊天发送失败仅留 UI 失败态、不落库。单条目发布成功与会话终态各走独立短事务；`transfer_items` 更新绝不回滚已完成兄弟项。

## 2. 应用数据目录布局

应用数据目录 `app_data_dir` 由宿主注入（Tauri 2 `app_data_dir()` 口径）；无头与测试环境以参数显式指定。

```text
app_data_dir/
├── gridyard.db                      # SQLite 历史库
├── gridyard.db-wal / gridyard.db-shm
├── gridyard.db.corrupt.<ts_ms>.<seq>（及 -wal / -shm 同序号隔离三元组）
├── gridyard.db.migrate-snapshot.v<from>.<ts_ms>   # 迁移前快照
├── trust_pins.json                  # 信任锚点（0600，物理隔离）
├── secrets.json                     # Web 门户 PIN / Token / generation（0600）
├── identity.ed25519.key             # 一期本机私钥（0600）
├── gridyard.lock                    # OS 级进程单实例锁（Linux flock 载体）
├── compat-publish.journal           # 兼容发布意图日志
├── web-portal/tls-key.pem           # 门户自签 TLS 私钥（0600）
└── staging/part-meta/<rand>.part.meta   # 续传元数据（仅经 replace_owned_state_file 更新）
```

- 接收半成品数据文件 `<最终名>.part.<rand>` 位于**用户接收目录**（与最终目标同文件系统，保证原子改名）；`rand` 为 32 位小写 hex（16 B CSPRNG）。
- **物理隔离铁律**：SQLite 库中**严禁**存储任何 Ed25519 私钥、身份密钥、Web PIN/Token、TLS 私钥或 `trust_pins.json` 信任锚点。

## 3. 核心表 DDL 定稿、索引与迁移策略

### 3.1 存储口径

- `session_id`（16 B）→ 32 位小写 hex `TEXT`；`peer_id`、`blake3_root`（32 B）→ 64 位小写 hex `TEXT`。
- 时间戳 `*_ms` 为 Unix 纪元毫秒；`u64` 一律存 `INTEGER`（8 字节有符号），Rust 侧必须 `i64::try_from` 校验——SQLite 对超出 `i64` 的整数会静默降级为 `REAL`（已在 SQLite 3.45.1 实测），**禁止**依赖数据库约束拦截。
- JSON 仅出现在 `app_preferences.value_json`；库编码 UTF-8。

### 3.2 DDL（迁移 `v1`；已在 SQLite 3.45.1 引擎上验证语法与全部 `CHECK` 约束，bundled `3.55.0` 由 `T-010` 集成测试复核）

```sql
CREATE TABLE schema_migrations (
  version       INTEGER PRIMARY KEY,
  applied_at_ms INTEGER NOT NULL
);
CREATE TABLE peers_cache (                       -- 仅展示缓存，非信任依据
  peer_id      TEXT PRIMARY KEY,
  display_name TEXT NOT NULL,
  last_seen_ms INTEGER NOT NULL,
  last_tier    TEXT CHECK (last_tier IN ('Tier0Direct','Tier1HolePunch','Tier2PeerRelay','Tier3ServerRelay','Tier4Unreachable'))
);
CREATE TABLE transfer_sessions (
  session_id     TEXT PRIMARY KEY,
  peer_id        TEXT,                           -- web_recv 会话为 NULL
  direction      TEXT NOT NULL CHECK (direction IN ('send','recv','web_recv')),
  generation     INTEGER NOT NULL CHECK (generation > 0),
  transport_tier TEXT NOT NULL CHECK (transport_tier IN ('Tier0Direct','Tier1HolePunch','Tier2PeerRelay','Tier3ServerRelay','WebPortal')),
  terminal_state TEXT NOT NULL CHECK (terminal_state IN ('PeerSaved','Cancelled','Rejected','Failed')),
  total_files    INTEGER NOT NULL CHECK (total_files >= 0),
  saved_files    INTEGER NOT NULL CHECK (saved_files >= 0),
  failed_files   INTEGER NOT NULL CHECK (failed_files >= 0),
  created_at_ms  INTEGER NOT NULL,
  finished_at_ms INTEGER,
  CHECK ((direction = 'web_recv') = (peer_id IS NULL))
);
CREATE TABLE transfer_items (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id  TEXT NOT NULL REFERENCES transfer_sessions(session_id) ON DELETE RESTRICT,
  file_index  INTEGER NOT NULL CHECK (file_index >= 0),
  rel_path    TEXT NOT NULL,
  final_name  TEXT,                              -- 含 name (n) 避让后的名称
  size_bytes  INTEGER NOT NULL CHECK (size_bytes >= 0),
  blake3_root TEXT,                              -- Web 接收项可为 NULL
  item_state  TEXT NOT NULL CHECK (item_state IN ('saved','failed','incomplete')),
  error_code  TEXT,                              -- 02 §2.2 规范码
  UNIQUE(session_id, file_index)
);
CREATE TABLE chat_messages (
  msg_id         TEXT PRIMARY KEY,               -- 小写带连字符 UUID，幂等去重
  peer_id        TEXT NOT NULL,
  direction      TEXT NOT NULL CHECK (direction IN ('send','recv')),
  path_tier      TEXT NOT NULL CHECK (path_tier IN ('Tier0Direct','Tier1HolePunch','Tier2PeerRelay','Tier3ServerRelay')),
  delivery_state TEXT NOT NULL CHECK (delivery_state IN ('sent','delivered')),   -- 绝无 read
  body           TEXT NOT NULL,
  utc_ms         INTEGER NOT NULL
);
CREATE TABLE app_preferences (
  key        TEXT PRIMARY KEY,
  value_json TEXT NOT NULL
);
CREATE INDEX idx_chat_peer_time ON chat_messages(peer_id, utc_ms);
CREATE INDEX idx_sessions_peer_time ON transfer_sessions(peer_id, created_at_ms);
```

- `UNIQUE(session_id, file_index)` 的自动索引已覆盖 `(session_id, file_index)` 查询，不再重复建索引。`transfer_sessions` 仅在硬终态或成功节点落库（`DEC-008`；可续传在途态 `Interrupted` 不归档为 `terminal_state`，见 `01` §11 / `DEC-022`）。
- **DDL 增量（迁移 `v2`，`DEC-025` Wave 1 / `B3` `peers_cache v1 → v2`）**：保留既有 `v1` 四列（`peer_id`、`display_name`、`last_seen_ms`、`last_tier`），无损新增以下三列：

```sql
ALTER TABLE peers_cache ADD COLUMN alias TEXT CHECK (alias IS NULL OR length(CAST(alias AS BLOB)) <= 64);
ALTER TABLE peers_cache ADD COLUMN last_addrs_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE peers_cache ADD COLUMN last_tcp_port INTEGER CHECK (last_tcp_port IS NULL OR (last_tcp_port BETWEEN 1 AND 65535));
```

  - `alias` 校验：`trim()` 后 UTF-8 `≤ 64 B`（`MAX_PEER_ALIAS_BYTES = 64`）、禁控制字符与 `\0`；传 `None` 或裁剪后空串存 `NULL`；
  - `last_addrs_json` 最多保存 `4` 个私网/链路本地/ULA IP 字面量（按 `01` 附录 A.4 优先级与近期成功连接维护）；
  - **写入门禁**：仅在 `PairingCompleted`、`TrustChanged`、`PeerConnectionChanged` 及已配对设备的 `PeerDiscovered` 时 `upsert`，**严禁写入未认证发现候选**。
- **Wave 2 查询与记录删除口径（`B4`/`B18`/`B16`，不新增 SQL 表、不修改列结构、`LATEST_SCHEMA_VERSION` 保持 `2`）**：
  - `B4` 复用 `transfer_sessions`/`transfer_items`/`chat_messages` 三表与既有索引，`HistoryHandle::list_peer_timeline` 在 Actor 内两路各取 `LIMIT limit + 1` 后按 `(ts DESC, kind_rank DESC, stable_id DESC)` 归并（`transfer=1 > chat=0`）；`list_recent_conversations`（`limit ≤ 50`）仅聚合 `peer_id IS NOT NULL`，未读为 `CoreRuntime` 内存 `last_viewed_ms` 水位之后的入站聊天数（重启归 `0`，不改 `delivery_state`、绝无 `read` 态）。
  - `B18` `list_received_files`（`limit ≤ 100`）仅取 `direction IN ('recv','web_recv') AND item_state = 'saved' AND terminal_state = 'PeerSaved'`（排除 `send`）；来源展示名仅关联 `peers_cache`（`web_portal` 恒为 `"手机网页上传"`，`p2p` 回退 `alias → display_name → peer:<前8位>`，绝不把 P2P 回退成 `"手机网页上传"`）。`(item_state, session_id)` 索引非必需，仅留作后续另行评审的 `v3` 可选优化。
  - `B18` `RemoveReceivedRecords`/`ClearMissingReceivedRecords` **仅执行 `DELETE FROM transfer_items WHERE session_id = ? AND file_index = ? AND item_state = 'saved'` 独立短事务**；严禁删除父 `transfer_sessions` 行（遵守 `ON DELETE RESTRICT`，不改写 `saved_files`/`terminal_state`），**严禁调用 `remove_file`/`remove_dir`/`remove_dir_all` 触碰任何磁盘文件**。
  - `B16` 只读解析 `direction`（仅 `recv`/`web_recv`）、`item_state = 'saved'`、`rel_path` 父目录与单段 `final_name`，不做写库或 `create_dir_all`。同一记录用于 `DEC-028a` 时还须父会话 `terminal_state=PeerSaved`、`exists_on_disk=true`，操作时重查当前接收目录与磁盘，见 `04` §2。

### 3.3 迁移策略

- 迁移为常量表 `MIGRATIONS: &[(version: u32, sql: &str)]`（Wave 1 升为 `&[(1, V1_DDL), (2, V2_DDL)]`，`LATEST_SCHEMA_VERSION = 2`），`PRAGMA user_version` 必须等于 `MAX(schema_migrations.version)`。
- 启动：`user_version == 0` 且库为空 → 单事务内应用全部迁移；`user_version < 最新` → 严格前向、逐版本一事务（`v1 → v2` 执行前先校验并完成双校验 `PRAGMA user_version == MAX(schema_migrations.version) == 2`）；`user_version > 最新` → 降级只读打开（不迁移、不写），传输与信任不受影响。
- **迁移前快照**：执行更高版本迁移前先 `VACUUM INTO` 生成 `gridyard.db.migrate-snapshot.v<from>.<ts_ms>`（如 `v1 → v2` 生成 `gridyard.db.migrate-snapshot.v1.<ts_ms>`）；快照失败或任一迁移失败 → 中止并 fail-closed（`HistoryStoreCorrupt`），绝不静默丢表。

### 3.4 `app_preferences` 封闭键集（`B2-D18`）

| 键 | JSON 值 | 默认 | 备份导出 |
| :--- | :--- | :--- | :---: |
| `receive_dir` | string（绝对路径） | 无，首次运行由用户选择 | 否 |
| `resume_quota_bytes` | `u64` 十进制字符串 | `"10737418240"`（10 GiB） | 是 |
| `resume_ttl_hours` | 整数 | `24` | 是 |
| `compat_publish_mode` | boolean | `false`（`DEC-020`，默认关闭） | 否 |
| `material_mode` | `"auto"` \| `"glass"` \| `"solid"` | `"auto"`（Linux 强制 `solid`） | 是 |
| `appearance` | `"system"` \| `"light"` \| `"dark"` | `"system"` | 是 |
| `motion` | `"auto"` \| `"reduced"` | `"auto"` | 是 |
| `unknown_retention_path_policy` | `"block"` \| `"ask"` \| `"allow"` | `"block"` | 否 |
| `notification_privacy` | `"hide_content"` \| `"show_sender_and_count"` | `"hide_content"` | 是 |
| `device_name` | string（≤ 64 B） | 主机名 | 否 |
| `web_portal_enabled` | boolean | `false` | 否 |
| `web_portal_port` | 整数（`1024..=65535`） | `8443` | 否 |
| `listen_port` | 整数（`1024..=65535`，`MIN_LISTEN_PORT = 1024`） | 无（首启 OS 分配后落库；冲突沿 `LISTEN_FALLBACK_PORTS = 8` 回退并写回；`GY_LISTEN_PORT` 仅作开发调试覆盖） | 否 |
| `presence_auto_refresh` | boolean（严格 `bool`，拒 `"true"`/`1`） | `true`（`DEC-024` B14 默认开启；关闭仅停自动轮询，手动刷新仍可用） | 否 |
| `coord_server_enabled` | boolean | `false` | 否 |
| `coord_server_addr` | 空串或内网、回环 IP 字面量与端口（IPv6 加方括号，端口 1..65535，禁 DNS、公网） | `""` | 否 |
| `coord_partition` | 空串或 1..64 字节 ASCII `[A-Za-z0-9._-]` | `""` | 否 |

- **DEC-029（v1.5）**。统一配置见 04 §2.2，启用时两项均非空。访问口令 `auth_token` 只在本次运行的内存使用，禁止作为偏好键、落库、导出、写日志或回显。
- **17 键封闭集与 `B11` 严格校验口径（`DEC-025` Wave 2）**：无 DDL 变更、`LATEST_SCHEMA_VERSION` 保持 `2`，导出白名单仍为 **6 键**。写入仅接受上表 17 键与严格 JSON 类型（`resume_quota_bytes` 须十进制字符串，`resume_ttl_hours` `1..=8760` 与两端口 `1024..=65535` 须 JSON 整数，字符串与数字绝不互换）；**非法键（含 `http_compat_enabled`）/类型/超范围在命令边界显式拒绝并返回 `ProtocolViolation`，绝不静默回退默认值**；`receive_dir` 转调 `SetReceiveDir` 同一校验（门户运行中禁改）；`compat_publish_mode`/`web_portal_enabled` 先执行运行时 handler 成功再落库、落库失败回滚并返回 `HistoryStoreCorrupt`；`listen_port` 仅落库下次启动生效；只读库拒写统一返回 `HistoryStoreCorrupt`。**未知旧键保留不删、不导出**。HTTP 兼容档开启状态不落库（`04` §1.5）。
- **`B7` 门户启停持久化规则（`DEC-026` Wave 2）**：启动读取 `web_portal_enabled`（默认 `false`）与 `web_portal_port`（默认 `8443`），仅 `enabled == true` 且 `receive_dir` 已配置且无 `GY_DISABLE_PORTAL` 时初始监听；`Start` 成功写回 `enabled=true`（仅显式带 `port` 时写回 `web_portal_port`，`GY_PORTAL_PORT` 覆盖不写回）；`ChangePort` 运行态换绑成功写回、停止态仅写回不隐式拉起；`Stop` 写回 `enabled=false` 并保留端口值。
- **`B15` 通知脱敏矩阵（`DEC-027` Wave 2）**：`hide_content`（默认）标题固定 `"GridYard"`，正文仅通用占位（`"收到文件传输请求"`/`"收到新消息"`）；`show_sender_and_count` 仅可带 `device_name` 与文件数/未读数。两档均禁文件名/清单、聊天正文、64-hex 或 16+16 hex 指纹、6 位 PIN、绝对路径、群发其他接收方名及「安全」字样。读取失败回落 `hide_content`。

## 4. 损坏库三元组同序号隔离（`B2-D17`）

- **触发**：打开失败（`SQLITE_CORRUPT`/`SQLITE_NOTADB`）、启动 `PRAGMA quick_check` 不返回 `ok`、迁移失败。
- **命名**：同一事件的三个文件共用同一 `ts_ms`（Unix 毫秒）与 `seq`：`gridyard.db.corrupt.<ts_ms>.<seq>`、`gridyard.db-wal.corrupt.<ts_ms>.<seq>`、`gridyard.db-shm.corrupt.<ts_ms>.<seq>`；`seq` 起点取进程级原子递增计数器 `CORRUPT_BACKUP_SEQ`。
- **流程**：关闭连接 → 依次经无覆盖原子发布隔离主库、`-wal`、`-shm`（不存在的副文件跳过）→ `sync_dir` → 重建空库并迁移。遇 `Collision` 时三元组**整体**递增 `seq` 重试，至多 `MAX_CORRUPT_BACKUP_ATTEMPTS = 1024` 次，绝不覆盖历史隔离文件。
- **fail-closed**：任一步失败即整体中止——不删除任何原文件、不重建、上报 `HistoryStoreCorrupt`，历史不可用但传输与信任照常（Wave 2 `B4`/`B18` 历史库不可用或只读降级时只读查询返回空页并附去重 `HistoryStoreCorrupt` 事件，绝不阻塞实时收发与 `trust_pins.json` 校验）。隔离文件不自动回收，由用户在设置页手动清理。若上一次隔离在主库改名之后中断（主库已不存在而 `-wal`/`-shm` 原地残留），下次打开新建空库前必须先经无覆盖发布将残留侧车另行隔离并在打开报告上报（绝不交给 SQLite 静默删除；隔离失败即 fail-closed）。
- **绝不触碰 `trust_pins.json`**（Oracle #10）：隔离与重建全程不读不写信任库。

## 5. `trust_pins.json` 物理隔离与原子写

- **路径与权限**：`<app_data_dir>/trust_pins.json`，`0600`；Windows 置于用户配置目录并继承用户 ACL（实机口径见 §11）。
- **结构**（两个结构体均 `deny_unknown_fields`；`pins` 按 `peer_id` 排序以保证确定性序列化）：

```json
{ "version": 1,
  "pins": { "<peer_id 64hex>": { "peer_id": "<64hex>", "spki_hex": "<64hex>", "state": "Trusted", "mismatch_locked": false } } }
```

- **严格加载 fail-closed**：文件不存在 → 首次创建空表（经无覆盖发布）；读取上限 `MAX_TRUST_PINS_BYTES = 1,048,576`。截断、JSON 损坏、`version != 1`、超长 → `TrustPinsCorrupted` 并进入 `StoreCorruptOrUnreadable`；**严禁视作空表重建覆盖**。
- **单写**：一切读写经独立 `spawn_trust_actor`（`mpsc::channel(TRUST_QUEUE_CAPACITY = 32)`；命令 `SetPin` / `Authorize` / `Revoke`），与历史库 Actor 物理隔离。
- **更新流程**：同目录临时文件 `.trust_pins.tmp.<pid>.<seq>.<32hex 随机>`，`create_new(true)` + `0600`（`MAX_TMP_CREATE_ATTEMPTS = 4`）→ `write_all` → `sync_all` → 首次创建走 `publish_once`（无覆盖），既有文件更新走 `replace_owned_state_file()` → 任一步失败清理本次临时文件（`leftoverTempFiles = 0`）。
- **错配锁定**：先置内存 `mismatch_locked = true` 再落盘；落盘失败返回 `TrustMismatchPersistFailed`，内存保持锁定，此后即使呈交原正确公钥仍返回 `TrustMismatch`。
- **比对**：钉扎与呈交公钥均由 hex 解码为 32 B 后用钉死版本 `ring = "=0.17.14"` 的 `ring::constant_time::verify_slices_are_equal`（`DEC-022` 局部豁免 `deprecated`）比对；解码失败按不匹配处理。

## 6. 业务备份导出白名单/黑名单与导入防御（`DEC-008`）

| 分类 | 内容 |
| :--- | :--- |
| **导出白名单** | `transfer_sessions`、`transfer_items`、`chat_messages`、`app_preferences` 导出白名单键（§3.4）、`peer_aliases`（可选映射 `BTreeMap<PeerIdHex64, String>`，`DEC-025` Wave 1 同步启用，`#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]`，仅导出非空备注）、`schema_version` |
| **强制黑名单（严禁导出）** | Ed25519 私钥、身份密钥、`trust_pins.json`、Web PIN/Token（`secrets.json`）、门户 TLS 私钥、`.part`/`.part.meta`、临时文件、`peers_cache` 瞬时展示列（`display_name`/`last_seen_ms`/`last_tier`/`last_addrs_json`/`last_tcp_port`） |

- 导出文件 `gridyard-backup-<utc_ms>.json`：`{ "schema_version": 1, "exported_at_ms": "<u64s>", "transfer_sessions": [...], "transfer_items": [...], "chat_messages": [...], "app_preferences": { ... }, "peer_aliases": { ... } }`（`peer_aliases` 为空时省略）；由 Storage Actor 在一致性快照上生成。
- UI 必须以红/琥珀警示框明示：“业务备份导出仅包含历史记录、备注与偏好设置，**不包含**本机私钥、身份密钥与信任库（`trust_pins.json`）。在新设备导入后，所有设备需重新核验完整 64 位指纹并配对。”
- **导入防御**：文件上限 `MAX_BACKUP_IMPORT_BYTES = 67,108,864`（64 MiB）；`schema_version == 1`；全量经严格模型解析（未知字段拒收）；`session_id`/`peer_id`/`blake3_root` 必须是合法小写 hex；`peer_aliases` 逐项校验键为合法 64 位小写 hex、值为 `trim()` 后 UTF-8 `≤ 64 B` 且不含控制字符与 `\0`（绝不触碰 `trust_pins.json`）；`rel_path`/`final_name` 仅作历史展示，**绝不**据此写磁盘；出现敏感键名（`pin`、`token`、`secret`、`private_key`、`spki`、`pins`）即整体拒收；导入在单事务内按主键追加，冲突跳过。

## 7. `gridyard-fs-atomic` 契约（`DEC-007` / `DEC-020`）

- **隔离边界**：全仓**唯一**允许受审小范围 `unsafe`/OS FFI 的 crate，`#![deny(unsafe_op_in_unsafe_fn)]`；其余业务 crate 一律 `#![forbid(unsafe_code)]`。
- **依赖（`B2-D19` 终稿）**：`libc = "0.2.191"`（Linux/macOS）+ `windows-sys = "=0.61.2"`（Windows，钉死与 `tokio 1.54.x` 相同单一版本）；**严禁**手抄 syscall 常量或裸 `extern "C"` 声明。
- **公开 API**：

| 函数 | 语义 |
| :--- | :--- |
| `publish_once(source, destination, &mut Trace) -> Result<(), PublishError>` | 内核无覆盖原子发布；不做 exists-then-rename，不加锁 |
| `publish_with_avoidance(source, dest_dir, desired_name, &mut Trace) -> Result<PathBuf, PublishError>` | `Collision` 时按 `name (n)` 递增重试，返回最终路径 |
| `create_staging(dest_dir, desired_name) -> io::Result<(PathBuf, File)>` | `create_new(true)` 独占创建 `<目标名>.part.<rand>` |
| `publish_compat_journaled(journal, source, dest_dir, desired_name) -> Result<PathBuf, PublishError>` | 带意图日志的兼容发布模式（§7.3；原未经日志的 `publish_compat` 按 `DEC-022` 已移除，杜绝绕过崩溃恢复日志） |
| `replace_owned_state_file(app_data_dir, path, bytes) -> Result<(), StateFileError>` | 应用自有状态文件原子替换例外（§7.4） |
| `acquire_single_instance_lock(app_data_dir) -> Result<SingleInstanceLock, LockError>` | OS 级进程单实例锁（§8） |
| `probe_no_overwrite_support(dir) -> Support` | 设置页徽章探测：`Supported` \| `Unsupported` |

- `PublishError`：`Collision` / `DiskPublishUnsupportedFs` / `UnsupportedPlatform` / `Io(io::Error)` / `PublishedButSourceRetained(io::Error)`。故障注入入口仅供 `#[cfg(test)]` 与 `audit-guard` feature，不进生产构建。

### 7.1 平台原语

| 平台 | 首选原语 | 有界回退 | `DiskPublishUnsupportedFs` 条件 | 验证状态 |
| :--- | :--- | :--- | :--- | :--- |
| Linux | `libc::syscall(libc::SYS_renameat2, AT_FDCWD, src, AT_FDCWD, dst, RENAME_NOREPLACE)` | **仅** `EINVAL (22)` → `hard_link + unlink`；`ENOSYS`/权限错不降级 | 硬链亦失败（`EPERM (1)`/`EXDEV (18)`/`EINVAL (22)`/`ENOSYS (38)`/`EOPNOTSUPP (95)` 或 `ErrorKind::Unsupported`） | `P0-M2` Linux `Pass`（100/100/200）；本卡重验 |
| macOS | `libc::renamex_np(src, dst, RENAME_EXCL = 0x0004)` + `fcntl(fd, F_FULLFSYNC = 51)` | `EINVAL (22)`/`ENOTSUP (45)`/`EOPNOTSUPP (102)` → `hard_link + unlink` | 同上 | 归 `1.x`，compile-guarded（§11） |
| Windows | `windows_sys` `MoveFileExW(src, dst, 0)`（禁传 `MOVEFILE_REPLACE_EXISTING` 与 `COPY_ALLOWED`） | **仅** `ERROR_SHARING_VIOLATION (32)` 有界重试（`MAX_SHARING_RETRIES = 5`，退避 `4 ms << attempt`） | `ERROR_INVALID_FUNCTION (1)`/`ERROR_NOT_SAME_DEVICE (17)`/`ERROR_NOT_SUPPORTED (50)`/`ERROR_INVALID_PARAMETER (87)` | 归 GA，compile-guarded（§11） |

- `EEXIST`/`ERROR_FILE_EXISTS`/`ERROR_ALREADY_EXISTS` → `Collision` → `name (n)` 递增（文件保留扩展名 `report (1).pdf`；目录不加后缀 `dir (1)`），至多 `MAX_NAME_AVOID_ATTEMPTS = 64` 次，超限上报 `Collision`。
- **耐久边界**：发布前对目标文件 `sync_all`，发布后 `sync_dir(parent)`（macOS 另做 `F_FULLFSYNC`）；目录项原子可见性 **≠** 任意磁盘缓存或网络挂载下的无条件掉电耐久保证。
- **两条绝对禁令**：严禁以覆写型 `std::fs::rename()` 发布用户文件；严禁退化为进程内协作式应用锁。

### 7.2 空目录与目录条目

- 空目录经 `fs::create_dir` 独占创建（已存在即 `AlreadyExists` → `Collision` → `name (n)`，目录不加后缀），随后 `sync_dir(parent)`；成功后才允许回复 `FileVerifyAck(verified=true)`。

### 7.3 兼容发布模式（`DEC-020` ③，默认关闭）

- **开启条件**：仅当 `probe_no_overwrite_support(dir) == Unsupported` 或发布返回 `DiskPublishUnsupportedFs` 时，由用户显式开启 `compat_publish_mode`；UI 必须明示“非原子可见：复制期间其他程序可能看到不完整文件”。
- **步骤**：(1) 记意图入 `compat-publish.journal`（目标名、`.part` 路径、长度；`0600`，`record()` 强制 `MAX_JOURNAL_BYTES = 1 MiB` 写入上限）；(2) `create_new(true)` 独占创建最终文件名（冲突 → `Collision` → `name (n)`）；(3) 分块复制 `.part`（每块 1 MiB）→ `sync_all` → 关闭；(4) 删除 `.part`；(5) `sync_dir` 并经 `replace_owned_state_file()` 原子移除意图记录（`DEC-022`）。`FileVerifyAck(verified=true)` 须待步骤 (5) 全部完成后才可发出（`M3`）。
- **失败处置**：运行期出错且句柄仍由本进程持有 → 删除本次新建的半成品、保留 `.part`、返回 `Io`；**复制中途崩溃** → 启动时扫描意图日志，目标名存在且 `.part` 仍在即判定为中断，UI 告警 `CompatPublishIncomplete`，**绝不自动删除用户侧文件名**，重试递增 `name (n)`。

### 7.4 `replace_owned_state_file()` 例外 API（`DEC-020` ② / `DEC-022` ④）

- **路径校验**：目标路径规范化后必须位于 `app_data_dir` 之内（逐组件比较，拒绝 `..`、绝对路径拼接与符号链接逃逸），文件名必须恰为 `trust_pins.json`、`secrets.json`、`compat-publish.journal` 或以 `.part.meta` 结尾；否则返回 `OwnedStatePathRejected`。
- **流程**：同目录临时文件（`create_new(true)` + `0600`）→ `write_all` → `sync_all` → 原子替换 → `sync_dir(parent)`。这是全仓**唯一**允许替换式改名的位置。
- **lint/审计**：`crates/` 中 `fs::rename` 的直接调用仅允许出现在本函数内部（CI `grep` 门禁）；调用点白名单限于 `gridyard-storage`（信任库、续传元数据与 `secrets.json`）与 `gridyard-fs-atomic::compat_journal`（仅 `compat-publish.journal` 原子 `clear()`）；任何用户发布目标路径一经发现即 `BLOCKING`。

## 8. OS 级进程单实例锁（`DEC-020` ④）

- 由 `gridyard-storage` 在打开历史库与信任库**之前**获取，进程生命周期内持有；FFI 实现落在 `gridyard-fs-atomic`。
- Linux：对 `<app_data_dir>/gridyard.lock` 执行 `flock(LOCK_EX | LOCK_NB)`，`EWOULDBLOCK` 即判定已有实例；Windows：命名互斥量 `Local\GridYard-Next.SingleInstance.<hash16>`（`CreateMutexW`，`ERROR_ALREADY_EXISTS` 即已有实例；`Local\` 作用域为当前登录会话，`M9`）。两种情形均返回 `AnotherInstanceRunning`。
- 锁文件从不删除（避免删除与加锁之间的竞态）。

- Windows 以已存在的 `app_data_dir` 的规范路径为输入。统一斜杠为反斜杠，折叠大小写与末尾分隔符，等价的 verbatim 盘符或 UNC 表示须同名。`hash16` 是归一化路径 UTF-8 字节的 SHA-256 摘要前 16 位小写十六进制。激活管道与互斥量共享目录隔离口径。相同目录跨进程或进程内二开均互斥，不同目录可并行。目录缺失或无法解析须报错，禁回退到全局固定名。

## 9. 四阶段有序停机（`TaskTracker`）

全部后台任务注册至 `TaskTracker`；**禁止以 `drop(JoinHandle)` 替代显式排空与汇合**。

| 阶段 | 动作 | 超时 / 约束 | 原型收据（口径沿用） |
| :---: | :--- | :--- | :--- |
| 1 | 停止新接入：关闭监听/accept、`CancellationToken::cancel()` | 立即停止接受新连接与新命令 | `m6`：`stop_accept = 22.64 ms` |
| 2 | 网络与传输任务有界汇合：关闭失同步流、`TaskTracker::wait()` | 总预算 **≤ 2000 ms**（Oracle #10）；单传输取消 ≤ 500 ms | `M1` 0.113 ms；`M5` 1.421 / 2.829 ms；`M6` netDrain 2.21 ms |
| 3 | 存储 FIFO 排空：置停机标志 + 尾随 `Shutdown` 哨兵（`SENTINEL_ENQUEUE_TIMEOUT = 10 s`，防运行时线程死锁）→ 写完队列 → 提交 → `wal_checkpoint(TRUNCATE)` → 关闭连接 | 严禁截断已受理记录 | `m6`：500/500 条完整落盘、孤儿任务 0 |
| 4 | UI 销毁与进程退出 | 仅在阶段 2/3 收口后执行 | `stop_accept < net_drain < storage_fifo_drain < exit` 严格单调 |

## 10. 一期私钥存储

- 本机 Ed25519 私钥存 `<app_data_dir>/identity.ed25519.key`，`0600`（Unix）；Windows 置于用户目录并依赖 NTFS 用户 ACL。OS `keyring` 归 `Phase 2`（§11）。私钥与公钥指纹不进入历史库与业务备份。

## 11. 阶段归属与解锁条件表

| 事项 | 阶段归属 | 解锁条件 |
| :--- | :--- | :--- |
| `PRAGMA` 数值与 `-wal`/`-shm` 真实行为复核（`B2-D16`/`B2-D17` 签收注） | `T-010` Wave 3–4（`gridyard-storage` 集成测试） | `rusqlite` bundled 已离线就绪（Wave 1 已满足）；须含 WAL 半写、孤立 `-wal`、`-shm` 残留注入用例 |
| Windows `MoveFileExW` 与 NTFS ACL（私钥、信任库、锁）实机口径 | GA | `P0-B2` Windows 实机报告 |
| macOS `renamex_np` + `F_FULLFSYNC` 与 APFS 实机口径 | `1.x` | `P0-B3` macOS 实机报告 |
| `keyring` 存储与迁移（私钥入 OS 钥匙串） | `Phase 2` | `keyring` 离线缓存与许可审查 |
| 业务备份导入/导出 UI | `Phase 1-β`（WP-08） | npm 离线缓存就绪 + `tsc 7.0.2` 兼容性核验 |
| 隔离文件与迁移快照的自动回收策略 | GA | 参数锁定门禁；在此之前仅手动清理 |
| 门户按需启停与持久化端口接线（`DEC-026` B7） | `Phase 1-β`（Wave 2） | 默认关闭、`stop` 撤会话且 `≤500 ms` 清 `.part` 集成测试通过 |
