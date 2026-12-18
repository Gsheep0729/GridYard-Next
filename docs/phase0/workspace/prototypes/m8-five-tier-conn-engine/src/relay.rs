// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! Zero-disk in-memory Tier 2 Peer Relay and Tier 3 framed Server Relay with DEC-016 enforcement.

use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::oneshot,
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::frame::{
    ERR_CHAT_RELAY_FORBIDDEN, ERR_TICKET_REJECTED, Frame, FrameKind, Res, SocketAudit,
    TransportTier, assert_loopback_addr, json_frame, parse_json_payload, read_frame, write_frame,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayMode {
    PeerRelay,
    ServerRelay,
}

impl RelayMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PeerRelay => "PeerRelay",
            Self::ServerRelay => "ServerRelay",
        }
    }

    pub fn tier(self) -> TransportTier {
        match self {
            Self::PeerRelay => TransportTier::Tier2PeerRelay,
            Self::ServerRelay => TransportTier::Tier3ServerRelay,
        }
    }
}

#[derive(Default)]
struct RelayStatsInner {
    paired_sessions: u64,
    forwarded_data_frames: u64,
    forwarded_data_bytes: u64,
    forwarded_control_frames: u64,
    blocked_chat_frames: u64,
    blocked_chat_bytes: u64,
    rejected_tickets: u64,
    disk_writes: u64,
    active_connections: usize,
    active_sessions: usize,
}

#[derive(Clone, Default)]
pub struct RelayStats {
    inner: Arc<Mutex<RelayStatsInner>>,
}

impl RelayStats {
    pub fn snapshot(&self) -> Value {
        match self.inner.lock() {
            Ok(g) => json!({
                "pairedSessions": g.paired_sessions,
                "forwardedDataFrames": g.forwarded_data_frames,
                "forwardedDataBytes": g.forwarded_data_bytes,
                "forwardedControlFrames": g.forwarded_control_frames,
                "blockedChatFrames": g.blocked_chat_frames,
                "blockedChatBytes": g.blocked_chat_bytes,
                "rejectedTickets": g.rejected_tickets,
                "diskWrites": g.disk_writes,
                "activeConnections": g.active_connections,
                "activeSessions": g.active_sessions,
            }),
            Err(_) => json!({"lockPoisoned": true}),
        }
    }

    fn update<F: FnOnce(&mut RelayStatsInner)>(&self, f: F) {
        if let Ok(mut g) = self.inner.lock() {
            f(&mut g);
        }
    }
}

struct PendingEntry {
    role: String,
    stream: TcpStream,
    generation: u64,
    created_at: Instant,
    ready_tx: oneshot::Sender<Res<()>>,
}

struct RelayState {
    mode: RelayMode,
    expected_ticket: String,
    expected_partition: String,
    pending: Mutex<HashMap<String, PendingEntry>>,
    used_tickets: Mutex<HashSet<String>>,
    stats: RelayStats,
    pair_timeout: Duration,
    max_connections: usize,
}

pub struct RelayHandle {
    pub addr: SocketAddr,
    pub mode: RelayMode,
    cancel: CancellationToken,
    tracker: TaskTracker,
    stats: RelayStats,
}

impl RelayHandle {
    pub async fn shutdown(self) -> Value {
        self.cancel.cancel();
        self.tracker.close();
        let _ = tokio::time::timeout(Duration::from_secs(3), self.tracker.wait()).await;
        let mut snap = self.stats.snapshot();
        if let Some(obj) = snap.as_object_mut() {
            obj.insert("trackerEmpty".to_string(), json!(self.tracker.is_empty()));
            obj.insert("mode".to_string(), json!(self.mode.as_str()));
        }
        snap
    }
}

pub async fn start_relay(
    mode: RelayMode,
    expected_ticket: String,
    expected_partition: String,
    max_connections: usize,
    pair_timeout_ms: u64,
    audit: &SocketAudit,
) -> Res<RelayHandle> {
    let bind_addr: SocketAddr = "127.0.0.1:0".parse()?;
    assert_loopback_addr(bind_addr)?;
    let listener = TcpListener::bind(bind_addr).await?;
    let addr = listener.local_addr()?;
    audit.check_and_record_bound(addr)?;

    let cancel = CancellationToken::new();
    let tracker = TaskTracker::new();
    let stats = RelayStats::default();
    let state = Arc::new(RelayState {
        mode,
        expected_ticket,
        expected_partition,
        pending: Mutex::new(HashMap::new()),
        used_tickets: Mutex::new(HashSet::new()),
        stats: stats.clone(),
        pair_timeout: Duration::from_millis(pair_timeout_ms),
        max_connections,
    });

    let accept_cancel = cancel.clone();
    let accept_tracker = tracker.clone();
    let accept_state = state.clone();
    tracker.spawn(async move {
        loop {
            tokio::select! {
                _ = accept_cancel.cancelled() => break,
                res = listener.accept() => {
                    let Ok((stream, _peer)) = res else {
                        break;
                    };
                    let mut over_cap = false;
                    accept_state.stats.update(|g| {
                        if g.active_connections >= accept_state.max_connections {
                            over_cap = true;
                        } else {
                            g.active_connections += 1;
                        }
                    });
                    if over_cap {
                        drop(stream);
                        continue;
                    }
                    let conn_state = accept_state.clone();
                    let conn_cancel = accept_cancel.clone();
                    accept_tracker.spawn(async move {
                        let _ = handle_connection(conn_state.clone(), stream, conn_cancel).await;
                        conn_state.stats.update(|g| {
                            g.active_connections = g.active_connections.saturating_sub(1);
                        });
                    });
                }
            }
        }
    });

    Ok(RelayHandle {
        addr,
        mode,
        cancel,
        tracker,
        stats,
    })
}

fn prune_expired_pending(state: &RelayState) {
    let now = Instant::now();
    if let Ok(mut pending) = state.pending.lock() {
        let expired: Vec<String> = pending
            .iter()
            .filter(|(_, entry)| now.duration_since(entry.created_at) >= state.pair_timeout)
            .map(|(k, _)| k.clone())
            .collect();
        for key in expired {
            if let Some(entry) = pending.remove(&key) {
                let _ = entry.ready_tx.send(Err("PairTimeout".into()));
            }
        }
    }
}

async fn send_error(stream: &mut TcpStream, generation: u64, code: &str, mode: RelayMode) {
    let body = json!({
        "code": code,
        "tier": mode.tier().as_str(),
        "relayMode": mode.as_str(),
    });
    if let Ok(frame) = json_frame(FrameKind::Error, generation, &body) {
        let _ = write_frame(stream, &frame).await;
    }
}

async fn handle_connection(
    state: Arc<RelayState>,
    mut stream: TcpStream,
    cancel: CancellationToken,
) -> Res<()> {
    let _ = stream.set_nodelay(true);
    let hello_opt = tokio::select! {
        _ = cancel.cancelled() => return Ok(()),
        res = tokio::time::timeout(Duration::from_secs(3), read_frame(&mut stream)) => {
            res??
        }
    };
    let Some(hello) = hello_opt else {
        return Ok(());
    };
    if hello.kind != FrameKind::Hello {
        send_error(&mut stream, hello.generation, ERR_TICKET_REJECTED, state.mode).await;
        state.stats.update(|g| g.rejected_tickets += 1);
        return Ok(());
    }
    let meta = parse_json_payload(&hello)?;
    let ticket_id = meta.get("ticketId").and_then(Value::as_str).unwrap_or("");
    let role = meta.get("role").and_then(Value::as_str).unwrap_or("");
    let partition = meta.get("partition").and_then(Value::as_str).unwrap_or("");
    let claimed_mode = meta.get("mode").and_then(Value::as_str).unwrap_or("");

    let role_ok = role == "sender" || role == "receiver";
    let mode_ok = claimed_mode == state.mode.as_str();
    let ticket_ok = !ticket_id.is_empty() && ticket_id == state.expected_ticket;
    let part_ok = state.mode == RelayMode::PeerRelay || partition == state.expected_partition;
    if !role_ok || !mode_ok || !ticket_ok || !part_ok {
        state.stats.update(|g| g.rejected_tickets += 1);
        send_error(&mut stream, hello.generation, ERR_TICKET_REJECTED, state.mode).await;
        return Ok(());
    }

    prune_expired_pending(&state);

    let already_used = state
        .used_tickets
        .lock()
        .map(|g| g.contains(ticket_id))
        .unwrap_or(true);
    if already_used {
        state.stats.update(|g| g.rejected_tickets += 1);
        send_error(&mut stream, hello.generation, ERR_TICKET_REJECTED, state.mode).await;
        return Ok(());
    }

    enum PairDecision {
        Paired(PendingEntry, TcpStream),
        Waiting(oneshot::Receiver<Res<()>>),
        Conflict(TcpStream),
    }

    let decision = {
        let Ok(mut pending) = state.pending.lock() else {
            return Err("pending lock poisoned".into());
        };
        if let Some(existing) = pending.get(ticket_id) {
            if existing.role == role {
                PairDecision::Conflict(stream)
            } else if let Some(other) = pending.remove(ticket_id) {
                if let Ok(mut used) = state.used_tickets.lock() {
                    used.insert(ticket_id.to_string());
                }
                PairDecision::Paired(other, stream)
            } else {
                PairDecision::Conflict(stream)
            }
        } else {
            let (tx, rx) = oneshot::channel();
            pending.insert(
                ticket_id.to_string(),
                PendingEntry {
                    role: role.to_string(),
                    stream,
                    generation: hello.generation,
                    created_at: Instant::now(),
                    ready_tx: tx,
                },
            );
            PairDecision::Waiting(rx)
        }
    };

    let (other, stream) = match decision {
        PairDecision::Conflict(mut rejected_stream) => {
            state.stats.update(|g| g.rejected_tickets += 1);
            send_error(
                &mut rejected_stream,
                hello.generation,
                ERR_TICKET_REJECTED,
                state.mode,
            )
            .await;
            return Ok(());
        }
        PairDecision::Waiting(rx) => {
            let _ = tokio::select! {
                _ = cancel.cancelled() => {
                    if let Ok(mut p) = state.pending.lock() {
                        p.remove(ticket_id);
                    }
                    return Ok(());
                }
                _ = tokio::time::timeout(state.pair_timeout, rx) => {}
            };
            return Ok(());
        }
        PairDecision::Paired(entry, s) => (entry, s),
    };
    let _ = other.ready_tx.send(Ok(()));

    let (mut sender_stream, mut receiver_stream) = if role == "sender" {
        (stream, other.stream)
    } else {
        (other.stream, stream)
    };
    let session_gen = hello.generation.max(other.generation);

    let ready_body = json!({
        "status": "RelayReady",
        "tier": state.mode.tier().as_str(),
        "relayMode": state.mode.as_str(),
        "partition": state.expected_partition,
        "diskWrites": 0,
    });
    let ready_frame = json_frame(FrameKind::Ready, session_gen, &ready_body)?;
    write_frame(&mut sender_stream, &ready_frame).await?;
    write_frame(&mut receiver_stream, &ready_frame).await?;

    state.stats.update(|g| {
        g.paired_sessions += 1;
        g.active_sessions += 1;
    });
    let res = forward_pair(
        &state,
        &mut sender_stream,
        &mut receiver_stream,
        session_gen,
        &cancel,
    )
    .await;
    state.stats.update(|g| {
        g.active_sessions = g.active_sessions.saturating_sub(1);
    });
    res
}

async fn handle_relayed_frame(
    state: &RelayState,
    frame: Frame,
    src: &mut tokio::net::tcp::WriteHalf<'_>,
    dst: &mut tokio::net::tcp::WriteHalf<'_>,
    session_gen: u64,
) -> Res<()> {
    match frame.kind {
        // DEC-016: fail-closed rejection at relay boundary; zero chat bytes forwarded.
        FrameKind::Chat | FrameKind::ChatAck => {
            state.stats.update(|g| {
                g.blocked_chat_frames += 1;
                g.blocked_chat_bytes += frame.payload.len() as u64;
            });
            let err_body = json!({
                "code": ERR_CHAT_RELAY_FORBIDDEN,
                "tier": state.mode.tier().as_str(),
                "relayMode": state.mode.as_str(),
                "reason": "online_chat_direct_only_dec016",
            });
            let err_frame = json_frame(FrameKind::Error, session_gen, &err_body)?;
            write_frame(src, &err_frame).await?;
            Ok(())
        }
        FrameKind::FileData | FrameKind::FileDone => {
            let n = frame.payload.len() as u64;
            write_frame(dst, &frame).await?;
            state.stats.update(|g| {
                g.forwarded_data_frames += 1;
                g.forwarded_data_bytes += n;
            });
            Ok(())
        }
        FrameKind::Ready | FrameKind::Error | FrameKind::Hello => {
            write_frame(dst, &frame).await?;
            state.stats.update(|g| {
                g.forwarded_control_frames += 1;
            });
            Ok(())
        }
    }
}

async fn forward_pair(
    state: &RelayState,
    sender: &mut TcpStream,
    receiver: &mut TcpStream,
    session_gen: u64,
    cancel: &CancellationToken,
) -> Res<()> {
    let (mut s_read, mut s_write) = sender.split();
    let (mut r_read, mut r_write) = receiver.split();
    let mut s_eof = false;
    let mut r_eof = false;
    let deadline = tokio::time::sleep(Duration::from_secs(10));
    tokio::pin!(deadline);

    while !(s_eof && r_eof) {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => break,
            _ = &mut deadline => break,
            res = read_frame(&mut s_read), if !s_eof => {
                match res {
                    Ok(Some(frame)) => {
                        handle_relayed_frame(&state, frame, &mut s_write, &mut r_write, session_gen).await?;
                    }
                    Ok(None) | Err(_) => {
                        s_eof = true;
                    }
                }
            }
            res = read_frame(&mut r_read), if !r_eof => {
                match res {
                    Ok(Some(frame)) => {
                        handle_relayed_frame(&state, frame, &mut r_write, &mut s_write, session_gen).await?;
                    }
                    Ok(None) | Err(_) => {
                        r_eof = true;
                    }
                }
            }
        }
    }
    Ok(())
}
