// SPDX-License-Identifier: MIT OR Apache-2.0
//! UDP 双脉冲发现：无流头 `10 B` 数据报、未认证候选线索与有界响应。
//!
//! 发现报文不经过 TLS，也不改变信任库、连接表或传输状态。收到的 `Hello` 只生成
//! [`NetEvent::PeerDiscovered`] 候选；主动连接仍必须由组合根显式发出 `NetCommand::Connect`。

use std::collections::{BTreeMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use gridyard_proto::control::ControlMessage;
use gridyard_proto::control::hello::peer_id_from_pubkey;
use gridyard_proto::control::{DiscoPing, DiscoPong, Hello};
use gridyard_proto::json_scalar::Hex64;
use gridyard_proto::msg_type::MsgType;
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use crate::api::{DiscoveredPeer, DiscoverySource, NetEvent};
use crate::error::NetError;
use crate::node::NodeCtx;
use crate::util::is_lan_or_loopback;

pub(crate) const MAX_DISCOVERY_RESPONSES_PER_SECOND: usize = 32;
pub(crate) const DISCOVERY_RECV_TIMEOUT: Duration = Duration::from_secs(3);
pub(crate) const DISCOVERY_PULSE_INTERVAL: Duration = Duration::from_millis(200);
pub(crate) const MAX_DISCO_TARGETS: usize = 8;
const DISCO_CMD_QUEUE: usize = 32;
const MAX_PENDING_INQUIRIES: usize = 16;
const MAX_PRESENCE_TARGETS: usize = 20;
const IPV6_LINK_LOCAL_ALL_NODES: Ipv6Addr = Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 1);

/// 发现任务控制命令（经有界通道投递，与 UDP 接收循环共享单一 `32 pkt/s` 限速预算）。
pub(crate) enum DiscoCommand {
    Rescan {
        reply: oneshot::Sender<Result<(), NetError>>,
    },
    Inquire {
        address: IpAddr,
        port: u16,
        reply: oneshot::Sender<Result<DiscoveredPeer, NetError>>,
    },
    PresenceRound {
        targets: Vec<SocketAddr>,
        reply: oneshot::Sender<()>,
    },
}

struct ActivePresenceRound {
    pending: BTreeMap<SocketAddr, ()>,
    deadline: Instant,
    reply: oneshot::Sender<()>,
}

/// 发现任务句柄（仅持发送端，无锁跨任务共享）。
#[derive(Clone)]
pub(crate) struct DiscoHandle {
    tx: mpsc::Sender<DiscoCommand>,
}

impl DiscoHandle {
    pub(crate) const fn tx(&self) -> &mpsc::Sender<DiscoCommand> {
        &self.tx
    }
}

struct PendingInquiry {
    target: SocketAddr,
    second_pulse_at: Option<Instant>,
    deadline: Instant,
    reply: oneshot::Sender<Result<DiscoveredPeer, NetError>>,
}

/// 发现 `Hello` 允许的目的地址：回环 / 私网 / 链路本地 / ULA，以及 IPv4 受限广播与 IPv6 链路本地组播。
pub(crate) fn is_allowed_disco_target(ip: IpAddr) -> bool {
    is_lan_or_loopback(ip)
        || ip == IpAddr::V4(Ipv4Addr::BROADCAST)
        || ip == IpAddr::V6(IPV6_LINK_LOCAL_ALL_NODES)
}

fn default_announcement_targets(local_addr: SocketAddr) -> Vec<SocketAddr> {
    if local_addr.port() == 0 || local_addr.ip().is_loopback() {
        return Vec::new();
    }
    match local_addr.ip() {
        IpAddr::V4(_) => vec![SocketAddr::new(
            IpAddr::V4(Ipv4Addr::BROADCAST),
            local_addr.port(),
        )],
        IpAddr::V6(_) => vec![SocketAddr::new(
            IpAddr::V6(IPV6_LINK_LOCAL_ALL_NODES),
            local_addr.port(),
        )],
    }
}

fn encode_local_hello(ctx: &NodeCtx, is_reply: bool) -> Result<Vec<u8>, NetError> {
    let ipv6_addrs = ctx
        .config
        .announced_addrs
        .iter()
        .filter_map(|ip| match ip {
            IpAddr::V6(v6) if is_lan_or_loopback(*ip) => Some(v6.to_string()),
            _ => None,
        })
        .take(8)
        .collect();
    let hello = Hello {
        proto_ver: gridyard_proto::frame::PROTO_VER_1_0,
        peer_id: ctx.identity.peer_id(),
        pubkey: Hex64::from_bytes(ctx.identity.pubkey()),
        device_name: ctx.config.device_name.clone(),
        tcp_port: ctx.listen_port,
        ipv6_addrs,
        is_reply,
        caps_bitmask: 0,
        quic_port: None,
    };
    let payload = hello
        .to_payload()
        .map_err(|error| NetError::from_proto(&error))?;
    crate::framing::encode_datagram(
        gridyard_proto::frame::PROTO_VER_1_0,
        MsgType::Hello,
        &payload,
    )
    .map_err(|error| NetError::from_proto(&error))
}

async fn send_hello_packet(socket: &UdpSocket, packet: &[u8], target: SocketAddr) -> bool {
    if !is_allowed_disco_target(target.ip()) || target.port() == 0 {
        return false;
    }
    #[cfg(any(test, feature = "audit-guard"))]
    if crate::audit::check_egress(crate::audit::EgressKind::UdpSend, target).is_err() {
        return false;
    }
    if target.ip() == IpAddr::V4(Ipv4Addr::BROADCAST) {
        let _ = socket.set_broadcast(true);
    }
    socket.send_to(packet, target).await.is_ok()
}

fn prune_rate_window(outbound_times: &mut VecDeque<Instant>, now: Instant) {
    while outbound_times
        .front()
        .is_some_and(|at| now.duration_since(*at) >= Duration::from_secs(1))
    {
        outbound_times.pop_front();
    }
}

fn has_rate_budget(outbound_times: &mut VecDeque<Instant>, now: Instant) -> bool {
    prune_rate_window(outbound_times, now);
    outbound_times.len() < MAX_DISCOVERY_RESPONSES_PER_SECOND
}

fn parse_hello_candidate(
    payload: &[u8],
    source: SocketAddr,
    local_peer_id: crate::api::PeerId,
    discovery_source: DiscoverySource,
) -> Option<(DiscoveredPeer, bool)> {
    let declared = serde_json::from_slice::<Hello>(payload).ok()?;
    // UDP is unauthenticated: the declared key is only used to make the frozen
    // Hello schema validator run. It is never accepted as a trust pin.
    let hello = Hello::from_payload(payload, declared.pubkey.as_bytes()).ok()?;
    let expected_peer = peer_id_from_pubkey(hello.pubkey.as_bytes());
    if hello.peer_id != expected_peer || hello.peer_id == local_peer_id || hello.tcp_port == 0 {
        return None;
    }
    let mut candidate_addrs = vec![source];
    for text in hello.ipv6_addrs {
        let Ok(ip) = text.parse::<std::net::Ipv6Addr>() else {
            continue;
        };
        let candidate = SocketAddr::from((ip, hello.tcp_port));
        if is_lan_or_loopback(candidate.ip()) && !candidate_addrs.contains(&candidate) {
            candidate_addrs.push(candidate);
        }
    }
    let info = DiscoveredPeer {
        peer_id: hello.peer_id,
        pubkey: hello.pubkey,
        device_name: hello.device_name,
        tcp_port: hello.tcp_port,
        candidate_addrs,
        observed_at_ms: crate::util::now_ms(),
        source: discovery_source,
    };
    Some((info, hello.is_reply))
}

/// 在节点任务跟踪器中启动已绑定的 UDP 发现监听器与启动双脉冲 `Hello` 宣告任务。
pub(crate) fn spawn_discovery(ctx: Arc<NodeCtx>, socket: UdpSocket) -> DiscoHandle {
    let targets = socket
        .local_addr()
        .ok()
        .map(default_announcement_targets)
        .unwrap_or_default();
    spawn_discovery_with_targets(ctx, socket, targets)
}

/// 在节点任务跟踪器中启动发现监听器，并向有界目标列表发出启动双脉冲 `Hello`。
pub(crate) fn spawn_discovery_with_targets(
    ctx: Arc<NodeCtx>,
    socket: UdpSocket,
    targets: Vec<SocketAddr>,
) -> DiscoHandle {
    let (cmd_tx, cmd_rx) = mpsc::channel(DISCO_CMD_QUEUE);
    let local_addr = socket.local_addr().ok();
    let bounded_targets: Vec<SocketAddr> = targets
        .into_iter()
        .filter(|target| target.port() != 0 && is_allowed_disco_target(target.ip()))
        .take(MAX_DISCO_TARGETS)
        .collect();
    let listener_ctx = Arc::clone(&ctx);
    ctx.tracker.spawn(async move {
        if let Err(error) =
            run_discovery(listener_ctx, socket, local_addr, bounded_targets, cmd_rx).await
        {
            tracing::debug!(target: "gridyard_net::discovery", reason = error.detail.as_str(), "discovery listener stopped");
        }
    });
    DiscoHandle { tx: cmd_tx }
}

async fn send_pulse_batch(
    ctx: &NodeCtx,
    socket: &UdpSocket,
    targets: &[SocketAddr],
    outbound_times: &mut VecDeque<Instant>,
) {
    let Ok(packet) = encode_local_hello(ctx, false) else {
        return;
    };
    for target in targets {
        if ctx.cancel.is_cancelled() {
            return;
        }
        let now = Instant::now();
        if !has_rate_budget(outbound_times, now) {
            return;
        }
        if send_hello_packet(socket, &packet, *target).await {
            outbound_times.push_back(now);
        }
    }
}

fn next_timer_deadline(
    scheduled_pulses: &VecDeque<Instant>,
    pending_inquiries: &[PendingInquiry],
    presence_round: Option<&ActivePresenceRound>,
    now: Instant,
) -> Instant {
    let mut next = now + DISCOVERY_RECV_TIMEOUT;
    if let Some(&pulse_at) = scheduled_pulses.front()
        && pulse_at < next
    {
        next = pulse_at;
    }
    for pending in pending_inquiries {
        if let Some(pulse_at) = pending.second_pulse_at
            && pulse_at < next
        {
            next = pulse_at;
        }
        if pending.deadline < next {
            next = pending.deadline;
        }
    }
    if let Some(round) = presence_round
        && round.deadline < next
    {
        next = round.deadline;
    }
    next
}

async fn run_cross_family_inquiry(
    ctx: Arc<NodeCtx>,
    target: SocketAddr,
    allow_second_pulse: bool,
    reply: oneshot::Sender<Result<DiscoveredPeer, NetError>>,
) {
    let bind_addr = if target.is_ipv6() {
        SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0))
    } else {
        SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))
    };
    let Ok(socket) = UdpSocket::bind(bind_addr).await else {
        let _ = reply.send(Err(NetError::new(
            gridyard_proto::error_code::ErrorCode::NoReachablePath,
            "discovery_unavailable",
        )));
        return;
    };
    let Ok(packet) = encode_local_hello(&ctx, false) else {
        let _ = reply.send(Err(NetError::new(
            gridyard_proto::error_code::ErrorCode::NoReachablePath,
            "discovery_unavailable",
        )));
        return;
    };
    let started = Instant::now();
    let deadline = started + DISCOVERY_RECV_TIMEOUT;
    let mut second_pulse_at = if allow_second_pulse {
        Some(started + DISCOVERY_PULSE_INTERVAL)
    } else {
        None
    };
    let _ = send_hello_packet(&socket, &packet, target).await;
    let local_peer_id = ctx.identity.peer_id();
    let mut buffer = [0u8; crate::framing::MAX_DATAGRAM_LEN];
    loop {
        let now = Instant::now();
        if now >= deadline {
            let _ = reply.send(Err(NetError::new(
                gridyard_proto::error_code::ErrorCode::NoReachablePath,
                "no_reply",
            )));
            return;
        }
        let next = second_pulse_at
            .filter(|&at| at < deadline)
            .unwrap_or(deadline);
        let received = tokio::select! {
            biased;
            _ = ctx.cancel.cancelled() => {
                let _ = reply.send(Err(NetError::new(
                    gridyard_proto::error_code::ErrorCode::NoReachablePath,
                    "discovery_unavailable",
                )));
                return;
            }
            _ = tokio::time::sleep_until(next) => None,
            result = socket.recv_from(&mut buffer) => {
                match result {
                    Ok((length, source)) => Some((length, source)),
                    Err(_) => {
                        let _ = reply.send(Err(NetError::new(
                            gridyard_proto::error_code::ErrorCode::NoReachablePath,
                            "no_reply",
                        )));
                        return;
                    }
                }
            }
        };
        if let Some(pulse_at) = second_pulse_at
            && Instant::now() >= pulse_at
        {
            second_pulse_at = None;
            let _ = send_hello_packet(&socket, &packet, target).await;
        }
        let Some((length, source)) = received else {
            continue;
        };
        if source != target || !is_lan_or_loopback(source.ip()) {
            continue;
        }
        let Ok(frame) = crate::framing::decode_datagram(&buffer[..length]) else {
            continue;
        };
        if frame.header.msg_type != MsgType::Hello {
            continue;
        }
        if let Some((info, _)) = parse_hello_candidate(
            &frame.payload,
            source,
            local_peer_id,
            DiscoverySource::Inquiry,
        ) {
            let _ = reply.send(Ok(info));
            return;
        }
    }
}

async fn run_discovery(
    ctx: Arc<NodeCtx>,
    socket: UdpSocket,
    local_addr: Option<SocketAddr>,
    bounded_targets: Vec<SocketAddr>,
    mut cmd_rx: mpsc::Receiver<DiscoCommand>,
) -> Result<(), NetError> {
    let mut buffer = [0u8; crate::framing::MAX_DATAGRAM_LEN];
    let mut outbound_times = VecDeque::new();
    let mut scheduled_pulses = VecDeque::new();
    let mut pending_inquiries: Vec<PendingInquiry> = Vec::new();
    let mut presence_round: Option<ActivePresenceRound> = None;
    let local_peer_id = ctx.identity.peer_id();
    let socket_is_ipv6 = local_addr.is_some_and(|addr| addr.is_ipv6());

    if !bounded_targets.is_empty() {
        send_pulse_batch(&ctx, &socket, &bounded_targets, &mut outbound_times).await;
        scheduled_pulses.push_back(Instant::now() + DISCOVERY_PULSE_INTERVAL);
    }

    loop {
        let now = Instant::now();
        let next_deadline = next_timer_deadline(
            &scheduled_pulses,
            &pending_inquiries,
            presence_round.as_ref(),
            now,
        );
        enum Step {
            Cancel,
            Command(Option<DiscoCommand>),
            Timer,
            Packet(Option<(usize, SocketAddr)>),
        }
        let step = tokio::select! {
            biased;
            _ = ctx.cancel.cancelled() => Step::Cancel,
            command = cmd_rx.recv() => Step::Command(command),
            _ = tokio::time::sleep_until(next_deadline) => Step::Timer,
            result = socket.recv_from(&mut buffer) => match result {
                Ok((length, source)) => Step::Packet(Some((length, source))),
                Err(_) => return Err(NetError::io("discovery_recv_failed")),
            },
        };
        match step {
            Step::Cancel => {
                for pending in pending_inquiries.drain(..) {
                    let _ = pending.reply.send(Err(NetError::new(
                        gridyard_proto::error_code::ErrorCode::NoReachablePath,
                        "discovery_unavailable",
                    )));
                }
                if let Some(round) = presence_round.take() {
                    let _ = round.reply.send(());
                }
                return Ok(());
            }
            Step::Command(None) => continue,
            Step::Command(Some(DiscoCommand::Rescan { reply })) => {
                if !bounded_targets.is_empty() {
                    let now = Instant::now();
                    if !has_rate_budget(&mut outbound_times, now) {
                        let _ = reply.send(Err(NetError::new(
                            gridyard_proto::error_code::ErrorCode::NoReachablePath,
                            "rate_limited",
                        )));
                        continue;
                    }
                    send_pulse_batch(&ctx, &socket, &bounded_targets, &mut outbound_times).await;
                    if scheduled_pulses.len() < 4 {
                        scheduled_pulses.push_back(Instant::now() + DISCOVERY_PULSE_INTERVAL);
                    }
                }
                let _ = reply.send(Ok(()));
            }
            Step::Command(Some(DiscoCommand::Inquire {
                address,
                port,
                reply,
            })) => {
                if !is_lan_or_loopback(address) || port == 0 {
                    let _ = reply.send(Err(NetError::violation("invalid_address")));
                    continue;
                }
                let target = SocketAddr::new(address, port);
                let now = Instant::now();
                prune_rate_window(&mut outbound_times, now);
                if outbound_times.len() >= MAX_DISCOVERY_RESPONSES_PER_SECOND {
                    let _ = reply.send(Err(NetError::new(
                        gridyard_proto::error_code::ErrorCode::NoReachablePath,
                        "rate_limited",
                    )));
                    continue;
                }
                if pending_inquiries.len() >= MAX_PENDING_INQUIRIES {
                    let _ = reply.send(Err(NetError::new(
                        gridyard_proto::error_code::ErrorCode::NoReachablePath,
                        "rate_limited",
                    )));
                    continue;
                }
                if address.is_ipv6() != socket_is_ipv6 {
                    outbound_times.push_back(now);
                    let allow_second = outbound_times.len() < MAX_DISCOVERY_RESPONSES_PER_SECOND;
                    if allow_second {
                        outbound_times.push_back(now);
                    }
                    let task_ctx = Arc::clone(&ctx);
                    ctx.tracker.spawn(async move {
                        run_cross_family_inquiry(task_ctx, target, allow_second, reply).await;
                    });
                    continue;
                }
                let Ok(packet) = encode_local_hello(&ctx, false) else {
                    let _ = reply.send(Err(NetError::new(
                        gridyard_proto::error_code::ErrorCode::NoReachablePath,
                        "discovery_unavailable",
                    )));
                    continue;
                };
                if send_hello_packet(&socket, &packet, target).await {
                    outbound_times.push_back(now);
                }
                pending_inquiries.push(PendingInquiry {
                    target,
                    second_pulse_at: Some(now + DISCOVERY_PULSE_INTERVAL),
                    deadline: now + DISCOVERY_RECV_TIMEOUT,
                    reply,
                });
            }
            Step::Command(Some(DiscoCommand::PresenceRound { targets, reply })) => {
                // Single-flight: if a round is already running, coalesce silently without extra packets.
                if presence_round.is_some() {
                    let _ = reply.send(());
                    continue;
                }
                let Ok(packet) = encode_local_hello(&ctx, false) else {
                    let _ = reply.send(());
                    continue;
                };
                let mut pending = BTreeMap::new();
                for target in targets.into_iter().take(MAX_PRESENCE_TARGETS) {
                    if !is_lan_or_loopback(target.ip()) || target.port() == 0 {
                        continue;
                    }
                    if target.is_ipv6() != socket_is_ipv6 {
                        continue;
                    }
                    let send_now = Instant::now();
                    if !has_rate_budget(&mut outbound_times, send_now) {
                        break;
                    }
                    if send_hello_packet(&socket, &packet, target).await {
                        outbound_times.push_back(send_now);
                        pending.insert(target, ());
                    }
                }
                if pending.is_empty() {
                    let _ = reply.send(());
                } else {
                    presence_round = Some(ActivePresenceRound {
                        pending,
                        deadline: Instant::now() + DISCOVERY_RECV_TIMEOUT,
                        reply,
                    });
                }
            }
            Step::Timer => {
                let now = Instant::now();
                while scheduled_pulses.front().is_some_and(|&at| now >= at) {
                    scheduled_pulses.pop_front();
                    send_pulse_batch(&ctx, &socket, &bounded_targets, &mut outbound_times).await;
                }
                let mut due_indices = Vec::new();
                for (index, pending) in pending_inquiries.iter_mut().enumerate() {
                    if pending.second_pulse_at.is_some_and(|at| now >= at) {
                        pending.second_pulse_at = None;
                        due_indices.push(index);
                    }
                }
                if !due_indices.is_empty()
                    && let Ok(packet) = encode_local_hello(&ctx, false)
                {
                    for index in due_indices {
                        let send_now = Instant::now();
                        if !has_rate_budget(&mut outbound_times, send_now) {
                            break;
                        }
                        let target = pending_inquiries[index].target;
                        if send_hello_packet(&socket, &packet, target).await {
                            outbound_times.push_back(send_now);
                        }
                    }
                }
                let expire_now = Instant::now();
                let mut still_pending = Vec::with_capacity(pending_inquiries.len());
                for pending in pending_inquiries.drain(..) {
                    if expire_now >= pending.deadline {
                        let _ = pending.reply.send(Err(NetError::new(
                            gridyard_proto::error_code::ErrorCode::NoReachablePath,
                            "no_reply",
                        )));
                    } else {
                        still_pending.push(pending);
                    }
                }
                pending_inquiries = still_pending;
                if presence_round
                    .as_ref()
                    .is_some_and(|round| expire_now >= round.deadline)
                    && let Some(round) = presence_round.take()
                {
                    let _ = round.reply.send(());
                }
            }
            Step::Packet(None) => continue,
            Step::Packet(Some((length, source))) => {
                if !is_lan_or_loopback(source.ip()) {
                    continue;
                }
                let now = Instant::now();
                let datagram = &buffer[..length];
                let Ok(frame) = crate::framing::decode_datagram(datagram) else {
                    continue;
                };
                match frame.header.msg_type {
                    MsgType::DiscoPing => {
                        if !has_rate_budget(&mut outbound_times, now) {
                            continue;
                        }
                        let Ok(ping) = DiscoPing::from_payload(&frame.payload, &[0u8; 32]) else {
                            continue;
                        };
                        let pong = DiscoPong {
                            tx_id: ping.tx_id,
                            sent_at_mono_ns: monotonic_nanos(),
                            observed_addr: source.to_string(),
                        };
                        let Ok(payload) = pong.to_payload() else {
                            continue;
                        };
                        let Ok(packet) = crate::framing::encode_datagram(
                            gridyard_proto::frame::PROTO_VER_1_0,
                            MsgType::DiscoPong,
                            &payload,
                        ) else {
                            continue;
                        };
                        #[cfg(any(test, feature = "audit-guard"))]
                        if crate::audit::check_egress(crate::audit::EgressKind::UdpSend, source)
                            .is_err()
                        {
                            continue;
                        }
                        if socket.send_to(&packet, source).await.is_ok() {
                            outbound_times.push_back(now);
                        }
                    }
                    MsgType::Hello => {
                        let matched_any =
                            pending_inquiries.iter().any(|item| item.target == source);
                        let matched_presence = presence_round
                            .as_ref()
                            .is_some_and(|round| round.pending.contains_key(&source));
                        let disco_source = if matched_any {
                            DiscoverySource::Inquiry
                        } else if matched_presence {
                            DiscoverySource::Presence
                        } else {
                            DiscoverySource::Broadcast
                        };
                        let Some((info, is_reply)) = parse_hello_candidate(
                            &frame.payload,
                            source,
                            local_peer_id,
                            disco_source,
                        ) else {
                            continue;
                        };
                        if matched_any {
                            let mut still_pending = Vec::with_capacity(pending_inquiries.len());
                            for pending in pending_inquiries.drain(..) {
                                if pending.target == source {
                                    let _ = pending.reply.send(Ok(info.clone()));
                                } else {
                                    still_pending.push(pending);
                                }
                            }
                            pending_inquiries = still_pending;
                        } else if matched_presence {
                            ctx.emit(NetEvent::PeerDiscovered { info }).await;
                            let finished = if let Some(round) = presence_round.as_mut() {
                                round.pending.remove(&source);
                                round.pending.is_empty()
                            } else {
                                false
                            };
                            if finished && let Some(round) = presence_round.take() {
                                let _ = round.reply.send(());
                            }
                        } else {
                            ctx.emit(NetEvent::PeerDiscovered { info }).await;
                        }
                        if !is_reply
                            && local_addr != Some(source)
                            && has_rate_budget(&mut outbound_times, Instant::now())
                            && let Ok(reply_packet) = encode_local_hello(&ctx, true)
                            && send_hello_packet(&socket, &reply_packet, source).await
                        {
                            outbound_times.push_back(Instant::now());
                        }
                    }
                    MsgType::DiscoPong => {
                        // A Pong has no authenticated identity and therefore cannot be promoted to a
                        // candidate by itself. The initiating probe owner correlates it locally.
                    }
                    _ => {}
                }
            }
        }
    }
}

/// 向一个已获准的 IP 字面量目标发送一个有界 `DiscoPing`。
pub(crate) async fn send_ping(
    socket: &UdpSocket,
    target: SocketAddr,
    tx_id: [u8; 12],
) -> Result<(), NetError> {
    if !is_lan_or_loopback(target.ip()) {
        return Err(NetError::new(
            gridyard_proto::error_code::ErrorCode::NoReachablePath,
            "discovery_target_out_of_scope",
        ));
    }
    #[cfg(any(test, feature = "audit-guard"))]
    crate::audit::check_egress(crate::audit::EgressKind::UdpSend, target)
        .map_err(|_| NetError::io("discovery_egress_forbidden"))?;
    let ping = DiscoPing {
        tx_id: gridyard_proto::control::disco::TxId::from_bytes(tx_id),
        sent_at_mono_ns: monotonic_nanos(),
    };
    let payload = ping
        .to_payload()
        .map_err(|error| NetError::from_proto(&error))?;
    let packet = crate::framing::encode_datagram(
        gridyard_proto::frame::PROTO_VER_1_0,
        MsgType::DiscoPing,
        &payload,
    )
    .map_err(|error| NetError::from_proto(&error))?;
    socket
        .send_to(&packet, target)
        .await
        .map_err(|_| NetError::io("discovery_send_failed"))?;
    Ok(())
}

fn monotonic_nanos() -> u64 {
    // `Instant` has no epoch and is intentionally only compared by the peer that owns tx_id.
    // The conversion is bounded and never enters a wire identity or trust decision.
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_nanos()
        .try_into()
        .unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gridyard_proto::control::disco::TxId;
    use gridyard_proto::control::hello::peer_id_from_pubkey;
    use gridyard_proto::json_scalar::Hex64;

    #[tokio::test]
    async fn ping_pong_uses_bounded_datagrams_and_loopback_only() {
        let a = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let b = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let target = b.local_addr().unwrap();
        send_ping(&a, target, [7u8; 12]).await.unwrap();
        let mut buf = [0u8; crate::framing::MAX_DATAGRAM_LEN];
        let (length, source) = b.recv_from(&mut buf).await.unwrap();
        assert_eq!(source, a.local_addr().unwrap());
        let frame = crate::framing::decode_datagram(&buf[..length]).unwrap();
        assert_eq!(frame.header.msg_type, MsgType::DiscoPing);
        let ping = DiscoPing::from_payload(&frame.payload, &[0u8; 32]).unwrap();
        assert_eq!(ping.tx_id, TxId::from_bytes([7u8; 12]));
        let hello = Hello {
            proto_ver: gridyard_proto::frame::PROTO_VER_1_0,
            peer_id: peer_id_from_pubkey(&[9u8; 32]),
            pubkey: Hex64::from_bytes([9u8; 32]),
            device_name: "udp-test".to_owned(),
            tcp_port: 35100,
            ipv6_addrs: vec![],
            is_reply: false,
            caps_bitmask: 0,
            quic_port: None,
        };
        let packet = crate::framing::encode_datagram(
            gridyard_proto::frame::PROTO_VER_1_0,
            MsgType::Hello,
            &hello.to_payload().unwrap(),
        )
        .unwrap();
        assert!(packet.len() <= 1_034);
    }

    #[tokio::test]
    async fn discovery_never_allows_public_target() {
        assert!(!is_lan_or_loopback("8.8.8.8".parse().unwrap()));
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let error = send_ping(&socket, "8.8.8.8:9".parse().unwrap(), [3u8; 12])
            .await
            .unwrap_err();
        assert_eq!(
            error.code,
            gridyard_proto::error_code::ErrorCode::NoReachablePath
        );
    }
}
