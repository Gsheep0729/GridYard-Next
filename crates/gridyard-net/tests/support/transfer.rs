// SPDX-License-Identifier: MIT OR Apache-2.0
//! 双节点文件传输用例的共用辅助（每个集成测试二进制各自编译一份）。
//!
//! 语义与 `transfer_t0.rs` 里的同名私有函数一致（那里是首次端到端冒烟的私有副本；本模块供失败路径
//! 用例复用，不改既有测试文件）：真实回环 `TLS + yamux` 双节点、双方 `TrustedMatch` + `Tier0Direct`，
//! 并行等待两侧状态机停下，再从两侧出站记录、事件序列、文件系统与审计账本逐项比对。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gridyard_net::TrustGate;
use gridyard_net::api::{PeerTarget, TransferSource, TransferUpdate};
use gridyard_net::audit;
use gridyard_net::tap::{RecordedFrame, RecordedKind};
use gridyard_proto::control::{ControlFrame, LinkTier};
use gridyard_proto::json_scalar::SessionId;
use gridyard_proto::msg_type::MsgType;
use gridyard_proto::state_machine::{EntryCounts, TransferState};
use gridyard_proto::stream_header::{STREAM_HEADER_LEN, STREAM_MAGIC};

use super::{Node, Observed};

/// 规格 `01` §6 / §10 / §11 要求 `.part` / `.part.meta` 在 `500 ms` 内清理。
pub const CLEANUP_DEADLINE: Duration = Duration::from_millis(500);
/// 等发送端数据块记录到齐的总体上限（见 [`transfer_until`]）。
const TAIL_DEADLINE: Duration = Duration::from_secs(5);

/// 确定性内容（xorshift32；非密码学，只求逐字节确定且不平凡）。
pub fn sample_bytes(len: usize, seed: u32) -> Vec<u8> {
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

pub fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// `root` 下的全部条目（目录与文件），`/` 分隔的相对路径，逐层按名升序。
pub fn tree(root: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(read) = fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = read.map(Result::unwrap).collect();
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

/// 暂存残留的检查范围：接收目录树（`.part` 落在目标文件所在目录）与接收端节点的
/// `staging/part-meta/`（`.part.meta` 快照）。
#[derive(Debug, Clone)]
pub struct StagingDirs {
    dest_root: PathBuf,
    meta_dir: PathBuf,
}

impl StagingDirs {
    /// 接收端 `receiver` 把文件收进 `dest_root` 时的检查范围。
    pub fn of(receiver: &Node, dest_root: impl Into<PathBuf>) -> Self {
        Self {
            dest_root: dest_root.into(),
            meta_dir: receiver.app_data_dir().join("staging/part-meta"),
        }
    }

    /// 尚未清理的暂存残留：接收目录树内名字含 `.part.` 的条目（`create_staging` 生成的
    /// `<目标名>.part.<32 hex>`），以及 `staging/part-meta/` 下的任何条目（`.part.meta` 快照或其
    /// `.tmp` 临时文件）。没有在传条目时两者都应为空。
    pub fn artifacts(&self) -> Vec<String> {
        let mut out: Vec<String> = tree(&self.dest_root)
            .into_iter()
            .filter(|rel| rel.rsplit('/').next().unwrap_or(rel).contains(".part."))
            .map(|rel| format!("dest:{rel}"))
            .collect();
        if let Ok(entries) = fs::read_dir(&self.meta_dir) {
            out.extend(
                entries
                    .flatten()
                    .map(|entry| format!("meta:{}", entry.file_name().to_string_lossy())),
            );
        }
        out.sort();
        out
    }

    /// 等暂存残留全部消失并返回自 `since` 起的耗时；超过 [`CLEANUP_DEADLINE`] 仍有残留则返回残留清单。
    ///
    /// 删除 `.part` / `.part.meta` 与发出终态事件是并行的两件事（前者由接收端任务或其派生的阻塞任务
    /// 做，后者由连接任务发出），所以看到终态之后还要有界地等一等，不能在终态的那一刻就断言目录为空。
    pub async fn await_gone(&self, since: Instant) -> Result<Duration, Vec<String>> {
        let wait = tokio::time::sleep(CLEANUP_DEADLINE);
        tokio::pin!(wait);
        loop {
            let leftovers = self.artifacts();
            if leftovers.is_empty() {
                return Ok(since.elapsed());
            }
            tokio::select! {
                biased;
                _ = &mut wait => return Err(leftovers),
                _ = tokio::time::sleep(Duration::from_millis(2)) => {}
            }
        }
    }
}

/// 建连并确认双方 `TrustedMatch` + `Tier0Direct`；返回（发送端, 接收端, 发送端手里的目标）。
pub async fn trusted_pair(dest_dir: &Path) -> (Node, Node, PeerTarget) {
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
pub struct Outcome {
    /// 新建的会话标识。
    pub session_id: SessionId,
    /// 发送端的全部传输更新（至停下：目标状态或先到的别的硬终态）。
    pub a_updates: Vec<TransferUpdate>,
    /// 接收端的全部传输更新（至停下）。
    pub b_updates: Vec<TransferUpdate>,
    /// 双方报出终态之后暂存残留消失的耗时；超时则为残留清单。
    pub cleanup: Result<Duration, Vec<String>>,
    /// 传输窗口内接收端连接上被接受的数据块数（审计连接计数 `business_delivered` 的增量：它只在
    /// 数据块通过状态机装配后才递增）。
    pub accepted_on_receiver: u64,
    /// 传输窗口内发送端连接上被接受的数据块数（同上；发送端不收数据块）。
    pub accepted_on_sender: u64,
    /// 发送端在本次传输窗口内（建连之后）发往接收端的全部出站记录。
    pub frames: Vec<RecordedFrame>,
    /// 接收端在同一窗口内发往发送端的全部出站记录。
    pub b_frames: Vec<RecordedFrame>,
}

/// 审计连接计数里一条连接的对端标识形态：`peer:<前 8 位 hex>`。
pub fn audit_peer_prefix(node: &Node) -> String {
    format!("peer:{}", &node.owner.peer_id().to_hex_string()[..8])
}

fn accepted_chunks(peer_prefix: &str) -> u64 {
    audit::link_counters_for(peer_prefix).business_delivered
}

/// 取线上快照之前，发送端窗口里必须已经有这么多记录（下限；此后还可能到的帧由各用例的断言自行处理）。
#[derive(Debug, Clone, Copy)]
pub struct Tail {
    /// 控制帧记录数下限（`TransferReq` / `FileOffer` / `FileEnd` / …）。
    pub sender_control: usize,
    /// 数据块记录数下限。
    pub sender_chunks: usize,
}

/// 发送一次并等**双方**的状态机停下（两边并行等待；先到别的硬终态也停下交给断言），随后：
///
/// 1. 从双方都报出终态那一刻起，有界等待暂存残留消失（[`StagingDirs::await_gone`]）；
/// 2. 等发送端窗口里的记录数达到 [`Tail`] 的下限后再取线上快照。
///
/// 关于第 2 步为什么只等发送端、而且按下限等：状态事件由连接任务发出，而帧由各流的专属写出任务
/// 异步落笔，看到终态的那一刻线上记录未必已齐。但本夹具里大部分帧是有因果保证的——
///
/// - 接收端窗口里的帧不用等：发送端的终态由接收端发来的帧驱动（`FileFailed` / `TransferDoneAck`），
///   那一帧在写上线之前就已经进了接收端的记录，所以发送端一报终态它必然在；
/// - 发送端的 `TransferReq` / `FileOffer` 与数据流头、数据块分属不同任务落笔，彼此没有先后保证，
///   所以对控制帧数与数据块数各设一个下限。按下限等（而不是「等一会儿看记录还涨不涨」）是与调度
///   无关的条件：到不了下限就是产品没发，超时后照常返回，由断言连同线上摘要报错。
pub async fn transfer_until(
    a: &mut Node,
    b: &mut Node,
    target: PeerTarget,
    sources: Vec<TransferSource>,
    wanted: TransferState,
    staging: &StagingDirs,
    tail: Tail,
) -> Outcome {
    let a_baseline = a.tap.frames_for(&b.owner.peer_id()).len();
    let b_baseline = b.tap.frames_for(&a.owner.peer_id()).len();
    let a_prefix = audit_peer_prefix(a);
    let b_prefix = audit_peer_prefix(b);
    let b_accepted_before = accepted_chunks(&a_prefix);
    let a_accepted_before = accepted_chunks(&b_prefix);
    let session_id = a.send_transfer(target, sources).await;
    let (a_updates, b_updates) = tokio::join!(
        a.await_state(&session_id, wanted),
        b.await_state(&session_id, wanted),
    );
    let stopped = Instant::now();
    let cleanup = staging.await_gone(stopped).await;
    let frames = sender_window(a, &b.owner.peer_id(), a_baseline, tail).await;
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
        cleanup,
        accepted_on_receiver: accepted_chunks(&a_prefix) - b_accepted_before,
        accepted_on_sender: accepted_chunks(&b_prefix) - a_accepted_before,
        frames,
        b_frames,
    }
}

/// 发送端发往 `peer` 的出站记录窗口（自 `baseline` 起）；等到窗口内的控制帧与数据块记录数都不低于
/// [`Tail`] 的下限才返回，超过 [`TAIL_DEADLINE`] 则带着现有记录返回。
async fn sender_window(
    a: &Node,
    peer: &gridyard_net::PeerId,
    baseline: usize,
    tail: Tail,
) -> Vec<RecordedFrame> {
    let deadline = tokio::time::sleep(TAIL_DEADLINE);
    tokio::pin!(deadline);
    loop {
        let window = a.tap.frames_for(peer).split_at(baseline).1.to_vec();
        let control = window
            .iter()
            .filter(|frame| matches!(frame.kind, RecordedKind::Control { .. }))
            .count();
        let chunks = window
            .iter()
            .filter(|frame| matches!(frame.kind, RecordedKind::DataChunk { .. }))
            .count();
        if control >= tail.sender_control && chunks >= tail.sender_chunks {
            return window;
        }
        tokio::select! {
            biased;
            _ = &mut deadline => return window,
            _ = tokio::time::sleep(Duration::from_millis(2)) => {}
        }
    }
}

/// 状态迁移序列（丢弃 `Progress` / `ItemSaved` / `Resumed`）。
pub fn states(updates: &[TransferUpdate]) -> Vec<TransferState> {
    updates
        .iter()
        .filter_map(|update| match update {
            TransferUpdate::StateChanged { state, .. } => Some(*state),
            _ => None,
        })
        .collect()
}

/// 首次进入 `state` 那一条的三段计数。
pub fn counts_at(updates: &[TransferUpdate], state: TransferState) -> EntryCounts {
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
pub fn saved_items(updates: &[TransferUpdate]) -> Vec<(u32, String)> {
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
pub fn progress(updates: &[TransferUpdate], file_index: u32) -> Vec<u64> {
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

fn try_decode_control(msg_type: u16, payload: &[u8]) -> Option<ControlFrame> {
    ControlFrame::decode(MsgType::try_from(msg_type).ok()?, payload, &[0u8; 32]).ok()
}

fn decode_control(msg_type: u16, payload: &[u8]) -> ControlFrame {
    try_decode_control(msg_type, payload).unwrap()
}

/// 窗口内控制帧的类型序列（同一条 `Control` 流上严格按写出顺序）。
pub fn control_types(frames: &[RecordedFrame]) -> Vec<MsgType> {
    frames
        .iter()
        .filter_map(|frame| match &frame.kind {
            RecordedKind::Control { msg_type, .. } => Some(MsgType::try_from(*msg_type).unwrap()),
            _ => None,
        })
        .collect()
}

/// 窗口内类型为 `ty` 的控制帧（已解码，按写出顺序）。
pub fn control_frames(frames: &[RecordedFrame], ty: MsgType) -> Vec<ControlFrame> {
    frames
        .iter()
        .filter_map(|frame| match &frame.kind {
            RecordedKind::Control { msg_type, payload } if *msg_type == ty.to_u16() => {
                Some(decode_control(*msg_type, payload))
            }
            _ => None,
        })
        .collect()
}

/// 窗口内类型为 `ty` 的**唯一**一条控制帧。
pub fn one_control(frames: &[RecordedFrame], ty: MsgType) -> ControlFrame {
    let mut found = control_frames(frames, ty);
    assert_eq!(found.len(), 1, "exactly one {ty} expected");
    found.pop().unwrap()
}

/// 窗口内类型为 `ty` 的控制帧各自点名的条目序号，按写出顺序（不点名条目的帧记为 `u32::MAX`）。
pub fn control_indices(frames: &[RecordedFrame], ty: MsgType) -> Vec<u32> {
    control_frames(frames, ty)
        .iter()
        .map(|frame| match frame {
            ControlFrame::FileOffer(offer) => offer.file_index,
            ControlFrame::EmptyDirOffer(offer) => offer.file_index,
            ControlFrame::FileEnd(end) => end.file_index,
            ControlFrame::FileVerifyAck(ack) => ack.file_index,
            ControlFrame::FileFailed(failed) => failed.file_index,
            _ => u32::MAX,
        })
        .collect()
}

/// 窗口内 `DataChunk` 摘要 `(file_index, uncompressed_offset, uncompressed_len)`，按写出顺序。
pub fn data_chunks(frames: &[RecordedFrame]) -> Vec<(u32, u64, u32)> {
    frames
        .iter()
        .filter_map(|frame| match &frame.kind {
            RecordedKind::DataChunk {
                file_index,
                uncompressed_offset,
                uncompressed_len,
                ..
            } => Some((*file_index, *uncompressed_offset, *uncompressed_len)),
            _ => None,
        })
        .collect()
}

/// 窗口内全部出站流头的 `kind`（每条流头都必须恰为 `31 B` 且以 `GYS2` 开头），按写出顺序。
pub fn stream_header_kinds(frames: &[RecordedFrame]) -> Vec<u8> {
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
                Some(bytes[6])
            }
            _ => None,
        })
        .collect()
}

/// 断言窗口内每条传输会话级控制帧都绑定 `(session_id, 1)`（规格 `01` §3 一致性 (b)）。
pub fn assert_control_bound(frames: &[RecordedFrame], session_id: &SessionId) {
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
        let decoded = decode_control(*msg_type, payload);
        assert_eq!(decoded.transfer_binding(), Some((*session_id, 1)), "{ty}");
    }
}

/// 出站记录的可读摘要（仅进断言消息）：`Ctl(类型[ 细节])`、`Hdr(kind=…)`、`Chunk(条目@偏移+长度)`；
/// 细节只取否定帧的错误码 / 原因与条目序号，不含任何路径。
pub fn wire_summary(frames: &[RecordedFrame]) -> String {
    frames
        .iter()
        .map(|frame| match &frame.kind {
            RecordedKind::Control { msg_type, payload } => {
                let name = match MsgType::try_from(*msg_type) {
                    Ok(ty) => ty.as_str().to_owned(),
                    Err(_) => format!("0x{msg_type:04x}"),
                };
                let detail = match try_decode_control(*msg_type, payload) {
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
