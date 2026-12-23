// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "公共边界回归测试以 panic 断言失败"
)]
mod support;

use gridyard_net::{NetCommand, api::PeerTarget, tap::RecordedKind};
use gridyard_proto::msg_type::MsgType;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;
use support::{Node, Observed};
use tokio::sync::oneshot;

async fn connect(a: &Node, b: &Node, ip: IpAddr) -> PeerTarget {
    let target = PeerTarget {
        peer_id: b.owner.peer_id(),
        addrs: vec![SocketAddr::new(ip, b.owner.local_addr().port())],
        relay: None,
    };
    let (reply, response) = oneshot::channel();
    a.handle
        .command_tx()
        .send(NetCommand::Connect {
            target: target.clone(),
            reply,
        })
        .await
        .unwrap();
    let info = tokio::time::timeout(Duration::from_secs(3), response)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(info.peer_id, target.peer_id);
    target
}

#[tokio::test]
async fn chat_round_trip_records_both_directions_and_stream_headers() {
    let mut a = Node::start(1).await;
    let mut b = Node::start(1).await;
    let target = connect(&a, &b, "127.0.0.1".parse().unwrap()).await;
    let a_info = match a.next().await {
        Observed::Open(info) => info,
        event => panic!("{event:?}"),
    };
    let b_info = match b.next().await {
        Observed::Open(info) => info,
        event => panic!("{event:?}"),
    };
    assert_eq!(a_info.sas_exporter, b_info.sas_exporter);
    assert_eq!(a_info.conn_gen, b_info.conn_gen);
    let (reply, response) = oneshot::channel();
    a.handle
        .command_tx()
        .send(NetCommand::SendChat {
            target,
            body: "direct hello".to_owned(),
            reply,
        })
        .await
        .unwrap();
    let delivered = tokio::time::timeout(Duration::from_secs(2), response).await;
    // 显式收敛后再断言，失败亦不遗留服务任务。
    let a_frames = a.tap.frames_for(&b.owner.peer_id());
    let b_frames = b.tap.frames_for(&a.owner.peer_id());
    assert!(matches!(b.next().await, Observed::Chat(body) if body == "direct hello"));
    a.shutdown().await;
    b.shutdown().await;
    assert!(
        delivered.unwrap().unwrap().is_ok(),
        "ChatAck must be read on the originating bidirectional stream"
    );
    assert!(a_frames.iter().any(|f| matches!(&f.kind, RecordedKind::StreamHeader(bytes) if bytes.len() == 31 && &bytes[..4] == b"GYS2" && bytes[6] == 3)));
    assert!(a_frames.iter().any(|f| matches!(f.kind, RecordedKind::Control { msg_type, .. } if msg_type == MsgType::ChatMsg.to_u16())));
    assert!(b_frames.iter().any(|f| matches!(f.kind, RecordedKind::Control { msg_type, .. } if msg_type == MsgType::ChatAck.to_u16())), "tap must include inline replies, not only open-stream writes");
}

#[tokio::test]
async fn untrusted_connection_allows_pairing_but_drops_business_chat() {
    let mut a = Node::start(0).await;
    let mut b = Node::start(1).await;
    let target = connect(&a, &b, "127.0.0.1".parse().unwrap()).await;
    assert!(
        matches!(a.next().await, Observed::Open(info) if info.trust != gridyard_net::TrustGate::TrustedMatch)
    );
    assert!(
        matches!(b.next().await, Observed::Open(info) if info.trust == gridyard_net::TrustGate::TrustedMatch)
    );

    let (chat_reply, chat_result) = oneshot::channel();
    a.handle
        .command_tx()
        .send(NetCommand::SendChat {
            target: target.clone(),
            body: "must not cross trust gate".to_owned(),
            reply: chat_reply,
        })
        .await
        .unwrap();
    assert_eq!(
        chat_result.await.unwrap().unwrap_err().code,
        gridyard_proto::error_code::ErrorCode::TrustRequired
    );
    assert!(!a.tap.frames_for(&b.owner.peer_id()).iter().any(|frame| {
        matches!(frame.kind, RecordedKind::Control { msg_type, .. } if msg_type == MsgType::ChatMsg.to_u16())
    }));

    let (pair_reply, pair_result) = oneshot::channel();
    a.handle
        .command_tx()
        .send(NetCommand::SendPairReq {
            target,
            request: gridyard_proto::control::PairReq {
                method: gridyard_proto::control::PairMethod::Sas6,
                peer_id: a.owner.peer_id(),
                spake2_msg: None,
                key_confirm_mac: None,
            },
            reply: pair_reply,
        })
        .await
        .unwrap();
    pair_result.await.unwrap().unwrap();
    assert!(matches!(b.next().await, Observed::Pair));
    a.shutdown().await;
    b.shutdown().await;
}
