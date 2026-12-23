// SPDX-License-Identifier: MIT OR Apache-2.0
//! `yamux` 多流复用驱动（规格 `01` §3）：一条 `TLS` 连接上的多路复用与流头绑定。
//!
//! - [`spawn_yamux`]：专属驱动任务持有 `yamux::Connection`，持续 `poll_next_inbound`，并响应开口请求；
//!   `poll_*` 的部分读写进度全部保存在 `Connection` 内部，取消（停机 / 拆除）即整体丢弃。
//! - 每条新流出站时**首先且仅首先**写出 `31 B` `GYS2` 流头，随后才承载帧序列；写入只在专属写出
//!   任务内进行——要么写完一帧，要么随连接整体拆除（丢弃整条流），绝不半帧续写。
//! - 入站流由 [`InboundStream`] 以取消安全方式读取（先读满流头再读帧），交给连接级闸门校验。

use gridyard_proto::ProtoError;
use gridyard_proto::frame::{Frame, FrameHeader};
use gridyard_proto::msg_type::MsgType;
use gridyard_proto::stream_header::{RawStreamHeader, STREAM_HEADER_LEN, StreamHeader};
use std::collections::{HashMap, HashSet};
use std::future::poll_fn;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::sync::{mpsc, oneshot};
use tokio_util::{
    compat::{Compat, FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt},
    sync::CancellationToken,
};

use crate::error::NetError;
use crate::framing::{FillBuffer, FrameReader, write_frame, write_stream_header};
use crate::tasks::TaskOwner;
use crate::tls::TransportStream;

/// 每条连接允许的并发流上限（`yamux` 配额；亦是接收窗口下限的乘数）。
pub(crate) const MAX_STREAMS: usize = 64;
/// 单条出站流的待写帧队列深度（数据流上即「在途块数」）。
pub(crate) const STREAM_WRITE_QUEUE: usize = 2;
/// `DisconnectPeer` 优雅 flush / `yamux::Connection::poll_close` 的总超时上限。
pub(crate) const GRACEFUL_CLOSE_TIMEOUT: Duration = Duration::from_millis(250);

/// 优雅关闭句柄：触发后停止接纳新流、排空已有写任务并有界执行 `yamux::Connection::poll_close`。
pub(crate) struct GracefulCloseHandle {
    /// 触发优雅排空与关闭。
    pub(crate) trigger: CancellationToken,
    /// `yamux` 驱动完成排空与 `poll_close`（或超时/取消）后收到回执。
    pub(crate) done: oneshot::Receiver<()>,
}

/// 一帧待写字节（帧头在写出任务内按协商版本编码）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OutFrame {
    /// 帧类型。
    pub msg_type: MsgType,
    /// `Flags`。
    pub flags: u16,
    /// 载荷。
    pub payload: Vec<u8>,
}

/// 一帧写请求；可选回执只在帧实际写完后确认。
struct WriteRequest {
    frame: OutFrame,
    written: Option<oneshot::Sender<Result<(), NetError>>>,
}

/// 出站流写句柄（投递到该流的专属写出任务；非取消安全的写入由任务保证）。
#[derive(Debug, Clone)]
pub(crate) struct StreamWriter {
    tx: mpsc::Sender<WriteRequest>,
}

impl StreamWriter {
    /// 投递一帧；写出任务已结束（流或连接被拆除）时返回 `Err`。
    pub(crate) async fn send(&self, frame: OutFrame) -> Result<(), NetError> {
        self.tx
            .send(WriteRequest {
                frame,
                written: None,
            })
            .await
            .map_err(|_| {
                NetError::new(
                    gridyard_proto::error_code::ErrorCode::PeerDisconnected,
                    "stream_closed",
                )
            })
    }

    /// 投递一帧并等到写出任务确认整帧已写完。
    pub(crate) async fn send_confirmed(&self, frame: OutFrame) -> Result<(), NetError> {
        let (reply, written) = oneshot::channel();
        self.tx
            .send(WriteRequest {
                frame,
                written: Some(reply),
            })
            .await
            .map_err(|_| {
                NetError::new(
                    gridyard_proto::error_code::ErrorCode::PeerDisconnected,
                    "stream_closed",
                )
            })?;
        written.await.map_err(|_| {
            NetError::new(
                gridyard_proto::error_code::ErrorCode::PeerDisconnected,
                "frame_write_ack_dropped",
            )
        })?
    }
}

/// 一次开口请求。
struct OpenRequest {
    header: StreamHeader,
    frames: mpsc::Receiver<WriteRequest>,
    reply: oneshot::Sender<Result<(), NetError>>,
}

/// 驱动的开口句柄。
#[derive(Debug, Clone)]
pub(crate) struct LinkOpener {
    open_tx: mpsc::Sender<OpenRequest>,
}

impl LinkOpener {
    /// 打开一条出站流：返回其写句柄；驱动已退出时返回 `Err`。
    pub(crate) async fn open(&self, header: StreamHeader) -> Result<StreamWriter, NetError> {
        let (tx, rx) = mpsc::channel::<WriteRequest>(STREAM_WRITE_QUEUE);
        let (reply_tx, reply_rx) = oneshot::channel();
        self.open_tx
            .send(OpenRequest {
                header,
                frames: rx,
                reply: reply_tx,
            })
            .await
            .map_err(|_| NetError::io("yamux_driver_gone"))?;
        reply_rx
            .await
            .map_err(|_| NetError::io("yamux_open_dropped"))??;
        Ok(StreamWriter { tx })
    }
}

fn conn_error(error: &yamux::ConnectionError) -> NetError {
    match error {
        yamux::ConnectionError::Io(e) => NetError::from(std::io::Error::new(e.kind(), "yamux io")),
        yamux::ConnectionError::Closed => NetError::new(
            gridyard_proto::error_code::ErrorCode::PeerDisconnected,
            "yamux_closed",
        ),
        _ => NetError::violation("yamux_connection_error"),
    }
}

/// 启动 `yamux` 驱动任务，返回开口句柄与有界优雅关闭句柄；入站流经 `inbound_tx` 交给连接级闸门。
pub(crate) fn spawn_yamux<T: TransportStream>(
    stream: T,
    mode: yamux::Mode,
    cancel: CancellationToken,
    tracker: Arc<TaskOwner>,
    inbound_tx: mpsc::Sender<yamux::Stream>,
    tap: crate::tap::TapContext,
) -> (LinkOpener, GracefulCloseHandle) {
    let (open_tx, open_rx) = mpsc::channel::<OpenRequest>(MAX_STREAMS.min(16));
    let graceful = CancellationToken::new();
    let driver_graceful = graceful.clone();
    let (done_tx, done_rx) = oneshot::channel();
    let (writers_tx, mut writers_rx) = mpsc::channel::<()>(1);
    let mut writers_guard = Some(writers_tx);
    let writer_tap = tap.clone();
    let mut config = yamux::Config::default();
    config
        .set_max_num_streams(MAX_STREAMS)
        .set_max_connection_receive_window(Some(MAX_STREAMS * 256 * 1024))
        .set_read_after_close(false);
    let writer_cancel = cancel.clone();
    let driver_tracker = Arc::clone(&tracker);
    tracker.spawn(async move {
        let mut connection = yamux::Connection::new(stream.compat(), config, mode);
        let mut open_rx = open_rx;
        enum Step {
            Cancelled,
            Graceful,
            Open(Option<OpenRequest>),
            Inbound(Option<Result<yamux::Stream, yamux::ConnectionError>>),
        }
        let mut graceful_close = false;
        loop {
            let step = tokio::select! {
                biased;
                _ = cancel.cancelled() => Step::Cancelled,
                _ = driver_graceful.cancelled() => Step::Graceful,
                request = open_rx.recv() => Step::Open(request),
                inbound = poll_fn(|cx| connection.poll_next_inbound(cx)) => Step::Inbound(inbound),
            };
            match step {
                Step::Cancelled => break,
                Step::Graceful => {
                    graceful_close = true;
                    break;
                }
                Step::Open(None) => break,
                Step::Open(Some(request)) => {
                    let ver = request.header.ver;
                    let opened = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => break,
                        _ = driver_graceful.cancelled() => {
                            let _ = request.reply.send(Err(NetError::new(
                                gridyard_proto::error_code::ErrorCode::PeerDisconnected,
                                "yamux_closing",
                            )));
                            graceful_close = true;
                            break;
                        }
                        opened = poll_fn(|cx| connection.poll_new_outbound(cx)) => opened,
                    };
                    match opened {
                        Ok(yamux_stream) => {
                            let writer_done_guard = writers_guard.clone();
                            driver_tracker.spawn(stream_writer(
                                yamux_stream,
                                request.header,
                                ver,
                                request.frames,
                                writer_cancel.clone(),
                                writer_tap.clone(),
                                writer_done_guard,
                            ));
                            let _ = request.reply.send(Ok(()));
                        }
                        Err(e) => {
                            let _ = request.reply.send(Err(conn_error(&e)));
                            break;
                        }
                    }
                }
                Step::Inbound(Some(Ok(yamux_stream))) => {
                    tokio::select! {
                        biased;
                        _ = cancel.cancelled() => {
                            drop(yamux_stream);
                            break;
                        }
                        _ = driver_graceful.cancelled() => {
                            drop(yamux_stream);
                            graceful_close = true;
                            break;
                        }
                        permit = inbound_tx.reserve() => match permit {
                            Ok(permit) => permit.send(yamux_stream),
                            Err(_) => {
                                drop(yamux_stream);
                                break;
                            }
                        },
                    }
                }
                Step::Inbound(Some(Err(e))) => {
                    tracing::debug!(target: "gridyard_net::link", error = %e, "yamux inbound stream error");
                    break;
                }
                Step::Inbound(None) => break,
            }
        }
        if graceful_close && !cancel.is_cancelled() {
            // 停止接收新开口请求，等待已有流写完并 flush/shutdown 后执行有界 poll_close。
            drop(open_rx);
            let _ = writers_guard.take();
            let drain_deadline = tokio::time::sleep(GRACEFUL_CLOSE_TIMEOUT);
            tokio::pin!(drain_deadline);
            let mut writers_open = true;
            while writers_open {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        drop(connection);
                        let _ = done_tx.send(());
                        return;
                    }
                    _ = &mut drain_deadline => break,
                    done = writers_rx.recv() => {
                        if done.is_none() {
                            writers_open = false;
                        }
                    }
                    inbound = poll_fn(|cx| connection.poll_next_inbound(cx)) => {
                        match inbound {
                            Some(Ok(yamux_stream)) => drop(yamux_stream),
                            Some(Err(_)) | None => break,
                        }
                    }
                }
            }
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {},
                _ = &mut drain_deadline => {},
                _ = poll_fn(|cx| connection.poll_close(cx)) => {},
            }
        }
        drop(connection);
        let _ = done_tx.send(());
    });
    (
        LinkOpener { open_tx },
        GracefulCloseHandle {
            trigger: graceful,
            done: done_rx,
        },
    )
}

/// 出站流写出任务：先写流头，再逐帧写出；随连接取消而确定性拆除。
async fn stream_writer(
    stream: yamux::Stream,
    header: StreamHeader,
    ver: u16,
    mut frames: mpsc::Receiver<WriteRequest>,
    cancel: CancellationToken,
    tap: crate::tap::TapContext,
    _done_guard: Option<mpsc::Sender<()>>,
) {
    #[cfg(any(test, feature = "audit-guard"))]
    let is_data_stream = matches!(
        header.kind,
        gridyard_proto::stream_header::StreamKind::FileData
    );
    let mut io = stream.compat();
    tap.record_header(&header.encode());
    let result = tokio::select! {
        biased;
        _ = cancel.cancelled() => return,
        result = write_stream_header(&mut io, header) => result,
    };
    if let Err(e) = result {
        tracing::debug!(target: "gridyard_net::link", reason = e.detail.as_str(), "stream header write failed");
        return;
    }
    #[cfg(any(test, feature = "audit-guard"))]
    let mut pacer = crate::audit::DataPacer::new();
    loop {
        let request = tokio::select! {
            biased;
            _ = cancel.cancelled() => return,
            request = frames.recv() => match request { Some(f) => f, None => break },
        };
        let WriteRequest { frame, written } = request;
        let (msg_type, flags, payload) = (frame.msg_type, frame.flags, frame.payload);
        #[cfg(any(test, feature = "audit-guard"))]
        let (flags, payload) = if is_data_stream {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return,
                result = crate::audit::transform_outbound_chunk(&mut pacer, flags, payload) => result,
            }
        } else {
            (flags, payload)
        };
        #[cfg(not(any(test, feature = "audit-guard")))]
        let _ = flags;
        let len = match u32::try_from(payload.len()) {
            Ok(len) => len,
            Err(_) => return,
        };
        let frame_header = match FrameHeader::new(ver, msg_type, flags, len) {
            Ok(h) => h,
            Err(_) => return,
        };
        tap.record_frame(msg_type, flags, &payload);
        let result = tokio::select! {
            biased;
            _ = cancel.cancelled() => return,
            result = write_frame(&mut io, frame_header, &payload) => result,
        };
        match result {
            Ok(()) => {
                if let Some(reply) = written {
                    let _ = reply.send(Ok(()));
                }
            }
            Err(error) => {
                if let Some(reply) = written {
                    let _ = reply.send(Err(error));
                }
                return;
            }
        }
    }
    tokio::select! {
        biased;
        _ = cancel.cancelled() => {},
        _ = async {
            let _ = io.flush().await;
            let _ = io.shutdown().await;
        } => {},
    }
}

/// 入站流事件。
#[derive(Debug)]
pub(crate) enum StreamEvent {
    /// 已读满 `31 B` 流头（尚未校验）。
    Header(RawStreamHeader),
    /// 已读满一帧（帧头已按协商值校验）。
    Frame(Frame),
}

/// 入站流轮询结果。
#[derive(Debug)]
pub(crate) enum StreamPoll {
    /// 流头或帧。
    Event(StreamEvent),
    /// 对端干净关闭了该流。
    Eof,
    /// 读取失败或流失同步。
    Failed(ProtoError),
}

/// 入站流：取消安全地「先读满流头，再逐帧读取」；写半区保留以便在同一流上回 `ChatAck`。
pub(crate) struct InboundStream {
    /// 连接内唯一标识。
    pub(crate) id: u64,
    reader: ReadHalf<Compat<yamux::Stream>>,
    _writer: Option<WriteHalf<Compat<yamux::Stream>>>,
    header: FillBuffer<STREAM_HEADER_LEN>,
    reader_frames: Option<FrameReader>,
    negotiated_ver: u16,
    done: bool,
}

impl InboundStream {
    /// 以分配好的标识包装一条入站流。
    pub(crate) fn new(id: u64, stream: yamux::Stream) -> Self {
        let (reader, writer) = tokio::io::split(stream.compat());
        Self {
            id,
            reader,
            _writer: Some(writer),
            header: FillBuffer::new(),
            reader_frames: None,
            negotiated_ver: gridyard_proto::frame::PROTO_VER_1_0,
            done: false,
        }
    }

    /// 轮询下一条事件；`Eof` / `Failed` 只返回一次。
    pub(crate) fn poll_event(&mut self, cx: &mut Context<'_>) -> Poll<StreamPoll> {
        if self.done {
            return Poll::Pending;
        }
        let Some(reader) = self.reader_frames.as_mut() else {
            return match self
                .header
                .poll_fill(cx, &mut self.reader, ProtoError::BadFrameHeader)
            {
                Poll::Pending => Poll::Pending,
                Poll::Ready(Err(e)) => {
                    self.done = true;
                    Poll::Ready(StreamPoll::Failed(e))
                }
                Poll::Ready(Ok(())) => match RawStreamHeader::decode(self.header.as_slice()) {
                    Ok(raw) => Poll::Ready(StreamPoll::Event(StreamEvent::Header(raw))),
                    Err(e) => {
                        self.done = true;
                        Poll::Ready(StreamPoll::Failed(e))
                    }
                },
            };
        };
        let ver = self.negotiated_ver;
        match reader.poll_read_frame(cx, &mut self.reader, ver) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Ok(Some(frame))) => {
                Poll::Ready(StreamPoll::Event(StreamEvent::Frame(frame)))
            }
            Poll::Ready(Ok(None)) => {
                self.done = true;
                Poll::Ready(StreamPoll::Eof)
            }
            Poll::Ready(Err(e)) => {
                self.done = true;
                Poll::Ready(StreamPoll::Failed(e))
            }
        }
    }

    /// 闸门已接受流头：进入帧阶段。
    pub(crate) fn accept_header(&mut self, negotiated_ver: u16) {
        self.negotiated_ver = negotiated_ver;
        self.reader_frames = Some(FrameReader::new());
    }
}

/// 入站流集合：按键轮询，支持闸门（未放行的流不被轮询，背压由 `yamux` 窗口承担）。
#[derive(Default)]
pub(crate) struct StreamSet {
    streams: HashMap<u64, InboundStream>,
    /// 被闸门暂缓轮询的流。
    gated: HashSet<u64>,
}

impl StreamSet {
    /// 插入一条新流。
    pub(crate) fn insert(&mut self, stream: InboundStream) {
        self.streams.insert(stream.id, stream);
    }

    /// 取出一条流（按标识）。
    pub(crate) fn take(&mut self, id: u64) -> Option<InboundStream> {
        self.gated.remove(&id);
        self.streams.remove(&id)
    }

    /// 借用一条流。
    pub(crate) fn get(&mut self, id: u64) -> Option<&mut InboundStream> {
        self.streams.get_mut(&id)
    }

    /// 设置 / 解除闸门。
    pub(crate) fn set_gated(&mut self, id: u64, gated: bool) {
        if gated {
            self.gated.insert(id);
        } else {
            self.gated.remove(&id);
        }
    }

    /// 轮询一条就绪事件（按标识升序，每轮各轮询一次）。
    pub(crate) fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<(u64, StreamPoll)> {
        for (id, stream) in self.streams.iter_mut() {
            if self.gated.contains(id) {
                continue;
            }
            if let Poll::Ready(event) = stream.poll_event(cx) {
                return Poll::Ready((*id, event));
            }
        }
        Poll::Pending
    }
}

#[cfg(test)]
mod write_ack_tests {
    //! 回归：`OutboundTap` 只在专属写出任务里、按**整帧写出顺序**记录控制帧。因此任何「发完就据此做
    //! 终止/断言」的路径，其回执语义必须覆盖到「帧真正被写出」：`StreamWriter::send` 只代表帧进入每流
    //! 写通道（可能尚未被写出任务处理），`StreamWriter::send_confirmed` 才代表整帧已写出。`SendRelayInvite`
    //! 曾使用前者（`write_control`），导致 `IssueRelayInvites` 在帧尚未写出时就回执，紧接的出站断言偶发读空
    //! （Oracle #6–#10 的 `RelayInvite` 可见性，line ~2066）。本回归在单线程运行时下确定性地区分两者语义。

    use std::pin::Pin;
    use std::sync::Arc;
    use std::task::{Context, Poll};
    use std::time::Duration;

    use gridyard_proto::control::LinkTier;
    use gridyard_proto::frame::PROTO_VER_1_0;
    use gridyard_proto::msg_type::MsgType;
    use gridyard_proto::stream_header::{StreamHeader, StreamKind};
    use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    use super::{OutFrame, spawn_yamux};
    use crate::api::PeerId;
    use crate::error::NetError;
    use crate::tap::{OutboundTap, RecordedKind, TapContext};
    use crate::tasks::TaskOwner;
    use crate::tls::TransportStream;

    /// 仅用于把 `yamux` 驱动接到内存 `duplex` 上的最小传输，不承担任何加密语义。
    struct DuplexTransport {
        io: tokio::io::DuplexStream,
    }

    impl AsyncRead for DuplexTransport {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.io).poll_read(cx, buf)
        }
    }

    impl AsyncWrite for DuplexTransport {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            Pin::new(&mut self.io).poll_write(cx, buf)
        }

        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.io).poll_flush(cx)
        }

        fn poll_shutdown(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
        ) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.io).poll_shutdown(cx)
        }
    }

    impl TransportStream for DuplexTransport {
        fn peer_pubkey(&self) -> [u8; crate::tls::PUBLIC_KEY_LEN] {
            [0x11; crate::tls::PUBLIC_KEY_LEN]
        }

        fn local_pubkey(&self) -> [u8; crate::tls::PUBLIC_KEY_LEN] {
            [0x22; crate::tls::PUBLIC_KEY_LEN]
        }

        fn path_tier(&self) -> LinkTier {
            LinkTier::Tier0Direct
        }

        fn export_keying_material(&self, output: &mut [u8]) -> Result<(), NetError> {
            if output.len() != crate::tls::EXPORTER_LEN {
                return Err(NetError::violation("exporter_length_must_be_32"));
            }
            output.copy_from_slice(&[0x33; crate::tls::EXPORTER_LEN]);
            Ok(())
        }

        fn remote_port(&self) -> Option<u16> {
            None
        }
    }

    fn recorded_invites(tap: &OutboundTap, peer: &PeerId) -> usize {
        tap.frames_for(peer)
            .iter()
            .filter(|frame| {
                matches!(&frame.kind, RecordedKind::Control { msg_type, .. }
                    if *msg_type == MsgType::RelayInvite.to_u16())
            })
            .count()
    }

    #[tokio::test]
    async fn relay_invite_write_ack_must_cover_actual_frame_write() {
        // 单线程运行时：`send()` 若在写通道未满时立即就绪，则当前任务不会让出，写出任务尚未运行，
        // 于是「帧未被写出」的状态是确定的，可稳定区分 `send` 与 `send_confirmed`。
        let (client_io, _server_keepalive) = tokio::io::duplex(64 * 1024);
        let tap = Arc::new(OutboundTap::new());
        let owner = Arc::new(TaskOwner::new());
        let (_inbound_tx, _inbound_rx) = mpsc::channel(8);
        let cancel = CancellationToken::new();
        let peer = PeerId::from_bytes([0x11; 32]);

        let (opener, _graceful) = spawn_yamux(
            DuplexTransport { io: client_io },
            yamux::Mode::Client,
            cancel.clone(),
            Arc::clone(&owner),
            _inbound_tx,
            TapContext {
                tap: Some(Arc::clone(&tap)),
                peer,
                tier: LinkTier::Tier0Direct,
            },
        );
        let header = StreamHeader::connection(PROTO_VER_1_0, StreamKind::Control, 1);

        for iteration in 0..16 {
            let writer = opener.open(header).await.expect("open control stream");
            let before = recorded_invites(&tap, &peer);

            // 旧 `SendRelayInvite` 使用的正是这条路径：仅入队即回执。
            writer
                .send(OutFrame {
                    msg_type: MsgType::RelayInvite,
                    flags: 0,
                    payload: b"{\"invite\":\"queued-only\"}".to_vec(),
                })
                .await
                .expect("queue control frame");
            assert_eq!(
                recorded_invites(&tap, &peer),
                before,
                "iteration {iteration}: StreamWriter::send must not be treated as a completed write \
                 (frame only enqueued; reply fired before the frame was written/recorded)"
            );

            // 修复后的 `SendRelayInvite` 使用的路径：等整帧真正写出后才回执。
            writer
                .send_confirmed(OutFrame {
                    msg_type: MsgType::RelayInvite,
                    flags: 0,
                    payload: b"{\"invite\":\"confirmed-write\"}".to_vec(),
                })
                .await
                .expect("confirmed control write");
            assert!(
                recorded_invites(&tap, &peer) > before,
                "iteration {iteration}: StreamWriter::send_confirmed must complete the actual frame write"
            );

            drop(writer);
        }

        cancel.cancel();
        let _ = owner.drain(Duration::from_secs(2)).await;
    }

    #[tokio::test]
    async fn graceful_close_flushes_confirmed_frame_to_peer_and_bounds_stalled_peer() {
        use tokio::io::AsyncReadExt;
        use tokio_util::compat::{FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt};

        // 1) 正常对端：send_confirmed 后立刻触发 graceful close，对端须完整读到流头与帧载荷。
        let (client_io, server_io) = tokio::io::duplex(64 * 1024);
        let owner = Arc::new(TaskOwner::new());
        let (inbound_tx, _inbound_rx) = mpsc::channel(8);
        let cancel = CancellationToken::new();
        let peer = PeerId::from_bytes([0x11; 32]);
        let (opener, graceful) = spawn_yamux(
            DuplexTransport { io: client_io },
            yamux::Mode::Client,
            cancel.clone(),
            Arc::clone(&owner),
            inbound_tx,
            TapContext {
                tap: None,
                peer,
                tier: LinkTier::Tier0Direct,
            },
        );

        let reader_task = tokio::spawn(async move {
            let mut conn = yamux::Connection::new(
                DuplexTransport { io: server_io }.compat(),
                yamux::Config::default(),
                yamux::Mode::Server,
            );
            let mut stream = std::future::poll_fn(|cx| conn.poll_next_inbound(cx))
                .await
                .expect("expected inbound stream")
                .expect("inbound stream ok")
                .compat();
            let mut buf = Vec::new();
            let driver = async {
                while let Some(res) = std::future::poll_fn(|cx| conn.poll_next_inbound(cx)).await {
                    if res.is_err() {
                        break;
                    }
                }
            };
            tokio::select! {
                _ = stream.read_to_end(&mut buf) => {},
                _ = driver => {},
            }
            buf
        });

        let payload = b"{\"final\":\"must-arrive\"}".to_vec();
        let header = StreamHeader::connection(PROTO_VER_1_0, StreamKind::Control, 1);
        let writer = opener.open(header).await.expect("open control stream");
        writer
            .send_confirmed(OutFrame {
                msg_type: MsgType::RelayInvite,
                flags: 0,
                payload: payload.clone(),
            })
            .await
            .expect("confirmed write");
        drop(writer);
        graceful.trigger.cancel();
        tokio::time::timeout(Duration::from_secs(2), graceful.done)
            .await
            .expect("graceful close finishes cleanly")
            .expect("graceful done sender alive");
        cancel.cancel();

        let received = tokio::time::timeout(Duration::from_secs(2), reader_task)
            .await
            .expect("reader finishes")
            .expect("reader joins");
        assert!(
            received
                .windows(payload.len())
                .any(|w| w == payload.as_slice()),
            "peer must receive the confirmed frame before EOF (received {} bytes)",
            received.len()
        );
        let _ = owner.drain(Duration::from_secs(2)).await;

        // 2) 卡死对端（满缓冲不读）：优雅关闭须在有界超时内返回，绝不无界阻塞。
        let (client_io, _stalled_server) = tokio::io::duplex(64);
        let owner = Arc::new(TaskOwner::new());
        let (inbound_tx, _inbound_rx) = mpsc::channel(8);
        let cancel = CancellationToken::new();
        let (_opener, graceful) = spawn_yamux(
            DuplexTransport { io: client_io },
            yamux::Mode::Client,
            cancel.clone(),
            Arc::clone(&owner),
            inbound_tx,
            TapContext {
                tap: None,
                peer,
                tier: LinkTier::Tier0Direct,
            },
        );
        let started = std::time::Instant::now();
        graceful.trigger.cancel();
        tokio::time::timeout(
            super::GRACEFUL_CLOSE_TIMEOUT + Duration::from_secs(1),
            graceful.done,
        )
        .await
        .expect("stalled graceful close must stay bounded")
        .expect("graceful done sender alive");
        assert!(started.elapsed() < super::GRACEFUL_CLOSE_TIMEOUT + Duration::from_secs(1));
        cancel.cancel();
        let _ = owner.drain(Duration::from_secs(2)).await;
    }
}
