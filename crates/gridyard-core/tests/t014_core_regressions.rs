// SPDX-License-Identifier: MIT OR Apache-2.0
//! T-014 Core 回归测试：
//! 1. 双真实 `CoreRuntime::run` 节点端到端配对闭环（无 mock `RefreshTrust` 回执）。
//! 2. 历史库不可用降级（`HistoryStatus::Unavailable`）与异常聊天正文不终止 Core。

#![allow(clippy::expect_used, clippy::panic)]

use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gridyard_core::{CoreCommand, CoreConfig, CoreEvent, CoreRuntime, DtoTarget};
#[cfg(unix)]
use gridyard_net::api::{NetEvent, TransferUpdate};
use gridyard_net::config::{EngineParams, ListenConfig};
#[cfg(unix)]
use gridyard_proto::control::ChatMsg;
#[cfg(unix)]
use gridyard_proto::error_code::ErrorCode;
#[cfg(unix)]
use gridyard_proto::json_scalar::SessionId;
#[cfg(unix)]
use gridyard_proto::state_machine::{EntryCounts, TransferState};
#[cfg(unix)]
use gridyard_web_portal::PortalEvent;
use tokio::sync::mpsc;
#[cfg(unix)]
use tokio::sync::oneshot;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path =
            std::env::temp_dir().join(format!("gy-t014-core-{}-{tag}-{nanos}", std::process::id()));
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

async fn wait_for_event<F>(
    events: &mut mpsc::Receiver<CoreEvent>,
    label: &str,
    mut predicate: F,
) -> CoreEvent
where
    F: FnMut(&CoreEvent) -> bool,
{
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(event) = events.recv().await {
            if predicate(&event) {
                return event;
            }
        }
        panic!("event channel closed while waiting for {label}");
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {label}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dual_core_runtime_pairing_completes_without_refresh_deadlock() {
    let dir_a = TempDir::new("pair-a");
    let dir_b = TempDir::new("pair-b");
    let recv_a = dir_a.path().join("recv");
    let recv_b = dir_b.path().join("recv");
    fs::create_dir_all(&recv_a).expect("mkdir recv a");
    fs::create_dir_all(&recv_b).expect("mkdir recv b");

    let (rt_a, handle_a, mut events_a) =
        CoreRuntime::start(core_config(dir_a.path().join("app"), recv_a, "Pair-A"))
            .await
            .expect("start core A");
    let (rt_b, handle_b, mut events_b) =
        CoreRuntime::start(core_config(dir_b.path().join("app"), recv_b, "Pair-B"))
            .await
            .expect("start core B");

    let runner_a = tokio::spawn(async move { rt_a.run().await });
    let runner_b = tokio::spawn(async move { rt_b.run().await });

    let (peer_a, port_a) = match wait_for_event(&mut events_a, "Started A", |e| {
        matches!(e, CoreEvent::Started { .. })
    })
    .await
    {
        CoreEvent::Started {
            device_id,
            listen_port,
            ..
        } => (device_id, listen_port),
        _ => unreachable!(),
    };
    let (peer_b, port_b) = match wait_for_event(&mut events_b, "Started B", |e| {
        matches!(e, CoreEvent::Started { .. })
    })
    .await
    {
        CoreEvent::Started {
            device_id,
            listen_port,
            ..
        } => (device_id, listen_port),
        _ => unreachable!(),
    };
    let _ = port_a;

    handle_a
        .command(CoreCommand::StartPairing {
            target: DtoTarget {
                peer_id: peer_b.clone(),
                addresses: vec!["127.0.0.1".to_owned()],
                tcp_port: port_b,
            },
        })
        .await
        .expect("start pairing from A to B");

    let code_a = match wait_for_event(&mut events_a, "PairingCode A", |e| {
        matches!(e, CoreEvent::PairingCode { .. })
    })
    .await
    {
        CoreEvent::PairingCode { code, .. } => code,
        _ => unreachable!(),
    };
    let code_b = match wait_for_event(&mut events_b, "PairingCode B", |e| {
        matches!(e, CoreEvent::PairingCode { .. })
    })
    .await
    {
        CoreEvent::PairingCode { code, .. } => code,
        _ => unreachable!(),
    };
    assert_eq!(code_a, code_b);

    handle_a
        .command(CoreCommand::ConfirmPairing {
            peer_id: peer_b.clone(),
        })
        .await
        .expect("confirm A");
    handle_b
        .command(CoreCommand::ConfirmPairing {
            peer_id: peer_a.clone(),
        })
        .await
        .expect("confirm B");

    wait_for_event(
        &mut events_a,
        "PairingCompleted A",
        |e| matches!(e, CoreEvent::PairingCompleted { peer_id } if *peer_id == peer_b),
    )
    .await;
    wait_for_event(
        &mut events_b,
        "PairingCompleted B",
        |e| matches!(e, CoreEvent::PairingCompleted { peer_id } if *peer_id == peer_a),
    )
    .await;

    handle_a
        .command(CoreCommand::Shutdown)
        .await
        .expect("shutdown A");
    handle_b
        .command(CoreCommand::Shutdown)
        .await
        .expect("shutdown B");
    assert_eq!(
        runner_a.await.expect("join A").expect("ok A").orphan_tasks,
        0
    );
    assert_eq!(
        runner_b.await.expect("join B").expect("ok B").orphan_tasks,
        0
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn degraded_history_unavailable_keeps_core_alive_and_isolates_bad_chat() {
    let dir_b = TempDir::new("deg-b");
    let app_b = dir_b.path().join("app");
    let recv_b = dir_b.path().join("recv");
    fs::create_dir_all(&app_b).expect("mkdir app b");
    fs::create_dir_all(&recv_b).expect("mkdir recv b");
    let peer_key = [0x33u8; 32];
    let peer_id = gridyard_proto::control::hello::peer_id_from_pubkey(&peer_key);
    let peer_pubkey = gridyard_proto::json_scalar::Hex64::from_bytes(peer_key);

    // 先完成一次正常启动以初始化身份、暂存目录、单实例锁文件与已信任对端记录，再制造只读损坏历史库。
    {
        let (rt_seed, handle_seed, _events_seed) =
            CoreRuntime::start(core_config(app_b.clone(), recv_b.clone(), "Degraded-B"))
                .await
                .expect("seed core B");
        rt_seed
            .storage()
            .expect("storage active")
            .trust()
            .set_pin(
                peer_id.to_hex_string(),
                peer_pubkey.to_hex_string(),
                gridyard_storage::TrustState::Pending,
            )
            .await
            .expect("seed pending peer");
        rt_seed
            .storage()
            .expect("storage active")
            .trust()
            .set_pin(
                peer_id.to_hex_string(),
                peer_pubkey.to_hex_string(),
                gridyard_storage::TrustState::Trusted,
            )
            .await
            .expect("seed trusted peer");
        let seed_runner = tokio::spawn(async move { rt_seed.run().await });
        handle_seed
            .command(CoreCommand::Shutdown)
            .await
            .expect("shutdown seed B");
        let _ = seed_runner.await.expect("join seed B").expect("ok seed B");
    }
    fs::write(app_b.join("gridyard.db"), b"not-a-valid-sqlite-database").expect("corrupt db");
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
        fs::set_permissions(&app_b, fs::Permissions::from_mode(0o555)).expect("chmod 0555");
        RestoreMode(app_b.clone())
    };

    let (mut rt_b, handle_b, mut events_b) =
        CoreRuntime::start(core_config(app_b, recv_b.clone(), "Degraded-B"))
            .await
            .expect("start core B with unavailable history");
    assert!(!rt_b.open_report().history.is_available());

    match wait_for_event(&mut events_b, "Started B", |e| {
        matches!(e, CoreEvent::Started { .. })
    })
    .await
    {
        CoreEvent::Started {
            history_available, ..
        } => {
            assert!(!history_available);
        }
        _ => unreachable!(),
    }

    // 1. Portal 上传归档失败不得终止 Core，仍发布上传完成事件与诚实降级告警。
    rt_b.handle_portal_event(PortalEvent::UploadCompleted {
        file_name: "report.pdf".to_owned(),
        bytes: 128,
        sha256_hex: "ab".repeat(32),
    })
    .await
    .expect("portal upload archive failure must be isolated");
    wait_for_event(&mut events_b, "portal history warning", |e| {
        matches!(e, CoreEvent::Error { .. })
    })
    .await;
    wait_for_event(&mut events_b, "WebPortalUploadCompleted", |e| {
        matches!(e, CoreEvent::WebPortalUploadCompleted { file_name, .. } if file_name == "report.pdf")
    })
    .await;

    // 2. 传输终态归档失败不得终止 Core，仍发布终态事件与诚实降级告警。
    rt_b.handle_net_event(NetEvent::ConnectionOpened {
        info: gridyard_net::api::ConnectionInfo {
            peer_id,
            peer_pubkey,
            device_name: "Trusted-Peer".to_owned(),
            conn_gen: 1,
            path_tier: gridyard_proto::control::LinkTier::Tier0Direct,
            trust: gridyard_net::TrustGate::TrustedMatch,
            direct_endpoint: None,
            sas_exporter: gridyard_net::api::SasExporter::from_bytes([0u8; 32]),
        },
    })
    .await
    .expect("register connection");
    let sid = SessionId::from_bytes([0x44; 16]);
    let (offer_reply_tx, _offer_reply_rx) = oneshot::channel();
    rt_b.handle_net_event(NetEvent::TransferOffered {
        session_id: sid,
        peer_id,
        path_tier: gridyard_proto::control::LinkTier::Tier0Direct,
        request: std::sync::Arc::new(gridyard_proto::control::TransferReq {
            session_id: sid,
            transfer_generation: 1,
            manifest_id: gridyard_proto::json_scalar::Hex64::from_bytes([0x11; 32]),
            is_directory: false,
            root_name: "a.bin".to_owned(),
            empty_dirs: Vec::new(),
            total_files: 1,
            total_bytes: 16,
            files: vec![gridyard_proto::manifest::ManifestFile {
                index: 0,
                rel_path: "a.bin".to_owned(),
                size: 16,
                blake3_root: gridyard_proto::json_scalar::Hex64::from_bytes([0x22; 32]),
                chunk_size: gridyard_proto::data::DEFAULT_CHUNK_SIZE,
            }],
        }),
        reply: offer_reply_tx,
    })
    .await
    .expect("register incoming transfer in ledger");
    wait_for_event(&mut events_b, "TransferOffered", |e| {
        matches!(e, CoreEvent::TransferOffered { session_id, .. } if *session_id == sid.to_hex_string())
    })
    .await;
    rt_b.handle_net_event(NetEvent::TransferChanged {
        update: TransferUpdate::StateChanged {
            session_id: sid,
            state: TransferState::Failed,
            counts: EntryCounts {
                saved: 0,
                failed: 1,
                incomplete: 0,
            },
            error: None,
        },
    })
    .await
    .expect("terminal transfer archive failure must be isolated");
    wait_for_event(
        &mut events_b,
        "transfer history warning",
        |e| matches!(e, CoreEvent::Error { session_id: Some(s), .. } if *s == sid.to_hex_string()),
    )
    .await;
    wait_for_event(&mut events_b, "TransferFinished", |e| {
        matches!(e, CoreEvent::TransferFinished { session_id, .. } if *session_id == sid.to_hex_string())
    })
    .await;

    // 3. 入站超长、含 NUL、以及历史库不可用时的正常聊天均不得终止 Core，且绝不伪造 Delivered 回执。

    for (msg_id, bad_body) in [
        ("00000000-0000-4000-8000-000000000002", "x".repeat(65_537)),
        (
            "00000000-0000-4000-8000-000000000003",
            "hello\0world".to_owned(),
        ),
    ] {
        let (reply_tx, reply_rx) = oneshot::channel();
        rt_b.handle_net_event(NetEvent::ChatReceived {
            conn_gen: 1,
            policy_revision: 0,
            peer_id,
            message: ChatMsg {
                msg_id: msg_id.to_owned(),
                utc_ms: 1,
                content_type: "text/plain".to_owned(),
                body: bad_body,
                reply_to: None,
            },
            reply: reply_tx,
        })
        .await
        .expect("bad inbound chat must not crash Core");
        assert!(
            reply_rx.await.is_err(),
            "bad chat must not be acked Delivered"
        );
        wait_for_event(&mut events_b, "ChatFailed ProtocolViolation", |e| {
            matches!(e, CoreEvent::ChatFailed { msg_id: Some(id), code } if id == msg_id && code == ErrorCode::ProtocolViolation.code())
        })
        .await;
    }

    let (reply_tx, reply_rx) = oneshot::channel();
    rt_b.handle_net_event(NetEvent::ChatReceived {
        conn_gen: 1,
        policy_revision: 0,
        peer_id,
        message: ChatMsg {
            msg_id: "00000000-0000-4000-8000-000000000004".to_owned(),
            utc_ms: 2,
            content_type: "text/plain".to_owned(),
            body: "line1\nline2".to_owned(),
            reply_to: None,
        },
        reply: reply_tx,
    })
    .await
    .expect("unavailable history on inbound chat must not crash Core");
    assert!(
        reply_rx.await.is_err(),
        "unpersisted inbound chat must not be acked Delivered"
    );
    wait_for_event(&mut events_b, "inbound chat history warning", |e| {
        matches!(e, CoreEvent::Error { .. })
    })
    .await;

    // 4. 启动 Core B 的 run 循环：依赖历史库的命令诚实报错而不拖垮 Core，非历史命令继续正常服务。
    let runner_b = tokio::spawn(async move { rt_b.run().await });
    let recv_err = handle_b
        .command(CoreCommand::SetReceiveDir {
            path: recv_b.to_string_lossy().into_owned(),
        })
        .await
        .expect_err("SetReceiveDir must honestly report unavailable history");
    assert_eq!(recv_err.code, ErrorCode::HistoryStoreCorrupt);
    handle_b
        .command(CoreCommand::SetCompatPublishMode { enabled: true })
        .await
        .expect("core B must stay alive and serve non-history commands");
    assert!(handle_b.compat_publish_mode());
    handle_b
        .command(CoreCommand::Shutdown)
        .await
        .expect("shutdown B");
    assert_eq!(
        runner_b.await.expect("join B").expect("ok B").orphan_tasks,
        0
    );
}
