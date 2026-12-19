# SPEC-03 预稿：SQLite 存储、信任库隔离、业务备份、停机与原子发布

> **状态：DRAFT — PENDING PHASE 0 EXIT GATE（未解锁 docs/specs/；仅作 Phase 0 出门后审核升格预稿）**

- **依据来源**：`AGENTS.md`（§2.2–2.3、§2.5）、`docs/adr/ADR-001-architecture.md`（§1.2、§4 模块 4 & 5–9）、`docs/decisions/DECISION-REGISTER.md`（`DEC-007`/`008`）、`docs/handoffs/{T-003,T-004}-handoff.md`、`docs/handoffs/batch2-pre-readiness-brief.md`、`docs/phase0/workspace/prototypes/{m2-fs-atomic/fs-atomic,m6-trust-pins-and-storage-resilience}/src/`。
- **目标归属**：Phase 0 门禁签收且 `rusqlite` bundled 离线许可预审通过后，驱动 `crates/gridyard-storage` 与 `crates/gridyard-fs-atomic`。

---

## 1. `rusqlite` bundled + WAL + FIFO 单写 Actor

- **原型与生产诚实差异**：`m6` 原型使用仅追加 BLAKE3 帧日志 `history.wal`（魔数 `"GYW1"` + `4 B` 长度 + `32 B` BLAKE3 + JSON 载荷，`wal.rs:18,48-71`）验证 WAL 恢复与 FIFO 排空语义；**真实 `rusqlite` + `libsqlite3-sys`（bundled）尚未离线缓存与许可审查**，属 Phase 1 解锁前置项（`TBD`）。
- **并发纪律（`AGENTS.md` §2.3）**：
  - 所有历史读写通过 **Tokio Actor + 有界 `mpsc` 通道** 串行化（对齐 `m6/src/wal.rs:166` `spawn_fifo_actor`）；
  - **严禁**以巨型 `Arc<Mutex<AppState>>` 贯穿异步 IO；**严禁**跨 `.await` 持有 `std::sync::Mutex`；
  - 批写刷盘节奏：`m6` 每 `32` 条 `flush()`，停机排空时强制 `flush()` + `sync_all()` + `sync_dir(parent)`（Phase 1 SQLite 具体 `PRAGMA synchronous` 与 `busy_timeout` 标 **`TBD`**，建议 `journal_mode=WAL`、`foreign_keys=ON`）。

---

## 2. 核心表 Schema 草案、索引与迁移策略（`DRAFT / TBD`）

> 下列 DDL 仅作 Phase 1 `gridyard-storage` 启动草案；最终列类型与约束待 `rusqlite` 接入时随 `SPEC-01` 冻结。**物理隔离铁律**：SQLite 库中**严禁**存储任何 Ed25519 私钥、身份密钥、Web PIN/Token 或 `trust_pins.json` 信任锚点。

```sql
CREATE TABLE schema_migrations (
  version INTEGER PRIMARY KEY,
  applied_at_ms INTEGER NOT NULL
);

CREATE TABLE peers_cache (
  peer_id TEXT PRIMARY KEY,           -- 仅展示缓存，非信任依据！
  display_name TEXT NOT NULL,
  last_seen_ms INTEGER NOT NULL,
  last_tier TEXT                      -- Tier0Direct..Tier4Unreachable
);

CREATE TABLE transfer_sessions (
  session_id TEXT PRIMARY KEY,
  peer_id TEXT NOT NULL,
  direction TEXT NOT NULL,            -- 'send' | 'recv' | 'web_recv'
  generation INTEGER NOT NULL,
  transport_tier TEXT NOT NULL,
  terminal_state TEXT NOT NULL,       -- 仅终态或成功节点落库 (DEC-008)
  total_files INTEGER NOT NULL,
  saved_files INTEGER NOT NULL,
  failed_files INTEGER NOT NULL,
  created_at_ms INTEGER NOT NULL,
  finished_at_ms INTEGER
);

CREATE TABLE transfer_items (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id TEXT NOT NULL REFERENCES transfer_sessions(session_id),
  file_index INTEGER NOT NULL,
  rel_path TEXT NOT NULL,
  final_name TEXT,                    -- 含 name (n) 避让后名称
  size_bytes INTEGER NOT NULL,
  blake3_root TEXT,
  item_state TEXT NOT NULL,           -- 'saved' | 'failed' | 'incomplete'
  error_code TEXT,
  UNIQUE(session_id, file_index)
);

CREATE TABLE chat_messages (
  msg_id TEXT PRIMARY KEY,            -- UUID 幂等去重
  peer_id TEXT NOT NULL,
  direction TEXT NOT NULL,            -- 'send' | 'recv'
  path_tier TEXT NOT NULL,            -- 记录发送当时路径 (仅直连)
  delivery_state TEXT NOT NULL,       -- 'sent' (绝不虚报已读)
  body TEXT NOT NULL,
  utc_ms INTEGER NOT NULL
);

CREATE TABLE app_preferences (
  key TEXT PRIMARY KEY,
  value_json TEXT NOT NULL
);
```

- **建议索引**：`idx_items_session(session_id, file_index)`、`idx_chat_peer_time(peer_id, utc_ms)`、`idx_sessions_peer_time(peer_id, created_at_ms)`。
- **事务边界与 `DEC-008` 口径**：
  - **成功才落库**：未获发送成功写出或对端保存终态前，不虚造完成历史；聊天发送失败仅留 UI 失败态不落库（`ADR-001` §1.2）。
  - 单文件发布成功与会话终态各走独立短事务；`transfer_items` 更新不回滚已完成兄弟项。
- **Schema 迁移策略**：启动时在单事务内按 `user_version` / `schema_migrations` 严格前向递增；每次高版本迁移前对 SQLite 库执行不含秘密的本地快照备份（失败则中止迁移，绝不静默丢表）。

---

## 3. 损坏库隔离命名与自动重建（`T-003` §8 #7）

- **隔离命名规则**（`m6/src/wal.rs:88-105` `quarantine_corrupt_wal`）：
  - 格式：**`<base_name>.corrupt.<ts_ms>.<seq>`**（毫秒时间戳 + 原子递增序号 `CORRUPT_BACKUP_SEQ`）。
  - 调用 `fs_atomic::publish_once(path, &backup, Mode::Kernel, &mut trace)` 隔离旧损坏文件，遇 `Collision` 递增重试至多 `MAX_CORRUPT_BACKUP_ATTEMPTS = 1024` 次，**绝不覆盖历史损坏备份**。
- **`T-004` 实测收据**：同毫秒双损坏生成 `.1797621565555.0` 与 `.1797621565555.1`（`distinctBackups=true`），随后重建可写空库；`trust_pins.json` SHA-256（`T-003` `e97d0e8f...`）与 `0600` 权限 100% 不变。
- **待冻结（`TBD`）**：真实 SQLite 损坏时连带 `-wal` / `-shm` 副文件的一致隔离命名与回收策略。

---

## 4. `trust_pins.json` 物理隔离与原子写

- **物理隔离**：与 SQLite 历史库分文件存放，即使历史库损坏或被重置，仍可继续与已信任设备安全收发。
- **数据结构**（`m6/src/trust.rs:82-93`）：
  - `PinFileSchema { version: u32 (=1), pins: BTreeMap<String, PinEntry> }`
  - `PinEntry { peer_id: String, spki_hex: String, state: TrustState, mismatch_locked: bool }`
- **单写原子更新流程**（`m6/src/trust.rs:115-209`，`T-003` §8 #6）：
  1. 一切读写串行经 `spawn_trust_actor`（`mpsc::Receiver<TrustCmd>`：`SetPin` / `Authorize`）；
  2. 临时文件命名为 `.trust_pins.tmp.<pid>.<seq>.<16B_rand_hex>`，使用 `OpenOptions::create_new(true).mode(0o600)` 独占创建（`MAX_TMP_CREATE_ATTEMPTS = 4`），绝不预删已有路径；
  3. `write_all` → `sync_all` → `drop(file)`；
  4. **初次创建**走 `fs_atomic::publish_once(..., Mode::Kernel)`；**内部既有状态覆盖更新**走 `fs::rename(&tmp, path)` + `sync_dir(parent)`（注：此例外仅限单写内部状态文件，用户接收文件**严禁**覆写型 `rename`！）；
  5. 任一步失败立即清理本次临时文件（`leftoverTempFiles=0`）；若发生在错配锁定写入期间，内存维持 `mismatch_locked=true` 并返回 `MismatchPersistFailed`。
- **严格加载 fail-closed**：文件截断、JSON 损坏或 `version != 1` 均返回 `TrustPinsCorrupted`，严禁视作空表重建覆盖。
- **密钥存储（`ADR-001` §4 模块 5–9）**：本机 Ed25519 私钥优先存入 OS `keyring`（三端钥匙串）；无头环境降级 `0600` 权限独立文件（Windows NTFS ACL 契约待 `P0-B2` 实机，标 **`TBD`**）。

---

## 5. 业务备份导出白名单 / 黑名单（`DEC-008`）

| 分类 | 包含 / 排除项 | 安全说明 |
| :--- | :--- | :--- |
| **导出白名单** | `transfer_sessions`、`transfer_items`、`chat_messages`、非敏感 `app_preferences`、`schema_version` | `P0-M6` 独立审计仅产 `business_backup.json`（`12` 条记录，`secretsFound=0`） |
| **强制黑名单（严禁导出）** | Ed25519 私钥、设备身份密钥、`trust_pins.json`、Web 门户 PIN/Token（`secrets.json`）、本地 TLS 自签私钥、`.part`/`.part.meta`、临时文件 | UI 须以红/琥珀警示框明示：“导入后所有设备需重新核验完整 64 位指纹并配对” |

- **导入防御**：导入文件必须经 Schema 版本与大小上限校验，仅允许导入白名单字段，未知敏感键直接拒收。

---

## 6. 四阶段有序停机协议（`TaskTracker`）

严格遵循 `AGENTS.md` §2.3：**禁止以 `drop(JoinHandle)` 替代显式排空与汇合**；全部后台任务注册至 `TaskTracker`。

| 阶段 | 动作 | 超时 / 约束 | 实测收据 |
| :---: | :--- | :--- | :--- |
| **1** | **停止新接入**：关闭监听/accept、`CancellationToken::cancel()` | 立即停止接受新连接与新命令 | `m6`: `stop_accept = 22.64 ms` |
| **2** | **网络/传输任务有界汇合**：关闭失同步流、`TaskTracker::wait()` | 预算 **`≤2000 ms`**（Oracle #10）；单传输取消 `≤500 ms`（`M1`） | `M1`: `0.113 ms`；`M5`: `1.421 / 2.829 ms`；`M6`: `netDrain = 2.21 ms`（`T-003`）/ `3.26 ms`（`T-004`）/ `1.189 ms`（`M10`） |
| **3** | **存储 FIFO 队列排空**：关闭 `mpsc::Sender`、写完队列、`flush`+`sync_all`+`sync_dir` | 严禁截断已受理成功记录 | `m6`: `500/500` 条完整落盘、`independentWalFrameCount=500`、`orphanNet/StorageTasks=0` |
| **4** | **UI 销毁与进程退出** | 仅在阶段 2/3 收口后执行 | `m6`: `stop_accept < net_drain < storage_fifo_drain < exit` 严格单调 |

---

## 7. 跨平台 `gridyard-fs-atomic` 契约摘要

- **隔离边界**：全仓**唯一**允许受审小范围 `unsafe`/OS FFI 的 crate（`#![deny(unsafe_op_in_unsafe_fn)]`）；其余所有业务 crate 声明 **`#![forbid(unsafe_code)]`**。
- **暂存文件创建**：接收未完成文件一律使用 `OpenOptions::create_new(true)` 独占创建 `<目标名>.part.<rand>`（对齐 `m5` `StagingPaths` 私有 `0700`/`0600` 暂存目录）。

| 平台 | 首选无覆盖原子原语 | 有界回退 / 重试条件 | 不支持文件系统行为 | 实机验证状态 |
| :--- | :--- | :--- | :--- | :--- |
| **Linux** | `renameat2(AT_FDCWD, src, AT_FDCWD, dst, RENAME_NOREPLACE=1)` | **仅** `EINVAL (22)` 时尝试 `hard_link + unlink`（`ENOSYS`/权限错不降级） | `EPERM(1)/EXDEV(18)/EINVAL(22)/ENOSYS(38)/EOPNOTSUPP(95)` → **`DiskPublishUnsupportedFs`** | `Pass`（`P0-M2` 100/100/200，1800 产物 `144,179,200 B`） |
| **macOS** | `fcntl(fd, F_FULLFSYNC=51)` + `renamex_np(src, dst, RENAME_EXCL=0x0004)` | `EINVAL(22)/ENOTSUP(45)/EOPNOTSUPP(102)` 时尝试 `hard_link + unlink` | 同上含 `EOPNOTSUPP(102)` / `ENOSYS(78)` → **`DiskPublishUnsupportedFs`** | `Blocked`（缺 macOS 实机） |
| **Windows** | `MoveFileExW(src, dst, 0)`（禁传 `MOVEFILE_REPLACE_EXISTING` 与 `COPY_ALLOWED`） | **仅** `ERROR_SHARING_VIOLATION (32)` 做有界退避重试（`MAX_SHARING_RETRIES=5`，`4 ms << attempt`） | `INVALID_FUNCTION(1)/NOT_SAME_DEVICE(17)/NOT_SUPPORTED(50)/INVALID_PARAMETER(87)` → **`DiskPublishUnsupportedFs`** | `Blocked`（缺 Win 实机） |

- **同名避让与耐久边界**：返回 `Collision` 时按 `name (n)`（文件保留扩展名、目录不加后缀）递增重试至多 `64` 次；硬链成功但源 `unlink` 失败返回 `PublishedButSourceRetained`（保留目标绝不删）。**显式声明**：目录项原子可见性 ≠ 任意磁盘缓存/网络挂载下的无条件断电耐久保证。

---

## 8. `TBD / 待冻结` 清单
1. 离线缓存 `rusqlite` + `libsqlite3-sys` bundled 版本，完成 SQLite 公有领域/许可核验、`deny.toml` 与 SBOM 更新。
2. 冻结 SQLite `PRAGMA` 参数（`synchronous`、`busy_timeout`、`wal_autocheckpoint`）、`-wal`/`-shm` 损坏联动隔离细节与 `app_preferences` 键清单。
3. 冻结 `keyring` crate 版本与 Windows NTFS ACL / macOS Keychain 实机验证口径；确认 `gridyard-fs-atomic` 最终采用直接 FFI 还是 `rustix` 封装。
