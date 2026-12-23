// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "续传集成测试需要在断言失败时保留完整上下文"
)]
//! 原生传输断连后的同会话续传回归。

mod support;

use std::fs;
use std::time::{Duration, Instant};

use gridyard_net::NetCommand;
use gridyard_net::api::{TransferSource, TransferUpdate};
use gridyard_net::audit::{self, Fault};
use gridyard_proto::control::ControlFrame;
use gridyard_proto::data::DEFAULT_CHUNK_SIZE;
use gridyard_proto::msg_type::MsgType;
use gridyard_proto::state_machine::TransferState;
use support::Dir;
use support::Observed;
use support::transfer::{StagingDirs, control_frames, data_chunks, states, trusted_pair, write};

const RATE_BYTES_PER_SEC: u64 = 2_000_000;
const FILE_BYTES: usize = 16 * 1024 * 1024;
const MIDPOINT_CHUNKS: usize = 8;
const WAIT: Duration = Duration::from_secs(15);

async fn wait_for_midpoint(session_id: &gridyard_proto::SessionId) {
    let deadline = Instant::now() + WAIT;
    loop {
        if audit::chunk_offsets(session_id, 0).len() >= MIDPOINT_CHUNKS {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "transfer did not reach midpoint; accepted offsets: {:?}",
            audit::chunk_offsets(session_id, 0)
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn wait_for_open(node: &mut support::Node) {
    loop {
        match node.next().await {
            Observed::Open(info) => {
                assert_eq!(info.trust, gridyard_net::TrustGate::TrustedMatch);
                return;
            }
            Observed::Closed(_) => {}
            _ => {}
        }
    }
}

async fn wait_for_resumed_chunks(
    sender: &support::Node,
    receiver: &support::Node,
    baseline: usize,
    expected: usize,
) -> Vec<gridyard_net::tap::RecordedFrame> {
    let deadline = Instant::now() + WAIT;
    loop {
        let frames = sender
            .tap
            .frames_for(&receiver.owner.peer_id())
            .into_iter()
            .skip(baseline)
            .collect::<Vec<_>>();
        if data_chunks(&frames).len() >= expected {
            return frames;
        }
        assert!(
            Instant::now() < deadline,
            "resumed data chunks did not drain"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn resumed_offset(updates: &[TransferUpdate]) -> u64 {
    updates
        .iter()
        .find_map(|update| match update {
            TransferUpdate::Resumed { resume_offsets, .. } => resume_offsets
                .first()
                .map(|offset| offset.verified_uncompressed_offset),
            _ => None,
        })
        .expect("receiver must report a resume offset")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn interrupted_transfer_resumes_same_session_and_saves_peer_copy() {
    audit::reset_all();
    audit::inject(Fault::DataRateLimit {
        bytes_per_sec: RATE_BYTES_PER_SEC,
    });

    let source_dir = Dir::new();
    let destination_dir = Dir::new();
    let source_path = source_dir.0.join("resume.bin");
    let source_bytes = support::transfer::sample_bytes(FILE_BYTES, 0x5EED_2026);
    write(&source_path, &source_bytes);
    let (mut sender, mut receiver, target) = trusted_pair(&destination_dir.0).await;
    let staging = StagingDirs::of(&receiver, destination_dir.0.clone());

    let (unknown_reply, unknown_response) = tokio::sync::oneshot::channel();
    sender
        .handle
        .command_tx()
        .send(NetCommand::ResumeTransfer {
            target: target.clone(),
            session_id: gridyard_proto::SessionId::from_bytes([0xA5; 16]),
            sources: vec![TransferSource::File {
                path: source_path.clone(),
            }],
            reply: unknown_reply,
        })
        .await
        .unwrap();
    let unknown_error = unknown_response.await.unwrap().unwrap_err();
    assert_eq!(
        unknown_error.code,
        gridyard_proto::error_code::ErrorCode::NoReachablePath
    );

    let session_id = sender
        .send_transfer(
            target.clone(),
            vec![TransferSource::File {
                path: source_path.clone(),
            }],
        )
        .await;
    wait_for_midpoint(&session_id).await;

    sender
        .handle
        .command_tx()
        .send(NetCommand::DisconnectPeer {
            peer_id: receiver.owner.peer_id(),
        })
        .await
        .unwrap();
    let (sender_interrupted, receiver_interrupted) = tokio::join!(
        sender.await_state(&session_id, TransferState::Interrupted),
        receiver.await_state(&session_id, TransferState::Interrupted),
    );
    assert_eq!(
        states(&sender_interrupted).last(),
        Some(&TransferState::Interrupted)
    );
    assert_eq!(
        states(&receiver_interrupted).last(),
        Some(&TransferState::Interrupted)
    );
    assert!(
        staging
            .artifacts()
            .iter()
            .any(|item| item.starts_with("dest:") && item.contains(".part.")),
        "interruption must retain the receiver .part"
    );

    let resumed_target = sender.connect(&receiver).await;
    assert_eq!(resumed_target.peer_id, target.peer_id);
    tokio::join!(wait_for_open(&mut sender), wait_for_open(&mut receiver));

    let sender_before_resume = sender.tap.frames_for(&receiver.owner.peer_id()).len();
    let (reply, response) = tokio::sync::oneshot::channel();
    sender
        .handle
        .command_tx()
        .send(NetCommand::ResumeTransfer {
            target: resumed_target,
            session_id,
            sources: vec![TransferSource::File {
                path: source_path.clone(),
            }],
            reply,
        })
        .await
        .unwrap();
    assert_eq!(response.await.unwrap().unwrap(), session_id);

    let (sender_updates, receiver_updates) = tokio::join!(
        sender.await_state(&session_id, TransferState::PeerSaved),
        receiver.await_state(&session_id, TransferState::PeerSaved),
    );
    let offset = resumed_offset(&receiver_updates);
    assert_eq!(offset % u64::from(DEFAULT_CHUNK_SIZE), 0);
    assert!(offset < FILE_BYTES as u64);
    assert!(
        sender_updates.iter().any(|update| matches!(
            update,
            TransferUpdate::Resumed { transfer_generation, .. } if *transfer_generation == 2
        )),
        "sender must emit Resumed for generation 2"
    );
    assert!(
        receiver_updates.iter().any(|update| matches!(
            update,
            TransferUpdate::Resumed { transfer_generation, .. } if *transfer_generation == 2
        )),
        "receiver must emit Resumed for generation 2"
    );

    let expected_chunks = (FILE_BYTES as u64 - offset) / u64::from(DEFAULT_CHUNK_SIZE);
    let resumed_frames = wait_for_resumed_chunks(
        &sender,
        &receiver,
        sender_before_resume,
        usize::try_from(expected_chunks).unwrap(),
    )
    .await;
    let resumed_offsets = data_chunks(&resumed_frames);
    assert!(!resumed_offsets.is_empty());
    assert!(
        resumed_offsets
            .iter()
            .all(|(_, uncompressed_offset, _)| *uncompressed_offset >= offset),
        "resumed sender emitted a prefix block: {resumed_offsets:?}; offset={offset}"
    );
    assert!(
        control_frames(&resumed_frames, MsgType::TransferReq)
            .into_iter()
            .any(|frame| matches!(
                frame,
                ControlFrame::TransferReq(request) if request.transfer_generation == 2
            )),
        "resumed TransferReq must carry generation 2"
    );

    let saved_path = destination_dir.0.join("resume.bin");
    let source_hash = blake3::hash(&fs::read(&source_path).unwrap());
    let saved_hash = blake3::hash(&fs::read(&saved_path).unwrap());
    assert_eq!(saved_hash, source_hash);

    sender.shutdown().await;
    receiver.shutdown().await;
    audit::clear_faults();
    assert!(audit::pending_faults().is_empty());
}
