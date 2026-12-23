// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "公共边界回归测试以 panic 断言失败"
)]
mod support;

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use gridyard_net::TransferStart;
use gridyard_net::api::{NetCommand, TransferSource};
use gridyard_net::tap::RecordedKind;
use gridyard_proto::control::TransferReq;
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::SessionId;
use gridyard_proto::msg_type::MsgType;
use gridyard_proto::state_machine::TransferState;
use support::Node;
use tokio::sync::oneshot;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "gridyard-net-preallocated-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).expect("create test directory");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn preallocated_id_is_preserved_and_reuse_or_zero_is_rejected() {
    let source = TempDir::new();
    let destination = TempDir::new();
    let source_file = source.0.join("payload.bin");
    fs::write(&source_file, b"preallocated session").expect("write source file");

    let mut sender = Node::start(1).await;
    let mut receiver = Node::accepting(1, destination.0.clone()).await;
    let target = sender.connect(&receiver).await;
    let session_id = SessionId::from_bytes([0x42; 16]);
    let sources = vec![TransferSource::File {
        path: source_file.clone(),
    }];

    let (reply, response) = oneshot::channel();
    sender
        .handle
        .command_tx()
        .send(NetCommand::SendTransferWithSession {
            target: target.clone(),
            session_id,
            sources: sources.clone(),
            reply,
        })
        .await
        .expect("send preallocated transfer command");
    let start: TransferStart = tokio::time::timeout(Duration::from_secs(3), response)
        .await
        .expect("transfer start timeout")
        .expect("transfer start reply dropped")
        .expect("transfer start rejected");
    assert_eq!(start.session_id, session_id);
    assert_eq!(start.transfer_generation, 1);
    assert_eq!(start.request.session_id, session_id);
    assert_eq!(start.request.transfer_generation, 1);
    start
        .request
        .validate_manifest()
        .expect("valid returned manifest");

    let wire_request = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Some(request) =
                sender
                    .tap
                    .frames_for(&target.peer_id)
                    .into_iter()
                    .find_map(|frame| match frame.kind {
                        RecordedKind::Control { msg_type, payload }
                            if msg_type == MsgType::TransferReq.to_u16() =>
                        {
                            Some(
                                serde_json::from_slice::<TransferReq>(&payload)
                                    .expect("decode wire request"),
                            )
                        }
                        _ => None,
                    })
            {
                break request;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("wire TransferReq timeout");
    assert_eq!(*start.request, wire_request);

    let (reply, response) = oneshot::channel();
    sender
        .handle
        .command_tx()
        .send(NetCommand::SendTransferWithSession {
            target: target.clone(),
            session_id,
            sources: sources.clone(),
            reply,
        })
        .await
        .expect("send colliding transfer command");
    let collision = response
        .await
        .expect("collision response dropped")
        .expect_err("reused session id must fail");
    assert_eq!(collision.code, ErrorCode::NonMonotonicGeneration);

    let (reply, response) = oneshot::channel();
    sender
        .handle
        .command_tx()
        .send(NetCommand::SendTransferWithSession {
            target,
            session_id: SessionId::default(),
            sources,
            reply,
        })
        .await
        .expect("send zero session command");
    let zero = response
        .await
        .expect("zero session response dropped")
        .expect_err("zero session id must fail");
    assert_eq!(zero.code, ErrorCode::ProtocolViolation);

    let sender_updates = sender
        .await_state(&session_id, TransferState::PeerSaved)
        .await;
    assert!(sender_updates.iter().any(|update| matches!(
        update,
        gridyard_net::api::TransferUpdate::StateChanged {
            state: TransferState::PeerSaved,
            ..
        }
    )));
    let receiver_updates = receiver
        .await_state(&session_id, TransferState::PeerSaved)
        .await;
    assert!(receiver_updates.iter().any(|update| matches!(
        update,
        gridyard_net::api::TransferUpdate::StateChanged {
            state: TransferState::PeerSaved,
            ..
        }
    )));

    sender.shutdown().await;
    receiver.shutdown().await;
}
