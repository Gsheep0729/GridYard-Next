// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "公共边界回归测试以 panic 断言失败"
)]
//! `T0` 直连首次端到端文件传输冒烟（规格 `01` §6–§10 与 §11 终态行）：`sender.rs` / `receiver.rs` /
//! `session.rs` 的传输路由在真实回环 `TLS + yamux` 双节点上真跑。
//!
//! - 「单文件」与「含零字节文件及空子目录的目录」两类源都让**双方**走到 `StateChanged{PeerSaved}`，
//!   接收端逐条 `ItemSaved`，落盘字节与源一致、空目录建成、接收目录零 `.part` 残留；
//! - 目标已有同名文件 / 目录时得到 `name (n)`，既有条目绝不被覆盖；
//! - 发送端出站记录含 `TransferReq` / `FileOffer` / `FileEnd` 控制帧与 `31 B` `GYS2` `kind=2` 数据
//!   流头，全部绑定 `session_id` 与代次 `1`；
//! - 用脚本化发送端把「`FileEnd` 先于 `FileData` 流到达接收端」钉成确定性回归：接收端须把
//!   `FileEnd` 推迟到数据流读到 `EOF`，而不是判成 `file_end_before_last_chunk`。

mod support;

use TransferState::{Accepted, PeerSaved, Receiving, Syncing};
use futures::future::poll_fn;
use gridyard_net::TrustGate;
use gridyard_net::api::{PeerTarget, TransferSource, TransferUpdate};
use gridyard_net::tap::{RecordedFrame, RecordedKind};
use gridyard_net::tls;
use gridyard_proto::control::hello::{CAPS_PHASE1_ALPHA, peer_id_from_pubkey};
use gridyard_proto::control::{
    ChatRelayPolicy, ControlFrame, FileEnd, FileOffer, Hello, LinkTier, PairMethod, PairReq,
    SessionAccept, SessionOpen, TransferDone, TransferReq,
};
use gridyard_proto::data::{DEFAULT_CHUNK_SIZE, DataChunkHeader, hash_file_chunks};
use gridyard_proto::frame::{
    FLAG_LAST_CHUNK, FRAME_HEADER_LEN, Frame, FrameHeader, PROTO_VER_1_0, RawFrameHeader,
};
use gridyard_proto::json_scalar::{Hex64, SessionId};
use gridyard_proto::manifest::{ManifestCore, ManifestFile};
use gridyard_proto::msg_type::MsgType;
use gridyard_proto::state_machine::{EntryCounts, TransferState};
use gridyard_proto::stream_header::{
    RawStreamHeader, STREAM_HEADER_LEN, STREAM_MAGIC, StreamHeader, StreamKind,
};
use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;
use support::{Dir, Node, Observed};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};
use tokio_util::compat::{Compat, FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt};

/// 确定性内容（xorshift32；非密码学，只求逐字节确定且不平凡）。
fn sample_bytes(len: usize, seed: u32) -> Vec<u8> {
    let mut state = seed | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect()
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// `root` 下的全部条目（目录与文件），`/` 分隔的相对路径，逐层按名升序。
fn tree(root: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        let mut entries: Vec<_> = fs::read_dir(dir).unwrap().map(Result::unwrap).collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            out.push(
                path.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
            if path.is_dir() {
                walk(root, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out
}

/// 建连并确认双方 `TrustedMatch` + `Tier0Direct`；返回（发送端, 接收端, 发送端手里的目标）。
async fn trusted_pair(dest_dir: &Path) -> (Node, Node, PeerTarget) {
    let mut a = Node::start(1).await;
    let mut b = Node::accepting(1, dest_dir).await;
    let target = a.connect(&b).await;
    for node in [&mut a, &mut b] {
        match node.next().await {
            Observed::Open(info) => {
                assert_eq!(info.trust, TrustGate::TrustedMatch);
                assert_eq!(info.path_tier, LinkTier::Tier0Direct);
            }
            other => panic!("expected Observed::Open first, got {other:?}"),
        }
    }
    (a, b, target)
}

/// 一次传输的观测结果。
#[derive(Debug)]
struct Outcome {
    /// 新建的会话标识。
    session_id: SessionId,
    /// 发送端的全部传输更新（至停下：`PeerSaved` 或先到的别的硬终态）。
    a_updates: Vec<TransferUpdate>,
    /// 接收端的全部传输更新（至停下）。
    b_updates: Vec<TransferUpdate>,
    /// 发送端在本次传输窗口内（建连之后）发往接收端的全部出站记录。
    frames: Vec<RecordedFrame>,
    /// 接收端在同一窗口内发往发送端的全部出站记录（排障用）。
    b_frames: Vec<RecordedFrame>,
}

/// 发送一次并等**双方**的状态机停下（两边并行等待；先到别的硬终态也停下交给断言）。
async fn transfer_both_saved(
    a: &mut Node,
    b: &mut Node,
    target: PeerTarget,
    sources: Vec<TransferSource>,
) -> Outcome {
    let a_baseline = a.tap.frames_for(&b.owner.peer_id()).len();
    let b_baseline = b.tap.frames_for(&a.owner.peer_id()).len();
    let session_id = a.send_transfer(target, sources).await;
    let (a_updates, b_updates) = tokio::join!(
        a.await_state(&session_id, TransferState::PeerSaved),
        b.await_state(&session_id, TransferState::PeerSaved),
    );
    let frames = a
        .tap
        .frames_for(&b.owner.peer_id())
        .split_at(a_baseline)
        .1
        .to_vec();
    let b_frames = b
        .tap
        .frames_for(&a.owner.peer_id())
        .split_at(b_baseline)
        .1
        .to_vec();
    Outcome {
        session_id,
        a_updates,
        b_updates,
        frames,
        b_frames,
    }
}

/// 状态迁移序列（丢弃 `Progress` / `ItemSaved` / `Resumed`）。
fn states(updates: &[TransferUpdate]) -> Vec<TransferState> {
    updates
        .iter()
        .filter_map(|update| match update {
            TransferUpdate::StateChanged { state, .. } => Some(*state),
            _ => None,
        })
        .collect()
}

/// 首次进入 `state` 那一条的三段计数。
fn counts_at(updates: &[TransferUpdate], state: TransferState) -> EntryCounts {
    updates
        .iter()
        .find_map(|update| match update {
            TransferUpdate::StateChanged {
                state: seen,
                counts,
                ..
            } if *seen == state => Some(*counts),
            _ => None,
        })
        .unwrap()
}

/// 逐条 `ItemSaved` 的 `(file_index, final_name)`，按到达顺序。
fn saved_items(updates: &[TransferUpdate]) -> Vec<(u32, String)> {
    updates
        .iter()
        .filter_map(|update| match update {
            TransferUpdate::ItemSaved {
                file_index,
                final_name,
                ..
            } => Some((*file_index, final_name.clone())),
            _ => None,
        })
        .collect()
}

/// 某条目的进度字节序列（`bytes_done`）。
fn progress(updates: &[TransferUpdate], file_index: u32) -> Vec<u64> {
    updates
        .iter()
        .filter_map(|update| match update {
            TransferUpdate::Progress {
                file_index: seen,
                bytes_done,
                ..
            } if *seen == file_index => Some(*bytes_done),
            _ => None,
        })
        .collect()
}

/// 窗口内控制帧的类型序列（同一条 `Control` 流上严格按写出顺序）。
fn control_types(frames: &[RecordedFrame]) -> Vec<MsgType> {
    frames
        .iter()
        .filter_map(|frame| match &frame.kind {
            RecordedKind::Control { msg_type, .. } => Some(MsgType::try_from(*msg_type).unwrap()),
            _ => None,
        })
        .collect()
}

/// 窗口内类型为 `ty` 的控制帧（已解码，按写出顺序）。
fn control_frames(frames: &[RecordedFrame], ty: MsgType) -> Vec<ControlFrame> {
    frames
        .iter()
        .filter_map(|frame| match &frame.kind {
            RecordedKind::Control { msg_type, payload } if *msg_type == ty.to_u16() => {
                Some(ControlFrame::decode(ty, payload, &[0u8; 32]).unwrap())
            }
            _ => None,
        })
        .collect()
}

/// 窗口内类型为 `ty` 的**唯一**一条控制帧。
fn one_control(frames: &[RecordedFrame], ty: MsgType) -> ControlFrame {
    let mut found = control_frames(frames, ty);
    assert_eq!(found.len(), 1, "exactly one {ty} expected");
    found.pop().unwrap()
}

/// 窗口内全部出站流头的原始字节；每条都必须恰为 `31 B` 且以 `GYS2` 开头。
fn stream_headers(frames: &[RecordedFrame]) -> Vec<Vec<u8>> {
    frames
        .iter()
        .filter_map(|frame| match &frame.kind {
            RecordedKind::StreamHeader(bytes) => {
                assert_eq!(
                    bytes.len(),
                    STREAM_HEADER_LEN,
                    "stream header must be {STREAM_HEADER_LEN} B"
                );
                assert_eq!(&bytes[..4], &STREAM_MAGIC, "stream header magic");
                Some(bytes.clone())
            }
            _ => None,
        })
        .collect()
}

/// 断言流头是绑定 `(session_id, generation)` 的 `FileData` 流头（协商版本 `0x0200`）。
fn assert_file_data_header(bytes: &[u8], session_id: &SessionId, generation: u64) {
    assert_eq!(u16::from_be_bytes([bytes[4], bytes[5]]), PROTO_VER_1_0);
    assert_eq!(bytes[6], StreamKind::FileData.to_u8());
    assert_eq!(&bytes[7..23], session_id.as_bytes());
    let raw: [u8; 8] = bytes[23..31].try_into().unwrap();
    assert_eq!(u64::from_be_bytes(raw), generation);
}

/// 窗口内 `DataChunk` 摘要 `(file_index, uncompressed_offset, uncompressed_len, flags)`。
fn data_chunks(frames: &[RecordedFrame]) -> Vec<(u32, u64, u32, u16)> {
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

/// 断言窗口内每条传输会话级控制帧都绑定 `(session_id, 1)`（规格 `01` §3 一致性 (b)）。
fn assert_control_bound(frames: &[RecordedFrame], session_id: &SessionId) {
    for frame in frames {
        let RecordedKind::Control { msg_type, payload } = &frame.kind else {
            continue;
        };
        let Ok(ty) = MsgType::try_from(*msg_type) else {
            continue;
        };
        if !ty.is_transfer_frame() {
            continue;
        }
        let decoded = ControlFrame::decode(ty, payload, &[0u8; 32]).unwrap();
        assert_eq!(decoded.transfer_binding(), Some((*session_id, 1)), "{ty}");
    }
}

/// 出站记录的可读摘要（排障用，仅进断言消息）：`Ctl(类型[ 细节])`、`Hdr(kind=…)`、
/// `Chunk(条目@偏移+长度)`；细节只取否定帧的错误码 / 原因与条目序号，不含任何路径。
fn wire_summary(frames: &[RecordedFrame]) -> String {
    frames
        .iter()
        .map(|frame| match &frame.kind {
            RecordedKind::Control { msg_type, payload } => {
                let name = match MsgType::try_from(*msg_type) {
                    Ok(ty) => ty.as_str().to_owned(),
                    Err(_) => format!("0x{msg_type:04x}"),
                };
                let detail = match MsgType::try_from(*msg_type)
                    .ok()
                    .and_then(|ty| ControlFrame::decode(ty, payload, &[0u8; 32]).ok())
                {
                    Some(ControlFrame::FileOffer(offer)) => format!(" idx={}", offer.file_index),
                    Some(ControlFrame::FileEnd(end)) => {
                        format!(" idx={} chunks={}", end.file_index, end.chunk_count)
                    }
                    Some(ControlFrame::FileVerifyAck(ack)) => {
                        format!(" idx={} verified={}", ack.file_index, ack.verified)
                    }
                    Some(ControlFrame::FileFailed(failed)) => format!(
                        " idx={} code={:?} reason={:?}",
                        failed.file_index, failed.error_code, failed.reason
                    ),
                    Some(ControlFrame::Error(error)) => {
                        format!(" code={:?} detail={:?}", error.error_code, error.detail)
                    }
                    Some(ControlFrame::TransferDoneAck(ack)) => format!(" ok={}", ack.ok),
                    _ => String::new(),
                };
                format!("Ctl({name}{detail})")
            }
            RecordedKind::StreamHeader(bytes) => format!("Hdr(kind={})", bytes[6]),
            RecordedKind::DataChunk {
                file_index,
                uncompressed_offset,
                uncompressed_len,
                ..
            } => format!("Chunk({file_index}@{uncompressed_offset}+{uncompressed_len})"),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// 双方四阶段状态序列与三段计数：每个文件 `Receiving → Syncing → Accepted`、每个空目录
/// `Syncing → Accepted`，条目严格串行（文件全部在空目录之前），最后 ④ 进 `PeerSaved`。
fn assert_both_saved(outcome: &Outcome, files: usize, dirs: usize, expected_saved: u64) {
    let mut expected = vec![Accepted, Accepted];
    for _ in 0..files {
        expected.extend_from_slice(&[Receiving, Syncing, Accepted]);
    }
    for _ in 0..dirs {
        expected.extend_from_slice(&[Syncing, Accepted]);
    }
    expected.extend_from_slice(&[Syncing, PeerSaved]);
    assert_eq!(
        states(&outcome.a_updates),
        expected,
        "sender states\nreceiver states: {:?}\nsender wire:   {}\nreceiver wire: {}",
        states(&outcome.b_updates),
        wire_summary(&outcome.frames),
        wire_summary(&outcome.b_frames)
    );
    assert_eq!(
        states(&outcome.b_updates),
        expected,
        "receiver states\nsender wire:   {}\nreceiver wire: {}",
        wire_summary(&outcome.frames),
        wire_summary(&outcome.b_frames)
    );
    let counts = EntryCounts {
        saved: expected_saved,
        failed: 0,
        incomplete: 0,
    };
    assert_eq!(counts_at(&outcome.a_updates, PeerSaved), counts);
    assert_eq!(counts_at(&outcome.b_updates, PeerSaved), counts);
    // `ItemSaved` 只在接收端发布成功后发出；发送端只以 `FileVerifyAck` 推进状态。
    assert!(
        saved_items(&outcome.a_updates).is_empty(),
        "sender must not emit ItemSaved: {:?}",
        saved_items(&outcome.a_updates)
    );
}

// ---- 脚本化发送端：逐帧可控地对节点说话 -----------------------------------------------
//
// 节点对节点的传输里，数据流与控制流是 `yamux` 上两条独立的流，谁先被对端的连接任务处理取决于
// 任务调度与 `HashMap` 迭代顺序，无法在双节点夹具里钉死。这里用一个脚本化发送端（`TLS RPK +
// yamux` 客户端）把帧序写死，给「`FileEnd` 先于 `FileData` 流到达」做确定性回归。

/// 脚本化发送端手里一条 `yamux` 流的 tokio 读写视图。
type Wire = Compat<yamux::Stream>;

/// 脚本化发送端：以 `yamux` 客户端身份持有一条到节点的连接，帧序完全由测试逐帧控制。
struct ScriptedPeer {
    /// 请求开一条出站流（驱动任务内执行 `poll_new_outbound`）。
    open_tx: mpsc::Sender<oneshot::Sender<Wire>>,
    /// 节点开出的入站流，按建立顺序。
    inbound: mpsc::Receiver<Wire>,
}

/// 连接级流头的 `session_id`（恒为零）。
const NO_SESSION: SessionId = SessionId::from_bytes([0u8; 16]);

impl ScriptedPeer {
    /// 以 `yamux` 客户端包装一条已完成 `TLS RPK` 握手的流。
    ///
    /// 持有 `yamux::Connection` 的驱动任务在后台持续收发；两端通道都关闭后它自行退出。
    async fn connect(stream: tls::RpkStream<tokio::net::TcpStream>) -> Self {
        let (open_tx, mut open_rx) = mpsc::channel::<oneshot::Sender<Wire>>(4);
        let (inbound_tx, inbound) = mpsc::channel::<Wire>(16);
        tokio::spawn(async move {
            let mut connection = yamux::Connection::new(
                stream.compat(),
                yamux::Config::default(),
                yamux::Mode::Client,
            );
            enum Step {
                Open(Option<oneshot::Sender<Wire>>),
                Inbound(Option<Result<yamux::Stream, yamux::ConnectionError>>),
            }
            loop {
                let step = tokio::select! {
                    request = open_rx.recv() => Step::Open(request),
                    inbound = poll_fn(|cx| connection.poll_next_inbound(cx)) => Step::Inbound(inbound),
                };
                match step {
                    Step::Open(Some(reply)) => {
                        let opened = poll_fn(|cx| connection.poll_new_outbound(cx)).await;
                        match opened {
                            Ok(stream) => {
                                let _ = reply.send(stream.compat());
                            }
                            Err(_) => break,
                        }
                    }
                    Step::Open(None) => break,
                    Step::Inbound(Some(Ok(stream))) => {
                        if inbound_tx.send(stream.compat()).await.is_err() {
                            break;
                        }
                    }
                    Step::Inbound(_) => break,
                }
            }
        });
        Self { open_tx, inbound }
    }

    /// 开一条出站流：`31 B` 流头必须是该流的第一批字节。
    async fn open(&self, header: StreamHeader) -> Wire {
        let (reply, response) = oneshot::channel();
        self.open_tx.send(reply).await.unwrap();
        let mut stream = response.await.unwrap();
        put(&mut stream, &header.encode()).await;
        stream
    }

    /// 下一条由节点开出的入站流。
    async fn inbound(&mut self) -> Wire {
        tokio::time::timeout(Duration::from_secs(3), self.inbound.recv())
            .await
            .unwrap()
            .expect("node must open a stream")
    }
}

async fn put(stream: &mut Wire, bytes: &[u8]) {
    stream.write_all(bytes).await.unwrap();
}

async fn take(stream: &mut Wire, len: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; len];
    stream.read_exact(&mut bytes).await.unwrap();
    bytes
}

/// 写出一帧（帧头按协商值 `0x0200` 编码）。
async fn send_frame(stream: &mut Wire, msg_type: MsgType, flags: u16, payload: &[u8]) {
    put(
        stream,
        &Frame::encode(PROTO_VER_1_0, msg_type, flags, payload).unwrap(),
    )
    .await;
}

/// 写出一帧控制帧。
async fn send_control(stream: &mut Wire, frame: &ControlFrame) {
    let payload = frame.to_payload().unwrap();
    send_frame(stream, frame.msg_type(), 0, &payload).await;
}

/// 读出一帧并返回 `(类型, 载荷)`：帧头按协商值六步校验，`Len` 先检后读。
async fn read_frame(stream: &mut Wire) -> (MsgType, Vec<u8>) {
    let head: [u8; FRAME_HEADER_LEN] = take(stream, FRAME_HEADER_LEN).await.try_into().unwrap();
    let header = FrameHeader::validate(&RawFrameHeader::decode_exact(head), PROTO_VER_1_0).unwrap();
    (header.msg_type, take(stream, header.len as usize).await)
}

/// 读出一帧控制帧（`node_pubkey` 供 `Hello` 核对 `RPK`）。
async fn read_control(stream: &mut Wire, node_pubkey: &[u8; 32]) -> ControlFrame {
    let (msg_type, payload) = read_frame(stream).await;
    ControlFrame::decode(msg_type, &payload, node_pubkey).unwrap()
}

/// 读出一条流头并断言其绑定。
async fn read_stream_header(
    stream: &mut Wire,
    kind: StreamKind,
    session_id: &SessionId,
    generation: u64,
) {
    let raw = RawStreamHeader::decode(&take(stream, STREAM_HEADER_LEN).await).unwrap();
    assert_eq!(raw.ver, PROTO_VER_1_0);
    assert_eq!(raw.kind, kind.to_u8());
    assert_eq!(raw.session_id, *session_id);
    assert_eq!(raw.generation, generation);
}

/// 已与节点完成 `Hello` / `SessionOpen{generation: 1}` 握手的脚本化发送端。
struct ScriptedLink {
    /// 发送端。
    peer: ScriptedPeer,
    /// 发送端的控制流（`Kind=Control`、`conn_gen=1`），全部传输帧都写在它上面。
    control: Wire,
    /// 节点回帧所用的控制流（`SessionAccept` 之后新开的那条）。
    node_control: Wire,
    /// 节点的 Ed25519 公钥（取自其 `Hello` 应答）。
    node_pubkey: [u8; 32],
    /// 脚本化发送端自己的标识。
    peer_id: Hex64,
}

/// 连上 `node` 并完成握手：节点在 `SessionAccept` 时换一条新的控制流，此后回帧都在它上面。
async fn scripted_link(node: &Node) -> ScriptedLink {
    let (signing, pubkey) = tls::ephemeral_identity().unwrap();
    let own_id = peer_id_from_pubkey(&pubkey);
    let tcp = tokio::net::TcpStream::connect(SocketAddr::from((
        Ipv4Addr::LOCALHOST,
        node.owner.local_addr().port(),
    )))
    .await
    .unwrap();
    // 钉扎不是本用例的对象（`tls` 单测已覆盖）：回环上不钉扎对端公钥，身份经 `Hello` 核对。
    let stream = tls::connect(tcp, &signing, pubkey, None, LinkTier::Tier0Direct, None)
        .await
        .unwrap();
    let mut peer = ScriptedPeer::connect(stream).await;

    let mut control = peer
        .open(StreamHeader::connection(
            PROTO_VER_1_0,
            StreamKind::Control,
            1,
        ))
        .await;
    let device_name = "scripted-sender".to_owned();
    send_control(
        &mut control,
        &ControlFrame::Hello(Hello {
            proto_ver: PROTO_VER_1_0,
            peer_id: own_id,
            pubkey: Hex64::from_bytes(pubkey),
            device_name: device_name.clone(),
            tcp_port: 0,
            ipv6_addrs: vec![],
            is_reply: false,
            caps_bitmask: CAPS_PHASE1_ALPHA,
            quic_port: None,
        }),
    )
    .await;

    // 节点的 `Hello(is_reply=true)` 走它自己开的第一条控制流。
    let mut hello_stream = peer.inbound().await;
    read_stream_header(&mut hello_stream, StreamKind::Control, &NO_SESSION, 1).await;
    let (msg_type, payload) = read_frame(&mut hello_stream).await;
    assert_eq!(msg_type, MsgType::Hello);
    let reply: Hello = serde_json::from_slice(&payload).unwrap();
    assert!(reply.is_reply);
    assert_eq!(reply.peer_id, node.owner.peer_id());
    let node_pubkey = *reply.pubkey.as_bytes();

    send_control(
        &mut control,
        &ControlFrame::SessionOpen(SessionOpen {
            generation: 1,
            peer_id: own_id,
            device_name,
            path_tier: LinkTier::Tier0Direct,
            chat_relay_policy: ChatRelayPolicy::Forbid,
        }),
    )
    .await;
    let mut node_control = peer.inbound().await;
    read_stream_header(&mut node_control, StreamKind::Control, &NO_SESSION, 1).await;
    assert_eq!(
        read_control(&mut node_control, &node_pubkey).await,
        ControlFrame::SessionAccept(SessionAccept {
            generation: 1,
            chat_relay_policy: ChatRelayPolicy::Forbid,
        })
    );
    ScriptedLink {
        peer,
        control,
        node_control,
        node_pubkey,
        peer_id: own_id,
    }
}

/// 等节点把下一条观察报成 `Observed::Pair`；沿途的传输更新收集进 `seen`。
///
/// `PairReq` 与前面的帧写在同一条控制流上，节点按序处理，所以看到 `Pair` 即说明它已经处理完
/// 之前写在该流上的全部帧——一个只用合法帧、不靠睡眠的栅栏。
async fn await_pair_barrier(node: &mut Node, seen: &mut Vec<TransferUpdate>) {
    let reached = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match node.observed.recv().await {
                Some(Observed::Pair) => break,
                Some(Observed::Transfer(update)) => seen.push(update),
                Some(Observed::Closed(error)) => panic!("connection closed: {error:?}"),
                Some(_) => {}
                None => panic!("event receiver closed before the PairReq barrier"),
            }
        }
    })
    .await;
    assert!(reached.is_ok(), "node never reported the PairReq barrier");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn single_file_reaches_peer_saved_on_both_ends_over_t0() {
    let src = Dir::new();
    let dst = Dir::new();
    // `1 MiB + 4 KiB`：按默认块长 `1 MiB` 切成两块，末块带 `LAST_CHUNK`。
    let body = sample_bytes(DEFAULT_CHUNK_SIZE as usize + 4096, 0x5EED);
    let source = src.0.join("report.bin");
    write(&source, &body);
    let (mut a, mut b, target) = trusted_pair(&dst.0).await;

    let outcome = transfer_both_saved(
        &mut a,
        &mut b,
        target,
        vec![TransferSource::File { path: source }],
    )
    .await;
    a.shutdown().await;
    b.shutdown().await;

    // 状态：① 打开 / ② 受理各一次 `Accepted`，③ 一条目，④ `PeerSaved`。
    assert_both_saved(&outcome, 1, 0, 1);

    // 接收端逐条 `ItemSaved` 与进度；落盘字节与源一致；接收目录零 `.part` 残留。
    assert_eq!(
        saved_items(&outcome.b_updates),
        vec![(0, "report.bin".to_owned())]
    );
    assert_eq!(
        progress(&outcome.b_updates, 0),
        vec![u64::from(DEFAULT_CHUNK_SIZE), body.len() as u64]
    );
    assert_eq!(fs::read(dst.0.join("report.bin")).unwrap(), body);
    assert_eq!(tree(&dst.0), vec!["report.bin".to_owned()]);

    // 发送端出站：控制帧次序与会话绑定。
    let frames = &outcome.frames;
    let session_id = &outcome.session_id;
    assert_eq!(
        control_types(frames),
        vec![
            MsgType::TransferReq,
            MsgType::FileOffer,
            MsgType::FileEnd,
            MsgType::TransferDone
        ]
    );
    assert_control_bound(frames, session_id);
    let ControlFrame::TransferReq(request) = one_control(frames, MsgType::TransferReq) else {
        panic!("TransferReq expected");
    };
    assert_eq!(
        (request.session_id, request.transfer_generation),
        (*session_id, 1)
    );
    assert!(!request.is_directory);
    assert_eq!(request.root_name, "report.bin");
    assert_eq!(request.total_files, 1);
    assert_eq!(request.total_bytes, body.len() as u64);
    request.validate_manifest().unwrap();
    let ControlFrame::FileOffer(offer) = one_control(frames, MsgType::FileOffer) else {
        panic!("FileOffer expected");
    };
    assert_eq!(offer.file_index, 0);
    assert_eq!(offer.rel_path, "report.bin");
    assert_eq!(offer.size, body.len() as u64);
    assert_eq!(offer.chunk_size, DEFAULT_CHUNK_SIZE);
    assert_eq!(offer.blake3_root, request.files[0].blake3_root);
    let ControlFrame::FileEnd(end) = one_control(frames, MsgType::FileEnd) else {
        panic!("FileEnd expected");
    };
    assert_eq!((end.file_index, end.chunk_count), (0, 2));

    // `31 B` `GYS2` `kind=2` 数据流头绑定 `session_id` 与代次 `1`。
    let headers = stream_headers(frames);
    assert_eq!(headers.len(), 1, "one FileData stream per non-empty file");
    assert_file_data_header(&headers[0], session_id, 1);
    // 数据块：偏移连续，末块 `LAST_CHUNK`，直连不压缩。
    assert_eq!(
        data_chunks(frames),
        vec![
            (0, 0, DEFAULT_CHUNK_SIZE, 0),
            (0, u64::from(DEFAULT_CHUNK_SIZE), 4096, FLAG_LAST_CHUNK)
        ]
    );
}

/// 「含零字节文件及空子目录的目录」夹具：`bundle/empty.bin`（`0 B`）、`bundle/note.txt`、`bundle/inner/`（空）。
fn bundle_fixture(src: &Path) -> (PathBuf, &'static [u8]) {
    let note: &'static [u8] = "GridYard 目录传输：零字节文件与空子目录\n".as_bytes();
    let root = src.join("bundle");
    write(&root.join("empty.bin"), b"");
    write(&root.join("note.txt"), note);
    fs::create_dir(root.join("inner")).unwrap();
    (root, note)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn directory_with_zero_byte_file_and_empty_subdir_reaches_peer_saved() {
    let src = Dir::new();
    let dst = Dir::new();
    let (root, note) = bundle_fixture(&src.0);
    let (mut a, mut b, target) = trusted_pair(&dst.0).await;

    let outcome = transfer_both_saved(
        &mut a,
        &mut b,
        target,
        vec![TransferSource::Directory { path: root.clone() }],
    )
    .await;
    a.shutdown().await;
    b.shutdown().await;

    // 文件按 `rel_path` 排序得索引 0 / 1，空目录排在其后得索引 2。
    assert_both_saved(&outcome, 2, 1, 3);

    // 接收端逐条 `ItemSaved`：两个文件与一个空目录各一条，按条目序。
    assert_eq!(
        saved_items(&outcome.b_updates),
        vec![
            (0, "empty.bin".to_owned()),
            (1, "note.txt".to_owned()),
            (2, "inner".to_owned()),
        ]
    );
    // 零字节文件零进度事件；`note.txt` 一块到齐。
    assert!(progress(&outcome.b_updates, 0).is_empty());
    assert_eq!(progress(&outcome.b_updates, 1), vec![note.len() as u64]);
    // 落盘：字节与源一致、空目录建成、接收目录恰为这几项（零 `.part` / `.part.meta` 残留）。
    assert_eq!(fs::read(dst.0.join("bundle/empty.bin")).unwrap(), b"");
    assert_eq!(fs::read(dst.0.join("bundle/note.txt")).unwrap(), note);
    assert!(dst.0.join("bundle/inner").is_dir());
    assert_eq!(
        tree(&dst.0),
        vec![
            "bundle",
            "bundle/empty.bin",
            "bundle/inner",
            "bundle/note.txt"
        ]
    );

    // 发送端出站：文件严格串行，空目录在全部文件之后，最后 `TransferDone`。
    let frames = &outcome.frames;
    let session_id = &outcome.session_id;
    assert_eq!(
        control_types(frames),
        vec![
            MsgType::TransferReq,
            MsgType::FileOffer,
            MsgType::FileEnd,
            MsgType::FileOffer,
            MsgType::FileEnd,
            MsgType::EmptyDirOffer,
            MsgType::TransferDone
        ]
    );
    assert_control_bound(frames, session_id);
    let ControlFrame::TransferReq(request) = one_control(frames, MsgType::TransferReq) else {
        panic!("TransferReq expected");
    };
    assert!(request.is_directory);
    assert_eq!(request.root_name, "bundle");
    assert_eq!(request.total_files, 2);
    assert_eq!(request.total_bytes, note.len() as u64);
    assert_eq!(
        request
            .files
            .iter()
            .map(|file| (file.index, file.rel_path.as_str(), file.size))
            .collect::<Vec<_>>(),
        vec![
            (0, "bundle/empty.bin", 0),
            (1, "bundle/note.txt", note.len() as u64)
        ]
    );
    // 零字节文件 `blake3_root = BLAKE3(空输入)`（规格 `01` §13 `empty_file`）。
    assert_eq!(
        request.files[0].blake3_root.to_hex_string(),
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
    );
    assert_eq!(
        request
            .empty_dirs
            .iter()
            .map(|dir| (dir.index, dir.rel_path.as_str()))
            .collect::<Vec<_>>(),
        vec![(2, "bundle/inner")]
    );
    request.validate_manifest().unwrap();
    let offers = control_frames(frames, MsgType::FileOffer);
    assert_eq!(offers.len(), 2);
    for (offer, manifest) in offers.iter().zip(&request.files) {
        let ControlFrame::FileOffer(offer) = offer else {
            panic!("FileOffer expected");
        };
        assert_eq!(offer.file_index, manifest.index);
        assert_eq!(offer.rel_path, manifest.rel_path);
        assert_eq!(offer.size, manifest.size);
        assert_eq!(offer.blake3_root, manifest.blake3_root);
        assert_eq!(offer.chunk_size, manifest.chunk_size);
    }
    let ends = control_frames(frames, MsgType::FileEnd);
    assert_eq!(ends.len(), 2);
    for (end, manifest) in ends.iter().zip(&request.files) {
        let ControlFrame::FileEnd(end) = end else {
            panic!("FileEnd expected");
        };
        assert_eq!(end.file_index, manifest.index);
        assert_eq!(end.chunk_count, if manifest.size == 0 { 0 } else { 1 });
    }
    let ControlFrame::EmptyDirOffer(empty) = one_control(frames, MsgType::EmptyDirOffer) else {
        panic!("EmptyDirOffer expected");
    };
    assert_eq!(
        (empty.file_index, empty.rel_path.as_str()),
        (2, "bundle/inner")
    );

    // 只有承载数据的文件才开 `FileData` 流：恰一条，绑定 `session_id` 与代次 `1`。
    let headers = stream_headers(frames);
    assert_eq!(headers.len(), 1);
    assert_file_data_header(&headers[0], session_id, 1);
    // 零字节文件与空目录零数据块。
    assert_eq!(
        data_chunks(frames),
        vec![(1, 0, note.len() as u32, FLAG_LAST_CHUNK)]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn occupied_target_names_yield_name_n_and_are_never_overwritten() {
    let src = Dir::new();
    let dst = Dir::new();
    let (root, note) = bundle_fixture(&src.0);
    let (mut a, mut b, target) = trusted_pair(&dst.0).await;

    // 第一次：名字照旧落盘。
    let first = transfer_both_saved(
        &mut a,
        &mut b,
        target.clone(),
        vec![TransferSource::Directory { path: root.clone() }],
    )
    .await;
    // 同一连接、新 `session_id`（代次仍为 `1`），再发一次同样的内容到同一目录。
    let second = transfer_both_saved(
        &mut a,
        &mut b,
        target,
        vec![TransferSource::Directory { path: root.clone() }],
    )
    .await;
    let (first_session, second_session) = (first.session_id, second.session_id);
    a.shutdown().await;
    b.shutdown().await;

    assert_ne!(first_session, second_session, "每次传输独立 session_id");
    assert_both_saved(&first, 2, 1, 3);
    assert_both_saved(&second, 2, 1, 3);
    // 第二次：同名文件保留扩展名避让（`empty (1).bin` / `note (1).txt`），同名空目录 `inner (1)`。
    assert_eq!(
        saved_items(&first.b_updates),
        vec![
            (0, "empty.bin".to_owned()),
            (1, "note.txt".to_owned()),
            (2, "inner".to_owned()),
        ]
    );
    assert_eq!(
        saved_items(&second.b_updates),
        vec![
            (0, "empty (1).bin".to_owned()),
            (1, "note (1).txt".to_owned()),
            (2, "inner (1)".to_owned()),
        ]
    );
    // 第一次落盘的条目原样保留（零覆盖），接收目录恰为两次的并集；两次的副本字节都与源一致。
    assert_eq!(
        tree(&dst.0),
        vec![
            "bundle",
            "bundle/empty (1).bin",
            "bundle/empty.bin",
            "bundle/inner",
            "bundle/inner (1)",
            "bundle/note (1).txt",
            "bundle/note.txt"
        ]
    );
    for name in ["empty.bin", "empty (1).bin"] {
        assert_eq!(fs::read(dst.0.join("bundle").join(name)).unwrap(), b"");
    }
    for name in ["note.txt", "note (1).txt"] {
        assert_eq!(fs::read(dst.0.join("bundle").join(name)).unwrap(), note);
    }
    for name in ["inner", "inner (1)"] {
        assert!(dst.0.join("bundle").join(name).is_dir());
    }
    // 第二次传输的出站帧与数据流头绑定的是新的 `session_id`（代次仍是 `1`）。
    assert_eq!(control_types(&second.frames), control_types(&first.frames));
    assert_control_bound(&second.frames, &second_session);
    let headers = stream_headers(&second.frames);
    assert_eq!(headers.len(), 1);
    assert_file_data_header(&headers[0], &second_session, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn file_end_arriving_before_the_data_stream_is_deferred_until_drained() {
    let dst = Dir::new();
    let mut node = Node::accepting(1, dst.0.clone()).await;
    let mut link = scripted_link(&node).await;

    let session_id = SessionId::from_bytes([0xE7; 16]);
    let body = sample_bytes(4096, 0x1A7E);
    let (blake3_root, chunk_hashes) = hash_file_chunks(&body, DEFAULT_CHUNK_SIZE).unwrap();
    assert_eq!(chunk_hashes.len(), 1);
    let manifest_file = ManifestFile {
        index: 0,
        rel_path: "late.bin".to_owned(),
        size: body.len() as u64,
        blake3_root,
        chunk_size: DEFAULT_CHUNK_SIZE,
    };
    let request = TransferReq {
        session_id,
        transfer_generation: 1,
        manifest_id: ManifestCore {
            is_directory: false,
            root_name: "late.bin".to_owned(),
            empty_dirs: vec![],
            total_files: 1,
            total_bytes: body.len() as u64,
            files: vec![manifest_file.clone()],
        }
        .manifest_id()
        .unwrap(),
        is_directory: false,
        root_name: "late.bin".to_owned(),
        empty_dirs: vec![],
        total_files: 1,
        total_bytes: body.len() as u64,
        files: vec![manifest_file],
    };
    request.validate_manifest().unwrap();

    // ① 打开传输会话，等节点本地确认（受理前不发业务帧，与真实发送端一致）。
    send_control(&mut link.control, &ControlFrame::TransferReq(request)).await;
    let ControlFrame::TransferRsp(response) =
        read_control(&mut link.node_control, &link.node_pubkey).await
    else {
        panic!("TransferRsp expected");
    };
    assert!(response.accepted);
    assert_eq!(
        (response.session_id, response.transfer_generation),
        (session_id, 1)
    );
    assert!(response.resume_offsets.is_empty());

    // ② `FileOffer` 与 ③ `FileEnd`：一条数据流都还没开，`FileEnd` 就已经在线上。
    send_control(
        &mut link.control,
        &ControlFrame::FileOffer(FileOffer {
            session_id,
            transfer_generation: 1,
            file_index: 0,
            rel_path: "late.bin".to_owned(),
            size: body.len() as u64,
            blake3_root,
            chunk_size: DEFAULT_CHUNK_SIZE,
        }),
    )
    .await;
    send_control(
        &mut link.control,
        &ControlFrame::FileEnd(FileEnd {
            session_id,
            transfer_generation: 1,
            file_index: 0,
            chunk_count: 1,
        }),
    )
    .await;
    // ④ 栅栏：同一条控制流上再发一帧 `PairReq`；看到 `Pair` 即说明节点已按序处理完 `FileEnd`。
    send_control(
        &mut link.control,
        &ControlFrame::PairReq(PairReq {
            method: PairMethod::Sas6,
            peer_id: link.peer_id,
            spake2_msg: None,
            key_confirm_mac: None,
        }),
    )
    .await;
    let mut seen = Vec::new();
    await_pair_barrier(&mut node, &mut seen).await;
    // 数据流尚未开出：会话停在 `Receiving`——`FileEnd` 被推迟，既没进 `Syncing`，更没被判成
    // `file_end_before_last_chunk`；接收目录里还没有任何已发布条目。
    let held = states(&seen);
    assert!(held.contains(&Receiving), "{held:?}");
    assert!(
        held.iter()
            .all(|state| !state.is_terminal() && *state != Syncing),
        "FileEnd must be held while the file's data stream is still outstanding: {held:?}"
    );
    assert!(saved_items(&seen).is_empty());
    assert!(!dst.0.join("late.bin").exists());

    // ⑤ 这才开数据流：`31 B` 流头绑定 `(session_id, 1)`，唯一一块带 `LAST_CHUNK`，随即 `FIN`。
    let mut data = link
        .peer
        .open(StreamHeader::file_data(PROTO_VER_1_0, session_id, 1))
        .await;
    let mut payload = DataChunkHeader {
        file_index: 0,
        uncompressed_offset: 0,
        uncompressed_len: body.len() as u32,
        chunk_blake3: chunk_hashes[0],
    }
    .encode()
    .to_vec();
    payload.extend_from_slice(&body);
    send_frame(&mut data, MsgType::DataChunk, FLAG_LAST_CHUNK, &payload).await;
    data.shutdown().await.unwrap();

    // ⑥ 数据流读到 `EOF` 后才放行 `FileEnd`：无覆盖发布，然后 `FileVerifyAck(verified=true)`。
    let ControlFrame::FileVerifyAck(ack) =
        read_control(&mut link.node_control, &link.node_pubkey).await
    else {
        panic!("FileVerifyAck expected");
    };
    assert!(ack.verified);
    assert_eq!(
        (ack.session_id, ack.transfer_generation, ack.file_index),
        (session_id, 1, 0)
    );

    // ⑦ 阶段④：唯一「对端已保存」终点。
    send_control(
        &mut link.control,
        &ControlFrame::TransferDone(TransferDone {
            session_id,
            transfer_generation: 1,
        }),
    )
    .await;
    let ControlFrame::TransferDoneAck(done) =
        read_control(&mut link.node_control, &link.node_pubkey).await
    else {
        panic!("TransferDoneAck expected");
    };
    assert!(done.ok);
    seen.extend(node.await_state(&session_id, PeerSaved).await);
    node.shutdown().await;

    assert_eq!(
        states(&seen),
        vec![
            Accepted, Accepted, Receiving, Syncing, Accepted, Syncing, PeerSaved
        ]
    );
    assert_eq!(
        counts_at(&seen, PeerSaved),
        EntryCounts {
            saved: 1,
            failed: 0,
            incomplete: 0
        }
    );
    assert_eq!(saved_items(&seen), vec![(0, "late.bin".to_owned())]);
    assert_eq!(fs::read(dst.0.join("late.bin")).unwrap(), body);
    assert_eq!(tree(&dst.0), vec!["late.bin".to_owned()]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn invalid_manifest_is_rejected_immediately_without_transfer_offered() {
    let dst = Dir::new();
    let mut node = Node::accepting(1, dst.0.clone()).await;
    let mut link = scripted_link(&node).await;

    let session_id = SessionId::from_bytes([0xE8; 16]);
    let body = sample_bytes(64, 0x2B7E);
    let (blake3_root, _) = hash_file_chunks(&body, DEFAULT_CHUNK_SIZE).unwrap();
    let manifest_file = ManifestFile {
        index: 0,
        rel_path: "../escape.bin".to_owned(),
        size: body.len() as u64,
        blake3_root,
        chunk_size: DEFAULT_CHUNK_SIZE,
    };
    let manifest_id = ManifestCore {
        is_directory: false,
        root_name: "../escape.bin".to_owned(),
        empty_dirs: vec![],
        total_files: 1,
        total_bytes: body.len() as u64,
        files: vec![manifest_file.clone()],
    }
    .manifest_id()
    .unwrap_or_else(|_| Hex64::from_bytes([0x11; 32]));
    let request = TransferReq {
        session_id,
        transfer_generation: 1,
        manifest_id,
        is_directory: false,
        root_name: "../escape.bin".to_owned(),
        empty_dirs: vec![],
        total_files: 1,
        total_bytes: body.len() as u64,
        files: vec![manifest_file],
    };
    assert!(request.validate_manifest().is_err());

    send_control(&mut link.control, &ControlFrame::TransferReq(request)).await;
    let ControlFrame::TransferRsp(response) =
        read_control(&mut link.node_control, &link.node_pubkey).await
    else {
        panic!("immediate TransferRsp expected for invalid manifest");
    };
    assert!(!response.accepted);
    assert_eq!(
        response.error_code,
        Some(gridyard_proto::error_code::ErrorCode::UnsafePath)
    );
    assert_eq!(
        (response.session_id, response.transfer_generation),
        (session_id, 1)
    );
    assert!(response.resume_offsets.is_empty());

    let mut saw_offer = false;
    let mut saw_rejected = false;
    tokio::time::timeout(Duration::from_secs(2), async {
        while !saw_rejected {
            match node.next().await {
                Observed::Offer => saw_offer = true,
                Observed::Transfer(TransferUpdate::StateChanged {
                    session_id: sid,
                    state: TransferState::Rejected,
                    ..
                }) if sid == session_id => saw_rejected = true,
                _ => {}
            }
        }
    })
    .await
    .expect("receiver must reach Rejected state");
    assert!(
        !saw_offer,
        "invalid manifest must never emit TransferOffered"
    );
    assert!(
        !matches!(
            tokio::time::timeout(Duration::from_millis(80), node.observed.recv()).await,
            Ok(Some(Observed::Offer))
        ),
        "invalid manifest must not emit a late TransferOffered"
    );
    node.shutdown().await;
    assert!(
        tree(&dst.0).is_empty(),
        "invalid manifest must leave zero files or .part"
    );
}
