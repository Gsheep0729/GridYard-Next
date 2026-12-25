// SPDX-License-Identifier: MIT OR Apache-2.0
//! §6-3 停机排空：`03` §9 阶段 3 的原型口径 `m6`（500/500 条完整落盘、孤儿任务 0）——500 条已入队
//! 写命令后立即停机，必须全部受理并提交，两个 Actor 线程显式汇合、无孤儿线程。
//!
//! 本二进制只放一个测试：Actor 线程数按线程名在 `/proc` 中统计，同进程并行测试会互相干扰。

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "集成测试代码"
)]

#[cfg(target_os = "linux")]
mod common;

#[cfg(target_os = "linux")]
use std::sync::Arc;

#[cfg(target_os = "linux")]
use common::*;
#[cfg(target_os = "linux")]
use gridyard_storage::{
    HistoryStatus, STORAGE_QUEUE_CAPACITY, StorageError, TRUST_QUEUE_CAPACITY, TrustError,
    TrustState, TrustStatus, TrustVisualState,
};

/// 把 `index` 编成合法的 64 位小写 hex 对端标识。
#[cfg(target_os = "linux")]
fn peer_id(index: u32) -> String {
    format!("{index:064x}")
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn five_hundred_fifo_commands_are_fully_drained_on_immediate_shutdown_without_orphan_threads()
{
    const {
        assert!(STORAGE_QUEUE_CAPACITY >= 500);
        assert!(TRUST_QUEUE_CAPACITY >= 30);
    }
    let dir = TempDir::new("drain");
    let (storage, report) = open(dir.path());
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: true }
    ));
    assert_eq!(report.trust, TrustStatus::Healthy);
    let storage = Arc::new(storage);
    assert!(wait_actor_threads(2), "history + trust actor threads");
    assert_eq!(storage.drain_report(), None);

    // ① 500 条写命令只入队、不等回执
    let mut tasks = Vec::with_capacity(500);
    for index in 0..500_u32 {
        let storage = Arc::clone(&storage);
        tasks.push(tokio::spawn(async move {
            storage.history().insert_chat_message(chat(index)).await
        }));
    }
    // 让每个任务至少被轮询一次：有界队列 512 ≥ 500，全部命令在首次轮询即完成入队
    for _ in 0..16 {
        tokio::task::yield_now().await;
    }
    assert_eq!(storage.drain_report(), None);
    assert!(wait_actor_threads(2));

    // ② 立即停机：关闭 Sender → Actor 排空队列逐条提交 → wal_checkpoint(TRUNCATE) → join
    let drain = storage.shutdown();
    assert_eq!(drain.accepted, 500);
    assert_eq!(drain.committed, 500);
    assert_eq!(drain.failed, 0);
    assert_eq!(drain.wal_checkpoint_completed, Some(true));
    assert!(!drain.history_close_failed);
    assert!(!drain.history_actor_panicked);
    assert!(!drain.trust_actor_panicked);
    assert_eq!(drain.trust_pins, Some(0));
    assert!(!drain.trust_persist_failed && !drain.trust_corrupt);

    // 每条命令都拿到真实的提交回执
    for task in tasks {
        assert!(task.await.unwrap().unwrap());
    }
    // 两个 Actor 线程都已显式汇合：无孤儿线程
    assert!(wait_actor_threads(0), "orphan actor threads");
    assert!(storage.is_shut_down());
    assert_eq!(storage.drain_report(), Some(&drain));
    assert_eq!(storage.shutdown(), drain);
    assert!(wait_actor_threads(0), "orphan actor threads");

    // 停机后的请求一律「未被受理」
    assert!(matches!(
        storage.history().stats().await,
        Err(StorageError::HistoryActorClosed)
    ));
    assert!(matches!(
        storage.history().insert_chat_message(chat(999)).await,
        Err(StorageError::HistoryActorClosed)
    ));
    assert!(matches!(
        storage.trust().inspect().await,
        Err(TrustError::Unavailable)
    ));
    assert!(matches!(
        storage.trust().revoke(owned(PEER_A)).await,
        Err(TrustError::Unavailable)
    ));
    assert_eq!(
        storage.trust().inspect().await.unwrap_err().code(),
        "TrustPinsCorrupted"
    );

    // ③ 重新打开：500 条全部落盘，且严格按入队顺序（FIFO）提交
    drop(storage);
    assert!(wait_actor_threads(0), "orphan actor threads");
    let (storage, report) = open(dir.path());
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: false }
    ));
    assert!(wait_actor_threads(2));
    let history = storage.history();
    let stats = history.stats().await.unwrap();
    assert_eq!(stats.chat_messages, 500);
    let rows = history.list_chat_messages(all_chat()).await.unwrap();
    assert_eq!(rows.len(), 500);
    // 按时刻倒序分页：最新（序号 499）在前
    for (position, row) in rows.iter().enumerate() {
        let expected = u64::from(499 - u32::try_from(position).unwrap());
        assert_eq!(row.utc_ms, 1_700_000_000_000 + expected);
        assert_eq!(row.body, format!("message {expected}"));
    }
    // rowid 即插入顺序：与序号同向
    {
        let connection = raw_open(&dir.path().join("gridyard.db"));
        let mut statement = connection
            .prepare("SELECT rowid, body FROM chat_messages ORDER BY rowid")
            .unwrap();
        let stored: Vec<(i64, String)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(stored.len(), 500);
        for (index, (rowid, body)) in stored.iter().enumerate() {
            assert_eq!(*rowid, i64::try_from(index).unwrap() + 1);
            assert_eq!(body, &format!("message {index}"));
        }
    }

    // ④ 混合突发：历史库 400 条 + 信任库 30 条 `SetPin(Pending)`（均不超过各自队列容量），同样
    //    立即停机。这里不断言任务的执行顺序（调度器不保证按 spawn 顺序轮询），只断言全部受理。
    let storage = Arc::new(storage);
    let mut tasks = Vec::new();
    for index in 1_000..1_300_u32 {
        let storage = Arc::clone(&storage);
        tasks.push(tokio::spawn(async move {
            storage
                .history()
                .insert_chat_message(chat(index))
                .await
                .map(|_| ())
                .map_err(|error| error.to_string())
        }));
    }
    for index in 0..100_u32 {
        let storage = Arc::clone(&storage);
        let peer = peer_id(index);
        tasks.push(tokio::spawn(async move {
            storage
                .history()
                .upsert_peer_cache(peer_cache(&peer, "drain peer"))
                .await
                .map_err(|error| error.to_string())
        }));
    }
    for index in 0..30_u32 {
        let storage = Arc::clone(&storage);
        let peer = peer_id(index);
        tasks.push(tokio::spawn(async move {
            storage
                .trust()
                .set_pin(peer, owned(KEY_B), TrustState::Pending)
                .await
                .map_err(|error| error.to_string())
        }));
    }
    for _ in 0..16 {
        tokio::task::yield_now().await;
    }
    let drain = storage.shutdown();
    assert_eq!(drain.accepted, 400);
    assert_eq!(drain.committed, 400);
    assert_eq!(drain.failed, 0);
    assert_eq!(drain.wal_checkpoint_completed, Some(true));
    assert_eq!(drain.trust_pins, Some(30));
    assert!(!drain.trust_persist_failed);
    // 430 条命令全部拿到成功回执
    assert_eq!(tasks.len(), 430);
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    assert!(wait_actor_threads(0), "orphan actor threads");
    assert_eq!(storage.drain_report(), Some(&drain));

    drop(storage);
    let (storage, report) = open(dir.path());
    assert_eq!(report.trust, TrustStatus::Healthy);
    let stats = storage.history().stats().await.unwrap();
    assert_eq!(stats.chat_messages, 800);
    assert_eq!(stats.peer_cache_entries, 100);
    let trust = storage.trust();
    let entries = trust.inspect().await.unwrap();
    assert_eq!(entries.len(), 30);
    for entry in &entries {
        assert_eq!(entry.visual_state(), TrustVisualState::Pending);
        assert_eq!(entry.spki_hex, KEY_B);
    }
    // 顺序等待的命令按 FIFO 生效：吊销后落库
    for index in 0..30_u32 {
        trust.revoke(peer_id(index)).await.unwrap();
    }
    let entries = trust.inspect().await.unwrap();
    assert!(
        entries
            .iter()
            .all(|entry| entry.visual_state() == TrustVisualState::Revoked)
    );
    storage.shutdown();
    assert!(wait_actor_threads(0), "orphan actor threads");

    // ⑤ 超出队列容量的突发（600 > 512）后立即停机：已入队的全部提交，来不及入队的被明确拒绝；
    //    每条命令要么拿到提交回执、要么拿到「未被受理」，绝不静默丢失，也不会死锁。
    drop(storage);
    let (storage, _) = open(dir.path());
    let storage = Arc::new(storage);
    let before = storage.history().stats().await.unwrap().chat_messages;
    let mut tasks = Vec::with_capacity(600);
    for index in 10_000..10_600_u32 {
        let storage = Arc::clone(&storage);
        tasks.push(tokio::spawn(async move {
            storage.history().insert_chat_message(chat(index)).await
        }));
    }
    for _ in 0..16 {
        tokio::task::yield_now().await;
    }
    let drain = storage.shutdown();
    assert_eq!(drain.accepted, drain.committed);
    assert_eq!(drain.failed, 0);
    assert!(
        drain.committed >= 512,
        "the full queue must be drained: {drain:?}"
    );
    let mut committed = 0_u32;
    let mut rejected = 0_u32;
    for task in tasks {
        match task.await.unwrap() {
            Ok(true) => committed += 1,
            Ok(false) => panic!("no duplicate insert is possible"),
            Err(StorageError::HistoryActorClosed) => rejected += 1,
            Err(error) => panic!("unexpected receipt: {error}"),
        }
    }
    assert_eq!(committed + rejected, 600);
    assert_eq!(u64::from(committed), drain.committed);
    eprintln!("overflow burst: committed={committed} rejected={rejected}");
    assert!(wait_actor_threads(0), "orphan actor threads");
    drop(storage);
    let (storage, _) = open(dir.path());
    assert_eq!(
        storage.history().stats().await.unwrap().chat_messages,
        before + u64::from(committed)
    );
    storage.shutdown();
    assert!(wait_actor_threads(0), "orphan actor threads");
}
