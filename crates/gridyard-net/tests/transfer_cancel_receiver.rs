// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "接收端取消回归用 panic 断言双向终态与及时清理"
)]
//! 规格 `01` §8/§9/§11：接收端本地 Cancel 必须传播并在 `500 ms` 内清理。

mod support;

use std::time::{Duration, Instant};

use gridyard_net::NetCommand;
use gridyard_net::api::TransferSource;
use gridyard_net::audit::{self, Fault};
use gridyard_proto::state_machine::TransferState;
use support::Dir;
use support::transfer::{StagingDirs, states, trusted_pair, write};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn receiver_side_cancel_propagates_and_cleans_staging() {
    audit::reset_all();
    audit::inject(Fault::DataRateLimit {
        bytes_per_sec: 1_000_000,
    });
    let source_dir = Dir::new();
    let destination_dir = Dir::new();
    let source = source_dir.0.join("receiver-cancel.bin");
    write(&source, &vec![0x3C; 32 * 1024 * 1024]);
    let (mut sender, mut receiver, target) = trusted_pair(&destination_dir.0).await;
    let staging = StagingDirs::of(&receiver, destination_dir.0.clone());
    let session_id = sender
        .send_transfer(target, vec![TransferSource::File { path: source }])
        .await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while !staging
        .artifacts()
        .iter()
        .any(|item| item.starts_with("dest:") && item.contains(".part."))
    {
        assert!(
            Instant::now() < deadline,
            "receiver did not create a staging file"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }

    let cancel_at = Instant::now();
    receiver
        .handle
        .command_tx()
        .send(NetCommand::CancelTransfer {
            session_id,
            reason: Some("receiver_local_cancel_test".to_owned()),
        })
        .await
        .unwrap();
    let (sender_updates, receiver_updates) = tokio::join!(
        sender.await_state(&session_id, TransferState::Cancelled),
        receiver.await_state(&session_id, TransferState::Cancelled),
    );
    assert_eq!(
        states(&sender_updates).last(),
        Some(&TransferState::Cancelled)
    );
    assert_eq!(
        states(&receiver_updates).last(),
        Some(&TransferState::Cancelled)
    );
    let cleanup = staging.await_gone(cancel_at).await.unwrap();
    assert!(
        cleanup <= Duration::from_millis(500),
        "cleanup exceeded 500 ms: {cleanup:?}"
    );

    audit::clear_faults();
    sender.shutdown().await;
    receiver.shutdown().await;
}
