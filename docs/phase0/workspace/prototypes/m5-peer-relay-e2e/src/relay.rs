// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! Blind Tier 2 Peer Relay OS process: HMAC tickets, zero disk, optional 1-bit tamper, bounded wire sample.

use std::{
    collections::HashMap,
    net::Shutdown,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::Mutex,
    time::MissedTickBehavior,
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::tls::Res;

const MAX_LINE: usize = 4096;
const RELAY_BUF: usize = 64 * 1024;
const MAX_WIRE_SAMPLE: usize = 256 * 1024;
const TAMPER_AFTER_BYTES: u64 = 16 * 1024;
const PENDING_IDLE_TIMEOUT_MS: u64 = 30_000;
const SWEEP_INTERVAL_MS: u64 = 200;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RelayTicket {
    pub session_id: String,
    pub ticket_id: String,
    pub role: String,
    pub expires_at_ms: u64,
    pub mac_hex: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TicketHello {
    ticket: RelayTicket,
    claimed_role: String,
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hex_decode(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    let raw = text.as_bytes();
    let mut idx = 0;
    while idx < raw.len() {
        let pair = std::str::from_utf8(&raw[idx..idx + 2]).ok()?;
        let byte = u8::from_str_radix(pair, 16).ok()?;
        out.push(byte);
        idx += 2;
    }
    Some(out)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

fn read_proc_status_kib(field: &str) -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(field) {
            return rest.split_whitespace().next()?.parse::<u64>().ok();
        }
    }
    None
}

fn ticket_mac_input(session_id: &str, ticket_id: &str, role: &str, expires_at_ms: u64) -> Vec<u8> {
    format!("{session_id}\n{ticket_id}\n{role}\n{expires_at_ms}").into_bytes()
}

fn sign_ticket(
    key: &hmac::Key,
    session_id: &str,
    ticket_id: &str,
    role: &str,
    expires_at_ms: u64,
) -> RelayTicket {
    let msg = ticket_mac_input(session_id, ticket_id, role, expires_at_ms);
    let tag = hmac::sign(key, &msg);
    RelayTicket {
        session_id: session_id.to_string(),
        ticket_id: ticket_id.to_string(),
        role: role.to_string(),
        expires_at_ms,
        mac_hex: hex_encode(tag.as_ref()),
    }
}

fn verify_ticket(key: &hmac::Key, ticket: &RelayTicket) -> bool {
    let Some(sig) = hex_decode(&ticket.mac_hex) else {
        return false;
    };
    let msg = ticket_mac_input(
        &ticket.session_id,
        &ticket.ticket_id,
        &ticket.role,
        ticket.expires_at_ms,
    );
    hmac::verify(key, &msg, &sig).is_ok()
}

struct PendingPeer {
    role: String,
    stream: TcpStream,
    close_handle: Arc<std::net::TcpStream>,
    socket_id: u64,
    expires_at_ms: u64,
}

struct RelayState {
    hmac_key: hmac::Key,
    next_ticket_seq: AtomicU64,
    next_socket_id: AtomicU64,
    used_tickets: Mutex<HashMap<String, u64>>,
    pending: Mutex<HashMap<String, PendingPeer>>,
    tamper_sessions: Mutex<HashMap<String, u64>>,
    wire_sample: Mutex<Vec<u8>>,
    relayed_s2r_bytes: AtomicU64,
    relayed_r2s_bytes: AtomicU64,
    evicted_used_tickets: AtomicU64,
    evicted_pending_peers: AtomicU64,
    evicted_tamper_sessions: AtomicU64,
    tampered_bit: AtomicBool,
    active_sockets: Mutex<HashMap<u64, Arc<std::net::TcpStream>>>,
    tracker: TaskTracker,
    cancel: CancellationToken,
    baseline_rss_kib: u64,
}

impl RelayState {
    fn new(hmac_key: hmac::Key, baseline_rss_kib: u64) -> Self {
        Self {
            hmac_key,
            next_ticket_seq: AtomicU64::new(1),
            next_socket_id: AtomicU64::new(1),
            used_tickets: Mutex::new(HashMap::new()),
            pending: Mutex::new(HashMap::new()),
            tamper_sessions: Mutex::new(HashMap::new()),
            wire_sample: Mutex::new(Vec::new()),
            relayed_s2r_bytes: AtomicU64::new(0),
            relayed_r2s_bytes: AtomicU64::new(0),
            evicted_used_tickets: AtomicU64::new(0),
            evicted_pending_peers: AtomicU64::new(0),
            evicted_tamper_sessions: AtomicU64::new(0),
            tampered_bit: AtomicBool::new(false),
            active_sockets: Mutex::new(HashMap::new()),
            tracker: TaskTracker::new(),
            cancel: CancellationToken::new(),
            baseline_rss_kib,
        }
    }

    fn issue_pair(&self, session_id: &str, ttl_ms: u64) -> Res<(RelayTicket, RelayTicket, u64)> {
        let seq1 = self.next_ticket_seq.fetch_add(2, Ordering::Relaxed);
        let rng = SystemRandom::new();
        let mut nonce_a = [0u8; 8];
        let mut nonce_b = [0u8; 8];
        rng.fill(&mut nonce_a).map_err(|_| "rng failed")?;
        rng.fill(&mut nonce_b).map_err(|_| "rng failed")?;
        let exp = now_ms().saturating_add(ttl_ms);
        let tid_s = format!("t-{seq1}-{}", hex_encode(&nonce_a));
        let tid_r = format!("t-{}-{}", seq1 + 1, hex_encode(&nonce_b));
        let s_ticket = sign_ticket(&self.hmac_key, session_id, &tid_s, "sender", exp);
        let r_ticket = sign_ticket(&self.hmac_key, session_id, &tid_r, "receiver", exp);
        Ok((s_ticket, r_ticket, exp))
    }

    async fn register_socket(&self, sock: &Arc<std::net::TcpStream>) -> u64 {
        let id = self.next_socket_id.fetch_add(1, Ordering::Relaxed);
        self.active_sockets.lock().await.insert(id, sock.clone());
        id
    }

    async fn unregister_socket(&self, id: u64) {
        self.active_sockets.lock().await.remove(&id);
    }

    /// Acquire one lock at a time to prevent lock-order inversions and drop locks before OS shutdown.
    async fn prune_expired(&self, now: u64) {
        let used_removed = {
            let mut used = self.used_tickets.lock().await;
            let before = used.len();
            used.retain(|_, exp_ms| *exp_ms > now);
            before.saturating_sub(used.len()) as u64
        };
        if used_removed > 0 {
            self.evicted_used_tickets
                .fetch_add(used_removed, Ordering::Relaxed);
        }

        let tamper_removed = {
            let mut tamper = self.tamper_sessions.lock().await;
            let before = tamper.len();
            tamper.retain(|_, exp_ms| *exp_ms > now);
            before.saturating_sub(tamper.len()) as u64
        };
        if tamper_removed > 0 {
            self.evicted_tamper_sessions
                .fetch_add(tamper_removed, Ordering::Relaxed);
        }

        let evicted_peers = {
            let mut pending = self.pending.lock().await;
            let expired_keys: Vec<String> = pending
                .iter()
                .filter(|(_, peer)| peer.expires_at_ms <= now)
                .map(|(k, _)| k.clone())
                .collect();
            let mut evicted = Vec::with_capacity(expired_keys.len());
            for key in expired_keys {
                if let Some(peer) = pending.remove(&key) {
                    evicted.push(peer);
                }
            }
            evicted
        };
        if !evicted_peers.is_empty() {
            self.evicted_pending_peers
                .fetch_add(evicted_peers.len() as u64, Ordering::Relaxed);
            for peer in evicted_peers {
                let _ = peer.close_handle.shutdown(Shutdown::Both);
                self.unregister_socket(peer.socket_id).await;
            }
        }
    }

    async fn shutdown_all_sockets(&self) {
        let list: Vec<Arc<std::net::TcpStream>> = self
            .active_sockets
            .lock()
            .await
            .values()
            .cloned()
            .collect();
        for sock in list {
            let _ = sock.shutdown(Shutdown::Both);
        }
    }

    async fn drain_pending_and_shutdown(&self) {
        let pending_peers: Vec<PendingPeer> = {
            let mut pending = self.pending.lock().await;
            pending.drain().map(|(_, p)| p).collect()
        };
        for peer in pending_peers {
            let _ = peer.close_handle.shutdown(Shutdown::Both);
            self.unregister_socket(peer.socket_id).await;
        }
        let remaining: Vec<(u64, Arc<std::net::TcpStream>)> = {
            let mut sockets = self.active_sockets.lock().await;
            sockets.drain().collect()
        };
        for (_, sock) in remaining {
            let _ = sock.shutdown(Shutdown::Both);
        }
    }
}

async fn read_bounded_line(stream: &mut TcpStream) -> Res<String> {
    let mut reader = BufReader::new(stream);
    let mut buf = Vec::new();
    let mut limited = (&mut reader).take((MAX_LINE + 1) as u64);
    let n = limited.read_until(b'\n', &mut buf).await?;
    if n == 0 || n > MAX_LINE {
        return Err("invalid control/hello line length".into());
    }
    let text = String::from_utf8(buf)?;
    Ok(text.trim_end_matches(&['\r', '\n'][..]).to_string())
}

async fn send_json_line(stream: &mut TcpStream, value: &Value) -> Res<()> {
    let mut data = serde_json::to_vec(value)?;
    data.push(b'\n');
    stream.write_all(&data).await?;
    stream.flush().await?;
    Ok(())
}

async fn pump_half(
    mut reader: tokio::net::tcp::OwnedReadHalf,
    mut writer: tokio::net::tcp::OwnedWriteHalf,
    state: Arc<RelayState>,
    is_s2r: bool,
    tamper_once: bool,
) -> Res<u64> {
    let mut buf = vec![0u8; RELAY_BUF];
    let mut copied = 0u64;
    let mut did_tamper = false;
    loop {
        let n = tokio::select! {
            biased;
            _ = state.cancel.cancelled() => return Ok(copied),
            res = reader.read(&mut buf) => res?,
        };
        if n == 0 {
            let _ = writer.shutdown().await;
            return Ok(copied);
        }
        if is_s2r {
            // Retain strictly bounded in-memory sample for external plaintext-sentinel audit (0 disk files).
            let mut sample = state.wire_sample.lock().await;
            if sample.len() < MAX_WIRE_SAMPLE {
                let take = (MAX_WIRE_SAMPLE - sample.len()).min(n);
                sample.extend_from_slice(&buf[..take]);
            }
            drop(sample);
            if tamper_once && !did_tamper && copied + (n as u64) >= TAMPER_AFTER_BYTES {
                let flip_idx = if n > 64 { 64 } else { 0 };
                buf[flip_idx] ^= 0x01;
                did_tamper = true;
                state.tampered_bit.store(true, Ordering::Relaxed);
            }
        }
        tokio::select! {
            biased;
            _ = state.cancel.cancelled() => return Ok(copied),
            res = writer.write_all(&buf[..n]) => res?,
        };
        copied += n as u64;
        if is_s2r {
            state.relayed_s2r_bytes.fetch_add(n as u64, Ordering::Relaxed);
        } else {
            state.relayed_r2s_bytes.fetch_add(n as u64, Ordering::Relaxed);
        }
    }
}

async fn handle_relay_conn(mut stream: TcpStream, state: Arc<RelayState>) {
    let _ = stream.set_nodelay(true);
    let line = match tokio::time::timeout(Duration::from_secs(5), read_bounded_line(&mut stream)).await
    {
        Ok(Ok(l)) => l,
        _ => return,
    };
    let hello: TicketHello = match serde_json::from_str(&line) {
        Ok(h) => h,
        Err(_) => {
            let _ = send_json_line(&mut stream, &json!({"status": "Rejected", "code": "TicketMalformed"})).await;
            return;
        }
    };
    if !verify_ticket(&state.hmac_key, &hello.ticket) {
        let _ = send_json_line(&mut stream, &json!({"status": "Rejected", "code": "TicketInvalid"})).await;
        return;
    }
    if hello.ticket.role != hello.claimed_role
        || (hello.ticket.role != "sender" && hello.ticket.role != "receiver")
    {
        let _ = send_json_line(&mut stream, &json!({"status": "Rejected", "code": "TicketRoleMismatch"})).await;
        return;
    }
    let now = now_ms();
    state.prune_expired(now).await;
    if now >= hello.ticket.expires_at_ms {
        let _ = send_json_line(&mut stream, &json!({"status": "Rejected", "code": "TicketExpired"})).await;
        return;
    }
    {
        let mut used = state.used_tickets.lock().await;
        if used.contains_key(&hello.ticket.ticket_id) {
            let _ = send_json_line(&mut stream, &json!({"status": "Rejected", "code": "TicketReplayed"})).await;
            return;
        }
        used.insert(hello.ticket.ticket_id.clone(), hello.ticket.expires_at_ms);
    }

    let std_sock = match stream.into_std() {
        Ok(s) => s,
        Err(_) => return,
    };
    let handle = match std_sock.try_clone() {
        Ok(h) => Arc::new(h),
        Err(_) => return,
    };
    let stream = match TcpStream::from_std(std_sock) {
        Ok(s) => s,
        Err(_) => return,
    };
    let sock_id = state.register_socket(&handle).await;

    let session_id = hello.ticket.session_id.clone();
    let role = hello.ticket.role.clone();
    let pending_deadline_ms = hello
        .ticket
        .expires_at_ms
        .min(now.saturating_add(PENDING_IDLE_TIMEOUT_MS));
    enum PendingOutcome {
        Stored(Option<PendingPeer>),
        DuplicateRole(TcpStream, Arc<std::net::TcpStream>),
        Paired(PendingPeer, TcpStream, Arc<std::net::TcpStream>),
    }
    let outcome = {
        let mut pending = state.pending.lock().await;
        if let Some(existing) = pending.get(&session_id) {
            if existing.expires_at_ms <= now {
                let expired_old = pending.remove(&session_id);
                pending.insert(
                    session_id.clone(),
                    PendingPeer {
                        role,
                        stream,
                        close_handle: handle,
                        socket_id: sock_id,
                        expires_at_ms: pending_deadline_ms,
                    },
                );
                PendingOutcome::Stored(expired_old)
            } else if existing.role == role {
                PendingOutcome::DuplicateRole(stream, handle)
            } else if let Some(peer) = pending.remove(&session_id) {
                PendingOutcome::Paired(peer, stream, handle)
            } else {
                PendingOutcome::DuplicateRole(stream, handle)
            }
        } else {
            pending.insert(
                session_id.clone(),
                PendingPeer {
                    role,
                    stream,
                    close_handle: handle,
                    socket_id: sock_id,
                    expires_at_ms: pending_deadline_ms,
                },
            );
            PendingOutcome::Stored(None)
        }
    };
    let (peer, stream, handle) = match outcome {
        PendingOutcome::Stored(old_opt) => {
            if let Some(old_peer) = old_opt {
                state.evicted_pending_peers.fetch_add(1, Ordering::Relaxed);
                let _ = old_peer.close_handle.shutdown(Shutdown::Both);
                state.unregister_socket(old_peer.socket_id).await;
            }
            return;
        }
        PendingOutcome::DuplicateRole(mut dup_stream, dup_handle) => {
            let _ = send_json_line(
                &mut dup_stream,
                &json!({"status": "Rejected", "code": "DuplicateRole"}),
            )
            .await;
            let _ = dup_handle.shutdown(Shutdown::Both);
            state.unregister_socket(sock_id).await;
            return;
        }
        PendingOutcome::Paired(peer, stream, handle) => (peer, stream, handle),
    };

    let (mut sender_sock, mut receiver_sock) = if hello.ticket.role == "sender" {
        (stream, peer.stream)
    } else {
        (peer.stream, stream)
    };
    let ready_msg = json!({"status": "RelayReady", "session_id": session_id});
    if send_json_line(&mut sender_sock, &ready_msg).await.is_err()
        || send_json_line(&mut receiver_sock, &ready_msg).await.is_err()
    {
        let _ = peer.close_handle.shutdown(Shutdown::Both);
        let _ = handle.shutdown(Shutdown::Both);
        state.unregister_socket(peer.socket_id).await;
        state.unregister_socket(sock_id).await;
        return;
    }

    let tamper_once = state
        .tamper_sessions
        .lock()
        .await
        .remove(&session_id)
        .is_some_and(|exp_ms| exp_ms > now_ms());
    let (s_read, s_write) = sender_sock.into_split();
    let (r_read, r_write) = receiver_sock.into_split();
    let st_a = state.clone();
    let st_b = state.clone();
    let s2r = state
        .tracker
        .spawn(async move { pump_half(s_read, r_write, st_a, true, tamper_once).await });
    let r2s = state
        .tracker
        .spawn(async move { pump_half(r_read, s_write, st_b, false, false).await });
    let _ = tokio::join!(s2r, r2s);
    let _ = peer.close_handle.shutdown(Shutdown::Both);
    let _ = handle.shutdown(Shutdown::Both);
    state.unregister_socket(peer.socket_id).await;
    state.unregister_socket(sock_id).await;
}

async fn handle_control_conn(mut stream: TcpStream, state: Arc<RelayState>) {
    let _ = stream.set_nodelay(true);
    let Ok(Ok(line)) = tokio::time::timeout(Duration::from_secs(5), read_bounded_line(&mut stream)).await
    else {
        return;
    };
    let Ok(req) = serde_json::from_str::<Value>(&line) else {
        let _ = send_json_line(&mut stream, &json!({"error": "invalid json"})).await;
        return;
    };
    match req.get("cmd").and_then(Value::as_str) {
        Some("issue") => {
            state.prune_expired(now_ms()).await;
            let sid = req.get("session_id").and_then(Value::as_str).unwrap_or("default");
            let ttl_ms = req.get("ttl_ms").and_then(Value::as_u64).unwrap_or(10_000);
            let tamper = req.get("tamper_once").and_then(Value::as_bool).unwrap_or(false);
            match state.issue_pair(sid, ttl_ms) {
                Ok((st, rt, exp_ms)) => {
                    if tamper {
                        state
                            .tamper_sessions
                            .lock()
                            .await
                            .insert(sid.to_string(), exp_ms);
                    }
                    let _ = send_json_line(&mut stream, &json!({"sender_ticket": st, "receiver_ticket": rt})).await;
                }
                Err(e) => {
                    let _ = send_json_line(&mut stream, &json!({"error": e.to_string()})).await;
                }
            }
        }
        Some("stats") => {
            state.prune_expired(now_ms()).await;
            let sample_len = state.wire_sample.lock().await.len();
            let active_sockets = state.active_sockets.lock().await.len();
            let used_tickets = state.used_tickets.lock().await.len();
            let pending_count = state.pending.lock().await.len();
            let tamper_sessions = state.tamper_sessions.lock().await.len();
            let hwm = read_proc_status_kib("VmHWM:").unwrap_or(0);
            let rss = read_proc_status_kib("VmRSS:").unwrap_or(0);
            let _ = send_json_line(
                &mut stream,
                &json!({
                    "pid": std::process::id(),
                    "baselineRssKib": state.baseline_rss_kib,
                    "currentRssKib": rss,
                    "peakHwmKib": hwm,
                    "deltaHwmKib": hwm.saturating_sub(state.baseline_rss_kib),
                    "relayedS2rBytes": state.relayed_s2r_bytes.load(Ordering::Relaxed),
                    "relayedR2sBytes": state.relayed_r2s_bytes.load(Ordering::Relaxed),
                    "tamperedBit": state.tampered_bit.load(Ordering::Relaxed),
                    "wireSampleBytes": sample_len,
                    "activeSockets": active_sockets,
                    "usedTicketsCount": used_tickets,
                    "pendingCount": pending_count,
                    "tamperSessionsCount": tamper_sessions,
                    "evictedUsedTickets": state.evicted_used_tickets.load(Ordering::Relaxed),
                    "evictedPendingPeers": state.evicted_pending_peers.load(Ordering::Relaxed),
                    "evictedTamperSessions": state.evicted_tamper_sessions.load(Ordering::Relaxed),
                }),
            )
            .await;
        }
        Some("wire_sample") => {
            let data = state.wire_sample.lock().await.clone();
            let header = json!({"len": data.len()});
            let _ = send_json_line(&mut stream, &header).await;
            let _ = stream.write_all(&data).await;
            let _ = stream.flush().await;
        }
        Some("shutdown") => {
            let _ = send_json_line(&mut stream, &json!({"ok": true})).await;
            state.cancel.cancel();
            state.shutdown_all_sockets().await;
        }
        _ => {
            let _ = send_json_line(&mut stream, &json!({"error": "unknown cmd"})).await;
        }
    }
}

pub async fn run_relay() -> Res<Value> {
    let mut secret = [0u8; 32];
    SystemRandom::new()
        .fill(&mut secret)
        .map_err(|_| "relay secret generation failed")?;
    let baseline_rss_kib = read_proc_status_kib("VmRSS:").unwrap_or(0);
    let data_listener = TcpListener::bind("127.0.0.1:0").await?;
    let ctrl_listener = TcpListener::bind("127.0.0.1:0").await?;
    let relay_addr = data_listener.local_addr()?.to_string();
    let control_addr = ctrl_listener.local_addr()?.to_string();
    let state = Arc::new(RelayState::new(
        hmac::Key::new(hmac::HMAC_SHA256, &secret),
        baseline_rss_kib,
    ));

    println!(
        "{}",
        json!({
            "event": "ready",
            "role": "relay",
            "pid": std::process::id(),
            "relayAddr": relay_addr,
            "controlAddr": control_addr,
            "baselineRssKib": baseline_rss_kib,
        })
    );

    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut sweep_interval = tokio::time::interval(Duration::from_millis(SWEEP_INTERVAL_MS));
    sweep_interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            _ = sigterm.recv() => {
                state.cancel.cancel();
                state.shutdown_all_sockets().await;
                break;
            }
            _ = state.cancel.cancelled() => {
                state.shutdown_all_sockets().await;
                break;
            }
            _ = sweep_interval.tick() => {
                state.prune_expired(now_ms()).await;
            }
            accepted = data_listener.accept() => {
                if let Ok((sock, _)) = accepted {
                    let st = state.clone();
                    state.tracker.spawn(handle_relay_conn(sock, st));
                }
            }
            accepted = ctrl_listener.accept() => {
                if let Ok((sock, _)) = accepted {
                    let st = state.clone();
                    state.tracker.spawn(handle_control_conn(sock, st));
                }
            }
        }
    }

    let drain_t0 = Instant::now();
    state.drain_pending_and_shutdown().await;
    state.tracker.close();
    let within_500ms = tokio::time::timeout(Duration::from_millis(500), state.tracker.wait())
        .await
        .is_ok();
    let active_sockets = state.active_sockets.lock().await.len();
    let used_tickets = state.used_tickets.lock().await.len();
    let pending_count = state.pending.lock().await.len();
    let tamper_sessions = state.tamper_sessions.lock().await.len();
    let drain_ms = drain_t0.elapsed().as_secs_f64() * 1000.0;
    let hwm = read_proc_status_kib("VmHWM:").unwrap_or(0);
    Ok(json!({
        "event": "shutdown",
        "role": "relay",
        "pid": std::process::id(),
        "baselineRssKib": state.baseline_rss_kib,
        "peakHwmKib": hwm,
        "deltaHwmKib": hwm.saturating_sub(state.baseline_rss_kib),
        "relayedS2rBytes": state.relayed_s2r_bytes.load(Ordering::Relaxed),
        "relayedR2sBytes": state.relayed_r2s_bytes.load(Ordering::Relaxed),
        "tamperedBit": state.tampered_bit.load(Ordering::Relaxed),
        "activeSockets": active_sockets,
        "usedTicketsCount": used_tickets,
        "pendingCount": pending_count,
        "tamperSessionsCount": tamper_sessions,
        "evictedUsedTickets": state.evicted_used_tickets.load(Ordering::Relaxed),
        "evictedPendingPeers": state.evicted_pending_peers.load(Ordering::Relaxed),
        "evictedTamperSessions": state.evicted_tamper_sessions.load(Ordering::Relaxed),
        "drainMs": drain_ms,
        "within500ms": within_500ms,
        "orphanTasks": state.tracker.len(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn active_sockets_and_ttl_eviction_cleanup() -> Res<()> {
        let key = hmac::Key::new(hmac::HMAC_SHA256, &[7u8; 32]);
        let state = RelayState::new(key, 0);

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let client = TcpStream::connect(addr).await?;
        let (server, _) = listener.accept().await?;
        let std_sock = server.into_std()?;
        let close_handle = Arc::new(std_sock.try_clone()?);
        let server_stream = TcpStream::from_std(std_sock)?;
        let sock_id = state.register_socket(&close_handle).await;
        assert_eq!(state.active_sockets.lock().await.len(), 1);

        state.used_tickets.lock().await.insert("t-expired".to_string(), 100);
        state.used_tickets.lock().await.insert("t-live".to_string(), 500);
        state.tamper_sessions.lock().await.insert("s-expired".to_string(), 100);
        state.tamper_sessions.lock().await.insert("s-live".to_string(), 500);
        state.pending.lock().await.insert(
            "p-expired".to_string(),
            PendingPeer {
                role: "sender".to_string(),
                stream: server_stream,
                close_handle,
                socket_id: sock_id,
                expires_at_ms: 100,
            },
        );

        state.prune_expired(150).await;
        assert_eq!(state.active_sockets.lock().await.len(), 0);
        assert_eq!(state.pending.lock().await.len(), 0);
        assert_eq!(state.used_tickets.lock().await.len(), 1);
        assert_eq!(state.tamper_sessions.lock().await.len(), 1);
        assert_eq!(state.evicted_used_tickets.load(Ordering::Relaxed), 1);
        assert_eq!(state.evicted_pending_peers.load(Ordering::Relaxed), 1);
        assert_eq!(state.evicted_tamper_sessions.load(Ordering::Relaxed), 1);

        // Confirm live entries remain until their TTL elapses.
        state.prune_expired(600).await;
        assert_eq!(state.used_tickets.lock().await.len(), 0);
        assert_eq!(state.tamper_sessions.lock().await.len(), 0);
        drop(client);
        Ok(())
    }
}
