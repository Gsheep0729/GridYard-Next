// SPDX-License-Identifier: MIT OR Apache-2.0
//! 连接级会话任务（规格 `01` §3 / §5 / §8 / §12）：`Hello` 协商、连接级代次、信任闸门、
//! 流头 / 帧闸门与传输路由。
//!
//! 每条 `TLS` 连接对应一个 [`Link`] 任务，独占该连接的连接级可变状态（协商值、`conn_gen`、
//! 信任裁决、`RelayChatGuard` 与在途会话路由表）；节点级异步表共享传输 `SessionRegistry` 与续传事实，
//! 锁只包住无 I/O 的状态机操作，不跨 `.await` 持有。
//!
//! # 次序
//!
//! 1. `TLS` 握手完成后立即以 `AuthorizePeer` 向组合根索取信任裁决（≤ `5 s`，超时按 `NotPaired`）；
//! 2. 发起方在首条 `Control` 流上发 `Hello`，应答方回 `Hello(is_reply=true)`；双方 `Hello` 完成前不收发
//!    其他帧，且 `Hello.pubkey` 必须等于 `TLS RPK` 公钥，否则 `ProtocolViolation` 断连；
//! 3. 发起方 `SessionOpen{generation}` → 应答方 `ConnGenRegistry::observe_open` → `SessionAccept`；
//!    `≤ 已见最高` 则回 `Error{NonMonotonicGeneration, detail: 已见最高}` 并断连；
//! 4. 握手与裁决都完成后向节点报告就绪（`HubMsg::LinkReady`）。
//!
//! # 闸门
//!
//! - 未获 `TrustedMatch` 前，入站只放行 `Hello` / `SessionOpen` / `SessionAccept` / `PairReq` / `PairRsp`
//!   （及连接级 `Error`，它只会导致断连）；其余业务帧与 `FileData` / `Chat` / `Probe` 流头丢弃并计数。
//!   `TrustedMismatch` / `StoreCorrupt` 立即断开。
//! - 入站流头按 R1–R5 校验；`StaleGeneration` / `TerminalSession` 静默丢弃，`UnsupportedVersion` /
//!   `BadFrameHeader` 断连，`InvalidMsgType` / `ProtocolViolation` / `ChatRelayForbidden` 只重置该流
//!   （本 `yamux` 版本无公开 `RST`：以 `FIN` 关闭本端半流并停止读取实现对端写入侧失效）。
//! - 帧头违约（`FrameReader` 置流失同步）一律断连：失败关闭严于「仅关闭受影响流」。
//! - `FileData` 流在会话进入 `Receiving` 前被闸门暂缓轮询（背压由 `yamux` 窗口承担），消除控制流与
//!   数据流的跨流到达顺序问题；`FileEnd` 被推迟到该会话的数据流全部读到 `EOF` 后才输入状态机。
//!   数据流与控制流是两条独立的 `yamux` 流，`FileEnd` 也可能先于 `FileData` 流头被本任务处理：只要
//!   `size > 0` 的 `FileOffer` 已受理，数据流即视为在途，`FileEnd` 同样推迟到流头登记并读到 `EOF`。
//! - 迟到旧连接（`conn_gen` 小于该对端最新值）的事件一律丢弃并计数（`StaleGeneration`）。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::Instant;

use gridyard_proto::control::hello::{CAPS_PHASE1_ALPHA, CAPS_RELAY_CHAT, peer_id_from_pubkey};
use gridyard_proto::control::{
    ChatAck, ChatAckStatus, ChatMsg, ChatRelayPolicy, ControlFrame, ControlMessage, ErrorFrame,
    Hello, HelloNegotiation, LinkTier, PathClass, SessionAccept, SessionOpen,
};
use gridyard_proto::data::{DATA_CHUNK_HEADER_LEN, DataChunkHeader, RawDataChunk};
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::frame::{Frame, PROTO_VER_1_0};
use gridyard_proto::gate::FrameGate;
use gridyard_proto::generation::SessionRegistry;
use gridyard_proto::json_scalar::SessionId;
use gridyard_proto::msg_type::MsgType;
use gridyard_proto::state_machine::{Applied, TransferState};
use gridyard_proto::stream_header::{
    RawStreamHeader, StreamBinding, StreamContext, StreamHeader, StreamKind,
};
use gridyard_proto::{ProtoError, chat_guard::RelayChatGuard};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::api::{
    ConnectionInfo, NetEvent, PairFrame, PeerId, RelayChatSnapshot, RelayChatState, SasExporter,
    TrustGate,
};
use crate::counters::LinkCounterCell;
use crate::error::NetError;
use crate::link::{
    InboundStream, LinkOpener, OutFrame, StreamEvent, StreamPoll, StreamSet, StreamWriter,
};
use crate::node::{HubMsg, NodeCtx, PeerCell};
use crate::tap::TapContext;
use crate::tls::TransportStream;
use crate::transfer;
use crate::util::peer_prefix;

/// 控制帧写出队列深度。
pub(crate) const CONTROL_QUEUE: usize = 256;
/// 入站流队列深度。
const INBOUND_QUEUE: usize = 16;
/// 传输任务入站队列深度。
const TRANSFER_QUEUE: usize = 4;
/// 信任裁决等待上限（超时按 `NotPaired{Untrusted}`）。
pub(crate) const TRUST_REPLY_TIMEOUT: Duration = Duration::from_secs(5);
/// 聊天回执等待上限。
const CHAT_ACK_TIMEOUT: Duration = Duration::from_secs(30);
/// 聊天落库回执等待上限（超时按未送达，不回 `ChatAck`）。
const CHAT_DELIVER_REPLY_TIMEOUT: Duration = Duration::from_secs(120);
/// `FileEnd` 等待数据流排空的上限。
const FILE_END_DRAIN_TIMEOUT: Duration = Duration::from_secs(15);
/// 入站聊天 `msg_id` 去重表容量。
const SEEN_CHAT_IDS: usize = 4_096;

/// 组合根 / 节点发给连接任务的控制消息。
pub(crate) enum LinkCmd {
    /// 节点发起的本地断连：先有界排空已入队/已确认帧并执行 `yamux::Connection::poll_close`，再拆除连接。
    GracefulClose {
        /// 优雅关闭完成回执。
        done: oneshot::Sender<()>,
    },
    /// 重新索取信任裁决（`RefreshTrust`）。回执携带本次裁决结论或裁决失败原因，
    /// 供调用方确认「刷新是否真正完成」，不得以命令入队即回成功。
    Reauthorize {
        /// 裁决回执：`Ok(TrustGate)` 为本次信任闸门结论；`Err` 为裁决未完成（超时/通道关闭）。
        reply: oneshot::Sender<Result<TrustGate, NetError>>,
    },
    /// 信任裁决任务的有界回执。
    TrustVerdict(TrustGate),
    /// 在控制流上写出一帧（传输会话级帧会先输入本地登记表）。
    SendControl(ControlFrame),
    /// Cancel or fail an active/interrupted local session, also notifying its local worker.
    StopTransfer { frame: ControlFrame },
    /// 在控制流上写一帧，并在整帧写完后回执（用于拒绝后断开等有序终止）。
    SendControlConfirmed {
        /// 控制帧。
        frame: ControlFrame,
        /// 完整写出回执。
        reply: oneshot::Sender<Result<(), NetError>>,
    },
    /// 宿主经已授权的直连控制流投递不透明中继票据。
    SendRelayInvite {
        invite: gridyard_proto::control::RelayInvite,
        reply: oneshot::Sender<Result<(), NetError>>,
    },
    /// 登记一个本地发起（发送端角色）的传输会话。
    AttachTransfer {
        /// 会话标识。
        session_id: SessionId,
        /// 入站 sink。
        sink: mpsc::Sender<TransferInbound>,
    },
    /// 注销传输会话。
    DetachTransfer {
        /// 会话标识。
        session_id: SessionId,
    },
    /// 打开一条绑定 `(session_id, transfer_generation)` 的 `FileData` 出站流。
    OpenData {
        /// 会话标识。
        session_id: SessionId,
        /// 回执写句柄。
        reply: oneshot::Sender<Result<StreamWriter, NetError>>,
    },
    /// 仅更新当前代、受信中继连接的本端意愿。
    SetRelayChatPolicy {
        conn_gen: u64,
        allow: bool,
        reply: oneshot::Sender<Result<RelayChatSnapshot, NetError>>,
    },
    /// 打开 Chat 流发送一条消息并等待回执。
    OpenChat {
        /// 消息。
        message: ChatMsg,
        relay_revision: Option<u64>,
        /// 回执 `msg_id`。
        reply: oneshot::Sender<Result<String, NetError>>,
    },
    /// 回执使用独立 Chat 流：仍有自己的 31 B 流头，并复用统一出站记录/写入路径。
    ChatAck {
        policy_revision: u64,
        /// 回执。
        ack: ChatAck,
    },
    /// 发送端回放一块续传前缀，并把结果返回给接收端任务。
    ReplayChunk {
        /// 会话标识。
        session_id: SessionId,
        /// 块子头。
        header: DataChunkHeader,
        /// 明文块。
        plaintext: Vec<u8>,
        /// 文件总长度。
        file_size: u64,
        /// 回执。
        reply: oneshot::Sender<Result<(), NetError>>,
    },
    /// 接收端已创建 `.part`，放行对应 `FileData` 流的轮询。
    ReleaseData {
        /// 会话标识。
        session_id: SessionId,
    },
}

/// 连接端角色。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// 主动拨号的一端。
    Initiator,
    /// 接受 TCP 的一端。
    Responder,
}

/// 传输任务从连接任务接收的事件。
#[derive(Debug)]
pub(crate) enum TransferInbound {
    /// 已通过控制帧闸门的控制帧。
    Frame(ControlFrame),
    /// 已解压并通过块哈希 / 连续性校验的数据块。
    Chunk {
        /// 块子头。
        header: DataChunkHeader,
        /// 明文。
        plaintext: Vec<u8>,
    },
    /// 当前条目或会话的协议违约。
    Violation {
        /// 若能定位到条目则带出条目序号。
        file_index: Option<u32>,
        /// 脱敏错误。
        error: NetError,
    },
    /// 连接关闭。
    LinkGone {
        /// 关闭原因。
        error: NetError,
    },
}

/// 发送端附着连接的最小能力集合。
pub(crate) struct TransferLink {
    /// 连接命令队列。
    pub cmd_tx: mpsc::Sender<LinkCmd>,
    /// 对端标识。
    pub peer_id: PeerId,
    /// 当前路径层级。
    pub path_tier: LinkTier,
}

/// 传输任务与连接任务之间的有界端口。
pub(crate) struct TransferPort {
    cmd_tx: mpsc::Sender<LinkCmd>,
    /// 入站事件。
    pub inbound: mpsc::Receiver<TransferInbound>,
    /// 会话标识。
    pub session_id: SessionId,
    /// 传输代次。
    pub generation: u64,
    /// 对端标识。
    pub peer_id: PeerId,
    /// 路径层级。
    pub path_tier: LinkTier,
}

impl TransferPort {
    /// 为本地发送端或入站接收端附着一条连接级传输路由。
    pub(crate) async fn attach(
        link: &TransferLink,
        session_id: SessionId,
        generation: u64,
    ) -> Result<Self, NetError> {
        let (sink, inbound) = mpsc::channel(TRANSFER_QUEUE);
        link.cmd_tx
            .send(LinkCmd::AttachTransfer { session_id, sink })
            .await
            .map_err(|_| {
                NetError::new(
                    ErrorCode::PeerDisconnected,
                    "link_command_queue_unavailable",
                )
            })?;
        Ok(Self {
            cmd_tx: link.cmd_tx.clone(),
            inbound,
            session_id,
            generation,
            peer_id: link.peer_id,
            path_tier: link.path_tier,
        })
    }

    /// 接收一个连接事件；队列关闭时返回显式断链事件。
    pub(crate) async fn recv(&mut self) -> TransferInbound {
        self.inbound
            .recv()
            .await
            .unwrap_or_else(|| TransferInbound::LinkGone {
                error: NetError::new(ErrorCode::PeerDisconnected, "transfer_queue_closed"),
            })
    }

    /// 发送传输控制帧。
    pub(crate) async fn send_control(&self, frame: ControlFrame) -> Result<(), NetError> {
        self.cmd_tx
            .send(LinkCmd::SendControl(frame))
            .await
            .map_err(|_| {
                NetError::new(
                    ErrorCode::PeerDisconnected,
                    "link_command_queue_unavailable",
                )
            })
    }

    /// 打开 `FileData` 流。
    pub(crate) async fn open_data(&self) -> Result<StreamWriter, NetError> {
        let (reply, response) = oneshot::channel();
        self.cmd_tx
            .send(LinkCmd::OpenData {
                session_id: self.session_id,
                reply,
            })
            .await
            .map_err(|_| {
                NetError::new(
                    ErrorCode::PeerDisconnected,
                    "link_command_queue_unavailable",
                )
            })?;
        response
            .await
            .map_err(|_| NetError::new(ErrorCode::PeerDisconnected, "open_data_reply_dropped"))?
    }

    /// 注销路由。
    pub(crate) async fn detach(&self) {
        let _ = self
            .cmd_tx
            .send(LinkCmd::DetachTransfer {
                session_id: self.session_id,
            })
            .await;
    }

    /// 把本地回放的块输入连接状态机。
    pub(crate) async fn replay_chunk(
        &self,
        header: DataChunkHeader,
        plaintext: Vec<u8>,
        file_size: u64,
    ) -> Result<(), NetError> {
        let (reply, response) = oneshot::channel();
        self.cmd_tx
            .send(LinkCmd::ReplayChunk {
                session_id: self.session_id,
                header,
                plaintext,
                file_size,
                reply,
            })
            .await
            .map_err(|_| {
                NetError::new(
                    ErrorCode::PeerDisconnected,
                    "link_command_queue_unavailable",
                )
            })?;
        response
            .await
            .map_err(|_| NetError::new(ErrorCode::PeerDisconnected, "replay_chunk_reply_dropped"))?
    }

    /// 放行当前会话的数据流轮询。
    pub(crate) async fn release_data(&self) {
        let _ = self
            .cmd_tx
            .send(LinkCmd::ReleaseData {
                session_id: self.session_id,
            })
            .await;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HelloStage {
    Awaiting,
    Sent,
    Complete,
}

#[derive(Debug, Clone, Copy)]
struct StreamMeta {
    binding: StreamBinding,
}

struct TransferRoute {
    sink: mpsc::Sender<TransferInbound>,
    generation: u64,
}

struct PendingFileEnd {
    frame: ControlFrame,
    since: Instant,
}

/// 一条已完成 TLS/RPK 握手的连接级任务。
pub(crate) struct Link {
    ctx: Arc<NodeCtx>,
    cancel: CancellationToken,
    link_id: u64,
    role: Role,
    cmd_tx: mpsc::Sender<LinkCmd>,
    cmd_rx: mpsc::Receiver<LinkCmd>,
    opener: LinkOpener,
    graceful: Option<crate::link::GracefulCloseHandle>,
    inbound_rx: mpsc::Receiver<yamux::Stream>,
    streams: StreamSet,
    stream_meta: HashMap<u64, StreamMeta>,
    next_stream_id: u64,
    first_control_id: Option<u64>,
    control: Option<StreamWriter>,
    hello: Option<Hello>,
    hello_stage: HelloStage,
    negotiated_ver: u16,
    local_caps: u32,
    relay_chat_capable: bool,
    peer_device_name: String,
    conn_gen: Option<u64>,
    proposed_gen: u64,
    session_done: bool,
    trust: TrustGate,
    trust_ready: bool,
    trusted_established: bool,
    chat_guard: RelayChatGuard,
    local_chat_policy: ChatRelayPolicy,
    peer_chat_policy: ChatRelayPolicy,
    policy_control_stream: Option<u64>,
    policy_revision: u64,
    sessions: Arc<tokio::sync::Mutex<SessionRegistry>>,
    transfers: HashMap<SessionId, TransferRoute>,
    data_streams: HashMap<SessionId, Vec<u64>>,
    pending_file_end: HashMap<SessionId, PendingFileEnd>,
    released: HashSet<SessionId>,
    /// 已受理 `size > 0` 的 `FileOffer`、但其 `FileData` 流头尚未登记的会话：数据流在途，`FileEnd` 须推迟。
    expecting_data: HashSet<SessionId>,
    chat_pending: HashMap<String, oneshot::Sender<ChatAckStatus>>,
    seen_chat_ids: HashSet<String>,
    seen_chat_order: VecDeque<String>,
    counters: Arc<LinkCounterCell>,
    peer_cell: Arc<PeerCell>,
    close_error: Option<NetError>,
    ready: bool,
    peer_pubkey: [u8; 32],
    peer_id: PeerId,
    path_tier: LinkTier,
    direct_endpoint: Option<std::net::SocketAddr>,
    exporter: [u8; 32],
}

impl Link {
    /// 仅已完成握手、当前受信且尚未被替换的连接可以使用聊天流。
    fn current_chat_generation(&self, binding: Option<u64>) -> bool {
        self.ready && self.trusted() && self.peer_cell.is_active_binding(self.conn_gen, binding)
    }

    async fn write_chat_ack(&mut self, ack: ChatAck) -> Result<(), NetError> {
        self.chat_guard
            .check_open_chat_stream()
            .map_err(|e| NetError::from_proto(&e))?;
        if !self.current_chat_generation(self.conn_gen) {
            return Ok(());
        }
        self.seen_chat_ids.insert(ack.msg_id.clone());
        self.seen_chat_order.push_back(ack.msg_id.clone());
        if self.seen_chat_order.len() > SEEN_CHAT_IDS
            && let Some(old) = self.seen_chat_order.pop_front()
        {
            self.seen_chat_ids.remove(&old);
        }
        let header =
            StreamHeader::connection(self.frame_ver(), StreamKind::Chat, self.outbound_gen());
        let writer = self.opener.open(header).await?;
        writer
            .send(OutFrame {
                msg_type: MsgType::ChatAck,
                flags: 0,
                payload: ack.to_payload()?,
            })
            .await
    }

    async fn on_chat_msg(&mut self, _stream_id: u64, message: ChatMsg) -> Result<(), NetError> {
        let msg_id = message.msg_id.clone();
        if self.seen_chat_ids.contains(&msg_id) {
            return self
                .write_chat_ack(ChatAck {
                    msg_id,
                    status: ChatAckStatus::Duplicate,
                })
                .await;
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        let policy_revision = self.policy_revision;
        self.emit(NetEvent::ChatReceived {
            conn_gen: self.outbound_gen(),
            policy_revision,
            peer_id: self.peer_id,
            message,
            reply: reply_tx,
        })
        .await;
        let cancel = self.cancel.clone();
        let cmd = self.cmd_tx.clone();
        self.ctx.tracker.spawn(async move {
            let status = tokio::select! {
                biased;
                _ = cancel.cancelled() => return,
                result = tokio::time::timeout(CHAT_DELIVER_REPLY_TIMEOUT, reply_rx) => result.ok().and_then(Result::ok),
            };
            if let Some(status) = status {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {},
                    _ = cmd.send(LinkCmd::ChatAck { policy_revision, ack: ChatAck { msg_id, status } }) => {},
                }
            }
        });
        Ok(())
    }

    // ---- 命令与收尾 ---------------------------------------------------------

    async fn handle_cmd(&mut self, cmd: LinkCmd) -> Result<(), NetError> {
        match cmd {
            LinkCmd::GracefulClose { done } => {
                // 丢弃控制写句柄让专属写任务写完并 flush/shutdown，再触发 yamux poll_close 有界送出。
                drop(self.control.take());
                if let Some(graceful) = self.graceful.take() {
                    graceful.trigger.cancel();
                    let cancel = self.cancel.clone();
                    tokio::select! {
                        biased;
                        _ = cancel.cancelled() => {},
                        _ = tokio::time::timeout(
                            crate::link::GRACEFUL_CLOSE_TIMEOUT + Duration::from_millis(100),
                            graceful.done,
                        ) => {},
                    }
                }
                self.cancel.cancel();
                let _ = done.send(());
                Ok(())
            }
            LinkCmd::Reauthorize { reply } => {
                self.request_trust(Some(reply));
                Ok(())
            }
            LinkCmd::TrustVerdict(trust) => {
                self.apply_trust(trust).await;
                Ok(())
            }
            LinkCmd::SendControl(control) => self.send_control_out(control).await,
            LinkCmd::StopTransfer { frame } => {
                let Some((session_id, generation)) = frame.transfer_binding() else {
                    return Ok(());
                };
                let terminal = self.sessions.lock().await.is_terminal(&session_id);
                if terminal {
                    // NodeActor already finalized an interrupted session with no live route.
                    self.write_control_confirmed(&frame).await?;
                } else {
                    self.send_control_out(frame.clone()).await?;
                }
                self.route_transfer_in(&session_id, generation, TransferInbound::Frame(frame))
                    .await;
                Ok(())
            }
            LinkCmd::SendControlConfirmed { frame, reply } => {
                let result = self.send_control_confirmed(&frame).await;
                let _ = reply.send(result);
                Ok(())
            }
            LinkCmd::SendRelayInvite { invite, reply } => {
                let result = if !self.trusted() {
                    Err(NetError::new(ErrorCode::TrustRequired, "Untrusted"))
                } else if !self.ready || self.path_tier != LinkTier::Tier0Direct {
                    Err(NetError::new(
                        ErrorCode::NoReachablePath,
                        "relay_invite_requires_direct_link",
                    ))
                } else {
                    // 票据回执用于告知宿主「两份邀请均已投递」。必须等整帧真正写出后再回执，
                    // 否则调用方（`issue_relay_invites`）会在帧仅入队、尚未进入 yamux 写出通道前
                    // 就返回，导致紧随其后的出站断言（Oracle #6–#10 的 RelayInvite 可见性）读到空。
                    self.write_control_confirmed(&ControlFrame::RelayInvite(invite))
                        .await
                };
                let _ = reply.send(result);
                Ok(())
            }
            LinkCmd::AttachTransfer { session_id, sink } => {
                let generation = self
                    .sessions
                    .lock()
                    .await
                    .active_generation(&session_id)
                    .unwrap_or(0);
                self.transfers
                    .insert(session_id, TransferRoute { sink, generation });
                Ok(())
            }
            LinkCmd::DetachTransfer { session_id } => {
                self.transfers.remove(&session_id);
                self.data_streams.remove(&session_id);
                self.pending_file_end.remove(&session_id);
                self.released.remove(&session_id);
                self.expecting_data.remove(&session_id);
                let terminal = self
                    .sessions
                    .lock()
                    .await
                    .state(&session_id)
                    .is_some_and(TransferState::is_terminal);
                if terminal {
                    self.ctx.clear_transfer_resume(&session_id).await;
                }
                Ok(())
            }
            LinkCmd::OpenData { session_id, reply } => {
                let generation = self.sessions.lock().await.active_generation(&session_id);
                let outcome = match generation {
                    Some(generation) => {
                        let header =
                            StreamHeader::file_data(self.frame_ver(), session_id, generation);
                        self.opener.open(header).await
                    }
                    None => Err(NetError::violation("session_not_active")),
                };
                let _ = reply.send(outcome);
                Ok(())
            }
            LinkCmd::OpenChat {
                message,
                relay_revision,
                reply,
            } => self.open_chat(message, relay_revision, reply).await,
            LinkCmd::ChatAck {
                policy_revision,
                ack,
            } => {
                if self.policy_revision == policy_revision && self.chat_guard.chat_allowed() {
                    self.write_chat_ack(ack).await?;
                }
                Ok(())
            }
            LinkCmd::SetRelayChatPolicy {
                conn_gen,
                allow,
                reply,
            } => {
                let result = self.set_relay_chat_policy(conn_gen, allow).await;
                let _ = reply.send(result);
                Ok(())
            }
            LinkCmd::ReplayChunk {
                session_id,
                header,
                plaintext,
                file_size,
                reply,
            } => {
                let outcome = self
                    .replay_chunk(&session_id, &header, &plaintext, file_size)
                    .await;
                let _ = reply.send(outcome);
                Ok(())
            }
            LinkCmd::ReleaseData { session_id } => {
                self.released.insert(session_id);
                self.apply_gating(&session_id, TransferState::Receiving);
                Ok(())
            }
        }
    }

    async fn replay_chunk(
        &mut self,
        session_id: &SessionId,
        header: &DataChunkHeader,
        plaintext: &[u8],
        file_size: u64,
    ) -> Result<(), NetError> {
        let last_chunk = header
            .uncompressed_offset
            .checked_add(u64::from(header.uncompressed_len))
            .is_some_and(|end| end == file_size);
        let raw = RawDataChunk {
            header,
            compressed: false,
            last_chunk,
            body: plaintext,
        };
        let result = {
            let mut sessions = self.sessions.lock().await;
            let Some(generation) = sessions.active_generation(session_id) else {
                return Err(NetError::violation("session_not_active"));
            };
            sessions.ingest_chunk(session_id, generation, &raw)
        };
        result.map(|_| ()).map_err(|error| self.fail(&error))
    }

    /// 发送端守卫 1：中继路径且生效策略 `Forbid` 时拒开 `Chat` 流（零字节写出）。
    async fn open_chat(
        &mut self,
        message: ChatMsg,
        relay_revision: Option<u64>,
        reply: oneshot::Sender<Result<String, NetError>>,
    ) -> Result<(), NetError> {
        #[cfg(any(test, feature = "audit-guard"))]
        let mut message = message;
        if !self
            .peer_cell
            .is_active_binding(self.conn_gen, self.conn_gen)
        {
            let _ = reply.send(Err(NetError::new(
                ErrorCode::StaleGeneration,
                "stale_chat_connection",
            )));
            return Ok(());
        }
        let bypass = self.audit_bypass_open_chat();
        if !bypass && let Err(error) = self.chat_guard.check_open_chat_stream() {
            // 本地拒开不计入 rejected_relay_chat；保留草稿由组合根负责，绝不自动重试。
            let net = NetError::from_proto(&error);
            self.note("dec016_open", net.code.clone());
            let _ = reply.send(Err(net));
            return Ok(());
        }
        if !self.ready || !self.trusted() {
            let _ = reply.send(Err(NetError::new(ErrorCode::TrustRequired, "Untrusted")));
            return Ok(());
        }
        if relay_revision.is_some_and(|revision| revision != self.policy_revision) {
            let _ = reply.send(Err(NetError::new(
                ErrorCode::StaleGeneration,
                "stale_chat_policy",
            )));
            return Ok(());
        }
        #[cfg(any(test, feature = "audit-guard"))]
        if let Some(crate::audit::Fault::ChatMsgId(forced)) =
            crate::audit::take_fault("chat_msg_id")
        {
            message.msg_id = forced;
        }
        let msg_id = message.msg_id.clone();
        let header = StreamHeader::connection(
            self.frame_ver(),
            StreamKind::Chat,
            self.conn_gen.unwrap_or(self.proposed_gen),
        );
        let payload = match message.to_payload() {
            Ok(payload) => payload,
            Err(error) => {
                let net = NetError::from_proto(&error);
                let _ = reply.send(Err(net.clone()));
                self.emit(NetEvent::ChatStatus {
                    msg_id,
                    status: Err(net),
                })
                .await;
                return Ok(());
            }
        };
        let msg_type = MsgType::ChatMsg;
        #[cfg(any(test, feature = "audit-guard"))]
        let (msg_type, payload) = if matches!(
            crate::audit::take_fault("chat_ack_instead_of_msg"),
            Some(crate::audit::Fault::ChatAckInsteadOfMsg)
        ) {
            (
                MsgType::ChatAck,
                ChatAck {
                    msg_id: msg_id.clone(),
                    status: ChatAckStatus::Delivered,
                }
                .to_payload()?,
            )
        } else {
            (msg_type, payload)
        };
        let opened = self.opener.open(header).await;
        match opened {
            Ok(writer) => {
                let (ack_tx, ack_rx) = oneshot::channel();
                self.chat_pending.insert(msg_id.clone(), ack_tx);
                if let Err(error) = writer
                    .send(OutFrame {
                        msg_type,
                        flags: 0,
                        payload,
                    })
                    .await
                {
                    self.chat_pending.remove(&msg_id);
                    let _ = reply.send(Err(error.clone()));
                    self.emit(NetEvent::ChatStatus {
                        msg_id,
                        status: Err(error),
                    })
                    .await;
                    return Ok(());
                }
                drop(writer); // 发送半区结束（FIN），对端回执由独立 Chat 流送达。
                // Core 必须能在对端长时间未确认时立即处理本端撤销。保留旧 API 同步回执。
                let wait_for_delivery = if relay_revision.is_some() {
                    let _ = reply.send(Ok(msg_id.clone()));
                    None
                } else {
                    Some(reply)
                };
                let ctx = Arc::clone(&self.ctx);
                let cancel = self.cancel.clone();
                let reported = msg_id.clone();
                self.ctx.tracker.spawn(async move {
                    let outcome = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => {
                            if wait_for_delivery.is_none() {
                                ctx.emit(NetEvent::ChatStatus {
                                    msg_id: reported,
                                    status: Err(NetError::new(ErrorCode::PeerDisconnected, "chat_connection_closed")),
                                }).await;
                            }
                            return;
                        },
                        result = tokio::time::timeout(CHAT_ACK_TIMEOUT, ack_rx) => result,
                    };
                    let status = match outcome {
                        Ok(Ok(status)) => Ok(status),
                        Ok(Err(_)) => Err(NetError::io("chat_ack_waiter_dropped")),
                        Err(_) => Err(NetError::io("chat_ack_timeout")),
                    };
                    if let Some(reply) = wait_for_delivery {
                        let _ = reply.send(status.clone().map(|_| reported.clone()));
                    }
                    ctx.emit(NetEvent::ChatStatus {
                        msg_id: reported,
                        status,
                    })
                    .await;
                });
                Ok(())
            }
            Err(error) => {
                let _ = reply.send(Err(error.clone()));
                self.emit(NetEvent::ChatStatus {
                    msg_id,
                    status: Err(error),
                })
                .await;
                Ok(())
            }
        }
    }

    /// 出站传输会话级帧：先输入本地登记表（与接收侧对称），再写出。
    async fn send_control_out(&mut self, control: ControlFrame) -> Result<(), NetError> {
        let Some((session_id, generation)) = control.transfer_binding() else {
            return self.write_control(&control).await;
        };
        if !self.trusted() {
            let error = NetError::new(ErrorCode::TrustRequired, "Untrusted");
            self.push_violation(&session_id, generation, None, error)
                .await;
            return Ok(());
        }
        let confirmed_done_ack = matches!(&control, ControlFrame::TransferDoneAck(_))
            && self
                .sessions
                .lock()
                .await
                .machine(&session_id)
                .is_some_and(|machine| {
                    machine.state() == TransferState::Syncing && machine.done_seen()
                });
        let stepped = if confirmed_done_ack {
            ingest_done_ack_after_confirmed_write(
                Arc::clone(&self.sessions),
                &control,
                self.write_control_confirmed(&control),
            )
            .await?
        } else {
            let mut sessions = self.sessions.lock().await;
            match &control {
                ControlFrame::TransferReq(request) => sessions
                    .open_transfer(&session_id, generation, Some(&request.core()))
                    .map(Some),
                _ => sessions.ingest_control_frame(&control),
            }
        };
        match stepped {
            Ok(Some(applied)) => {
                if let Some(route) = self.transfers.get_mut(&session_id) {
                    route.generation = generation;
                }
                if matches!(&control, ControlFrame::FileVerifyAck(ack) if ack.verified)
                    && let Some(file_index) = file_index_of(&control)
                {
                    self.ctx.note_saved_entry(session_id, file_index).await;
                }
                self.emit_transition(&session_id, &applied, None).await;
                self.apply_gating(&session_id, applied.to);
                if confirmed_done_ack {
                    Ok(())
                } else {
                    self.write_control(&control).await
                }
            }
            Ok(None) => self.write_control(&control).await,
            Err(error) => {
                let net = self.fail(&error);
                self.push_violation(&session_id, generation, None, net)
                    .await;
                Ok(())
            }
        }
    }

    /// 每秒巡检：被推迟的 `FileEnd` 超时即按违约处置。
    async fn on_tick(&mut self) -> Result<(), NetError> {
        let expired: Vec<SessionId> = self
            .pending_file_end
            .iter()
            .filter(|(_, pending)| pending.since.elapsed() > FILE_END_DRAIN_TIMEOUT)
            .map(|(session_id, _)| *session_id)
            .collect();
        for session_id in expired {
            if let Some(pending) = self.pending_file_end.remove(&session_id) {
                let generation = pending
                    .frame
                    .transfer_binding()
                    .map(|(_, generation)| generation)
                    .unwrap_or(0);
                let error = NetError::violation("file_end_drain_timeout");
                self.push_violation(&session_id, generation, None, error)
                    .await;
            }
        }
        Ok(())
    }

    async fn finish(&mut self) {
        self.counters.mark_closed();
        let reason = self
            .close_error
            .clone()
            .unwrap_or_else(|| NetError::new(ErrorCode::PeerDisconnected, "connection_closed"));
        let routes: Vec<(SessionId, TransferRoute)> = self.transfers.drain().collect();
        for (session_id, route) in routes {
            let applied = {
                let mut sessions = self.sessions.lock().await;
                (sessions.active_generation(&session_id) == Some(route.generation))
                    .then(|| sessions.interrupt(&session_id, route.generation).ok())
                    .flatten()
            };
            if let Some(applied) = applied {
                self.ctx.mark_transfer_interrupted(session_id).await;
                self.emit_transition(&session_id, &applied, None).await;
            }
            let _ = route.sink.try_send(TransferInbound::LinkGone {
                error: reason.clone(),
            });
        }
        self.data_streams.clear();
        self.pending_file_end.clear();
        self.expecting_data.clear();
        // 未决聊天回执：丢弃 oneshot 发送端 → 等待方得到 Err → ChatStatus(Err)。
        self.chat_pending.clear();
        self.ctx
            .hub(HubMsg::LinkClosed {
                conn_gen: self.conn_gen,
                link_id: self.link_id,
                peer_id: self.peer_id,
                error: self.close_error.clone(),
            })
            .await;
    }
}

impl Link {
    /// 构造并登记一条连接任务；真正的 I/O 由节点的 `TaskTracker` 持有。
    pub(crate) fn spawn<T: TransportStream>(
        ctx: Arc<NodeCtx>,
        stream: T,
        role: Role,
        peer_cell: Arc<PeerCell>,
        scope: Option<CancellationToken>,
        direct_endpoint: Option<std::net::SocketAddr>,
    ) -> Result<(), NetError> {
        let peer_pubkey = stream.peer_pubkey();
        let peer_id = peer_id_from_pubkey(&peer_pubkey);
        let path_tier = stream.path_tier();
        let mut exporter = [0u8; 32];
        stream.export_keying_material(&mut exporter)?;
        let proposed_gen = match role {
            Role::Initiator => peer_cell.next_proposal()?,
            Role::Responder => 1,
        };
        let link_id = ctx.next_link_id();
        let cancel = scope.unwrap_or_else(|| ctx.cancel.child_token());
        if cancel.is_cancelled() {
            return Err(NetError::io("coord_stopped"));
        }
        let (cmd_tx, cmd_rx) = mpsc::channel(CONTROL_QUEUE);
        let (inbound_tx, inbound_rx) = mpsc::channel(INBOUND_QUEUE);
        let tap = TapContext {
            tap: ctx.config.outbound_tap.clone(),
            peer: peer_id,
            tier: path_tier,
        };
        let mode = match role {
            Role::Initiator => yamux::Mode::Client,
            Role::Responder => yamux::Mode::Server,
        };
        let (opener, graceful) = crate::link::spawn_yamux(
            stream,
            mode,
            cancel.clone(),
            Arc::clone(&ctx.tracker),
            inbound_tx,
            tap,
        );
        let counters = Arc::new(LinkCounterCell::new(peer_prefix(&peer_id), path_tier));
        #[cfg(any(test, feature = "audit-guard"))]
        crate::audit::register_link(&counters);
        let local_caps = CAPS_PHASE1_ALPHA | CAPS_RELAY_CHAT;
        #[cfg(any(test, feature = "audit-guard"))]
        let local_caps = if path_tier.is_relay()
            && matches!(
                crate::audit::take_fault("legacy_relay_hello"),
                Some(crate::audit::Fault::LegacyRelayHello)
            ) {
            CAPS_PHASE1_ALPHA
        } else {
            local_caps
        };
        let link = Self {
            ctx: Arc::clone(&ctx),
            cancel,
            link_id,
            role,
            cmd_tx,
            cmd_rx,
            opener,
            graceful: Some(graceful),
            inbound_rx,
            streams: StreamSet::default(),
            stream_meta: HashMap::new(),
            next_stream_id: 1,
            first_control_id: None,
            control: None,
            hello: None,
            hello_stage: HelloStage::Awaiting,
            negotiated_ver: PROTO_VER_1_0,
            local_caps,
            relay_chat_capable: false,
            peer_device_name: String::new(),
            conn_gen: None,
            proposed_gen,
            session_done: false,
            trust: TrustGate::NotPaired {
                detail: crate::api::NotPairedDetail::Untrusted,
            },
            trust_ready: false,
            trusted_established: false,
            local_chat_policy: ChatRelayPolicy::Forbid,
            peer_chat_policy: ChatRelayPolicy::Forbid,
            policy_control_stream: None,
            policy_revision: 0,
            chat_guard: RelayChatGuard::new(
                ChatRelayPolicy::Forbid,
                PathClass::from_tier(path_tier),
            ),
            sessions: Arc::clone(&ctx.sessions),
            transfers: HashMap::new(),
            data_streams: HashMap::new(),
            pending_file_end: HashMap::new(),
            released: HashSet::new(),
            expecting_data: HashSet::new(),
            chat_pending: HashMap::new(),
            seen_chat_ids: HashSet::new(),
            seen_chat_order: VecDeque::new(),
            counters,
            peer_cell,
            close_error: None,
            ready: false,
            peer_pubkey,
            peer_id,
            path_tier,
            direct_endpoint,
            exporter,
        };
        let tracker = Arc::clone(&ctx.tracker);
        tracker.spawn(async move {
            link.run().await;
        });
        Ok(())
    }

    async fn run(mut self) {
        let result = self.start().await;
        if let Err(error) = result {
            self.close_error = Some(error);
        }
        self.cancel.cancel();
        self.finish().await;
    }

    async fn start(&mut self) -> Result<(), NetError> {
        self.request_trust(None);
        if self.role == Role::Initiator {
            self.open_control_stream().await?;
            let hello = self.local_hello(false, true);
            self.write_control(&ControlFrame::Hello(hello)).await?;
            self.hello_stage = HelloStage::Sent;
        }
        let deadline = tokio::time::sleep(Duration::from_secs(10));
        tokio::pin!(deadline);
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                biased;
                _ = self.cancel.cancelled() => return Ok(()),
                _ = &mut deadline, if !self.ready => {
                    return Err(NetError::io("link_handshake_timeout"));
                }
                command = self.cmd_rx.recv() => match command {
                    Some(command) => self.handle_cmd(command).await?,
                    None => return Ok(()),
                },
                inbound = self.inbound_rx.recv() => match inbound {
                    Some(stream) => {
                        let id = self.next_stream_id;
                        self.next_stream_id = self.next_stream_id.saturating_add(1);
                        self.streams.insert(InboundStream::new(id, stream));
                    }
                    None => return Ok(()),
                },
                event = std::future::poll_fn(|cx| self.streams.poll_ready(cx)) => {
                    self.handle_stream_event(event.0, event.1).await?;
                }
                _ = tick.tick() => self.on_tick().await?,
            }
        }
    }

    fn request_trust(&mut self, reply: Option<oneshot::Sender<Result<TrustGate, NetError>>>) {
        self.trust_ready = false;
        self.ready = false;
        let ctx = Arc::clone(&self.ctx);
        let cmd_tx = self.cmd_tx.clone();
        let peer_id = self.peer_id;
        let pubkey = gridyard_proto::json_scalar::Hex64::from_bytes(self.peer_pubkey);
        self.ctx.tracker.spawn(async move {
            let (verdict_tx, verdict) = oneshot::channel();
            ctx.emit(NetEvent::AuthorizePeer {
                peer_id,
                pubkey,
                reply: verdict_tx,
            })
            .await;
            // 得到本次信任裁决结论或明确的裁决失败原因。超时 / 回执通道被丢弃 / 连接取消
            // 都视为「裁决未完成」回 `Err`，同时对连接本身安全回落到 `NotPaired{Untrusted}`。
            let outcome: Result<TrustGate, NetError> = tokio::select! {
                biased;
                _ = ctx.cancel.cancelled() => Err(NetError::io("trust_reply_cancelled")),
                result = tokio::time::timeout(TRUST_REPLY_TIMEOUT, verdict) => match result {
                    Ok(Ok(trust)) => Ok(trust),
                    Ok(Err(_)) => Err(NetError::io("trust_reply_dropped")),
                    Err(_) => Err(NetError::io("trust_reply_timeout")),
                },
            };
            let trust = match &outcome {
                Ok(trust) => *trust,
                Err(_) => TrustGate::NotPaired {
                    detail: crate::api::NotPairedDetail::Untrusted,
                },
            };
            tokio::select! {
                biased;
                _ = ctx.cancel.cancelled() => {},
                _ = cmd_tx.send(LinkCmd::TrustVerdict(trust)) => {},
            }
            if let Some(reply) = reply {
                let _ = reply.send(outcome);
            }
        });
    }

    async fn apply_trust(&mut self, trust: TrustGate) {
        self.trust_ready = true;
        self.trust = trust;
        if self.trusted_established && !self.trusted() {
            self.close_error = Some(NetError::new(ErrorCode::TrustRequired, "trust_revoked"));
            self.cancel.cancel();
            return;
        }
        if matches!(trust, TrustGate::TrustedMismatch | TrustGate::StoreCorrupt) {
            let code = if trust == TrustGate::StoreCorrupt {
                ErrorCode::TrustPinsCorrupted
            } else {
                ErrorCode::TrustMismatch
            };
            self.close_error = Some(NetError::new(code, "trust_gate_closed"));
            self.cancel.cancel();
            return;
        }
        self.ready = false;
        self.maybe_ready().await;
    }

    fn local_hello(&self, is_reply: bool, outbound: bool) -> Hello {
        let ipv6_addrs = self
            .ctx
            .config
            .announced_addrs
            .iter()
            .filter_map(|addr| match addr {
                std::net::IpAddr::V6(value) => Some(value.to_string()),
                std::net::IpAddr::V4(_) => None,
            })
            .collect();
        let pubkey = self.ctx.identity.pubkey();
        #[cfg(any(test, feature = "audit-guard"))]
        let pubkey = {
            let mut pubkey = pubkey;
            if outbound
                && matches!(
                    crate::audit::take_fault("hello_pubkey_mismatch"),
                    Some(crate::audit::Fault::HelloPubkeyMismatch)
                )
            {
                pubkey[0] ^= 0x01;
            }
            pubkey
        };
        #[cfg(not(any(test, feature = "audit-guard")))]
        let _ = outbound;
        let peer_id = peer_id_from_pubkey(&pubkey);
        Hello {
            proto_ver: PROTO_VER_1_0,
            peer_id,
            pubkey: gridyard_proto::json_scalar::Hex64::from_bytes(pubkey),
            device_name: self.ctx.device_name(),
            tcp_port: self.ctx.listen_port,
            ipv6_addrs,
            is_reply,
            caps_bitmask: self.local_caps,
            quic_port: None,
        }
    }

    fn frame_ver(&self) -> u16 {
        self.negotiated_ver
    }

    fn outbound_gen(&self) -> u64 {
        self.conn_gen.unwrap_or(self.proposed_gen).max(1)
    }

    fn trusted(&self) -> bool {
        self.trust_ready && self.trust == TrustGate::TrustedMatch
    }

    fn hello_complete(&self) -> bool {
        matches!(self.hello_stage, HelloStage::Complete)
    }

    fn connection_info(&self) -> ConnectionInfo {
        ConnectionInfo {
            peer_id: self.peer_id,
            peer_pubkey: gridyard_proto::json_scalar::Hex64::from_bytes(self.peer_pubkey),
            device_name: self.peer_device_name.clone(),
            path_tier: self.path_tier,
            conn_gen: self.conn_gen.unwrap_or(self.proposed_gen),
            trust: self.trust,
            direct_endpoint: self
                .direct_endpoint
                .filter(|_| self.path_tier == LinkTier::Tier0Direct),
            sas_exporter: SasExporter::from_bytes(self.exporter),
        }
    }

    async fn maybe_ready(&mut self) {
        if self.ready || !self.trust_ready || !self.hello_complete() || !self.session_done {
            return;
        }
        self.ready = true;
        self.trusted_established |= self.trusted();
        self.ctx
            .hub(HubMsg::LinkReady {
                link_id: self.link_id,
                peer_id: self.peer_id,
                conn_gen: self.conn_gen.unwrap_or(self.proposed_gen),
                info: self.connection_info(),
                cmd_tx: self.cmd_tx.clone(),
                cancel: self.cancel.clone(),
            })
            .await;
    }

    async fn open_control_stream(&mut self) -> Result<StreamWriter, NetError> {
        if let Some(writer) = &self.control {
            return Ok(writer.clone());
        }
        let header =
            StreamHeader::connection(self.frame_ver(), StreamKind::Control, self.outbound_gen());
        let writer = self.opener.open(header).await?;
        self.control = Some(writer.clone());
        Ok(writer)
    }

    async fn write_control(&mut self, frame: &ControlFrame) -> Result<(), NetError> {
        let payload = frame
            .to_payload()
            .map_err(|error| NetError::from_proto(&error))?;
        let writer = self.open_control_stream().await?;
        writer
            .send(OutFrame {
                msg_type: frame.msg_type(),
                flags: 0,
                payload,
            })
            .await
    }

    /// 写出控制帧并等实际帧写完，避免随后取消连接抢先丢弃队列中的拒绝帧。
    async fn send_control_confirmed(&mut self, frame: &ControlFrame) -> Result<(), NetError> {
        self.write_control_confirmed(frame).await
    }

    /// 写出控制帧并等专属写任务完成整帧写入。
    async fn write_control_confirmed(&mut self, frame: &ControlFrame) -> Result<(), NetError> {
        let payload = frame
            .to_payload()
            .map_err(|error| NetError::from_proto(&error))?;
        let writer = self.open_control_stream().await?;
        writer
            .send_confirmed(OutFrame {
                msg_type: frame.msg_type(),
                flags: 0,
                payload,
            })
            .await
    }

    fn apply_peer_tier(&mut self, peer_tier: LinkTier) {
        // 握手中的 Allow 不是会话授权。任一端报告中继均按中继执行守卫。
        if !self.path_tier.is_relay() && peer_tier.is_relay() {
            self.path_tier = peer_tier;
        }
        self.chat_guard = RelayChatGuard::new(
            ChatRelayPolicy::Forbid,
            PathClass::from_tier(self.path_tier),
        );
    }

    fn policy_snapshot(&self) -> RelayChatSnapshot {
        let state = if self.local_chat_policy == ChatRelayPolicy::Forbid {
            RelayChatState::Forbid
        } else if self.chat_guard.chat_allowed() {
            RelayChatState::Allowed
        } else {
            RelayChatState::AwaitingPeer
        };
        RelayChatSnapshot {
            conn_gen: self.outbound_gen(),
            revision: self.policy_revision,
            state,
        }
    }

    fn check_policy_connection(&self, conn_gen: u64) -> Result<(), NetError> {
        if !self
            .peer_cell
            .is_active_binding(self.conn_gen, Some(conn_gen))
        {
            return Err(NetError::new(
                ErrorCode::StaleGeneration,
                "stale_relay_connection",
            ));
        }
        if !self.ready || !self.trusted() {
            return Err(NetError::new(ErrorCode::TrustRequired, "untrusted_relay"));
        }
        if !self.chat_guard.path().is_relay() {
            return Err(NetError::violation("policy_requires_relay"));
        }
        Ok(())
    }

    async fn update_chat_guard(&mut self) {
        self.policy_revision = self.policy_revision.saturating_add(1);
        let effective = ChatRelayPolicy::effective(self.local_chat_policy, self.peer_chat_policy);
        if self.chat_guard.policy() != effective {
            self.chat_guard = RelayChatGuard::new(effective, PathClass::Relay);
            if effective == ChatRelayPolicy::Forbid {
                // 撤销时废弃已经过流头检查的旧聊天流和未确认回执。
                self.chat_pending.clear();
                let ids: Vec<_> = self
                    .stream_meta
                    .iter()
                    .filter(|(_, meta)| meta.binding.header.kind == StreamKind::Chat)
                    .map(|(id, _)| *id)
                    .collect();
                for id in ids {
                    self.reset_stream(id).await;
                }
            }
        }
    }

    async fn set_relay_chat_policy(
        &mut self,
        conn_gen: u64,
        allow: bool,
    ) -> Result<RelayChatSnapshot, NetError> {
        self.check_policy_connection(conn_gen)?;
        let policy = if allow {
            ChatRelayPolicy::Allow
        } else {
            ChatRelayPolicy::Forbid
        };
        if self.local_chat_policy == policy {
            return Ok(self.policy_snapshot());
        }
        // 老版本不理解握手后复用的 SessionAccept。保持文件连接，不发送更新。
        if !self.relay_chat_capable {
            return Err(NetError::new(
                ErrorCode::ChatRelayForbidden,
                "relay_chat_not_negotiated",
            ));
        }
        if !allow {
            self.local_chat_policy = policy;
            self.update_chat_guard().await;
        }
        let frame = ControlFrame::SessionAccept(SessionAccept {
            generation: conn_gen,
            chat_relay_policy: policy,
        });
        let sent =
            tokio::time::timeout(Duration::from_secs(3), self.write_control_confirmed(&frame))
                .await
                .unwrap_or_else(|_| Err(NetError::io("relay_policy_write_timeout")));
        if let Err(error) = sent {
            // 写失败或超时可能留下半帧，立即拆除连接，禁止推定同意。
            self.cancel.cancel();
            return Err(error);
        }
        if allow {
            self.check_policy_connection(conn_gen)?;
            self.local_chat_policy = policy;
            self.update_chat_guard().await;
        }
        Ok(self.policy_snapshot())
    }

    async fn handle_peer_policy(
        &mut self,
        stream_id: u64,
        message: SessionAccept,
    ) -> Result<(), NetError> {
        self.check_policy_connection(message.generation)?;
        if !self.relay_chat_capable {
            return Ok(());
        }
        if self.policy_control_stream != Some(stream_id)
            || !self
                .stream_meta
                .get(&stream_id)
                .is_some_and(|meta| meta.binding.header.generation == message.generation)
        {
            return Err(NetError::violation("wrong_policy_stream"));
        }
        if self.peer_chat_policy != message.chat_relay_policy {
            self.peer_chat_policy = message.chat_relay_policy;
            self.update_chat_guard().await;
            self.emit(NetEvent::RelayChatPolicyChanged {
                peer_id: self.peer_id,
                snapshot: self.policy_snapshot(),
            })
            .await;
        }
        Ok(())
    }

    // RelayChatGuard 每次切换有效策略都会重建；按帧增量累计，绝不清空已有计数。
    fn sync_chat_counters(&self, before: &RelayChatGuard) {
        for (counter, delta) in [
            (
                &self.counters.rejected_relay_chat,
                self.chat_guard.rejected_relay_chat() - before.rejected_relay_chat(),
            ),
            (
                &self.counters.delivered_chat_count,
                self.chat_guard.delivered_chat_count() - before.delivered_chat_count(),
            ),
            (
                &self.counters.delivered_chat_bytes,
                self.chat_guard.delivered_chat_bytes() - before.delivered_chat_bytes(),
            ),
        ] {
            if delta != 0 {
                counter.fetch_add(delta, Ordering::Relaxed);
            }
        }
    }

    fn fail(&self, error: &ProtoError) -> NetError {
        let code = error.code();
        if code == ErrorCode::StaleGeneration {
            LinkCounterCell::bump(&self.counters.dropped_stale);
        }
        if code == ErrorCode::TerminalSession {
            LinkCounterCell::bump(&self.counters.dropped_terminal);
        }
        NetError::from_proto(error)
    }

    async fn emit(&self, event: NetEvent) {
        self.ctx.emit(event).await;
    }

    /// 规格 `01` §12「策略开关」：握手时恒发 `Forbid`，对端在 `SessionOpen` / `SessionAccept` 中宣告
    /// `Allow` 时按 `Forbid` 处理——生效策略只由 [`Self::apply_peer_tier`] 以本端 `Forbid` 计算，本方法
    /// 不触碰守卫，只记一条**脱敏** `debug` 日志：对端仅以 `peer:<前 8 位 hex>` 出现，生效策略取自守卫的
    /// 实际值；绝不含完整 `peer_id`、公钥、设备名或地址。对端宣告 `Forbid`（默认）时不记日志。
    fn note_peer_policy(&self, policy: ChatRelayPolicy) {
        if policy != ChatRelayPolicy::Allow {
            return;
        }
        tracing::debug!(
            target: "gridyard_net::session",
            peer = %peer_prefix(&self.peer_id),
            local_role = ?self.role,
            peer_chat_relay_policy = %policy.as_str(),
            effective_chat_relay_policy = %self.chat_guard.policy().as_str(),
            "peer advertised chat_relay_policy=Allow; applied as Forbid (DEC-016)"
        );
    }

    /// 握手时恒发 `Forbid`（规格 `01` §12）。仅测试 / 审计构建可注入「宣告 `Allow`」故障，
    /// 让真实对端发出 `Allow` 以验证接收端按 `Forbid` 处理并记脱敏日志；生产构建不含该分支。
    fn advertised_chat_relay_policy(&self) -> ChatRelayPolicy {
        #[cfg(any(test, feature = "audit-guard"))]
        if matches!(
            crate::audit::take_fault("advertise_chat_relay_allow"),
            Some(crate::audit::Fault::AdvertiseChatRelayAllow)
        ) {
            return ChatRelayPolicy::Allow;
        }
        ChatRelayPolicy::Forbid
    }

    fn note(&self, stage: &'static str, code: ErrorCode) {
        #[cfg(any(test, feature = "audit-guard"))]
        crate::audit::note_rejection(&self.peer_id, stage, code);
        #[cfg(not(any(test, feature = "audit-guard")))]
        {
            let _ = (stage, code);
        }
    }

    fn audit_bypass_open_chat(&self) -> bool {
        #[cfg(any(test, feature = "audit-guard"))]
        {
            matches!(
                crate::audit::take_fault("open_chat_despite_relay"),
                Some(crate::audit::Fault::OpenChatDespiteRelay)
            )
        }
        #[cfg(not(any(test, feature = "audit-guard")))]
        false
    }

    fn audit_skip_chat_guard(&self) -> bool {
        #[cfg(any(test, feature = "audit-guard"))]
        {
            matches!(
                crate::audit::take_fault("skip_chat_stream_guard_once"),
                Some(crate::audit::Fault::SkipChatStreamGuardOnce)
            )
        }
        #[cfg(not(any(test, feature = "audit-guard")))]
        false
    }

    async fn handle_stream_event(
        &mut self,
        stream_id: u64,
        event: StreamPoll,
    ) -> Result<(), NetError> {
        match event {
            StreamPoll::Event(StreamEvent::Header(raw)) => {
                self.handle_stream_header(stream_id, raw).await
            }
            StreamPoll::Event(StreamEvent::Frame(frame)) => {
                self.handle_stream_frame(stream_id, frame).await
            }
            StreamPoll::Eof => self.on_stream_eof(stream_id).await,
            StreamPoll::Failed(error) => {
                let net = NetError::from_proto(&error);
                self.note("frame_read", net.code.clone());
                Err(net)
            }
        }
    }

    async fn handle_stream_header(
        &mut self,
        stream_id: u64,
        raw: RawStreamHeader,
    ) -> Result<(), NetError> {
        let bypass_chat_guard = raw.kind == 3 && self.audit_skip_chat_guard();
        let mut bypass = RelayChatGuard::new(ChatRelayPolicy::Allow, PathClass::Direct);
        let negotiated_ver = self.frame_ver();
        let negotiation_complete = self.hello_complete();
        let conn_gen = self.conn_gen;
        let before = self.chat_guard.clone();
        let binding = {
            let mut sessions = self.sessions.lock().await;
            let guard = if bypass_chat_guard {
                &mut bypass
            } else {
                &mut self.chat_guard
            };
            let mut context = StreamContext {
                negotiated_ver,
                negotiation_complete,
                conn_gen,
                chat_guard: guard,
                sessions: &mut sessions,
            };
            StreamHeader::validate(&raw, &mut context)
        };
        self.sync_chat_counters(&before);
        let binding = match binding {
            Ok(binding) => binding,
            Err(error) => {
                self.note("stream_header", error.code());
                match error {
                    stale @ ProtoError::StaleGeneration { .. }
                    | stale @ ProtoError::TerminalSession => {
                        count_dropped_header(&self.counters, &stale);
                        self.reset_stream(stream_id).await;
                        return Ok(());
                    }
                    ProtoError::ChatRelayForbidden
                    | ProtoError::InvalidMsgType { .. }
                    | ProtoError::ProtocolViolation { .. } => {
                        self.reset_stream(stream_id).await;
                        return Ok(());
                    }
                    other => return Err(NetError::from_proto(&other)),
                }
            }
        };
        if !self.trusted() && !matches!(binding.header.kind, StreamKind::Control) {
            LinkCounterCell::bump(&self.counters.dropped_untrusted);
            self.reset_stream(stream_id).await;
            return Ok(());
        }
        // Hello 完成后，SessionOpen/Accept 仍可能在途，不能让未绑定的流跨过握手。
        if binding.header.kind == StreamKind::Chat
            && !self.current_chat_generation(binding.conn_gen)
        {
            LinkCounterCell::bump(&self.counters.dropped_stale);
            self.reset_stream(stream_id).await;
            return Ok(());
        }
        if binding.header.kind == StreamKind::Control && self.first_control_id.is_none() {
            self.first_control_id = Some(stream_id);
        }
        let version = self.frame_ver();
        let Some(stream) = self.streams.get(stream_id) else {
            return Err(NetError::io("inbound_stream_missing"));
        };
        stream.accept_header(version);
        self.stream_meta.insert(stream_id, StreamMeta { binding });
        if let Some((session_id, _generation)) = binding.transfer {
            self.data_streams
                .entry(session_id)
                .or_default()
                .push(stream_id);
            // 流头已登记：此后由 `data_streams` 的 `EOF` 负责放行被推迟的 `FileEnd`。
            self.expecting_data.remove(&session_id);
            let state = self.sessions.lock().await.state(&session_id);
            let released =
                self.released.contains(&session_id) && state == Some(TransferState::Receiving);
            self.streams.set_gated(stream_id, !released);
        }
        Ok(())
    }

    async fn handle_stream_frame(&mut self, stream_id: u64, frame: Frame) -> Result<(), NetError> {
        let Some(meta) = self.stream_meta.get(&stream_id).copied() else {
            self.reset_stream(stream_id).await;
            return Ok(());
        };
        if !self.trusted() && meta.binding.header.kind != StreamKind::Control {
            LinkCounterCell::bump(&self.counters.dropped_untrusted);
            self.reset_stream(stream_id).await;
            return Ok(());
        }
        // 同一条流的后续帧仍需重核；另一代连接可能刚刚完成协商。
        if meta.binding.header.kind == StreamKind::Chat
            && !self.current_chat_generation(meta.binding.conn_gen)
        {
            LinkCounterCell::bump(&self.counters.dropped_stale);
            self.reset_stream(stream_id).await;
            return Ok(());
        }
        let before = self.chat_guard.clone();
        let gate = {
            let mut sessions = self.sessions.lock().await;
            let mut frame_gate =
                FrameGate::new(self.frame_ver(), &mut self.chat_guard, &mut sessions);
            frame_gate.check_frame(&meta.binding, &frame)
        };
        self.sync_chat_counters(&before);
        if let Err(error) = gate {
            self.note("frame_gate", error.code());
            self.reset_stream(stream_id).await;
            return Ok(());
        }
        match meta.binding.header.kind {
            StreamKind::Control => self.handle_control_frame(stream_id, frame).await,
            StreamKind::FileData => {
                match self.handle_data_frame(stream_id, meta.binding, frame).await {
                    Ok(()) => Ok(()),
                    Err(error) => {
                        self.note("data_frame", error.code.clone());
                        self.reset_stream(stream_id).await;
                        Ok(())
                    }
                }
            }
            StreamKind::Chat => match self.handle_chat_frame(stream_id, frame).await {
                Ok(()) => Ok(()),
                Err(error) => {
                    self.note("chat_frame", error.code.clone());
                    self.reset_stream(stream_id).await;
                    Ok(())
                }
            },
            StreamKind::Probe => Ok(()),
        }
    }

    async fn handle_control_frame(&mut self, stream_id: u64, frame: Frame) -> Result<(), NetError> {
        let control = match ControlFrame::from_frame(&frame, &self.peer_pubkey) {
            Ok(control) => control,
            Err(error) => {
                if frame.header.msg_type == MsgType::Hello {
                    LinkCounterCell::bump(&self.counters.hello_pubkey_mismatch);
                    return Err(NetError::from_proto(&error));
                }
                self.note("control_decode", error.code());
                self.reset_stream(stream_id).await;
                return Ok(());
            }
        };
        if !self.hello_complete() && !matches!(control, ControlFrame::Hello(_)) {
            return Err(NetError::violation("frame_before_hello"));
        }
        if !self.trusted() && !Self::is_handshake_frame(&control) {
            LinkCounterCell::bump(&self.counters.dropped_untrusted);
            return Ok(());
        }
        let handshake_generation = match &control {
            ControlFrame::SessionOpen(message) => Some(message.generation),
            ControlFrame::SessionAccept(message) if !self.session_done => Some(message.generation),
            _ => None,
        };
        if let Some(generation) = handshake_generation
            && !self
                .stream_meta
                .get(&stream_id)
                .is_some_and(|meta| meta.binding.header.generation == generation)
        {
            return Err(NetError::violation("handshake_stream_generation_mismatch"));
        }
        match control {
            ControlFrame::Hello(message) => self.handle_hello(message).await,
            ControlFrame::SessionOpen(message) => {
                self.handle_session_open(message).await?;
                self.policy_control_stream = Some(stream_id);
                Ok(())
            }
            ControlFrame::SessionAccept(message) if self.session_done => {
                self.handle_peer_policy(stream_id, message).await
            }
            ControlFrame::SessionAccept(message) => {
                self.handle_session_accept(message).await?;
                self.policy_control_stream = Some(stream_id);
                Ok(())
            }
            ControlFrame::PairReq(request) => {
                self.emit(NetEvent::PairFrameReceived {
                    frame: PairFrame::Request {
                        peer_id: self.peer_id,
                        request,
                    },
                })
                .await;
                Ok(())
            }
            ControlFrame::PairRsp(response) => {
                self.emit(NetEvent::PairFrameReceived {
                    frame: PairFrame::Response {
                        peer_id: self.peer_id,
                        response,
                    },
                })
                .await;
                Ok(())
            }
            ControlFrame::RelayInvite(invite) if self.trusted() => {
                self.emit(NetEvent::RelayInvited {
                    from: self.peer_id,
                    invite,
                })
                .await;
                Ok(())
            }
            ControlFrame::Error(error) if error.transfer_binding().is_none() => {
                if error.error_code == ErrorCode::NonMonotonicGeneration
                    && let Some(highest) = error
                        .detail
                        .as_deref()
                        .and_then(|detail| detail.parse::<u64>().ok())
                {
                    self.peer_cell.note_remote_highest(highest);
                }
                self.close_error = Some(NetError::new(error.error_code, "peer_connection_error"));
                Err(self
                    .close_error
                    .clone()
                    .unwrap_or_else(|| NetError::io("peer_connection_error")))
            }
            ControlFrame::TransferReq(request) => self.handle_transfer_req(request).await,
            frame => self.ingest_and_forward(frame).await,
        }
    }

    async fn handle_hello(&mut self, message: Hello) -> Result<(), NetError> {
        if self.hello.is_some() {
            return Err(NetError::violation("duplicate_hello"));
        }
        if message.peer_id != self.peer_id || message.pubkey.as_bytes() != &self.peer_pubkey {
            LinkCounterCell::bump(&self.counters.hello_pubkey_mismatch);
            return Err(NetError::violation("hello_identity_mismatch"));
        }
        let expected_reply = matches!(self.role, Role::Initiator);
        if message.is_reply != expected_reply {
            return Err(NetError::violation("hello_reply_role_mismatch"));
        }
        let local = self.local_hello(matches!(self.role, Role::Responder), false);
        let negotiation = HelloNegotiation::between(&local, &message)
            .map_err(|error| NetError::from_proto(&error))?;
        self.negotiated_ver = negotiation.negotiated_ver;
        self.relay_chat_capable = negotiation.effective_caps & CAPS_RELAY_CHAT != 0;
        self.peer_device_name = message.device_name.clone();
        self.hello = Some(message);
        self.hello_stage = HelloStage::Complete;
        if self.role == Role::Responder {
            self.write_control(&ControlFrame::Hello(self.local_hello(true, true)))
                .await?;
        } else {
            self.write_control(&ControlFrame::SessionOpen(SessionOpen {
                generation: self.proposed_gen,
                peer_id: self.ctx.identity.peer_id(),
                device_name: self.ctx.device_name(),
                path_tier: self.path_tier,
                chat_relay_policy: self.advertised_chat_relay_policy(),
            }))
            .await?;
        }
        Ok(())
    }

    async fn handle_session_open(&mut self, message: SessionOpen) -> Result<(), NetError> {
        if self.role != Role::Responder || !self.hello_complete() || self.conn_gen.is_some() {
            return Err(NetError::violation("unexpected_session_open"));
        }
        if message.peer_id != self.peer_id {
            return Err(NetError::new(
                ErrorCode::TrustMismatch,
                "session_open_peer_id_mismatch",
            ));
        }
        if let Err(error) = self.peer_cell.observe_open(message.generation) {
            LinkCounterCell::bump(&self.counters.rejected_non_monotonic_opens);
            let net = NetError::from_proto(&error);
            let highest = match error {
                ProtoError::NonMonotonicGeneration { highest, .. } => highest,
                _ => 0,
            };
            let _ = self
                .write_control_confirmed(&ControlFrame::Error(ErrorFrame {
                    session_id: None,
                    transfer_generation: None,
                    error_code: net.code.clone(),
                    detail: Some(highest.to_string()),
                }))
                .await;
            // The yamux writer confirms the frame at the stream layer; briefly keep the
            // connection driver alive so the control frame reaches the peer before teardown.
            tokio::time::sleep(Duration::from_millis(100)).await;
            return Err(net);
        }
        self.conn_gen = Some(message.generation);
        self.apply_peer_tier(message.path_tier);
        self.note_peer_policy(message.chat_relay_policy);
        // The Hello reply may have used the pre-session generation (1). Open a fresh
        // connection-level control stream so every post-accept stream header binds the
        // immutable negotiated `conn_gen`.
        self.control = None;
        self.write_control_confirmed(&ControlFrame::SessionAccept(SessionAccept {
            generation: message.generation,
            chat_relay_policy: self.advertised_chat_relay_policy(),
        }))
        .await?;
        self.session_done = true;
        self.maybe_ready().await;
        Ok(())
    }

    async fn handle_session_accept(&mut self, message: SessionAccept) -> Result<(), NetError> {
        if self.role != Role::Initiator || !self.hello_complete() || self.conn_gen.is_some() {
            return Err(NetError::violation("unexpected_session_accept"));
        }
        if message.generation != self.proposed_gen {
            return Err(NetError::new(
                ErrorCode::NonMonotonicGeneration,
                "session_accept_generation_mismatch",
            ));
        }
        self.peer_cell
            .observe_open(message.generation)
            .map_err(|error| NetError::from_proto(&error))?;
        self.conn_gen = Some(message.generation);
        self.apply_peer_tier(self.path_tier);
        self.note_peer_policy(message.chat_relay_policy);
        self.session_done = true;
        self.maybe_ready().await;
        Ok(())
    }

    fn is_handshake_frame(frame: &ControlFrame) -> bool {
        matches!(
            frame,
            ControlFrame::Hello(_)
                | ControlFrame::SessionOpen(_)
                | ControlFrame::SessionAccept(_)
                | ControlFrame::PairReq(_)
                | ControlFrame::PairRsp(_)
                | ControlFrame::Error(_)
        )
    }

    async fn handle_chat_frame(&mut self, stream_id: u64, frame: Frame) -> Result<(), NetError> {
        let control = ControlFrame::from_frame(&frame, &self.peer_pubkey)
            .map_err(|error| NetError::from_proto(&error))?;
        match control {
            ControlFrame::ChatMsg(message) => self.on_chat_msg(stream_id, message).await,
            ControlFrame::ChatAck(ack) => {
                if let Some(reply) = self.chat_pending.remove(&ack.msg_id) {
                    let _ = reply.send(ack.status);
                }
                Ok(())
            }
            _ => Err(NetError::violation("non_chat_frame_on_chat_stream")),
        }
    }

    async fn handle_data_frame(
        &mut self,
        _stream_id: u64,
        binding: StreamBinding,
        frame: Frame,
    ) -> Result<(), NetError> {
        let Some((session_id, generation)) = binding.transfer else {
            return Err(NetError::violation("data_stream_without_transfer_binding"));
        };
        let header = DataChunkHeader::decode(&frame.payload)
            .map_err(|error| NetError::from_proto(&error))?;
        let body = frame
            .payload
            .get(DATA_CHUNK_HEADER_LEN..)
            .ok_or_else(|| NetError::violation("data_chunk_body_missing"))?;
        let raw = RawDataChunk {
            header: &header,
            compressed: frame.header.is_compressed(),
            last_chunk: frame.header.is_last_chunk(),
            body,
        };
        let applied = {
            let mut sessions = self.sessions.lock().await;
            sessions.ingest_chunk(&session_id, generation, &raw)
        };
        let applied = match applied {
            Ok(applied) => applied,
            Err(error) => {
                let net = self.fail(&error);
                self.push_violation(&session_id, generation, Some(header.file_index), net)
                    .await;
                return Ok(());
            }
        };
        let plaintext = applied
            .chunk_plaintext
            .ok_or_else(|| NetError::violation("chunk_plaintext_missing"))?;
        LinkCounterCell::bump(&self.counters.business_delivered);
        #[cfg(any(test, feature = "audit-guard"))]
        crate::audit::note_chunk(
            &self.peer_id,
            &session_id,
            header.file_index,
            header.uncompressed_offset,
        );
        self.route_transfer_in(
            &session_id,
            generation,
            TransferInbound::Chunk { header, plaintext },
        )
        .await;
        Ok(())
    }

    async fn emit_transition(
        &self,
        session_id: &SessionId,
        applied: &Applied,
        error: Option<NetError>,
    ) {
        let counts = self
            .sessions
            .lock()
            .await
            .machine(session_id)
            .map(|machine| machine.counts())
            .unwrap_or(gridyard_proto::state_machine::EntryCounts {
                saved: 0,
                failed: 0,
                incomplete: 0,
            });
        self.emit(NetEvent::TransferChanged {
            update: crate::api::TransferUpdate::StateChanged {
                session_id: *session_id,
                state: applied.to,
                counts,
                error,
            },
        })
        .await;
    }

    async fn handle_transfer_req(
        &mut self,
        request: gridyard_proto::control::TransferReq,
    ) -> Result<(), NetError> {
        let session_id = request.session_id;
        let generation = request.transfer_generation;
        let manifest_validation = request.validate_manifest();
        let manifest = manifest_validation.as_ref().ok().map(|()| request.core());
        {
            let mut peers = self.ctx.transfer_peers.lock().await;
            if peers
                .get(&session_id)
                .is_some_and(|peer| *peer != self.peer_id)
            {
                return Err(NetError::new(
                    ErrorCode::TrustMismatch,
                    "transfer_peer_mismatch",
                ));
            }
            peers.insert(session_id, self.peer_id);
        }
        let applied = {
            let mut sessions = self.sessions.lock().await;
            sessions.open_transfer(&session_id, generation, manifest.as_ref())
        };
        let applied = match applied {
            Ok(applied) => applied,
            Err(error) => {
                let net = self.fail(&error);
                let _ = self
                    .write_control(&ControlFrame::TransferRsp(
                        gridyard_proto::control::TransferRsp {
                            session_id,
                            transfer_generation: generation,
                            accepted: false,
                            error_code: Some(net.code),
                            reason: Some(net.detail),
                            resume_offsets: Vec::new(),
                        },
                    ))
                    .await;
                return Ok(());
            }
        };
        let manifest_error = manifest_validation
            .err()
            .map(|err| NetError::from_proto(&err));
        self.emit_transition(&session_id, &applied, manifest_error.clone())
            .await;
        self.apply_gating(&session_id, applied.to);
        if applied.to == gridyard_proto::state_machine::TransferState::Rejected
            || manifest_error.is_some()
        {
            let net = manifest_error.unwrap_or_else(|| NetError::violation("transfer_rejected"));
            let _ = self
                .write_control(&ControlFrame::TransferRsp(
                    gridyard_proto::control::TransferRsp {
                        session_id,
                        transfer_generation: generation,
                        accepted: false,
                        error_code: Some(net.code),
                        reason: Some(net.detail),
                        resume_offsets: Vec::new(),
                    },
                ))
                .await;
            return Ok(());
        }
        let (sink, inbound) = mpsc::channel(TRANSFER_QUEUE);
        self.transfers
            .insert(session_id, TransferRoute { sink, generation });
        let port = TransferPort {
            cmd_tx: self.cmd_tx.clone(),
            inbound,
            session_id,
            generation,
            peer_id: self.peer_id,
            path_tier: self.path_tier,
        };
        let saved = self
            .ctx
            .transfer_resume_state(&session_id)
            .await
            .map(|state| state.saved_entries)
            .unwrap_or_default();
        self.ctx.begin_transfer(session_id).await;
        transfer::spawn_receiver(Arc::clone(&self.ctx), port, Arc::new(request), saved);
        Ok(())
    }

    async fn ingest_and_forward(&mut self, frame: ControlFrame) -> Result<(), NetError> {
        let Some((session_id, generation)) = frame.transfer_binding() else {
            return Ok(());
        };
        // `FileEnd` 须等该会话的数据流全部读到 `EOF`：已登记的流看 `data_streams`，尚未登记的流
        // （`size > 0` 的 `FileOffer` 已受理、`FileData` 流头还在路上）看 `expecting_data`。
        if matches!(frame, ControlFrame::FileEnd(_))
            && (self.live_data_streams(&session_id) > 0
                || self.expecting_data.contains(&session_id))
        {
            self.pending_file_end.insert(
                session_id,
                PendingFileEnd {
                    frame,
                    since: Instant::now(),
                },
            );
            return Ok(());
        }
        if matches!(
            &frame,
            ControlFrame::Cancel(_)
                | ControlFrame::Reject(_)
                | ControlFrame::Error(_)
                | ControlFrame::FileFailed(_)
        ) {
            let interrupted = {
                let sessions = self.sessions.lock().await;
                sessions.state(&session_id) == Some(TransferState::Interrupted)
                    && sessions.highest_generation(&session_id) == Some(generation)
            };
            if interrupted {
                if self.ctx.transfer_peers.lock().await.get(&session_id) != Some(&self.peer_id) {
                    return Err(NetError::new(
                        ErrorCode::TrustMismatch,
                        "transfer_peer_mismatch",
                    ));
                }
                let event = match &frame {
                    ControlFrame::Cancel(_) => gridyard_proto::state_machine::TransferEvent::Cancel,
                    ControlFrame::Reject(_) => gridyard_proto::state_machine::TransferEvent::Reject,
                    ControlFrame::FileFailed(failed) => {
                        gridyard_proto::state_machine::TransferEvent::FileFailed {
                            file_index: failed.file_index,
                        }
                    }
                    _ => gridyard_proto::state_machine::TransferEvent::Error,
                };
                let applied = self
                    .sessions
                    .lock()
                    .await
                    .machine_mut(&session_id)
                    .ok_or_else(|| NetError::violation("session_machine_missing"))?
                    .apply(event)
                    .map_err(|error| NetError::from_proto(&error))?;
                self.ctx.staging.remove_session(&session_id).await;
                self.ctx.clear_transfer_resume(&session_id).await;
                self.emit_transition(&session_id, &applied, None).await;
                return Ok(());
            }
        }
        let applied = {
            let mut sessions = self.sessions.lock().await;
            sessions.ingest_control_frame(&frame)
        };
        let applied = match applied {
            Ok(Some(applied)) => applied,
            Ok(None) => return Ok(()),
            Err(error) => {
                let net = self.fail(&error);
                self.push_violation(&session_id, generation, file_index_of(&frame), net)
                    .await;
                return Ok(());
            }
        };
        // 受理了承载数据的文件：对端必将开出一条 `FileData` 流（零字节文件与空目录零数据块）。
        if matches!(&frame, ControlFrame::FileOffer(offer) if offer.size > 0)
            && !self.data_streams.contains_key(&session_id)
        {
            self.expecting_data.insert(session_id);
        }
        if matches!(&frame, ControlFrame::FileVerifyAck(ack) if ack.verified) {
            self.ctx
                .note_saved_entry(session_id, file_index_of(&frame).unwrap_or(0))
                .await;
        }
        self.emit_transition(&session_id, &applied, None).await;
        self.apply_gating(&session_id, applied.to);
        self.route_transfer_in(&session_id, generation, TransferInbound::Frame(frame))
            .await;
        Ok(())
    }

    async fn route_transfer_in(
        &mut self,
        session_id: &SessionId,
        generation: u64,
        event: TransferInbound,
    ) {
        let Some(route) = self.transfers.get(session_id) else {
            return;
        };
        if route.generation != generation {
            return;
        }
        let sink = route.sink.clone();
        let cancel = self.cancel.clone();
        let _ = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(()),
            result = sink.send(event) => result.map_err(|_| ()),
        };
    }

    async fn push_violation(
        &mut self,
        session_id: &SessionId,
        generation: u64,
        file_index: Option<u32>,
        error: NetError,
    ) {
        self.route_transfer_in(
            session_id,
            generation,
            TransferInbound::Violation { file_index, error },
        )
        .await;
    }

    fn apply_gating(&mut self, session_id: &SessionId, state: TransferState) {
        let allow = state == TransferState::Receiving && self.released.contains(session_id);
        let ids = self
            .data_streams
            .get(session_id)
            .cloned()
            .unwrap_or_default();
        for id in ids {
            self.streams.set_gated(id, !allow);
        }
    }

    fn live_data_streams(&self, session_id: &SessionId) -> usize {
        self.data_streams.get(session_id).map_or(0, Vec::len)
    }

    async fn on_stream_eof(&mut self, stream_id: u64) -> Result<(), NetError> {
        if self.path_tier.is_relay() && self.policy_control_stream == Some(stream_id) {
            return Err(NetError::violation("relay_policy_control_closed"));
        }
        let meta = self.stream_meta.remove(&stream_id);
        self.streams.take(stream_id);
        let Some(meta) = meta else {
            return Ok(());
        };
        let Some((session_id, _generation)) = meta.binding.transfer else {
            return Ok(());
        };
        self.detach_data_stream(&session_id, stream_id).await;
        Ok(())
    }

    async fn detach_data_stream(&mut self, session_id: &SessionId, stream_id: u64) {
        if let Some(streams) = self.data_streams.get_mut(session_id) {
            streams.retain(|id| *id != stream_id);
            if streams.is_empty() {
                self.data_streams.remove(session_id);
            }
        }
        if self.live_data_streams(session_id) == 0
            && let Some(pending) = self.pending_file_end.remove(session_id)
        {
            let _ = self.ingest_and_forward(pending.frame).await;
        }
    }

    async fn reset_stream(&mut self, stream_id: u64) {
        if self.path_tier.is_relay() && self.policy_control_stream == Some(stream_id) {
            // 对端不再能通过原有序控制流撤销授权，不能沿用旧许可。
            self.cancel.cancel();
        }
        self.stream_meta.remove(&stream_id);
        self.streams.take(stream_id);
    }
}

fn count_dropped_header(counters: &LinkCounterCell, error: &ProtoError) {
    match error {
        ProtoError::StaleGeneration { .. } => {
            LinkCounterCell::bump(&counters.dropped_stale);
        }
        ProtoError::TerminalSession => {
            LinkCounterCell::bump(&counters.dropped_terminal);
        }
        _ => {}
    }
}

fn file_index_of(frame: &ControlFrame) -> Option<u32> {
    match frame {
        ControlFrame::FileOffer(value) => Some(value.file_index),
        ControlFrame::EmptyDirOffer(value) => Some(value.file_index),
        ControlFrame::FileEnd(value) => Some(value.file_index),
        ControlFrame::FileVerifyAck(value) => Some(value.file_index),
        ControlFrame::FileFailed(value) => Some(value.file_index),
        _ => None,
    }
}

/// 先等 `TransferDoneAck` 实际写完，再允许它进入本地状态机。
async fn ingest_done_ack_after_confirmed_write(
    sessions: Arc<tokio::sync::Mutex<SessionRegistry>>,
    control: &ControlFrame,
    confirmed_write: impl std::future::Future<Output = Result<(), NetError>>,
) -> Result<Result<Option<Applied>, ProtoError>, NetError> {
    confirmed_write.await?;
    Ok(sessions.lock().await.ingest_control_frame(control))
}

#[cfg(test)]
mod header_drop_tests {
    use super::{ProtoError, count_dropped_header};
    use crate::counters::LinkCounterCell;
    use gridyard_proto::control::LinkTier;

    #[test]
    fn terminal_and_stale_headers_increment_distinct_counters() {
        let counters = LinkCounterCell::new("peer:12345678".to_owned(), LinkTier::Tier0Direct);
        count_dropped_header(
            &counters,
            &ProtoError::StaleGeneration {
                frame_generation: 1,
                active_generation: 2,
            },
        );
        count_dropped_header(&counters, &ProtoError::TerminalSession);
        assert_eq!(
            counters
                .dropped_stale
                .load(std::sync::atomic::Ordering::Relaxed),
            1
        );
        assert_eq!(
            counters
                .dropped_terminal
                .load(std::sync::atomic::Ordering::Relaxed),
            1
        );
    }
}

#[cfg(test)]
mod done_ack_confirmation_tests {
    use std::sync::Arc;

    use super::ingest_done_ack_after_confirmed_write;
    use crate::error::NetError;
    use gridyard_proto::control::{
        ControlFrame, EmptyDirOffer, FileVerifyAck, TransferDone, TransferDoneAck,
    };
    use gridyard_proto::generation::SessionRegistry;
    use gridyard_proto::json_scalar::SessionId;
    use gridyard_proto::manifest::{ManifestCore, ManifestDir};
    use gridyard_proto::state_machine::TransferState;
    use tokio::sync::Mutex;

    #[tokio::test]
    async fn failed_done_ack_write_does_not_commit_peer_saved() {
        let session_id = SessionId::from_bytes([0xA4; 16]);
        let manifest = ManifestCore {
            is_directory: true,
            root_name: "root".to_owned(),
            empty_dirs: vec![ManifestDir {
                index: 0,
                rel_path: "root/empty".to_owned(),
            }],
            total_files: 0,
            total_bytes: 0,
            files: Vec::new(),
        };
        let mut registry = SessionRegistry::new();
        registry
            .open_transfer(&session_id, 1, Some(&manifest))
            .expect("manifest opens a valid session");
        for frame in [
            ControlFrame::EmptyDirOffer(EmptyDirOffer {
                session_id,
                transfer_generation: 1,
                file_index: 0,
                rel_path: "root/empty".to_owned(),
            }),
            ControlFrame::FileVerifyAck(FileVerifyAck {
                session_id,
                transfer_generation: 1,
                file_index: 0,
                verified: true,
                error_code: None,
                reason: None,
            }),
            ControlFrame::TransferDone(TransferDone {
                session_id,
                transfer_generation: 1,
            }),
        ] {
            registry
                .ingest_control_frame(&frame)
                .expect("pre-ack frame is valid");
        }
        assert_eq!(registry.state(&session_id), Some(TransferState::Syncing));
        assert!(
            registry
                .machine(&session_id)
                .is_some_and(|machine| machine.done_seen())
        );

        let sessions = Arc::new(Mutex::new(registry));
        let ack = ControlFrame::TransferDoneAck(TransferDoneAck {
            session_id,
            transfer_generation: 1,
            ok: true,
            error_code: None,
        });
        let write_result =
            ingest_done_ack_after_confirmed_write(Arc::clone(&sessions), &ack, async {
                Err(NetError::io("injected_ack_write_failure"))
            })
            .await;
        assert!(write_result.is_err());

        let sessions = sessions.lock().await;
        assert_eq!(sessions.state(&session_id), Some(TransferState::Syncing));
        assert!(
            sessions
                .machine(&session_id)
                .is_some_and(|machine| machine.done_seen())
        );
    }
}
