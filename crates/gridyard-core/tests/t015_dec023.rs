// SPDX-License-Identifier: MIT OR Apache-2.0
//! T-015 / `DEC-023` 契约与运行时事件接线测试。

#![allow(clippy::expect_used, clippy::panic)]

use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gridyard_core::{CoreCommand, CoreConfig, CoreEvent, CoreRuntime, DtoTarget};
use gridyard_net::api::{NetEvent, TrustGate};
use gridyard_net::config::{EngineParams, ListenConfig};
use gridyard_proto::json_scalar::Hex64;
use gridyard_storage::TrustState;
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path =
            std::env::temp_dir().join(format!("gy-t015-core-{}-{tag}-{nanos}", std::process::id()));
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

fn is_lower_hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_valid_path_tier(s: &str) -> bool {
    matches!(
        s,
        "Tier0Direct" | "Tier1HolePunch" | "Tier2PeerRelay" | "Tier3ServerRelay"
    )
}

fn validate_ext_event(event: &CoreEvent) -> Result<(), &'static str> {
    match event {
        CoreEvent::TransferStarted {
            session_id,
            peer_id,
            transfer_generation,
            ..
        } => {
            if !is_lower_hex(session_id, 32) {
                return Err("session_id");
            }
            if !is_lower_hex(peer_id, 64) {
                return Err("peer_id");
            }
            if *transfer_generation == 0 {
                return Err("transfer_generation");
            }
            Ok(())
        }
        CoreEvent::PeerConnectionChanged {
            peer_id,
            path_tier,
            connected,
        } => {
            if !is_lower_hex(peer_id, 64) {
                return Err("peer_id");
            }
            if let Some(tier) = path_tier
                && !is_valid_path_tier(tier)
            {
                return Err("path_tier");
            }
            if !connected && path_tier.is_some() {
                return Err("disconnected_path_tier");
            }
            Ok(())
        }
        CoreEvent::TrustMismatchDetected {
            peer_id,
            pinned_fingerprint,
            received_fingerprint,
            ..
        } => {
            if !is_lower_hex(peer_id, 64) {
                return Err("peer_id");
            }
            if !is_lower_hex(pinned_fingerprint, 64) || !is_lower_hex(received_fingerprint, 64) {
                return Err("fingerprint");
            }
            Ok(())
        }
        CoreEvent::ChatSent { peer_id, .. } => {
            if let Some(id) = peer_id
                && !is_lower_hex(id, 64)
            {
                return Err("peer_id");
            }
            Ok(())
        }
        _ => Ok(()),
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

#[test]
fn core_dtos_v1_2_ext_fixture_round_trips_and_rejects_invalid() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/core_dtos.v1_2_ext.json")).expect("parse ext");
    assert_eq!(fixture["schema"], "gridyard.core_dto.v1_2_ext");

    for item in fixture["commands"].as_array().expect("commands array") {
        let name = item["name"].as_str().expect("name");
        let json = item["json"].clone();
        let command: CoreCommand =
            serde_json::from_value(json.clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
        command.validate().unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            serde_json::to_value(&command).expect("encode"),
            json,
            "{name}"
        );
    }

    for item in fixture["events"].as_array().expect("events array") {
        let name = item["name"].as_str().expect("name");
        let json = item["json"].clone();
        let event: CoreEvent =
            serde_json::from_value(json.clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
        validate_ext_event(&event).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            serde_json::to_value(&event).expect("encode"),
            json,
            "{name}"
        );
    }

    for item in fixture["invalid"].as_array().expect("invalid array") {
        let name = item["name"].as_str().expect("name");
        let json = item["json"].clone();
        match (
            item["kind"].as_str().expect("kind"),
            item["stage"].as_str().expect("stage"),
        ) {
            ("command", "serde") => {
                assert!(
                    serde_json::from_value::<CoreCommand>(json).is_err(),
                    "{name}"
                );
            }
            ("command", "validate") => {
                let command: CoreCommand = serde_json::from_value(json)
                    .unwrap_or_else(|e| panic!("{name} must parse before validate: {e}"));
                assert!(command.validate().is_err(), "{name}");
            }
            ("event", "serde") => {
                assert!(serde_json::from_value::<CoreEvent>(json).is_err(), "{name}");
            }
            ("event", "validate") => {
                let event: CoreEvent = serde_json::from_value(json)
                    .unwrap_or_else(|e| panic!("{name} must parse before validate: {e}"));
                assert!(validate_ext_event(&event).is_err(), "{name}");
            }
            other => panic!("unexpected invalid kind/stage for {name}: {other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn real_runtime_emits_connection_chat_correlation_and_transfer_started() {
    let dir_a = TempDir::new("rt-a");
    let dir_b = TempDir::new("rt-b");
    let recv_a = dir_a.path().join("recv");
    let recv_b = dir_b.path().join("recv");
    fs::create_dir_all(&recv_a).expect("mkdir recv a");
    fs::create_dir_all(&recv_b).expect("mkdir recv b");
    let payload_path = dir_a.path().join("sample.bin");
    let payload = vec![0x5a_u8; 4096];
    fs::write(&payload_path, &payload).expect("write payload");

    let (rt_a, handle_a, mut events_a) =
        CoreRuntime::start(core_config(dir_a.path().join("app"), recv_a, "Node-A"))
            .await
            .expect("start core A");
    let (rt_b, handle_b, mut events_b) =
        CoreRuntime::start(core_config(dir_b.path().join("app"), recv_b, "Node-B"))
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

    let target_b = DtoTarget {
        peer_id: peer_b.clone(),
        addresses: vec!["127.0.0.1".to_owned()],
        tcp_port: port_b,
    };

    handle_a
        .command(CoreCommand::StartPairing {
            target: target_b.clone(),
        })
        .await
        .expect("start pairing");

    async fn wait_connected_and_sas(
        events: &mut mpsc::Receiver<CoreEvent>,
        expected_peer: &str,
        label: &str,
    ) -> String {
        let mut connected = false;
        let mut sas = None;
        tokio::time::timeout(Duration::from_secs(5), async {
            while !connected || sas.is_none() {
                let event = events
                    .recv()
                    .await
                    .unwrap_or_else(|| panic!("event channel closed while waiting for {label}"));
                match event {
                    CoreEvent::PeerConnectionChanged {
                        peer_id,
                        path_tier: Some(tier),
                        connected: true,
                    } if peer_id == expected_peer && tier == "Tier0Direct" => {
                        connected = true;
                    }
                    CoreEvent::PairingCode { code, .. } => {
                        sas = Some(code);
                    }
                    _ => {}
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for connected+SAS ({label})"));
        sas.unwrap_or_else(|| panic!("missing SAS ({label})"))
    }

    let sas_a = wait_connected_and_sas(&mut events_a, &peer_b, "A").await;
    let sas_b = wait_connected_and_sas(&mut events_b, &peer_a, "B").await;
    assert_eq!(sas_a, sas_b);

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

    let _ = port_a;
    handle_a
        .command(CoreCommand::SendChat {
            target: target_b.clone(),
            body: "hello\nworld".to_owned(),
            correlation_id: Some("cid-chat-1".to_owned()),
        })
        .await
        .expect("send chat");

    let sent_msg_id = match wait_for_event(&mut events_a, "ChatSent", |e| {
        matches!(
            e,
            CoreEvent::ChatSent {
                peer_id: Some(id),
                correlation_id: Some(cid),
                ..
            } if *id == peer_b && cid == "cid-chat-1"
        )
    })
    .await
    {
        CoreEvent::ChatSent { msg_id, .. } => msg_id,
        _ => unreachable!(),
    };
    assert_eq!(sent_msg_id.len(), 36);
    wait_for_event(&mut events_b, "ChatReceived", |e| {
        matches!(e, CoreEvent::ChatReceived { msg_id, body, .. } if *msg_id == sent_msg_id && body == "hello\nworld")
    })
    .await;

    handle_a
        .command(CoreCommand::SendFiles {
            target: target_b,
            sources: vec![payload_path.to_string_lossy().into_owned()],
        })
        .await
        .expect("send files");

    let started = wait_for_event(&mut events_a, "TransferStarted", |e| {
        matches!(e, CoreEvent::TransferStarted { .. })
    })
    .await;
    let started_session_id = match started {
        CoreEvent::TransferStarted {
            session_id,
            peer_id,
            total_files,
            total_bytes,
            files,
            transfer_generation,
            ..
        } => {
            assert!(is_lower_hex(&session_id, 32));
            assert_eq!(peer_id, peer_b);
            assert_eq!(total_files, 1);
            assert_eq!(total_bytes, payload.len() as u64);
            assert_eq!(files.len(), 1);
            assert_eq!(transfer_generation, 1);
            session_id
        }
        _ => unreachable!(),
    };

    wait_for_event(&mut events_b, "TransferOffered", |e| {
        matches!(e, CoreEvent::TransferOffered { session_id, .. } if *session_id == started_session_id)
    })
    .await;
    handle_b
        .command(CoreCommand::RejectTransfer {
            session_id: started_session_id.clone(),
            reason: Some("test done".to_owned()),
        })
        .await
        .expect("reject transfer");
    wait_for_event(&mut events_a, "TransferFinished", |e| {
        matches!(e, CoreEvent::TransferFinished { session_id, .. } if *session_id == started_session_id)
    })
    .await;

    handle_b
        .command(CoreCommand::Shutdown)
        .await
        .expect("shutdown B");
    assert_eq!(
        runner_b.await.expect("join B").expect("run B").orphan_tasks,
        0
    );
    wait_for_event(&mut events_a, "PeerConnectionChanged disconnect A", |e| {
        matches!(
            e,
            CoreEvent::PeerConnectionChanged {
                peer_id,
                path_tier: None,
                connected: false,
            } if *peer_id == peer_b
        )
    })
    .await;
    handle_a
        .command(CoreCommand::Shutdown)
        .await
        .expect("shutdown A");
    assert_eq!(
        runner_a.await.expect("join A").expect("run A").orphan_tasks,
        0
    );
}

#[tokio::test]
async fn mismatch_events_are_emitted_fail_closed() {
    let dir = TempDir::new("mismatch");
    let recv = dir.path().join("recv");
    fs::create_dir_all(&recv).expect("mkdir recv");
    let (mut runtime, _handle, mut events) =
        CoreRuntime::start(core_config(dir.path().join("app"), recv, "Node-M"))
            .await
            .expect("start core");
    let _started = events.recv().await.expect("Started");

    let old_key = Hex64::from_bytes([0x11; 32]);
    let new_key = Hex64::from_bytes([0x22; 32]);
    let peer_id = gridyard_proto::control::hello::peer_id_from_pubkey(&old_key.to_bytes());
    let trust = runtime.storage().expect("storage").trust();
    trust
        .set_pin(
            peer_id.to_hex_string(),
            old_key.to_hex_string(),
            TrustState::Pending,
        )
        .await
        .expect("seed pending peer");
    trust
        .set_pin(
            peer_id.to_hex_string(),
            old_key.to_hex_string(),
            TrustState::Trusted,
        )
        .await
        .expect("seed trusted peer");

    let (reply, response) = oneshot::channel();
    runtime
        .handle_net_event(NetEvent::AuthorizePeer {
            peer_id,
            pubkey: new_key,
            reply,
        })
        .await
        .expect("authorize mismatch");
    assert_eq!(
        response.await.expect("decision"),
        TrustGate::TrustedMismatch
    );

    assert!(matches!(
        events.recv().await,
        Some(CoreEvent::TrustChanged {
            peer_id: id,
            visual_state,
        }) if id == peer_id.to_hex_string() && visual_state == "MismatchLocked"
    ));
    assert!(matches!(
        events.recv().await,
        Some(CoreEvent::TrustMismatchDetected {
            peer_id: id,
            pinned_fingerprint,
            received_fingerprint,
            persist_failed: false,
        }) if id == peer_id.to_hex_string()
            && pinned_fingerprint == old_key.to_hex_string()
            && received_fingerprint == new_key.to_hex_string()
    ));

    let report = runtime.shutdown().await.expect("shutdown");
    assert_eq!(report.orphan_tasks, 0);
}
