// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "节点级错配集成回归用 panic 断言安全结果"
)]
//! 规格 `02` §3.1/§3.2 与 Oracle #6：已信任公钥错配必须断连且零业务流量。

mod support;

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use gridyard_net::api::{NetCommand, PeerTarget};
use gridyard_net::tap::RecordedKind;
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::msg_type::MsgType;
use support::{Node, Observed};
use tokio::sync::oneshot;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn trusted_key_mismatch_closes_connection_without_business_frames() {
    let client = Node::start(1).await;
    let mut mismatched_peer = Node::start(4).await;
    let target = PeerTarget {
        peer_id: mismatched_peer.owner.peer_id(),
        addrs: vec![SocketAddr::from((
            Ipv4Addr::LOCALHOST,
            mismatched_peer.owner.local_addr().port(),
        ))],
        relay: None,
    };
    let (reply, response) = oneshot::channel();
    client
        .handle
        .command_tx()
        .send(NetCommand::Connect { target, reply })
        .await
        .unwrap();
    let result = tokio::time::timeout(Duration::from_secs(5), response)
        .await
        .unwrap()
        .unwrap();
    let connect_error = result.unwrap_err();
    // 错配由「对端」在授权裁决时判定并主动断开（本用例 `mismatched_peer` 的 trust 门返回
    // `TrustedMismatch`）。客户端既可能抢先归类为 `TrustMismatch`，也可能在完成自身校验前
    // 先看到对端关闭流，从而得到 `PeerDisconnected("stream_closed")`——两者都是「拒绝并断连」
    // 的 fail-closed 结果；真正必须保证的「零业务流量」由下方 tap 断言强制校验。
    assert!(
        matches!(
            connect_error.code,
            ErrorCode::TrustMismatch | ErrorCode::NoReachablePath | ErrorCode::PeerDisconnected
        ),
        "mismatch must fail connection setup, got {connect_error:?}"
    );

    let closed = tokio::time::timeout(Duration::from_secs(5), mismatched_peer.next())
        .await
        .unwrap();
    assert!(
        matches!(closed, Observed::Closed(_)),
        "expected closed connection, got {closed:?}"
    );
    for (tap, peer) in [
        (&client.tap, mismatched_peer.owner.peer_id()),
        (&mismatched_peer.tap, client.owner.peer_id()),
    ] {
        for frame in tap.frames_for(&peer) {
            match frame.kind {
                RecordedKind::Control { msg_type, .. } => {
                    let ty = MsgType::try_from(msg_type);
                    assert!(
                        !matches!(
                            ty,
                            Ok(MsgType::TransferReq
                                | MsgType::FileOffer
                                | MsgType::EmptyDirOffer
                                | MsgType::FileEnd
                                | MsgType::DataChunk
                                | MsgType::ChatMsg
                                | MsgType::ChatAck)
                        ),
                        "business control frame emitted before mismatch disconnect: {ty:?}"
                    );
                }
                RecordedKind::StreamHeader(header) => {
                    assert!(
                        !header.get(6).is_some_and(|kind| matches!(*kind, 2 | 3)),
                        "business stream opened before mismatch"
                    );
                }
                RecordedKind::DataChunk { .. } => {
                    panic!("business DataChunk emitted before mismatch")
                }
            }
        }
    }

    client.shutdown().await;
    mismatched_peer.shutdown().await;
}
