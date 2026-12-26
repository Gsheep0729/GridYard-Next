// SPDX-License-Identifier: MIT OR Apache-2.0
//! 校内协调 Actor 与零落盘盲转发引擎。
//!
//! 关键不变量：
//! - 单写者 `CoordRelayActor` 独占 `TicketStore` / `PartitionDirectory` / `pending` / `active`，
//!   绝无 `Arc<Mutex<AppState>>` 跨 `.await`；
//! - 每次恰好读满 `10 B` 帧头并先校验 `Len <= MAX_RELAY_CONTROL_PAYLOAD (4096)` 再分配；
//! - `RelayReady` 发出后绝不注入任何 `Coord` / `Error` 帧，绝不终止内层 E2E TLS 1.3 RPK，
//!   绝不落盘、绝不记录载荷或票据内容；
//! - 所有任务登记入 `TaskTracker`，停机按「取消接入 → 撤销活跃对 → 排空汇合（有界超时）」收敛。

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gridyard_proto::control::{
    ControlMessage, Coord, ErrorFrame, RelayInvite, RelayJoin, RelayReady, RelayTicket,
};
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::frame::{FRAME_HEADER_LEN, Frame, FrameHeader, PROTO_VER_1_0, RawFrameHeader};
use gridyard_proto::json_scalar::SessionId;
use gridyard_proto::msg_type::{MAX_RELAY_CONTROL_PAYLOAD, MsgType};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};
use tokio::time::Instant;
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::config::{ServerConfig, ServerStats, is_lan_or_loopback};
use crate::directory::{CoordRequest, CoordResponse, PartitionDirectory};
use crate::error::ServerError;
use crate::tickets::TicketStore;
use crate::ws::accept_ws_stream;

/// Actor 命令队列容量。
const ACTOR_QUEUE_CAPACITY: usize = 128;
/// 拒收 `ErrorFrame` 写入超时。
const REJECT_WRITE_TIMEOUT: Duration = Duration::from_secs(1);
/// `RelayReady` 双腿并发写入超时。
const READY_WRITE_TIMEOUT: Duration = Duration::from_secs(3);
/// `Coord` 应答写入超时。
const COORD_WRITE_TIMEOUT: Duration = Duration::from_secs(2);
/// 令牌桶突发下限（保证小型 TLS 握手帧不被人工切碎延迟）。
const MIN_BUCKET_BURST_BYTES: u64 = 64 * 1024;

/// 统一异步字节流特征（TCP / WS / WSS 共用同一管线）。
pub(crate) trait RelayIo: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> RelayIo for T {}
pub(crate) type BoxStream = Box<dyn RelayIo>;

/// Unix 纪元毫秒（时钟异常早于纪元时返回 `0`）。
pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// 无锁原子统计计数器（绝不包含载荷、令牌或票据明文）。
#[derive(Debug, Default)]
pub(crate) struct ServerCounters {
    pub(crate) active_pairs: AtomicUsize,
    pub(crate) pending_pairs: AtomicUsize,
    pub(crate) live_connections: AtomicUsize,
    pub(crate) issued_tickets: AtomicUsize,
    pub(crate) registered_peers: AtomicUsize,
    pub(crate) active_partitions: AtomicUsize,
    pub(crate) pairs_matched: AtomicU64,
    pub(crate) bytes_relayed: AtomicU64,
    pub(crate) rejected_malformed: AtomicU64,
    pub(crate) rejected_invalid: AtomicU64,
    pub(crate) rejected_role_mismatch: AtomicU64,
    pub(crate) rejected_expired: AtomicU64,
    pub(crate) rejected_replayed: AtomicU64,
    pub(crate) rejected_capacity: AtomicU64,
    pub(crate) coord_requests: AtomicU64,
    pub(crate) coord_rejected: AtomicU64,
    pub(crate) ws_connections: AtomicU64,
}

impl ServerCounters {
    pub(crate) fn snapshot(&self) -> ServerStats {
        ServerStats {
            active_pairs: self.active_pairs.load(Ordering::Relaxed),
            pending_pairs: self.pending_pairs.load(Ordering::Relaxed),
            live_connections: self.live_connections.load(Ordering::Relaxed),
            issued_tickets: self.issued_tickets.load(Ordering::Relaxed),
            registered_peers: self.registered_peers.load(Ordering::Relaxed),
            active_partitions: self.active_partitions.load(Ordering::Relaxed),
            pairs_matched: self.pairs_matched.load(Ordering::Relaxed),
            bytes_relayed: self.bytes_relayed.load(Ordering::Relaxed),
            rejected_malformed: self.rejected_malformed.load(Ordering::Relaxed),
            rejected_invalid: self.rejected_invalid.load(Ordering::Relaxed),
            rejected_role_mismatch: self.rejected_role_mismatch.load(Ordering::Relaxed),
            rejected_expired: self.rejected_expired.load(Ordering::Relaxed),
            rejected_replayed: self.rejected_replayed.load(Ordering::Relaxed),
            rejected_capacity: self.rejected_capacity.load(Ordering::Relaxed),
            coord_requests: self.coord_requests.load(Ordering::Relaxed),
            coord_rejected: self.coord_rejected.load(Ordering::Relaxed),
            ws_connections: self.ws_connections.load(Ordering::Relaxed),
        }
    }

    fn record_reject(&self, code: &ErrorCode) {
        let counter = match code {
            ErrorCode::TicketMalformed => &self.rejected_malformed,
            ErrorCode::TicketInvalid => &self.rejected_invalid,
            ErrorCode::TicketRoleMismatch => &self.rejected_role_mismatch,
            ErrorCode::TicketExpired => &self.rejected_expired,
            ErrorCode::TicketReplayed => &self.rejected_replayed,
            ErrorCode::TicketRejected => &self.rejected_capacity,
            _ => &self.rejected_malformed,
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }
}

/// RAII 计数与信号量许可守卫；drop 时同步归还并发槽位。
struct ConnGuard {
    counters: Arc<ServerCounters>,
    _permit: OwnedSemaphorePermit,
}

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.counters
            .live_connections
            .fetch_sub(1, Ordering::Relaxed);
    }
}

/// 托管的连接与并发槽位；可拆出底层流而不提前释放并发槽位。
pub(crate) struct OwnedConn {
    stream: BoxStream,
    guard: ConnGuard,
}

impl OwnedConn {
    fn new(stream: BoxStream, counters: Arc<ServerCounters>, permit: OwnedSemaphorePermit) -> Self {
        counters.live_connections.fetch_add(1, Ordering::Relaxed);
        Self {
            stream,
            guard: ConnGuard {
                counters,
                _permit: permit,
            },
        }
    }
}

struct PendingLeg {
    conn: OwnedConn,
    ticket: RelayTicket,
    since: Instant,
}

pub(crate) enum ActorCmd {
    IssuePair {
        session_id: SessionId,
        relay_addr: String,
        reply: oneshot::Sender<Result<(RelayInvite, RelayInvite), ServerError>>,
    },
    Join {
        conn: OwnedConn,
        join: RelayJoin,
    },
    Coord {
        conn: OwnedConn,
        coord: Coord,
        relay_addr: String,
    },
    Done {
        session_id: SessionId,
    },
}

/// 运行中服务的内部句柄组件。
pub(crate) struct SpawnedServer {
    pub(crate) local_addr: SocketAddr,
    pub(crate) ws_local_addr: Option<SocketAddr>,
    pub(crate) cmd_tx: mpsc::Sender<ActorCmd>,
    pub(crate) counters: Arc<ServerCounters>,
    pub(crate) cancel: CancellationToken,
    pub(crate) tracker: TaskTracker,
    pub(crate) drain_timeout: Duration,
}

/// 启动 TCP 监听、可选 WS/WSS 监听与单写者协调 Actor。
pub(crate) async fn spawn_server(
    config: ServerConfig,
    tls_acceptor: Option<TlsAcceptor>,
) -> Result<SpawnedServer, ServerError> {
    config.validate()?;
    let tcp_listener = TcpListener::bind(config.bind_addr).await?;
    let local_addr = tcp_listener.local_addr()?;

    let (ws_listener, ws_local_addr) = match config.wss_bind_addr {
        Some(addr) => {
            let listener = TcpListener::bind(addr).await?;
            let bound = listener.local_addr()?;
            (Some(listener), Some(bound))
        }
        None => (None, None),
    };

    let tickets = TicketStore::new(
        config.ticket_ttl_ms,
        config.max_pairs,
        config.max_issued_tickets,
    )?;
    let directory = PartitionDirectory::new(
        config.max_partitions,
        config.max_peers_per_partition,
        config.directory_ttl_ms,
        config.coord_rate_burst,
        config.coord_rate_per_sec,
        config.require_lan_or_loopback,
        config.require_directory_pop,
        config.directory_pop_max_skew_ms,
        config.partition_tokens.clone(),
    );

    let (cmd_tx, cmd_rx) = mpsc::channel(ACTOR_QUEUE_CAPACITY);
    let counters = Arc::new(ServerCounters::default());
    let permits = Arc::new(Semaphore::new(config.max_connections));
    let cancel = CancellationToken::new();
    let tracker = TaskTracker::new();
    let drain_timeout = Duration::from_millis(config.drain_timeout_ms);
    let preface_timeout = Duration::from_millis(config.preface_timeout_ms);
    let default_relay_addr = local_addr.to_string();

    let actor = CoordRelayActor {
        config: config.clone(),
        cmd_tx: cmd_tx.clone(),
        cmd_rx,
        cancel: cancel.clone(),
        tracker: tracker.clone(),
        counters: Arc::clone(&counters),
        tickets,
        directory,
        pending: HashMap::new(),
        active: HashMap::new(),
        default_relay_addr: default_relay_addr.clone(),
    };
    tracker.spawn(actor.run());

    tracker.spawn(accept_tcp_loop(
        tcp_listener,
        cmd_tx.clone(),
        Arc::clone(&permits),
        Arc::clone(&counters),
        cancel.clone(),
        tracker.clone(),
        preface_timeout,
        config.require_lan_or_loopback,
        default_relay_addr.clone(),
    ));

    if let Some(listener) = ws_listener {
        let ws_relay_addr = ws_local_addr
            .map(|a| a.to_string())
            .unwrap_or_else(|| default_relay_addr.clone());
        tracker.spawn(accept_ws_loop(
            listener,
            tls_acceptor,
            cmd_tx.clone(),
            Arc::clone(&permits),
            Arc::clone(&counters),
            cancel.clone(),
            tracker.clone(),
            preface_timeout,
            config.require_lan_or_loopback,
            ws_relay_addr,
        ));
    }

    Ok(SpawnedServer {
        local_addr,
        ws_local_addr,
        cmd_tx,
        counters,
        cancel,
        tracker,
        drain_timeout,
    })
}

#[allow(clippy::too_many_arguments)]
async fn accept_tcp_loop(
    listener: TcpListener,
    cmd_tx: mpsc::Sender<ActorCmd>,
    permits: Arc<Semaphore>,
    counters: Arc<ServerCounters>,
    cancel: CancellationToken,
    tracker: TaskTracker,
    preface_timeout: Duration,
    require_lan: bool,
    relay_addr: String,
) {
    loop {
        let accepted = tokio::select! {
            biased;
            _ = cancel.cancelled() => break,
            res = listener.accept() => res,
        };
        let Ok((stream, remote)) = accepted else {
            if cancel.is_cancelled() {
                break;
            }
            tracing::warn!(target: "gridyard_server::relay", "transient tcp accept error; retrying");
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_millis(20)) => continue,
            }
        };
        if require_lan && !is_lan_or_loopback(remote.ip()) {
            counters.rejected_capacity.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        let Ok(permit) = Arc::clone(&permits).try_acquire_owned() else {
            counters.rejected_capacity.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        let _ = stream.set_nodelay(true);
        let conn = OwnedConn::new(Box::new(stream), Arc::clone(&counters), permit);
        let tx = cmd_tx.clone();
        let c = cancel.clone();
        let ctrs = Arc::clone(&counters);
        let raddr = relay_addr.clone();
        tracker.spawn(async move {
            handle_preface(conn, tx, ctrs, c, preface_timeout, raddr).await;
        });
    }
}

#[allow(clippy::too_many_arguments)]
async fn accept_ws_loop(
    listener: TcpListener,
    tls_acceptor: Option<TlsAcceptor>,
    cmd_tx: mpsc::Sender<ActorCmd>,
    permits: Arc<Semaphore>,
    counters: Arc<ServerCounters>,
    cancel: CancellationToken,
    tracker: TaskTracker,
    preface_timeout: Duration,
    require_lan: bool,
    relay_addr: String,
) {
    loop {
        let accepted = tokio::select! {
            biased;
            _ = cancel.cancelled() => break,
            res = listener.accept() => res,
        };
        let Ok((stream, remote)) = accepted else {
            if cancel.is_cancelled() {
                break;
            }
            tracing::warn!(target: "gridyard_server::relay", "transient tcp accept error; retrying");
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_millis(20)) => continue,
            }
        };
        if require_lan && !is_lan_or_loopback(remote.ip()) {
            counters.rejected_capacity.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        let Ok(permit) = Arc::clone(&permits).try_acquire_owned() else {
            counters.rejected_capacity.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        counters.ws_connections.fetch_add(1, Ordering::Relaxed);
        let _ = stream.set_nodelay(true);
        let acceptor = tls_acceptor.clone();
        let tx = cmd_tx.clone();
        let c = cancel.clone();
        let ctrs = Arc::clone(&counters);
        let raddr = relay_addr.clone();
        tracker.spawn(async move {
            let boxed: Result<BoxStream, ServerError> = tokio::select! {
                biased;
                _ = c.cancelled() => return,
                res = async {
                    match acceptor {
                        Some(tls) => {
                            let tls_stream = tokio::time::timeout(preface_timeout, tls.accept(stream))
                                .await
                                .map_err(|_| ServerError::Tls("wss_tls_handshake_timeout".into()))?
                                .map_err(|_| ServerError::Tls("wss_tls_handshake_failed".into()))?;
                            let ws = accept_ws_stream(tls_stream, preface_timeout).await?;
                            Ok(Box::new(ws) as BoxStream)
                        }
                        None => {
                            let ws = accept_ws_stream(stream, preface_timeout).await?;
                            Ok(Box::new(ws) as BoxStream)
                        }
                    }
                } => res,
            };
            let Ok(io) = boxed else {
                drop(permit);
                return;
            };
            let conn = OwnedConn::new(io, Arc::clone(&ctrs), permit);
            handle_preface(conn, tx, ctrs, c, preface_timeout, raddr).await;
        });
    }
}

enum Preface {
    Join(RelayJoin),
    Coord(Coord),
}

async fn handle_preface(
    mut conn: OwnedConn,
    cmd_tx: mpsc::Sender<ActorCmd>,
    counters: Arc<ServerCounters>,
    cancel: CancellationToken,
    preface_timeout: Duration,
    relay_addr: String,
) {
    let result = tokio::select! {
        biased;
        _ = cancel.cancelled() => return,
        res = tokio::time::timeout(preface_timeout, read_preface(&mut conn.stream)) => res,
    };
    let preface = match result {
        Ok(Ok(p)) => p,
        Ok(Err(err)) => {
            let code = err.error_code();
            let detail = match err {
                ServerError::Protocol { detail, .. } => detail,
                _ => "preface_read_failed".to_owned(),
            };
            counters.record_reject(&code);
            reject_conn(conn, code, detail, cancel).await;
            return;
        }
        Err(_) => {
            counters.record_reject(&ErrorCode::TicketMalformed);
            reject_conn(
                conn,
                ErrorCode::TicketMalformed,
                "preface_timeout".to_owned(),
                cancel,
            )
            .await;
            return;
        }
    };
    let cmd = match preface {
        Preface::Join(join) => ActorCmd::Join { conn, join },
        Preface::Coord(coord) => ActorCmd::Coord {
            conn,
            coord,
            relay_addr,
        },
    };
    tokio::select! {
        biased;
        _ = cancel.cancelled() => {},
        _ = cmd_tx.send(cmd) => {},
    }
}

/// 严格读满 `10 B` 帧头、先校验类型与长度上限再分配载荷，绝不越界预读 E2E TLS 字节。
async fn read_preface(stream: &mut BoxStream) -> Result<Preface, ServerError> {
    let mut raw_hdr = [0u8; FRAME_HEADER_LEN];
    stream.read_exact(&mut raw_hdr).await.map_err(|_| {
        ServerError::protocol(ErrorCode::TicketMalformed, "preface_header_incomplete")
    })?;
    let header = FrameHeader::validate(&RawFrameHeader::decode_exact(raw_hdr), PROTO_VER_1_0)
        .map_err(|e| ServerError::protocol(e.code(), "preface_header_invalid"))?;
    if !matches!(header.msg_type, MsgType::RelayJoin | MsgType::Coord) {
        return Err(ServerError::protocol(
            ErrorCode::TicketMalformed,
            "preface_msg_type_unexpected",
        ));
    }
    if header.len > MAX_RELAY_CONTROL_PAYLOAD {
        return Err(ServerError::protocol(
            ErrorCode::PayloadTooLarge,
            "preface_payload_too_large",
        ));
    }
    let mut payload = vec![0u8; header.len as usize];
    stream.read_exact(&mut payload).await.map_err(|_| {
        ServerError::protocol(ErrorCode::TicketMalformed, "preface_payload_incomplete")
    })?;
    match header.msg_type {
        MsgType::RelayJoin => {
            let join = RelayJoin::from_payload(&payload, &[0; 32]).map_err(|_| {
                ServerError::protocol(ErrorCode::TicketMalformed, "relay_join_codec")
            })?;
            Ok(Preface::Join(join))
        }
        MsgType::Coord => {
            let coord = Coord::from_payload(&payload, &[0; 32])
                .map_err(|_| ServerError::protocol(ErrorCode::CodecError, "coord_codec"))?;
            Ok(Preface::Coord(coord))
        }
        _ => Err(ServerError::protocol(
            ErrorCode::TicketMalformed,
            "preface_msg_type_unexpected",
        )),
    }
}

async fn send_message<M: ControlMessage>(
    stream: &mut BoxStream,
    message: &M,
) -> Result<(), ServerError> {
    let payload = message
        .to_payload()
        .map_err(|e| ServerError::protocol(e.code(), "frame_encode_failed"))?;
    let bytes = Frame::encode(PROTO_VER_1_0, M::MSG_TYPE, 0, &payload)
        .map_err(|e| ServerError::protocol(e.code(), "frame_encode_failed"))?;
    stream.write_all(&bytes).await?;
    stream.flush().await?;
    Ok(())
}

async fn reject_conn(
    mut conn: OwnedConn,
    code: ErrorCode,
    detail: String,
    cancel: CancellationToken,
) {
    let frame = ErrorFrame {
        session_id: None,
        transfer_generation: None,
        error_code: code,
        detail: Some(detail),
    };
    tokio::select! {
        biased;
        _ = cancel.cancelled() => {},
        _ = tokio::time::timeout(REJECT_WRITE_TIMEOUT, async {
            let _ = send_message(&mut conn.stream, &frame).await;
            let _ = conn.stream.shutdown().await;
        }) => {},
    }
}

struct CoordRelayActor {
    config: ServerConfig,
    cmd_tx: mpsc::Sender<ActorCmd>,
    cmd_rx: mpsc::Receiver<ActorCmd>,
    cancel: CancellationToken,
    tracker: TaskTracker,
    counters: Arc<ServerCounters>,
    tickets: TicketStore,
    directory: PartitionDirectory,
    pending: HashMap<SessionId, PendingLeg>,
    active: HashMap<SessionId, CancellationToken>,
    default_relay_addr: String,
}

impl CoordRelayActor {
    async fn run(mut self) {
        let mut sweep = tokio::time::interval(Duration::from_millis(self.config.sweep_period_ms));
        sweep.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = self.cancel.cancelled() => break,
                cmd = self.cmd_rx.recv() => match cmd {
                    Some(ActorCmd::IssuePair { session_id, relay_addr, reply }) => {
                        let res = self.tickets.issue_pair(session_id, &relay_addr, now_ms());
                        if let Err(ref err) = res {
                            self.counters.record_reject(&err.error_code());
                        }
                        self.sync_gauges();
                        let _ = reply.send(res);
                    }
                    Some(ActorCmd::Join { conn, join }) => {
                        self.handle_join(conn, join);
                        self.sync_gauges();
                    }
                    Some(ActorCmd::Coord { conn, coord, relay_addr }) => {
                        self.handle_coord(conn, coord, relay_addr);
                        self.sync_gauges();
                    }
                    Some(ActorCmd::Done { session_id }) => {
                        self.active.remove(&session_id);
                        self.tickets.release_slot(session_id);
                        self.sync_gauges();
                    }
                    None => break,
                },
                _ = sweep.tick() => {
                    self.run_sweep();
                    self.sync_gauges();
                }
            }
        }
        self.cancel.cancel();
        self.cmd_rx.close();
        while self.cmd_rx.try_recv().is_ok() {}
        self.pending.clear();
        for token in self.active.into_values() {
            token.cancel();
        }
        self.active = HashMap::new();
        self.sync_gauges();
    }

    fn sync_gauges(&self) {
        self.counters
            .active_pairs
            .store(self.active.len(), Ordering::Relaxed);
        self.counters
            .pending_pairs
            .store(self.pending.len(), Ordering::Relaxed);
        self.counters
            .issued_tickets
            .store(self.tickets.issued_count(), Ordering::Relaxed);
        self.counters
            .registered_peers
            .store(self.directory.registered_peers(), Ordering::Relaxed);
        self.counters
            .active_partitions
            .store(self.directory.active_partitions(), Ordering::Relaxed);
    }

    fn run_sweep(&mut self) {
        let now = now_ms();
        let idle = Duration::from_millis(self.config.pending_idle_ms);
        let expired_pending: Vec<SessionId> = self
            .pending
            .iter()
            .filter(|(_, leg)| leg.since.elapsed() >= idle || leg.ticket.expires_at_ms <= now)
            .map(|(sid, _)| *sid)
            .collect();
        for sid in expired_pending {
            self.pending.remove(&sid);
            self.tickets.tombstone_session(sid);
        }
        let pending_ids: HashSet<SessionId> = self.pending.keys().copied().collect();
        let active_ids: HashSet<SessionId> = self.active.keys().copied().collect();
        self.tickets.sweep(now, &pending_ids, &active_ids);
        self.directory.sweep(now);
    }

    fn handle_join(&mut self, conn: OwnedConn, join: RelayJoin) {
        let now = now_ms();
        let sid = join.ticket.session_id;
        let pending_role = self.pending.get(&sid).map(|leg| leg.ticket.role);
        let is_active = self.active.contains_key(&sid);
        if let Err(err) = self
            .tickets
            .consume_join(&join, pending_role, is_active, now)
        {
            let code = err.error_code();
            let detail = match err {
                ServerError::Protocol { detail, .. } => detail,
                _ => "relay_join_rejected".to_owned(),
            };
            self.counters.record_reject(&code);
            self.tracker
                .spawn(reject_conn(conn, code, detail, self.cancel.clone()));
            return;
        }
        if let Some(first) = self.pending.remove(&sid) {
            let pair_cancel = self.cancel.child_token();
            self.active.insert(sid, pair_cancel.clone());
            let tx = self.cmd_tx.clone();
            let counters = Arc::clone(&self.counters);
            let buffer_bytes = self.config.forward_buffer_bytes;
            let bytes_per_sec = self.config.forward_bytes_per_sec;
            self.tracker.spawn(async move {
                relay_pair(
                    first.conn,
                    first.ticket,
                    conn,
                    join.ticket,
                    pair_cancel.clone(),
                    counters,
                    buffer_bytes,
                    bytes_per_sec,
                )
                .await;
                // 绝不因瞬时队列满丢弃 Done 而永久泄漏 max_pairs 槽位（仅在自身被停机取消时放弃）。
                tokio::select! {
                    biased;
                    _ = pair_cancel.cancelled() => {},
                    _ = tx.send(ActorCmd::Done { session_id: sid }) => {},
                }
            });
        } else if self.pending.len().saturating_add(self.active.len()) < self.config.max_pairs {
            self.pending.insert(
                sid,
                PendingLeg {
                    conn,
                    ticket: join.ticket,
                    since: Instant::now(),
                },
            );
        } else {
            self.tickets.tombstone_session(sid);
            self.counters.record_reject(&ErrorCode::TicketRejected);
            self.tracker.spawn(reject_conn(
                conn,
                ErrorCode::TicketRejected,
                "relay_capacity".to_owned(),
                self.cancel.clone(),
            ));
        }
    }

    fn handle_coord(&mut self, conn: OwnedConn, coord: Coord, relay_addr: String) {
        self.counters.coord_requests.fetch_add(1, Ordering::Relaxed);
        let now = now_ms();
        let addr_for_issue = if relay_addr.is_empty() {
            self.default_relay_addr.clone()
        } else {
            relay_addr
        };
        let result = self.dispatch_coord(&coord, &addr_for_issue, now);
        match result {
            Ok(resp) => match resp.to_coord() {
                Ok(frame) => {
                    let cancel = self.cancel.clone();
                    self.tracker
                        .spawn(send_coord_and_close(conn, frame, cancel));
                }
                Err(err) => {
                    self.counters.coord_rejected.fetch_add(1, Ordering::Relaxed);
                    self.tracker.spawn(reject_conn(
                        conn,
                        err.error_code(),
                        "coord_response_encode".to_owned(),
                        self.cancel.clone(),
                    ));
                }
            },
            Err(err) => {
                self.counters.coord_rejected.fetch_add(1, Ordering::Relaxed);
                let code = err.error_code();
                let detail = match err {
                    ServerError::Protocol { detail, .. } => detail,
                    _ => "coord_rejected".to_owned(),
                };
                self.tracker
                    .spawn(reject_conn(conn, code, detail, self.cancel.clone()));
            }
        }
    }

    fn dispatch_coord(
        &mut self,
        coord: &Coord,
        relay_addr: &str,
        now_ms: u64,
    ) -> Result<CoordResponse, ServerError> {
        let req = CoordRequest::from_coord(coord)?;
        match req {
            CoordRequest::Register {
                partition,
                auth_token,
                peer_id,
                device_name,
                addrs,
                pop,
            } => {
                let context =
                    serde_json::to_vec(&(device_name.as_str(), &addrs)).map_err(|_| {
                        ServerError::protocol(ErrorCode::CodecError, "pop_context_encode")
                    })?;
                self.directory.authorize(
                    &partition,
                    peer_id,
                    auth_token.as_deref(),
                    pop.as_ref(),
                    "register",
                    &context,
                    now_ms,
                )?;
                let ttl_ms = self.directory.register_peer(
                    &partition,
                    peer_id,
                    device_name,
                    addrs,
                    now_ms,
                )?;
                Ok(CoordResponse::RegisterOk {
                    partition,
                    peer_id,
                    ttl_ms,
                })
            }
            CoordRequest::List {
                partition,
                auth_token,
                peer_id,
                pop,
            } => {
                self.directory.authorize(
                    &partition,
                    peer_id,
                    auth_token.as_deref(),
                    pop.as_ref(),
                    "list",
                    &[],
                    now_ms,
                )?;
                let peers = self.directory.list_peers(&partition, now_ms);
                Ok(CoordResponse::Peers { partition, peers })
            }
            CoordRequest::IssueRelay {
                partition,
                auth_token,
                peer_id,
                pop,
                target_peer_id,
                session_id,
            } => {
                let context = serde_json::to_vec(&(target_peer_id, session_id)).map_err(|_| {
                    ServerError::protocol(ErrorCode::CodecError, "pop_context_encode")
                })?;
                self.directory.authorize(
                    &partition,
                    peer_id,
                    auth_token.as_deref(),
                    pop.as_ref(),
                    "issue_relay",
                    &context,
                    now_ms,
                )?;
                self.directory.verify_pair_in_partition(
                    &partition,
                    peer_id,
                    target_peer_id,
                    now_ms,
                )?;
                let sid = match session_id {
                    Some(s) => s,
                    None => self.tickets.random_session_id()?,
                };
                let (sender, receiver) = self.tickets.issue_pair(sid, relay_addr, now_ms)?;
                self.directory.enqueue(
                    &partition,
                    target_peer_id,
                    crate::directory::PendingInvite {
                        peer_id,
                        invite: receiver.clone(),
                    },
                );
                Ok(CoordResponse::RelayPair {
                    partition,
                    session_id: sid,
                    sender,
                    receiver,
                })
            }
            CoordRequest::PollInvites {
                partition,
                auth_token,
                peer_id,
                pop,
            } => {
                self.directory.authorize(
                    &partition,
                    peer_id,
                    auth_token.as_deref(),
                    pop.as_ref(),
                    "poll_invites",
                    &[],
                    now_ms,
                )?;
                let invites = self.directory.take_invites(&partition, peer_id, now_ms);
                Ok(CoordResponse::PendingInvites { partition, invites })
            }
            CoordRequest::Unregister {
                partition,
                auth_token,
                peer_id,
                pop,
            } => {
                self.directory.authorize(
                    &partition,
                    peer_id,
                    auth_token.as_deref(),
                    pop.as_ref(),
                    "unregister",
                    &[],
                    now_ms,
                )?;
                self.directory.unregister_peer(&partition, peer_id);
                Ok(CoordResponse::UnregisterOk { partition, peer_id })
            }
        }
    }
}

async fn send_coord_and_close(mut conn: OwnedConn, frame: Coord, cancel: CancellationToken) {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => {},
        _ = tokio::time::timeout(COORD_WRITE_TIMEOUT, async {
            let _ = send_message(&mut conn.stream, &frame).await;
            let _ = conn.stream.shutdown().await;
        }) => {},
    }
}

#[allow(clippy::too_many_arguments)]
async fn relay_pair(
    mut a: OwnedConn,
    a_ticket: RelayTicket,
    mut b: OwnedConn,
    b_ticket: RelayTicket,
    cancel: CancellationToken,
    counters: Arc<ServerCounters>,
    buffer_bytes: usize,
    bytes_per_sec: u64,
) {
    let a_ready = RelayReady {
        ticket_id: a_ticket.ticket_id,
        role: a_ticket.role,
    };
    let b_ready = RelayReady {
        ticket_id: b_ticket.ticket_id,
        role: b_ticket.role,
    };
    let ready = async {
        tokio::try_join!(
            send_message(&mut a.stream, &a_ready),
            send_message(&mut b.stream, &b_ready)
        )?;
        Ok::<(), ServerError>(())
    };
    let ready_res = tokio::select! {
        biased;
        _ = cancel.cancelled() => return,
        res = tokio::time::timeout(READY_WRITE_TIMEOUT, ready) => res,
    };
    if !matches!(ready_res, Ok(Ok(()))) {
        return;
    }
    counters.pairs_matched.fetch_add(1, Ordering::Relaxed);

    // 此后仅盲转发原始字节流（不解密 TLS、不解析帧、不落盘、不注入任何控制帧或错误帧）。
    let OwnedConn {
        stream: a_stream,
        guard: _a_guard,
    } = a;
    let OwnedConn {
        stream: b_stream,
        guard: _b_guard,
    } = b;
    let (ar, aw) = tokio::io::split(a_stream);
    let (br, bw) = tokio::io::split(b_stream);
    let mut ab = std::pin::pin!(pump(
        ar,
        bw,
        Arc::clone(&counters),
        buffer_bytes,
        bytes_per_sec
    ));
    let mut ba = std::pin::pin!(pump(br, aw, counters, buffer_bytes, bytes_per_sec));
    let mut ab_done = false;
    let mut ba_done = false;
    loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => return,
            res = &mut ab, if !ab_done => {
                ab_done = true;
                if res.is_err() || ba_done {
                    return;
                }
            }
            res = &mut ba, if !ba_done => {
                ba_done = true;
                if res.is_err() || ab_done {
                    return;
                }
            }
        }
    }
}

async fn pump<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    mut reader: R,
    mut writer: W,
    counters: Arc<ServerCounters>,
    buffer_bytes: usize,
    bytes_per_sec: u64,
) -> std::io::Result<()> {
    let mut buf = vec![0u8; buffer_bytes];
    let burst = u64::try_from(buffer_bytes)
        .unwrap_or(MIN_BUCKET_BURST_BYTES)
        .max(MIN_BUCKET_BURST_BYTES);
    let mut available: u64 = burst;
    let mut last_refill = Instant::now();
    loop {
        let count = reader.read(&mut buf).await?;
        if count == 0 {
            writer.flush().await?;
            writer.shutdown().await?;
            return Ok(());
        }
        let need = u64::try_from(count).unwrap_or(u64::MAX);
        // 整数令牌桶限流：按 `bytes_per_sec` 匀速放行，用 `u128` 规避溢出。
        let elapsed_ns = last_refill.elapsed().as_nanos().min(u128::from(u64::MAX));
        let refilled = elapsed_ns.saturating_mul(u128::from(bytes_per_sec)) / 1_000_000_000u128;
        if refilled > 0 {
            available = available
                .saturating_add(u64::try_from(refilled).unwrap_or(burst))
                .min(burst);
            last_refill = Instant::now();
        }
        if available < need {
            let deficit = u128::from(need.saturating_sub(available));
            let wait_ns = deficit
                .saturating_mul(1_000_000_000u128)
                .div_ceil(u128::from(bytes_per_sec));
            let wait_u64 = u64::try_from(wait_ns).unwrap_or(u64::MAX);
            tokio::time::sleep(Duration::from_nanos(wait_u64)).await;
            available = 0;
            last_refill = Instant::now();
        } else {
            available = available.saturating_sub(need);
        }
        writer.write_all(&buf[..count]).await?;
        writer.flush().await?;
        counters.bytes_relayed.fetch_add(need, Ordering::Relaxed);
    }
}
