// SPDX-License-Identifier: MIT OR Apache-2.0
//! T-019 Wave 1 增量 DTO 契约与 B1/B2/B3/B13 集成测试。

#![allow(clippy::expect_used, clippy::panic)]

use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gridyard_core::{
    CoreCommand, CoreConfig, CoreEvent, CoreRuntime, DtoKnownPeer, MAX_KNOWN_PEERS,
};
use gridyard_net::api::{DiscoveredPeer, DiscoverySource, NetEvent};
use gridyard_net::config::{EngineParams, ListenConfig};
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::Hex64;
use gridyard_storage::{PreferenceKey, PreferenceValue, TrustState};
use serde_json::Value;
use tokio::sync::mpsc;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path =
            std::env::temp_dir().join(format!("gy-t019-core-{}-{tag}-{nanos}", std::process::id()));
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

fn core_config(
    app_data_dir: PathBuf,
    receive_dir: PathBuf,
    name: &str,
    disco_bind: Option<SocketAddr>,
) -> CoreConfig {
    CoreConfig {
        app_data_dir,
        device_name: name.to_owned(),
        listen: ListenConfig { preferred_port: 0 },
        disco_bind,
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

fn validate_wave1_event(event: &CoreEvent) -> Result<(), &'static str> {
    match event {
        CoreEvent::PeerDiscovered { source, .. } => {
            if let Some(src) = source
                && !matches!(src.as_str(), "broadcast" | "inquiry" | "presence")
            {
                return Err("source");
            }
            Ok(())
        }
        CoreEvent::DiscoveryStateChanged { .. } => Ok(()),
        CoreEvent::InquiryFailed { address, reason } => {
            if address.parse::<IpAddr>().is_err() {
                return Err("address");
            }
            if !matches!(
                reason.as_str(),
                "no_reply" | "invalid_address" | "rate_limited" | "discovery_unavailable"
            ) {
                return Err("reason");
            }
            Ok(())
        }
        CoreEvent::KnownPeersSnapshot { peers, .. } => {
            if peers.len() > MAX_KNOWN_PEERS {
                return Err("peers_len");
            }
            for peer in peers {
                validate_known_peer(peer)?;
            }
            Ok(())
        }
        CoreEvent::PeerAliasUpdated { peer_id, alias } => {
            if !is_lower_hex(peer_id, 64) {
                return Err("peer_id");
            }
            if let Some(text) = alias
                && (text.chars().any(char::is_control) || text.len() > 64)
            {
                return Err("alias");
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn validate_known_peer(peer: &DtoKnownPeer) -> Result<(), &'static str> {
    if !is_lower_hex(&peer.peer_id, 64) {
        return Err("peer_id");
    }
    if !matches!(
        peer.visual_state.as_str(),
        "Trusted" | "Revoked" | "MismatchLocked"
    ) {
        return Err("visual_state");
    }
    if !matches!(
        peer.presence.as_str(),
        "online" | "recently_seen" | "unknown"
    ) {
        return Err("presence");
    }
    if peer.last_addrs.len() > 4 {
        return Err("last_addrs");
    }
    for addr in &peer.last_addrs {
        if addr.parse::<IpAddr>().is_err() {
            return Err("last_addr_ip");
        }
    }
    Ok(())
}

async fn wait_for_event<F>(
    events: &mut mpsc::Receiver<CoreEvent>,
    label: &str,
    mut predicate: F,
) -> CoreEvent
where
    F: FnMut(&CoreEvent) -> bool,
{
    tokio::time::timeout(Duration::from_secs(6), async {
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
fn core_dtos_v1_3_wave1_fixture_round_trips_and_rejects_invalid() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/core_dtos.v1_3_wave1.json")).expect("parse");
    assert_eq!(fixture["schema"], "gridyard.core_dto.v1_3_wave1");

    for item in fixture["commands"].as_array().expect("commands") {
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

    for item in fixture["events"].as_array().expect("events") {
        let name = item["name"].as_str().expect("name");
        let json = item["json"].clone();
        let event: CoreEvent =
            serde_json::from_value(json.clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
        validate_wave1_event(&event).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            serde_json::to_value(&event).expect("encode"),
            json,
            "{name}"
        );
    }

    for item in fixture["invalid"].as_array().expect("invalid") {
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
                assert!(validate_wave1_event(&event).is_err(), "{name}");
            }
            other => panic!("unexpected kind/stage {other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn b1_and_b2_discovery_state_rescan_and_inquire_peer_lifecycle() {
    let dir_a = TempDir::new("b1b2-a");
    let dir_b = TempDir::new("b1b2-b");
    let recv_a = dir_a.path().join("recv");
    let recv_b = dir_b.path().join("recv");
    fs::create_dir_all(&recv_a).expect("mkdir recv a");
    fs::create_dir_all(&recv_b).expect("mkdir recv b");

    let (mut rt_a, handle_a, mut events_a) = CoreRuntime::start(core_config(
        dir_a.path().join("app"),
        recv_a,
        "Node-A",
        Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))),
    ))
    .await
    .expect("start A");
    let (rt_b, handle_b, mut events_b) = CoreRuntime::start(core_config(
        dir_b.path().join("app"),
        recv_b,
        "Node-B",
        Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))),
    ))
    .await
    .expect("start B");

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
    let disco_state_a = wait_for_event(&mut events_a, "DiscoveryStateChanged A", |e| {
        matches!(e, CoreEvent::DiscoveryStateChanged { .. })
    })
    .await;
    let CoreEvent::DiscoveryStateChanged {
        listening: disco_listening,
        port_is_default,
    } = disco_state_a
    else {
        panic!("expected DiscoveryStateChanged");
    };
    assert!(disco_listening);
    assert!(
        !port_is_default,
        "ephemeral disco bind must report port_is_default=false"
    );
    rt_a.set_disco_inquiry_port(port_b);
    let runner_a = tokio::spawn(async move { rt_a.run().await });
    let runner_b = tokio::spawn(async move { rt_b.run().await });

    // Reject public IP and hostname synchronously with ProtocolViolation.
    for bad in ["8.8.8.8", "lab.local"] {
        let err = handle_a
            .command(CoreCommand::InquirePeer {
                address: bad.to_owned(),
            })
            .await
            .expect_err("must reject invalid inquire address");
        assert_eq!(err.code, ErrorCode::ProtocolViolation);
    }

    // Rescan succeeds.
    handle_a
        .command(CoreCommand::RescanPeers)
        .await
        .expect("rescan ok");

    // InquirePeer discovers Node-B with source = "inquiry".
    handle_a
        .command(CoreCommand::InquirePeer {
            address: "127.0.0.1".to_owned(),
        })
        .await
        .expect("inquire ok");
    let discovered = wait_for_event(&mut events_a, "PeerDiscovered inquiry", |e| {
        matches!(e, CoreEvent::PeerDiscovered { .. })
    })
    .await;
    assert_eq!(
        discovered,
        CoreEvent::PeerDiscovered {
            peer_id: peer_b.clone(),
            device_name: "Node-B".to_owned(),
            tcp_port: port_b,
            address: "127.0.0.1".to_owned(),
            source: Some("inquiry".to_owned()),
        }
    );

    handle_a
        .command(CoreCommand::Shutdown)
        .await
        .expect("shutdown a");
    handle_b
        .command(CoreCommand::Shutdown)
        .await
        .expect("shutdown b");
    runner_a.await.expect("join a").expect("run a");
    runner_b.await.expect("join b").expect("run b");

    // Node with disco_bind = None emits discovery_unavailable on InquirePeer.
    let dir_c = TempDir::new("b2-off");
    let recv_c = dir_c.path().join("recv");
    fs::create_dir_all(&recv_c).expect("mkdir recv c");
    let (rt_c, handle_c, mut events_c) = CoreRuntime::start(core_config(
        dir_c.path().join("app"),
        recv_c,
        "Node-C",
        None,
    ))
    .await
    .expect("start C");
    let runner_c = tokio::spawn(async move { rt_c.run().await });
    handle_c
        .command(CoreCommand::InquirePeer {
            address: "127.0.0.1".to_owned(),
        })
        .await
        .expect("inquiry failure reported as event");
    let failed = wait_for_event(&mut events_c, "InquiryFailed unavailable", |e| {
        matches!(e, CoreEvent::InquiryFailed { .. })
    })
    .await;
    assert_eq!(
        failed,
        CoreEvent::InquiryFailed {
            address: "127.0.0.1".to_owned(),
            reason: "discovery_unavailable".to_owned(),
        }
    );
    handle_c
        .command(CoreCommand::Shutdown)
        .await
        .expect("shutdown c");
    runner_c.await.expect("join c").expect("run c");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn b13_listen_port_persists_rebinds_and_falls_back_without_exporting() {
    let dir = TempDir::new("b13-port");
    let app = dir.path().join("app");
    let recv = dir.path().join("recv");
    fs::create_dir_all(&recv).expect("mkdir recv");

    // 1. First boot persists OS-assigned port.
    let (rt1, _h1, _e1) = CoreRuntime::start_with_persisted_listen_port(core_config(
        app.clone(),
        recv.clone(),
        "PortNode",
        None,
    ))
    .await
    .expect("boot 1");
    let first_port = match rt1
        .storage()
        .expect("storage")
        .history()
        .get_preference(PreferenceKey::ListenPort)
        .await
        .expect("get listen_port")
    {
        Some(PreferenceValue::ListenPort(port)) => port,
        other => panic!("expected persisted ListenPort, got {other:?}"),
    };
    assert!(first_port >= gridyard_storage::MIN_LISTEN_PORT);
    let backup = rt1
        .storage()
        .expect("storage")
        .history()
        .export_backup()
        .await
        .expect("export backup");
    let backup_text = String::from_utf8(backup.to_json_bytes().expect("json")).expect("utf8");
    assert!(!backup_text.contains("listen_port"));
    rt1.shutdown().await.expect("shutdown 1");

    // 2. Second boot rebinds the exact persisted port.
    let (rt2, _h2, mut e2) = CoreRuntime::start_with_persisted_listen_port(core_config(
        app.clone(),
        recv.clone(),
        "PortNode",
        None,
    ))
    .await
    .expect("boot 2");
    let second_port = match wait_for_event(&mut e2, "Started 2", |e| {
        matches!(e, CoreEvent::Started { .. })
    })
    .await
    {
        CoreEvent::Started { listen_port, .. } => listen_port,
        _ => unreachable!(),
    };
    assert_eq!(second_port, first_port);
    rt2.shutdown().await.expect("shutdown 2");

    // 3. Occupy saved port -> boot 3 falls back within LISTEN_FALLBACK_PORTS and persists new port.
    let blocker =
        std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, first_port)))
            .expect("bind blocker");
    let (rt3, _h3, mut e3) = CoreRuntime::start_with_persisted_listen_port(core_config(
        app.clone(),
        recv,
        "PortNode",
        None,
    ))
    .await
    .expect("boot 3");
    let fallback_port = match wait_for_event(&mut e3, "Started 3", |e| {
        matches!(e, CoreEvent::Started { .. })
    })
    .await
    {
        CoreEvent::Started { listen_port, .. } => listen_port,
        _ => unreachable!(),
    };
    assert_ne!(fallback_port, first_port);
    assert!(
        fallback_port <= first_port.saturating_add(gridyard_net::config::LISTEN_FALLBACK_PORTS),
        "fallback_port={fallback_port}, first_port={first_port}"
    );
    let saved_after = rt3
        .storage()
        .expect("storage")
        .history()
        .get_preference(PreferenceKey::ListenPort)
        .await
        .expect("get listen_port after fallback");
    assert_eq!(
        saved_after,
        Some(PreferenceValue::ListenPort(fallback_port))
    );
    drop(blocker);
    rt3.shutdown().await.expect("shutdown 3");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn b3_write_gate_alias_and_known_peers_cap_and_degradation() {
    let dir = TempDir::new("b3-known");
    let app = dir.path().join("app");
    let recv = dir.path().join("recv");
    fs::create_dir_all(&recv).expect("mkdir recv");
    let (mut rt, _handle, mut events) =
        CoreRuntime::start(core_config(app.clone(), recv.clone(), "KnownNode", None))
            .await
            .expect("start");
    let _ = wait_for_event(&mut events, "Started", |e| {
        matches!(e, CoreEvent::Started { .. })
    })
    .await;

    // Unauthenticated discovery candidate MUST NOT write to peers_cache.
    let unauth_id = Hex64::from_bytes([0x11; 32]);
    rt.handle_net_event(NetEvent::PeerDiscovered {
        info: DiscoveredPeer {
            peer_id: unauth_id,
            pubkey: Hex64::from_bytes([0x12; 32]),
            device_name: "Stranger".to_owned(),
            tcp_port: 35100,
            candidate_addrs: vec!["192.168.1.99:35100".parse().expect("addr")],
            observed_at_ms: 1_700_000_000_000,
            source: DiscoverySource::Broadcast,
        },
    })
    .await
    .expect("handle unauth discovery");
    assert!(
        rt.storage()
            .expect("storage")
            .history()
            .list_known_peer_cache(50)
            .await
            .expect("list cache")
            .is_empty()
    );

    // Setting alias for unpaired peer fails with TrustRequired.
    let err = rt
        .handle_command(CoreCommand::SetPeerAlias {
            peer_id: unauth_id.to_hex_string(),
            alias: Some("Nope".to_owned()),
        })
        .await
        .expect_err("unpaired alias must fail");
    assert_eq!(err.code, ErrorCode::TrustRequired);

    // Pair one peer in trust store -> PeerDiscovered updates peers_cache; SetPeerAlias sets & clears.
    let paired_id = Hex64::from_bytes([0x22; 32]);
    let paired_key = Hex64::from_bytes([0x23; 32]);
    rt.storage()
        .expect("storage")
        .trust()
        .set_pin(
            paired_id.to_hex_string(),
            paired_key.to_hex_string(),
            TrustState::Pending,
        )
        .await
        .expect("set pending");
    rt.storage()
        .expect("storage")
        .trust()
        .set_pin(
            paired_id.to_hex_string(),
            paired_key.to_hex_string(),
            TrustState::Trusted,
        )
        .await
        .expect("set trusted");
    rt.handle_net_event(NetEvent::PeerDiscovered {
        info: DiscoveredPeer {
            peer_id: paired_id,
            pubkey: paired_key,
            device_name: "Lab-Box".to_owned(),
            tcp_port: 35200,
            candidate_addrs: vec!["192.168.1.20:35200".parse().expect("addr")],
            observed_at_ms: 1_700_000_000_500,
            source: DiscoverySource::Broadcast,
        },
    })
    .await
    .expect("paired discovery");
    rt.handle_command(CoreCommand::SetPeerAlias {
        peer_id: paired_id.to_hex_string(),
        alias: Some("  宿舍主机  ".to_owned()),
    })
    .await
    .expect("set alias");
    let alias_ev = wait_for_event(&mut events, "PeerAliasUpdated", |e| {
        matches!(e, CoreEvent::PeerAliasUpdated { .. })
    })
    .await;
    assert_eq!(
        alias_ev,
        CoreEvent::PeerAliasUpdated {
            peer_id: paired_id.to_hex_string(),
            alias: Some("宿舍主机".to_owned()),
        }
    );

    // Seed 505 trusted peers to verify hard 500 cap + truncated = true.
    for idx in 0..505_u32 {
        let mut raw = [0u8; 32];
        raw[0..4].copy_from_slice(&idx.to_be_bytes());
        raw[31] = 0x77;
        let id = Hex64::from_bytes(raw).to_hex_string();
        let key = Hex64::from_bytes([0x88; 32]).to_hex_string();
        let trust = rt.storage().expect("storage").trust();
        trust
            .set_pin(id.clone(), key.clone(), TrustState::Pending)
            .await
            .expect("pending");
        trust
            .set_pin(id, key, TrustState::Trusted)
            .await
            .expect("trusted");
    }
    rt.handle_command(CoreCommand::ListKnownPeers)
        .await
        .expect("list known peers");
    let snapshot = wait_for_event(&mut events, "KnownPeersSnapshot", |e| {
        matches!(e, CoreEvent::KnownPeersSnapshot { .. })
    })
    .await;
    match snapshot {
        CoreEvent::KnownPeersSnapshot { peers, truncated } => {
            assert_eq!(peers.len(), MAX_KNOWN_PEERS);
            assert!(truncated);
            assert_eq!(peers[0].peer_id, paired_id.to_hex_string());
            assert_eq!(peers[0].alias.as_deref(), Some("宿舍主机"));
            assert_eq!(peers[0].visual_state, "Trusted");
            assert_eq!(peers[0].last_addrs, vec!["192.168.1.20"]);
            assert_eq!(peers[0].last_tcp_port, Some(35200));
        }
        other => panic!("expected KnownPeersSnapshot, got {other:?}"),
    }

    // Clear alias.
    rt.handle_command(CoreCommand::SetPeerAlias {
        peer_id: paired_id.to_hex_string(),
        alias: Some("   ".to_owned()),
    })
    .await
    .expect("clear alias");
    let cleared = wait_for_event(&mut events, "PeerAliasUpdated clear", |e| {
        matches!(e, CoreEvent::PeerAliasUpdated { .. })
    })
    .await;
    assert_eq!(
        cleared,
        CoreEvent::PeerAliasUpdated {
            peer_id: paired_id.to_hex_string(),
            alias: None,
        }
    );
    rt.shutdown().await.expect("shutdown");

    // Read-only future schema DB (SQLite header offset 60 stores big-endian user_version):
    // SetPeerAlias returns HistoryStoreCorrupt, ListKnownPeers still returns trust keys!
    {
        let db_path = app.join("gridyard.db");
        let mut bytes = fs::read(&db_path).expect("read db");
        bytes[60..64].copy_from_slice(&99_u32.to_be_bytes());
        fs::write(&db_path, bytes).expect("bump uv");
    }
    let (mut rt_ro, _h_ro, mut e_ro) =
        CoreRuntime::start(core_config(app, recv, "KnownNode", None))
            .await
            .expect("start read-only");
    let err = rt_ro
        .handle_command(CoreCommand::SetPeerAlias {
            peer_id: paired_id.to_hex_string(),
            alias: Some("ro".to_owned()),
        })
        .await
        .expect_err("read-only alias must fail");
    assert_eq!(err.code, ErrorCode::HistoryStoreCorrupt);
    rt_ro
        .handle_command(CoreCommand::ListKnownPeers)
        .await
        .expect("list known peers on read-only DB");
    let snap_ro = wait_for_event(&mut e_ro, "KnownPeersSnapshot ro", |e| {
        matches!(e, CoreEvent::KnownPeersSnapshot { .. })
    })
    .await;
    assert!(matches!(
        snap_ro,
        CoreEvent::KnownPeersSnapshot { ref peers, truncated: true } if peers.len() == MAX_KNOWN_PEERS
    ));
    rt_ro.shutdown().await.expect("shutdown ro");
}
