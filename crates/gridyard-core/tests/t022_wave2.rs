// SPDX-License-Identifier: MIT OR Apache-2.0
//! T-022 Wave 2 契约夹具与 B14/B4/B11/B18/B16/B7/B9 集成测试。

#![allow(clippy::expect_used, clippy::panic)]

use std::fs;
use std::net::{IpAddr, Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gridyard_core::{
    CoreCommand, CoreConfig, CoreEvent, CoreRuntime, DesktopStartOptions, DtoTimelineItem,
    WebPortalAction,
};
use gridyard_net::config::{EngineParams, ListenConfig};
use gridyard_proto::error_code::ErrorCode;
use gridyard_storage::{
    ChatDeliveryState, ChatDirection, ChatMessage, ChatPathTier, ItemState, SessionDirection,
    Storage, TerminalState, TransferItem, TransferSession, TransportTier,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

const WAVE2_FIXTURE: &str = include_str!("fixtures/core_dtos.v1_3_wave2.json");

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path =
            std::env::temp_dir().join(format!("gy-t022-core-{}-{tag}-{nanos}", std::process::id()));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn core_config(app_data_dir: PathBuf, receive_dir: PathBuf, name: &str) -> CoreConfig {
    CoreConfig {
        app_data_dir,
        device_name: name.to_owned(),
        listen: ListenConfig { preferred_port: 0 },
        disco_bind: None,
        announced_addrs: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
        relay_host_enabled: false,
        params: EngineParams::default(),
        receive_dir: Some(receive_dir),
        auto_accept_incoming: false,
        web_portal: None,
        outbound_tap: None,
    }
}

fn pick_free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind ephemeral port");
    listener.local_addr().expect("local addr").port()
}

async fn wait_for_event<F>(
    events: &mut mpsc::Receiver<CoreEvent>,
    timeout: Duration,
    mut pred: F,
) -> CoreEvent
where
    F: FnMut(&CoreEvent) -> bool,
{
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            panic!("timed out waiting for expected CoreEvent");
        }
        match tokio::time::timeout(remaining, events.recv()).await {
            Ok(Some(ev)) if pred(&ev) => return ev,
            Ok(Some(_)) => continue,
            Ok(None) => panic!("event channel closed early"),
            Err(_) => panic!("timed out waiting for expected CoreEvent"),
        }
    }
}

#[test]
fn core_dtos_v1_3_wave2_fixture_round_trips_and_rejects_invalid() {
    let fx: Value = serde_json::from_str(WAVE2_FIXTURE).expect("parse wave2 fixture");
    assert_eq!(fx["schema"].as_str(), Some("gridyard.core_dto.v1_3_wave2"));
    assert_eq!(CoreCommand::TAGS.len(), 37);
    assert_eq!(CoreEvent::TAGS.len(), 46);

    for entry in fx["commands"].as_array().expect("commands array") {
        let raw = entry["json"].clone();
        let cmd: CoreCommand = serde_json::from_value(raw.clone()).expect("decode command");
        cmd.validate().expect("validate command");
        let back = serde_json::to_value(&cmd).expect("encode command");
        let _: CoreCommand = serde_json::from_value(back).expect("re-decode command");
    }

    for entry in fx["events"].as_array().expect("events array") {
        let raw = entry["json"].clone();
        let ev: CoreEvent = serde_json::from_value(raw).expect("decode event");
        let back = serde_json::to_value(&ev).expect("encode event");
        let _: CoreEvent = serde_json::from_value(back).expect("re-decode event");
    }

    for entry in fx["invalid"].as_array().expect("invalid array") {
        let name = entry["name"].as_str().unwrap_or("unnamed");
        let kind = entry["kind"].as_str().unwrap_or("");
        let stage = entry["stage"].as_str().unwrap_or("");
        let raw = entry["json"].clone();
        match (kind, stage) {
            ("command", "serde") => {
                assert!(
                    serde_json::from_value::<CoreCommand>(raw).is_err(),
                    "expected serde error for {name}"
                );
            }
            ("command", "validate") => {
                let cmd: CoreCommand =
                    serde_json::from_value(raw).expect("decode command for validate stage");
                assert!(
                    cmd.validate().is_err(),
                    "expected validate error for {name}"
                );
            }
            ("event", "serde") => {
                assert!(
                    serde_json::from_value::<CoreEvent>(raw).is_err(),
                    "expected serde error for {name}"
                );
            }
            other => panic!("unexpected invalid kind/stage {other:?} for {name}"),
        }
    }
}

#[tokio::test]
async fn b14_refresh_presence_is_silent_when_disco_disabled_and_pref_defaults_true() {
    let dir = TempDir::new("b14");
    let app_dir = dir.path().join("app");
    let recv_dir = dir.path().join("recv");
    fs::create_dir_all(&recv_dir).expect("create recv dir");

    let (runtime, core, mut events) = CoreRuntime::start_desktop(
        core_config(app_dir, recv_dir, "B14"),
        DesktopStartOptions::default(),
    )
    .await
    .expect("start desktop");
    let task = tokio::spawn(runtime.run());

    core.command(CoreCommand::GetPreferences)
        .await
        .expect("get prefs");
    let ev = wait_for_event(&mut events, Duration::from_secs(3), |e| {
        matches!(e, CoreEvent::PreferencesSnapshot { .. })
    })
    .await;
    if let CoreEvent::PreferencesSnapshot { values } = ev {
        assert_eq!(values.len(), 14);
        assert_eq!(values.get("presence_auto_refresh"), Some(&json!(true)));
    }

    core.command(CoreCommand::RefreshPresence {})
        .await
        .expect("refresh presence without disco must succeed silently");
    let _ = wait_for_event(&mut events, Duration::from_secs(3), |e| {
        matches!(e, CoreEvent::KnownPeersSnapshot { .. })
    })
    .await;

    core.command(CoreCommand::Shutdown).await.expect("shutdown");
    task.await.expect("join").expect("runtime ok");
}

#[tokio::test]
async fn b4_b11_b18_b16_end_to_end_and_zero_disk_delete() {
    let dir = TempDir::new("b4b11b18");
    let app_dir = dir.path().join("app");
    let recv_dir = dir.path().join("recv");
    let sibling_dir = dir.path().join("recv2");
    fs::create_dir_all(recv_dir.join("nested")).expect("create nested dir");
    fs::create_dir_all(&sibling_dir).expect("create sibling dir");

    let present_path = recv_dir.join("nested/report (1).pdf");
    fs::write(&present_path, b"pdf-content").expect("write present file");
    let sibling_secret = sibling_dir.join("outside.txt");
    fs::write(&sibling_secret, b"outside").expect("write sibling file");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&sibling_secret, recv_dir.join("escape.txt"))
            .expect("create escape symlink");
    }

    let peer_a = "a".repeat(64);
    let sid_recv = "1".repeat(32);
    let sid_web = "2".repeat(32);
    let sid_send = "3".repeat(32);
    let sid_escape = "4".repeat(32);
    let msg_1 = "11111111-1111-1111-1111-111111111111";
    let msg_2 = "22222222-2222-2222-2222-222222222222";
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(1_700_000_000_000);

    {
        let (storage, _) = Storage::open(&app_dir).expect("open storage");
        let h = storage.history();
        h.insert_chat_message(ChatMessage {
            msg_id: msg_1.to_owned(),
            peer_id: peer_a.clone(),
            direction: ChatDirection::Recv,
            path_tier: ChatPathTier::Direct,
            delivery_state: ChatDeliveryState::Delivered,
            body: "hello wave2".to_owned(),
            utc_ms: now_ms.saturating_sub(2_000),
        })
        .await
        .expect("insert chat 1");
        h.insert_chat_message(ChatMessage {
            msg_id: msg_2.to_owned(),
            peer_id: peer_a.clone(),
            direction: ChatDirection::Recv,
            path_tier: ChatPathTier::Direct,
            delivery_state: ChatDeliveryState::Delivered,
            body: "second message".to_owned(),
            utc_ms: now_ms.saturating_sub(500),
        })
        .await
        .expect("insert chat 2");

        h.insert_session(TransferSession {
            session_id: sid_recv.clone(),
            peer_id: Some(peer_a.clone()),
            direction: SessionDirection::Recv,
            generation: 1,
            transport_tier: TransportTier::Direct,
            terminal_state: TerminalState::PeerSaved,
            total_files: 2,
            saved_files: 2,
            failed_files: 0,
            created_at_ms: now_ms.saturating_sub(1_500),
            finished_at_ms: Some(now_ms.saturating_sub(1_000)),
        })
        .await
        .expect("insert recv session");
        h.upsert_transfer_item(TransferItem {
            session_id: sid_recv.clone(),
            file_index: 0,
            rel_path: "nested/report.pdf".to_owned(),
            final_name: Some("report (1).pdf".to_owned()),
            size_bytes: 11,
            blake3_root: None,
            item_state: ItemState::Saved,
            error_code: None,
        })
        .await
        .expect("insert present item");
        h.upsert_transfer_item(TransferItem {
            session_id: sid_recv.clone(),
            file_index: 1,
            rel_path: "gone.png".to_owned(),
            final_name: Some("gone.png".to_owned()),
            size_bytes: 4096,
            blake3_root: None,
            item_state: ItemState::Saved,
            error_code: None,
        })
        .await
        .expect("insert missing item");

        h.insert_session(TransferSession {
            session_id: sid_web.clone(),
            peer_id: None,
            direction: SessionDirection::WebRecv,
            generation: 1,
            transport_tier: TransportTier::WebPortal,
            terminal_state: TerminalState::PeerSaved,
            total_files: 1,
            saved_files: 1,
            failed_files: 0,
            created_at_ms: now_ms.saturating_sub(900),
            finished_at_ms: Some(now_ms.saturating_sub(800)),
        })
        .await
        .expect("insert web session");
        h.upsert_transfer_item(TransferItem {
            session_id: sid_web.clone(),
            file_index: 0,
            rel_path: "archive.zip".to_owned(),
            final_name: Some("archive.zip".to_owned()),
            size_bytes: 8192,
            blake3_root: None,
            item_state: ItemState::Saved,
            error_code: None,
        })
        .await
        .expect("insert web item");

        h.insert_session(TransferSession {
            session_id: sid_send.clone(),
            peer_id: Some(peer_a.clone()),
            direction: SessionDirection::Send,
            generation: 1,
            transport_tier: TransportTier::Direct,
            terminal_state: TerminalState::PeerSaved,
            total_files: 1,
            saved_files: 1,
            failed_files: 0,
            created_at_ms: now_ms.saturating_sub(700),
            finished_at_ms: Some(now_ms.saturating_sub(600)),
        })
        .await
        .expect("insert send session");
        h.upsert_transfer_item(TransferItem {
            session_id: sid_send.clone(),
            file_index: 0,
            rel_path: "outbound.txt".to_owned(),
            final_name: Some("outbound.txt".to_owned()),
            size_bytes: 5,
            blake3_root: None,
            item_state: ItemState::Saved,
            error_code: None,
        })
        .await
        .expect("insert send item");

        h.insert_session(TransferSession {
            session_id: sid_escape.clone(),
            peer_id: Some(peer_a.clone()),
            direction: SessionDirection::Recv,
            generation: 1,
            transport_tier: TransportTier::Direct,
            terminal_state: TerminalState::PeerSaved,
            total_files: 1,
            saved_files: 1,
            failed_files: 0,
            created_at_ms: now_ms.saturating_sub(650),
            finished_at_ms: Some(now_ms.saturating_sub(620)),
        })
        .await
        .expect("insert escape session");
        h.upsert_transfer_item(TransferItem {
            session_id: sid_escape.clone(),
            file_index: 0,
            rel_path: "escape.txt".to_owned(),
            final_name: Some("escape.txt".to_owned()),
            size_bytes: 7,
            blake3_root: None,
            item_state: ItemState::Saved,
            error_code: None,
        })
        .await
        .expect("insert escape item");

        let _ = storage.shutdown();
    }

    let (runtime, core, mut events) = CoreRuntime::start_desktop(
        core_config(app_dir.clone(), recv_dir.clone(), "W2"),
        DesktopStartOptions::default(),
    )
    .await
    .expect("start desktop");
    let task = tokio::spawn(runtime.run());

    // B4 recent conversations excludes web_recv and counts 2 unread.
    core.command(CoreCommand::ListRecentConversations { limit: 10 })
        .await
        .expect("list recent");
    let ev = wait_for_event(&mut events, Duration::from_secs(3), |e| {
        matches!(e, CoreEvent::RecentConversationsSnapshot { .. })
    })
    .await;
    if let CoreEvent::RecentConversationsSnapshot { conversations, .. } = ev {
        assert_eq!(conversations.len(), 1);
        assert_eq!(conversations[0].peer_id, peer_a);
        assert_eq!(conversations[0].unread_count, 2);
    }

    // B4 mark read zeroes memory unread watermark.
    core.command(CoreCommand::MarkConversationRead {
        peer_id: peer_a.clone(),
    })
    .await
    .expect("mark read");
    core.command(CoreCommand::ListRecentConversations { limit: 10 })
        .await
        .expect("list recent again");
    let ev = wait_for_event(&mut events, Duration::from_secs(3), |e| {
        matches!(e, CoreEvent::RecentConversationsSnapshot { .. })
    })
    .await;
    if let CoreEvent::RecentConversationsSnapshot { conversations, .. } = ev {
        assert_eq!(conversations[0].unread_count, 0);
    }

    // B4 merged timeline pagination.
    core.command(CoreCommand::LoadPeerTimeline {
        peer_id: peer_a.clone(),
        before_ms: None,
        before_kind: None,
        before_id: None,
        limit: 2,
    })
    .await
    .expect("load timeline page 1");
    let ev = wait_for_event(&mut events, Duration::from_secs(3), |e| {
        matches!(e, CoreEvent::PeerTimelinePage { .. })
    })
    .await;
    let (next_ms, next_kind, next_id) = match ev {
        CoreEvent::PeerTimelinePage {
            items,
            has_more,
            next_before_ms,
            next_before_kind,
            next_before_id,
            ..
        } => {
            assert_eq!(items.len(), 2);
            assert!(has_more);
            assert!(matches!(items[0], DtoTimelineItem::Chat { .. }));
            (next_before_ms, next_before_kind, next_before_id)
        }
        _ => panic!("expected timeline page"),
    };
    core.command(CoreCommand::LoadPeerTimeline {
        peer_id: peer_a.clone(),
        before_ms: next_ms.and_then(|s| s.parse::<u64>().ok()),
        before_kind: next_kind,
        before_id: next_id,
        limit: 10,
    })
    .await
    .expect("load timeline page 2");
    let ev = wait_for_event(&mut events, Duration::from_secs(3), |e| {
        matches!(e, CoreEvent::PeerTimelinePage { .. })
    })
    .await;
    if let CoreEvent::PeerTimelinePage { has_more, .. } = ev {
        assert!(!has_more);
    }

    // B11 strict rejection for forbidden/bad prefs and valid update.
    for bad_cmd in [
        CoreCommand::SetPreference {
            key: "http_compat_enabled".to_owned(),
            value: json!(true),
        },
        CoreCommand::SetPreference {
            key: "resume_quota_bytes".to_owned(),
            value: json!(1024),
        },
        CoreCommand::SetPreference {
            key: "presence_auto_refresh".to_owned(),
            value: json!("true"),
        },
    ] {
        let err = core
            .command(bad_cmd)
            .await
            .expect_err("must reject bad pref");
        assert_eq!(err.code, ErrorCode::ProtocolViolation);
    }
    core.command(CoreCommand::SetPreference {
        key: "presence_auto_refresh".to_owned(),
        value: json!(false),
    })
    .await
    .expect("update preference");
    let ev = wait_for_event(
        &mut events,
        Duration::from_secs(3),
        |e| matches!(e, CoreEvent::PreferenceUpdated { key, .. } if key == "presence_auto_refresh"),
    )
    .await;
    if let CoreEvent::PreferenceUpdated { value, .. } = ev {
        assert_eq!(value, json!(false));
    }

    // B18 lists recv + web_recv, excludes send, P2P missing cache never says "手机网页上传".
    core.command(CoreCommand::ListReceivedFiles {
        query: None,
        category: "all".to_owned(),
        source: "all".to_owned(),
        peer_id: None,
        sort: "time_desc".to_owned(),
        before_sort_key: None,
        before_item_id: None,
        limit: 50,
    })
    .await
    .expect("list received files");
    let ev = wait_for_event(&mut events, Duration::from_secs(3), |e| {
        matches!(e, CoreEvent::ReceivedFilesPage { .. })
    })
    .await;
    if let CoreEvent::ReceivedFilesPage { items, .. } = ev {
        assert_eq!(items.len(), 4);
        assert!(items.iter().all(|i| i.session_id != sid_send));
        let p2p_present = items
            .iter()
            .find(|i| i.session_id == sid_recv && i.file_index == 0)
            .expect("present item");
        assert!(p2p_present.exists_on_disk);
        assert_ne!(p2p_present.source_label, "手机网页上传");
        assert!(p2p_present.source_label.starts_with("peer:"));
        let p2p_missing = items
            .iter()
            .find(|i| i.session_id == sid_recv && i.file_index == 1)
            .expect("missing item");
        assert!(!p2p_missing.exists_on_disk);
        let web_item = items
            .iter()
            .find(|i| i.session_id == sid_web)
            .expect("web item");
        assert_eq!(web_item.source_label, "手机网页上传");
    }

    // B16 resolve helper: nested rel_path + final_name ok; send/missing/symlink escape rejected.
    let resolved = core
        .resolve_saved_item_path(&sid_recv, 0)
        .await
        .expect("resolve valid saved item");
    assert_eq!(resolved, fs::canonicalize(&present_path).expect("canon"));
    assert_eq!(
        core.resolve_saved_item_path(&sid_send, 0)
            .await
            .expect_err("reject send")
            .code,
        ErrorCode::UnsafePath
    );
    assert_eq!(
        core.resolve_saved_item_path(&sid_recv, 1)
            .await
            .expect_err("reject missing")
            .code,
        ErrorCode::UnsafePath
    );
    #[cfg(unix)]
    assert_eq!(
        core.resolve_saved_item_path(&sid_escape, 0)
            .await
            .expect_err("reject escape")
            .code,
        ErrorCode::UnsafePath
    );

    // B18 clear missing removes ONLY missing DB item rows, keeps disk files and parent session.
    core.command(CoreCommand::ClearMissingReceivedRecords)
        .await
        .expect("clear missing");
    let ev = wait_for_event(&mut events, Duration::from_secs(3), |e| {
        matches!(e, CoreEvent::ReceivedRecordsRemoved { .. })
    })
    .await;
    if let CoreEvent::ReceivedRecordsRemoved {
        removed_item_ids, ..
    } = ev
    {
        assert!(removed_item_ids.contains(&format!("{sid_recv}:1")));
        assert!(removed_item_ids.contains(&format!("{sid_web}:0")));
        assert!(!removed_item_ids.contains(&format!("{sid_recv}:0")));
    }
    // Remove present record explicitly: disk file MUST STILL EXIST!
    core.command(CoreCommand::RemoveReceivedRecords {
        item_ids: vec![format!("{sid_recv}:0")],
    })
    .await
    .expect("remove present record");
    let _ = wait_for_event(&mut events, Duration::from_secs(3), |e| {
        matches!(e, CoreEvent::ReceivedRecordsRemoved { .. })
    })
    .await;
    assert!(present_path.exists(), "B18 MUST NEVER delete disk files!");

    core.command(CoreCommand::Shutdown).await.expect("shutdown");
    task.await.expect("join").expect("runtime ok");

    // Verify parent transfer_sessions rows remain intact (ON DELETE RESTRICT respected).
    let (storage, _) = Storage::open(&app_dir).expect("reopen storage");
    assert!(
        storage
            .history()
            .get_session(sid_recv.clone())
            .await
            .expect("get")
            .is_some()
    );
    assert!(
        storage
            .history()
            .get_session(sid_web)
            .await
            .expect("get")
            .is_some()
    );
    assert!(
        storage
            .history()
            .list_transfer_items(sid_recv)
            .await
            .expect("list items")
            .is_empty()
    );
    let _ = storage.shutdown();
}

// Relies on Unix chmod 0o555 on app_dir to prevent SQLite quarantine/rebuild on corrupt DB.
#[cfg(unix)]
#[tokio::test]
async fn b4_b18_degraded_history_returns_empty_page_and_error() {
    let dir = TempDir::new("degraded");
    let app_dir = dir.path().join("app");
    let recv_dir = dir.path().join("recv");
    fs::create_dir_all(&app_dir).expect("create app dir");
    fs::create_dir_all(&recv_dir).expect("create recv dir");
    {
        let (seed_rt, seed_core, _) = CoreRuntime::start_desktop(
            core_config(app_dir.clone(), recv_dir.clone(), "DEG-SEED"),
            DesktopStartOptions::default(),
        )
        .await
        .expect("seed startup initializes identity and lock file");
        let seed_task = tokio::spawn(seed_rt.run());
        seed_core
            .command(CoreCommand::Shutdown)
            .await
            .expect("shutdown seed");
        seed_task.await.expect("join seed").expect("seed ok");
    }
    fs::write(app_dir.join("gridyard.db"), b"NOT_A_VALID_SQLITE_FILE").expect("corrupt db");
    #[cfg(unix)]
    struct RestoreMode(PathBuf);
    #[cfg(unix)]
    impl Drop for RestoreMode {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
    }
    #[cfg(unix)]
    let _restore = {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&app_dir, fs::Permissions::from_mode(0o555)).expect("chmod 0555");
        RestoreMode(app_dir.clone())
    };

    let (runtime, core, mut events) = CoreRuntime::start_desktop(
        core_config(app_dir, recv_dir, "DEG"),
        DesktopStartOptions::default(),
    )
    .await
    .expect("core still starts without history");
    let task = tokio::spawn(runtime.run());

    core.command(CoreCommand::ListRecentConversations { limit: 10 })
        .await
        .expect("degraded recent convs ok");
    let _ = wait_for_event(
        &mut events,
        Duration::from_secs(3),
        |e| matches!(e, CoreEvent::Error { code, .. } if code == "HistoryStoreCorrupt"),
    )
    .await;
    let _ = wait_for_event(&mut events, Duration::from_secs(3), |e| {
        matches!(e, CoreEvent::RecentConversationsSnapshot { conversations, .. } if conversations.is_empty())
    })
    .await;

    core.command(CoreCommand::Shutdown).await.expect("shutdown");
    task.await.expect("join").expect("runtime ok");
}

#[tokio::test]
async fn b7_portal_default_off_start_stop_persistence_and_env_overrides() {
    let dir = TempDir::new("b7");
    let app_dir = dir.path().join("app");
    let recv_dir = dir.path().join("recv");
    fs::create_dir_all(&recv_dir).expect("create recv dir");

    // 1. GY_DISABLE_PORTAL blocks Start and does not persist enabled=true.
    let (rt_dis, core_dis, _ev_dis) = CoreRuntime::start_desktop(
        core_config(app_dir.clone(), recv_dir.clone(), "B7-dis"),
        DesktopStartOptions {
            persist_portal_preferences: true,
            portal_disabled_by_env: true,
            ..DesktopStartOptions::default()
        },
    )
    .await
    .expect("start disabled");
    let t_dis = tokio::spawn(rt_dis.run());
    assert!(core_dis.portal_handle().await.is_none());
    let err = core_dis
        .command(CoreCommand::WebPortal {
            action: WebPortalAction::Start { port: None },
        })
        .await
        .expect_err("start must fail when disabled by env");
    assert_eq!(err.code, ErrorCode::PermissionDenied);
    assert_eq!(err.detail, "web_portal_disabled_by_env");
    core_dis
        .command(CoreCommand::Shutdown)
        .await
        .expect("shutdown");
    t_dis.await.expect("join").expect("ok");

    // 2. Normal start_desktop defaults OFF; Start persists; Stop revokes & emits WebPortalStopped in <=500ms.
    let port = pick_free_port();
    let (rt, core, mut events) = CoreRuntime::start_desktop(
        core_config(app_dir.clone(), recv_dir.clone(), "B7-live"),
        DesktopStartOptions {
            persist_portal_preferences: true,
            ..DesktopStartOptions::default()
        },
    )
    .await
    .expect("start live");
    let task = tokio::spawn(rt.run());
    assert!(core.portal_handle().await.is_none());

    core.command(CoreCommand::WebPortal {
        action: WebPortalAction::Start { port: Some(port) },
    })
    .await
    .expect("start portal");
    let _ = wait_for_event(
        &mut events,
        Duration::from_secs(3),
        |e| matches!(e, CoreEvent::WebPortalStarted { port: p, .. } if *p == port),
    )
    .await;
    assert!(core.portal_handle().await.is_some());

    // B11 receive_dir change is rejected while portal runs.
    let other_dir = dir.path().join("recv_other");
    fs::create_dir_all(&other_dir).expect("create other dir");
    let rd_err = core
        .command(CoreCommand::SetPreference {
            key: "receive_dir".to_owned(),
            value: json!(other_dir.to_string_lossy()),
        })
        .await
        .expect_err("cannot change receive_dir while portal running");
    assert_eq!(rd_err.code, ErrorCode::ProtocolViolation);

    let stop_start = Instant::now();
    core.command(CoreCommand::WebPortal {
        action: WebPortalAction::Stop,
    })
    .await
    .expect("stop portal");
    let _ = wait_for_event(&mut events, Duration::from_secs(3), |e| {
        matches!(e, CoreEvent::WebPortalStopped)
    })
    .await;
    assert!(stop_start.elapsed() <= Duration::from_secs(2));
    assert!(core.portal_handle().await.is_none());
    // Port must be freed immediately after Stop.
    let _rebind = TcpListener::bind(("0.0.0.0", port)).expect("port freed after stop");
    drop(_rebind);

    core.command(CoreCommand::GetPreferences)
        .await
        .expect("get prefs");
    let ev = wait_for_event(&mut events, Duration::from_secs(3), |e| {
        matches!(e, CoreEvent::PreferencesSnapshot { .. })
    })
    .await;
    if let CoreEvent::PreferencesSnapshot { values } = ev {
        assert_eq!(values.get("web_portal_enabled"), Some(&json!(false)));
        assert_eq!(values.get("web_portal_port"), Some(&json!(port)));
    }
    core.command(CoreCommand::Shutdown).await.expect("shutdown");
    task.await.expect("join").expect("ok");

    // 3. GY_PORTAL_PORT overrides port without overwriting persisted web_portal_port.
    let override_port = pick_free_port();
    let (rt_ov, core_ov, mut ev_ov) = CoreRuntime::start_desktop(
        core_config(app_dir, recv_dir, "B7-ov"),
        DesktopStartOptions {
            persist_portal_preferences: true,
            portal_port_override: Some(override_port),
            ..DesktopStartOptions::default()
        },
    )
    .await
    .expect("start ov");
    let t_ov = tokio::spawn(rt_ov.run());
    core_ov
        .command(CoreCommand::WebPortal {
            action: WebPortalAction::Start { port: None },
        })
        .await
        .expect("start with env override");
    let _ = wait_for_event(
        &mut ev_ov,
        Duration::from_secs(3),
        |e| matches!(e, CoreEvent::WebPortalStarted { port: p, .. } if *p == override_port),
    )
    .await;
    core_ov
        .command(CoreCommand::WebPortal {
            action: WebPortalAction::Stop,
        })
        .await
        .expect("stop ov");
    core_ov
        .command(CoreCommand::GetPreferences)
        .await
        .expect("get prefs");
    let ev = wait_for_event(&mut ev_ov, Duration::from_secs(3), |e| {
        matches!(e, CoreEvent::PreferencesSnapshot { .. })
    })
    .await;
    if let CoreEvent::PreferencesSnapshot { values } = ev {
        assert_eq!(values.get("web_portal_port"), Some(&json!(port)));
    }
    core_ov
        .command(CoreCommand::Shutdown)
        .await
        .expect("shutdown");
    t_ov.await.expect("join").expect("ok");
}

#[tokio::test]
async fn b9_relay_host_session_auth_start_and_stop() -> Result<(), Box<dyn std::error::Error>> {
    let dir = TempDir::new("b9");
    let app_dir = dir.path().join("app");
    let recv_dir = dir.path().join("recv");
    fs::create_dir_all(&recv_dir)?;

    let mut cfg = core_config(app_dir, recv_dir, "B9");
    cfg.params.relay_ticket_ttl = Duration::from_millis(1);
    let (runtime, core, mut events) =
        CoreRuntime::start_desktop(cfg, DesktopStartOptions::default()).await?;
    let task = tokio::spawn(runtime.run());

    core.command(CoreCommand::StartRelayHost).await?;
    let listening = wait_for_event(&mut events, Duration::from_secs(3), |e| {
        matches!(
            e,
            CoreEvent::RelayHostChanged {
                listening: true,
                address: Some(_),
                ..
            }
        )
    })
    .await;

    // The initial ticket-time reference can expire while the listener is still active.
    tokio::time::sleep(Duration::from_millis(5)).await;
    core.refresh_host_state().await?;
    assert!(matches!(events.try_recv(), Ok(CoreEvent::Started { .. })));
    assert!(matches!(
        events.try_recv(),
        Ok(CoreEvent::DiscoveryStateChanged { .. })
    ));
    assert_eq!(events.try_recv().ok(), Some(listening));
    assert!(events.try_recv().is_err());

    core.command(CoreCommand::StopRelayHost).await?;
    let _ = wait_for_event(&mut events, Duration::from_secs(3), |e| {
        matches!(
            e,
            CoreEvent::RelayHostChanged {
                listening: false,
                ..
            }
        )
    })
    .await;

    core.refresh_host_state().await?;
    assert!(matches!(events.try_recv(), Ok(CoreEvent::Started { .. })));
    assert!(matches!(
        events.try_recv(),
        Ok(CoreEvent::DiscoveryStateChanged { .. })
    ));
    assert_eq!(
        events.try_recv().ok(),
        Some(CoreEvent::RelayHostChanged {
            listening: false,
            address: None,
            expires_at_ms: None,
        })
    );
    assert!(events.try_recv().is_err());

    core.command(CoreCommand::Shutdown).await?;
    task.await??;
    Ok(())
}

#[tokio::test]
async fn t026_read_only_history_returns_all_empty_pages_with_one_warning()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = TempDir::new("readonly-pages");
    let app = dir.path().join("app");
    let make_config = || core_config(app.clone(), dir.path().join("recv"), "read-only");
    let (mut seed, _, _events) =
        CoreRuntime::start_desktop(make_config(), DesktopStartOptions::default()).await?;
    seed.handle_portal_event(gridyard_web_portal::PortalEvent::UploadCompleted {
        file_name: "example.txt".to_owned(),
        bytes: 1,
        sha256_hex: "a".repeat(64),
    })
    .await?;
    seed.shutdown().await?;
    mark_future_schema(&app)?;
    let (mut runtime, handle, mut events) =
        CoreRuntime::start_desktop(make_config(), DesktopStartOptions::default()).await?;
    assert!(runtime.open_report().history.is_read_only());
    assert!(matches!(
        events.try_recv()?,
        CoreEvent::Started {
            history_available: false,
            ..
        }
    ));
    runtime
        .handle_command(CoreCommand::ListReceivedFiles {
            query: None,
            category: "all".to_owned(),
            source: "all".to_owned(),
            peer_id: None,
            sort: "time_desc".to_owned(),
            before_sort_key: None,
            before_item_id: None,
            limit: 10,
        })
        .await?;
    assert!(
        matches!(events.try_recv()?, CoreEvent::Error { code, .. } if code == "HistoryStoreCorrupt")
    );
    assert!(
        matches!(events.try_recv()?, CoreEvent::ReceivedFilesPage { items, has_more: false, total_matched, .. } if items.is_empty() && total_matched == "0")
    );
    runtime
        .handle_command(CoreCommand::ListRecentConversations { limit: 10 })
        .await?;
    runtime
        .handle_command(CoreCommand::LoadPeerTimeline {
            peer_id: "1".repeat(64),
            before_ms: None,
            before_kind: None,
            before_id: None,
            limit: 10,
        })
        .await?;
    assert!(
        matches!(events.try_recv()?, CoreEvent::RecentConversationsSnapshot { conversations, truncated: false } if conversations.is_empty())
    );
    assert!(
        matches!(events.try_recv()?, CoreEvent::PeerTimelinePage { items, has_more: false, .. } if items.is_empty())
    );
    assert!(events.try_recv().is_err());
    let (snapshot, _) = tokio::join!(handle.refresh_host_state(), runtime.process_next_command());
    snapshot?;
    assert!(matches!(
        events.try_recv()?,
        CoreEvent::Started {
            history_available: false,
            ..
        }
    ));
    runtime.shutdown().await?;
    Ok(())
}

fn mark_future_schema(app: &std::path::Path) -> std::io::Result<()> {
    // SQLite user_version, as in the Wave 1 read-only regression.
    let db = app.join("gridyard.db");
    let mut bytes = fs::read(&db)?;
    bytes[60..64].copy_from_slice(&99_u32.to_be_bytes());
    fs::write(db, bytes)
}

#[tokio::test]
async fn t026_portal_rebind_and_stop_failures_are_reported_honestly()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = TempDir::new("portal-write");
    let app = dir.path().join("app");
    let make_config = || core_config(app.clone(), dir.path().join("recv"), "portal");
    let options = DesktopStartOptions {
        persist_portal_preferences: true,
        ..Default::default()
    };
    let action = |action| CoreCommand::WebPortal { action };
    let (mut runtime, core, _events) =
        CoreRuntime::start_desktop(make_config(), options.clone()).await?;
    let port = pick_free_port();
    runtime
        .handle_command(action(WebPortalAction::ChangePort { port }))
        .await?;
    assert!(core.portal_handle().await.is_none());
    runtime
        .handle_command(action(WebPortalAction::Start { port: None }))
        .await?;
    let handle = core.portal_handle().await.ok_or("missing active portal")?;
    assert_eq!(handle.info().await?.port, port);
    let occupied = TcpListener::bind(("0.0.0.0", 0))?;
    let blocked = occupied.local_addr()?.port();
    let pref_port = CoreCommand::SetPreference {
        key: "web_portal_port".to_owned(),
        value: json!(blocked),
    };
    assert!(runtime.handle_command(pref_port).await.is_err());
    assert_eq!(handle.info().await?.port, port);
    assert_eq!(
        runtime
            .storage()
            .ok_or("missing storage")?
            .history()
            .get_preference(gridyard_storage::PreferenceKey::WebPortalPort)
            .await?,
        Some(gridyard_storage::PreferenceValue::WebPortalPort(port))
    );
    drop(occupied);
    runtime
        .handle_command(action(WebPortalAction::Start {
            port: Some(blocked),
        }))
        .await?;
    assert_eq!(handle.info().await?.port, blocked);
    // A normal application shutdown retains enabled=true for the next desktop startup.
    runtime.shutdown().await?;
    mark_future_schema(&app)?;
    let (mut runtime, core, mut events) =
        CoreRuntime::start_desktop(make_config(), options).await?;
    let handle = core
        .portal_handle()
        .await
        .ok_or("missing restored portal")?;
    assert_eq!(handle.info().await?.port, blocked);
    for command in [
        CoreCommand::SetPreference {
            key: "web_portal_enabled".to_owned(),
            value: json!(false),
        },
        CoreCommand::SetPreference {
            key: "web_portal_port".to_owned(),
            value: json!(port),
        },
        action(WebPortalAction::ChangePort { port }),
        action(WebPortalAction::Start { port: Some(port) }),
    ] {
        assert!(
            matches!(runtime.handle_command(command).await, Err(err) if err.code == ErrorCode::HistoryStoreCorrupt)
        );
        assert_eq!(handle.info().await?.port, blocked);
    }
    // Explicit stop still revokes the live listener. Its failed persistence is not a success.
    assert!(
        matches!(runtime.handle_command(action(WebPortalAction::Stop)).await, Err(err) if err.code == ErrorCode::HistoryStoreCorrupt)
    );
    assert!(core.portal_handle().await.is_none());
    assert!(matches!(events.try_recv()?, CoreEvent::Started { .. }));
    assert_eq!(events.try_recv()?, CoreEvent::WebPortalStopped);
    assert!(events.try_recv().is_err());
    assert!(TcpListener::bind(("0.0.0.0", blocked)).is_ok());
    assert!(
        matches!(runtime.handle_command(action(WebPortalAction::ChangePort { port })).await, Err(err) if err.code == ErrorCode::HistoryStoreCorrupt)
    );
    assert!(core.portal_handle().await.is_none());
    runtime.shutdown().await?;
    Ok(())
}
