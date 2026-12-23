// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "符号链接越界回归用例以断言失败终止"
)]
//! 规格 `02` §2.2 `UnsafePath` 与 Oracle P15：既有目标目录符号链接不得导致接收根外目录项副作用。

mod support;

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn existing_parent_symlink_cannot_create_outside_receive_root() {
    use std::os::unix::fs::symlink;

    use gridyard_net::api::TransferSource;
    use gridyard_proto::state_machine::TransferState;
    use support::Dir;
    use support::transfer::{states, trusted_pair, write};

    let source = Dir::new();
    let destination = Dir::new();
    let outside = Dir::new();
    let source_root = source.0.join("bundle");
    write(
        &source_root.join("escape/new/deep/payload.bin"),
        b"must stay outside",
    );

    std::fs::create_dir(destination.0.join("bundle")).unwrap();
    symlink(&outside.0, destination.0.join("bundle/escape")).unwrap();

    let (mut sender, mut receiver, target) = trusted_pair(&destination.0).await;
    let session_id = sender
        .send_transfer(
            target,
            vec![TransferSource::Directory { path: source_root }],
        )
        .await;
    let (sender_updates, receiver_updates) = tokio::join!(
        sender.await_state(&session_id, TransferState::Failed),
        receiver.await_state(&session_id, TransferState::Failed),
    );

    assert_eq!(states(&sender_updates).last(), Some(&TransferState::Failed));
    assert_eq!(
        states(&receiver_updates).last(),
        Some(&TransferState::Failed)
    );
    assert!(
        !outside.0.join("new").exists(),
        "the pre-existing symlink must not create directories outside the selected receive root"
    );
    assert!(
        destination
            .0
            .join("bundle/escape")
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink()
    );

    sender.shutdown().await;
    receiver.shutdown().await;
}
