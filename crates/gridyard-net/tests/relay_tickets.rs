// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "授权回环 relay 公共边界测试"
)]
mod support;
use gridyard_net::{NetCommand, api::PeerTarget};
use gridyard_proto::{
    control::{
        ControlMessage, ErrorFrame, LinkTier, RelayInvite, RelayJoin, RelayReady, RelayRole,
    },
    error_code::ErrorCode,
    frame::{Frame, FrameHeader, PROTO_VER_1_0, RawFrameHeader},
    json_scalar::{Hex64, SessionId},
    msg_type::MsgType,
};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use support::Node;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::oneshot,
};

async fn direct(a: &Node, b: &Node) -> PeerTarget {
    let target = PeerTarget {
        peer_id: b.owner.peer_id(),
        addrs: vec![SocketAddr::from((
            [127, 0, 0, 1],
            b.owner.local_addr().port(),
        ))],
        relay: None,
    };
    let (reply, rx) = oneshot::channel();
    a.handle
        .command_tx()
        .send(NetCommand::Connect {
            target: target.clone(),
            reply,
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), rx)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    target
}
async fn start(host: &Node) -> gridyard_net::api::RelayHostInfo {
    let (reply, rx) = oneshot::channel();
    host.handle
        .command_tx()
        .send(NetCommand::StartRelayHost { reply })
        .await
        .unwrap();
    rx.await.unwrap().unwrap()
}
async fn issue(
    host: &Node,
    a: &PeerTarget,
    b: &PeerTarget,
    n: u8,
) -> Result<(RelayInvite, RelayInvite), gridyard_net::NetError> {
    let (reply, rx) = oneshot::channel();
    host.handle
        .command_tx()
        .send(NetCommand::IssueRelayInvites {
            pairing_id: SessionId::from_bytes([n; 16]),
            sender: a.clone(),
            receiver: b.clone(),
            reply,
        })
        .await
        .unwrap();
    rx.await.unwrap()
}
async fn raw_join(addr: SocketAddr, join: &RelayJoin) -> TcpStream {
    let mut stream = tokio::time::timeout(Duration::from_secs(1), TcpStream::connect(addr))
        .await
        .unwrap()
        .unwrap();
    let data = Frame::encode(
        PROTO_VER_1_0,
        MsgType::RelayJoin,
        0,
        &join.to_payload().unwrap(),
    )
    .unwrap();
    stream.write_all(&data).await.unwrap();
    stream
}
async fn receive(stream: &mut TcpStream) -> (MsgType, Vec<u8>) {
    let mut head = [0u8; 10];
    stream.read_exact(&mut head).await.unwrap();
    let header = FrameHeader::validate(&RawFrameHeader::decode_exact(head), PROTO_VER_1_0).unwrap();
    assert!(header.len <= 4096);
    let mut data = vec![0u8; header.len as usize];
    stream.read_exact(&mut data).await.unwrap();
    (header.msg_type, data)
}
async fn rejected(addr: SocketAddr, join: &RelayJoin) -> ErrorCode {
    let mut stream = raw_join(addr, join).await;
    let (kind, data) = tokio::time::timeout(Duration::from_secs(2), receive(&mut stream))
        .await
        .unwrap();
    assert_eq!(kind, MsgType::Error);
    ErrorFrame::from_payload(&data, &[0; 32])
        .unwrap()
        .error_code
}
async fn sockets(n: u64) {
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if gridyard_net::audit::relay_counters().live_sockets == n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}
fn identity() -> (Arc<rustls::sign::CertifiedKey>, [u8; 32]) {
    let document =
        ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
    let der = rustls::pki_types::PrivateKeyDer::try_from(document.as_ref().to_vec()).unwrap();
    let key = rustls::crypto::ring::sign::any_supported_type(&der).unwrap();
    let spki = key.public_key().unwrap().as_ref().to_vec();
    let pubkey = spki[12..].try_into().unwrap();
    (
        Arc::new(rustls::sign::CertifiedKey::new(
            vec![rustls::pki_types::CertificateDer::from(spki)],
            key,
        )),
        pubkey,
    )
}
fn files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut result = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            result.extend(files(&entry.path()));
        } else {
            result.push(entry.path());
        }
    }
    result.sort();
    result
}

/// 在非临时端口段（避开 Linux 32768+、macOS/Windows 49152+）挑选连续空闲窗口，
/// 避免 macOS 顺序分配临时端口时被同进程节点或并行测试瞬间占满 `preferred + 1..=8`。
fn reserve_occupied_port_with_free_window() -> (std::net::TcpListener, u16) {
    let window = gridyard_net::config::LISTEN_FALLBACK_PORTS;
    for start in (20_000_u16..=30_000_u16).step_by(usize::from(window) + 2) {
        let Ok(occupied) = std::net::TcpListener::bind(("127.0.0.1", start)) else {
            continue;
        };
        let all_free = (1..=window).all(|offset| {
            let port = start + offset;
            std::net::TcpListener::bind(("0.0.0.0", port)).is_ok()
                && std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
                && !matches!(
                    std::net::TcpListener::bind(("::", port)),
                    Err(err) if err.kind() == std::io::ErrorKind::AddrInUse
                )
        });
        if all_free {
            return (occupied, start);
        }
    }
    panic!("no free non-ephemeral port window available for relay_tickets test");
}

#[tokio::test]
async fn tickets_are_atomic_single_use_scoped_bounded_and_memory_only() {
    let (_occupied, preferred) = reserve_occupied_port_with_free_window();
    let mut app = std::path::PathBuf::new();
    let host = Node::configured(1, |c| {
        app = c.app_data_dir.clone();
        c.listen.preferred_port = preferred;
        c.relay_host_enabled = true;
        c.params.relay_max_pairs = 1;
        c.params.relay_pending_idle = Duration::from_millis(100);
        c.params.relay_sweep_period = Duration::from_millis(10);
        c.params.relay_ticket_ttl = Duration::from_secs(3);
        c.params.probe_per_attempt_timeout = Duration::from_secs(1);
    })
    .await;
    let a = Node::start(1).await;
    let b = Node::start(1).await;
    let a_target = direct(&host, &a).await;
    let b_target = direct(&host, &b).await;
    let before_files = files(&app);
    let info = start(&host).await;
    assert!(info.addr.port() > preferred && info.addr.port() <= preferred.saturating_add(8));
    assert_ne!(info.addr.port(), host.owner.local_addr().port());
    let (sender, receiver) = issue(&host, &a_target, &b_target, 1).await.unwrap();
    assert_eq!(
        issue(&host, &a_target, &b_target, 2)
            .await
            .unwrap_err()
            .code,
        ErrorCode::TicketRejected
    );
    let valid = RelayJoin {
        ticket: sender.ticket.clone(),
        claimed_role: RelayRole::Sender,
    };
    let mut wrong = valid.clone();
    wrong.ticket.mac_hex = Hex64::default();
    assert_eq!(rejected(info.addr, &wrong).await, ErrorCode::TicketInvalid);
    wrong = valid.clone();
    wrong.claimed_role = RelayRole::Receiver;
    assert_eq!(
        rejected(info.addr, &wrong).await,
        ErrorCode::TicketRoleMismatch
    );
    wrong = valid.clone();
    wrong.ticket.ticket_id = "invalid".into();
    assert_eq!(
        rejected(info.addr, &wrong).await,
        ErrorCode::TicketMalformed
    );
    for field in 0..3 {
        wrong = valid.clone();
        match field {
            0 => wrong.ticket.session_id = SessionId::from_bytes([9; 16]),
            1 => wrong.ticket.expires_at_ms += 1,
            _ => {
                wrong.ticket.role = RelayRole::Receiver;
                wrong.claimed_role = RelayRole::Receiver;
            }
        }
        assert_eq!(rejected(info.addr, &wrong).await, ErrorCode::TicketInvalid);
    }
    // 超长头立即拒绝；不发送 4097 B 载荷，也不允许宿主等待/分配该非法长度。
    let mut invalid = TcpStream::connect(info.addr).await.unwrap();
    let mut head = FrameHeader::new(PROTO_VER_1_0, MsgType::RelayJoin, 0, 0)
        .unwrap()
        .encode();
    head[6..10].copy_from_slice(&4097u32.to_be_bytes());
    invalid.write_all(&head).await.unwrap();
    let (kind, data) = tokio::time::timeout(Duration::from_secs(1), receive(&mut invalid))
        .await
        .unwrap();
    assert_eq!(kind, MsgType::Error);
    assert_eq!(
        ErrorFrame::from_payload(&data, &[0; 32])
            .unwrap()
            .error_code,
        ErrorCode::TicketMalformed
    );
    drop(invalid);
    sockets(0).await;
    // 连接级配额包括尚未提交票据的 raw sockets；第三条有界关闭，不再生成拒绝任务。
    let held_a = TcpStream::connect(info.addr).await.unwrap();
    let held_b = TcpStream::connect(info.addr).await.unwrap();
    sockets(2).await;
    let mut extra = TcpStream::connect(info.addr).await.unwrap();
    let mut byte = [0u8; 1];
    let closed = tokio::time::timeout(Duration::from_secs(1), extra.read(&mut byte))
        .await
        .unwrap();
    assert!(matches!(closed, Ok(0) | Err(_)));
    drop((held_a, held_b, extra));
    sockets(0).await;
    // 同一 bearer 并发提交：至多一条进入 pending；另一条必定 TicketReplayed。
    let mut one = raw_join(info.addr, &valid).await;
    let mut two = raw_join(info.addr, &valid).await;
    let (kind, data) = tokio::time::timeout(Duration::from_secs(1), async {
        tokio::select! { result=receive(&mut one)=>result, result=receive(&mut two)=>result }
    })
    .await
    .unwrap();
    assert_eq!(kind, MsgType::Error);
    assert_eq!(
        ErrorFrame::from_payload(&data, &[0; 32])
            .unwrap()
            .error_code,
        ErrorCode::TicketReplayed
    );
    drop((one, two));
    sockets(0).await; // pending idle 清扫关闭幸存 socket，释放配对槽
    assert_eq!(
        rejected(
            info.addr,
            &RelayJoin {
                ticket: receiver.ticket.clone(),
                claimed_role: RelayRole::Receiver
            }
        )
        .await,
        ErrorCode::TicketReplayed
    );
    let (sender2, receiver2) = issue(&host, &a_target, &b_target, 3).await.unwrap();
    let mut raw_a = raw_join(
        info.addr,
        &RelayJoin {
            ticket: sender2.ticket.clone(),
            claimed_role: RelayRole::Sender,
        },
    )
    .await;
    let mut raw_b = raw_join(
        info.addr,
        &RelayJoin {
            ticket: receiver2.ticket.clone(),
            claimed_role: RelayRole::Receiver,
        },
    )
    .await;
    for (stream, invite) in [(&mut raw_a, &sender2), (&mut raw_b, &receiver2)] {
        let (kind, data) = tokio::time::timeout(Duration::from_secs(1), receive(stream))
            .await
            .unwrap();
        assert_eq!(kind, MsgType::RelayReady);
        let ready = RelayReady::from_payload(&data, &[0; 32]).unwrap();
        assert_eq!(ready.ticket_id, invite.ticket.ticket_id);
        assert_eq!(ready.role, invite.ticket.role);
    }
    let (a_key, a_pub) = identity();
    let (b_key, b_pub) = identity();
    let (mut tls_a, mut tls_b) = tokio::time::timeout(Duration::from_secs(2), async {
        tokio::try_join!(
            gridyard_net::tls::connect(
                raw_a,
                &a_key,
                a_pub,
                Some(&b_pub),
                LinkTier::Tier2PeerRelay,
                None
            ),
            gridyard_net::tls::accept(raw_b, &b_key, b_pub, LinkTier::Tier2PeerRelay, None)
        )
    })
    .await
    .unwrap()
    .unwrap();
    let payload: Vec<u8> = (0..200 * 1024).map(|i| (i % 251) as u8).collect();
    tokio::time::timeout(Duration::from_secs(2), async {
        let client = async {
            tls_a.write_all(&payload).await.unwrap();
            tls_a.flush().await.unwrap();
            let mut echoed = vec![0; payload.len()];
            tls_a.read_exact(&mut echoed).await.unwrap();
            assert_eq!(echoed, payload);
        };
        let server = async {
            let mut bytes = vec![0; payload.len()];
            tls_b.read_exact(&mut bytes).await.unwrap();
            assert_eq!(bytes, payload);
            tls_b.write_all(&bytes).await.unwrap();
            tls_b.flush().await.unwrap();
        };
        tokio::join!(client, server);
    })
    .await
    .unwrap();
    drop((tls_a, tls_b));
    sockets(0).await;
    // 已完成 pair 的槽可重用，旧票据重放墓碑仍然保留。
    let _next = issue(&host, &a_target, &b_target, 4).await.unwrap();
    assert_eq!(rejected(info.addr, &valid).await, ErrorCode::TicketReplayed);
    let counts = gridyard_net::audit::relay_counters();
    assert!(
        counts.rejected_invalid >= 4
            && counts.rejected_role_mismatch >= 1
            && counts.rejected_replayed >= 2
            && counts.rejected_capacity >= 2
    );
    assert!(counts.relayed_bytes >= 400 * 1024);
    assert_eq!(
        files(&app),
        before_files,
        "relay never writes tickets, MAC keys or forwarded traffic"
    );
    let (stop_tx, stop_rx) = oneshot::channel();
    host.handle
        .command_tx()
        .send(NetCommand::StopRelayHost { reply: stop_tx })
        .await
        .unwrap();
    stop_rx.await.unwrap().unwrap();
    sockets(0).await;
    // 重启宿主生成新内存密钥；上一实例未过期票据也无法在新宿主使用。
    let restarted = start(&host).await;
    assert_eq!(
        rejected(restarted.addr, &valid).await,
        ErrorCode::TicketInvalid
    );
    let (ttl_sender, ttl_receiver) = issue(&host, &a_target, &b_target, 5).await.unwrap();
    let mut ttl_a = raw_join(
        restarted.addr,
        &RelayJoin {
            ticket: ttl_sender.ticket,
            claimed_role: RelayRole::Sender,
        },
    )
    .await;
    let mut ttl_b = raw_join(
        restarted.addr,
        &RelayJoin {
            ticket: ttl_receiver.ticket,
            claimed_role: RelayRole::Receiver,
        },
    )
    .await;
    for stream in [&mut ttl_a, &mut ttl_b] {
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(1), receive(stream))
                .await
                .unwrap()
                .0,
            MsgType::RelayReady
        );
    }
    // 票据有效期仅约束“能否加入”：等过票据 TTL 后，用过期票据重开必须 TicketExpired。
    tokio::time::sleep(Duration::from_millis(3_500)).await;
    let (reply, rx) = oneshot::channel();
    a.handle
        .command_tx()
        .send(NetCommand::JoinViaRelay {
            invite: sender,
            reply,
        })
        .await
        .unwrap();
    assert_eq!(
        rx.await.unwrap().unwrap_err().code,
        ErrorCode::TicketExpired
    );
    // 关键回归：票据 TTL 到期**不得**拆掉已建立的中继对——此前宿主整体寿命被绑死为票据 TTL，
    // 到期即对所有 active 对 token.cancel()，把在途中继大流中途掐断。已 RelayReady 的两条腿
    // 必须继续盲转发字节（纯密文透传，不终止 TLS、不解析帧）。
    let probe = b"relay-survives-ticket-ttl";
    ttl_a.write_all(probe).await.unwrap();
    let mut echoed = vec![0u8; probe.len()];
    tokio::time::timeout(Duration::from_secs(2), ttl_b.read_exact(&mut echoed))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(echoed, probe);
    drop((ttl_a, ttl_b));
    sockets(0).await;
    host.shutdown().await;
    a.shutdown().await;
    b.shutdown().await;
}

/// 回归（审查 W2-Net：TTL 修复把宿主改为常驻后）：票据已签发但对端**始终未 join** 的会话，
/// 在其票据 TTL 到期后必须归还配对槽。此前 slots 只在 `Done`/待配对超时时清理，常驻宿主
/// 生命周期内 `slots` 只增不减，累计到 `max_pairs` 后 `IssueRelayInvites` 被永久拒绝。
#[tokio::test]
async fn unjoined_invites_release_pairing_slot_after_ticket_ttl() {
    let host = Node::configured(1, |c| {
        c.relay_host_enabled = true;
        c.params.relay_max_pairs = 1;
        c.params.relay_pending_idle = Duration::from_millis(50);
        c.params.relay_sweep_period = Duration::from_millis(10);
        c.params.relay_ticket_ttl = Duration::from_millis(150);
        c.params.probe_per_attempt_timeout = Duration::from_secs(1);
    })
    .await;
    let a = Node::start(1).await;
    let b = Node::start(1).await;
    let a_target = direct(&host, &a).await;
    let b_target = direct(&host, &b).await;
    start(&host).await;
    // 会话 1 签发票据但对端始终不 join：存活票据正常占用唯一的配对槽。
    issue(&host, &a_target, &b_target, 1).await.unwrap();
    assert_eq!(
        issue(&host, &a_target, &b_target, 2)
            .await
            .unwrap_err()
            .code,
        ErrorCode::TicketRejected,
        "live (unexpired) ticket must keep the single pairing slot occupied"
    );
    // 票据 TTL 到期且从未配对：槽位必须归还，否则常驻宿主永久耗尽配额（旧缺陷）。
    tokio::time::sleep(Duration::from_millis(600)).await;
    // 归还后同一过期会话可重新签发：issued 墓碑随 TTL 清空，槽位也已释放。
    let _ = issue(&host, &a_target, &b_target, 1)
        .await
        .expect("stale unjoined slot must be reclaimed after ticket TTL");
    let (stop_tx, stop_rx) = oneshot::channel();
    host.handle
        .command_tx()
        .send(NetCommand::StopRelayHost { reply: stop_tx })
        .await
        .unwrap();
    stop_rx.await.unwrap().unwrap();
    host.shutdown().await;
    a.shutdown().await;
    b.shutdown().await;
}
