// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `gridyard-server` 端到端集成测试（无 `#[ignore]`，全回环隔离）。

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures::{SinkExt, StreamExt};
use gridyard_proto::control::{
    ControlMessage, Coord, ErrorFrame, RelayInvite, RelayJoin, RelayReady, RelayRole,
};
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::frame::{FRAME_HEADER_LEN, Frame, FrameHeader, PROTO_VER_1_0, RawFrameHeader};
use gridyard_proto::json_scalar::{Hex64, SessionId};
use gridyard_proto::msg_type::MsgType;
use gridyard_server::directory::{
    CoordRequest, CoordResponse, DirectoryPop, directory_pop_message, verify_directory_pop,
};
use gridyard_server::ws::WsByteStream;
use gridyard_server::{RelayServer, ServerConfig, ServerError};
use rcgen::{
    CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose, SanType,
};
use ring::signature::KeyPair as RingKeyPair;
use rustls::pki_types::{CertificateDer, ServerName};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tracing::field::{Field, Visit};
use tracing::{Event, Metadata, Subscriber, span};

#[derive(Default, Clone)]
struct LogCapture(Arc<Mutex<Vec<String>>>);

impl LogCapture {
    fn contains(&self, needle: &str) -> bool {
        let guard = self.0.lock().unwrap();
        guard.iter().any(|line| line.contains(needle))
    }
}

struct LineVisitor(String);

impl Visit for LineVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.push_str(&format!(" {}={value:?}", field.name()));
    }
}

impl Subscriber for LogCapture {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _span: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }
    fn record(&self, _span: &span::Id, _values: &span::Record<'_>) {}
    fn record_follows_from(&self, _span: &span::Id, _follows: &span::Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut visitor = LineVisitor(String::new());
        event.record(&mut visitor);
        self.0.lock().unwrap().push(visitor.0);
    }
    fn enter(&self, _span: &span::Id) {}
    fn exit(&self, _span: &span::Id) {}
}

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "gridyard-server-test-{label}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn write_frame<S: AsyncWrite + Unpin, M: ControlMessage>(stream: &mut S, msg: &M) {
    let payload = msg.to_payload().unwrap();
    let frame = Frame::encode(PROTO_VER_1_0, M::MSG_TYPE, 0, &payload).unwrap();
    stream.write_all(&frame).await.unwrap();
    stream.flush().await.unwrap();
}

async fn read_raw_frame<S: AsyncRead + Unpin>(stream: &mut S) -> (FrameHeader, Vec<u8>) {
    let mut hdr = [0u8; FRAME_HEADER_LEN];
    tokio::time::timeout(Duration::from_secs(3), stream.read_exact(&mut hdr))
        .await
        .expect("frame header timeout")
        .expect("frame header read failed");
    let header = FrameHeader::validate(&RawFrameHeader::decode_exact(hdr), PROTO_VER_1_0).unwrap();
    let mut payload = vec![0u8; header.len as usize];
    tokio::time::timeout(Duration::from_secs(3), stream.read_exact(&mut payload))
        .await
        .expect("frame payload timeout")
        .expect("frame payload read failed");
    (header, payload)
}

async fn expect_ready<S: AsyncRead + Unpin>(stream: &mut S, invite: &RelayInvite) {
    let (header, payload) = read_raw_frame(stream).await;
    assert_eq!(header.msg_type, MsgType::RelayReady, "payload={payload:?}");
    let ready = RelayReady::from_payload(&payload, &[0; 32]).unwrap();
    assert_eq!(ready.ticket_id, invite.ticket.ticket_id);
    assert_eq!(ready.role, invite.ticket.role);
}

async fn expect_error<S: AsyncRead + Unpin>(stream: &mut S) -> ErrorCode {
    let (header, payload) = read_raw_frame(stream).await;
    assert_eq!(header.msg_type, MsgType::Error);
    let err = ErrorFrame::from_payload(&payload, &[0; 32]).unwrap();
    assert!(err.session_id.is_none());
    assert!(err.transfer_generation.is_none());
    err.error_code
}

async fn send_coord_tcp(addr: SocketAddr, coord: &Coord) -> Result<Coord, ErrorCode> {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    write_frame(&mut stream, coord).await;
    let (header, payload) = read_raw_frame(&mut stream).await;
    match header.msg_type {
        MsgType::Coord => Ok(Coord::from_payload(&payload, &[0; 32]).unwrap()),
        MsgType::Error => Err(ErrorFrame::from_payload(&payload, &[0; 32])
            .unwrap()
            .error_code),
        other => panic!("unexpected coord reply msg_type: {other:?}"),
    }
}

fn coord_from_json(value: serde_json::Value) -> Coord {
    let mut map = match value {
        serde_json::Value::Object(m) => m,
        _ => panic!("expected json object"),
    };
    let op = match map.remove("op") {
        Some(serde_json::Value::String(s)) => s,
        _ => panic!("missing op"),
    };
    Coord { op, payload: map }
}

fn flip_first_hex_nibble(hex: &str) -> String {
    let mut bytes = hex.as_bytes().to_vec();
    bytes[0] = match bytes[0] {
        b'0' => b'1',
        _ => b'0',
    };
    String::from_utf8(bytes).unwrap()
}

fn sid(seed: u8) -> SessionId {
    SessionId::from_bytes([seed; 16])
}

fn peer(seed: u8) -> Hex64 {
    Hex64::from_bytes([seed; 32])
}

fn encode_pem(label: &str, der: &[u8]) -> String {
    let b64 = BASE64.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in b64.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dual_role_loopback_relay_integrity_and_zero_disk_zero_log_leak() {
    let capture = LogCapture::default();
    let _guard = tracing::subscriber::set_default(capture.clone());
    let temp_dir = TempDirGuard::new("zero-disk");

    let server = RelayServer::start(ServerConfig::default()).await.unwrap();
    let addr = server.local_addr();
    let canary_a = "CANARY_ALPHA_SECRET_PAYLOAD_9f8e7d6c5b4a";
    let canary_b = "CANARY_BETA_ACK_PAYLOAD_1a2b3c4d5e6f";

    // Run both join orders: sender-first and receiver-first.
    for (idx, receiver_first) in [false, true].into_iter().enumerate() {
        let session = sid(u8::try_from(idx + 1).unwrap());
        let (sender_inv, receiver_inv) = server.issue_pair_for_session(session).await.unwrap();

        let mut s_stream = TcpStream::connect(addr).await.unwrap();
        let mut r_stream = TcpStream::connect(addr).await.unwrap();

        if receiver_first {
            write_frame(
                &mut r_stream,
                &RelayJoin {
                    ticket: receiver_inv.ticket.clone(),
                    claimed_role: RelayRole::Receiver,
                },
            )
            .await;
            tokio::time::sleep(Duration::from_millis(20)).await;
            write_frame(
                &mut s_stream,
                &RelayJoin {
                    ticket: sender_inv.ticket.clone(),
                    claimed_role: RelayRole::Sender,
                },
            )
            .await;
        } else {
            write_frame(
                &mut s_stream,
                &RelayJoin {
                    ticket: sender_inv.ticket.clone(),
                    claimed_role: RelayRole::Sender,
                },
            )
            .await;
            tokio::time::sleep(Duration::from_millis(20)).await;
            write_frame(
                &mut r_stream,
                &RelayJoin {
                    ticket: receiver_inv.ticket.clone(),
                    claimed_role: RelayRole::Receiver,
                },
            )
            .await;
        }

        let ((), ()) = tokio::join!(
            expect_ready(&mut s_stream, &sender_inv),
            expect_ready(&mut r_stream, &receiver_inv)
        );

        let mut tx_bytes = vec![0xA5u8; 128 * 1024];
        tx_bytes.extend_from_slice(canary_a.as_bytes());
        let expected_tx = tx_bytes.clone();
        let expected_rx = canary_b.as_bytes().to_vec();

        let sender_task = tokio::spawn(async move {
            s_stream.write_all(&tx_bytes).await.unwrap();
            s_stream.shutdown().await.unwrap();
            let mut reply = Vec::new();
            s_stream.read_to_end(&mut reply).await.unwrap();
            reply
        });
        let receiver_task = tokio::spawn(async move {
            let mut got = Vec::new();
            r_stream.read_to_end(&mut got).await.unwrap();
            r_stream.write_all(canary_b.as_bytes()).await.unwrap();
            r_stream.shutdown().await.unwrap();
            got
        });

        let (got_rx, got_tx) = tokio::join!(sender_task, receiver_task);
        assert_eq!(got_tx.unwrap(), expected_tx);
        assert_eq!(got_rx.unwrap(), expected_rx);
    }

    let stats = server.stats();
    assert_eq!(stats.pairs_matched, 2);
    assert!(stats.bytes_relayed >= 2 * 128 * 1024);
    assert!(std::fs::read_dir(&temp_dir.0).unwrap().next().is_none());
    assert!(!capture.contains(canary_a));
    assert!(!capture.contains(canary_b));

    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ticket_rejections_cover_all_error_codes() {
    let cfg = ServerConfig {
        max_pairs: 1,
        ticket_ttl_ms: 400,
        pending_idle_ms: 100,
        sweep_period_ms: 30,
        ..ServerConfig::default()
    };
    let server = RelayServer::start(cfg).await.unwrap();
    let addr = server.local_addr();

    let (sender_inv, receiver_inv) = server.issue_pair_for_session(sid(10)).await.unwrap();

    // 1. Pair quota exhausted -> TicketRejected.
    let quota_err = server.issue_pair_for_session(sid(11)).await.unwrap_err();
    assert_eq!(quota_err.error_code(), ErrorCode::TicketRejected);

    // 2. Malformed: wrong preface msg type.
    {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let raw = Frame::encode(PROTO_VER_1_0, MsgType::Hello, 0, b"{}").unwrap();
        s.write_all(&raw).await.unwrap();
        assert_eq!(expect_error(&mut s).await, ErrorCode::TicketMalformed);
    }

    // 3. Malformed: oversized preface header len (> 4096).
    {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let bad_hdr = RawFrameHeader {
            ver: PROTO_VER_1_0,
            msg_type: MsgType::RelayJoin.to_u16(),
            flags: 0,
            len: 5_000,
        }
        .encode();
        s.write_all(&bad_hdr).await.unwrap();
        assert_eq!(expect_error(&mut s).await, ErrorCode::PayloadTooLarge);
    }

    // 4. Malformed: bad ticket_id hex.
    {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let mut bad = sender_inv.ticket.clone();
        bad.ticket_id = "not-valid-hex".into();
        write_frame(
            &mut s,
            &RelayJoin {
                ticket: bad,
                claimed_role: RelayRole::Sender,
            },
        )
        .await;
        assert_eq!(expect_error(&mut s).await, ErrorCode::TicketMalformed);
    }

    // 5. Invalid MAC: 1-bit flipped mac_hex.
    {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let mut bad = sender_inv.ticket.clone();
        let flipped = flip_first_hex_nibble(&bad.mac_hex.to_hex_string());
        bad.mac_hex = Hex64::from_hex(&flipped).unwrap();
        write_frame(
            &mut s,
            &RelayJoin {
                ticket: bad,
                claimed_role: RelayRole::Sender,
            },
        )
        .await;
        assert_eq!(expect_error(&mut s).await, ErrorCode::TicketInvalid);
    }

    // 6. Wrong role: claimed_role != ticket.role.
    {
        let mut s = TcpStream::connect(addr).await.unwrap();
        write_frame(
            &mut s,
            &RelayJoin {
                ticket: sender_inv.ticket.clone(),
                claimed_role: RelayRole::Receiver,
            },
        )
        .await;
        assert_eq!(expect_error(&mut s).await, ErrorCode::TicketRoleMismatch);
    }

    // 7. First leg joins cleanly, second leg replays same sender ticket -> TicketReplayed.
    let mut pending_sender = TcpStream::connect(addr).await.unwrap();
    write_frame(
        &mut pending_sender,
        &RelayJoin {
            ticket: sender_inv.ticket.clone(),
            claimed_role: RelayRole::Sender,
        },
    )
    .await;
    tokio::time::sleep(Duration::from_millis(30)).await;
    {
        let mut replay = TcpStream::connect(addr).await.unwrap();
        write_frame(
            &mut replay,
            &RelayJoin {
                ticket: sender_inv.ticket.clone(),
                claimed_role: RelayRole::Sender,
            },
        )
        .await;
        assert_eq!(expect_error(&mut replay).await, ErrorCode::TicketReplayed);
    }

    // 8. Pending timeout tombstones the orphaned sibling receiver ticket until TTL.
    tokio::time::sleep(Duration::from_millis(160)).await;
    {
        let mut sibling = TcpStream::connect(addr).await.unwrap();
        write_frame(
            &mut sibling,
            &RelayJoin {
                ticket: receiver_inv.ticket.clone(),
                claimed_role: RelayRole::Receiver,
            },
        )
        .await;
        assert_eq!(expect_error(&mut sibling).await, ErrorCode::TicketReplayed);
    }

    // 9. Wait past ticket TTL -> TicketExpired (slot was already freed by tombstone).
    tokio::time::sleep(Duration::from_millis(280)).await;
    {
        let mut expired = TcpStream::connect(addr).await.unwrap();
        write_frame(
            &mut expired,
            &RelayJoin {
                ticket: receiver_inv.ticket,
                claimed_role: RelayRole::Receiver,
            },
        )
        .await;
        assert_eq!(expect_error(&mut expired).await, ErrorCode::TicketExpired);
    }

    let stats = server.stats();
    assert!(stats.rejected_malformed >= 2);
    assert!(stats.rejected_invalid >= 1);
    assert!(stats.rejected_role_mismatch >= 1);
    assert!(stats.rejected_replayed >= 2);
    assert!(stats.rejected_expired >= 1);
    assert!(stats.rejected_capacity >= 1);

    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ciphertext_one_bit_tamper_propagates_untouched() {
    let server = RelayServer::start(ServerConfig::default()).await.unwrap();
    let addr = server.local_addr();
    let (sender_inv, receiver_inv) = server.issue_pair_for_session(sid(20)).await.unwrap();

    let mut s = TcpStream::connect(addr).await.unwrap();
    let mut r = TcpStream::connect(addr).await.unwrap();
    write_frame(
        &mut s,
        &RelayJoin {
            ticket: sender_inv.ticket.clone(),
            claimed_role: RelayRole::Sender,
        },
    )
    .await;
    write_frame(
        &mut r,
        &RelayJoin {
            ticket: receiver_inv.ticket.clone(),
            claimed_role: RelayRole::Receiver,
        },
    )
    .await;
    let ((), ()) = tokio::join!(
        expect_ready(&mut s, &sender_inv),
        expect_ready(&mut r, &receiver_inv)
    );

    // TLS-like opaque record bytes with a single bit flipped on the wire.
    let original = vec![
        0x17u8, 0x03, 0x03, 0x00, 0x20, 0xAA, 0x55, 0x0F, 0xF0, 0x11, 0x22, 0x33,
    ];
    let mut tampered = original.clone();
    tampered[6] ^= 0x01;

    s.write_all(&tampered).await.unwrap();
    s.shutdown().await.unwrap();

    let mut received = Vec::new();
    r.read_to_end(&mut received).await.unwrap();
    assert_eq!(received, tampered);
    assert_ne!(received, original);

    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn partition_directory_isolation_auth_and_ttl() {
    let mut tokens = BTreeMap::new();
    tokens.insert("dorm-a".to_owned(), "secret-a".to_owned());
    tokens.insert("lab-b".to_owned(), "secret-b".to_owned());
    let cfg = ServerConfig {
        directory_ttl_ms: 250,
        sweep_period_ms: 40,
        partition_tokens: tokens,
        ..ServerConfig::default()
    };
    let server = RelayServer::start(cfg).await.unwrap();
    let addr = server.local_addr();

    // Missing/wrong token rejected with PermissionDenied.
    let bad = send_coord_tcp(
        addr,
        &coord_from_json(serde_json::json!({
            "op": "register",
            "partition": "dorm-a",
            "auth_token": "wrong",
            "peer_id": peer(1).to_hex_string(),
            "device_name": "pc-a1",
            "addrs": ["127.0.0.1:41001"]
        })),
    )
    .await
    .unwrap_err();
    assert_eq!(bad, ErrorCode::PermissionDenied);

    // Register A1 & A2 in dorm-a, B1 in lab-b.
    for (part, tok, p, name, paddr) in [
        ("dorm-a", "secret-a", peer(1), "pc-a1", "127.0.0.1:41001"),
        ("dorm-a", "secret-a", peer(2), "pc-a2", "127.0.0.1:41002"),
        ("lab-b", "secret-b", peer(3), "pc-b1", "127.0.0.1:42001"),
    ] {
        let resp = send_coord_tcp(
            addr,
            &coord_from_json(serde_json::json!({
                "op": "register",
                "partition": part,
                "auth_token": tok,
                "peer_id": p.to_hex_string(),
                "device_name": name,
                "addrs": [paddr]
            })),
        )
        .await
        .unwrap();
        assert_eq!(resp.op, "register_ok");
    }

    // List in dorm-a MUST only see peer(1) and peer(2), never peer(3).
    let list_a = send_coord_tcp(
        addr,
        &coord_from_json(serde_json::json!({
            "op": "list",
            "partition": "dorm-a",
            "auth_token": "secret-a",
            "peer_id": peer(1).to_hex_string()
        })),
    )
    .await
    .unwrap();
    let parsed_list: CoordResponse = serde_json::from_value({
        let mut m = list_a.payload;
        m.insert("op".into(), serde_json::Value::String(list_a.op));
        serde_json::Value::Object(m)
    })
    .unwrap();
    let CoordResponse::Peers { peers, .. } = parsed_list else {
        panic!("expected peers response");
    };
    assert_eq!(peers.len(), 2);
    assert!(peers.iter().all(|e| e.peer_id != peer(3)));

    // Cross-partition issue_relay must fail without leaking B1.
    let cross_err = send_coord_tcp(
        addr,
        &coord_from_json(serde_json::json!({
            "op": "issue_relay",
            "partition": "dorm-a",
            "auth_token": "secret-a",
            "peer_id": peer(1).to_hex_string(),
            "target_peer_id": peer(3).to_hex_string()
        })),
    )
    .await
    .unwrap_err();
    assert_eq!(cross_err, ErrorCode::NoReachablePath);

    // Same-partition issue_relay returns usable tickets that actually relay bytes.
    let relay_resp = send_coord_tcp(
        addr,
        &coord_from_json(serde_json::json!({
            "op": "issue_relay",
            "partition": "dorm-a",
            "auth_token": "secret-a",
            "peer_id": peer(1).to_hex_string(),
            "target_peer_id": peer(2).to_hex_string()
        })),
    )
    .await
    .unwrap();
    let parsed_relay: CoordResponse = serde_json::from_value({
        let mut m = relay_resp.payload;
        m.insert("op".into(), serde_json::Value::String(relay_resp.op));
        serde_json::Value::Object(m)
    })
    .unwrap();
    let CoordResponse::RelayPair {
        sender, receiver, ..
    } = parsed_relay
    else {
        panic!("expected relay_pair response");
    };
    let mut s = TcpStream::connect(&sender.relay_addr).await.unwrap();
    let mut r = TcpStream::connect(&receiver.relay_addr).await.unwrap();
    write_frame(
        &mut s,
        &RelayJoin {
            ticket: sender.ticket.clone(),
            claimed_role: RelayRole::Sender,
        },
    )
    .await;
    write_frame(
        &mut r,
        &RelayJoin {
            ticket: receiver.ticket.clone(),
            claimed_role: RelayRole::Receiver,
        },
    )
    .await;
    let ((), ()) = tokio::join!(
        expect_ready(&mut s, &sender),
        expect_ready(&mut r, &receiver)
    );
    s.write_all(b"same-partition-ok").await.unwrap();
    s.shutdown().await.unwrap();
    let mut got = Vec::new();
    r.read_to_end(&mut got).await.unwrap();
    assert_eq!(got, b"same-partition-ok");

    // Wait past directory TTL -> peers evicted.
    tokio::time::sleep(Duration::from_millis(320)).await;
    let after = send_coord_tcp(
        addr,
        &coord_from_json(serde_json::json!({
            "op": "list",
            "partition": "dorm-a",
            "auth_token": "secret-a",
            "peer_id": peer(1).to_hex_string()
        })),
    )
    .await
    .unwrap();
    let parsed_after: CoordResponse = serde_json::from_value({
        let mut m = after.payload;
        m.insert("op".into(), serde_json::Value::String(after.op));
        serde_json::Value::Object(m)
    })
    .unwrap();
    let CoordResponse::Peers { peers, .. } = parsed_after else {
        panic!("expected peers response");
    };
    assert!(peers.is_empty());

    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ws_and_wss_relay_end_to_end() {
    // 1. Plain WS relay upgrade test.
    let ws_cfg = ServerConfig {
        wss_bind_addr: Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)),
        ..ServerConfig::default()
    };
    let ws_server = RelayServer::start(ws_cfg).await.unwrap();
    let ws_addr = ws_server.ws_local_addr().unwrap();
    let (sender_inv, receiver_inv) = ws_server.issue_pair_for_session(sid(30)).await.unwrap();

    let url = format!("ws://{ws_addr}/");
    let (s_ws, _) = tokio_tungstenite::client_async(
        url.as_str().into_client_request().unwrap(),
        TcpStream::connect(ws_addr).await.unwrap(),
    )
    .await
    .unwrap();
    let (r_ws, _) = tokio_tungstenite::client_async(
        url.as_str().into_client_request().unwrap(),
        TcpStream::connect(ws_addr).await.unwrap(),
    )
    .await
    .unwrap();
    let mut s_stream = WsByteStream::new(s_ws);
    let mut r_stream = WsByteStream::new(r_ws);

    write_frame(
        &mut s_stream,
        &RelayJoin {
            ticket: sender_inv.ticket.clone(),
            claimed_role: RelayRole::Sender,
        },
    )
    .await;
    write_frame(
        &mut r_stream,
        &RelayJoin {
            ticket: receiver_inv.ticket.clone(),
            claimed_role: RelayRole::Receiver,
        },
    )
    .await;
    let ((), ()) = tokio::join!(
        expect_ready(&mut s_stream, &sender_inv),
        expect_ready(&mut r_stream, &receiver_inv)
    );
    s_stream
        .write_all(b"ws-blind-ciphertext-check")
        .await
        .unwrap();
    s_stream.flush().await.unwrap();
    let mut out = vec![0u8; b"ws-blind-ciphertext-check".len()];
    r_stream.read_exact(&mut out).await.unwrap();
    assert_eq!(&out, b"ws-blind-ciphertext-check");
    assert!(ws_server.stats().ws_connections >= 2);
    ws_server.shutdown().await.unwrap();

    // 2. Outer WSS (TLS 1.3) relay test using self-signed cert written as PEM.
    let temp = TempDirGuard::new("wss-pem");
    let key_pair = KeyPair::generate().unwrap();
    let mut params = CertificateParams::default();
    params.subject_alt_names = vec![SanType::IpAddress(IpAddr::V4(Ipv4Addr::LOCALHOST))];
    params.is_ca = IsCa::NoCa;
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params
        .distinguished_name
        .push(DnType::CommonName, "GridYard Test Relay");
    let cert = params.self_signed(&key_pair).unwrap();
    let cert_der = cert.der().to_vec();
    let key_der = key_pair.serialize_der();

    let cert_path = temp.0.join("cert.pem");
    let key_path = temp.0.join("key.pem");
    std::fs::write(&cert_path, encode_pem("CERTIFICATE", &cert_der)).unwrap();
    std::fs::write(&key_path, encode_pem("PRIVATE KEY", &key_der)).unwrap();

    let wss_cfg = ServerConfig {
        wss_bind_addr: Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)),
        tls_cert_path: Some(cert_path),
        tls_key_path: Some(key_path),
        ..ServerConfig::default()
    };
    let wss_server = RelayServer::start(wss_cfg).await.unwrap();
    let wss_addr = wss_server.ws_local_addr().unwrap();
    let (s_inv, r_inv) = wss_server.issue_pair_for_session(sid(31)).await.unwrap();

    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(cert_der)).unwrap();
    let client_cfg = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS13])
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    let connector = TlsConnector::from(Arc::new(client_cfg));
    let server_name = ServerName::try_from("127.0.0.1").unwrap();

    let s_tls = connector
        .connect(
            server_name.clone(),
            TcpStream::connect(wss_addr).await.unwrap(),
        )
        .await
        .unwrap();
    let r_tls = connector
        .connect(server_name, TcpStream::connect(wss_addr).await.unwrap())
        .await
        .unwrap();
    let wss_url = format!("wss://{wss_addr}/");
    let (mut s_wss, _) =
        tokio_tungstenite::client_async(wss_url.as_str().into_client_request().unwrap(), s_tls)
            .await
            .unwrap();
    let (mut r_wss, _) =
        tokio_tungstenite::client_async(wss_url.as_str().into_client_request().unwrap(), r_tls)
            .await
            .unwrap();

    let join_s = Frame::encode(
        PROTO_VER_1_0,
        MsgType::RelayJoin,
        0,
        &RelayJoin {
            ticket: s_inv.ticket.clone(),
            claimed_role: RelayRole::Sender,
        }
        .to_payload()
        .unwrap(),
    )
    .unwrap();
    let join_r = Frame::encode(
        PROTO_VER_1_0,
        MsgType::RelayJoin,
        0,
        &RelayJoin {
            ticket: r_inv.ticket.clone(),
            claimed_role: RelayRole::Receiver,
        }
        .to_payload()
        .unwrap(),
    )
    .unwrap();
    s_wss.send(Message::Binary(join_s.into())).await.unwrap();
    r_wss.send(Message::Binary(join_r.into())).await.unwrap();

    let Some(Ok(Message::Binary(s_ready_bytes))) = s_wss.next().await else {
        panic!("expected binary RelayReady for sender");
    };
    let Some(Ok(Message::Binary(r_ready_bytes))) = r_wss.next().await else {
        panic!("expected binary RelayReady for receiver");
    };
    let s_hdr = FrameHeader::validate(
        &RawFrameHeader::decode(&s_ready_bytes).unwrap(),
        PROTO_VER_1_0,
    )
    .unwrap();
    assert_eq!(s_hdr.msg_type, MsgType::RelayReady);
    let r_hdr = FrameHeader::validate(
        &RawFrameHeader::decode(&r_ready_bytes).unwrap(),
        PROTO_VER_1_0,
    )
    .unwrap();
    assert_eq!(r_hdr.msg_type, MsgType::RelayReady);

    s_wss
        .send(Message::Binary(b"wss-inner-e2e-opaque".to_vec().into()))
        .await
        .unwrap();
    let Some(Ok(Message::Binary(got))) = r_wss.next().await else {
        panic!("expected binary relayed payload");
    };
    assert_eq!(got.as_ref(), b"wss-inner-e2e-opaque");

    wss_server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn graceful_shutdown_drains_pending_and_active_within_budget() {
    let cfg = ServerConfig {
        drain_timeout_ms: 1_500,
        pending_idle_ms: 30_000,
        ..ServerConfig::default()
    };
    let server = RelayServer::start(cfg).await.unwrap();
    let addr = server.local_addr();

    // Pending idle leg.
    let (p_sender, _) = server.issue_pair_for_session(sid(40)).await.unwrap();
    let mut pending = TcpStream::connect(addr).await.unwrap();
    write_frame(
        &mut pending,
        &RelayJoin {
            ticket: p_sender.ticket,
            claimed_role: RelayRole::Sender,
        },
    )
    .await;

    // Active idle pair.
    let (a_sender, a_receiver) = server.issue_pair_for_session(sid(41)).await.unwrap();
    let mut active_s = TcpStream::connect(addr).await.unwrap();
    let mut active_r = TcpStream::connect(addr).await.unwrap();
    write_frame(
        &mut active_s,
        &RelayJoin {
            ticket: a_sender.ticket.clone(),
            claimed_role: RelayRole::Sender,
        },
    )
    .await;
    write_frame(
        &mut active_r,
        &RelayJoin {
            ticket: a_receiver.ticket.clone(),
            claimed_role: RelayRole::Receiver,
        },
    )
    .await;
    let ((), ()) = tokio::join!(
        expect_ready(&mut active_s, &a_sender),
        expect_ready(&mut active_r, &a_receiver)
    );

    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(server.stats().pending_pairs, 1);
    assert_eq!(server.stats().active_pairs, 1);

    let start = Instant::now();
    server.shutdown().await.unwrap();
    assert!(start.elapsed() < Duration::from_millis(1_000));

    // Confirm server closed active/pending legs cleanly.
    let mut buf = [0u8; 8];
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), pending.read(&mut buf))
            .await
            .unwrap()
            .unwrap(),
        0
    );
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), active_s.read(&mut buf))
            .await
            .unwrap()
            .unwrap(),
        0
    );
}

#[test]
fn config_validation_and_cli_parsing() {
    assert!(
        ServerConfig {
            max_pairs: 0,
            ..ServerConfig::default()
        }
        .validate()
        .is_err()
    );

    assert!(
        ServerConfig {
            tls_cert_path: Some(PathBuf::from("cert.der")),
            tls_key_path: None,
            ..ServerConfig::default()
        }
        .validate()
        .is_err()
    );

    assert!(
        ServerConfig {
            tls_cert_path: Some(PathBuf::from("cert.der")),
            tls_key_path: Some(PathBuf::from("key.der")),
            wss_bind_addr: None,
            ..ServerConfig::default()
        }
        .validate()
        .is_err()
    );

    let mut bad_tokens = BTreeMap::new();
    bad_tokens.insert("bad partition!".to_owned(), "tok".to_owned());
    assert!(
        ServerConfig {
            partition_tokens: bad_tokens,
            ..ServerConfig::default()
        }
        .validate()
        .is_err()
    );

    let temp = TempDirGuard::new("cli-cfg");
    let cfg_path = temp.0.join("server.json");
    std::fs::write(
        &cfg_path,
        r#"{"bind_addr":"127.0.0.1:0","max_pairs":12,"ticket_ttl_ms":15000}"#,
    )
    .unwrap();
    let parsed = ServerConfig::parse_cli_args([
        "--config",
        cfg_path.to_str().unwrap(),
        "--max-pairs",
        "24",
        "--bytes-per-sec",
        "1048576",
    ])
    .unwrap()
    .unwrap();
    assert_eq!(parsed.max_pairs, 24);
    assert_eq!(parsed.ticket_ttl_ms, 15_000);
    assert_eq!(parsed.forward_bytes_per_sec, 1_048_576);

    assert!(ServerConfig::parse_cli_args(["--help"]).unwrap().is_none());
    let _ = ServerError::Closed;
    let _ = CoordRequest::List {
        partition: "p".into(),
        auth_token: None,
        peer_id: peer(1),
        pop: None,
    };
}

fn make_directory_pop(
    key: &ring::signature::Ed25519KeyPair,
    operation: &str,
    partition: &str,
    peer_id: Hex64,
    details: &[u8],
    timestamp_ms: u64,
) -> DirectoryPop {
    let message = directory_pop_message(operation, partition, peer_id, details, timestamp_ms);
    let signature = key.sign(&message);
    let public_key: [u8; 32] = RingKeyPair::public_key(key).as_ref().try_into().unwrap();
    DirectoryPop {
        public_key: Hex64::from_bytes(public_key),
        signature: signature
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
        timestamp_ms,
    }
}

#[test]
fn directory_pop_accepts_valid_signature_and_rejects_forged_and_stale() {
    let document =
        ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
    let key = ring::signature::Ed25519KeyPair::from_pkcs8(document.as_ref()).unwrap();
    let public_key: [u8; 32] = RingKeyPair::public_key(&key).as_ref().try_into().unwrap();
    let peer_id = gridyard_proto::control::hello::peer_id_from_pubkey(&public_key);
    let timestamp_ms = 10_000;
    let message = directory_pop_message("list", "p", peer_id, &[], timestamp_ms);
    let pop = make_directory_pop(&key, "list", "p", peer_id, &[], timestamp_ms);
    assert!(verify_directory_pop(peer_id, &pop, &message, timestamp_ms, 100).is_ok());

    let mut forged = pop.clone();
    forged.signature = "a5".repeat(64);
    assert!(verify_directory_pop(peer_id, &forged, &message, timestamp_ms, 100).is_err());
    assert!(verify_directory_pop(peer_id, &pop, &message, timestamp_ms + 101, 100).is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn directory_pop_config_rejects_missing_forged_and_stale_coord_requests()
-> Result<(), Box<dyn std::error::Error>> {
    let document =
        ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
    let key = ring::signature::Ed25519KeyPair::from_pkcs8(document.as_ref()).unwrap();
    let public_key: [u8; 32] = RingKeyPair::public_key(&key).as_ref().try_into().unwrap();
    let peer_id = gridyard_proto::control::hello::peer_id_from_pubkey(&public_key);
    let partition = "pop-partition";
    let device_name = "pop-node";
    let addrs = vec!["127.0.0.1:41001"];
    let context = serde_json::to_vec(&(device_name, &addrs)).unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let config = ServerConfig {
        require_directory_pop: true,
        directory_pop_max_skew_ms: 500,
        ..ServerConfig::default()
    };
    assert!(config.validate().is_ok());
    let server = RelayServer::start(config).await.unwrap();
    let addr = server.local_addr();

    let base_register = serde_json::json!({
        "op": "register",
        "partition": partition,
        "peer_id": peer_id.to_hex_string(),
        "device_name": device_name,
        "addrs": addrs,
    });
    let missing = send_coord_tcp(addr, &coord_from_json(base_register.clone()))
        .await
        .unwrap_err();
    assert_eq!(missing, ErrorCode::PermissionDenied);

    let valid_pop = make_directory_pop(&key, "register", partition, peer_id, &context, now);
    let mut forged_value = serde_json::to_value(&valid_pop).unwrap();
    forged_value["signature"] = serde_json::Value::String("a5".repeat(64));
    let mut forged_register = base_register.clone();
    forged_register["pop"] = forged_value;
    let forged = send_coord_tcp(addr, &coord_from_json(forged_register))
        .await
        .unwrap_err();
    assert_eq!(forged, ErrorCode::PermissionDenied);

    let stale_pop = make_directory_pop(
        &key,
        "register",
        partition,
        peer_id,
        &context,
        now.saturating_sub(501),
    );
    let mut stale_register = base_register.clone();
    stale_register["pop"] = serde_json::to_value(stale_pop).unwrap();
    let stale = send_coord_tcp(addr, &coord_from_json(stale_register))
        .await
        .unwrap_err();
    assert_eq!(stale, ErrorCode::PermissionDenied);

    let mut valid_register = base_register;
    valid_register["pop"] = serde_json::to_value(&valid_pop).unwrap();
    let registered = send_coord_tcp(addr, &coord_from_json(valid_register.clone()))
        .await
        .unwrap();
    assert_eq!(registered.op, "register_ok");

    // 同一 register PoP 跨请求重放必须被拒绝。
    let replayed_register = send_coord_tcp(addr, &coord_from_json(valid_register))
        .await
        .unwrap_err();
    assert_eq!(replayed_register, ErrorCode::PermissionDenied);

    let missing_list = send_coord_tcp(
        addr,
        &coord_from_json(serde_json::json!({
            "op": "list",
            "partition": partition,
            "peer_id": peer_id.to_hex_string()
        })),
    )
    .await
    .unwrap_err();
    assert_eq!(missing_list, ErrorCode::PermissionDenied);

    let list_pop = make_directory_pop(&key, "list", partition, peer_id, &[], now);
    let list_req = serde_json::json!({
        "op": "list",
        "partition": partition,
        "peer_id": peer_id.to_hex_string(),
        "pop": serde_json::to_value(&list_pop).unwrap()
    });
    let listed = send_coord_tcp(addr, &coord_from_json(list_req.clone()))
        .await
        .unwrap();
    let mut listed_payload = listed.payload;
    listed_payload.insert("op".into(), serde_json::Value::String(listed.op));
    let CoordResponse::Peers { peers, .. } =
        serde_json::from_value(serde_json::Value::Object(listed_payload)).unwrap()
    else {
        panic!("expected peers response");
    };
    assert_eq!(peers.len(), 1);
    assert_eq!(peers[0].peer_id, peer_id);

    // 同一 list PoP 重放及跨操作挪用到 unregister 均须被拒绝。
    let replayed_list = send_coord_tcp(addr, &coord_from_json(list_req))
        .await
        .unwrap_err();
    assert_eq!(replayed_list, ErrorCode::PermissionDenied);
    let cross_op = send_coord_tcp(
        addr,
        &coord_from_json(serde_json::json!({
            "op": "unregister",
            "partition": partition,
            "peer_id": peer_id.to_hex_string(),
            "pop": serde_json::to_value(&list_pop).unwrap()
        })),
    )
    .await
    .unwrap_err();
    assert_eq!(cross_op, ErrorCode::PermissionDenied);

    // 第二个节点注册并验证 issue_relay 与 unregister 的 PoP + 防重放。
    let doc2 =
        ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
    let key2 = ring::signature::Ed25519KeyPair::from_pkcs8(doc2.as_ref()).unwrap();
    let pk2: [u8; 32] = RingKeyPair::public_key(&key2).as_ref().try_into().unwrap();
    let peer2 = gridyard_proto::control::hello::peer_id_from_pubkey(&pk2);
    let addrs2 = vec!["127.0.0.1:41002"];
    let ctx2 = serde_json::to_vec(&("pop-node-2", &addrs2)).unwrap();
    let reg2_pop = make_directory_pop(&key2, "register", partition, peer2, &ctx2, now);
    let reg2 = send_coord_tcp(
        addr,
        &coord_from_json(serde_json::json!({
            "op": "register",
            "partition": partition,
            "peer_id": peer2.to_hex_string(),
            "device_name": "pop-node-2",
            "addrs": addrs2,
            "pop": serde_json::to_value(reg2_pop).unwrap(),
        })),
    )
    .await
    .unwrap();
    assert_eq!(reg2.op, "register_ok");

    let relay_session = SessionId::from_bytes([0x42; 16]);
    let relay_ctx = serde_json::to_vec(&(peer2, Some(relay_session))).unwrap();
    let relay_pop = make_directory_pop(&key, "issue_relay", partition, peer_id, &relay_ctx, now);
    let relay_req = serde_json::json!({
        "op": "issue_relay",
        "partition": partition,
        "peer_id": peer_id.to_hex_string(),
        "target_peer_id": peer2.to_hex_string(),
        "session_id": relay_session.to_hex_string(),
        "pop": serde_json::to_value(relay_pop).unwrap(),
    });
    let issued = send_coord_tcp(addr, &coord_from_json(relay_req.clone()))
        .await
        .unwrap();
    assert_eq!(issued.op, "relay_pair");
    let replayed_relay = send_coord_tcp(addr, &coord_from_json(relay_req))
        .await
        .unwrap_err();
    assert_eq!(replayed_relay, ErrorCode::PermissionDenied);

    let poll = coord_from_json(serde_json::json!({
        "op":"poll_invites","partition":partition,"peer_id":peer2,
        "pop":make_directory_pop(&key2,"poll_invites",partition,peer2,&[],now)
    }));
    let mut unsigned = poll.clone();
    unsigned.payload.remove("pop");
    assert_eq!(
        send_coord_tcp(addr, &unsigned).await,
        Err(ErrorCode::PermissionDenied)
    );
    let pending = send_coord_tcp(addr, &poll)
        .await
        .map_err(|code| format!("signed poll failed: {code:?}"))?;
    assert_eq!(pending.op, "pending_invites");
    assert_eq!(
        pending.payload["invites"][0]["invite"],
        issued.payload["receiver"]
    );
    assert_eq!(
        pending.payload["invites"][0]["peer_id"],
        peer_id.to_hex_string()
    );
    assert_eq!(
        send_coord_tcp(addr, &poll).await,
        Err(ErrorCode::PermissionDenied)
    );

    let unreg_pop = make_directory_pop(&key, "unregister", partition, peer_id, &[], now);
    let unreg_req = serde_json::json!({
        "op": "unregister",
        "partition": partition,
        "peer_id": peer_id.to_hex_string(),
        "pop": serde_json::to_value(unreg_pop).unwrap(),
    });
    let unreg_ok = send_coord_tcp(addr, &coord_from_json(unreg_req.clone()))
        .await
        .unwrap();
    assert_eq!(unreg_ok.op, "unregister_ok");
    let replayed_unreg = send_coord_tcp(addr, &coord_from_json(unreg_req))
        .await
        .unwrap_err();
    assert_eq!(replayed_unreg, ErrorCode::PermissionDenied);

    server.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn pending_invites_are_bounded_isolated_and_consumed_once()
-> Result<(), Box<dyn std::error::Error>> {
    use serde_json::json;
    let server = RelayServer::start(ServerConfig {
        ticket_ttl_ms: 1000,
        coord_rate_burst: 64,
        partition_tokens: BTreeMap::from([("lab".to_owned(), "local-test".to_owned())]),
        ..ServerConfig::default()
    })
    .await?;
    let addr = server.local_addr();
    let request = |op: &str, partition: &str, id: u8| {
        coord_from_json(json!({
            "op":op,"partition":partition,"peer_id":peer(id),"auth_token":"local-test"
        }))
    };
    let register = |part: &str, id: u8| {
        let mut req = request("register", part, id);
        req.payload.insert("device_name".into(), json!("pc"));
        req.payload.insert("addrs".into(), json!([]));
        req
    };
    for req in [register("lab", 1), register("lab", 2), register("alt", 2)] {
        assert!(send_coord_tcp(addr, &req).await.is_ok());
    }
    let mut issue = request("issue_relay", "lab", 1);
    issue
        .payload
        .insert("target_peer_id".into(), json!(peer(2)));
    let poll = request("poll_invites", "lab", 2);
    let mut invalid = poll.clone();
    invalid.payload.remove("auth_token");
    let mut expected = Vec::new();
    for _ in 0..9 {
        let pair = send_coord_tcp(addr, &issue)
            .await
            .map_err(|code| format!("coord request failed: {code:?}"))?;
        expected.push(json!({"peer_id":peer(1),"invite":pair.payload["receiver"]}));
    }
    assert_eq!(
        send_coord_tcp(addr, &invalid).await,
        Err(ErrorCode::PermissionDenied)
    );
    let invites = |reply: Coord| reply.payload["invites"].clone();
    assert_eq!(
        invites(
            send_coord_tcp(addr, &request("poll_invites", "alt", 2))
                .await
                .map_err(|code| format!("alternate poll failed: {code:?}"))?
        ),
        json!([])
    );
    assert_eq!(
        invites(
            send_coord_tcp(addr, &poll)
                .await
                .map_err(|code| format!("coord request failed: {code:?}"))?
        ),
        json!(expected[1..])
    );
    assert_eq!(
        invites(
            send_coord_tcp(addr, &poll)
                .await
                .map_err(|code| format!("coord request failed: {code:?}"))?
        ),
        json!([])
    );
    for req in [
        issue.clone(),
        request("unregister", "lab", 2),
        register("lab", 2),
    ] {
        assert!(send_coord_tcp(addr, &req).await.is_ok());
    }
    assert_eq!(
        invites(
            send_coord_tcp(addr, &poll)
                .await
                .map_err(|code| format!("coord request failed: {code:?}"))?
        ),
        json!([])
    );
    assert!(send_coord_tcp(addr, &issue).await.is_ok());
    tokio::time::sleep(Duration::from_millis(1050)).await;
    assert_eq!(
        invites(
            send_coord_tcp(addr, &poll)
                .await
                .map_err(|code| format!("coord request failed: {code:?}"))?
        ),
        json!([])
    );
    server.shutdown().await?;
    Ok(())
}
