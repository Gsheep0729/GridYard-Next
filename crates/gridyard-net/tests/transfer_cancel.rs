// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "按步骤4要求用 eprintln! 输出清理与停机实测值"
)]
//! 取消、可恢复断连与节点停机的真实慢传输回归。
//!
//! 规格依据：`docs/specs/01-proto-v2-wire-and-ack.md` §9、§11，以及
//! `docs/specs/03-storage-sqlite-and-backup.md` §9。三阶段必须在一个测试中顺序执行，
//! 因为 `audit::Fault` 的状态按集成测试进程共享。

mod support;

use std::time::{Duration, Instant};

use gridyard_net::NetCommand;
use gridyard_net::api::{TransferSource, TransferUpdate};
use gridyard_net::audit::{self, Fault};
use gridyard_proto::state_machine::TransferState;
use support::Dir;
use support::transfer::{StagingDirs, sample_bytes, states, trusted_pair, write};

const RATE_BYTES_PER_SEC: u64 = 2_000_000;
const FILE_BYTES: usize = 64 * 1024 * 1024;
const WAIT_FOR_ARTIFACT: Duration = Duration::from_secs(5);

async fn wait_for_artifact(staging: &StagingDirs) {
    wait_for_artifact_kind(staging, false).await;
}

async fn wait_for_artifact_kind(staging: &StagingDirs, require_meta: bool) {
    let deadline = Instant::now() + WAIT_FOR_ARTIFACT;
    loop {
        let artifacts = staging.artifacts();
        let has_part = artifacts
            .iter()
            .any(|item| item.starts_with("dest:") && item.contains(".part."));
        let has_meta = artifacts
            .iter()
            .any(|item| item.starts_with("meta:") && item.ends_with(".part.meta"));
        if has_part && (!require_meta || has_meta) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "slow transfer did not create required .part/.part.meta: {artifacts:?}"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

fn source_file(dir: &Dir, name: &str) -> std::path::PathBuf {
    let path = dir.0.join(name);
    write(&path, &sample_bytes(FILE_BYTES, 0xCA11_CE26));
    path
}

fn transfer_states(updates: &[TransferUpdate]) -> Vec<TransferState> {
    states(updates)
}

async fn await_cancelled_after_disconnect(
    node: &mut support::Node,
    session_id: &gridyard_proto::json_scalar::SessionId,
) -> Vec<TransferUpdate> {
    let mut updates = Vec::new();
    let wait = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match node.observed.recv().await {
                Some(support::Observed::Transfer(update)) => {
                    let same_session = match &update {
                        TransferUpdate::StateChanged {
                            session_id: seen, ..
                        }
                        | TransferUpdate::Progress {
                            session_id: seen, ..
                        }
                        | TransferUpdate::Resumed {
                            session_id: seen, ..
                        }
                        | TransferUpdate::ItemSaved {
                            session_id: seen, ..
                        } => seen == session_id,
                    };
                    if same_session {
                        let stopped = matches!(
                            &update,
                            TransferUpdate::StateChanged { state, .. }
                                if *state == TransferState::Cancelled || state.is_terminal()
                        );
                        updates.push(update);
                        if stopped {
                            break;
                        }
                    }
                }
                Some(support::Observed::Closed(_)) => {}
                Some(_) => {}
                None => panic!("event receiver closed before cancellation state"),
            }
        }
    })
    .await;
    assert!(
        wait.is_ok(),
        "timed out waiting for cancellation after disconnect"
    );
    updates
}

fn assert_retained_artifacts(staging: &StagingDirs) {
    let artifacts = staging.artifacts();
    assert!(
        artifacts
            .iter()
            .any(|item| item.starts_with("dest:") && item.contains(".part.")),
        "receiver .part must remain after an interrupt: {artifacts:?}"
    );
    assert!(
        artifacts
            .iter()
            .any(|item| item.starts_with("meta:") && item.ends_with(".part.meta")),
        "receiver .part.meta must remain after an interrupt: {artifacts:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_disconnect_and_shutdown_converge_in_order() {
    audit::reset_all();
    audit::inject(Fault::DataRateLimit {
        bytes_per_sec: RATE_BYTES_PER_SEC,
    });

    // (a) 显式取消：命令发出后，接收目录的全部暂存物须在 500 ms 内消失，双方进入 Cancelled。
    let src_cancel = Dir::new();
    let dst_cancel = Dir::new();
    let source_cancel = source_file(&src_cancel, "cancel.bin");
    let (mut cancel_sender, mut cancel_receiver, cancel_target) = trusted_pair(&dst_cancel.0).await;
    let cancel_staging = StagingDirs::of(&cancel_receiver, dst_cancel.0.clone());
    let cancel_session = cancel_sender
        .send_transfer(
            cancel_target,
            vec![TransferSource::File {
                path: source_cancel,
            }],
        )
        .await;
    wait_for_artifact(&cancel_staging).await;
    let cancel_at = Instant::now();
    cancel_sender
        .handle
        .command_tx()
        .send(NetCommand::CancelTransfer {
            session_id: cancel_session,
            reason: Some("step4_test_cancel".to_owned()),
        })
        .await
        .unwrap();
    let (cancel_sender_updates, cancel_receiver_updates, cancel_cleanup) = tokio::join!(
        cancel_sender.await_state(&cancel_session, TransferState::Cancelled),
        cancel_receiver.await_state(&cancel_session, TransferState::Cancelled),
        cancel_staging.await_gone(cancel_at),
    );
    let cancel_elapsed = cancel_cleanup.expect("explicit cancel must remove all staging artifacts");
    eprintln!(
        "step4 cancel cleanup: {:.3} ms",
        cancel_elapsed.as_secs_f64() * 1_000.0
    );
    assert!(
        cancel_elapsed <= Duration::from_millis(500),
        "explicit cancel cleanup exceeded 500 ms: {cancel_elapsed:?}"
    );
    assert_eq!(
        transfer_states(&cancel_sender_updates).last(),
        Some(&TransferState::Cancelled)
    );
    assert_eq!(
        transfer_states(&cancel_receiver_updates).last(),
        Some(&TransferState::Cancelled)
    );
    cancel_sender.shutdown().await;
    cancel_receiver.shutdown().await;

    // (b) 接收端主动取消：CancelTransfer 必须通知发送端并清理接收端暂存物。
    let src_receiver_cancel = Dir::new();
    let dst_receiver_cancel = Dir::new();
    let source_receiver_cancel = source_file(&src_receiver_cancel, "receiver-cancel.bin");
    let (mut receiver_cancel_sender, mut receiver_cancel_receiver, receiver_cancel_target) =
        trusted_pair(&dst_receiver_cancel.0).await;
    let receiver_cancel_staging =
        StagingDirs::of(&receiver_cancel_receiver, dst_receiver_cancel.0.clone());
    let receiver_cancel_session = receiver_cancel_sender
        .send_transfer(
            receiver_cancel_target,
            vec![TransferSource::File {
                path: source_receiver_cancel,
            }],
        )
        .await;
    wait_for_artifact(&receiver_cancel_staging).await;
    let receiver_cancel_at = Instant::now();
    receiver_cancel_receiver
        .handle
        .command_tx()
        .send(NetCommand::CancelTransfer {
            session_id: receiver_cancel_session,
            reason: Some("step4_receiver_cancel".to_owned()),
        })
        .await
        .unwrap();
    let (receiver_sender_updates, receiver_updates, receiver_cleanup) = tokio::join!(
        receiver_cancel_sender.await_state(&receiver_cancel_session, TransferState::Cancelled),
        receiver_cancel_receiver.await_state(&receiver_cancel_session, TransferState::Cancelled),
        receiver_cancel_staging.await_gone(receiver_cancel_at),
    );
    let receiver_cleanup =
        receiver_cleanup.expect("receiver-side cancel must remove all staging artifacts");
    assert!(
        receiver_cleanup <= Duration::from_millis(500),
        "receiver-side cancel cleanup exceeded 500 ms: {receiver_cleanup:?}"
    );
    assert_eq!(
        transfer_states(&receiver_sender_updates).last(),
        Some(&TransferState::Cancelled)
    );
    assert_eq!(
        transfer_states(&receiver_updates).last(),
        Some(&TransferState::Cancelled)
    );
    receiver_cancel_sender.shutdown().await;
    receiver_cancel_receiver.shutdown().await;

    // (c) 主动断开连接：双方进入可续传 Interrupted，当前 .part 与 .part.meta 保留。
    let src_disconnect = Dir::new();
    let dst_disconnect = Dir::new();
    let source_disconnect = source_file(&src_disconnect, "disconnect.bin");
    let (mut disconnect_sender, mut disconnect_receiver, disconnect_target) =
        trusted_pair(&dst_disconnect.0).await;
    let disconnect_staging = StagingDirs::of(&disconnect_receiver, dst_disconnect.0.clone());
    let disconnect_session = disconnect_sender
        .send_transfer(
            disconnect_target,
            vec![TransferSource::File {
                path: source_disconnect,
            }],
        )
        .await;
    wait_for_artifact_kind(&disconnect_staging, true).await;
    disconnect_sender
        .handle
        .command_tx()
        .send(NetCommand::DisconnectPeer {
            peer_id: disconnect_receiver.owner.peer_id(),
        })
        .await
        .unwrap();
    let (disconnect_sender_updates, disconnect_receiver_updates) = tokio::join!(
        disconnect_sender.await_state(&disconnect_session, TransferState::Interrupted),
        disconnect_receiver.await_state(&disconnect_session, TransferState::Interrupted),
    );
    assert_eq!(
        transfer_states(&disconnect_sender_updates).last(),
        Some(&TransferState::Interrupted)
    );
    assert_eq!(
        transfer_states(&disconnect_receiver_updates).last(),
        Some(&TransferState::Interrupted)
    );
    assert_retained_artifacts(&disconnect_staging);

    // (d) Interrupted 仍接受显式取消：断线后双方可分别终结会话并清除接收端暂存物。
    let interrupted_cancel_at = Instant::now();
    for handle in [&disconnect_sender.handle, &disconnect_receiver.handle] {
        handle
            .command_tx()
            .send(NetCommand::CancelTransfer {
                session_id: disconnect_session,
                reason: Some("step4_interrupted_cancel".to_owned()),
            })
            .await
            .unwrap();
    }
    let (interrupted_sender_updates, interrupted_receiver_updates, interrupted_cleanup) = tokio::join!(
        await_cancelled_after_disconnect(&mut disconnect_sender, &disconnect_session),
        await_cancelled_after_disconnect(&mut disconnect_receiver, &disconnect_session),
        disconnect_staging.await_gone(interrupted_cancel_at),
    );
    let interrupted_cleanup =
        interrupted_cleanup.expect("interrupted cancel must remove receiver staging artifacts");
    assert!(
        interrupted_cleanup <= Duration::from_millis(500),
        "interrupted cancel cleanup exceeded 500 ms: {interrupted_cleanup:?}"
    );
    assert_eq!(
        transfer_states(&interrupted_sender_updates).last(),
        Some(&TransferState::Cancelled)
    );
    assert_eq!(
        transfer_states(&interrupted_receiver_updates).last(),
        Some(&TransferState::Cancelled)
    );
    disconnect_sender.shutdown().await;
    disconnect_receiver.shutdown().await;

    // (c) 慢传输刚启动即停机：NetNode::shutdown 必须返回 Ok 且在 2 s 内汇合全部网络任务。
    let src_shutdown = Dir::new();
    let dst_shutdown = Dir::new();
    let source_shutdown = source_file(&src_shutdown, "shutdown.bin");
    let (mut shutdown_sender, mut shutdown_receiver, shutdown_target) =
        trusted_pair(&dst_shutdown.0).await;
    let shutdown_session = shutdown_sender
        .send_transfer(
            shutdown_target,
            vec![TransferSource::File {
                path: source_shutdown,
            }],
        )
        .await;
    let _ = shutdown_session;
    assert!(
        shutdown_sender.owner.live_task_count() > 0,
        "the slow transfer must register network tasks before shutdown"
    );
    let shutdown_started = Instant::now();
    // `NetNode::shutdown` returns Ok only after its retained TaskTracker is empty;
    // this is the post-join zero-task assertion enforced by the production API.
    let shutdown_result = shutdown_sender.owner.shutdown().await;
    let shutdown_elapsed = shutdown_started.elapsed();
    eprintln!(
        "step4 NetNode::shutdown: {:.3} ms",
        shutdown_elapsed.as_secs_f64() * 1_000.0
    );
    assert_eq!(shutdown_result, Ok(()));
    assert!(
        shutdown_elapsed <= Duration::from_millis(2_000),
        "NetNode::shutdown exceeded 2000 ms: {shutdown_elapsed:?}"
    );
    assert_eq!(shutdown_sender.owner.live_task_count(), 0);
    shutdown_receiver.owner.shutdown().await.unwrap();
    assert_eq!(shutdown_receiver.owner.live_task_count(), 0);

    audit::clear_faults();
    assert!(audit::pending_faults().is_empty());
}
