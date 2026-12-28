// SPDX-License-Identifier: MIT OR Apache-2.0
//! T-023 Wave 1+2 端到端全旅程集成测试（不修改 `core_e2e.rs` 与既有 DTO 夹具）。
//!
//! 覆盖闭环：
//! - B1 发现与重扫 → B2 单播询问与错误枚举 → B3 别名与 `peers_cache v2` → B14 在线刷新
//! - B11 14 键偏好读写与非法键 `ProtocolViolation`（`http_compat_enabled` 拒落库）
//! - B4 历史分页 / 最近会话 / 未读水位（`mark_conversation_read` 不改 `delivery_state`）
//! - B18 接收索引 / 失效灰态 / 只删 `transfer_items` 行（磁盘文件与父会话完好）→ B16 路径防逃逸
//! - B7 门户启停与 `≤ 500 ms` `.part` 清理
//! - B9 会话级中继宿主授权启停 + `GYR1-` 邀请 + `DEC-016` 禁聊

#![allow(clippy::expect_used, clippy::panic)]

use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gridyard_core::{
    CoreCommand, CoreConfig, CoreEvent, CoreRuntime, DesktopStartOptions, DtoTarget,
    DtoTimelineItem, RelayInviteRoleDto, WebPortalAction,
};
use gridyard_net::NetNode;
use gridyard_net::api::{
    ConnectionInfo, DiscoveredPeer, DiscoverySource, NetCommand, NetEvent, NetHandle, PeerTarget,
    TransferDecision, TrustGate,
};
use gridyard_net::config::{EngineParams, ListenConfig, NetConfig};
use gridyard_proto::control::{ChatAckStatus, LinkTier, RelayInvite, RelayRole, RelayTicket};
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::{Hex64, SessionId};
use gridyard_storage::{
    ChatDeliveryState, ChatDirection, ChatFilter, ChatMessage, ChatPathTier, ItemState,
    SessionDirection, Storage, TerminalState, TransferItem, TransferSession, TransportTier,
    TrustState,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio_util::task::TaskTracker;

const WAIT: Duration = Duration::from_secs(6);
const COMPAT_ACK: &str = "I_ACKNOWLEDGE_NO_ENCRYPTION_AND_NO_SECURE_CONTEXT";

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path =
            std::env::temp_dir().join(format!("gy-t023-e2e-{}-{tag}-{nanos}", std::process::id()));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn pick_free_tcp_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind ephemeral tcp port");
    listener.local_addr().expect("tcp local_addr").port()
}

fn pick_free_udp_port() -> u16 {
    let sock = UdpSocket::bind(("127.0.0.1", 0)).expect("bind ephemeral udp port");
    sock.local_addr().expect("udp local_addr").port()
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

fn net_config(app_data_dir: PathBuf, name: &str) -> NetConfig {
    NetConfig {
        app_data_dir,
        device_name: name.to_owned(),
        listen: ListenConfig { preferred_port: 0 },
        disco_bind: None,
        announced_addrs: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
        relay_host_enabled: false,
        params: EngineParams::default(),
        outbound_tap: None,
    }
}

async fn wait_for_event<F>(
    events: &mut mpsc::Receiver<CoreEvent>,
    label: &str,
    mut pred: F,
) -> CoreEvent
where
    F: FnMut(&CoreEvent) -> bool,
{
    tokio::time::timeout(WAIT, async {
        while let Some(ev) = events.recv().await {
            if pred(&ev) {
                return ev;
            }
        }
        panic!("event channel closed while waiting for {label}");
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {label}"))
}

fn decode_b64url_nopad(input: &str) -> Result<Vec<u8>, &'static str> {
    fn val(b: u8) -> Result<u32, &'static str> {
        match b {
            b'A'..=b'Z' => Ok(u32::from(b - b'A')),
            b'a'..=b'z' => Ok(u32::from(b - b'a') + 26),
            b'0'..=b'9' => Ok(u32::from(b - b'0') + 52),
            b'-' => Ok(62),
            b'_' => Ok(63),
            _ => Err("invalid base64url byte"),
        }
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    let (chunks, rem) = bytes.as_chunks::<4>();
    for c in chunks {
        let n = (val(c[0])? << 18) | (val(c[1])? << 12) | (val(c[2])? << 6) | val(c[3])?;
        out.push(((n >> 16) & 0xff) as u8);
        out.push(((n >> 8) & 0xff) as u8);
        out.push((n & 0xff) as u8);
    }
    match rem {
        [] => {}
        [a, b] => {
            let n = (val(*a)? << 18) | (val(*b)? << 12);
            out.push(((n >> 16) & 0xff) as u8);
        }
        [a, b, c] => {
            let n = (val(*a)? << 18) | (val(*b)? << 12) | (val(*c)? << 6);
            out.push(((n >> 16) & 0xff) as u8);
            out.push(((n >> 8) & 0xff) as u8);
        }
        _ => return Err("invalid base64url tail length"),
    }
    Ok(out)
}

fn decode_gyr1_invite(code: &str, expected_role: RelayRole) -> RelayInvite {
    assert!(code.starts_with("GYR1-"), "missing GYR1- prefix");
    assert!(!code.contains('='), "GYR1- must be unpadded");
    let raw = decode_b64url_nopad(&code[5..]).expect("decode base64url");
    let value: Value = serde_json::from_slice(&raw).expect("parse invite json");
    let obj = value.as_object().expect("invite json object");
    assert_eq!(obj.len(), 6, "invite must have exact 6 fields");
    let role_str = value["role"].as_str().expect("role");
    let role = match role_str {
        "sender" => RelayRole::Sender,
        "receiver" => RelayRole::Receiver,
        other => panic!("unexpected role {other}"),
    };
    assert_eq!(role, expected_role);
    RelayInvite {
        relay_addr: value["relay_addr"].as_str().expect("relay_addr").to_owned(),
        ticket: RelayTicket {
            session_id: SessionId::from_hex(value["session_id"].as_str().expect("session_id"))
                .expect("session_id hex"),
            ticket_id: value["ticket_id"].as_str().expect("ticket_id").to_owned(),
            role,
            expires_at_ms: value["expires_at_ms"]
                .as_str()
                .expect("expires_at_ms")
                .parse::<u64>()
                .expect("expires_at_ms u64"),
            mac_hex: Hex64::from_hex(value["mac_hex"].as_str().expect("mac_hex"))
                .expect("mac_hex hex"),
        },
    }
}

struct RelayEndpoint {
    owner: Option<NetNode>,
    handle: NetHandle,
    peer_id: Hex64,
    pubkey: Hex64,
    port: u16,
    tasks: TaskTracker,
}

impl RelayEndpoint {
    fn dto_target(&self) -> DtoTarget {
        DtoTarget {
            peer_id: self.peer_id.to_hex_string(),
            addresses: vec!["127.0.0.1".to_owned()],
            tcp_port: self.port,
        }
    }

    fn peer_target(&self) -> PeerTarget {
        PeerTarget {
            peer_id: self.peer_id,
            addrs: vec![SocketAddr::from((Ipv4Addr::LOCALHOST, self.port))],
            relay: None,
        }
    }

    async fn shutdown(&mut self) {
        if let Some(mut owner) = self.owner.take() {
            owner.shutdown().await.expect("shutdown net endpoint");
            assert_eq!(owner.live_task_count(), 0);
        }
        self.tasks.close();
        self.tasks.wait().await;
    }
}

async fn start_relay_endpoint(app_dir: PathBuf, recv_dir: PathBuf, name: &str) -> RelayEndpoint {
    let (owner, handle, mut events) = NetNode::start(net_config(app_dir, name))
        .await
        .expect("start net endpoint");
    let peer_id = owner.peer_id();
    let pubkey = owner.local_pubkey();
    let port = owner.local_addr().port();
    let tasks = TaskTracker::new();
    tasks.spawn(async move {
        while let Some(ev) = events.recv().await {
            match ev {
                NetEvent::AuthorizePeer { reply, .. } => {
                    let _ = reply.send(TrustGate::TrustedMatch);
                }
                NetEvent::ChatReceived { reply, .. } => {
                    let _ = reply.send(ChatAckStatus::Delivered);
                }
                NetEvent::TransferOffered { reply, .. } => {
                    let _ = reply.send(TransferDecision::Accept {
                        dest_dir: recv_dir.clone(),
                    });
                }
                _ => {}
            }
        }
    });
    RelayEndpoint {
        owner: Some(owner),
        handle,
        peer_id,
        pubkey,
        port,
        tasks,
    }
}

async fn seed_trusted_peer(app_dir: &Path, peer_id: Hex64, pubkey: Hex64) {
    let (storage, _) = Storage::open(app_dir).expect("open storage to seed trust");
    let trust = storage.trust();
    trust
        .set_pin(
            peer_id.to_hex_string(),
            pubkey.to_hex_string(),
            TrustState::Pending,
        )
        .await
        .expect("seed pending");
    trust
        .set_pin(
            peer_id.to_hex_string(),
            pubkey.to_hex_string(),
            TrustState::Trusted,
        )
        .await
        .expect("seed trusted");
    let report = tokio::task::spawn_blocking(move || storage.shutdown())
        .await
        .expect("join trust seed shutdown");
    assert!(!report.history_actor_panicked && !report.trust_actor_panicked);
}

async fn connect_core_direct(
    runtime: &mut CoreRuntime,
    endpoint: &RelayEndpoint,
) -> ConnectionInfo {
    let (reply, rx) = oneshot::channel();
    runtime
        .net_handle()
        .command_tx()
        .send(NetCommand::Connect {
            target: endpoint.peer_target(),
            reply,
        })
        .await
        .expect("send NetCommand::Connect");
    tokio::pin!(rx);
    let deadline = Instant::now() + WAIT;
    loop {
        tokio::select! {
            res = &mut rx => {
                let info = res.expect("connect reply dropped").expect("connect failed");
                assert_eq!(info.peer_id, endpoint.peer_id);
                return info;
            }
            ev = runtime.next_net_event() => {
                let ev = ev.expect("net events closed during connect");
                let unhandled = runtime.handle_net_event(ev).await.expect("handle net event");
                if let Some(NetEvent::RelayHostChanged { .. }) = unhandled {
                    continue;
                }
                assert!(unhandled.is_none(), "unexpected unhandled net event");
            }
            () = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
                panic!("timed out connecting host to endpoint");
            }
        }
    }
}

async fn read_http_reply(stream: &mut TcpStream) -> (u16, String) {
    let mut raw = Vec::new();
    while !raw.ends_with(b"\r\n\r\n") {
        assert!(raw.len() < 16_384, "http response headers too large");
        raw.push(stream.read_u8().await.expect("read header byte"));
    }
    let headers = String::from_utf8(raw).expect("utf8 headers");
    let status: u16 = headers
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse()
        .expect("status u16");
    let len = headers
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .map(|(_, v)| v.trim().parse::<usize>().expect("content-length"))
        .unwrap_or(0);
    let mut body = vec![0u8; len];
    stream.read_exact(&mut body).await.expect("read body");
    (status, String::from_utf8(body).expect("utf8 body"))
}

fn list_part_files(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .is_some_and(|n| n.to_string_lossy().contains(".part."))
                })
                .collect()
        })
        .unwrap_or_default()
}

async fn probe_identity(app_data_dir: &Path, device_name: &str) -> (Hex64, Hex64) {
    let (mut node, _handle, _events) =
        NetNode::start(net_config(app_data_dir.to_path_buf(), device_name))
            .await
            .expect("start identity probe node");
    let result = (node.peer_id(), node.local_pubkey());
    node.shutdown().await.expect("shutdown probe node");
    result
}

/// B1 + B2 + B3 + B14：发现重扫 → 单播询问与错误枚举 → 信任别名与 `peers_cache v2` 持久化 → 在线刷新静默不冒充 online。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn b1_b2_b3_b14_discovery_inquiry_alias_and_presence_refresh() {
    let dir_a = TempDir::new("j1-a");
    let dir_b = TempDir::new("j1-b");
    let app_a = dir_a.path().join("app");
    let app_b = dir_b.path().join("app");
    let recv_a = dir_a.path().join("recv");
    let recv_b = dir_b.path().join("recv");
    fs::create_dir_all(&app_b).expect("mkdir app b");
    fs::create_dir_all(&recv_a).expect("mkdir recv a");
    fs::create_dir_all(&recv_b).expect("mkdir recv b");
    let (peer_b_id, peer_b_pubkey) = probe_identity(&app_b, "Journey-B").await;

    let (mut rt_a, handle_a, mut events_a) = CoreRuntime::start_desktop(
        core_config(
            app_a.clone(),
            recv_a.clone(),
            "Journey-A",
            Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))),
        ),
        DesktopStartOptions::default(),
    )
    .await
    .expect("start A");
    let (rt_b, handle_b, mut events_b) = CoreRuntime::start_desktop(
        core_config(
            app_b,
            recv_b,
            "Journey-B",
            Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))),
        ),
        DesktopStartOptions::default(),
    )
    .await
    .expect("start B");

    let (peer_b_hex, port_b) = match wait_for_event(&mut events_b, "Started B", |e| {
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
    assert_eq!(peer_b_hex, peer_b_id.to_hex_string());

    // B1: DiscoveryStateChanged reports active listener.
    let disco_ev = wait_for_event(&mut events_a, "DiscoveryStateChanged A", |e| {
        matches!(e, CoreEvent::DiscoveryStateChanged { .. })
    })
    .await;
    assert!(matches!(
        disco_ev,
        CoreEvent::DiscoveryStateChanged {
            listening: true,
            ..
        }
    ));
    rt_a.set_disco_inquiry_port(port_b);

    // B3: Seed Node-B as trusted and cache discovery entry + set alias before restarting.
    rt_a.storage()
        .expect("storage a")
        .trust()
        .set_pin(
            peer_b_hex.clone(),
            peer_b_pubkey.to_hex_string(),
            TrustState::Pending,
        )
        .await
        .expect("seed pending");
    rt_a.storage()
        .expect("storage a")
        .trust()
        .set_pin(
            peer_b_hex.clone(),
            peer_b_pubkey.to_hex_string(),
            TrustState::Trusted,
        )
        .await
        .expect("seed trusted");

    let task_a = tokio::spawn(rt_a.run());
    let task_b = tokio::spawn(rt_b.run());

    // B2: Invalid public IP / hostname rejected synchronously.
    for bad in ["8.8.8.8", "dorm.local"] {
        let err = handle_a
            .command(CoreCommand::InquirePeer {
                address: bad.to_owned(),
            })
            .await
            .expect_err("reject invalid address");
        assert_eq!(err.code, ErrorCode::ProtocolViolation);
    }

    // B1: RescanPeers succeeds.
    handle_a
        .command(CoreCommand::RescanPeers)
        .await
        .expect("rescan ok");

    // B2: Valid loopback inquiry finds Node-B with source="inquiry".
    handle_a
        .command(CoreCommand::InquirePeer {
            address: "127.0.0.1".to_owned(),
        })
        .await
        .expect("inquire loopback ok");
    let found = wait_for_event(
        &mut events_a,
        "PeerDiscovered inquiry",
        |e| matches!(e, CoreEvent::PeerDiscovered { peer_id, .. } if peer_id == &peer_b_hex),
    )
    .await;
    assert_eq!(
        found,
        CoreEvent::PeerDiscovered {
            peer_id: peer_b_hex.clone(),
            device_name: "Journey-B".to_owned(),
            tcp_port: port_b,
            address: "127.0.0.1".to_owned(),
            source: Some("inquiry".to_owned()),
        }
    );

    // B3: Persist alias on trusted peer.
    handle_a
        .command(CoreCommand::SetPeerAlias {
            peer_id: peer_b_hex.clone(),
            alias: Some("舍友笔记本".to_owned()),
        })
        .await
        .expect("set alias");
    let alias_ev = wait_for_event(&mut events_a, "PeerAliasUpdated", |e| {
        matches!(e, CoreEvent::PeerAliasUpdated { .. })
    })
    .await;
    assert_eq!(
        alias_ev,
        CoreEvent::PeerAliasUpdated {
            peer_id: peer_b_hex.clone(),
            alias: Some("舍友笔记本".to_owned()),
        }
    );

    // Stop Node-B so Node-B is genuinely offline during B14 presence refresh.
    handle_b
        .command(CoreCommand::Shutdown)
        .await
        .expect("shutdown b");
    task_b.await.expect("join b").expect("b ok");

    // B14: RefreshPresence against offline peer emits KnownPeersSnapshot, zero Error, never "online".
    handle_a
        .command(CoreCommand::RefreshPresence {})
        .await
        .expect("refresh presence ok");
    let mut saw_snapshot = false;
    tokio::time::timeout(WAIT, async {
        while let Some(ev) = events_a.recv().await {
            assert!(
                !matches!(ev, CoreEvent::Error { .. }),
                "B14 must be silent on unreachable peer, got {ev:?}"
            );
            if let CoreEvent::KnownPeersSnapshot { peers, .. } = ev
                && let Some(p) = peers.iter().find(|p| p.peer_id == peer_b_hex)
            {
                assert_eq!(p.alias.as_deref(), Some("舍友笔记本"));
                assert_ne!(p.presence, "online", "offline peer must not claim online");
                saw_snapshot = true;
                break;
            }
        }
    })
    .await
    .expect("timed out waiting for B14 KnownPeersSnapshot");
    assert!(saw_snapshot);

    handle_a
        .command(CoreCommand::Shutdown)
        .await
        .expect("shutdown a");
    task_a.await.expect("join a").expect("a ok");

    // Restart Node-A with disco_bind = None: alias persists in peers_cache v2; InquirePeer reports discovery_unavailable; B14 stays silent.
    let (mut rt_a2, handle_a2, mut events_a2) = CoreRuntime::start_desktop(
        core_config(app_a, recv_a, "Journey-A", None),
        DesktopStartOptions::default(),
    )
    .await
    .expect("restart A");
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(1_700_000_000_000);
    // Ensure a fresh cache timestamp so B14 selects the offline peer (which still hits unused UDP port).
    rt_a2
        .handle_net_event(NetEvent::PeerDiscovered {
            info: DiscoveredPeer {
                peer_id: peer_b_id,
                pubkey: peer_b_pubkey,
                device_name: "Journey-B".to_owned(),
                tcp_port: port_b,
                candidate_addrs: vec![SocketAddr::from((Ipv4Addr::LOCALHOST, port_b))],
                observed_at_ms: now_ms,
                source: DiscoverySource::Broadcast,
            },
        })
        .await
        .expect("seed cache entry");
    let unused_udp = pick_free_udp_port();
    rt_a2.set_disco_inquiry_port(unused_udp);
    let task_a2 = tokio::spawn(rt_a2.run());

    handle_a2
        .command(CoreCommand::ListKnownPeers)
        .await
        .expect("list known peers");
    let snap = wait_for_event(&mut events_a2, "KnownPeersSnapshot after restart", |e| {
        matches!(e, CoreEvent::KnownPeersSnapshot { .. })
    })
    .await;
    if let CoreEvent::KnownPeersSnapshot { peers, .. } = snap {
        let p = peers
            .iter()
            .find(|p| p.peer_id == peer_b_hex)
            .expect("peer_b persisted in peers_cache v2");
        assert_eq!(p.alias.as_deref(), Some("舍友笔记本"));
    }

    handle_a2
        .command(CoreCommand::InquirePeer {
            address: "127.0.0.1".to_owned(),
        })
        .await
        .expect("inquire with disco off");
    let failed = wait_for_event(&mut events_a2, "InquiryFailed unavailable", |e| {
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

    handle_a2
        .command(CoreCommand::RefreshPresence {})
        .await
        .expect("refresh presence disco off");
    tokio::time::timeout(WAIT, async {
        while let Some(ev) = events_a2.recv().await {
            assert!(!matches!(ev, CoreEvent::Error { .. }));
            if matches!(ev, CoreEvent::KnownPeersSnapshot { .. }) {
                break;
            }
        }
    })
    .await
    .expect("timed out waiting for silent B14 snapshot");

    handle_a2
        .command(CoreCommand::Shutdown)
        .await
        .expect("shutdown a2");
    task_a2.await.expect("join a2").expect("a2 ok");
}

/// B11 + B4 + B18 + B16：14 键偏好与拒写非法键 → 历史分页/未读水位不改 `delivery_state` → 接收索引与只删 `transfer_items` → 路径防逃逸。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn b11_b4_b18_b16_full_journey_preserves_disk_and_delivery_state() {
    let dir = TempDir::new("j2");
    let app_dir = dir.path().join("app");
    let recv_dir = dir.path().join("recv");
    let sibling_dir = dir.path().join("recv2");
    fs::create_dir_all(recv_dir.join("nested")).expect("mkdir nested");
    fs::create_dir_all(&sibling_dir).expect("mkdir sibling");

    let present_file = recv_dir.join("nested/syllabus.pdf");
    let payload = b"gridyard-t023-keep-me-on-disk";
    fs::write(&present_file, payload).expect("write present file");
    let outside_file = sibling_dir.join("secret.txt");
    fs::write(&outside_file, b"outside").expect("write outside file");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside_file, recv_dir.join("escape.txt"))
        .expect("create symlink escape");

    let peer_a = "a".repeat(64);
    let sid_recv = "1".repeat(32);
    let sid_web = "2".repeat(32);
    let sid_send = "3".repeat(32);
    let sid_bad_rel = "4".repeat(32);
    let sid_escape = "5".repeat(32);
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
            body: "msg one".to_owned(),
            utc_ms: now_ms.saturating_sub(3_000),
        })
        .await
        .expect("chat 1");
        h.insert_chat_message(ChatMessage {
            msg_id: msg_2.to_owned(),
            peer_id: peer_a.clone(),
            direction: ChatDirection::Recv,
            path_tier: ChatPathTier::Direct,
            delivery_state: ChatDeliveryState::Delivered,
            body: "msg two".to_owned(),
            utc_ms: now_ms.saturating_sub(500),
        })
        .await
        .expect("chat 2");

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
            created_at_ms: now_ms.saturating_sub(2_000),
            finished_at_ms: Some(now_ms.saturating_sub(1_500)),
        })
        .await
        .expect("recv session");
        h.upsert_transfer_item(TransferItem {
            session_id: sid_recv.clone(),
            file_index: 0,
            rel_path: "nested/syllabus.pdf".to_owned(),
            final_name: Some("syllabus.pdf".to_owned()),
            size_bytes: payload.len() as u64,
            blake3_root: None,
            item_state: ItemState::Saved,
            error_code: None,
        })
        .await
        .expect("present item");
        h.upsert_transfer_item(TransferItem {
            session_id: sid_recv.clone(),
            file_index: 1,
            rel_path: "deleted.png".to_owned(),
            final_name: Some("deleted.png".to_owned()),
            size_bytes: 1024,
            blake3_root: None,
            item_state: ItemState::Saved,
            error_code: None,
        })
        .await
        .expect("missing item");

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
            created_at_ms: now_ms.saturating_sub(1_000),
            finished_at_ms: Some(now_ms.saturating_sub(900)),
        })
        .await
        .expect("web session");
        h.upsert_transfer_item(TransferItem {
            session_id: sid_web.clone(),
            file_index: 0,
            rel_path: "phone-missing.zip".to_owned(),
            final_name: Some("phone-missing.zip".to_owned()),
            size_bytes: 2048,
            blake3_root: None,
            item_state: ItemState::Saved,
            error_code: None,
        })
        .await
        .expect("web item");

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
            created_at_ms: now_ms.saturating_sub(800),
            finished_at_ms: Some(now_ms.saturating_sub(700)),
        })
        .await
        .expect("send session");
        h.upsert_transfer_item(TransferItem {
            session_id: sid_send.clone(),
            file_index: 0,
            rel_path: "sent.txt".to_owned(),
            final_name: Some("sent.txt".to_owned()),
            size_bytes: 10,
            blake3_root: None,
            item_state: ItemState::Saved,
            error_code: None,
        })
        .await
        .expect("send item");

        h.insert_session(TransferSession {
            session_id: sid_bad_rel.clone(),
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
        .expect("bad rel session");
        let bad_rel_item = TransferItem {
            session_id: sid_bad_rel.clone(),
            file_index: 0,
            rel_path: r"..\recv2\secret.txt".to_owned(),
            final_name: Some("secret.txt".to_owned()),
            size_bytes: 7,
            blake3_root: None,
            item_state: ItemState::Saved,
            error_code: None,
        };
        // Unix 上 `..\recv2\secret.txt` 是一个普通文件名，可入库，留待 resolve 阶段按协议拒绝；
        // Windows 的 `Path::components` 以 `\` 为分隔符，存储层在写入时就拒绝（更严格、正确）。
        #[cfg(unix)]
        h.upsert_transfer_item(bad_rel_item)
            .await
            .expect("bad rel item");
        #[cfg(windows)]
        assert!(matches!(
            h.upsert_transfer_item(bad_rel_item).await,
            Err(gridyard_storage::StorageError::InvalidArgument { field: "rel_path" })
        ));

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
            created_at_ms: now_ms.saturating_sub(600),
            finished_at_ms: Some(now_ms.saturating_sub(580)),
        })
        .await
        .expect("escape session");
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
        .expect("escape item");

        let _ = storage.shutdown();
    }

    let (rt, core, mut events) = CoreRuntime::start_desktop(
        core_config(app_dir.clone(), recv_dir.clone(), "J2", None),
        DesktopStartOptions::default(),
    )
    .await
    .expect("start J2");
    let task = tokio::spawn(rt.run());

    // B11: 14 keys present, http_compat_enabled & unknown rejected with ProtocolViolation.
    core.command(CoreCommand::GetPreferences)
        .await
        .expect("get prefs");
    let ev = wait_for_event(&mut events, "PreferencesSnapshot", |e| {
        matches!(e, CoreEvent::PreferencesSnapshot { .. })
    })
    .await;
    if let CoreEvent::PreferencesSnapshot { values } = ev {
        assert_eq!(values.len(), 17, "expected 17 preference keys");
        assert_eq!(values.get("presence_auto_refresh"), Some(&json!(true)));
        assert_eq!(values.get("web_portal_enabled"), Some(&json!(false)));
        assert!(!values.contains_key("http_compat_enabled"));
    }
    for bad_key in ["http_compat_enabled", "nonexistent_pref_key"] {
        let err = core
            .command(CoreCommand::SetPreference {
                key: bad_key.to_owned(),
                value: json!(true),
            })
            .await
            .expect_err("reject illegal pref key");
        assert_eq!(err.code, ErrorCode::ProtocolViolation);
    }
    core.command(CoreCommand::SetPreference {
        key: "appearance".to_owned(),
        value: json!("dark"),
    })
    .await
    .expect("set appearance");
    let _ = wait_for_event(&mut events, "PreferenceUpdated appearance", |e| {
        matches!(e, CoreEvent::PreferenceUpdated { key, value } if key == "appearance" && value == &json!("dark"))
    })
    .await;

    // B4: Recent conversations excludes WebRecv, unread=2 -> mark_conversation_read -> unread=0.
    core.command(CoreCommand::ListRecentConversations { limit: 10 })
        .await
        .expect("list recent");
    let ev = wait_for_event(&mut events, "RecentConversationsSnapshot", |e| {
        matches!(e, CoreEvent::RecentConversationsSnapshot { .. })
    })
    .await;
    if let CoreEvent::RecentConversationsSnapshot { conversations, .. } = ev {
        assert_eq!(conversations.len(), 1);
        assert_eq!(conversations[0].peer_id, peer_a);
        assert_eq!(conversations[0].unread_count, 2);
    }
    core.command(CoreCommand::MarkConversationRead {
        peer_id: peer_a.clone(),
    })
    .await
    .expect("mark read");
    core.command(CoreCommand::ListRecentConversations { limit: 10 })
        .await
        .expect("list recent after mark");
    let ev = wait_for_event(&mut events, "RecentConversationsSnapshot 0", |e| {
        matches!(e, CoreEvent::RecentConversationsSnapshot { .. })
    })
    .await;
    if let CoreEvent::RecentConversationsSnapshot { conversations, .. } = ev {
        assert_eq!(conversations[0].unread_count, 0);
    }

    // B4: Paginated timeline & verify delivery_state remains "delivered" (never mutated by mark read).
    core.command(CoreCommand::LoadPeerTimeline {
        peer_id: peer_a.clone(),
        before_ms: None,
        before_kind: None,
        before_id: None,
        limit: 2,
    })
    .await
    .expect("timeline page 1");
    let (next_ms, next_kind, next_id) = match wait_for_event(&mut events, "timeline p1", |e| {
        matches!(e, CoreEvent::PeerTimelinePage { .. })
    })
    .await
    {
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
            if let DtoTimelineItem::Chat { delivery_state, .. } = &items[0] {
                assert_eq!(delivery_state, "delivered");
            }
            (next_before_ms, next_before_kind, next_before_id)
        }
        _ => panic!("expected timeline page"),
    };
    core.command(CoreCommand::LoadPeerTimeline {
        peer_id: peer_a.clone(),
        before_ms: next_ms.and_then(|s| s.parse::<u64>().ok()),
        before_kind: next_kind,
        before_id: next_id,
        limit: 20,
    })
    .await
    .expect("timeline page 2");
    if let CoreEvent::PeerTimelinePage { has_more, .. } =
        wait_for_event(&mut events, "timeline p2", |e| {
            matches!(e, CoreEvent::PeerTimelinePage { .. })
        })
        .await
    {
        assert!(!has_more);
    }

    // B18: Received files index & missing gray state.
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
    if let CoreEvent::ReceivedFilesPage { items, .. } =
        wait_for_event(&mut events, "ReceivedFilesPage", |e| {
            matches!(e, CoreEvent::ReceivedFilesPage { .. })
        })
        .await
    {
        assert!(items.iter().all(|i| i.session_id != sid_send));
        let ok = items
            .iter()
            .find(|i| i.session_id == sid_recv && i.file_index == 0)
            .expect("present item");
        assert!(ok.exists_on_disk);
        let gone = items
            .iter()
            .find(|i| i.session_id == sid_recv && i.file_index == 1)
            .expect("missing item");
        assert!(!gone.exists_on_disk);
    }

    // B16: Path traversal / send / missing / symlink escape rejected.
    assert_eq!(
        core.resolve_saved_item_path(&sid_recv, 0)
            .await
            .expect("valid B16 path"),
        fs::canonicalize(&present_file).expect("canonical present file")
    );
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
    // Windows 上该 rel_path 在写入时即被存储层拒绝（见上文），无从入库，故仅 Unix 断言 resolve 阶段。
    #[cfg(unix)]
    assert_eq!(
        core.resolve_saved_item_path(&sid_bad_rel, 0)
            .await
            .expect_err("reject backslash traversal")
            .code,
        ErrorCode::UnsafePath
    );
    #[cfg(unix)]
    assert_eq!(
        core.resolve_saved_item_path(&sid_escape, 0)
            .await
            .expect_err("reject symlink escape")
            .code,
        ErrorCode::UnsafePath
    );

    // B18: Remove missing + remove present record -> disk file & parent session remain intact.
    core.command(CoreCommand::ClearMissingReceivedRecords)
        .await
        .expect("clear missing");
    if let CoreEvent::ReceivedRecordsRemoved {
        removed_item_ids, ..
    } = wait_for_event(&mut events, "removed missing", |e| {
        matches!(e, CoreEvent::ReceivedRecordsRemoved { .. })
    })
    .await
    {
        assert!(removed_item_ids.contains(&format!("{sid_recv}:1")));
        assert!(removed_item_ids.contains(&format!("{sid_web}:0")));
        assert!(!removed_item_ids.contains(&format!("{sid_recv}:0")));
    }
    core.command(CoreCommand::RemoveReceivedRecords {
        item_ids: vec![format!("{sid_recv}:0")],
    })
    .await
    .expect("remove present row");
    let _ = wait_for_event(&mut events, "removed present", |e| {
        matches!(e, CoreEvent::ReceivedRecordsRemoved { .. })
    })
    .await;
    assert_eq!(
        fs::read(&present_file).expect("file stays on disk"),
        payload
    );

    core.command(CoreCommand::Shutdown).await.expect("shutdown");
    task.await.expect("join").expect("ok");

    // Reopen SQLite directly to verify prefs persisted, delivery_state unchanged, parent sessions intact.
    let (storage, _) = Storage::open(&app_dir).expect("reopen storage");
    let h = storage.history();
    assert!(
        h.get_session(sid_recv.clone())
            .await
            .expect("sess")
            .is_some()
    );
    assert!(h.get_session(sid_web).await.expect("web sess").is_some());
    assert!(
        h.list_transfer_items(sid_recv)
            .await
            .expect("items")
            .is_empty()
    );
    let chats = h
        .list_chat_messages(ChatFilter {
            peer_id: Some(peer_a),
            limit: 10,
            ..ChatFilter::default()
        })
        .await
        .expect("chats");
    assert_eq!(chats.len(), 2);
    assert!(
        chats
            .iter()
            .all(|c| c.delivery_state == ChatDeliveryState::Delivered),
        "mark_conversation_read must never mutate delivery_state"
    );
    let _ = storage.shutdown();
}

/// B7：门户按需启停 + 真实挂起上传产生 `.part.*` → `Stop` 后 `≤ 500 ms` 清理干净且句柄归空。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn b7_portal_start_stop_cleans_stalled_part_within_500ms() {
    let dir = TempDir::new("j3-b7");
    let app_dir = dir.path().join("app");
    let recv_dir = dir.path().join("recv");
    fs::create_dir_all(&recv_dir).expect("mkdir recv");
    let port = pick_free_tcp_port();

    let (rt, core, mut events) = CoreRuntime::start_desktop(
        core_config(app_dir, recv_dir.clone(), "J3-B7", None),
        DesktopStartOptions {
            persist_portal_preferences: true,
            ..DesktopStartOptions::default()
        },
    )
    .await
    .expect("start desktop");
    let task = tokio::spawn(rt.run());
    assert!(core.portal_handle().await.is_none());

    core.command(CoreCommand::WebPortal {
        action: WebPortalAction::Start { port: Some(port) },
    })
    .await
    .expect("start portal");
    let _ = wait_for_event(
        &mut events,
        "WebPortalStarted",
        |e| matches!(e, CoreEvent::WebPortalStarted { port: p, .. } if *p == port),
    )
    .await;

    core.command(CoreCommand::WebPortal {
        action: WebPortalAction::EnableCompatHttp {
            confirmation: COMPAT_ACK.to_owned(),
        },
    })
    .await
    .expect("enable compat http");
    let compat_port = match wait_for_event(&mut events, "WebPortalCompatChanged enabled", |e| {
        matches!(e, CoreEvent::WebPortalCompatChanged { enabled: true, .. })
    })
    .await
    {
        CoreEvent::WebPortalCompatChanged { port: Some(p), .. } => p,
        other => panic!("expected compat port, got {other:?}"),
    };
    let portal_handle = core.portal_handle().await.expect("portal handle live");
    let compat_pin = portal_handle.compat_pin().await.expect("compat pin");

    // Authenticate over plain loopback HTTP compat mode.
    let pin_body = json!({ "pin": compat_pin }).to_string();
    let mut pin_stream = TcpStream::connect(("127.0.0.1", compat_port))
        .await
        .expect("connect compat pin");
    let host = format!("127.0.0.1:{compat_port}");
    pin_stream
        .write_all(
            format!(
                "POST /pin HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nSec-Fetch-Site: same-origin\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{pin_body}",
                pin_body.len()
            )
            .as_bytes(),
        )
        .await
        .expect("write pin request");
    let (status, reply_body) = read_http_reply(&mut pin_stream).await;
    assert_eq!(status, 200, "pin reply: {reply_body}");
    let reply_json: Value = serde_json::from_str(&reply_body).expect("pin json");
    let token = reply_json["token"].as_str().expect("token").to_owned();

    // Start a stalled upload so a real `.part.*` file exists in receive_dir.
    let mut upload_stream = TcpStream::connect(("127.0.0.1", compat_port))
        .await
        .expect("connect compat upload");
    upload_stream
        .write_all(
            format!(
                "POST /upload HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nSec-Fetch-Site: same-origin\r\nConnection: close\r\nAuthorization: Bearer {token}\r\nContent-Type: application/octet-stream\r\nX-GridYard-File-Name: stalled.bin\r\nContent-Length: 65536\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .expect("write upload headers");
    upload_stream
        .write_all(&vec![0x5au8; 4096])
        .await
        .expect("write partial upload body");
    upload_stream.flush().await.expect("flush partial body");

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if list_part_files(&recv_dir)
                .iter()
                .any(|p| fs::metadata(p).is_ok_and(|m| m.len() > 0))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("timed out waiting for .part file");

    // Stop portal and assert `.part.*` cleanup completes within <= 500ms.
    let stop_started = Instant::now();
    core.command(CoreCommand::WebPortal {
        action: WebPortalAction::Stop,
    })
    .await
    .expect("stop portal");
    let _ = wait_for_event(&mut events, "WebPortalStopped", |e| {
        matches!(e, CoreEvent::WebPortalStopped)
    })
    .await;
    tokio::time::timeout(Duration::from_millis(500), async {
        loop {
            if list_part_files(&recv_dir).is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect(".part files were not cleaned within 500ms after Stop");
    assert!(stop_started.elapsed() <= Duration::from_millis(500));
    assert!(core.portal_handle().await.is_none());
    drop(upload_stream);

    core.command(CoreCommand::Shutdown).await.expect("shutdown");
    task.await.expect("join").expect("ok");
}

/// B9：会话级中继宿主授权启停 + `GYR1-` 整串邀请编解码 + `DEC-016` 中继禁聊。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn b9_relay_host_gyr1_invite_and_dec016_chat_forbidden() {
    let host_dir = TempDir::new("j4-host");
    let sender_dir = TempDir::new("j4-sender");
    let recv_dir = TempDir::new("j4-recv");
    let host_app = host_dir.path().join("app");
    let host_recv = host_dir.path().join("recv");
    let sender_app = sender_dir.path().join("app");
    let sender_recv = sender_dir.path().join("recv");
    let receiver_app = recv_dir.path().join("app");
    let receiver_recv = recv_dir.path().join("recv");
    for d in [
        &host_app,
        &host_recv,
        &sender_app,
        &sender_recv,
        &receiver_app,
        &receiver_recv,
    ] {
        fs::create_dir_all(d).expect("mkdir");
    }

    let mut sender = start_relay_endpoint(sender_app, sender_recv, "J4-Sender").await;
    let mut receiver = start_relay_endpoint(receiver_app, receiver_recv, "J4-Receiver").await;
    seed_trusted_peer(&host_app, sender.peer_id, sender.pubkey).await;
    seed_trusted_peer(&host_app, receiver.peer_id, receiver.pubkey).await;

    let (mut host_rt, _host_core, mut host_events) = CoreRuntime::start_desktop(
        core_config(host_app, host_recv, "J4-Host", None),
        DesktopStartOptions::default(),
    )
    .await
    .expect("start host");

    assert_eq!(
        connect_core_direct(&mut host_rt, &sender).await.trust,
        TrustGate::TrustedMatch
    );
    assert_eq!(
        connect_core_direct(&mut host_rt, &receiver).await.trust,
        TrustGate::TrustedMatch
    );

    // Explicit session-level relay host start.
    host_rt
        .handle_command(CoreCommand::StartRelayHost)
        .await
        .expect("start relay host");
    let ev = host_rt
        .next_net_event()
        .await
        .expect("relay started net event");
    let _ = host_rt
        .handle_net_event(ev)
        .await
        .expect("handle relay start");
    let _ = wait_for_event(&mut host_events, "RelayHostChanged listening=true", |e| {
        matches!(
            e,
            CoreEvent::RelayHostChanged {
                listening: true,
                ..
            }
        )
    })
    .await;

    // Issue two role-bound GYR1- invitations via CoreCommand.
    host_rt
        .handle_command(CoreCommand::IssueRelayInvites {
            sender: sender.dto_target(),
            receiver: receiver.dto_target(),
        })
        .await
        .expect("issue relay invites");
    let sender_code = match wait_for_event(&mut host_events, "sender invite", |e| {
        matches!(
            e,
            CoreEvent::RelayInviteIssued {
                role: RelayInviteRoleDto::Sender,
                ..
            }
        )
    })
    .await
    {
        CoreEvent::RelayInviteIssued { invite_code, .. } => invite_code,
        _ => unreachable!(),
    };
    let receiver_code = match wait_for_event(&mut host_events, "receiver invite", |e| {
        matches!(
            e,
            CoreEvent::RelayInviteIssued {
                role: RelayInviteRoleDto::Receiver,
                ..
            }
        )
    })
    .await
    {
        CoreEvent::RelayInviteIssued { invite_code, .. } => invite_code,
        _ => unreachable!(),
    };
    let sender_invite = decode_gyr1_invite(&sender_code, RelayRole::Sender);
    let receiver_invite = decode_gyr1_invite(&receiver_code, RelayRole::Receiver);

    // Connect sender & receiver via the issued Tier-2 relay invitations.
    let (s_tx, s_rx) = oneshot::channel();
    let (r_tx, r_rx) = oneshot::channel();
    sender
        .handle
        .command_tx()
        .send(NetCommand::Connect {
            target: PeerTarget {
                peer_id: receiver.peer_id,
                addrs: Vec::new(),
                relay: Some(sender_invite),
            },
            reply: s_tx,
        })
        .await
        .expect("send sender relay connect");
    receiver
        .handle
        .command_tx()
        .send(NetCommand::JoinViaRelay {
            invite: receiver_invite,
            reply: r_tx,
        })
        .await
        .expect("send receiver relay join");
    let (s_info, r_info) = tokio::time::timeout(WAIT, async {
        let s = s_rx.await.expect("s drop").expect("s fail");
        let r = r_rx.await.expect("r drop").expect("r fail");
        (s, r)
    })
    .await
    .expect("relay handshake timeout");
    assert_eq!(s_info.path_tier, LinkTier::Tier2PeerRelay);
    assert_eq!(r_info.path_tier, LinkTier::Tier2PeerRelay);

    // DEC-016: chat over Tier-2 relay MUST be rejected by the endpoint with ChatRelayForbidden.
    let (c_tx, c_rx) = oneshot::channel();
    sender
        .handle
        .command_tx()
        .send(NetCommand::SendChat {
            target: PeerTarget {
                peer_id: receiver.peer_id,
                addrs: Vec::new(),
                relay: None,
            },
            body: "t023-relay-chat-must-fail".to_owned(),
            reply: c_tx,
        })
        .await
        .expect("send forbidden relay chat");
    let chat_err = tokio::time::timeout(WAIT, c_rx)
        .await
        .expect("chat reply timeout")
        .expect("chat reply drop")
        .expect_err("relay chat must be rejected");
    assert_eq!(chat_err.code, ErrorCode::ChatRelayForbidden);

    // Clean stop of relay host.
    host_rt
        .handle_command(CoreCommand::StopRelayHost)
        .await
        .expect("stop relay host");
    let stop_ev = host_rt
        .next_net_event()
        .await
        .expect("relay stopped net event");
    let _ = host_rt
        .handle_net_event(stop_ev)
        .await
        .expect("handle relay stop");
    let _ = wait_for_event(&mut host_events, "RelayHostChanged listening=false", |e| {
        matches!(
            e,
            CoreEvent::RelayHostChanged {
                listening: false,
                ..
            }
        )
    })
    .await;

    host_rt.shutdown().await.expect("shutdown host");
    sender.shutdown().await;
    receiver.shutdown().await;
}
