// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "建连引擎公共边界与真实回环网络断言"
)]
mod support;

use std::{
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener},
    time::Duration,
};

use gridyard_net::{
    NetCommand, NetError,
    api::{ConnectionInfo, PeerId, PeerTarget},
};
use gridyard_proto::{
    control::{ControlMessage, DiscoPing, DiscoPong, disco::TxId},
    frame::{FRAME_HEADER_LEN, Frame, FrameHeader, PROTO_VER_1_0, RawFrameHeader},
    msg_type::MsgType,
};
use support::Node;
use tokio::{net::UdpSocket, sync::oneshot};

fn closed_addr_v4() -> SocketAddr {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.local_addr().unwrap()
}

fn closed_addr_v6() -> SocketAddr {
    let listener = TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).unwrap();
    listener.local_addr().unwrap()
}

async fn connect(node: &Node, target: PeerTarget) -> Result<ConnectionInfo, NetError> {
    let (reply, response) = oneshot::channel();
    node.handle
        .command_tx()
        .send(NetCommand::Connect { target, reply })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), response)
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn unreachable_ipv6_first_candidate_falls_through_to_reachable_ipv4() {
    let peer = Node::start(1).await;
    let closed_v6 = closed_addr_v6();
    let target = PeerTarget {
        peer_id: peer.owner.peer_id(),
        addrs: vec![
            closed_v6,
            SocketAddr::from((Ipv4Addr::LOCALHOST, peer.owner.local_addr().port())),
        ],
        relay: None,
    };
    let client = Node::start(1).await;

    let started = tokio::time::Instant::now();
    let info = connect(&client, target).await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(info.peer_id, peer.owner.peer_id());
    assert_eq!(
        info.path_tier,
        gridyard_proto::control::LinkTier::Tier0Direct
    );

    client.shutdown().await;
    peer.shutdown().await;
}

#[tokio::test]
async fn all_unreachable_candidates_fail_well_before_the_eight_second_budget() {
    let closed_v6 = closed_addr_v6();
    let closed_v4 = closed_addr_v4();
    let client = Node::start(1).await;
    let target = PeerTarget {
        peer_id: PeerId::from_bytes([0x91; 32]),
        addrs: vec![closed_v6, closed_v4],
        relay: None,
    };

    let started = tokio::time::Instant::now();
    let error = connect(&client, target).await.unwrap_err();
    let elapsed = started.elapsed();
    // Windows 对已关闭端口的 connect 会重传 SYN，约 1 s 才报拒绝（Unix 立即 RST）；
    // 紧上界按平台取值，8 s 预算断言不变。
    let tight_bound_secs = if cfg!(windows) { 4 } else { 2 };
    assert!(
        elapsed < Duration::from_secs(tight_bound_secs),
        "failed after {elapsed:?}"
    );
    assert!(elapsed < Duration::from_secs(8));
    assert!(!error.detail.is_empty());

    client.shutdown().await;
}

#[tokio::test]
async fn incorrect_peer_id_returns_trust_mismatch_before_any_frame_is_tapped() {
    let peer = Node::start(1).await;
    let client = Node::start(1).await;
    let wrong_peer_id = PeerId::from_bytes([0x5a; 32]);
    assert_ne!(wrong_peer_id, peer.owner.peer_id());
    let target = PeerTarget {
        peer_id: wrong_peer_id,
        addrs: vec![SocketAddr::from((
            Ipv4Addr::LOCALHOST,
            peer.owner.local_addr().port(),
        ))],
        relay: None,
    };

    let error = connect(&client, target).await.unwrap_err();
    assert_eq!(
        error.code,
        gridyard_proto::error_code::ErrorCode::TrustMismatch
    );
    assert!(client.tap.is_empty());
    assert!(peer.tap.is_empty());

    client.shutdown().await;
    peer.shutdown().await;
}

#[tokio::test]
async fn zero_discovery_port_tracks_tcp_port_and_caps_a_ping_burst() {
    let node = Node::configured(1, |config| {
        config.disco_bind = Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
    })
    .await;
    let disco_addr = node.owner.disco_local_addr().unwrap();
    assert_eq!(disco_addr.port(), node.owner.local_addr().port());

    let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    for index in 0..40u8 {
        let ping = DiscoPing {
            tx_id: TxId::from_bytes([index; 12]),
            sent_at_mono_ns: u64::from(index),
        };
        let payload = ping.to_payload().unwrap();
        let packet = Frame::encode(PROTO_VER_1_0, MsgType::DiscoPing, 0, &payload).unwrap();
        sender.send_to(&packet, disco_addr).await.unwrap();
    }

    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    let mut buffer = [0u8; 1_034];
    let mut pongs = 0usize;
    loop {
        match tokio::time::timeout_at(deadline, sender.recv_from(&mut buffer)).await {
            Ok(Ok((length, _))) => {
                let raw = RawFrameHeader::decode(&buffer[..length]).unwrap();
                let header = FrameHeader::validate(&raw, PROTO_VER_1_0).unwrap();
                if header.msg_type == MsgType::DiscoPong {
                    let payload = &buffer[FRAME_HEADER_LEN..length];
                    let _pong = DiscoPong::from_payload(payload, &[0u8; 32]).unwrap();
                    pongs += 1;
                }
            }
            Ok(Err(error)) => panic!("UDP receive failed: {error}"),
            Err(_) => break,
        }
    }
    assert!(
        (1..=32).contains(&pongs),
        "received {pongs} DiscoPong frames"
    );
    node.shutdown().await;
}

#[tokio::test]
async fn discovery_bind_conflict_falls_back_to_reported_ephemeral_port() {
    let occupied = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let preferred_tcp_port = occupied.local_addr().unwrap().port();
    let node = Node::configured(1, |config| {
        config.listen.preferred_port = preferred_tcp_port;
        config.disco_bind = Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
    })
    .await;

    assert_eq!(node.owner.local_addr().port(), preferred_tcp_port);
    let discovery = node.owner.disco_local_addr().unwrap();
    assert_eq!(discovery.ip(), Ipv4Addr::LOCALHOST);
    assert_ne!(discovery.port(), preferred_tcp_port);

    node.shutdown().await;
    drop(occupied);
}
