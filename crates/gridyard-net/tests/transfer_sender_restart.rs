// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "发送端重启续传回归用 panic 断言端到端保存结果"
)]
//! 规格 `01` §11 与 Oracle #3/S8：发送端进程重启后沿用 session_id 并以更高代次续传。

mod support;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::time::{Duration, Instant};

use gridyard_net::api::{
    NetCommand, NetEvent, PeerTarget, TransferDecision, TransferSource, TransferUpdate,
};
use gridyard_net::audit::{self, Fault};
use gridyard_net::{NetHandle, NetNode, TrustGate};
use gridyard_proto::state_machine::TransferState;
use support::Dir;
use tokio::sync::{mpsc, oneshot};

fn service(
    mut events: mpsc::Receiver<NetEvent>,
    accept_dir: Option<std::path::PathBuf>,
    states: mpsc::UnboundedSender<TransferState>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            match event {
                NetEvent::AuthorizePeer { reply, .. } => {
                    let _ = reply.send(TrustGate::TrustedMatch);
                }
                NetEvent::TransferOffered { reply, .. } => {
                    let decision = accept_dir.as_ref().map_or(
                        TransferDecision::Reject {
                            error_code: gridyard_proto::error_code::ErrorCode::PermissionDenied,
                            reason: None,
                        },
                        |dest_dir| TransferDecision::Accept {
                            dest_dir: dest_dir.clone(),
                        },
                    );
                    let _ = reply.send(decision);
                }
                NetEvent::TransferChanged {
                    update: TransferUpdate::StateChanged { state, .. },
                } => {
                    let _ = states.send(state);
                }
                _ => {}
            }
        }
    })
}

async fn wait_state(states: &mut mpsc::UnboundedReceiver<TransferState>, wanted: TransferState) {
    tokio::time::timeout(Duration::from_secs(15), async {
        while let Some(state) = states.recv().await {
            if state == wanted {
                return;
            }
        }
        panic!("state stream ended before {wanted:?}");
    })
    .await
    .unwrap();
}

async fn wait_for_staging(dest: &Path) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let found = std::fs::read_dir(dest).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().contains(".part."))
        });
        if found {
            return;
        }
        assert!(Instant::now() < deadline, "receiver never created .part");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

async fn connect(handle: &NetHandle, target: PeerTarget) {
    let (reply, response) = oneshot::channel();
    handle
        .command_tx()
        .send(NetCommand::Connect { target, reply })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), response)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sender_restart_resumes_same_session_from_durable_plan() {
    audit::reset_all();
    audit::inject(Fault::DataRateLimit {
        bytes_per_sec: 1_000_000,
    });
    let sender_dir = Dir::new();
    let receiver_dir = Dir::new();
    let dest = receiver_dir.0.join("received");
    std::fs::create_dir(&dest).unwrap();
    let source = sender_dir.0.join("resume.bin");
    std::fs::write(&source, vec![0x6D; 16 * 1024 * 1024]).unwrap();

    let (mut receiver, _receiver_handle, receiver_events) =
        NetNode::start(receiver_dir.config()).await.unwrap();
    let (_receiver_states_tx, mut receiver_states) = mpsc::unbounded_channel();
    let receiver_service = service(receiver_events, Some(dest.clone()), _receiver_states_tx);
    let (mut first_sender, first_handle, first_events) =
        NetNode::start(sender_dir.config()).await.unwrap();
    let (first_states_tx, mut first_states) = mpsc::unbounded_channel();
    let first_service = service(first_events, None, first_states_tx);
    let target = PeerTarget {
        peer_id: receiver.peer_id(),
        addrs: vec![SocketAddr::from((
            Ipv4Addr::LOCALHOST,
            receiver.local_addr().port(),
        ))],
        relay: None,
    };
    connect(&first_handle, target.clone()).await;
    let (reply, response) = oneshot::channel();
    first_handle
        .command_tx()
        .send(NetCommand::SendTransfer {
            target: target.clone(),
            sources: vec![TransferSource::File {
                path: source.clone(),
            }],
            reply,
        })
        .await
        .unwrap();
    let session_id = tokio::time::timeout(Duration::from_secs(5), response)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    wait_for_staging(&dest).await;
    first_handle
        .command_tx()
        .send(NetCommand::DisconnectPeer {
            peer_id: receiver.peer_id(),
        })
        .await
        .unwrap();
    wait_state(&mut first_states, TransferState::Interrupted).await;
    wait_state(&mut receiver_states, TransferState::Interrupted).await;
    first_sender.shutdown().await.unwrap();
    first_service.abort();

    let (mut restarted, restarted_handle, restarted_events) =
        NetNode::start(sender_dir.config()).await.unwrap();
    assert_eq!(
        restarted.peer_id(),
        gridyard_proto::control::hello::peer_id_from_pubkey(&restarted.local_pubkey().to_bytes())
    );
    let (restarted_states_tx, mut restarted_states) = mpsc::unbounded_channel();
    let restarted_service = service(restarted_events, None, restarted_states_tx);
    connect(&restarted_handle, target.clone()).await;
    let (resume_reply, resume_response) = oneshot::channel();
    restarted_handle
        .command_tx()
        .send(NetCommand::ResumeTransfer {
            target,
            session_id,
            sources: vec![TransferSource::File {
                path: source.clone(),
            }],
            reply: resume_reply,
        })
        .await
        .unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), resume_response)
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        session_id
    );
    wait_state(&mut restarted_states, TransferState::PeerSaved).await;
    wait_state(&mut receiver_states, TransferState::PeerSaved).await;
    assert_eq!(
        std::fs::read(dest.join("resume.bin")).unwrap(),
        std::fs::read(&source).unwrap()
    );

    restarted.shutdown().await.unwrap();
    receiver.shutdown().await.unwrap();
    restarted_service.abort();
    receiver_service.abort();
    audit::clear_faults();
}
