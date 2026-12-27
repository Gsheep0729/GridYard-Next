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
    // 「错配」在本用例中由**对端授权门**判定（`mismatched_peer` 的 trust 门返回 `TrustedMismatch`），
    // 对端据此直接拒绝并关闭；客户端因此只能观测到「连接未建立」的传输级失败，具体错误码随关闭
    // 发生的时点/平台而异（已实测：`TrustMismatch` / `NoReachablePath` / `PeerDisconnected("stream_closed")` /
    // `IoError("yamux_open_dropped")`）。真正的安全契约是「失败 + 对端关闭 + 零业务帧」，由下方断言强制；
    // 这里接受所有 fail-closed 的传输类错误码，不钉死单一取值。
    assert!(
        matches!(
            connect_error.code,
            ErrorCode::TrustMismatch
                | ErrorCode::NoReachablePath
                | ErrorCode::PeerDisconnected
                | ErrorCode::IoError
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
