// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "续传集成测试需要在断言失败时保留完整上下文"
)]
//! 接收端跨连接续传回归（规格 `01` §8、§11）。
//!
//! 单测试顺序覆盖：多文件中点断连后重连、已发布条目跳过、源变更拒绝，以及硬终态取消后拒绝复活。

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gridyard_net::NetCommand;
use gridyard_net::api::{TransferSource, TransferUpdate};
use gridyard_net::audit::{self, Fault};
use gridyard_net::tap::{RecordedFrame, RecordedKind};
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::state_machine::TransferState;
use support::Dir;
use support::Observed;
use support::transfer::{
    StagingDirs, sample_bytes, saved_items, states, tree, trusted_pair, write,
};

const RATE_BYTES_PER_SEC: u64 = 2_000_000;
const CHUNKED_FILE_BYTES: usize = 16 * 1024 * 1024;
const MIDPOINT_CHUNKS: usize = 8;
const WAIT: Duration = Duration::from_secs(20);

async fn wait_for_chunks(session_id: &gridyard_proto::SessionId, file_index: u32) {
    let deadline = Instant::now() + WAIT;
    loop {
        if audit::chunk_offsets(session_id, file_index).len() >= MIDPOINT_CHUNKS {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "file {file_index} did not reach midpoint; offsets: {:?}",
            audit::chunk_offsets(session_id, file_index)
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

async fn resume(
    sender: &support::Node,
    target: gridyard_net::api::PeerTarget,
    session_id: gridyard_proto::SessionId,
    sources: Vec<TransferSource>,
) -> Result<gridyard_proto::SessionId, gridyard_net::NetError> {
    let (reply, response) = tokio::sync::oneshot::channel();
    sender
        .handle
        .command_tx()
        .send(NetCommand::ResumeTransfer {
            target,
            session_id,
            sources,
            reply,
        })
        .await
        .unwrap();
    response.await.unwrap()
}

fn data_chunk_count(frames: &[RecordedFrame], file_index: u32) -> usize {
    frames
        .iter()
        .filter(|frame| {
            matches!(
                frame.kind,
                RecordedKind::DataChunk {
                    file_index: seen,
                    ..
                } if seen == file_index
            )
        })
        .count()
}

fn source_paths(root: &Path) -> Vec<PathBuf> {
    (0..3)
        .map(|index| root.join(format!("f{index}.bin")))
        .collect()
}

fn assert_hashes(source_paths: &[PathBuf], destination_root: &Path) {
    for (index, source) in source_paths.iter().enumerate() {
        let destination = destination_root.join(format!("f{index}.bin"));
        assert_eq!(
            blake3::hash(&fs::read(source).unwrap()),
            blake3::hash(&fs::read(destination).unwrap()),
            "destination hash mismatch for file {index}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn multi_file_resume_keeps_saved_entries_and_rejects_revival() {
    audit::reset_all();
    audit::inject(Fault::DataRateLimit {
        bytes_per_sec: RATE_BYTES_PER_SEC,
    });

    let source_dir = Dir::new();
    let destination_dir = Dir::new();
    let root = source_dir.0.join("multi");
    let paths = source_paths(&root);
    write(&paths[0], &sample_bytes(64 * 1024, 0x1000));
    write(&paths[1], &sample_bytes(64 * 1024, 0x1001));
    write(&paths[2], &sample_bytes(CHUNKED_FILE_BYTES, 0x1002));

    let (mut sender, mut receiver, target) = trusted_pair(&destination_dir.0).await;
    let sources = vec![TransferSource::Directory { path: root.clone() }];
    let session_id = sender.send_transfer(target.clone(), sources.clone()).await;
    wait_for_chunks(&session_id, 2).await;

    let sender_peer = receiver.owner.peer_id();
    let before_disconnect = sender.tap.frames_for(&sender_peer);
    let saved_chunk_counts = [
        data_chunk_count(&before_disconnect, 0),
        data_chunk_count(&before_disconnect, 1),
    ];
    assert_eq!(saved_chunk_counts, [1, 1]);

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
    let saved = saved_items(&receiver_interrupted);
    assert!(
        saved.iter().any(|(index, _)| *index == 0),
        "file 0 was not published"
    );
    assert!(
        saved.iter().any(|(index, _)| *index == 1),
        "file 1 was not published"
    );

    let resumed_target = sender.connect(&receiver).await;
    tokio::join!(wait_for_open(&mut sender), wait_for_open(&mut receiver));
    assert_eq!(
        resume(&sender, resumed_target, session_id, sources.clone()).await,
        Ok(session_id)
    );

    let (sender_resumed, receiver_resumed) = tokio::join!(
        sender.await_state(&session_id, TransferState::PeerSaved),
        receiver.await_state(&session_id, TransferState::PeerSaved),
    );
    assert!(sender_resumed.iter().any(|update| matches!(
        update,
        TransferUpdate::Resumed {
            transfer_generation: 2,
            ..
        }
    )));
    assert!(receiver_resumed.iter().any(|update| matches!(
        update,
        TransferUpdate::Resumed {
            transfer_generation: 2,
            ..
        }
    )));
    let after_resume = sender.tap.frames_for(&sender_peer);
    assert_eq!(data_chunk_count(&after_resume, 0), saved_chunk_counts[0]);
    assert_eq!(data_chunk_count(&after_resume, 1), saved_chunk_counts[1]);
    assert_hashes(&paths, &destination_dir.0.join("multi"));
    assert!(
        tree(&destination_dir.0)
            .iter()
            .all(|entry| !entry.contains(" (1)")),
        "resume created a duplicate name: {:?}",
        tree(&destination_dir.0)
    );

    let changed_dir = Dir::new();
    let changed_path = changed_dir.0.join("changed.bin");
    write(&changed_path, &sample_bytes(CHUNKED_FILE_BYTES, 0x2000));
    let changed_target = target.clone();
    let changed_session = sender
        .send_transfer(
            changed_target.clone(),
            vec![TransferSource::File {
                path: changed_path.clone(),
            }],
        )
        .await;
    wait_for_chunks(&changed_session, 0).await;
    sender
        .handle
        .command_tx()
        .send(NetCommand::DisconnectPeer {
            peer_id: receiver.owner.peer_id(),
        })
        .await
        .unwrap();
    let (changed_sender_interrupted, changed_receiver_interrupted) = tokio::join!(
        sender.await_state(&changed_session, TransferState::Interrupted),
        receiver.await_state(&changed_session, TransferState::Interrupted),
    );
    assert_eq!(
        states(&changed_sender_interrupted).last(),
        Some(&TransferState::Interrupted)
    );
    assert_eq!(
        states(&changed_receiver_interrupted).last(),
        Some(&TransferState::Interrupted)
    );
    let changed_staging = StagingDirs::of(&receiver, &destination_dir.0);
    assert!(
        !changed_staging.artifacts().is_empty(),
        "interrupted changed source did not leave resumable staging"
    );
    write(
        &changed_path,
        &sample_bytes(CHUNKED_FILE_BYTES + 4096, 0x2001),
    );
    let changed_reconnect_target = sender.connect(&receiver).await;
    tokio::join!(wait_for_open(&mut sender), wait_for_open(&mut receiver));
    let cleanup_started = Instant::now();
    let changed_error = resume(
        &sender,
        changed_reconnect_target,
        changed_session,
        vec![TransferSource::File {
            path: changed_path.clone(),
        }],
    )
    .await
    .unwrap_err();
    assert_eq!(changed_error.code, ErrorCode::ManifestMismatch);
    let (changed_sender_failed, changed_receiver_failed) = tokio::join!(
        sender.await_state(&changed_session, TransferState::Failed),
        receiver.await_state(&changed_session, TransferState::Failed),
    );
    assert_eq!(
        states(&changed_sender_failed).last(),
        Some(&TransferState::Failed)
    );
    assert_eq!(
        states(&changed_receiver_failed).last(),
        Some(&TransferState::Failed)
    );
    let cleanup_duration = changed_staging
        .await_gone(cleanup_started)
        .await
        .unwrap_or_else(|leftovers| panic!("changed-source staging was retained: {leftovers:?}"));
    assert!(
        cleanup_duration <= Duration::from_millis(500),
        "changed-source staging cleanup took {cleanup_duration:?}"
    );

    let cancelled_dir = Dir::new();
    let cancelled_path = cancelled_dir.0.join("cancelled.bin");
    write(&cancelled_path, &sample_bytes(CHUNKED_FILE_BYTES, 0x3000));
    let cancelled_session = sender
        .send_transfer(
            target.clone(),
            vec![TransferSource::File {
                path: cancelled_path.clone(),
            }],
        )
        .await;
    wait_for_chunks(&cancelled_session, 0).await;
    sender
        .handle
        .command_tx()
        .send(NetCommand::CancelTransfer {
            session_id: cancelled_session,
            reason: Some("resume_multi_cancel".to_owned()),
        })
        .await
        .unwrap();
    let (cancelled_sender, cancelled_receiver) = tokio::join!(
        sender.await_state(&cancelled_session, TransferState::Cancelled),
        receiver.await_state(&cancelled_session, TransferState::Cancelled),
    );
    assert_eq!(
        states(&cancelled_sender).last(),
        Some(&TransferState::Cancelled)
    );
    assert_eq!(
        states(&cancelled_receiver).last(),
        Some(&TransferState::Cancelled)
    );
    let cancelled_error = resume(
        &sender,
        target,
        cancelled_session,
        vec![TransferSource::File {
            path: cancelled_path,
        }],
    )
    .await
    .unwrap_err();
    assert_eq!(cancelled_error.code, ErrorCode::TerminalSession);

    sender.shutdown().await;
    receiver.shutdown().await;
    audit::clear_faults();
    assert!(audit::pending_faults().is_empty());
}
