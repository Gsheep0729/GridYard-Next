// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "Tier 2 relay 压缩数据面回归测试以 panic 断言失败"
)]
//! 规格 `01` §7：真实 Tier 2 Peer Relay 文件传输的压缩、逐块回退、解压炸弹防线与纯密文宿主边界。
//!
//! 审计故障表和中继计数是进程级全局；本文件只含一个测试、一个进程与三个节点。

mod support;

use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gridyard_net::api::{NetCommand, PeerTarget, TransferSource, TransferUpdate};
use gridyard_net::audit::{self, Fault};
use gridyard_net::tap::{RecordedFrame, RecordedKind};
use gridyard_proto::control::{ControlFrame, ControlMessage, LinkTier};
use gridyard_proto::data::DEFAULT_CHUNK_SIZE;
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::frame::FLAG_COMPRESSED_ZSTD;
use gridyard_proto::json_scalar::SessionId;
use gridyard_proto::msg_type::MsgType;
use gridyard_proto::state_machine::TransferState;
use ring::rand::{SecureRandom, SystemRandom};
use support::transfer::{StagingDirs, control_frames, one_control, states, write};
use support::{Dir, Node};
use tokio::sync::oneshot;

async fn direct(a: &Node, b: &Node) -> PeerTarget {
    let target = PeerTarget {
        peer_id: b.owner.peer_id(),
        addrs: vec![SocketAddr::from((
            [127, 0, 0, 1],
            b.owner.local_addr().port(),
        ))],
        relay: None,
    };
    let (reply, rx) = oneshot::channel();
    a.handle
        .command_tx()
        .send(NetCommand::Connect {
            target: target.clone(),
            reply,
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), rx)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    target
}

async fn start_relay(host: &Node) {
    let (reply, rx) = oneshot::channel();
    host.handle
        .command_tx()
        .send(NetCommand::StartRelayHost { reply })
        .await
        .unwrap();
    let info = rx.await.unwrap().unwrap();
    assert!(info.addr.ip().is_loopback());
    assert_ne!(info.addr.port(), 0);
}

async fn relay_pair(host: &Node, sender: &Node, receiver: &Node) -> PeerTarget {
    // 沿用 `tests/t2.rs:60-117`：两条到宿主的直连目标、签发双角色票据、两端分别 Connect / JoinViaRelay。
    let sender_target = direct(host, sender).await;
    let receiver_target = direct(host, receiver).await;
    let (reply, rx) = oneshot::channel();
    host.handle
        .command_tx()
        .send(NetCommand::IssueRelayInvites {
            pairing_id: SessionId::from_bytes([0x77; 16]),
            sender: sender_target,
            receiver: receiver_target,
            reply,
        })
        .await
        .unwrap();
    let (sender_invite, receiver_invite) = rx.await.unwrap().unwrap();

    let (sender_reply, sender_rx) = oneshot::channel();
    let (receiver_reply, receiver_rx) = oneshot::channel();
    sender
        .handle
        .command_tx()
        .send(NetCommand::Connect {
            target: PeerTarget {
                peer_id: receiver.owner.peer_id(),
                addrs: Vec::new(),
                relay: Some(sender_invite),
            },
            reply: sender_reply,
        })
        .await
        .unwrap();
    receiver
        .handle
        .command_tx()
        .send(NetCommand::JoinViaRelay {
            invite: receiver_invite,
            reply: receiver_reply,
        })
        .await
        .unwrap();

    let (sender_info, receiver_info) = tokio::time::timeout(Duration::from_secs(5), async {
        (
            sender_rx.await.unwrap().unwrap(),
            receiver_rx.await.unwrap().unwrap(),
        )
    })
    .await
    .unwrap();
    assert_eq!(sender_info.path_tier, LinkTier::Tier2PeerRelay);
    assert_eq!(receiver_info.path_tier, LinkTier::Tier2PeerRelay);
    assert_eq!(sender_info.peer_id, receiver.owner.peer_id());
    assert_eq!(receiver_info.peer_id, sender.owner.peer_id());

    PeerTarget {
        peer_id: receiver.owner.peer_id(),
        addrs: Vec::new(),
        relay: None,
    }
}

fn host_files(root: &Path) -> Vec<(String, u64)> {
    fn visit(root: &Path, dir: &Path, files: &mut Vec<(String, u64)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                visit(root, &path, files);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                files.push((relative, entry.metadata().unwrap().len()));
            }
        }
    }

    let mut files = Vec::new();
    visit(root, root, &mut files);
    files.sort();
    files
}

fn chunks(frames: &[RecordedFrame]) -> Vec<(u32, u64, u32, u16)> {
    frames
        .iter()
        .filter_map(|frame| match &frame.kind {
            RecordedKind::DataChunk {
                file_index,
                uncompressed_offset,
                uncompressed_len,
                flags,
            } => Some((*file_index, *uncompressed_offset, *uncompressed_len, *flags)),
            _ => None,
        })
        .collect()
}

fn assert_peer_saved(a_updates: &[TransferUpdate], b_updates: &[TransferUpdate]) {
    assert_eq!(states(a_updates).last(), Some(&TransferState::PeerSaved));
    assert_eq!(states(b_updates).last(), Some(&TransferState::PeerSaved));
}

async fn await_cleanup(staging: &StagingDirs) {
    let result = staging.await_gone(Instant::now()).await;
    assert!(result.is_ok(), "staging artifacts remain: {result:?}");
}

async fn wait_for_peer_saved(
    sender: &mut Node,
    receiver: &mut Node,
    session_id: &SessionId,
) -> (Vec<TransferUpdate>, Vec<TransferUpdate>) {
    tokio::join!(
        sender.await_state(session_id, TransferState::PeerSaved),
        receiver.await_state(session_id, TransferState::PeerSaved),
    )
}

async fn wait_for_failure(
    sender: &mut Node,
    receiver: &mut Node,
    session_id: &SessionId,
) -> (Vec<TransferUpdate>, Vec<TransferUpdate>) {
    tokio::join!(
        sender.await_state(session_id, TransferState::Failed),
        receiver.await_state(session_id, TransferState::Failed),
    )
}

fn frames_since(node: &Node, peer: &gridyard_net::PeerId, baseline: usize) -> Vec<RecordedFrame> {
    node.tap.frames_for(peer).split_at(baseline).1.to_vec()
}

fn source(path: PathBuf) -> TransferSource {
    TransferSource::File { path }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tier2_relay_compresses_falls_back_rejects_bombs_forbids_chat_and_never_writes_host_files()
{
    audit::reset_all();
    let source_dir = Dir::new();
    let destination_dir = Dir::new();
    let host = Node::configured(1, |config| config.relay_host_enabled = true).await;
    let mut sender = Node::start(1).await;
    let mut receiver = Node::accepting(1, destination_dir.0.clone()).await;
    start_relay(&host).await;
    let target = relay_pair(&host, &sender, &receiver).await;
    let staging = StagingDirs::of(&receiver, destination_dir.0.clone());
    let host_before = host_files(host.app_data_dir());

    // (a) 普通文本不命中跳过名单；重复文本应逐块显著压缩，且宿主只计到比未压缩体小的密文转发量。
    let mut text = Vec::with_capacity(4 * 1024 * 1024);
    let text_line = "GridYard 内网文件传输文本压缩回归：稳定、可验证、仅端点解密。\n";
    while text.len() < 4 * 1024 * 1024 {
        text.extend_from_slice(text_line.as_bytes());
    }
    text.truncate(4 * 1024 * 1024);
    let text_path = source_dir.0.join("relay-notes.txt");
    write(&text_path, &text);
    let relay_before_text = audit::relay_counters().relayed_bytes;
    let text_baseline = sender.tap.frames_for(&receiver.owner.peer_id()).len();
    let text_session = sender
        .send_transfer(target.clone(), vec![source(text_path.clone())])
        .await;
    let (text_sender_updates, text_receiver_updates) =
        wait_for_peer_saved(&mut sender, &mut receiver, &text_session).await;
    await_cleanup(&staging).await;
    let text_frames = frames_since(&sender, &receiver.owner.peer_id(), text_baseline);
    assert_peer_saved(&text_sender_updates, &text_receiver_updates);
    let text_chunks = chunks(&text_frames);
    assert!(
        !text_chunks.is_empty(),
        "text transfer emitted no DataChunk"
    );
    assert!(
        text_chunks
            .iter()
            .all(|(_, _, _, flags)| flags & FLAG_COMPRESSED_ZSTD != 0),
        "text chunks were not zstd-compressed: {text_chunks:?}"
    );
    assert_eq!(
        fs::read(destination_dir.0.join("relay-notes.txt")).unwrap(),
        text
    );
    let relayed_text_bytes = audit::relay_counters()
        .relayed_bytes
        .saturating_sub(relay_before_text);
    assert!(
        relayed_text_bytes < text.len() as u64,
        "relay forwarded {relayed_text_bytes} bytes for {} uncompressed text bytes",
        text.len()
    );

    // (b)+(d) CSPRNG 不可压缩块逐块回退；短期限速将其固定在进行中，再尝试发聊天，仍须端点拒绝且 tap 无 ChatMsg。
    let mut random = vec![0u8; DEFAULT_CHUNK_SIZE as usize];
    SystemRandom::new().fill(&mut random).unwrap();
    // 固定非压缩魔数前缀，剩余字节仍来自 CSPRNG，避免测试被随机命中规格跳过名单。
    random[..16].copy_from_slice(b"GridYard random!");
    let random_path = source_dir.0.join("relay-random.bin");
    write(&random_path, &random);
    let random_baseline = sender.tap.frames_for(&receiver.owner.peer_id()).len();
    audit::inject(Fault::DataRateLimit {
        bytes_per_sec: 128 * 1024,
    });
    let random_session = sender
        .send_transfer(target.clone(), vec![source(random_path.clone())])
        .await;
    let (chat_reply, chat_rx) = oneshot::channel();
    sender
        .handle
        .command_tx()
        .send(NetCommand::SendChat {
            target: target.clone(),
            body: "relay must not carry chat".to_owned(),
            reply: chat_reply,
        })
        .await
        .unwrap();
    assert_eq!(
        chat_rx.await.unwrap().unwrap_err().code,
        ErrorCode::ChatRelayForbidden
    );
    let frames_during_chat = frames_since(&sender, &receiver.owner.peer_id(), random_baseline);
    assert!(
        !frames_during_chat.iter().any(|frame| matches!(
            &frame.kind,
            RecordedKind::Control { msg_type, .. }
                if *msg_type == MsgType::TransferDone.to_u16()
        )),
        "random transfer reached TransferDone before SendChat was rejected"
    );
    let (random_sender_updates, random_receiver_updates) =
        wait_for_peer_saved(&mut sender, &mut receiver, &random_session).await;
    audit::clear_faults();
    assert!(audit::pending_faults().is_empty());
    await_cleanup(&staging).await;
    let random_frames = frames_since(&sender, &receiver.owner.peer_id(), random_baseline);
    assert_peer_saved(&random_sender_updates, &random_receiver_updates);
    let random_chunks = chunks(&random_frames);
    assert_eq!(
        random_chunks.len(),
        1,
        "one default-size random chunk expected"
    );
    assert_eq!(random_chunks[0].2, DEFAULT_CHUNK_SIZE);
    assert_eq!(random_chunks[0].3 & FLAG_COMPRESSED_ZSTD, 0);
    assert_eq!(
        fs::read(destination_dir.0.join("relay-random.bin")).unwrap(),
        random
    );
    assert!(
        sender
            .tap
            .frames_for(&receiver.owner.peer_id())
            .iter()
            .all(|frame| !matches!(
                &frame.kind,
                RecordedKind::Control { msg_type, .. }
                    if *msg_type == MsgType::ChatMsg.to_u16()
            )),
        "ChatMsg appeared in sender tap on Tier2PeerRelay"
    );

    // (c) 炸弹在 Relay 数据面被替换；接收端必须按 uncompressed_len 限制解压并报 ProtocolViolation。
    let bomb = vec![b'Z'; DEFAULT_CHUNK_SIZE as usize];
    let bomb_path = source_dir.0.join("relay-bomb.bin");
    write(&bomb_path, &bomb);
    let sender_baseline = sender.tap.frames_for(&receiver.owner.peer_id()).len();
    let receiver_baseline = receiver.tap.frames_for(&sender.owner.peer_id()).len();
    audit::inject(Fault::ZstdBomb { file_index: 0 });
    let bomb_session = sender.send_transfer(target, vec![source(bomb_path)]).await;
    let (bomb_sender_updates, bomb_receiver_updates) =
        wait_for_failure(&mut sender, &mut receiver, &bomb_session).await;
    await_cleanup(&staging).await;
    let bomb_sender_frames = frames_since(&sender, &receiver.owner.peer_id(), sender_baseline);
    let bomb_receiver_frames = frames_since(&receiver, &sender.owner.peer_id(), receiver_baseline);
    assert_eq!(
        states(&bomb_sender_updates).last(),
        Some(&TransferState::Failed)
    );
    assert_eq!(
        states(&bomb_receiver_updates).last(),
        Some(&TransferState::Failed)
    );
    let ControlFrame::FileFailed(failed) = one_control(&bomb_receiver_frames, MsgType::FileFailed)
    else {
        panic!("receiver must send FileFailed for zstd bomb");
    };
    assert_eq!(failed.transfer_binding(), Some((bomb_session, 1)));
    assert_eq!(failed.file_index, 0);
    assert_eq!(failed.error_code, ErrorCode::ProtocolViolation);
    assert_eq!(
        control_frames(&bomb_receiver_frames, MsgType::FileFailed).len(),
        1,
        "expected one FileFailed response"
    );
    assert!(
        chunks(&bomb_sender_frames)
            .iter()
            .any(|(_, _, _, flags)| flags & FLAG_COMPRESSED_ZSTD != 0),
        "bomb injection must be sent as compressed DataChunk"
    );
    assert!(
        audit::pending_faults().is_empty(),
        "ZstdBomb should be consumed"
    );
    assert!(
        !destination_dir.0.join("relay-bomb.bin").exists(),
        "failed bomb transfer must not publish a final file"
    );
    assert!(
        staging.artifacts().is_empty(),
        "failed transfer must clean .part and .part.meta"
    );

    // (e) Relay 宿主仅转发 TLS 密文；所有传输阶段前后，其 app_data_dir 文件路径/长度不变。
    assert_eq!(host_files(host.app_data_dir()), host_before);
    sender.shutdown().await;
    receiver.shutdown().await;
    host.shutdown().await;
}
