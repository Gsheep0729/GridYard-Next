// SPDX-License-Identifier: MIT OR Apache-2.0
//! DDL 定稿、迁移策略与 PRAGMA（`03` §1、§3.2–§3.3）。
//!
//! - [`MIGRATIONS`] 为常量表；`PRAGMA user_version` 必须等于 `schema_migrations` 的最大 `version`。
//! - 启动：`user_version == 0` 且库为空 → 单事务应用全部迁移；`user_version < 最新` → 严格前向、
//!   逐版本一事务，迁移前 `VACUUM INTO` 快照 `gridyard.db.migrate-snapshot.v<from>.<ts_ms>`。
//! - 5 项 PRAGMA 按序执行并读回断言（`B2-D16`），任一不符即 fail-closed。
//! - `u64 → INTEGER` 一律 `i64::try_from` 校验（`03` §3.1）。

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

use crate::error::{CorruptReason, StorageError};
use crate::util::{now_ms, restrict_to_owner, sync_dir};

/// 规格 `journal_mode` 读回值（SQLite 以小写返回）。
pub const SPEC_JOURNAL_MODE: &str = "wal";
/// 规格 `synchronous`（`FULL`）。
pub const SPEC_SYNCHRONOUS: i64 = 2;
/// 规格 `foreign_keys`（`ON`）。
pub const SPEC_FOREIGN_KEYS: i64 = 1;
/// 规格 `busy_timeout`（毫秒）。
pub const SPEC_BUSY_TIMEOUT_MS: i64 = 5000;
/// 规格 `wal_autocheckpoint`（页）。
pub const SPEC_WAL_AUTOCHECKPOINT_PAGES: i64 = 1000;

/// 5 项 PRAGMA 的读回值。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PragmaSnapshot {
    /// `journal_mode`（持久，写入库头）。
    pub journal_mode: String,
    /// `synchronous`（每连接；`FULL = 2`）。
    pub synchronous: i64,
    /// `foreign_keys`（每连接；`ON = 1`）。
    pub foreign_keys: i64,
    /// `busy_timeout`（每连接，毫秒）。
    pub busy_timeout_ms: i64,
    /// `wal_autocheckpoint`（每连接，页数）。
    pub wal_autocheckpoint_pages: i64,
}

impl PragmaSnapshot {
    /// 是否与 `03` §1 规格表逐一相等。
    #[must_use]
    pub fn matches_spec(&self) -> bool {
        self.journal_mode == SPEC_JOURNAL_MODE
            && self.synchronous == SPEC_SYNCHRONOUS
            && self.foreign_keys == SPEC_FOREIGN_KEYS
            && self.busy_timeout_ms == SPEC_BUSY_TIMEOUT_MS
            && self.wal_autocheckpoint_pages == SPEC_WAL_AUTOCHECKPOINT_PAGES
    }

    /// 不含路径的读回值说明（供打开报告）。
    #[must_use]
    pub fn describe(&self) -> String {
        format!(
            "journal_mode={:?} synchronous={} foreign_keys={} busy_timeout={} wal_autocheckpoint={}",
            self.journal_mode,
            self.synchronous,
            self.foreign_keys,
            self.busy_timeout_ms,
            self.wal_autocheckpoint_pages
        )
    }
}

/// 迁移 `v1`：核心表 DDL 定稿（`03` §3.2，逐字取自冻结规格，仅去掉行尾注释）。
const V1_DDL: &str = "
CREATE TABLE schema_migrations (
  version       INTEGER PRIMARY KEY,
  applied_at_ms INTEGER NOT NULL
);
CREATE TABLE peers_cache (
  peer_id      TEXT PRIMARY KEY,
  display_name TEXT NOT NULL,
  last_seen_ms INTEGER NOT NULL,
  last_tier    TEXT CHECK (last_tier IN ('Tier0Direct','Tier1HolePunch','Tier2PeerRelay','Tier3ServerRelay','Tier4Unreachable'))
);
CREATE TABLE transfer_sessions (
  session_id     TEXT PRIMARY KEY,
  peer_id        TEXT,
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
  final_name  TEXT,
  size_bytes  INTEGER NOT NULL CHECK (size_bytes >= 0),
  blake3_root TEXT,
  item_state  TEXT NOT NULL CHECK (item_state IN ('saved','failed','incomplete')),
  error_code  TEXT,
  UNIQUE(session_id, file_index)
);
CREATE TABLE chat_messages (
  msg_id         TEXT PRIMARY KEY,
  peer_id        TEXT NOT NULL,
  direction      TEXT NOT NULL CHECK (direction IN ('send','recv')),
  path_tier      TEXT NOT NULL CHECK (path_tier IN ('Tier0Direct','Tier1HolePunch','Tier2PeerRelay','Tier3ServerRelay')),
  delivery_state TEXT NOT NULL CHECK (delivery_state IN ('sent','delivered')),
  body           TEXT NOT NULL,
  utc_ms         INTEGER NOT NULL
);
CREATE TABLE app_preferences (
  key        TEXT PRIMARY KEY,
  value_json TEXT NOT NULL
);
CREATE INDEX idx_chat_peer_time ON chat_messages(peer_id, utc_ms);
CREATE INDEX idx_sessions_peer_time ON transfer_sessions(peer_id, created_at_ms);
";

/// 迁移 `v2`：`peers_cache` 无损新增备注、最近地址与最近端口三列（`03` §3.2，`DEC-025`）。
const V2_DDL: &str = "
ALTER TABLE peers_cache ADD COLUMN alias TEXT CHECK (alias IS NULL OR length(CAST(alias AS BLOB)) <= 64);
ALTER TABLE peers_cache ADD COLUMN last_addrs_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE peers_cache ADD COLUMN last_tcp_port INTEGER CHECK (last_tcp_port IS NULL OR (last_tcp_port BETWEEN 1 AND 65535));
";

/// 迁移常量表（`03` §3.3）：`(version, sql)`，版本严格递增。
pub const MIGRATIONS: &[(u32, &str)] = &[(1, V1_DDL), (2, V2_DDL)];

/// 最新迁移版本（取自 [`MIGRATIONS`] 末项）。
pub const LATEST_SCHEMA_VERSION: u32 = MIGRATIONS[MIGRATIONS.len() - 1].0;

/// `v1` 应存在的全部表（启动一致性校验）。
const EXPECTED_TABLES: [&str; 6] = [
    "schema_migrations",
    "peers_cache",
    "transfer_sessions",
    "transfer_items",
    "chat_messages",
    "app_preferences",
];

/// 迁移前快照文件名前缀；完整名为 `gridyard.db.migrate-snapshot.v<from>.<ts_ms>`。
const SNAPSHOT_PREFIX: &str = "gridyard.db.migrate-snapshot.v";

/// 迁移推进结果（打开报告用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BringUp {
    /// 空库：单事务应用全部迁移。
    Fresh,
    /// 既有库前向迁移；`snapshots` 为迁移前快照的文件名（每次推进至多一个）。
    Migrated {
        /// 迁移前快照文件名。
        snapshots: Vec<String>,
    },
    /// 已是最新版本，仅做一致性校验。
    UpToDate,
}

/// 迁移推进失败：可隔离的损坏，或不可隔离的失败（`03` §4 触发集之外的错误）。
#[derive(Debug)]
pub(crate) enum BringUpError {
    /// 数据库自身损坏或不一致（`03` §4 触发「迁移失败」）。
    Corrupt {
        /// 触发原因。
        reason: CorruptReason,
        /// 不含路径的说明。
        detail: String,
    },
    /// 环境类失败（磁盘满、权限、I/O、快照目标已存在等）：按规范码上报，但不上报隔离。
    Failed(StorageError),
}

/// 读回 5 项 PRAGMA（`journal_mode` 以小写返回）。
pub(crate) fn read_pragmas(connection: &Connection) -> rusqlite::Result<PragmaSnapshot> {
    let journal_mode: String =
        connection.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
    Ok(PragmaSnapshot {
        journal_mode: journal_mode.to_ascii_lowercase(),
        synchronous: connection.pragma_query_value(None, "synchronous", |row| row.get(0))?,
        foreign_keys: connection.pragma_query_value(None, "foreign_keys", |row| row.get(0))?,
        busy_timeout_ms: connection.pragma_query_value(None, "busy_timeout", |row| row.get(0))?,
        wal_autocheckpoint_pages: connection.pragma_query_value(
            None,
            "wal_autocheckpoint",
            |row| row.get(0),
        )?,
    })
}

/// 读写连接：按规格表顺序执行 `journal_mode = WAL` 与其余 4 项。
pub(crate) fn apply_writable_pragmas(connection: &Connection) -> rusqlite::Result<()> {
    connection.pragma_update(None, "journal_mode", "WAL")?;
    apply_per_connection_pragmas(connection)
}

/// 每连接生效的 4 项 PRAGMA（只读降级连接同样可以设置）。
pub(crate) fn apply_per_connection_pragmas(connection: &Connection) -> rusqlite::Result<()> {
    connection.pragma_update(None, "synchronous", "FULL")?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    connection.pragma_update(None, "busy_timeout", SPEC_BUSY_TIMEOUT_MS)?;
    connection.pragma_update(None, "wal_autocheckpoint", SPEC_WAL_AUTOCHECKPOINT_PAGES)?;
    Ok(())
}

/// `PRAGMA user_version`（原始 `i64`）。
pub(crate) fn read_user_version(connection: &Connection) -> rusqlite::Result<i64> {
    connection.pragma_query_value(None, "user_version", |row| row.get(0))
}

/// `PRAGMA quick_check` 首行文本（健康库为 `ok`；截断到 512 字符，不含路径）。
pub(crate) fn quick_check(connection: &Connection) -> rusqlite::Result<String> {
    let text: String = connection.pragma_query_value(None, "quick_check", |row| row.get(0))?;
    Ok(text.chars().take(512).collect())
}

/// `schema_migrations` 的 `(最小版本, 最大版本, 行数)`；表不存在时为 `None`。
pub(crate) fn schema_migrations_summary(
    connection: &Connection,
) -> rusqlite::Result<Option<(i64, i64, i64)>> {
    connection
        .query_row(
            "SELECT MIN(version), MAX(version), COUNT(*) FROM schema_migrations",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
}

/// `sqlite_master` 中用户对象（表、索引、视图、触发器）的数量。
pub(crate) fn user_object_count(connection: &Connection) -> rusqlite::Result<i64> {
    connection.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'",
        [],
        |row| row.get(0),
    )
}

/// [`EXPECTED_TABLES`] 是否全部存在。
pub(crate) fn expected_tables_present(connection: &Connection) -> rusqlite::Result<bool> {
    for table in EXPECTED_TABLES {
        if !connection.table_exists(None, table)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// 把库推进到 [`LATEST_SCHEMA_VERSION`] 并校验版本一致性。
pub(crate) fn bring_up_to_date(
    connection: &mut Connection,
    dir: &Path,
    user_version: u32,
) -> Result<BringUp, BringUpError> {
    let outcome = if user_version > LATEST_SCHEMA_VERSION {
        return Err(BringUpError::Corrupt {
            reason: CorruptReason::SchemaInconsistent,
            detail: "newer user_version must be opened read-only".to_owned(),
        });
    } else if user_version == LATEST_SCHEMA_VERSION {
        BringUp::UpToDate
    } else if user_version == 0 {
        let objects = user_object_count(connection).map_err(classify)?;
        if objects != 0 {
            return Err(BringUpError::Corrupt {
                reason: CorruptReason::SchemaInconsistent,
                detail: format!(
                    "user_version is 0 but the database holds {objects} schema objects"
                ),
            });
        }
        run_migrations(connection, MIGRATIONS, 0, &mut |_, _| Ok(())).map_err(bring_up_error)?;
        BringUp::Fresh
    } else {
        let mut snapshots = Vec::new();
        run_migrations(
            connection,
            MIGRATIONS,
            user_version,
            &mut |connection, from| {
                snapshots.push(snapshot(connection, dir, from)?);
                Ok(())
            },
        )
        .map_err(bring_up_error)?;
        BringUp::Migrated { snapshots }
    };
    verify_up_to_date(connection).map_err(|detail| BringUpError::Corrupt {
        reason: CorruptReason::SchemaInconsistent,
        detail,
    })?;
    Ok(outcome)
}

/// 校验 `user_version == schema_migrations 最大版本 == 最新版本`，且全部期望表存在。
pub(crate) fn verify_up_to_date(connection: &Connection) -> Result<(), String> {
    let user_version = read_user_version(connection).map_err(|error| error.to_string())?;
    if user_version != i64::from(LATEST_SCHEMA_VERSION) {
        return Err(format!("user_version is {user_version} after migration"));
    }
    let summary = schema_migrations_summary(connection).map_err(|error| error.to_string())?;
    let expected = Some((
        1,
        i64::from(LATEST_SCHEMA_VERSION),
        i64::from(LATEST_SCHEMA_VERSION),
    ));
    if summary != expected {
        return Err(format!(
            "schema_migrations summary is {summary:?}, expected {expected:?}"
        ));
    }
    if !expected_tables_present(connection).map_err(|error| error.to_string())? {
        return Err("expected tables are missing".to_owned());
    }
    let mut statement = connection
        .prepare("PRAGMA table_info(peers_cache)")
        .map_err(|error| error.to_string())?;
    let columns: Vec<String> = statement
        .query_map([], |row| row.get(1))
        .map_err(|error| error.to_string())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|error| error.to_string())?;
    for required in ["alias", "last_addrs_json", "last_tcp_port"] {
        if !columns.iter().any(|column| column == required) {
            return Err(format!("peers_cache missing v2 column {required}"));
        }
    }
    Ok(())
}

/// 迁移失败的两类来源。
#[derive(Debug)]
pub(crate) enum MigrationFailure {
    /// 迁移前快照失败（含环境类失败；规范码恒为 `HistoryStoreCorrupt`）。
    Snapshot(StorageError),
    /// 迁移 SQL 执行失败。
    Apply(rusqlite::Error),
}

/// 迁移引擎（与具体迁移表无关，供合成迁移表的测试复用）。
///
/// - `from == 0`：单事务内应用 `migrations` 全部条目；
/// - `0 < from < 最新`：先调用一次 `snapshot(&Connection, from)`，再严格前向、逐版本一事务；
/// - `from >= 最新`：无事可做，也不调用 `snapshot`。
///
/// 每个事务内：执行该版本 SQL → 写 `schema_migrations` → `PRAGMA user_version = v`，提交后才算完成；
/// 任一版本失败即停在该版本之前，绝不静默丢表。`snapshot` 收到的连接此刻不在任何事务中。
pub(crate) fn run_migrations(
    connection: &mut Connection,
    migrations: &[(u32, &str)],
    from: u32,
    snapshot: &mut dyn FnMut(&Connection, u32) -> Result<(), StorageError>,
) -> Result<(), MigrationFailure> {
    let Some(&(latest, _)) = migrations.last() else {
        return Ok(());
    };
    if from >= latest {
        return Ok(());
    }
    let pending: Vec<(u32, &str)> = migrations
        .iter()
        .copied()
        .filter(|(version, _)| *version > from)
        .collect();
    if from == 0 {
        let transaction = begin(connection)?;
        for (version, sql) in &pending {
            apply_one(&transaction, *version, sql)?;
        }
        transaction
            .pragma_update(None, "user_version", latest)
            .map_err(MigrationFailure::Apply)?;
        return transaction.commit().map_err(MigrationFailure::Apply);
    }
    snapshot(connection, from).map_err(MigrationFailure::Snapshot)?;
    for (version, sql) in pending {
        let transaction = begin(connection)?;
        apply_one(&transaction, version, sql)?;
        transaction
            .pragma_update(None, "user_version", version)
            .map_err(MigrationFailure::Apply)?;
        transaction.commit().map_err(MigrationFailure::Apply)?;
    }
    Ok(())
}

fn begin(connection: &mut Connection) -> Result<rusqlite::Transaction<'_>, MigrationFailure> {
    connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(MigrationFailure::Apply)
}

fn apply_one(
    transaction: &rusqlite::Transaction<'_>,
    version: u32,
    sql: &str,
) -> Result<(), MigrationFailure> {
    transaction
        .execute_batch(sql)
        .map_err(MigrationFailure::Apply)?;
    transaction
        .execute(
            "INSERT INTO schema_migrations (version, applied_at_ms) VALUES (?1, ?2)",
            rusqlite::params![
                i64::from(version),
                i64::try_from(now_ms()).unwrap_or(i64::MAX)
            ],
        )
        .map_err(MigrationFailure::Apply)?;
    Ok(())
}

/// 迁移前快照文件名（`03` §3.3）。
#[must_use]
pub(crate) fn snapshot_file_name(from: u32, ts_ms: u64) -> String {
    format!("{SNAPSHOT_PREFIX}{from}.{ts_ms}")
}

/// 迁移前快照：`VACUUM INTO <dir>/gridyard.db.migrate-snapshot.v<from>.<ts_ms>`。目标已存在即失败，
/// 绝不覆盖；任何失败都是 `HistoryStoreCorrupt(SnapshotFailed)`。返回快照文件名。
pub(crate) fn snapshot(
    connection: &Connection,
    dir: &Path,
    from: u32,
) -> Result<String, StorageError> {
    let snapshot_failed = || StorageError::HistoryStoreCorrupt {
        reason: CorruptReason::SnapshotFailed,
    };
    let name = snapshot_file_name(from, now_ms());
    let path = dir.join(&name);
    let target = path.to_str().ok_or_else(snapshot_failed)?.to_owned();
    connection
        .execute("VACUUM INTO ?1", [target])
        .map_err(|_| snapshot_failed())?;
    restrict_to_owner(&path);
    sync_dir(dir).map_err(|_| snapshot_failed())?;
    Ok(name)
}

/// 迁移失败归类：数据库自身的问题（损坏、SQL 错误、约束、结构不符）才是 `03` §4 的「迁移失败」
/// 触发；磁盘满、权限、I/O 等环境错误不隔离。
fn classify(error: rusqlite::Error) -> BringUpError {
    use rusqlite::ErrorCode;
    match error.sqlite_error_code() {
        Some(
            ErrorCode::DatabaseCorrupt
            | ErrorCode::NotADatabase
            | ErrorCode::Unknown
            | ErrorCode::ConstraintViolation
            | ErrorCode::SchemaChanged
            | ErrorCode::TypeMismatch,
        ) => BringUpError::Corrupt {
            reason: CorruptReason::MigrationFailed,
            detail: error.to_string().chars().take(512).collect(),
        },
        _ => BringUpError::Failed(error.into()),
    }
}

/// 把 [`MigrationFailure`] 归类为 [`BringUpError`]。
pub(crate) fn bring_up_error(failure: MigrationFailure) -> BringUpError {
    match failure {
        MigrationFailure::Snapshot(error) => BringUpError::Failed(error),
        MigrationFailure::Apply(error) => classify(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::DB_FILE_NAME;

    fn temp_dir(tag: &str) -> crate::util::test_support::TestDir {
        crate::util::test_support::TestDir::new("schema", tag).unwrap()
    }

    fn open(path: &Path) -> Connection {
        let connection = Connection::open(path).unwrap();
        apply_writable_pragmas(&connection).unwrap();
        connection
    }

    const SESSION_INSERT: &str = "INSERT INTO transfer_sessions (session_id, peer_id, direction, \
         generation, transport_tier, terminal_state, total_files, saved_files, failed_files, \
         created_at_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, 0, 0)";

    #[test]
    fn ddl_applies_and_every_check_constraint_is_enforced_on_bundled_sqlite() {
        let mut connection = Connection::open_in_memory().unwrap();
        run_migrations(&mut connection, MIGRATIONS, 0, &mut |_, _| Ok(())).unwrap();
        assert_eq!(LATEST_SCHEMA_VERSION, 2);
        assert_eq!(read_user_version(&connection).unwrap(), 2);
        verify_up_to_date(&connection).unwrap();
        assert!(expected_tables_present(&connection).unwrap());
        assert_eq!(
            user_object_count(&connection).unwrap(),
            i64::try_from(EXPECTED_TABLES.len()).unwrap() + 2
        );

        // 全部合法取值
        let some = |text: &str| Some(text.to_owned());
        let none: Option<String> = None;
        for tier in [
            "Tier0Direct",
            "Tier1HolePunch",
            "Tier2PeerRelay",
            "Tier3ServerRelay",
            "WebPortal",
        ] {
            connection
                .execute(
                    SESSION_INSERT,
                    rusqlite::params![tier, some("p"), "send", 1, tier, "Failed", 0],
                )
                .unwrap();
        }
        for state in ["PeerSaved", "Cancelled", "Rejected", "Failed"] {
            connection
                .execute(
                    SESSION_INSERT,
                    rusqlite::params![state, some("p"), "recv", 1, "Tier0Direct", state, 0],
                )
                .unwrap();
        }
        connection
            .execute(
                SESSION_INSERT,
                rusqlite::params!["web", none, "web_recv", 1, "WebPortal", "PeerSaved", 1],
            )
            .unwrap();
        for (index, item_state) in ["saved", "failed", "incomplete"].into_iter().enumerate() {
            connection
                .execute(
                    "INSERT INTO transfer_items (session_id, file_index, rel_path, size_bytes, item_state) \
                     VALUES ('web', ?1, 'a/b', 0, ?2)",
                    rusqlite::params![index as i64, item_state],
                )
                .unwrap();
        }
        for path_tier in [
            "Tier0Direct",
            "Tier1HolePunch",
            "Tier2PeerRelay",
            "Tier3ServerRelay",
        ] {
            for delivery in ["sent", "delivered"] {
                connection
                    .execute(
                        "INSERT INTO chat_messages (msg_id, peer_id, direction, path_tier, delivery_state, body, utc_ms) \
                         VALUES (?1, 'p', 'recv', ?2, ?3, '', 0)",
                        rusqlite::params![format!("{path_tier}-{delivery}"), path_tier, delivery],
                    )
                    .unwrap();
            }
        }
        for tier in [
            "Tier0Direct",
            "Tier1HolePunch",
            "Tier2PeerRelay",
            "Tier3ServerRelay",
            "Tier4Unreachable",
        ] {
            connection
                .execute(
                    "INSERT INTO peers_cache (peer_id, display_name, last_seen_ms, last_tier) VALUES (?1, 'n', 0, ?2)",
                    rusqlite::params![tier, tier],
                )
                .unwrap();
        }
        connection
            .execute("INSERT INTO peers_cache (peer_id, display_name, last_seen_ms) VALUES ('none', 'n', 0)", [])
            .unwrap();

        // 违约取值一律被 CHECK / FK 拒绝
        let rejected =
            |sql: &str, params: &[&dyn rusqlite::ToSql]| connection.execute(sql, params).is_err();
        assert!(rejected(
            SESSION_INSERT,
            &[
                &"x1",
                &some("p"),
                &"sideways",
                &1,
                &"Tier0Direct",
                &"Failed",
                &0
            ]
        ));
        assert!(rejected(
            SESSION_INSERT,
            &[
                &"x2",
                &some("p"),
                &"send",
                &0,
                &"Tier0Direct",
                &"Failed",
                &0
            ]
        ));
        assert!(rejected(
            SESSION_INSERT,
            &[&"x3", &some("p"), &"send", &1, &"Tier9Magic", &"Failed", &0]
        ));
        assert!(rejected(
            SESSION_INSERT,
            &[&"x4", &some("p"), &"send", &1, &"Tier0Direct", &"Done", &0]
        ));
        assert!(rejected(
            SESSION_INSERT,
            &[
                &"x5",
                &some("p"),
                &"send",
                &1,
                &"Tier0Direct",
                &"Failed",
                &-1
            ]
        ));
        assert!(rejected(
            SESSION_INSERT,
            &[&"x6", &none, &"send", &1, &"Tier0Direct", &"Failed", &0]
        ));
        assert!(rejected(
            SESSION_INSERT,
            &[
                &"x7",
                &some("p"),
                &"web_recv",
                &1,
                &"WebPortal",
                &"Failed",
                &0
            ]
        ));
        const ITEM_INSERT: &str = "INSERT INTO transfer_items (session_id, file_index, rel_path, size_bytes, item_state) \
             VALUES (?1, ?2, 'a', ?3, ?4)";
        assert!(rejected(
            ITEM_INSERT,
            &[&"missing-session", &0, &0, &"saved"]
        ));
        assert!(rejected(ITEM_INSERT, &[&"web", &-1, &0, &"saved"]));
        assert!(rejected(ITEM_INSERT, &[&"web", &9, &-1, &"saved"]));
        assert!(rejected(ITEM_INSERT, &[&"web", &9, &0, &"reading"]));
        assert!(rejected(ITEM_INSERT, &[&"web", &0, &0, &"saved"]));
        const CHAT_INSERT: &str = "INSERT INTO chat_messages (msg_id, peer_id, direction, path_tier, delivery_state, body, utc_ms) \
             VALUES ('m', 'p', ?1, ?2, ?3, '', 0)";
        assert!(rejected(
            CHAT_INSERT,
            &[&"web_recv", &"Tier0Direct", &"sent"]
        ));
        assert!(rejected(CHAT_INSERT, &[&"send", &"WebPortal", &"sent"]));
        assert!(rejected(CHAT_INSERT, &[&"send", &"Tier0Direct", &"read"]));
        assert!(rejected(
            "INSERT INTO peers_cache (peer_id, display_name, last_seen_ms, last_tier) VALUES ('c', 'n', 0, ?1)",
            &[&"WebPortal"]
        ));
        assert!(rejected(
            "DELETE FROM transfer_sessions WHERE session_id = 'web'",
            &[]
        ));
        assert!(rejected(
            "INSERT INTO peers_cache (peer_id, display_name, last_seen_ms, alias) VALUES ('a65', 'n', 0, ?1)",
            &[&"a".repeat(65)]
        ));
        assert!(rejected(
            "INSERT INTO peers_cache (peer_id, display_name, last_seen_ms, last_tcp_port) VALUES ('p0', 'n', 0, 0)",
            &[]
        ));
        assert!(rejected(
            "INSERT INTO peers_cache (peer_id, display_name, last_seen_ms, last_tcp_port) VALUES ('p65536', 'n', 0, 65536)",
            &[]
        ));
        connection
            .execute(
                "INSERT INTO peers_cache (peer_id, display_name, last_seen_ms, alias, last_addrs_json, last_tcp_port) VALUES ('okv2', 'n', 1, ?1, '[\"192.168.1.10\"]', 35200)",
                rusqlite::params!["a".repeat(64)],
            )
            .unwrap();
    }

    #[test]
    fn forward_migration_snapshots_once_and_is_per_version_transactional() {
        let dir = temp_dir("forward");
        let mut connection = open(&dir.join(DB_FILE_NAME));

        // 构造一个停留在 v1 的库（合成迁移表）
        run_migrations(&mut connection, &[(1, "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at_ms INTEGER NOT NULL); CREATE TABLE a(x)")], 0, &mut |_, _| Ok(())).unwrap();
        connection.execute("INSERT INTO a VALUES (11)", []).unwrap();
        assert_eq!(read_user_version(&connection).unwrap(), 1);

        // 1 → 3：只在迁移前做一次快照（from = 1）
        let table = [
            (
                1,
                "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at_ms INTEGER NOT NULL); CREATE TABLE a(x)",
            ),
            (2, "ALTER TABLE a ADD COLUMN y"),
            (3, "CREATE TABLE b(z)"),
        ];
        let mut snapshots = Vec::new();
        run_migrations(&mut connection, &table, 1, &mut |connection, from| {
            snapshots.push(snapshot(connection, &dir, from)?);
            Ok(())
        })
        .unwrap();
        assert_eq!(read_user_version(&connection).unwrap(), 3);
        assert_eq!(snapshots.len(), 1);
        let name = &snapshots[0];
        assert!(
            name.starts_with("gridyard.db.migrate-snapshot.v1."),
            "{name}"
        );
        let archived = Connection::open(dir.join(name)).unwrap();
        let (columns, rows): (i64, i64) = archived
            .query_row(
                "SELECT (SELECT COUNT(*) FROM pragma_table_info('a')), (SELECT COUNT(*) FROM a)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        // 快照是 v1 状态：a 只有一列，数据完整
        assert_eq!((columns, rows), (1, 1));
        let (columns, rows): (i64, i64) = connection
            .query_row(
                "SELECT (SELECT COUNT(*) FROM pragma_table_info('a')), (SELECT COUNT(*) FROM b)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((columns, rows), (2, 0));

        // 已是最新：不快照、不改动
        let mut called = false;
        run_migrations(&mut connection, &table, 3, &mut |_, _| {
            called = true;
            Ok(())
        })
        .unwrap();
        assert!(!called);
        assert_eq!(read_user_version(&connection).unwrap(), 3);

        // 3 → 5，其中 v4 合法、v5 非法：v4 提交、v5 回滚，库停在 v4
        let table = [
            (
                1,
                "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at_ms INTEGER NOT NULL); CREATE TABLE a(x)",
            ),
            (2, "SELECT 1"),
            (3, "SELECT 1"),
            (4, "CREATE TABLE c(w)"),
            (5, "THIS IS NOT SQL"),
        ];
        let result = run_migrations(&mut connection, &table, 3, &mut |_, _| Ok(()));
        assert!(matches!(result, Err(MigrationFailure::Apply(_))));
        assert_eq!(read_user_version(&connection).unwrap(), 4);
        assert!(connection.table_exists(None, "c").unwrap());
        let mut statement = connection
            .prepare("SELECT version FROM schema_migrations ORDER BY version")
            .unwrap();
        let versions: Vec<i64> = statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(versions, [1, 2, 3, 4]);

        // 快照绝不覆盖既有文件
        let first = snapshot(&connection, &dir, 4).unwrap();
        let bytes_before = std::fs::read(dir.join(&first)).unwrap();
        match snapshot(&connection, &dir, 4) {
            // 落在更晚的毫秒：得到另一个名字，前一份快照字节不变
            Ok(second) => assert_ne!(second, first),
            // 同一毫秒：目标已存在，拒绝而不是覆盖
            Err(error) => assert_eq!(error.code(), "HistoryStoreCorrupt"),
        }
        assert_eq!(std::fs::read(dir.join(&first)).unwrap(), bytes_before);
    }

    #[test]
    fn snapshot_failure_stops_before_any_migration_applies() {
        let dir = temp_dir("snapfail");
        let mut connection = open(&dir.join(DB_FILE_NAME));
        run_migrations(&mut connection, &[(1, "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at_ms INTEGER NOT NULL); CREATE TABLE a(x)")], 0, &mut |_, _| Ok(())).unwrap();
        let table = [
            (
                1,
                "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at_ms INTEGER NOT NULL); CREATE TABLE a(x)",
            ),
            (2, "CREATE TABLE b(y)"),
        ];
        let result = run_migrations(&mut connection, &table, 1, &mut |_, _| {
            Err(StorageError::DiskFull)
        });
        assert!(matches!(
            result,
            Err(MigrationFailure::Snapshot(StorageError::DiskFull))
        ));
        assert_eq!(read_user_version(&connection).unwrap(), 1);
        assert!(!connection.table_exists(None, "b").unwrap());
        // 真实快照失败（库被占用以外的原因）同样归类为 Snapshot。
        // 旧实现预建“未来 1 s 内的全部同名目录”来命中快照目标，但快照名由被测函数内部 `now_ms()`
        // 决定；在慢文件系统上（如 CI 的 Windows + Defender，每次 mkdir 都要扫描）预建 1000 个
        // 目录本身可能耗时 >1 s，导致 `now_ms()` 落在窗口之外、快照反而成功而偶发失败。
        // 改为把快照目录设成一个普通文件：`snapshot()` 的 `VACUUM INTO <file>/<name>` 必然因
        // “父路径不是目录”而失败，与时钟/耗时无关，确定性触发 Snapshot 归类。
        let not_a_dir = dir.join("snapshot-target-is-a-file");
        std::fs::write(&not_a_dir, b"not a directory").unwrap();
        let result = run_migrations(&mut connection, &table, 1, &mut |connection, from| {
            snapshot(connection, &not_a_dir, from).map(|_| ())
        });
        assert!(matches!(result, Err(MigrationFailure::Snapshot(_))));
        assert_eq!(read_user_version(&connection).unwrap(), 1);
    }

    #[test]
    fn fresh_database_is_migrated_in_one_transaction_and_reopen_is_idempotent() {
        let dir = temp_dir("fresh");
        let path = dir.join(DB_FILE_NAME);
        {
            let mut connection = open(&path);
            let outcome = bring_up_to_date(&mut connection, &dir, 0).unwrap();
            assert_eq!(outcome, BringUp::Fresh);
            assert!(read_pragmas(&connection).unwrap().matches_spec());
        }
        for _ in 0..2 {
            let mut connection = open(&path);
            let outcome = bring_up_to_date(&mut connection, &dir, LATEST_SCHEMA_VERSION).unwrap();
            assert_eq!(outcome, BringUp::UpToDate);
            verify_up_to_date(&connection).unwrap();
        }
    }

    #[test]
    fn v1_to_v2_migration_snapshots_and_preserves_existing_rows() {
        let dir = temp_dir("v1-to-v2");
        let path = dir.join(DB_FILE_NAME);
        {
            let mut connection = open(&path);
            run_migrations(&mut connection, &[(1, V1_DDL)], 0, &mut |_, _| Ok(())).unwrap();
            connection
                .execute(
                    "INSERT INTO peers_cache (peer_id, display_name, last_seen_ms, last_tier) \
                     VALUES ('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'Lab-A', 42, 'Tier0Direct')",
                    [],
                )
                .unwrap();
            assert_eq!(read_user_version(&connection).unwrap(), 1);
        }
        let mut connection = open(&path);
        let outcome = bring_up_to_date(&mut connection, &dir, 1).unwrap();
        match outcome {
            BringUp::Migrated { snapshots } => {
                assert_eq!(snapshots.len(), 1);
                assert!(snapshots[0].starts_with("gridyard.db.migrate-snapshot.v1."));
                let snap = Connection::open(dir.join(&snapshots[0])).unwrap();
                let count: i64 = snap
                    .query_row("SELECT COUNT(*) FROM peers_cache", [], |row| row.get(0))
                    .unwrap();
                assert_eq!(count, 1);
            }
            other => panic!("expected Migrated, got {other:?}"),
        }
        assert_eq!(read_user_version(&connection).unwrap(), 2);
        let (name, seen, alias, addrs, port): (String, i64, Option<String>, String, Option<i64>) =
            connection
                .query_row(
                    "SELECT display_name, last_seen_ms, alias, last_addrs_json, last_tcp_port FROM peers_cache",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
                )
                .unwrap();
        assert_eq!(name, "Lab-A");
        assert_eq!(seen, 42);
        assert_eq!(alias, None);
        assert_eq!(addrs, "[]");
        assert_eq!(port, None);
        assert!(matches!(
            bring_up_to_date(&mut connection, &dir, 3),
            Err(BringUpError::Corrupt {
                reason: CorruptReason::SchemaInconsistent,
                ..
            })
        ));
    }

    #[test]
    fn inconsistent_versions_are_corrupt_not_silent() {
        let dir = temp_dir("inconsistent");
        let path = dir.join(DB_FILE_NAME);
        {
            let mut connection = open(&path);
            run_migrations(&mut connection, &[(1, "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at_ms INTEGER NOT NULL); CREATE TABLE a(x)")], 0, &mut |_, _| Ok(())).unwrap();
            // 伪造：user_version = 0 但库非空
            connection.pragma_update(None, "user_version", 0).unwrap();
        }
        let mut connection = open(&path);
        let outcome = bring_up_to_date(&mut connection, &dir, 0);
        assert!(matches!(
            outcome,
            Err(BringUpError::Corrupt {
                reason: CorruptReason::SchemaInconsistent,
                ..
            })
        ));
        // 伪造：user_version = 最新但 schema_migrations 缺行
        let dir = temp_dir("inconsistent-row");
        let path = dir.join(DB_FILE_NAME);
        {
            let mut connection = open(&path);
            run_migrations(&mut connection, MIGRATIONS, 0, &mut |_, _| Ok(())).unwrap();
            connection
                .execute(
                    "DELETE FROM schema_migrations WHERE version = ?1",
                    [i64::from(LATEST_SCHEMA_VERSION)],
                )
                .unwrap();
        }
        let mut connection = open(&path);
        let outcome = bring_up_to_date(&mut connection, &dir, LATEST_SCHEMA_VERSION);
        assert!(matches!(
            outcome,
            Err(BringUpError::Corrupt {
                reason: CorruptReason::SchemaInconsistent,
                ..
            })
        ));
    }
}
