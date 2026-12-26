// SPDX-License-Identifier: MIT OR Apache-2.0
//! §6-4 PRAGMA 回读与 §6-5 迁移（`03` §1、§3.3）：5 项 PRAGMA 每次打开都逐项读回并等于冻结值；
//! 空库迁移到最新版本、重复打开幂等；更高 `user_version` 降级只读（不迁移、不写、绝不隔离）；
//! 库自身结构不一致按损坏处理（三元组隔离后重建）。

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "集成测试代码"
)]

mod common;

use std::fs;
use std::path::Path;

use common::*;
use gridyard_storage::{
    Appearance, ChatDeliveryState, CorruptReason, HistoryStatus, LATEST_SCHEMA_VERSION, MIGRATIONS,
    Motion, PreferenceKey, PreferenceValue, SPEC_BUSY_TIMEOUT_MS, SPEC_FOREIGN_KEYS,
    SPEC_JOURNAL_MODE, SPEC_SYNCHRONOUS, SPEC_WAL_AUTOCHECKPOINT_PAGES, StorageError,
    TerminalState, TrustState,
};

const EXPECTED_TABLES: [&str; 6] = [
    "app_preferences",
    "chat_messages",
    "peers_cache",
    "schema_migrations",
    "transfer_items",
    "transfer_sessions",
];

/// 不带任何 PRAGMA 的只读连接（验证持久化到库文件的属性）。
fn plain_open(db_path: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .unwrap()
}

fn user_version(connection: &rusqlite::Connection) -> i64 {
    connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap()
}

/// 用户表（`sqlite_master` 中不含 `sqlite_*` 内部表，如 `AUTOINCREMENT` 的 `sqlite_sequence`）。
fn tables(connection: &rusqlite::Connection) -> Vec<String> {
    let mut statement = connection
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn indexes(connection: &rusqlite::Connection) -> Vec<String> {
    let mut statement = connection
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'index' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn migration_rows(connection: &rusqlite::Connection) -> Vec<(i64, i64)> {
    let mut statement = connection
        .prepare("SELECT version, applied_at_ms FROM schema_migrations ORDER BY version")
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn has_snapshot(dir: &Path) -> bool {
    list_sorted(dir)
        .iter()
        .any(|name| name.contains("migrate-snapshot"))
}

#[tokio::test]
async fn five_pragmas_read_back_exactly_to_the_frozen_spec_on_every_open() {
    let dir = TempDir::new("pragma");
    let db = dir.path().join("gridyard.db");
    for round in 0..3 {
        let (storage, report) = open(dir.path());
        assert!(
            matches!(report.history, HistoryStatus::ReadWrite { created } if created == (round == 0)),
            "{:?}",
            report.history
        );
        let meta = storage.history().meta().await.unwrap();
        assert!(meta.pragmas.matches_spec(), "{}", meta.pragmas.describe());
        // 逐项等于冻结规格（字面量再钉一次，防规格常量被改错）
        assert_eq!(meta.pragmas.journal_mode, "wal");
        assert_eq!(meta.pragmas.synchronous, 2);
        assert_eq!(meta.pragmas.foreign_keys, 1);
        assert_eq!(meta.pragmas.busy_timeout_ms, 5000);
        assert_eq!(meta.pragmas.wal_autocheckpoint_pages, 1000);
        assert_eq!(meta.pragmas.journal_mode, SPEC_JOURNAL_MODE);
        assert_eq!(meta.pragmas.synchronous, SPEC_SYNCHRONOUS);
        assert_eq!(meta.pragmas.foreign_keys, SPEC_FOREIGN_KEYS);
        assert_eq!(meta.pragmas.busy_timeout_ms, SPEC_BUSY_TIMEOUT_MS);
        assert_eq!(
            meta.pragmas.wal_autocheckpoint_pages,
            SPEC_WAL_AUTOCHECKPOINT_PAGES
        );
        assert!(!meta.read_only);

        // `journal_mode` 持久写入库头：另一条未设任何 PRAGMA 的连接读回同为 `wal`
        {
            let connection = plain_open(&db);
            let mode: String = connection
                .pragma_query_value(None, "journal_mode", |row| row.get(0))
                .unwrap();
            assert_eq!(mode, "wal");
            let header = fs::read(&db).unwrap()[..20].to_vec();
            assert_eq!(
                &header[18..20],
                &[2, 2],
                "file format write/read version = WAL"
            );
        }

        // 行为验证：外键约束确实生效
        assert!(matches!(
            storage.history().upsert_transfer_item(item(0, 0)).await,
            Err(StorageError::Constraint)
        ));
        assert_eq!(
            storage
                .history()
                .upsert_transfer_item(item(0, 0))
                .await
                .unwrap_err()
                .code(),
            "ProtocolViolation"
        );
        assert_eq!(storage.history().stats().await.unwrap().transfer_items, 0);
        storage.shutdown();
        drop(storage);
    }
}

#[tokio::test]
async fn fresh_database_is_migrated_to_latest_and_reopening_is_idempotent() {
    let dir = TempDir::new("migrate");
    let db = dir.path().join("gridyard.db");
    assert_eq!(MIGRATIONS.len(), 2);
    assert_eq!(MIGRATIONS[0].0, 1);
    assert_eq!(MIGRATIONS[1].0, 2);
    assert_eq!(LATEST_SCHEMA_VERSION, 2);

    let (storage, report) = open(dir.path());
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: true }
    ));
    let meta = storage.history().meta().await.unwrap();
    assert_eq!(meta.user_version, LATEST_SCHEMA_VERSION);
    assert_eq!(meta.latest_version, LATEST_SCHEMA_VERSION);
    assert_eq!(
        meta.schema_migrations_max,
        Some(i64::from(LATEST_SCHEMA_VERSION))
    );
    storage
        .history()
        .insert_chat_message(chat(0))
        .await
        .unwrap();
    storage.shutdown();
    drop(storage);

    {
        let connection = raw_open(&db);
        assert_eq!(user_version(&connection), 2);
        let rows = migration_rows(&connection);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(rows[0].0, 1);
        assert_eq!(rows[1].0, 2);
        assert!(rows[0].1 > 0 && rows[1].1 > 0);
        assert_eq!(tables(&connection), EXPECTED_TABLES);
        assert_eq!(
            indexes(&connection),
            ["idx_chat_peer_time", "idx_sessions_peer_time"]
        );
        // DDL 中的 CHECK 约束原样落库
        let sql: String = connection
            .query_row(
                "SELECT sql FROM sqlite_master WHERE name = 'chat_messages'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            sql.contains("CHECK (direction IN ('send','recv'))"),
            "{sql}"
        );
        assert!(sql.contains("CHECK (path_tier IN ('Tier0Direct','Tier1HolePunch','Tier2PeerRelay','Tier3ServerRelay'))"));
        connection.close().unwrap();
    }
    assert!(
        !has_snapshot(dir.path()),
        "a fresh database needs no pre-migration snapshot"
    );

    // 幂等：重复打开不重复迁移、不产生快照、数据原样
    for _ in 0..3 {
        let (storage, report) = open(dir.path());
        assert!(matches!(
            report.history,
            HistoryStatus::ReadWrite { created: false }
        ));
        let history = storage.history();
        let meta = history.meta().await.unwrap();
        assert_eq!(meta.user_version, LATEST_SCHEMA_VERSION);
        assert_eq!(
            meta.schema_migrations_max,
            Some(i64::from(LATEST_SCHEMA_VERSION))
        );
        assert_eq!(history.stats().await.unwrap().chat_messages, 1);
        storage.shutdown();
        drop(storage);
    }
    {
        let connection = raw_open(&db);
        assert_eq!(migration_rows(&connection).len(), 2);
        connection.close().unwrap();
    }
    assert!(!has_snapshot(dir.path()));
    assert!(corrupt_files(dir.path()).is_empty());
}

#[tokio::test]
async fn newer_user_version_opens_read_only_and_is_never_written_or_isolated() {
    let dir = TempDir::new("downgrade");
    let db = dir.path().join("gridyard.db");
    let (storage, _) = open(dir.path());
    let history = storage.history();
    for index in 0..5 {
        history.insert_chat_message(chat(index)).await.unwrap();
    }
    history
        .set_preference(PreferenceValue::Appearance(Appearance::Dark))
        .await
        .unwrap();
    storage.shutdown();
    drop(storage);

    // 模拟「由更高版本创建」：`user_version` 与迁移表都高于本构建
    {
        let connection = raw_open(&db);
        connection
            .execute(
                "INSERT INTO schema_migrations (version, applied_at_ms) VALUES (99, 1)",
                [],
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 99).unwrap();
        connection.close().unwrap();
    }
    assert!(!dir.path().join("gridyard.db-wal").exists());
    let before = sha256_hex(&fs::read(&db).unwrap());

    let (storage, report) = open(dir.path());
    assert!(matches!(
        report.history,
        HistoryStatus::ReadOnlyDowngrade { user_version: 99 }
    ));
    assert!(report.history.is_read_only());
    assert!(report.history.is_available());
    assert_eq!(report.history.unavailable_code(), None);
    let history = storage.history();
    assert!(history.is_read_only() && history.is_available());

    // 读照常
    assert_eq!(history.stats().await.unwrap().chat_messages, 5);
    assert_eq!(
        history.list_chat_messages(all_chat()).await.unwrap().len(),
        5
    );
    assert_eq!(
        history
            .get_preference(PreferenceKey::Appearance)
            .await
            .unwrap(),
        Some(PreferenceValue::Appearance(Appearance::Dark))
    );
    let meta = history.meta().await.unwrap();
    assert!(meta.read_only);
    assert_eq!(meta.user_version, 99);
    assert_eq!(meta.schema_migrations_max, Some(99));
    assert_eq!(meta.latest_version, LATEST_SCHEMA_VERSION);
    assert!(meta.pragmas.matches_spec(), "{}", meta.pragmas.describe());
    let exported = history.export_backup().await.unwrap();
    assert_eq!(exported.chat_messages.len(), 5);

    // 一切写入被拒绝（只读降级）
    assert!(matches!(
        history.insert_chat_message(chat(50)).await,
        Err(StorageError::HistoryReadOnly)
    ));
    assert_eq!(
        history
            .insert_chat_message(chat(50))
            .await
            .unwrap_err()
            .code(),
        "IoError"
    );
    assert!(matches!(
        history
            .set_preference(PreferenceValue::Motion(Motion::Reduced))
            .await,
        Err(StorageError::HistoryReadOnly)
    ));
    assert!(matches!(
        history.import_backup(exported).await,
        Err(StorageError::HistoryReadOnly)
    ));
    assert!(matches!(
        history.upsert_peer_cache(peer_cache(PEER_A, "x")).await,
        Err(StorageError::HistoryReadOnly)
    ));
    assert!(matches!(
        history.insert_session(session(0)).await,
        Err(StorageError::HistoryReadOnly)
    ));
    assert!(matches!(
        history.upsert_transfer_item(item(0, 0)).await,
        Err(StorageError::HistoryReadOnly)
    ));
    assert!(matches!(
        history
            .update_chat_delivery(chat(0).msg_id, ChatDeliveryState::Delivered)
            .await,
        Err(StorageError::HistoryReadOnly)
    ));
    assert!(matches!(
        history
            .finish_session(session(0).session_id, TerminalState::Cancelled, 0, 0, 1)
            .await,
        Err(StorageError::HistoryReadOnly)
    ));

    // 信任库与历史库只读降级无关
    let trust = storage.trust();
    trust
        .set_pin(owned(PEER_A), owned(KEY_A1), TrustState::Pending)
        .await
        .unwrap();
    trust
        .set_pin(owned(PEER_A), owned(KEY_A1), TrustState::Trusted)
        .await
        .unwrap();

    let drain = storage.shutdown();
    assert_eq!(drain.wal_checkpoint_completed, None);
    assert_eq!((drain.accepted, drain.committed, drain.failed), (0, 0, 0));
    assert_eq!(drain.trust_pins, Some(1));

    // 主库一个字节都没变、未被隔离、版本未被改写
    assert_eq!(sha256_hex(&fs::read(&db).unwrap()), before);
    assert!(corrupt_files(dir.path()).is_empty());
    assert!(!has_snapshot(dir.path()));
    {
        let connection = raw_open(&db);
        assert_eq!(user_version(&connection), 99);
        assert_eq!(migration_rows(&connection).len(), 3);
        let chats: i64 = connection
            .query_row("SELECT COUNT(*) FROM chat_messages", [], |row| row.get(0))
            .unwrap();
        assert_eq!(chats, 5);
        connection.close().unwrap();
    }
    drop(storage);

    // 版本回退后恢复读写，数据原样
    {
        let connection = raw_open(&db);
        connection
            .execute("DELETE FROM schema_migrations WHERE version = 99", [])
            .unwrap();
        connection
            .pragma_update(None, "user_version", LATEST_SCHEMA_VERSION)
            .unwrap();
        connection.close().unwrap();
    }
    let (storage, report) = open(dir.path());
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: false }
    ));
    assert_eq!(storage.history().stats().await.unwrap().chat_messages, 5);
    storage
        .history()
        .insert_chat_message(chat(6))
        .await
        .unwrap();
    storage.shutdown();
}

#[tokio::test]
async fn schema_drift_inside_the_database_is_isolated_and_rebuilt() {
    let dir = TempDir::new("schema-drift");
    let db = dir.path().join("gridyard.db");
    let (storage, _) = open(dir.path());
    storage
        .history()
        .insert_chat_message(chat(0))
        .await
        .unwrap();
    storage.shutdown();
    drop(storage);
    {
        let connection = raw_open(&db);
        connection
            .execute_batch("DROP TABLE chat_messages;")
            .unwrap();
        connection.close().unwrap();
    }

    let (storage, report) = open(dir.path());
    let HistoryStatus::IsolatedAndRebuilt {
        reason, quarantine, ..
    } = &report.history
    else {
        panic!("expected isolation and rebuild, got {:?}", report.history);
    };
    assert_eq!(*reason, CorruptReason::SchemaInconsistent);
    assert_eq!(
        quarantine.file_names.first(),
        Some(&format!(
            "gridyard.db.corrupt.{}.{}",
            quarantine.ts_ms, quarantine.seq
        ))
    );
    assert!(
        quarantine
            .file_names
            .iter()
            .all(|name| name.starts_with("gridyard.db"))
    );
    let stats = storage.history().stats().await.unwrap();
    assert_eq!(stats.chat_messages, 0);
    storage
        .history()
        .insert_chat_message(chat(1))
        .await
        .unwrap();
    storage.shutdown();
    drop(storage);
    let (storage, report) = open(dir.path());
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: false }
    ));
    assert_eq!(storage.history().stats().await.unwrap().chat_messages, 1);
    storage.shutdown();
}

#[tokio::test]
async fn unrelated_sqlite_file_is_isolated_rather_than_adopted() {
    let dir = TempDir::new("schema-foreign");
    let db = dir.path().join("gridyard.db");
    {
        let connection = rusqlite::Connection::open(&db).unwrap();
        connection
            .execute_batch("CREATE TABLE foo(x); INSERT INTO foo VALUES (1);")
            .unwrap();
    }

    let (storage, report) = open(dir.path());
    let HistoryStatus::IsolatedAndRebuilt { reason, .. } = &report.history else {
        panic!("expected isolation and rebuild, got {:?}", report.history);
    };
    assert!(
        matches!(
            reason,
            CorruptReason::SchemaInconsistent | CorruptReason::MigrationFailed
        ),
        "unexpected reason {reason:?}"
    );
    let stats = storage.history().stats().await.unwrap();
    assert_eq!(
        (
            stats.transfer_sessions,
            stats.transfer_items,
            stats.chat_messages,
            stats.peer_cache_entries
        ),
        (0, 0, 0, 0)
    );
    {
        let connection = plain_open(&db);
        assert_eq!(tables(&connection), EXPECTED_TABLES);
    }
    storage.shutdown();
}

#[tokio::test]
async fn newer_version_non_wal_database_bytes_are_never_mutated() {
    let dir = TempDir::new("schema-future-delete-mode");
    let db = dir.path().join("gridyard.db");
    {
        let connection = rusqlite::Connection::open(&db).unwrap();
        connection
            .execute_batch(
                "PRAGMA journal_mode = DELETE; CREATE TABLE t(x); PRAGMA user_version = 99;",
            )
            .unwrap();
        connection.close().unwrap();
    }
    let before = sha256_hex(&fs::read(&db).unwrap());

    let (storage, report) = open(dir.path());
    assert!(matches!(report.history, HistoryStatus::Unavailable(_)));
    assert_eq!(sha256_hex(&fs::read(&db).unwrap()), before);
    storage.shutdown();
}

#[tokio::test]
async fn v1_database_upgrades_losslessly_to_v2_with_snapshot_and_keeps_trust_isolated() {
    let dir = TempDir::new("upgrade-v1-v2");
    let db = dir.path().join("gridyard.db");
    {
        let connection = rusqlite::Connection::open(&db).unwrap();
        connection
            .execute_batch(&format!(
                "PRAGMA journal_mode = WAL; BEGIN IMMEDIATE; {} INSERT INTO schema_migrations (version, applied_at_ms) VALUES (1, 100); \
                 INSERT INTO peers_cache (peer_id, display_name, last_seen_ms, last_tier) VALUES ('{PEER_A}', 'Node-A', 500, 'Tier0Direct'); \
                 PRAGMA user_version = 1; COMMIT;",
                MIGRATIONS[0].1
            ))
            .unwrap();
        connection.close().unwrap();
    }
    let (storage, report) = open(dir.path());
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: false }
    ));
    let meta = storage.history().meta().await.unwrap();
    assert_eq!(meta.user_version, 2);
    assert_eq!(meta.schema_migrations_max, Some(2));
    assert!(
        list_sorted(dir.path())
            .iter()
            .any(|name| name.starts_with("gridyard.db.migrate-snapshot.v1."))
    );
    let rows = storage.history().list_known_peer_cache(500).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].peer_id, PEER_A);
    assert_eq!(rows[0].display_name, "Node-A");
    assert_eq!(rows[0].alias, None);
    assert!(rows[0].last_addrs.is_empty());
    assert_eq!(rows[0].last_tcp_port, None);
    storage.shutdown();
}
