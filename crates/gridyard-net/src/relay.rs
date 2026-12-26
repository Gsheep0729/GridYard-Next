// SPDX-License-Identifier: MIT OR Apache-2.0
//! 临时 Peer Relay：明文 rendezvous 后只复制 E2E TLS 密文，不终止 TLS、不访问文件系统。
//!
//! MAC 实现细则（规格 01 §14 授权于 T-011）：域分离标签 + sid(16 B) +
//! ticket_id(16 B) + role(1 B) + expires_at_ms(u64 BE)。宿主每次启动用 CSPRNG
//! 生成内存 HMAC-SHA256 密钥；端点只持有不透明票据，密钥从不分发/落盘。

use crate::{
    api::RelayHostInfo,
    config::{RELAY_FORWARD_BUFFER_BYTES, RELAY_MAX_PAIRS, RELAY_TICKET_TTL},
    counters::RelayCounterCell,
    error::NetError,
    node::NodeCtx,
    session::Role,
    tls::RpkStream,
    util::{is_lan_or_loopback, now_ms},
};
use gridyard_proto::{
    control::{
        ControlMessage, ErrorFrame, LinkTier, RelayInvite, RelayJoin, RelayReady, RelayRole,
        RelayTicket,
    },
    error_code::ErrorCode,
    frame::{FRAME_HEADER_LEN, FrameHeader, PROTO_VER_1_0, RawFrameHeader},
    json_scalar::{Hex64, SessionId},
    msg_type::{MAX_RELAY_CONTROL_PAYLOAD, MsgType},
};
use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot},
    task::JoinHandle,
    time::Instant,
};
use tokio_util::sync::CancellationToken;

const QUEUE: usize = 32;
const MAX_ISSUED_TICKETS: usize = 8192;
const MAC_DOMAIN: &[u8] = b"GridYard/RelayTicket/v1\0";
// 每条腿 32 MiB/s 的内部礼貌上限；与探测包速率（≤32 pkt/s）相互独立。
const FORWARD_BYTES_PER_SECOND: u64 = 32 * 1024 * 1024;

type Invites = (RelayInvite, RelayInvite);
type IssueReply = oneshot::Sender<Result<Invites, NetError>>;

fn error(code: ErrorCode, detail: &'static str) -> NetError {
    NetError::new(code, detail)
}
fn capacity() -> NetError {
    error(ErrorCode::TicketRejected, "relay_capacity")
}

/// 节点 Actor 持有的宿主句柄；关闭要显式 join。
pub(crate) struct RelayHost {
    pub(crate) info: RelayHostInfo,
    tx: mpsc::Sender<HostCmd>,
    cancel: CancellationToken,
    task: JoinHandle<()>,
}

impl RelayHost {
    pub(crate) fn start(ctx: Arc<NodeCtx>) -> Result<Self, NetError> {
        if !ctx.relay_host_authorized.load(Ordering::SeqCst) {
            return Err(error(
                ErrorCode::PermissionDenied,
                "relay_host_not_authorized",
            ));
        }
        let listener = crate::node::bind_listener(&ctx.config)?;
        let bound = listener.local_addr()?;
        let ip = ctx
            .config
            .announced_addrs
            .iter()
            .copied()
            .find(|ip| bound.is_ipv6() || ip.is_ipv4())
            .ok_or_else(|| error(ErrorCode::NoReachablePath, "relay_has_no_announced_address"))?;
        if !is_lan_or_loopback(ip) {
            return Err(error(
                ErrorCode::NoReachablePath,
                "relay_address_out_of_scope",
            ));
        }
        // `relay_ticket_ttl` 是**票据**有效期（自签发起算），不是宿主寿命：宿主显式授权开启后
        // 持续运行至 `StopRelayHost`/节点停机，避免把进行中的中继大流在票据 TTL 处中途拆掉。
        let ttl = ctx.config.params.relay_ticket_ttl.min(RELAY_TICKET_TTL);
        if ttl.is_zero()
            || ctx.config.params.relay_max_pairs == 0
            || ctx.config.params.relay_pending_idle.is_zero()
            || ctx.config.params.relay_sweep_period.is_zero()
            || ctx.config.params.relay_forward_buffer_bytes == 0
        {
            return Err(NetError::violation("invalid_relay_config"));
        }
        let mut key = [0u8; 32];
        SystemRandom::new()
            .fill(&mut key)
            .map_err(|_| NetError::io("relay_rng_failed"))?;
        // 只作建站时报文的参考时刻（票据签发时按 `now + ttl` 各自重算），不再代表宿主死线。
        let expires_at_ms =
            now_ms().saturating_add(u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX));
        let info = RelayHostInfo {
            addr: std::net::SocketAddr::new(ip, bound.port()),
            expires_at_ms,
        };
        let counters = Arc::new(RelayCounterCell::new());
        #[cfg(any(test, feature = "audit-guard"))]
        crate::audit::register_relay(&counters);
        let (tx, rx) = mpsc::channel(QUEUE);
        let cancel = ctx.cancel.child_token();
        let max_pairs = ctx.config.params.relay_max_pairs.min(RELAY_MAX_PAIRS);
        let actor = HostActor {
            ctx: Arc::clone(&ctx),
            listener,
            tx: tx.clone(),
            rx,
            cancel: cancel.clone(),
            counters,
            permits: Arc::new(Semaphore::new(max_pairs * 2)),
            key: hmac::Key::new(hmac::HMAC_SHA256, &key),
            info: info.clone(),
            ttl,
            max_pairs,
            issued: HashMap::new(),
            pending: HashMap::new(),
            active: HashMap::new(),
            slots: HashSet::new(),
        };
        let task = ctx.tracker.spawn(actor.run());
        Ok(Self {
            info,
            tx,
            cancel,
            task,
        })
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.cancel.is_cancelled() || self.tx.is_closed()
    }

    pub(crate) async fn issue(&self, session_id: SessionId) -> Result<Invites, NetError> {
        let (reply, rx) = oneshot::channel();
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => return Err(error(ErrorCode::TicketExpired, "relay_host_expired")),
            result = self.tx.send(HostCmd::Issue { session_id, reply }) => result.map_err(|_| NetError::io("relay_host_closed"))?,
        }
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => Err(error(ErrorCode::TicketExpired, "relay_host_expired")),
            result = rx => result.map_err(|_| NetError::io("relay_issue_reply_dropped"))?,
        }
    }

    pub(crate) async fn stop(self) -> Result<(), NetError> {
        self.cancel.cancel();
        self.task
            .await
            .map_err(|_| NetError::io("relay_host_join_failed"))
    }
}

struct Issued {
    ticket: RelayTicket,
    consumed: bool,
}
struct Pending {
    socket: Socket,
    ticket: RelayTicket,
    since: Instant,
}
struct Joined {
    socket: Socket,
    message: RelayJoin,
}
enum HostCmd {
    Issue {
        session_id: SessionId,
        reply: IssueReply,
    },
    Join(Box<Joined>),
    Done(SessionId),
}

/// RAII 管理实际 socket 与配额；计数下降意味着句柄确实已 drop。
struct Socket {
    stream: TcpStream,
    counters: Arc<RelayCounterCell>,
    _permit: OwnedSemaphorePermit,
}
impl Drop for Socket {
    fn drop(&mut self) {
        self.counters.live_sockets.fetch_sub(1, Ordering::Relaxed);
    }
}

struct HostActor {
    ctx: Arc<NodeCtx>,
    listener: TcpListener,
    tx: mpsc::Sender<HostCmd>,
    rx: mpsc::Receiver<HostCmd>,
    cancel: CancellationToken,
    counters: Arc<RelayCounterCell>,
    permits: Arc<Semaphore>,
    key: hmac::Key,
    info: RelayHostInfo,
    ttl: Duration,
    max_pairs: usize,
    issued: HashMap<String, Issued>,
    pending: HashMap<SessionId, Pending>,
    active: HashMap<SessionId, CancellationToken>,
    slots: HashSet<SessionId>,
}

fn mac_input(ticket: &RelayTicket) -> Result<Vec<u8>, NetError> {
    let id = SessionId::from_hex(&ticket.ticket_id)
        .ok_or_else(|| error(ErrorCode::TicketMalformed, "relay_ticket_id_format"))?;
    if ticket.session_id == SessionId::default() || ticket.expires_at_ms == 0 {
        return Err(error(ErrorCode::TicketMalformed, "relay_ticket_shape"));
    }
    let mut bytes = Vec::with_capacity(MAC_DOMAIN.len() + 41);
    bytes.extend_from_slice(MAC_DOMAIN);
    bytes.extend_from_slice(ticket.session_id.as_bytes());
    bytes.extend_from_slice(id.as_bytes());
    bytes.push(match ticket.role {
        RelayRole::Sender => 1,
        RelayRole::Receiver => 2,
    });
    bytes.extend_from_slice(&ticket.expires_at_ms.to_be_bytes());
    Ok(bytes)
}

impl HostActor {
    async fn run(mut self) {
        let mut sweep = tokio::time::interval(
            self.ctx
                .config
                .params
                .relay_sweep_period
                .min(Duration::from_millis(200)),
        );
        loop {
            tokio::select! {
                biased;
                _ = self.cancel.cancelled() => break,
                message = self.rx.recv() => match message {
                    Some(HostCmd::Issue { session_id, reply }) => {
                        let result = self.issue(session_id);
                        if matches!(&result, Err(e) if e.code == ErrorCode::TicketRejected) { self.counters.capacity.fetch_add(1, Ordering::Relaxed); }
                        let _ = reply.send(result);
                    }
                    Some(HostCmd::Join(joined)) => self.join(*joined),
                    Some(HostCmd::Done(id)) => { self.active.remove(&id); self.slots.remove(&id); }
                    None => break,
                },
                accepted = self.listener.accept() => match accepted {
                    Ok((stream, source)) if is_lan_or_loopback(source.ip()) => self.accept(stream),
                    Ok(_) => {},
                    Err(_) => break,
                },
                _ = sweep.tick() => {
                    let idle = self.ctx.config.params.relay_pending_idle.min(Duration::from_secs(30));
                    let expired: Vec<_> = self.pending.iter().filter(|(_, p)| p.since.elapsed() >= idle || p.ticket.expires_at_ms <= now_ms()).map(|(id, _)| *id).collect();
                    for id in expired {
                        self.pending.remove(&id);
                        self.slots.remove(&id);
                        // 待配对超时后作废该对剩余票据；墓碑保留到 TTL，绝不复活旧配对。
                        for issued in self.issued.values_mut().filter(|i| i.ticket.session_id == id) { issued.consumed = true; }
                    }
                    self.issued.retain(|_, i| i.ticket.expires_at_ms > now_ms());
                    // 释放没有任何存活票据、也不在待配对/已配对中的配对槽：票据签发后对端始终
                    // 未 join 的会话，其票据 TTL 到期后必须归还配额。宿主现已常驻至
                    // `StopRelayHost`/节点停机（见 :93-94），若只在 `Done`/待配对超时时清槽，
                    // 这类会话会在宿主整个生命周期内独占 slot，累计到 `max_pairs` 后新邀请被
                    // 永久拒绝。
                    let live: HashSet<SessionId> = self
                        .issued
                        .values()
                        .map(|i| i.ticket.session_id)
                        .collect();
                    let reserved: HashSet<SessionId> = self
                        .pending
                        .keys()
                        .copied()
                        .chain(self.active.keys().copied())
                        .collect();
                    self.slots
                        .retain(|sid| live.contains(sid) || reserved.contains(sid));
                }
            }
        }
        self.cancel.cancel();
        drop(self.listener);
        self.rx.close();
        while self.rx.try_recv().is_ok() {}
        self.pending.clear();
        for token in self.active.into_values() {
            token.cancel();
        }
        // 逐对 / 拒绝子任务统一登记在共享 `TaskOwner`，随节点停机统一 abort/join；
        // 宿主自身不再自持 TaskTracker 做无界等待。
    }

    fn issue(&mut self, session_id: SessionId) -> Result<Invites, NetError> {
        if session_id == SessionId::default() {
            return Err(error(ErrorCode::TicketMalformed, "relay_pairing_id_zero"));
        }
        if self
            .issued
            .values()
            .any(|i| i.ticket.session_id == session_id)
            || self.active.contains_key(&session_id)
        {
            return Err(error(
                ErrorCode::TicketReplayed,
                "relay_pairing_already_issued",
            ));
        }
        if self.issued.len() + 2 > MAX_ISSUED_TICKETS || self.slots.len() >= self.max_pairs {
            return Err(capacity());
        }
        let make = |role| -> Result<RelayInvite, NetError> {
            let id = crate::transfer::meta::random_hex32()
                .map_err(|_| NetError::io("relay_rng_failed"))?;
            let mut ticket = RelayTicket {
                session_id,
                ticket_id: id,
                role,
                // 票据有效期自**签发**时刻起算，而非锚定宿主建站时刻；否则宿主运行一段时间后
                // 新签发票据的可加入窗口会被压缩乃至归零。
                expires_at_ms: now_ms()
                    .saturating_add(u64::try_from(self.ttl.as_millis()).unwrap_or(u64::MAX)),
                mac_hex: Hex64::default(),
            };
            let tag = hmac::sign(&self.key, &mac_input(&ticket)?);
            let bytes: [u8; 32] = tag
                .as_ref()
                .try_into()
                .map_err(|_| NetError::io("relay_mac_length"))?;
            ticket.mac_hex = Hex64::from_bytes(bytes);
            Ok(RelayInvite {
                relay_addr: self.info.addr.to_string(),
                ticket,
            })
        };
        let sender = make(RelayRole::Sender)?;
        let receiver = make(RelayRole::Receiver)?;
        if sender.ticket.ticket_id == receiver.ticket.ticket_id {
            return Err(NetError::io("relay_rng_collision"));
        }
        for invite in [&sender, &receiver] {
            self.issued.insert(
                invite.ticket.ticket_id.clone(),
                Issued {
                    ticket: invite.ticket.clone(),
                    consumed: false,
                },
            );
        }
        self.slots.insert(session_id);
        self.counters.issued.fetch_add(2, Ordering::Relaxed);
        Ok((sender, receiver))
    }

    fn accept(&self, stream: TcpStream) {
        let Ok(permit) = Arc::clone(&self.permits).try_acquire_owned() else {
            self.counters.capacity.fetch_add(1, Ordering::Relaxed);
            return; // 配额已满：不再开后台拒绝任务。
        };
        self.counters.live_sockets.fetch_add(1, Ordering::Relaxed);
        let mut socket = Socket {
            stream,
            counters: Arc::clone(&self.counters),
            _permit: permit,
        };
        let tx = self.tx.clone();
        let cancel = self.cancel.clone();
        let counters = Arc::clone(&self.counters);
        let timeout = self
            .ctx
            .config
            .params
            .probe_per_attempt_timeout
            .min(Duration::from_secs(3));
        self.ctx.tracker.spawn(async move {
            let decoded = tokio::select! {
                biased;
                _ = cancel.cancelled() => return,
                result = tokio::time::timeout(timeout, read_preface(&mut socket.stream, MsgType::RelayJoin)) => result,
            };
            let message = match decoded {
                Ok(Ok(payload)) => RelayJoin::from_payload(&payload, &[0; 32]).map_err(|_| error(ErrorCode::TicketMalformed, "relay_join_codec")),
                _ => Err(error(ErrorCode::TicketMalformed, "relay_join_incomplete")),
            };
            match message {
                Ok(message) => { tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {},
                    _ = tx.send(HostCmd::Join(Box::new(Joined { socket, message }))) => {},
                } }
                Err(err) => {
                    counters.malformed.fetch_add(1, Ordering::Relaxed);
                    reject(socket, err, cancel).await;
                }
            }
        });
    }

    fn validate_join(&mut self, join: &RelayJoin) -> Result<(), NetError> {
        let input = mac_input(&join.ticket)?;
        hmac::verify(&self.key, &input, join.ticket.mac_hex.as_bytes())
            .map_err(|_| error(ErrorCode::TicketInvalid, "relay_ticket_mac"))?;
        if join.ticket.role != join.claimed_role {
            return Err(error(ErrorCode::TicketRoleMismatch, "relay_ticket_role"));
        }
        if join.ticket.expires_at_ms <= now_ms() {
            return Err(error(ErrorCode::TicketExpired, "relay_ticket_expired"));
        }
        let issued = self
            .issued
            .get_mut(&join.ticket.ticket_id)
            .ok_or_else(|| error(ErrorCode::TicketInvalid, "relay_ticket_not_issued"))?;
        if issued.ticket != join.ticket {
            return Err(error(ErrorCode::TicketInvalid, "relay_ticket_binding"));
        }
        if issued.consumed {
            return Err(error(ErrorCode::TicketReplayed, "relay_ticket_consumed"));
        }
        issued.consumed = true; // 宿主 Actor 单写者：校验与消耗无 await，重放不会竞态过关。
        Ok(())
    }

    fn join(&mut self, joined: Joined) {
        let Joined { socket, message } = joined;
        if let Err(err) = self.validate_join(&message) {
            let counter = match err.code {
                ErrorCode::TicketMalformed => &self.counters.malformed,
                ErrorCode::TicketInvalid => &self.counters.invalid,
                ErrorCode::TicketRoleMismatch => &self.counters.role_mismatch,
                ErrorCode::TicketExpired => &self.counters.expired,
                ErrorCode::TicketReplayed => &self.counters.replayed,
                _ => &self.counters.capacity,
            };
            counter.fetch_add(1, Ordering::Relaxed);
            self.ctx
                .tracker
                .spawn(reject(socket, err, self.cancel.clone()));
            return;
        }
        let sid = message.ticket.session_id;
        if let Some(first) = self.pending.remove(&sid) {
            if first.ticket.role == message.claimed_role || self.active.contains_key(&sid) {
                self.counters.role_mismatch.fetch_add(1, Ordering::Relaxed);
                self.ctx.tracker.spawn(reject(
                    socket,
                    error(ErrorCode::TicketRoleMismatch, "relay_duplicate_role"),
                    self.cancel.clone(),
                ));
                return;
            }
            let cancel = self.cancel.child_token();
            self.active.insert(sid, cancel.clone());
            let tx = self.tx.clone();
            let counters = Arc::clone(&self.counters);
            let buffer_bytes = self
                .ctx
                .config
                .params
                .relay_forward_buffer_bytes
                .min(RELAY_FORWARD_BUFFER_BYTES);
            self.ctx.tracker.spawn(async move {
                relay_pair(
                    first.socket,
                    first.ticket,
                    socket,
                    message.ticket,
                    cancel.clone(),
                    Arc::clone(&counters),
                    buffer_bytes,
                )
                .await;
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {},
                    _ = tx.send(HostCmd::Done(sid)) => {},
                }
            });
        } else if self.pending.len() + self.active.len() < self.max_pairs {
            self.pending.insert(
                sid,
                Pending {
                    socket,
                    ticket: message.ticket,
                    since: Instant::now(),
                },
            );
        } else {
            self.counters.capacity.fetch_add(1, Ordering::Relaxed);
            self.ctx
                .tracker
                .spawn(reject(socket, capacity(), self.cancel.clone()));
        }
    }
}

/// 每次恰好读一帧；绝不越过 RelayReady 边界预读 TLS 字节。
pub(crate) async fn read_preface(
    stream: &mut TcpStream,
    expected: MsgType,
) -> Result<Vec<u8>, NetError> {
    let mut bytes = [0u8; FRAME_HEADER_LEN];
    stream.read_exact(&mut bytes).await?;
    let header = FrameHeader::validate(&RawFrameHeader::decode_exact(bytes), PROTO_VER_1_0)
        .map_err(|e| NetError::from_proto(&e))?;
    if !matches!(header.msg_type, MsgType::Error) && header.msg_type != expected {
        return Err(error(ErrorCode::TicketMalformed, "relay_preface_type"));
    }
    if expected != MsgType::Coord && header.len > MAX_RELAY_CONTROL_PAYLOAD {
        return Err(error(ErrorCode::TicketMalformed, "relay_preface_length"));
    }
    let mut payload = vec![0u8; header.len as usize];
    stream.read_exact(&mut payload).await?;
    if header.msg_type == MsgType::Error {
        let frame = ErrorFrame::from_payload(&payload, &[0; 32])
            .map_err(|_| error(ErrorCode::TicketMalformed, "relay_error_codec"))?;
        return Err(error(frame.error_code, "relay_join_rejected"));
    }
    Ok(payload)
}

pub(crate) async fn send_message<M: ControlMessage>(
    stream: &mut TcpStream,
    message: &M,
) -> Result<(), NetError> {
    let payload = message.to_payload().map_err(|e| NetError::from_proto(&e))?;
    let bytes = gridyard_proto::frame::Frame::encode(PROTO_VER_1_0, M::MSG_TYPE, 0, &payload)
        .map_err(|e| NetError::from_proto(&e))?;
    stream.write_all(&bytes).await?;
    Ok(())
}

async fn reject(mut socket: Socket, err: NetError, cancel: CancellationToken) {
    let message = ErrorFrame {
        session_id: None,
        transfer_generation: None,
        error_code: err.code,
        detail: Some(err.detail),
    };
    tokio::select! {
        biased;
        _ = cancel.cancelled() => {},
        _ = tokio::time::timeout(Duration::from_secs(1), send_message(&mut socket.stream, &message)) => {},
    }
}

async fn relay_pair(
    mut a: Socket,
    a_ticket: RelayTicket,
    mut b: Socket,
    b_ticket: RelayTicket,
    cancel: CancellationToken,
    counters: Arc<RelayCounterCell>,
    buffer_bytes: usize,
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
        Ok::<(), NetError>(())
    };
    let result = tokio::select! {
        biased;
        _ = cancel.cancelled() => return,
        result = tokio::time::timeout(Duration::from_secs(3), ready) => result,
    };
    if !matches!(result, Ok(Ok(()))) {
        return;
    }
    counters.pairs.fetch_add(1, Ordering::Relaxed);
    let (ar, aw) = a.stream.split();
    let (br, bw) = b.stream.split();
    // 本任务不持有 TLS 密钥/解密器；Ready 后不再注入任何 Error/控制帧。
    tokio::select! {
        biased;
        _ = cancel.cancelled() => {},
        _ = pump(ar, bw, &counters, buffer_bytes) => {},
        _ = pump(br, aw, &counters, buffer_bytes) => {},
    }
}

async fn pump<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    mut reader: R,
    mut writer: W,
    counters: &RelayCounterCell,
    buffer_bytes: usize,
) -> std::io::Result<()> {
    let mut buffer = vec![0u8; buffer_bytes];
    let mut next = Instant::now();
    loop {
        let count = reader.read(&mut buffer).await?;
        if count == 0 {
            writer.shutdown().await?;
            return Ok(());
        }
        tokio::time::sleep_until(next).await;
        writer.write_all(&buffer[..count]).await?;
        counters.relayed.fetch_add(count as u64, Ordering::Relaxed);
        next = Instant::now()
            + Duration::from_nanos((count as u64 * 1_000_000_000) / FORWARD_BYTES_PER_SECOND);
    }
}

/// 端点在 raw RelayReady 后启动唯一一层 E2E TLS/RPK，sender/client、receiver/server。
pub(crate) async fn join(
    ctx: Arc<NodeCtx>,
    invite: RelayInvite,
    tier: LinkTier,
) -> Result<(RpkStream<TcpStream>, Role), NetError> {
    if !tier.is_relay() {
        return Err(NetError::violation("invalid_relay_tier"));
    }
    mac_input(&invite.ticket)?;
    if invite.ticket.expires_at_ms <= now_ms() {
        return Err(error(ErrorCode::TicketExpired, "relay_ticket_expired"));
    }
    let addr: std::net::SocketAddr = invite
        .relay_addr
        .parse()
        .map_err(|_| error(ErrorCode::TicketMalformed, "relay_address_not_ip_literal"))?;
    if !is_lan_or_loopback(addr.ip()) || addr.port() == 0 {
        return Err(error(
            ErrorCode::NoReachablePath,
            "relay_address_out_of_scope",
        ));
    }
    let work = async {
        #[cfg(any(test, feature = "audit-guard"))]
        crate::audit::check_egress(crate::audit::EgressKind::TcpConnect, addr)
            .map_err(|_| error(ErrorCode::NoReachablePath, "relay_egress_forbidden"))?;
        let mut stream = TcpStream::connect(addr).await?;
        let role = invite.ticket.role;
        send_message(
            &mut stream,
            &RelayJoin {
                ticket: invite.ticket.clone(),
                claimed_role: role,
            },
        )
        .await?;
        let payload = read_preface(&mut stream, MsgType::RelayReady).await?;
        let ready =
            RelayReady::from_payload(&payload, &[0; 32]).map_err(|e| NetError::from_proto(&e))?;
        if ready.role != role || ready.ticket_id != invite.ticket.ticket_id {
            return Err(error(ErrorCode::TicketInvalid, "relay_ready_binding"));
        }
        match role {
            RelayRole::Sender => crate::tls::connect(
                stream,
                ctx.identity.signing_key(),
                ctx.identity.pubkey(),
                None,
                tier,
                Some(addr.port()),
            )
            .await
            .map(|s| (s, Role::Initiator)),
            RelayRole::Receiver => crate::tls::accept(
                stream,
                ctx.identity.signing_key(),
                ctx.identity.pubkey(),
                tier,
                Some(addr.port()),
            )
            .await
            .map(|s| (s, Role::Responder)),
        }
    };
    tokio::select! {
        biased;
        _ = ctx.cancel.cancelled() => Err(NetError::io("relay_join_cancelled")),
        result = tokio::time::timeout(ctx.config.params.t2_setup_budget.min(Duration::from_secs(10)), work) => result.map_err(|_| error(ErrorCode::NoReachablePath, "relay_join_timeout"))?,
    }
}
