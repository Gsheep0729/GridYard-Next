// SPDX-License-Identifier: MIT OR Apache-2.0
//! §6-2 WAL / 主库损坏注入：任何形态都不得伤及 `trust_pins.json`（字节 SHA-256 与 `0600` 权限
//! 100% 不变），主库损坏时三元组按同一 `ts_ms + seq` 隔离并重建可写空库，副文件损坏由 SQLite 自身
//! 恢复、不触发隔离（`03` §4，`02` §3.1 行 `HistoryStoreCorrupt`）。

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
#[cfg(unix)]
use gridyard_storage::StorageError;
use gridyard_storage::{CorruptReason, HistoryStatus, TrustState, TrustStatus};

const DB: &str = "gridyard.db";
const WAL: &str = "gridyard.db-wal";
const SHM: &str = "gridyard.db-shm";
const PINS: &str = "trust_pins.json";

struct Seeded {
    dir: TempDir,
    pins_sha: String,
}

/// 建库：3 条 `Trusted` 钉扎、12 条聊天、3 个会话各 1 个条目，干净停机。
async fn seed(tag: &str) -> Seeded {
    let dir = TempDir::new(tag);
    let (storage, report) = open(dir.path());
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: true }
    ));
    assert_eq!(report.trust, TrustStatus::Healthy);
    let trust = storage.trust();
    for (peer, key) in [(PEER_A, KEY_A1), (PEER_B, KEY_B), (PEER_C, KEY_C)] {
        trust
            .set_pin(owned(peer), owned(key), TrustState::Pending)
            .await
            .unwrap();
        trust
            .set_pin(owned(peer), owned(key), TrustState::Trusted)
            .await
            .unwrap();
    }
    let history = storage.history();
    for index in 0..12 {
        history.insert_chat_message(chat(index)).await.unwrap();
    }
    for index in 0..3 {
        history.insert_session(session(index)).await.unwrap();
        history.upsert_transfer_item(item(index, 0)).await.unwrap();
    }
    let drain = storage.shutdown();
    assert_eq!(drain.committed, 18);
    assert_eq!(drain.failed, 0);
    assert_eq!(drain.trust_pins, Some(3));
    // 干净停机后没有副文件；Unix 信任库为 0600，Windows 的 ACL 由平台负责。
    assert!(!dir.path().join(WAL).exists());
    assert!(!dir.path().join(SHM).exists());
    #[cfg(unix)]
    assert_eq!(mode_of(&dir.path().join(PINS)), 0o600);
    let pins_sha = sha256_hex(&fs::read(dir.path().join(PINS)).unwrap());
    Seeded { dir, pins_sha }
}

fn raw_insert_chat(connection: &rusqlite::Connection, index: u32) {
    let row = chat(index);
    connection
        .execute(
            "INSERT INTO chat_messages (msg_id, peer_id, direction, path_tier, delivery_state, body, utc_ms)
             VALUES (?1, ?2, 'send', 'Tier0Direct', 'sent', ?3, ?4)",
            rusqlite::params![
                row.msg_id,
                row.peer_id,
                row.body,
                i64::try_from(row.utc_ms).unwrap()
            ],
        )
        .unwrap();
}

/// 绕过 Actor 直接写入 12 条聊天并「崩溃关闭」（不做关闭时 checkpoint），留下真实的
/// `-wal`（含已提交帧）与 `-shm`。
fn leave_sidecars(dir: &Path) -> (Vec<u8>, Vec<u8>) {
    let connection = raw_open(&dir.join(DB));
    for index in 12..24 {
        raw_insert_chat(&connection, index);
    }
    close_without_checkpoint(connection);
    let wal = fs::read(dir.join(WAL)).unwrap();
    let shm = fs::read(dir.join(SHM)).unwrap();
    assert!(
        wal.len() > 32 + 4120,
        "the WAL must contain committed frames"
    );
    assert!(!shm.is_empty());
    (wal, shm)
}

/// 信任库物理隔离断言：字节 SHA-256 不变、权限仍为 `0600`、从未被隔离、无临时文件残留。
fn assert_trust_untouched(dir: &Path, pins_sha: &str) {
    let path = dir.join(PINS);
    let bytes = fs::read(&path).unwrap();
    assert_eq!(
        sha256_hex(&bytes),
        pins_sha,
        "trust_pins.json bytes changed"
    );
    #[cfg(unix)]
    assert_eq!(mode_of(&path), 0o600);
    assert!(
        corrupt_files(dir)
            .iter()
            .all(|name| !name.starts_with(PINS)),
        "trust_pins.json must never be quarantined by history recovery"
    );
    assert!(trust_temp_leftovers(dir).is_empty());
}

fn corrupt_header(dir: &Path) -> Vec<u8> {
    let main = fs::read(dir.join(DB)).unwrap();
    assert!(main.len() > 4096);
    let mut corrupted = main.clone();
    corrupted[0..16].copy_from_slice(b"NOT A SQLITE DB!");
    fs::write(dir.join(DB), &corrupted).unwrap();
    corrupted
}

#[tokio::test]
async fn corrupt_main_with_live_sidecars_is_isolated_as_one_triple_and_never_touches_trust_pins() {
    let seeded = seed("corrupt-main-sidecars").await;
    let dir = seeded.dir.path();
    let (wal_before, shm_before) = leave_sidecars(dir);
    let corrupted = corrupt_header(dir);

    let (storage, report) = open(dir);
    let HistoryStatus::IsolatedAndRebuilt {
        reason,
        detail,
        quarantine,
    } = &report.history
    else {
        panic!("expected isolation and rebuild, got {:?}", report.history);
    };
    assert_eq!(*reason, CorruptReason::NotADatabase);
    assert_eq!(detail, "file is not a SQLite database");
    assert_eq!(report.history.unavailable_code(), None);
    assert_eq!(report.trust, TrustStatus::Healthy);

    // 三元组：主库、-wal、-shm 共用同一 ts_ms + seq
    let suffix = format!(".corrupt.{}.{}", quarantine.ts_ms, quarantine.seq);
    assert_eq!(
        quarantine.file_names,
        [
            format!("{DB}{suffix}"),
            format!("{WAL}{suffix}"),
            format!("{SHM}{suffix}")
        ]
    );
    assert_eq!(corrupt_files(dir).len(), 3);
    // 隔离文件与注入时字节逐字节相同（未被 checkpoint 合并、未被改写）
    assert_eq!(
        fs::read(dir.join(format!("{DB}{suffix}"))).unwrap(),
        corrupted
    );
    assert_eq!(
        fs::read(dir.join(format!("{WAL}{suffix}"))).unwrap(),
        wal_before
    );
    assert_eq!(
        fs::read(dir.join(format!("{SHM}{suffix}"))).unwrap(),
        shm_before
    );
    // 原位置已是重建的新库
    let rebuilt = fs::read(dir.join(DB)).unwrap();
    assert!(rebuilt.starts_with(b"SQLite format 3\0"));
    assert_ne!(rebuilt, corrupted);
    #[cfg(unix)]
    assert_eq!(mode_of(&dir.join(DB)), 0o600);
    // 信任库 100% 不变
    assert_trust_untouched(dir, &seeded.pins_sha);

    // 重建库可写，历史已重置
    let history = storage.history();
    assert!(!history.is_read_only() && history.is_available());
    let stats = history.stats().await.unwrap();
    assert_eq!(
        (
            stats.chat_messages,
            stats.transfer_sessions,
            stats.transfer_items
        ),
        (0, 0, 0)
    );
    history.insert_chat_message(chat(100)).await.unwrap();
    assert_eq!(
        history.list_chat_messages(all_chat()).await.unwrap().len(),
        1
    );

    // 信任照常：历史库隔离全程不读不写信任库
    storage
        .trust()
        .authorize(owned(PEER_A), owned(KEY_A1))
        .await
        .unwrap();
    storage
        .trust()
        .authorize(owned(PEER_C), owned(KEY_C))
        .await
        .unwrap();
    assert_eq!(storage.trust().inspect().await.unwrap().len(), 3);
    assert_trust_untouched(dir, &seeded.pins_sha);

    let drain = storage.shutdown();
    assert_eq!(drain.committed, 1);
    assert_eq!(drain.trust_pins, Some(3));
    assert!(!drain.trust_corrupt && !drain.trust_persist_failed);

    // 隔离文件不自动回收：再次打开后仍在，重建库承接上次写入
    drop(storage);
    let (storage_again, report_again) = open(dir);
    assert!(matches!(
        report_again.history,
        HistoryStatus::ReadWrite { created: false }
    ));
    assert_eq!(report_again.trust, TrustStatus::Healthy);
    assert_eq!(corrupt_files(dir).len(), 3);
    for name in &quarantine.file_names {
        assert!(dir.join(name).is_file(), "{name}");
    }
    assert_eq!(
        storage_again.history().stats().await.unwrap().chat_messages,
        1
    );
    assert_eq!(storage_again.trust().inspect().await.unwrap().len(), 3);
    assert_trust_untouched(dir, &seeded.pins_sha);
    storage_again.shutdown();
}

#[tokio::test]
async fn interior_corruption_of_main_is_caught_by_quick_check_and_isolated_byte_for_byte() {
    let seeded = seed("corrupt-main-interior").await;
    let dir = seeded.dir.path();
    let original = fs::read(dir.join(DB)).unwrap();
    let page = 4096;
    assert_eq!(original.len() % page, 0, "page size must be 4096");
    assert!(original.len() >= 2 * page);
    let mut corrupted = original.clone();
    // 页 1 之外的每一页都改写 B 树页头：文件头自检通过，必须由 quick_check 发现
    for index in (page..corrupted.len()).step_by(page) {
        for byte in &mut corrupted[index..index + 64] {
            *byte ^= 0xA5;
        }
    }
    fs::write(dir.join(DB), &corrupted).unwrap();

    let (storage, report) = open(dir);
    let HistoryStatus::IsolatedAndRebuilt {
        reason,
        detail,
        quarantine,
    } = &report.history
    else {
        panic!("expected isolation and rebuild, got {:?}", report.history);
    };
    assert!(
        matches!(
            reason,
            CorruptReason::QuickCheckFailed | CorruptReason::SqliteCorrupt
        ),
        "unexpected reason {reason:?}"
    );
    assert!(!detail.is_empty());
    assert!(
        !detail.contains(dir.to_str().unwrap()),
        "detail leaks a path"
    );
    assert_eq!(report.trust, TrustStatus::Healthy);

    // 主库排首位；存在的副文件（0 字节 -wal / -shm）与之同序号
    let suffix = format!(".corrupt.{}.{}", quarantine.ts_ms, quarantine.seq);
    assert_eq!(
        quarantine.file_names.first(),
        Some(&format!("{DB}{suffix}"))
    );
    assert!((1..=3).contains(&quarantine.file_names.len()));
    assert!(
        quarantine
            .file_names
            .iter()
            .all(|name| name.ends_with(&suffix))
    );
    assert_eq!(corrupt_files(dir).len(), quarantine.file_names.len());
    // SQLite 没有改写损坏的主库
    assert_eq!(
        fs::read(dir.join(format!("{DB}{suffix}"))).unwrap(),
        corrupted
    );
    assert_ne!(fs::read(dir.join(DB)).unwrap(), corrupted);
    assert_trust_untouched(dir, &seeded.pins_sha);

    storage.history().insert_session(session(7)).await.unwrap();
    assert_eq!(
        storage.history().stats().await.unwrap().transfer_sessions,
        1
    );
    storage.shutdown();
    drop(storage);
    let (again, report) = open(dir);
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: false }
    ));
    assert_eq!(corrupt_files(dir).len(), quarantine.file_names.len());
    assert_trust_untouched(dir, &seeded.pins_sha);
    again.shutdown();
}

#[tokio::test]
async fn half_written_wal_is_recovered_by_sqlite_and_never_triggers_isolation() {
    let seeded = seed("corrupt-wal-truncated").await;
    let dir = seeded.dir.path();
    let (wal, _) = leave_sidecars(dir);

    // 半写：在帧中间截断
    let half = wal.len() / 2 + 7;
    fs::OpenOptions::new()
        .write(true)
        .open(dir.join(WAL))
        .unwrap()
        .set_len(half as u64)
        .unwrap();

    let (storage, report) = open(dir);
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: false }
    ));
    assert_eq!(report.trust, TrustStatus::Healthy);
    assert!(corrupt_files(dir).is_empty());
    assert_trust_untouched(dir, &seeded.pins_sha);
    // 已提交的完整帧被恢复（至少主库内已有的 12 条），截断处的半帧被丢弃
    let stats = storage.history().stats().await.unwrap();
    assert!((12..=24).contains(&stats.chat_messages), "{stats:?}");
    storage
        .history()
        .insert_chat_message(chat(200))
        .await
        .unwrap();
    let drain = storage.shutdown();
    assert_eq!(drain.committed, 1);
    assert_eq!(drain.wal_checkpoint_completed, Some(true));
    assert_eq!(
        storage.history().stats().await.unwrap_err().code(),
        "IoError"
    );
}

#[tokio::test]
async fn tampered_wal_bytes_are_rejected_by_checksum_and_never_touch_trust_pins() {
    let seeded = seed("corrupt-wal-tampered").await;
    let dir = seeded.dir.path();
    let (wal, _) = leave_sidecars(dir);
    let mut tampered = wal.clone();
    let middle = tampered.len() / 2;
    for byte in &mut tampered[middle - 8..middle + 8] {
        *byte ^= 0x5A;
    }
    fs::write(dir.join(WAL), &tampered).unwrap();

    let (storage, report) = open(dir);
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: false }
    ));
    assert_eq!(report.trust, TrustStatus::Healthy);
    assert!(corrupt_files(dir).is_empty());
    assert_trust_untouched(dir, &seeded.pins_sha);
    let stats = storage.history().stats().await.unwrap();
    assert!((12..=24).contains(&stats.chat_messages), "{stats:?}");
    storage
        .history()
        .insert_chat_message(chat(201))
        .await
        .unwrap();
    assert_eq!(storage.shutdown().committed, 1);
}

#[tokio::test]
async fn stale_shared_memory_file_is_rebuilt_from_wal_and_never_touches_trust_pins() {
    let seeded = seed("corrupt-shm-stale").await;
    let dir = seeded.dir.path();
    let (wal, _) = leave_sidecars(dir);
    // 陈旧 / 垃圾 -shm：与 WAL 内容完全不符
    fs::write(dir.join(SHM), vec![0xEE_u8; 32 * 1024]).unwrap();

    let (storage, report) = open(dir);
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: false }
    ));
    assert_eq!(report.trust, TrustStatus::Healthy);
    assert!(corrupt_files(dir).is_empty());
    // WAL 索引由 WAL 重建，WAL 本身未被改写，12 + 12 条全部可见
    assert_eq!(fs::read(dir.join(WAL)).unwrap(), wal);
    assert_eq!(storage.history().stats().await.unwrap().chat_messages, 24);
    assert_trust_untouched(dir, &seeded.pins_sha);
    storage
        .history()
        .insert_chat_message(chat(202))
        .await
        .unwrap();
    assert_eq!(storage.shutdown().committed, 1);
}

#[tokio::test]
async fn orphan_sidecars_without_the_main_database_are_quarantined_not_discarded_and_trust_pins_survive()
 {
    // 先建好信任库与历史库，再删掉主库、留下带已提交帧的孤儿 -wal / -shm
    let dir = TempDir::new("corrupt-wal-orphan");
    let (storage, _) = open(dir.path());
    storage
        .trust()
        .set_pin(owned(PEER_A), owned(KEY_A1), TrustState::Pending)
        .await
        .unwrap();
    storage
        .trust()
        .set_pin(owned(PEER_A), owned(KEY_A1), TrustState::Trusted)
        .await
        .unwrap();
    storage
        .history()
        .insert_chat_message(chat(0))
        .await
        .unwrap();
    storage.shutdown();
    drop(storage);
    let pins_sha = sha256_hex(&fs::read(dir.path().join(PINS)).unwrap());
    let (wal, shm) = {
        let connection = raw_open(&dir.path().join(DB));
        for index in 1..5 {
            raw_insert_chat(&connection, index);
        }
        close_without_checkpoint(connection);
        (
            fs::read(dir.path().join(WAL)).unwrap(),
            fs::read(dir.path().join(SHM)).unwrap(),
        )
    };
    // 主库消失，只剩孤儿 -wal / -shm
    fs::remove_file(dir.path().join(DB)).unwrap();
    assert_eq!(fs::read(dir.path().join(WAL)).unwrap(), wal);
    assert_eq!(fs::read(dir.path().join(SHM)).unwrap(), shm);

    let (storage, report) = open(dir.path());
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: true }
    ));
    assert_eq!(report.trust, TrustStatus::Healthy);
    // 绝不让新建空库时 SQLite 把它们静默删除：以同一 ts_ms + seq 另行隔离、字节原样保留，并如实上报
    assert_eq!(report.leftover_quarantine.len(), 1);
    let leftover = &report.leftover_quarantine[0];
    assert_eq!(
        leftover.file_names,
        [
            format!("{WAL}.corrupt.{}.{}", leftover.ts_ms, leftover.seq),
            format!("{SHM}.corrupt.{}.{}", leftover.ts_ms, leftover.seq),
        ]
    );
    assert_eq!(
        fs::read(dir.path().join(&leftover.file_names[0])).unwrap(),
        wal
    );
    // 此时原路径上的是新库自己的侧车；残留 WAL 只存在于隔离名下
    assert_ne!(
        dir.path().join(WAL),
        dir.path().join(&leftover.file_names[0])
    );
    assert_eq!(corrupt_files(dir.path()).len(), 2);
    assert_trust_untouched(dir.path(), &pins_sha);
    assert_eq!(storage.history().stats().await.unwrap().chat_messages, 0);
    storage
        .trust()
        .authorize(owned(PEER_A), owned(KEY_A1))
        .await
        .unwrap();
    storage
        .history()
        .insert_chat_message(chat(9))
        .await
        .unwrap();
    assert_eq!(storage.shutdown().committed, 1);
    assert_trust_untouched(dir.path(), &pins_sha);
}

#[tokio::test]
async fn sidecars_left_by_an_interrupted_quarantine_are_isolated_before_the_rebuild_and_reported() {
    // 盘面：三元组隔离在主库改名之后中断——损坏的主库已在隔离名下，-wal / -shm 原地残留
    let seeded = seed("corrupt-interrupted-quarantine").await;
    let dir = seeded.dir.path();
    let (wal, _) = leave_sidecars(dir);
    let corrupted = corrupt_header(dir);
    let quarantined_main = format!("{DB}.corrupt.1700000000000.7");
    fs::write(dir.join(&quarantined_main), &corrupted).unwrap();
    fs::remove_file(dir.join(DB)).unwrap();

    let (storage, report) = open(dir);
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: true }
    ));
    assert_eq!(report.trust, TrustStatus::Healthy);
    assert_eq!(report.leftover_quarantine.len(), 1);
    let leftover = &report.leftover_quarantine[0];
    assert_eq!(leftover.file_names.len(), 2);
    assert_eq!(
        leftover.file_names[0],
        format!("{WAL}.corrupt.{}.{}", leftover.ts_ms, leftover.seq)
    );
    assert_eq!(
        leftover.file_names[1],
        format!("{SHM}.corrupt.{}.{}", leftover.ts_ms, leftover.seq)
    );
    // 残留 WAL 里的已提交帧原样保留；先前已隔离的主库未被触碰
    assert_eq!(fs::read(dir.join(&leftover.file_names[0])).unwrap(), wal);
    assert_eq!(fs::read(dir.join(&quarantined_main)).unwrap(), corrupted);
    assert_ne!(dir.join(WAL), dir.join(&leftover.file_names[0]));
    assert_trust_untouched(dir, &seeded.pins_sha);
    // 历史按「新建空库」处理：残留 WAL 不被合并进新库，也没有被丢弃
    assert_eq!(storage.history().stats().await.unwrap().chat_messages, 0);
    storage.shutdown();
}

#[cfg(unix)]
#[tokio::test]
async fn leftover_sidecars_that_cannot_be_isolated_fail_closed_and_are_never_deleted() {
    if is_root() {
        // root 不受目录权限位约束，无法制造隔离失败
        eprintln!("skipped: running as root");
        return;
    }
    let seeded = seed("corrupt-leftover-unavailable").await;
    let dir = seeded.dir.path();
    let (wal, shm) = leave_sidecars(dir);
    fs::remove_file(dir.join(DB)).unwrap();
    use std::os::unix::fs::PermissionsExt;
    let mut read_only = fs::metadata(dir).unwrap().permissions();
    read_only.set_mode(0o555);
    fs::set_permissions(dir, read_only).unwrap();

    let (storage, report) = open(dir);
    let HistoryStatus::Unavailable(failure) = &report.history else {
        panic!(
            "expected an unavailable history store, got {:?}",
            report.history
        );
    };
    assert_eq!(failure.error.code(), "HistoryStoreCorrupt");
    assert!(matches!(
        failure.error,
        StorageError::HistoryStoreCorrupt {
            reason: CorruptReason::IsolationFailed,
            ..
        }
    ));
    assert!(
        failure.detail.contains("interrupted quarantine"),
        "{}",
        failure.detail
    );
    assert!(report.leftover_quarantine.is_empty());
    // 原文件一个都没动：侧车字节原样留在原位，也没有产生任何隔离文件
    assert_eq!(fs::read(dir.join(WAL)).unwrap(), wal);
    assert_eq!(fs::read(dir.join(SHM)).unwrap(), shm);
    assert!(corrupt_files(dir).is_empty());
    assert_eq!(report.trust, TrustStatus::Healthy);
    assert_trust_untouched(dir, &seeded.pins_sha);
    let history = storage.history();
    assert!(!history.is_available());
    assert_eq!(
        history.stats().await.unwrap_err().code(),
        "HistoryStoreCorrupt"
    );

    // 目录恢复可写后重新打开：此时才把残留侧车另行隔离并重建空库
    drop(storage);
    make_writable(dir).unwrap();
    let (storage, report) = open(dir);
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: true }
    ));
    assert_eq!(report.leftover_quarantine.len(), 1);
    assert_eq!(corrupt_files(dir).len(), 2);
    assert_trust_untouched(dir, &seeded.pins_sha);
    storage.shutdown();
}

#[tokio::test]
async fn wal_and_shm_sidecars_are_owner_only_while_the_actor_is_alive() {
    let dir = TempDir::new("corrupt-sidecar-modes");
    let (storage, _) = open(dir.path());
    storage
        .history()
        .insert_chat_message(chat(0))
        .await
        .unwrap();
    // WAL 里是尚未 checkpoint 的聊天记录：Unix 与主库同为 0600，不随进程 umask 放宽。
    #[cfg(unix)]
    {
        assert_eq!(mode_of(&dir.path().join(DB)), 0o600);
        assert_eq!(mode_of(&dir.path().join(WAL)), 0o600, "gridyard.db-wal");
        assert_eq!(mode_of(&dir.path().join(SHM)), 0o600, "gridyard.db-shm");
    }
    storage.shutdown();
}

#[tokio::test]
async fn garbage_wal_header_next_to_healthy_main_is_ignored_and_trust_pins_survive() {
    let seeded = seed("corrupt-wal-garbage-header").await;
    let dir = seeded.dir.path();
    let (wal, _) = leave_sidecars(dir);
    // 坏 WAL 头：魔数 / 页长被改写
    let mut garbage = wal.clone();
    garbage[0..32].fill(0xFF);
    fs::write(dir.join(WAL), &garbage).unwrap();

    let (storage, report) = open(dir);
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: false }
    ));
    assert_eq!(report.trust, TrustStatus::Healthy);
    assert!(corrupt_files(dir).is_empty());
    // 坏头的 WAL 整体作废：只剩干净停机时检查点进主库的 12 条
    assert_eq!(storage.history().stats().await.unwrap().chat_messages, 12);
    assert_trust_untouched(dir, &seeded.pins_sha);
    storage
        .history()
        .insert_chat_message(chat(203))
        .await
        .unwrap();
    assert_eq!(storage.shutdown().committed, 1);
    assert_trust_untouched(dir, &seeded.pins_sha);
}

#[cfg(unix)]
#[tokio::test]
async fn failed_isolation_is_fail_closed_while_trust_keeps_working() {
    if is_root() {
        // root 不受目录权限位约束，无法制造隔离失败
        eprintln!("skipped: running as root");
        return;
    }
    let seeded = seed("corrupt-unavailable").await;
    let dir = seeded.dir.path();
    let corrupted = corrupt_header(dir);
    let mut read_only = fs::metadata(dir).unwrap().permissions();
    use std::os::unix::fs::PermissionsExt;
    read_only.set_mode(0o555);
    fs::set_permissions(dir, read_only).unwrap();

    let (storage, report) = open(dir);
    let HistoryStatus::Unavailable(failure) = &report.history else {
        panic!(
            "expected an unavailable history store, got {:?}",
            report.history
        );
    };
    assert_eq!(
        report.history.unavailable_code(),
        Some("HistoryStoreCorrupt")
    );
    assert_eq!(failure.error.code(), "HistoryStoreCorrupt");
    assert!(
        failure.detail.contains("quarantine failed"),
        "{}",
        failure.detail
    );
    assert!(!report.history.is_available());
    assert!(report.history.is_read_only());
    // 损坏主库原样留在原位：未删除、未重建、未产生隔离文件
    assert_eq!(fs::read(dir.join(DB)).unwrap(), corrupted);
    assert!(corrupt_files(dir).is_empty());
    assert_eq!(report.trust, TrustStatus::Healthy);

    // 历史库 fail-closed：读写一律 HistoryStoreCorrupt
    let history = storage.history();
    assert!(!history.is_available());
    assert_eq!(
        history.stats().await.unwrap_err().code(),
        "HistoryStoreCorrupt"
    );
    assert_eq!(
        history
            .insert_chat_message(chat(1))
            .await
            .unwrap_err()
            .code(),
        "HistoryStoreCorrupt"
    );
    assert_eq!(
        history
            .list_chat_messages(all_chat())
            .await
            .unwrap_err()
            .code(),
        "HistoryStoreCorrupt"
    );
    assert_eq!(
        history.export_backup().await.unwrap_err().code(),
        "HistoryStoreCorrupt"
    );

    // 信任库不受历史库影响：只读授权照常，写入因目录只读而 fail-closed
    let trust = storage.trust();
    trust.authorize(owned(PEER_A), owned(KEY_A1)).await.unwrap();
    assert_eq!(
        trust
            .authorize(owned(PEER_A), owned(KEY_A2))
            .await
            .unwrap_err(),
        gridyard_storage::TrustError::MismatchPersistFailed
    );
    // 内存保持锁定：原正确公钥仍不放行
    assert_eq!(
        trust
            .authorize(owned(PEER_A), owned(KEY_A1))
            .await
            .unwrap_err(),
        gridyard_storage::TrustError::Mismatch
    );
    assert_eq!(
        trust
            .authorize(owned(PEER_B), owned(KEY_B))
            .await
            .unwrap_err(),
        gridyard_storage::TrustError::MismatchPersistFailed
    );
    assert_trust_untouched(dir, &seeded.pins_sha);

    let drain = storage.shutdown();
    assert_eq!(drain.wal_checkpoint_completed, None);
    assert_eq!(drain.trust_pins, Some(3));
    assert!(drain.trust_persist_failed);
    assert!(!drain.trust_corrupt);

    // 目录恢复可写后重新打开：此时才完成三元组隔离与重建
    drop(storage);
    make_writable(dir).unwrap();
    let (storage, report) = open(dir);
    assert!(matches!(
        report.history,
        HistoryStatus::IsolatedAndRebuilt {
            reason: CorruptReason::NotADatabase,
            ..
        }
    ));
    assert_eq!(corrupt_files(dir).len(), 1);
    assert_eq!(report.trust, TrustStatus::Healthy);
    assert_trust_untouched(dir, &seeded.pins_sha);
    // 上次进程内未落盘的锁定随进程状态消失：磁盘上的表从未被改动
    storage
        .trust()
        .authorize(owned(PEER_A), owned(KEY_A1))
        .await
        .unwrap();
    storage.trust().revoke(owned(PEER_A)).await.unwrap();
    storage.shutdown();
    assert_ne!(
        sha256_hex(&fs::read(dir.join(PINS)).unwrap()),
        seeded.pins_sha
    );
    #[cfg(unix)]
    assert_eq!(mode_of(&dir.join(PINS)), 0o600);
}
