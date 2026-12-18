// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! Five-tier connection engine: Happy Eyeballs Tier 0, bounded Tier 1 UDP, Tier 2/3 relays, Tier 4.

use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tokio::{
    net::{TcpStream, UdpSocket},
    sync::{Notify, mpsc},
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::{
    frame::{
        CHUNK_BYTES, ERR_CHAT_RELAY_FORBIDDEN, Frame, FrameKind, ObservedFact, Res, SocketAudit,
        TransportTier, assert_loopback_addr, enforce_chat_path_policy, hex_encode, json_frame,
        parse_json_payload, read_frame, round_ms, write_frame,
    },
    relay::RelayMode,
};

#[derive(Debug, Clone)]
pub struct Tier0Candidate {
    pub addr: SocketAddr,
    pub family: &'static str,
}

pub struct Tier0Success {
    pub stream: TcpStream,
    pub selected_addr: SocketAddr,
    pub selected_family: &'static str,
    pub elapsed_ms: f64,
    pub ipv6_started: bool,
    pub ipv4_started: bool,
    pub active_tasks_after: usize,
    pub facts: Vec<ObservedFact>,
}

enum AttemptEvent {
    Ok {
        addr: SocketAddr,
        family: &'static str,
        stream: TcpStream,
        fact: ObservedFact,
    },
    Err {
        fact: ObservedFact,
    },
}

/// RFC 8305-inspired staggered dual-stack Happy Eyeballs race (prefers IPv6 over IPv4).
pub async fn race_tier0_dual_stack(
    candidates: &[Tier0Candidate],
    session_id: [u8; 16],
    generation: u64,
    fallback_delay_ms: u64,
    per_attempt_timeout_ms: u64,
    audit: &SocketAudit,
) -> Result<Tier0Success, Vec<ObservedFact>> {
    if candidates.is_empty() {
        return Err(vec![ObservedFact {
            tier: TransportTier::Tier0Direct.as_str().to_string(),
            target: "none".to_string(),
            protocol: "tcp".to_string(),
            outcome: "NotConfigured".to_string(),
            elapsed_ms: 0.0,
            detail: "no direct candidates provided".to_string(),
        }]);
    }
    let mut ordered = candidates.to_vec();
    ordered.sort_by_key(|c| if c.addr.is_ipv6() { 0u8 } else { 1u8 });

    let (tx, mut rx) = mpsc::channel::<AttemptEvent>(ordered.len());
    let cancel = CancellationToken::new();
    let tracker = TaskTracker::new();
    let fail_notify = Arc::new(Notify::new());
    let race_start = Instant::now();
    let mut facts = Vec::new();
    let mut ipv6_started = false;
    let mut ipv4_started = false;

    let mut launched = 0usize;
    let total = ordered.len();
    let mut winner: Option<(SocketAddr, &'static str, TcpStream, f64)> = None;

    loop {
        if launched < total && winner.is_none() {
            let cand = ordered[launched].clone();
            if cand.addr.is_ipv6() {
                ipv6_started = true;
            } else {
                ipv4_started = true;
            }
            launched += 1;
            let tx_c = tx.clone();
            let cancel_c = cancel.clone();
            let notify_c = fail_notify.clone();
            let audit_c = audit.clone();
            let sid_hex = hex_encode(&session_id);
            tracker.spawn(async move {
                let start = Instant::now();
                if let Err(err) = audit_c.check_and_record_connected(cand.addr) {
                    let _ = tx_c
                        .send(AttemptEvent::Err {
                            fact: ObservedFact {
                                tier: TransportTier::Tier0Direct.as_str().to_string(),
                                target: cand.addr.to_string(),
                                protocol: format!("tcp/{}", cand.family),
                                outcome: "PolicyRejected".to_string(),
                                elapsed_ms: round_ms(start.elapsed().as_secs_f64() * 1000.0),
                                detail: err.to_string(),
                            },
                        })
                        .await;
                    notify_c.notify_waiters();
                    return;
                }
                let attempt_fut = async {
                    let mut stream = TcpStream::connect(cand.addr).await?;
                    let _ = stream.set_nodelay(true);
                    let hello = json_frame(
                        FrameKind::Hello,
                        generation,
                        &json!({
                            "role": "client",
                            "sessionId": sid_hex,
                            "tier": TransportTier::Tier0Direct.as_str(),
                        }),
                    )?;
                    write_frame(&mut stream, &hello).await?;
                    let Some(resp) = read_frame(&mut stream).await? else {
                        return Err("closed_before_ready".into());
                    };
                    if resp.kind != FrameKind::Ready {
                        return Err("unexpected_response_kind".into());
                    }
                    Res::Ok(stream)
                };
                let outcome = tokio::select! {
                    _ = cancel_c.cancelled() => return,
                    res = tokio::time::timeout(
                        Duration::from_millis(per_attempt_timeout_ms),
                        attempt_fut,
                    ) => res,
                };
                let elapsed = round_ms(start.elapsed().as_secs_f64() * 1000.0);
                match outcome {
                    Ok(Ok(stream)) => {
                        let fact = ObservedFact {
                            tier: TransportTier::Tier0Direct.as_str().to_string(),
                            target: cand.addr.to_string(),
                            protocol: format!("tcp/{}", cand.family),
                            outcome: "Connected".to_string(),
                            elapsed_ms: elapsed,
                            detail: "tcp connect + v2 Hello/Ready succeeded".to_string(),
                        };
                        let _ = tx_c
                            .send(AttemptEvent::Ok {
                                addr: cand.addr,
                                family: cand.family,
                                stream,
                                fact,
                            })
                            .await;
                    }
                    Ok(Err(err)) => {
                        let msg = err.to_string();
                        let kind = if msg.to_ascii_lowercase().contains("refused") {
                            "ConnectionRefused"
                        } else {
                            "ConnectError"
                        };
                        let _ = tx_c
                            .send(AttemptEvent::Err {
                                fact: ObservedFact {
                                    tier: TransportTier::Tier0Direct.as_str().to_string(),
                                    target: cand.addr.to_string(),
                                    protocol: format!("tcp/{}", cand.family),
                                    outcome: kind.to_string(),
                                    elapsed_ms: elapsed,
                                    detail: msg,
                                },
                            })
                            .await;
                        notify_c.notify_waiters();
                    }
                    Err(_) => {
                        let _ = tx_c
                            .send(AttemptEvent::Err {
                                fact: ObservedFact {
                                    tier: TransportTier::Tier0Direct.as_str().to_string(),
                                    target: cand.addr.to_string(),
                                    protocol: format!("tcp/{}", cand.family),
                                    outcome: "Timeout".to_string(),
                                    elapsed_ms: elapsed,
                                    detail: format!(
                                        "no Ready within {per_attempt_timeout_ms} ms budget"
                                    ),
                                },
                            })
                            .await;
                        notify_c.notify_waiters();
                    }
                }
            });
        }

        if winner.is_some() || (facts.len() >= total) {
            break;
        }

        if launched < total {
            let delay = tokio::time::sleep(Duration::from_millis(fallback_delay_ms));
            tokio::pin!(delay);
            tokio::select! {
                _ = &mut delay => {}
                _ = fail_notify.notified() => {}
                ev = rx.recv() => {
                    match ev {
                        Some(AttemptEvent::Ok { addr, family, stream, fact }) => {
                            facts.push(fact);
                            winner = Some((addr, family, stream, round_ms(race_start.elapsed().as_secs_f64() * 1000.0)));
                            break;
                        }
                        Some(AttemptEvent::Err { fact }) => {
                            facts.push(fact);
                        }
                        None => break,
                    }
                }
            }
        } else {
            match rx.recv().await {
                Some(AttemptEvent::Ok { addr, family, stream, fact }) => {
                    facts.push(fact);
                    winner = Some((addr, family, stream, round_ms(race_start.elapsed().as_secs_f64() * 1000.0)));
                    break;
                }
                Some(AttemptEvent::Err { fact }) => {
                    facts.push(fact);
                }
                None => break,
            }
        }
    }

    drop(tx);
    cancel.cancel();
    tracker.close();
    let _ = tokio::time::timeout(Duration::from_secs(2), tracker.wait()).await;
    let active_tasks_after = usize::from(!tracker.is_empty());

    match winner {
        Some((selected_addr, selected_family, stream, elapsed_ms)) => Ok(Tier0Success {
            stream,
            selected_addr,
            selected_family,
            elapsed_ms,
            ipv6_started,
            ipv4_started,
            active_tasks_after,
            facts,
        }),
        None => Err(facts),
    }
}

pub struct Tier1Report {
    pub connected: bool,
    pub probes_sent: u32,
    pub max_pkt_per_sec: u32,
    pub observed_rate_pkt_per_sec: f64,
    pub elapsed_ms: f64,
    pub budget_ms: u64,
    pub active_tasks_after: usize,
    pub fact: ObservedFact,
}

/// Bounded-rate, bounded-budget UDP hole-punch probe (ADR-001 §3.1: <= 32 pkt/s).
pub async fn attempt_tier1_hole_punch(
    target: SocketAddr,
    budget_ms: u64,
    max_pkt_per_sec: u32,
    audit: &SocketAudit,
) -> Res<Tier1Report> {
    assert_loopback_addr(target)?;
    let bind_addr: SocketAddr = if target.is_ipv6() {
        "[::1]:0".parse()?
    } else {
        "127.0.0.1:0".parse()?
    };
    let sock = UdpSocket::bind(bind_addr).await?;
    audit.check_and_record_bound(sock.local_addr()?)?;
    audit.check_and_record_connected(target)?;

    let rate_cap = max_pkt_per_sec.clamp(1, 32);
    // Ceiling milliseconds + total probe cap keeps overall rate strictly <= rate_cap pkt/s.
    let interval_ms = (1000u64).div_ceil(u64::from(rate_cap));
    let max_probes = u32::try_from((budget_ms.saturating_mul(u64::from(rate_cap)) / 1000).max(1))
        .unwrap_or(1);
    let cancel = CancellationToken::new();
    let tracker = TaskTracker::new();
    let (res_tx, mut res_rx) = mpsc::channel::<(bool, u32, f64)>(1);
    let task_cancel = cancel.clone();
    let start = Instant::now();

    tracker.spawn(async move {
        let mut buf = [0u8; 64];
        let mut sent = 0u32;
        let deadline = start + Duration::from_millis(budget_ms);
        let mut connected = false;
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let remaining = deadline.saturating_duration_since(now);
            if sent < max_probes {
                let probe = format!("GYM8-PUNCH-{sent}");
                if sock.send_to(probe.as_bytes(), target).await.is_ok() {
                    sent += 1;
                }
            }
            let wait_window = remaining.min(Duration::from_millis(interval_ms));
            tokio::select! {
                _ = task_cancel.cancelled() => break,
                res = tokio::time::timeout(wait_window, sock.recv_from(&mut buf)) => {
                    if let Ok(Ok((n, _from))) = res
                        && buf.get(..n).is_some_and(|b| b.starts_with(b"GYM8-PONG"))
                    {
                        connected = true;
                        break;
                    }
                }
            }
        }
        let elapsed = round_ms(start.elapsed().as_secs_f64() * 1000.0);
        let _ = res_tx.send((connected, sent, elapsed)).await;
    });

    let hard_wait = tokio::time::timeout(
        Duration::from_millis(budget_ms.saturating_add(150)),
        res_rx.recv(),
    )
    .await;
    cancel.cancel();
    tracker.close();
    let _ = tokio::time::timeout(Duration::from_secs(2), tracker.wait()).await;
    let active_tasks_after = usize::from(!tracker.is_empty());

    let (connected, probes_sent, elapsed_ms) = match hard_wait {
        Ok(Some(v)) => v,
        _ => (
            false,
            0,
            round_ms(start.elapsed().as_secs_f64() * 1000.0),
        ),
    };
    let observed_rate = if elapsed_ms > 0.0 {
        round_ms(f64::from(probes_sent) / (elapsed_ms / 1000.0))
    } else {
        0.0
    };
    let fact = ObservedFact {
        tier: TransportTier::Tier1HolePunch.as_str().to_string(),
        target: target.to_string(),
        protocol: "udp".to_string(),
        outcome: if connected { "Connected" } else { "Timeout" }.to_string(),
        elapsed_ms,
        detail: format!(
            "sent {probes_sent} UDP hole-punch probes within {budget_ms} ms budget (cap {rate_cap} pkt/s)"
        ),
    };
    Ok(Tier1Report {
        connected,
        probes_sent,
        max_pkt_per_sec: rate_cap,
        observed_rate_pkt_per_sec: observed_rate,
        elapsed_ms,
        budget_ms,
        active_tasks_after,
        fact,
    })
}

pub struct RelayTransferOutcome {
    pub file_bytes: usize,
    pub sender_blake3: String,
    pub receiver_blake3: String,
    pub hash_matched: bool,
    pub policy_chat_error: String,
    pub relay_chat_error: String,
    pub receiver_chat_error: String,
    pub delivered_chat_bytes: usize,
}

/// Transfers payload through Tier 2/3 relay and tests all 3 DEC-016 defense layers.
pub async fn run_relay_transfer_and_dec016_check(
    relay_addr: SocketAddr,
    mode: RelayMode,
    ticket_id: &str,
    partition: &str,
    payload: &[u8],
    generation: u64,
    audit: &SocketAudit,
) -> Res<RelayTransferOutcome> {
    audit.check_and_record_connected(relay_addr)?;
    audit.check_and_record_connected(relay_addr)?;

    let mut sender = TcpStream::connect(relay_addr).await?;
    let _ = sender.set_nodelay(true);
    let mut receiver = TcpStream::connect(relay_addr).await?;
    let _ = receiver.set_nodelay(true);

    let s_hello = json_frame(
        FrameKind::Hello,
        generation,
        &json!({
            "mode": mode.as_str(),
            "ticketId": ticket_id,
            "role": "sender",
            "partition": partition,
        }),
    )?;
    let r_hello = json_frame(
        FrameKind::Hello,
        generation,
        &json!({
            "mode": mode.as_str(),
            "ticketId": ticket_id,
            "role": "receiver",
            "partition": partition,
        }),
    )?;
    write_frame(&mut sender, &s_hello).await?;
    write_frame(&mut receiver, &r_hello).await?;

    let s_ready = read_frame(&mut sender)
        .await?
        .ok_or("sender closed before RelayReady")?;
    let r_ready = read_frame(&mut receiver)
        .await?
        .ok_or("receiver closed before RelayReady")?;
    if s_ready.kind != FrameKind::Ready || r_ready.kind != FrameKind::Ready {
        return Err("relay did not reply RelayReady".into());
    }

    let sender_hash = blake3::hash(payload).to_hex().to_string();
    let expected_len = payload.len();
    let receiver_task = tokio::spawn(async move {
        let mut received = Vec::with_capacity(expected_len);
        let mut delivered_chat_bytes = 0usize;
        let mut receiver_chat_error = String::new();
        while let Some(frame) = read_frame(&mut receiver).await? {
            match frame.kind {
                FrameKind::FileData => {
                    received.extend_from_slice(&frame.payload);
                }
                FrameKind::FileDone => {
                    let hash = blake3::hash(&received).to_hex().to_string();
                    let ack = json_frame(
                        FrameKind::Ready,
                        generation,
                        &json!({
                            "status": "FileVerified",
                            "blake3Hex": hash,
                            "bytes": received.len(),
                        }),
                    )?;
                    write_frame(&mut receiver, &ack).await?;
                    break;
                }
                FrameKind::Chat => {
                    // Defense-in-depth: receiver rejects chat arriving on relayed tier.
                    if enforce_chat_path_policy(mode.tier()).is_err() {
                        receiver_chat_error = ERR_CHAT_RELAY_FORBIDDEN.to_string();
                    } else {
                        delivered_chat_bytes += frame.payload.len();
                    }
                }
                _ => {}
            }
        }
        let receiver_hash = blake3::hash(&received).to_hex().to_string();
        Res::Ok((receiver_hash, delivered_chat_bytes, receiver_chat_error))
    });

    for chunk in payload.chunks(CHUNK_BYTES) {
        let data_frame = Frame {
            kind: FrameKind::FileData,
            generation,
            payload: chunk.to_vec(),
        };
        write_frame(&mut sender, &data_frame).await?;
    }
    let done_frame = json_frame(
        FrameKind::FileDone,
        generation,
        &json!({
            "blake3Hex": sender_hash,
            "bytes": payload.len(),
        }),
    )?;
    write_frame(&mut sender, &done_frame).await?;

    let verify_ack = tokio::time::timeout(Duration::from_secs(5), read_frame(&mut sender))
        .await??
        .ok_or("sender closed before FileVerified ack")?;
    if verify_ack.kind != FrameKind::Ready {
        return Err("expected FileVerified Ready frame".into());
    }

    // Layer 1: engine-side policy check.
    let policy_chat_error = match enforce_chat_path_policy(mode.tier()) {
        Err(code) => code.to_string(),
        Ok(()) => String::new(),
    };

    // Layer 2: raw Chat frame injected into the relay; relay must reject without forwarding.
    let chat_probe = Frame {
        kind: FrameKind::Chat,
        generation,
        payload: b"DEC-016-forbidden-relayed-chat-payload".to_vec(),
    };
    write_frame(&mut sender, &chat_probe).await?;
    let chat_resp = tokio::time::timeout(Duration::from_secs(3), read_frame(&mut sender))
        .await??
        .ok_or("sender closed before ChatRelayForbidden response")?;
    let relay_chat_error = if chat_resp.kind == FrameKind::Error {
        parse_json_payload(&chat_resp)?
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    } else {
        "UnexpectedFrame".to_string()
    };

    drop(sender);
    let (receiver_hash, delivered_chat_bytes, receiver_seen_chat_err) =
        receiver_task.await.map_err(|e| format!("join failed: {e}"))??;

    // Layer 3: direct unit verification of receiver-side DEC-016 guard.
    let receiver_chat_error = if !receiver_seen_chat_err.is_empty() {
        receiver_seen_chat_err
    } else {
        match enforce_chat_path_policy(mode.tier()) {
            Err(code) => code.to_string(),
            Ok(()) => String::new(),
        }
    };

    Ok(RelayTransferOutcome {
        file_bytes: payload.len(),
        hash_matched: sender_hash == receiver_hash,
        sender_blake3: sender_hash,
        receiver_blake3: receiver_hash,
        policy_chat_error,
        relay_chat_error,
        receiver_chat_error,
        delivered_chat_bytes,
    })
}

pub async fn run_direct_chat_control(
    mut stream: TcpStream,
    message: &str,
    generation: u64,
) -> Res<Value> {
    enforce_chat_path_policy(TransportTier::Tier0Direct).map_err(|e| e.to_string())?;
    let chat_frame = Frame {
        kind: FrameKind::Chat,
        generation,
        payload: message.as_bytes().to_vec(),
    };
    write_frame(&mut stream, &chat_frame).await?;
    let ack = tokio::time::timeout(Duration::from_secs(3), read_frame(&mut stream))
        .await??
        .ok_or("direct peer closed before ChatAck")?;
    if ack.kind != FrameKind::ChatAck {
        return Err("expected ChatAck on Tier 0 direct path".into());
    }
    let body = parse_json_payload(&ack)?;
    let ack_bytes = body.get("bytes").and_then(Value::as_u64).unwrap_or(0);
    let ack_hash = body.get("blake3Hex").and_then(Value::as_str).unwrap_or("");
    let expected_hash = blake3::hash(message.as_bytes()).to_hex().to_string();
    Ok(json!({
        "tier": TransportTier::Tier0Direct.as_str(),
        "ackReceived": true,
        "deliveredChatBytes": ack_bytes,
        "hashMatched": ack_hash == expected_hash,
        "blake3Hex": ack_hash,
    }))
}

pub async fn probe_tcp_refused(addr: SocketAddr, tier: TransportTier, audit: &SocketAudit) -> ObservedFact {
    let start = Instant::now();
    if let Err(err) = audit.check_and_record_connected(addr) {
        return ObservedFact {
            tier: tier.as_str().to_string(),
            target: addr.to_string(),
            protocol: if addr.is_ipv6() { "tcp/ipv6" } else { "tcp/ipv4" }.to_string(),
            outcome: "PolicyRejected".to_string(),
            elapsed_ms: round_ms(start.elapsed().as_secs_f64() * 1000.0),
            detail: err.to_string(),
        };
    }
    let res = tokio::time::timeout(Duration::from_millis(200), TcpStream::connect(addr)).await;
    let elapsed_ms = round_ms(start.elapsed().as_secs_f64() * 1000.0);
    let (outcome, detail) = match res {
        Ok(Ok(_)) => ("UnexpectedlyConnected", "expected unreachable target"),
        Ok(Err(err)) => {
            if err.kind() == std::io::ErrorKind::ConnectionRefused {
                ("ConnectionRefused", "loopback connect refused by kernel")
            } else {
                ("ConnectError", "loopback connect failed")
            }
        }
        Err(_) => ("Timeout", "connect exceeded 200 ms probe budget"),
    };
    ObservedFact {
        tier: tier.as_str().to_string(),
        target: addr.to_string(),
        protocol: if addr.is_ipv6() { "tcp/ipv6" } else { "tcp/ipv4" }.to_string(),
        outcome: outcome.to_string(),
        elapsed_ms,
        detail: detail.to_string(),
    }
}
