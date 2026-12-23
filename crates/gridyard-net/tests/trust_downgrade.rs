// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "信任降级安全回归用 panic 断言 fail-closed 行为"
)]
//! 规格 `02` §3.1/§3.2/§3.4：TrustedMatch 降级后，既有业务流必须关闭且不得抵达 PeerSaved。

mod support;

use std::time::{Duration, Instant};

use gridyard_net::NetCommand;
use gridyard_net::api::TransferSource;
use gridyard_net::audit::{self, Fault};
use gridyard_proto::state_machine::TransferState;
use support::Dir;
use support::transfer::{StagingDirs, states, trusted_pair, write};

const FILE_BYTES: usize = 64 * 1024 * 1024;

async fn wait_for_part(staging: &StagingDirs) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if staging
            .artifacts()
            .iter()
            .any(|item| item.starts_with("dest:") && item.contains(".part."))
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "transfer did not open its FileData flow"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn trust_refresh_to_revoked_interrupts_existing_file_data_flow() {
    audit::reset_all();
    audit::inject(Fault::DataRateLimit {
        bytes_per_sec: 1_000_000,
    });

    let source_dir = Dir::new();
    let destination_dir = Dir::new();
    let source = source_dir.0.join("downgrade.bin");
    write(&source, &vec![0xA5; FILE_BYTES]);
    let (mut sender, mut receiver, target) = trusted_pair(&destination_dir.0).await;
    let staging = StagingDirs::of(&receiver, destination_dir.0.clone());
    let session_id = sender
        .send_transfer(target, vec![TransferSource::File { path: source }])
        .await;
    wait_for_part(&staging).await;
    assert!(
        sender
            .tap
            .frames_for(&receiver.owner.peer_id())
            .iter()
            .any(|frame| matches!(&frame.kind, gridyard_net::tap::RecordedKind::StreamHeader(header) if header.get(6) == Some(&2))),
        "a FileData stream must already exist before the trust downgrade"
    );

    receiver.trust.store(3, std::sync::atomic::Ordering::SeqCst);
    let (refresh_reply, refresh_result) = tokio::sync::oneshot::channel();
    receiver
        .handle
        .command_tx()
        .send(NetCommand::RefreshTrust {
            peer_id: sender.owner.peer_id(),
            reply: refresh_reply,
        })
        .await
        .unwrap();
    // 刷新必须真正完成并回明确结论：被吊销应回错误（TrustRequired），而非静默当作成功。
    let refresh = refresh_result.await.expect("refresh trust reply");
    assert!(
        refresh.is_err(),
        "revoked trust must not report refresh success, got {refresh:?}"
    );
    let (sender_updates, receiver_updates) = tokio::join!(
        sender.await_state(&session_id, TransferState::Interrupted),
        receiver.await_state(&session_id, TransferState::Interrupted),
    );
    assert_eq!(
        states(&sender_updates).last(),
        Some(&TransferState::Interrupted)
    );
    assert_eq!(
        states(&receiver_updates).last(),
        Some(&TransferState::Interrupted)
    );
    assert!(!states(&sender_updates).contains(&TransferState::PeerSaved));
    assert!(!states(&receiver_updates).contains(&TransferState::PeerSaved));
    assert!(
        staging
            .artifacts()
            .iter()
            .any(|item| item.starts_with("dest:") && item.contains(".part."))
    );

    audit::clear_faults();
    sender.shutdown().await;
    receiver.shutdown().await;
}
