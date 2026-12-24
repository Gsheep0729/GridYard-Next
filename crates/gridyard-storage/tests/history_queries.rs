// SPDX-License-Identifier: MIT OR Apache-2.0
//! 历史库公开 API 的读写口径（`03` §3.1、`DEC-008`）：会话 / 条目 / 聊天 / 对端展示缓存的落库、
//! 幂等与覆盖、终态更新、按对端筛选与游标分页（倒序）、字段级校验在 Rust 侧拒绝、外键与唯一约束
//! 由数据库兜底，以及库中被人工改坏的偏好值的读取口径。

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "集成测试代码"
)]

mod common;

use common::*;
use gridyard_storage::{
    ChatDeliveryState, ChatFilter, ItemState, MAX_CHAT_BODY_BYTES, MAX_DISPLAY_NAME_BYTES,
    MAX_LIST_LIMIT, PeerTier, PreferenceKey, SessionDirection, SessionFilter, StorageError,
    TerminalState,
};

const UNKNOWN_SESSION: &str = "ffffffffffffffffffffffffffffffff";
const UNKNOWN_MESSAGE: &str = "00000000-0000-0000-0000-ffffffffffff";

fn invalid<T: std::fmt::Debug>(result: Result<T, StorageError>, field: &str) {
    match result {
        Err(StorageError::InvalidArgument { field: actual }) => assert_eq!(actual, field),
        other => panic!("expected InvalidArgument({field}), got {other:?}"),
    }
}

#[tokio::test]
async fn sessions_items_and_chat_round_trip_with_filters_and_pagination() {
    let dir = TempDir::new("history-queries");
    let (storage, _) = open(dir.path());
    let history = storage.history();

    // 会话：偶数序号属对端 A、奇数属对端 B，创建时刻随序号递增
    for index in 0..5_u32 {
        let mut row = session(index);
        if index % 2 == 1 {
            row.peer_id = Some(PEER_B.to_owned());
        }
        history.insert_session(row).await.unwrap();
    }
    // 主键重复：数据库约束兜底
    assert!(matches!(
        history.insert_session(session(0)).await,
        Err(StorageError::Constraint)
    ));
    assert_eq!(
        history.insert_session(session(0)).await.unwrap_err().code(),
        "ProtocolViolation"
    );
    // Web 门户接收：`peer_id` 必须为空
    let mut web = session(90);
    web.direction = SessionDirection::WebRecv;
    web.peer_id = None;
    web.transport_tier = gridyard_storage::TransportTier::WebPortal;
    history.insert_session(web).await.unwrap();

    // 条目：倒序插入，读回按 `file_index` 升序
    for index in 0..5_u32 {
        for file in (0..3_u32).rev() {
            history
                .upsert_transfer_item(item(index, file))
                .await
                .unwrap();
        }
    }
    // 覆盖更新同一 `(session_id, file_index)`
    let mut updated = item(0, 1);
    updated.size_bytes = 4096;
    updated.item_state = ItemState::Failed;
    updated.error_code = Some("DiskFull".to_owned());
    history.upsert_transfer_item(updated.clone()).await.unwrap();
    // 外键：条目引用的会话必须存在
    let mut orphan = item(0, 9);
    orphan.session_id = UNKNOWN_SESSION.to_owned();
    assert!(matches!(
        history.upsert_transfer_item(orphan).await,
        Err(StorageError::Constraint)
    ));

    // 终态更新
    let session0 = session(0).session_id;
    assert!(
        history
            .finish_session(
                session0.clone(),
                TerminalState::Failed,
                1,
                2,
                1_700_000_000_999
            )
            .await
            .unwrap()
    );
    assert!(
        !history
            .finish_session(
                UNKNOWN_SESSION.to_owned(),
                TerminalState::Cancelled,
                0,
                0,
                1
            )
            .await
            .unwrap()
    );
    let got = history
        .get_session(session0.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got.terminal_state, TerminalState::Failed);
    assert_eq!((got.saved_files, got.failed_files), (1, 2));
    assert_eq!(got.finished_at_ms, Some(1_700_000_000_999));
    assert_eq!(
        history
            .get_session(UNKNOWN_SESSION.to_owned())
            .await
            .unwrap(),
        None
    );
    invalid(
        history.get_session("not-hex".to_owned()).await,
        "session_id",
    );
    let items = history.list_transfer_items(session0.clone()).await.unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(
        items.iter().map(|item| item.file_index).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert_eq!(items[1], updated);

    // 会话列表：按创建时刻倒序；对端筛选；`before` 游标为严格小于；`limit` 截断
    let all = history
        .list_sessions(SessionFilter::default())
        .await
        .unwrap();
    assert_eq!(all.len(), 6);
    assert!(
        all.windows(2)
            .all(|pair| pair[0].created_at_ms > pair[1].created_at_ms)
    );
    let of_b = history
        .list_sessions(SessionFilter {
            peer_id: Some(owned(PEER_B)),
            ..SessionFilter::default()
        })
        .await
        .unwrap();
    assert_eq!(of_b.len(), 2);
    assert!(
        of_b.iter()
            .all(|row| row.peer_id.as_deref() == Some(PEER_B))
    );
    let older = history
        .list_sessions(SessionFilter {
            before_created_ms: Some(session(3).created_at_ms),
            limit: 100,
            ..SessionFilter::default()
        })
        .await
        .unwrap();
    // 序号 0、1、2 早于序号 3（序号 90 的 Web 门户会话晚于它，不在页内）
    assert_eq!(older.len(), 3);
    assert!(
        older
            .iter()
            .all(|row| row.created_at_ms < session(3).created_at_ms)
    );
    let newest_two = history
        .list_sessions(SessionFilter {
            limit: 2,
            ..SessionFilter::default()
        })
        .await
        .unwrap();
    assert_eq!(
        newest_two
            .iter()
            .map(|row| row.created_at_ms)
            .collect::<Vec<_>>(),
        [session(90).created_at_ms, session(4).created_at_ms]
    );
    for (filter, field) in [
        (
            SessionFilter {
                limit: 0,
                ..SessionFilter::default()
            },
            "limit",
        ),
        (
            SessionFilter {
                limit: MAX_LIST_LIMIT + 1,
                ..SessionFilter::default()
            },
            "limit",
        ),
        (
            SessionFilter {
                peer_id: Some("not-hex".to_owned()),
                ..SessionFilter::default()
            },
            "peer_id",
        ),
    ] {
        invalid(history.list_sessions(filter).await, field);
    }

    // 聊天：前 30 条属对端 A、后 10 条属对端 B；`msg_id` 幂等；送达状态更新
    for index in 0..30 {
        assert!(history.insert_chat_message(chat(index)).await.unwrap());
    }
    for index in 30..40 {
        let mut row = chat(index);
        row.peer_id = owned(PEER_B);
        assert!(history.insert_chat_message(row).await.unwrap());
    }
    assert!(
        !history.insert_chat_message(chat(5)).await.unwrap(),
        "a duplicate msg_id must not be written twice"
    );
    assert!(
        history
            .update_chat_delivery(chat(7).msg_id.clone(), ChatDeliveryState::Delivered)
            .await
            .unwrap()
    );
    assert!(
        !history
            .update_chat_delivery(UNKNOWN_MESSAGE.to_owned(), ChatDeliveryState::Delivered)
            .await
            .unwrap()
    );
    invalid(
        history
            .update_chat_delivery("nope".to_owned(), ChatDeliveryState::Delivered)
            .await,
        "msg_id",
    );
    let chats = history.list_chat_messages(all_chat()).await.unwrap();
    assert_eq!(chats.len(), 40);
    assert!(chats.windows(2).all(|pair| pair[0].utc_ms > pair[1].utc_ms));
    assert_eq!(chats[39].msg_id, chat(0).msg_id);
    assert_eq!(
        chats
            .iter()
            .find(|row| row.msg_id == chat(7).msg_id)
            .map(|row| row.delivery_state),
        Some(ChatDeliveryState::Delivered)
    );
    assert_eq!(
        chats
            .iter()
            .find(|row| row.msg_id == chat(8).msg_id)
            .map(|row| row.delivery_state),
        Some(ChatDeliveryState::Sent)
    );
    let chats_of_b = history
        .list_chat_messages(ChatFilter {
            peer_id: Some(owned(PEER_B)),
            limit: 100,
            ..ChatFilter::default()
        })
        .await
        .unwrap();
    assert_eq!(chats_of_b.len(), 10);
    // 游标分页：从最新一条往回翻，每页 16 条，无缝且不重复
    let mut cursor: Option<(u64, String)> = None;
    let mut pages: Vec<usize> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    loop {
        let page = history
            .list_chat_messages(ChatFilter {
                before_utc_ms: cursor.as_ref().map(|(utc_ms, _)| *utc_ms),
                before_msg_id: cursor.as_ref().map(|(_, msg_id)| msg_id.clone()),
                peer_id: Some(owned(PEER_A)),
                limit: 16,
            })
            .await
            .unwrap();
        if page.is_empty() {
            break;
        }
        pages.push(page.len());
        for row in &page {
            assert!(seen.insert(row.msg_id.clone()));
        }
        let last = page.last().unwrap();
        cursor = Some((last.utc_ms, last.msg_id.clone()));
    }
    assert_eq!(pages, [16, 14]);
    assert_eq!(seen.len(), 30);

    // 同毫秒复合游标：排序键相同的记录跨页时不得遗漏。
    for index in 40..43 {
        let mut row = chat(index);
        row.utc_ms = 1_700_000_100_000;
        history.insert_chat_message(row).await.unwrap();
    }
    let first = history
        .list_chat_messages(ChatFilter {
            peer_id: Some(owned(PEER_A)),
            limit: 2,
            ..ChatFilter::default()
        })
        .await
        .unwrap();
    let last = first.last().unwrap();
    let second = history
        .list_chat_messages(ChatFilter {
            peer_id: Some(owned(PEER_A)),
            before_utc_ms: Some(last.utc_ms),
            before_msg_id: Some(last.msg_id.clone()),
            limit: 2,
        })
        .await
        .unwrap();
    assert_eq!(first.len(), 2);
    assert_eq!(second.first().unwrap().msg_id, chat(40).msg_id);
    let same_ms_ids: std::collections::BTreeSet<_> = first
        .iter()
        .chain(second.iter())
        .filter(|row| row.utc_ms == last.utc_ms)
        .map(|row| row.msg_id.clone())
        .collect();
    assert_eq!(
        same_ms_ids,
        [chat(40).msg_id, chat(41).msg_id, chat(42).msg_id]
            .into_iter()
            .collect()
    );
    let newest = history
        .list_chat_messages(ChatFilter {
            limit: 3,
            ..ChatFilter::default()
        })
        .await
        .unwrap();
    assert_eq!(
        newest
            .iter()
            .map(|row| row.body.clone())
            .collect::<Vec<_>>(),
        ["message 42", "message 41", "message 40"]
    );
    invalid(
        history
            .list_chat_messages(ChatFilter {
                limit: 0,
                ..ChatFilter::default()
            })
            .await,
        "limit",
    );

    // 对端展示缓存：按最近可见时刻倒序、同刻按 peer_id 升序；覆盖更新
    for (peer, name, seen_at) in [
        (PEER_A, "Alice", 100_u64),
        (PEER_B, "Bob", 300),
        (PEER_C, "Carol", 200),
    ] {
        let row = gridyard_storage::PeerCacheEntry {
            peer_id: owned(peer),
            display_name: name.to_owned(),
            last_seen_ms: seen_at,
            last_tier: Some(PeerTier::Direct),
        };
        history.upsert_peer_cache(row).await.unwrap();
    }
    let cache = history.list_peer_cache().await.unwrap();
    assert_eq!(
        cache
            .iter()
            .map(|row| row.display_name.as_str())
            .collect::<Vec<_>>(),
        ["Bob", "Carol", "Alice"]
    );
    let mut again = peer_cache(PEER_A, "Alicia");
    again.last_seen_ms = 400;
    history.upsert_peer_cache(again.clone()).await.unwrap();
    let cache = history.list_peer_cache().await.unwrap();
    assert_eq!(cache.len(), 3);
    assert_eq!(cache[0], again);
    assert_eq!(cache[0].last_tier, Some(PeerTier::Direct));

    // 统计
    let stats = history.stats().await.unwrap();
    assert_eq!(
        (
            stats.transfer_sessions,
            stats.transfer_items,
            stats.chat_messages,
            stats.peer_cache_entries
        ),
        (6, 15, 43, 3)
    );

    // 字段级校验：不合法的行在 Rust 侧即被拒绝（`InvalidArgument{field}`），不触达数据库
    let mut bad = session(200);
    bad.direction = SessionDirection::WebRecv;
    bad.transport_tier = gridyard_storage::TransportTier::WebPortal;
    invalid(history.insert_session(bad).await, "peer_id");
    let mut bad = session(201);
    bad.generation = 0;
    invalid(history.insert_session(bad).await, "generation");
    let mut bad = item(0, 20);
    bad.rel_path = "../escape.txt".to_owned();
    invalid(history.upsert_transfer_item(bad).await, "rel_path");
    let mut bad = item(0, 20);
    bad.final_name = Some("a/b.txt".to_owned());
    invalid(history.upsert_transfer_item(bad).await, "final_name");
    let mut bad = item(0, 20);
    bad.blake3_root = Some("not-hex".to_owned());
    invalid(history.upsert_transfer_item(bad).await, "blake3_root");
    let mut bad = item(0, 20);
    bad.error_code = Some("disk full".to_owned());
    invalid(history.upsert_transfer_item(bad).await, "error_code");
    let mut bad = chat(500);
    bad.msg_id = bad.msg_id.to_uppercase();
    invalid(history.insert_chat_message(bad).await, "msg_id");
    let mut bad = chat(501);
    bad.body.push('\0');
    invalid(history.insert_chat_message(bad).await, "body");
    let mut bad = chat(502);
    bad.body = "x".repeat(MAX_CHAT_BODY_BYTES + 1);
    invalid(history.insert_chat_message(bad).await, "body");
    let bad = peer_cache(PEER_A, "");
    invalid(history.upsert_peer_cache(bad).await, "display_name");
    let bad = peer_cache(PEER_A, &"x".repeat(MAX_DISPLAY_NAME_BYTES + 1));
    invalid(history.upsert_peer_cache(bad).await, "display_name");
    // 超出 i64 的 u64：Rust 侧拒绝，绝不依赖 SQLite 的静默降级
    let mut bad = chat(503);
    bad.utc_ms = u64::MAX;
    invalid(history.insert_chat_message(bad).await, "utc_ms");
    assert!(
        !history
            .finish_session(session0.clone(), TerminalState::Cancelled, u64::MAX, 0, 1)
            .await
            .is_ok()
    );
    assert_eq!(history.stats().await.unwrap(), stats);
    // 被拒绝的终态更新没有改动会话
    assert_eq!(
        history
            .get_session(session0)
            .await
            .unwrap()
            .unwrap()
            .terminal_state,
        TerminalState::Failed
    );

    storage.shutdown();
}

#[tokio::test]
async fn session_cursor_keeps_same_millisecond_rows() {
    let dir = TempDir::new("history-session-cursor");
    let (storage, _) = open(dir.path());
    let history = storage.history();
    let same_ms = 1_700_000_100_000;

    for index in 100..103 {
        let mut row = session(index);
        row.created_at_ms = same_ms;
        row.finished_at_ms = Some(same_ms + 1);
        history.insert_session(row).await.unwrap();
    }

    let first = history
        .list_sessions(SessionFilter {
            limit: 2,
            ..SessionFilter::default()
        })
        .await
        .unwrap();
    assert_eq!(first.len(), 2);
    assert!(first.iter().all(|row| row.created_at_ms == same_ms));
    let last = first.last().unwrap();

    let second = history
        .list_sessions(SessionFilter {
            before_created_ms: Some(last.created_at_ms),
            before_session_id: Some(last.session_id.clone()),
            limit: 2,
            ..SessionFilter::default()
        })
        .await
        .unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].created_at_ms, same_ms);

    let observed: std::collections::BTreeSet<_> = first
        .iter()
        .chain(second.iter())
        .map(|row| row.session_id.clone())
        .collect();
    let expected: std::collections::BTreeSet<_> =
        (100..103).map(|index| session(index).session_id).collect();
    assert_eq!(observed, expected);
    storage.shutdown();
}

#[tokio::test]
async fn stored_preference_value_tampered_on_disk_is_reported_not_silently_defaulted() {
    let dir = TempDir::new("history-prefs-tampered");
    let (storage, _) = open(dir.path());
    let history = storage.history();
    let samples = [
        (PreferenceKey::ResumeTtlHours, serde_json::json!(24)),
        (PreferenceKey::WebPortalPort, serde_json::json!(8443)),
        (PreferenceKey::Appearance, serde_json::json!("dark")),
    ];
    for (key, json) in samples {
        let value = gridyard_storage::PreferenceValue::parse(key, &json).unwrap();
        history.set_preference(value).await.unwrap();
    }
    {
        let connection = raw_open(&dir.path().join("gridyard.db"));
        connection
            .execute_batch(
                "UPDATE app_preferences SET value_json = 'not json' WHERE key = 'web_portal_port';
                 UPDATE app_preferences SET value_json = '999999' WHERE key = 'resume_ttl_hours';
                 UPDATE app_preferences SET value_json = '\"turquoise\"' WHERE key = 'appearance';",
            )
            .unwrap();
        connection.close().unwrap();
    }
    // 读取如实报错：不把改坏的值静默当成「未设置」
    assert_eq!(
        history
            .get_preference(PreferenceKey::WebPortalPort)
            .await
            .unwrap_err()
            .code(),
        "CodecError"
    );
    invalid(
        history.get_preference(PreferenceKey::ResumeTtlHours).await,
        "resume_ttl_hours",
    );
    assert_eq!(
        history
            .get_preference(PreferenceKey::Appearance)
            .await
            .unwrap_err()
            .code(),
        "CodecError"
    );
    // 导出跳过无法表示的键，其余键照常；重新写入合法值即恢复
    let exported = history.export_backup().await.unwrap();
    assert!(exported.app_preferences.entries().is_empty());
    history
        .set_preference(gridyard_storage::PreferenceValue::WebPortalPort(9443))
        .await
        .unwrap();
    assert_eq!(
        history
            .get_preference(PreferenceKey::WebPortalPort)
            .await
            .unwrap(),
        Some(gridyard_storage::PreferenceValue::WebPortalPort(9443))
    );
    storage.shutdown();
}
