// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "Hello 身份校验与审计故障注入的公共边界断言"
)]
mod support;

use std::time::Duration;

use gridyard_net::tap::{OutboundTap, RecordedKind};
use gridyard_net::{
    NetCommand,
    api::{PeerId, PeerTarget},
    audit::{self, Fault},
};
use gridyard_proto::msg_type::MsgType;
use support::Node;
use tokio::sync::oneshot;

fn peer_prefix(peer_id: PeerId) -> String {
    let hex = peer_id.to_hex_string();
    format!("peer:{}", &hex[..8])
}

fn business_frame_count(tap: &OutboundTap, peer_id: PeerId) -> usize {
    tap.frames_for(&peer_id)
        .iter()
        .filter(|frame| match &frame.kind {
            RecordedKind::StreamHeader(_) => false,
            RecordedKind::DataChunk { .. } => true,
            RecordedKind::Control { msg_type, .. } => !matches!(
                MsgType::try_from(*msg_type),
                Ok(MsgType::Hello
                    | MsgType::SessionOpen
                    | MsgType::SessionAccept
                    | MsgType::PairReq
                    | MsgType::PairRsp
                    | MsgType::Error)
            ),
        })
        .count()
}

#[tokio::test]
async fn injected_hello_pubkey_mismatch_is_counted_once_and_disconnects_without_business_frames() {
    audit::reset_all();
    let peer = Node::start(1).await;
    let sender = Node::start(1).await;
    let peer_id = peer.owner.peer_id();
    let sender_id = sender.owner.peer_id();
    let prefix = peer_prefix(sender_id);
    let target = PeerTarget {
        peer_id,
        addrs: vec![
            (
                std::net::Ipv4Addr::LOCALHOST,
                peer.owner.local_addr().port(),
            )
                .into(),
        ],
        relay: None,
    };

    audit::inject(Fault::HelloPubkeyMismatch);
    let (reply, response) = oneshot::channel();
    sender
        .handle
        .command_tx()
        .send(NetCommand::Connect { target, reply })
        .await
        .unwrap();
    let result = tokio::time::timeout(Duration::from_secs(5), response)
        .await
        .unwrap()
        .unwrap();
    assert!(
        result.is_err(),
        "mismatched Hello must not establish a connection"
    );
    assert!(audit::pending_faults().is_empty());

    let snapshot = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let snapshot = audit::link_counters_for(&prefix);
            if snapshot.closed && snapshot.hello_pubkey_mismatch > 0 {
                break snapshot;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("remote link should close after rejecting the Hello");
    assert_eq!(snapshot.hello_pubkey_mismatch, 1);
    assert!(snapshot.closed);
    assert_eq!(snapshot.business_delivered, 0);
    assert_eq!(business_frame_count(&sender.tap, peer_id), 0);
    assert_eq!(business_frame_count(&peer.tap, sender_id), 0);

    sender.shutdown().await;
    peer.shutdown().await;
    audit::reset_all();
}
