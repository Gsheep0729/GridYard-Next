// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "断链与硬终态竞态回归需要保留断言上下文"
)]
//! 写出背压期间断链仍须保留续传计划；明确取消则永久拒绝同会话续传。

mod support;

use std::time::Duration;

use gridyard_net::NetCommand;
use gridyard_net::api::{PeerTarget, TransferSource, TransferUpdate};
use gridyard_net::audit::{self, Fault};
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::SessionId;
use gridyard_proto::state_machine::TransferState;
use support::transfer::{sample_bytes, states, trusted_pair, write};
use support::{Dir, Node, Observed};
use tokio::sync::oneshot;

async fn receiver_progress(receiver: &mut Node, session_id: SessionId) {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            match receiver.next().await {
                Observed::Transfer(TransferUpdate::Progress {
                    session_id: observed,
                    bytes_done,
                    bytes_total,
                    ..
                }) if observed == session_id => {
                    assert!(bytes_done > 0 && bytes_done < bytes_total);
                    return;
                }
                Observed::Transfer(TransferUpdate::StateChanged { state, .. }) => {
                    assert!(!state.is_terminal(), "transfer ended before interruption");
                }
                _ => {}
            }
        }
    })
    .await
    .expect("receiver must persist a prefix before interruption");
}

async fn reopened(node: &mut Node) {
    loop {
        if let Observed::Open(info) = node.next().await {
            assert_eq!(info.trust, gridyard_net::TrustGate::TrustedMatch);
            return;
        }
    }
}

async fn resumed(
    sender: &Node,
    target: PeerTarget,
    session_id: SessionId,
    source: &std::path::Path,
) -> Result<SessionId, gridyard_net::NetError> {
    let (reply, response) = oneshot::channel();
    sender
        .handle
        .command_tx()
        .send(NetCommand::ResumeTransfer {
            target,
            session_id,
            sources: vec![TransferSource::File {
                path: source.to_path_buf(),
            }],
            reply,
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(15), response)
        .await
        .expect("resume acknowledgement timeout")
        .expect("resume acknowledgement dropped")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn backpressured_link_close_preserves_resume_but_cancel_remains_terminal() {
    audit::reset_all();
    // Keep the two-slot stream writer busy, so disconnect races an in-flight send rather than
    // only an idle ACK wait. This is test pacing, not a production timeout or retry.
    audit::inject(Fault::DataRateLimit {
        bytes_per_sec: 4 * 1024 * 1024,
    });
    let source = Dir::new();
    let destination = Dir::new();
    let source_path = source.0.join("close-race.bin");
    let bytes = sample_bytes(8 * 1024 * 1024, 0xC105_E026);
    write(&source_path, &bytes);
    let (mut sender, mut receiver, mut target) = trusted_pair(&destination.0).await;

    let session_id = sender
        .send_transfer(
            target.clone(),
            vec![TransferSource::File {
                path: source_path.clone(),
            }],
        )
        .await;
    receiver_progress(&mut receiver, session_id).await;
    sender
        .handle
        .command_tx()
        .send(NetCommand::DisconnectPeer {
            peer_id: receiver.owner.peer_id(),
        })
        .await
        .unwrap();
    let (left, right) = tokio::join!(
        sender.await_state(&session_id, TransferState::Interrupted),
        receiver.await_state(&session_id, TransferState::Interrupted),
    );
    assert_eq!(states(&left).last(), Some(&TransferState::Interrupted));
    assert_eq!(states(&right).last(), Some(&TransferState::Interrupted));

    target = sender.connect(&receiver).await;
    tokio::join!(reopened(&mut sender), reopened(&mut receiver));
    assert_eq!(
        resumed(&sender, target.clone(), session_id, &source_path).await,
        Ok(session_id),
        "writer close must not erase the resumable generation/plan"
    );
    let (left, right) = tokio::join!(
        sender.await_state(&session_id, TransferState::PeerSaved),
        receiver.await_state(&session_id, TransferState::PeerSaved),
    );
    assert_eq!(states(&left).last(), Some(&TransferState::PeerSaved));
    assert_eq!(states(&right).last(), Some(&TransferState::PeerSaved));
    assert!(right.iter().any(|update| matches!(
        update,
        TransferUpdate::Resumed { transfer_generation: 2, resume_offsets, .. }
            if resume_offsets.iter().any(|offset| offset.verified_uncompressed_offset > 0)
    )));

    let cancelled = sender
        .send_transfer(
            target.clone(),
            vec![TransferSource::File {
                path: source_path.clone(),
            }],
        )
        .await;
    receiver_progress(&mut receiver, cancelled).await;
    sender
        .handle
        .command_tx()
        .send(NetCommand::CancelTransfer {
            session_id: cancelled,
            reason: Some("explicit_cancel_close_regression".to_owned()),
        })
        .await
        .unwrap();
    let (left, right) = tokio::join!(
        sender.await_state(&cancelled, TransferState::Cancelled),
        receiver.await_state(&cancelled, TransferState::Cancelled),
    );
    assert_eq!(states(&left).last(), Some(&TransferState::Cancelled));
    assert_eq!(states(&right).last(), Some(&TransferState::Cancelled));
    assert_eq!(
        resumed(&sender, target, cancelled, &source_path)
            .await
            .unwrap_err()
            .code,
        ErrorCode::TerminalSession
    );
    assert_eq!(
        std::fs::read(destination.0.join("close-race.bin")).unwrap(),
        bytes
    );
    sender.shutdown().await;
    receiver.shutdown().await;
    audit::clear_faults();
    assert!(audit::pending_faults().is_empty());
}
