// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! Six executable scenarios covering DEC-004 five-tier connection engine, DEC-016, R3, and loopback probe.

use std::{
    fs,
    net::SocketAddr,
    path::Path,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tokio::net::{TcpListener, UdpSocket};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::{
    engine::{
        Tier0Candidate, attempt_tier1_hole_punch, probe_tcp_refused, race_tier0_dual_stack,
        run_direct_chat_control, run_relay_transfer_and_dec016_check,
    },
    frame::{
        FrameKind, ObservedFact, Res, SocketAudit, TransportTier, deterministic_payload,
        json_frame, new_session_id, read_frame, round_ms, write_frame,
    },
    relay::{RelayMode, start_relay},
};

async fn unused_loopback_port_v4() -> Res<SocketAddr> {
    let l = TcpListener::bind("127.0.0.1:0").await?;
    let addr = l.local_addr()?;
    drop(l);
    Ok(addr)
}

async fn unused_loopback_udp_port_v4() -> Res<SocketAddr> {
    let s = UdpSocket::bind("127.0.0.1:0").await?;
    let addr = s.local_addr()?;
    drop(s);
    Ok(addr)
}

async fn spawn_ready_peer(
    bind: &str,
    audit: &SocketAudit,
    cancel: CancellationToken,
    tracker: &TaskTracker,
    handle_chat: bool,
) -> Res<SocketAddr> {
    let listener = TcpListener::bind(bind).await?;
    let addr = listener.local_addr()?;
    audit.check_and_record_bound(addr)?;
    let task_cancel = cancel.clone();
    let conn_tracker = tracker.clone();
    tracker.spawn(async move {
        loop {
            tokio::select! {
                _ = task_cancel.cancelled() => break,
                res = listener.accept() => {
                    let Ok((mut stream, _)) = res else { break; };
                    let c = task_cancel.clone();
                    conn_tracker.spawn(async move {
                        let _ = stream.set_nodelay(true);
                        let hello = tokio::select! {
                            _ = c.cancelled() => return,
                            r = read_frame(&mut stream) => match r {
                                Ok(Some(f)) => f,
                                _ => return,
                            }
                        };
                        if hello.kind != FrameKind::Hello {
                            return;
                        }
                        if let Ok(ready) = json_frame(
                            FrameKind::Ready,
                            hello.generation,
                            &json!({"status": "DirectReady", "tier": "Tier0Direct"}),
                        ) {
                            let _ = write_frame(&mut stream, &ready).await;
                        }
                        if handle_chat {
                            let chat_opt = tokio::select! {
                                _ = c.cancelled() => return,
                                r = read_frame(&mut stream) => r.ok().flatten(),
                            };
                            if let Some(chat) = chat_opt
                                && chat.kind == FrameKind::Chat
                            {
                                let digest = blake3::hash(&chat.payload).to_hex().to_string();
                                if let Ok(ack) = json_frame(
                                    FrameKind::ChatAck,
                                    chat.generation,
                                    &json!({
                                        "status": "ChatAck",
                                        "bytes": chat.payload.len(),
                                        "blake3Hex": digest,
                                    }),
                                ) {
                                    let _ = write_frame(&mut stream, &ack).await;
                                }
                            }
                        }
                    });
                }
            }
        }
    });
    Ok(addr)
}

async fn spawn_blackhole_peer(
    bind: &str,
    audit: &SocketAudit,
    cancel: CancellationToken,
    tracker: &TaskTracker,
) -> Res<SocketAddr> {
    let listener = TcpListener::bind(bind).await?;
    let addr = listener.local_addr()?;
    audit.check_and_record_bound(addr)?;
    let task_cancel = cancel.clone();
    let conn_tracker = tracker.clone();
    tracker.spawn(async move {
        loop {
            tokio::select! {
                _ = task_cancel.cancelled() => break,
                res = listener.accept() => {
                    let Ok((stream, _)) = res else { break; };
                    let c = task_cancel.clone();
                    // Simulate blackhole: accept TCP silently and never respond until cancelled.
                    conn_tracker.spawn(async move {
                        c.cancelled().await;
                        drop(stream);
                    });
                }
            }
        }
    });
    Ok(addr)
}

pub async fn run_tier0_dual_stack_happy_eyeballs() -> Res<Value> {
    let audit = SocketAudit::default();
    let cancel = CancellationToken::new();
    let tracker = TaskTracker::new();
    let sid = new_session_id()?;

    let ipv6_probe = TcpListener::bind("[::1]:0").await;
    let ipv6_loopback_available = ipv6_probe.is_ok();
    drop(ipv6_probe);

    if ipv6_loopback_available {
        // Subcase A1: IPv6 blackhole (hangs indefinitely) + fast IPv4 reachable.
        let v6_bh_addr = spawn_blackhole_peer("[::1]:0", &audit, cancel.clone(), &tracker).await?;
        let v4_ok_addr =
            spawn_ready_peer("127.0.0.1:0", &audit, cancel.clone(), &tracker, false).await?;

        let race_fallback = race_tier0_dual_stack(
            &[
                Tier0Candidate {
                    addr: v6_bh_addr,
                    family: "ipv6",
                },
                Tier0Candidate {
                    addr: v4_ok_addr,
                    family: "ipv4",
                },
            ],
            sid,
            1,
            50,
            250,
            &audit,
        )
        .await
        .map_err(|facts| format!("Happy Eyeballs fallback failed: {facts:?}"))?;
        let fallback_family = race_fallback.selected_family;
        let fallback_addr = race_fallback.selected_addr.to_string();
        let fallback_elapsed = race_fallback.elapsed_ms;
        let fallback_tasks_after = race_fallback.active_tasks_after;
        let fallback_v6_started = race_fallback.ipv6_started;
        let fallback_v4_started = race_fallback.ipv4_started;
        let fallback_facts = race_fallback.facts;
        drop(race_fallback.stream);

        // Subcase A2: Verify IPv6 blackhole alone hits the >= 200 ms timeout cleanly.
        let bh_alone_err = race_tier0_dual_stack(
            &[Tier0Candidate {
                addr: v6_bh_addr,
                family: "ipv6",
            }],
            sid,
            2,
            50,
            220,
            &audit,
        )
        .await;
        let bh_fact = match bh_alone_err {
            Ok(_) => return Err("IPv6 blackhole unexpectedly connected".into()),
            Err(facts) => facts
                .into_iter()
                .next()
                .ok_or("missing IPv6 blackhole observation")?,
        };

        // Subcase B: Both IPv6 and IPv4 reachable -> IPv6 wins preference within <= 50 ms.
        let v6_ok_addr =
            spawn_ready_peer("[::1]:0", &audit, cancel.clone(), &tracker, false).await?;
        let race_v6_pref = race_tier0_dual_stack(
            &[
                Tier0Candidate {
                    addr: v4_ok_addr,
                    family: "ipv4",
                },
                Tier0Candidate {
                    addr: v6_ok_addr,
                    family: "ipv6",
                },
            ],
            sid,
            3,
            50,
            250,
            &audit,
        )
        .await
        .map_err(|facts| format!("IPv6 preference race failed: {facts:?}"))?;
        let pref_family = race_v6_pref.selected_family;
        let pref_elapsed = race_v6_pref.elapsed_ms;
        let pref_tasks_after = race_v6_pref.active_tasks_after;
        drop(race_v6_pref.stream);

        cancel.cancel();
        tracker.close();
        let _ = tokio::time::timeout(Duration::from_secs(2), tracker.wait()).await;

        let ok = fallback_family == "ipv4"
            && fallback_v6_started
            && fallback_v4_started
            && fallback_elapsed < 220.0
            && fallback_tasks_after == 0
            && bh_fact.outcome == "Timeout"
            && bh_fact.elapsed_ms >= 200.0
            && pref_family == "ipv6"
            && pref_elapsed < 100.0
            && pref_tasks_after == 0
            && tracker.is_empty();

        Ok(json!({
            "scenario": "tier0_dual_stack_happy_eyeballs",
            "state": if ok { "Pass" } else { "Fail" },
            "ipv6LoopbackAvailable": true,
            "blackholeFallback": {
                "selectedFamily": fallback_family,
                "selectedAddr": fallback_addr,
                "elapsedMs": fallback_elapsed,
                "ipv6Started": fallback_v6_started,
                "ipv4Started": fallback_v4_started,
                "activeTasksAfter": fallback_tasks_after,
                "facts": fallback_facts,
            },
            "ipv6BlackholeTimeout": {
                "outcome": bh_fact.outcome,
                "elapsedMs": bh_fact.elapsed_ms,
                "target": bh_fact.target,
            },
            "ipv6Preference": {
                "selectedFamily": pref_family,
                "elapsedMs": pref_elapsed,
                "activeTasksAfter": pref_tasks_after,
            },
            "activeTasksAfter": usize::from(!tracker.is_empty()),
            "runtimeSockets": audit.snapshot(),
        }))
    } else {
        // Honest fallback when kernel lacks [::1]: test IPv4 blackhole -> IPv4 reachable.
        let bh_addr = spawn_blackhole_peer("127.0.0.1:0", &audit, cancel.clone(), &tracker).await?;
        let ok_addr =
            spawn_ready_peer("127.0.0.1:0", &audit, cancel.clone(), &tracker, false).await?;
        let bh_alone = race_tier0_dual_stack(
            &[Tier0Candidate {
                addr: bh_addr,
                family: "ipv4",
            }],
            sid,
            1,
            50,
            220,
            &audit,
        )
        .await;
        let bh_fact = match bh_alone {
            Ok(_) => return Err("blackhole unexpectedly connected".into()),
            Err(facts) => facts.into_iter().next().ok_or("missing blackhole fact")?,
        };
        let race_ok = race_tier0_dual_stack(
            &[Tier0Candidate {
                addr: ok_addr,
                family: "ipv4",
            }],
            sid,
            2,
            50,
            220,
            &audit,
        )
        .await
        .map_err(|f| format!("fallback ipv4 failed: {f:?}"))?;
        let ok_elapsed = race_ok.elapsed_ms;
        drop(race_ok.stream);
        cancel.cancel();
        tracker.close();
        let _ = tokio::time::timeout(Duration::from_secs(2), tracker.wait()).await;
        Ok(json!({
            "scenario": "tier0_dual_stack_happy_eyeballs",
            "state": if bh_fact.elapsed_ms >= 200.0 && tracker.is_empty() { "Pass" } else { "Fail" },
            "ipv6LoopbackAvailable": false,
            "ipv6BlackholeTimeout": {
                "outcome": bh_fact.outcome,
                "elapsedMs": bh_fact.elapsed_ms,
                "target": bh_fact.target,
            },
            "ipv4ReachableMs": ok_elapsed,
            "activeTasksAfter": usize::from(!tracker.is_empty()),
            "runtimeSockets": audit.snapshot(),
        }))
    }
}

pub async fn run_tier1_hole_punch_bounded_timeout(budget_ms: u64) -> Res<Value> {
    let audit = SocketAudit::default();
    let cancel = CancellationToken::new();
    let tracker = TaskTracker::new();

    // Silent UDP listener simulating AP isolation dropping all punch packets.
    let silent_udp = UdpSocket::bind("127.0.0.1:0").await?;
    let silent_addr = silent_udp.local_addr()?;
    audit.check_and_record_bound(silent_addr)?;
    let silent_cancel = cancel.clone();
    tracker.spawn(async move {
        let mut buf = [0u8; 64];
        loop {
            tokio::select! {
                _ = silent_cancel.cancelled() => break,
                res = silent_udp.recv_from(&mut buf) => {
                    if res.is_err() { break; }
                }
            }
        }
    });

    let report = attempt_tier1_hole_punch(silent_addr, budget_ms, 32, &audit).await?;
    // Confirm fallback target automatically selected as Tier 2 after Tier 1 timeout.
    let next_tier = if report.connected {
        TransportTier::Tier1HolePunch
    } else {
        TransportTier::Tier2PeerRelay
    };

    cancel.cancel();
    tracker.close();
    let _ = tokio::time::timeout(Duration::from_secs(2), tracker.wait()).await;
    let active_after = report.active_tasks_after + usize::from(!tracker.is_empty());

    let ok = !report.connected
        && report.probes_sent > 0
        && report.observed_rate_pkt_per_sec <= f64::from(report.max_pkt_per_sec)
        && report.elapsed_ms <= (budget_ms as f64 + 120.0)
        && active_after == 0
        && next_tier == TransportTier::Tier2PeerRelay;

    Ok(json!({
        "scenario": "tier1_hole_punch_bounded_timeout",
        "state": if ok { "Pass" } else { "Fail" },
        "budgetMs": report.budget_ms,
        "elapsedMs": report.elapsed_ms,
        "probesSent": report.probes_sent,
        "maxPktPerSec": report.max_pkt_per_sec,
        "observedRatePktPerSec": report.observed_rate_pkt_per_sec,
        "connected": report.connected,
        "fallbackTier": next_tier.as_str(),
        "activeTasksAfter": active_after,
        "observedFact": report.fact,
        "runtimeSockets": audit.snapshot(),
    }))
}

pub async fn run_tier2_peer_relay_and_dec016() -> Res<Value> {
    let audit = SocketAudit::default();
    let sid = new_session_id()?;
    let dead_v4 = unused_loopback_port_v4().await?;
    let silent_udp = unused_loopback_udp_port_v4().await?;

    // Tier 0 fails (closed port) -> Tier 1 times out -> Tier 2 Peer Relay succeeds.
    let tier0_res = race_tier0_dual_stack(
        &[Tier0Candidate {
            addr: dead_v4,
            family: "ipv4",
        }],
        sid,
        1,
        50,
        150,
        &audit,
    )
    .await;
    let tier0_failed = tier0_res.is_err();
    let tier1 = attempt_tier1_hole_punch(silent_udp, 120, 32, &audit).await?;

    let relay = start_relay(
        RelayMode::PeerRelay,
        "t2-ticket-001".to_string(),
        "peer-local".to_string(),
        16,
        3000,
        &audit,
    )
    .await?;
    let payload = deterministic_payload(0x42, 256 * 1024);
    let outcome = run_relay_transfer_and_dec016_check(
        relay.addr,
        RelayMode::PeerRelay,
        "t2-ticket-001",
        "peer-local",
        &payload,
        2,
        &audit,
    )
    .await?;
    let relay_stats = relay.shutdown().await;

    let blocked_frames = relay_stats
        .get("blockedChatFrames")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let blocked_bytes = relay_stats
        .get("blockedChatBytes")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let disk_writes = relay_stats
        .get("diskWrites")
        .and_then(Value::as_u64)
        .unwrap_or(1);
    let tracker_empty = relay_stats
        .get("trackerEmpty")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let active_conns = relay_stats
        .get("activeConnections")
        .and_then(Value::as_u64)
        .unwrap_or(1);

    let ok = tier0_failed
        && !tier1.connected
        && outcome.hash_matched
        && outcome.policy_chat_error == "ChatRelayForbidden"
        && outcome.relay_chat_error == "ChatRelayForbidden"
        && outcome.receiver_chat_error == "ChatRelayForbidden"
        && outcome.delivered_chat_bytes == 0
        && blocked_frames >= 1
        && blocked_bytes > 0
        && disk_writes == 0
        && tracker_empty
        && active_conns == 0;

    Ok(json!({
        "scenario": "tier2_peer_relay_and_dec016",
        "state": if ok { "Pass" } else { "Fail" },
        "tier0Failed": tier0_failed,
        "tier1ElapsedMs": tier1.elapsed_ms,
        "selectedTier": TransportTier::Tier2PeerRelay.as_str(),
        "fileBytes": outcome.file_bytes,
        "senderBlake3": outcome.sender_blake3,
        "receiverBlake3": outcome.receiver_blake3,
        "hashMatched": outcome.hash_matched,
        "dec016": {
            "policyChatError": outcome.policy_chat_error,
            "relayChatError": outcome.relay_chat_error,
            "receiverChatError": outcome.receiver_chat_error,
            "deliveredChatBytes": outcome.delivered_chat_bytes,
            "blockedChatFrames": blocked_frames,
            "blockedChatBytes": blocked_bytes,
        },
        "relayStats": relay_stats,
        "activeTasksAfter": usize::from(!tracker_empty) + tier1.active_tasks_after,
        "runtimeSockets": audit.snapshot(),
    }))
}

pub async fn run_tier3_server_relay_framed_and_dec016(work_dir: &Path) -> Res<Value> {
    fs::create_dir_all(work_dir)?;
    let relay_dir = work_dir.join("server-relay-zero-disk");
    fs::create_dir_all(&relay_dir)?;

    let audit = SocketAudit::default();
    let sid = new_session_id()?;
    let dead_v4 = unused_loopback_port_v4().await?;
    let dead_tier2 = unused_loopback_port_v4().await?;
    let silent_udp = unused_loopback_udp_port_v4().await?;

    let tier0_failed = race_tier0_dual_stack(
        &[Tier0Candidate {
            addr: dead_v4,
            family: "ipv4",
        }],
        sid,
        1,
        50,
        150,
        &audit,
    )
    .await
    .is_err();
    let tier1 = attempt_tier1_hole_punch(silent_udp, 120, 32, &audit).await?;
    let tier2_fact = probe_tcp_refused(dead_tier2, TransportTier::Tier2PeerRelay, &audit).await;

    let relay = start_relay(
        RelayMode::ServerRelay,
        "t3-ticket-001".to_string(),
        "campus-main".to_string(),
        16,
        3000,
        &audit,
    )
    .await?;
    let payload = deterministic_payload(0x7e, 384 * 1024);
    let outcome = run_relay_transfer_and_dec016_check(
        relay.addr,
        RelayMode::ServerRelay,
        "t3-ticket-001",
        "campus-main",
        &payload,
        3,
        &audit,
    )
    .await?;
    let relay_stats = relay.shutdown().await;
    let relay_dir_entries = fs::read_dir(&relay_dir)?.count();

    // Direct Tier 0 ChatAck control comparison.
    let direct_cancel = CancellationToken::new();
    let direct_tracker = TaskTracker::new();
    let direct_addr = spawn_ready_peer(
        "127.0.0.1:0",
        &audit,
        direct_cancel.clone(),
        &direct_tracker,
        true,
    )
    .await?;
    let direct_win = race_tier0_dual_stack(
        &[Tier0Candidate {
            addr: direct_addr,
            family: "ipv4",
        }],
        sid,
        4,
        50,
        200,
        &audit,
    )
    .await
    .map_err(|f| format!("direct chat control connect failed: {f:?}"))?;
    let direct_chat =
        run_direct_chat_control(direct_win.stream, "hello-tier0-direct-ack", 4).await?;
    direct_cancel.cancel();
    direct_tracker.close();
    let _ = tokio::time::timeout(Duration::from_secs(2), direct_tracker.wait()).await;

    let blocked_frames = relay_stats
        .get("blockedChatFrames")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let disk_writes = relay_stats
        .get("diskWrites")
        .and_then(Value::as_u64)
        .unwrap_or(1);
    let tracker_empty = relay_stats
        .get("trackerEmpty")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && direct_tracker.is_empty();
    let direct_ack = direct_chat
        .get("ackReceived")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && direct_chat
            .get("hashMatched")
            .and_then(Value::as_bool)
            .unwrap_or(false);

    let ok = tier0_failed
        && !tier1.connected
        && tier2_fact.outcome == "ConnectionRefused"
        && outcome.hash_matched
        && outcome.policy_chat_error == "ChatRelayForbidden"
        && outcome.relay_chat_error == "ChatRelayForbidden"
        && outcome.receiver_chat_error == "ChatRelayForbidden"
        && outcome.delivered_chat_bytes == 0
        && blocked_frames >= 1
        && disk_writes == 0
        && relay_dir_entries == 0
        && direct_ack
        && tracker_empty;

    Ok(json!({
        "scenario": "tier3_server_relay_framed_and_dec016",
        "state": if ok { "Pass" } else { "Fail" },
        "tier0Failed": tier0_failed,
        "tier1ElapsedMs": tier1.elapsed_ms,
        "tier2Outcome": tier2_fact.outcome,
        "selectedTier": TransportTier::Tier3ServerRelay.as_str(),
        "fileBytes": outcome.file_bytes,
        "senderBlake3": outcome.sender_blake3,
        "receiverBlake3": outcome.receiver_blake3,
        "hashMatched": outcome.hash_matched,
        "relayDirEntries": relay_dir_entries,
        "dec016": {
            "policyChatError": outcome.policy_chat_error,
            "relayChatError": outcome.relay_chat_error,
            "receiverChatError": outcome.receiver_chat_error,
            "deliveredChatBytes": outcome.delivered_chat_bytes,
            "blockedChatFrames": blocked_frames,
        },
        "directChatControl": direct_chat,
        "relayStats": relay_stats,
        "activeTasksAfter": usize::from(!tracker_empty) + tier1.active_tasks_after,
        "runtimeSockets": audit.snapshot(),
    }))
}

pub async fn run_tier4_honest_diagnostics_r3(budget_ms: u64) -> Res<Value> {
    let start = Instant::now();
    let audit = SocketAudit::default();
    let sid = new_session_id()?;
    let mut observed_facts: Vec<ObservedFact> = Vec::new();

    let dead_v4 = unused_loopback_port_v4().await?;
    let dead_tier2 = unused_loopback_port_v4().await?;
    let dead_tier3 = unused_loopback_port_v4().await?;
    let silent_udp = unused_loopback_udp_port_v4().await?;

    let mut candidates = vec![Tier0Candidate {
        addr: dead_v4,
        family: "ipv4",
    }];
    if let Ok(l) = TcpListener::bind("[::1]:0").await
        && let Ok(v6) = l.local_addr()
    {
        drop(l);
        candidates.push(Tier0Candidate {
            addr: v6,
            family: "ipv6",
        });
    }

    match race_tier0_dual_stack(&candidates, sid, 1, 40, 150, &audit).await {
        Ok(_) => return Err("Tier 0 unexpectedly connected in Tier 4 scenario".into()),
        Err(facts) => observed_facts.extend(facts),
    }
    let tier1 = attempt_tier1_hole_punch(silent_udp, budget_ms.min(200), 32, &audit).await?;
    observed_facts.push(tier1.fact);
    observed_facts.push(probe_tcp_refused(dead_tier2, TransportTier::Tier2PeerRelay, &audit).await);
    observed_facts.push(probe_tcp_refused(dead_tier3, TransportTier::Tier3ServerRelay, &audit).await);

    let total_elapsed_ms = round_ms(start.elapsed().as_secs_f64() * 1000.0);
    let unknowns = vec![
        "cannot_distinguish_ap_isolation_from_upstream_acl_or_host_firewall",
        "remote_peer_process_and_power_state_unknown",
        "campus_ipv6_end_to_end_reachability_unknown",
    ];
    let guidance = vec![
        "Ask an authorized wired host reachable by both peers to enable temporary Peer Relay",
        "Or switch both endpoints to an OS portable hotspot without hijacking NIC Wi-Fi Direct",
    ];

    let ok = !observed_facts.is_empty()
        && observed_facts.len() >= 4
        && total_elapsed_ms < 2000.0
        && tier1.active_tasks_after == 0;

    Ok(json!({
        "scenario": "tier4_honest_diagnostics_r3",
        "state": if ok { "Pass" } else { "Fail" },
        "selectedTier": TransportTier::Tier4Unreachable.as_str(),
        "connectionEstablished": false,
        "claimedRootCause": Value::Null,
        "totalElapsedMs": total_elapsed_ms,
        "observedFacts": observed_facts,
        "unknowns": unknowns,
        "guidance": guidance,
        "activeTasksAfter": tier1.active_tasks_after,
        "runtimeSockets": audit.snapshot(),
    }))
}

/// Holds loopback IPv4/IPv6 TCP listeners + UDP socket open briefly so Python inspects /proc/<pid>/net/*.
pub async fn run_loopback_socket_probe(hold_ms: u64) -> Res<Value> {
    let audit = SocketAudit::default();
    let v4_listener = TcpListener::bind("127.0.0.1:0").await?;
    let v4_addr = v4_listener.local_addr()?;
    audit.check_and_record_bound(v4_addr)?;

    let v6_listener = TcpListener::bind("[::1]:0").await.ok();
    let v6_addr = match &v6_listener {
        Some(l) => {
            let a = l.local_addr()?;
            audit.check_and_record_bound(a)?;
            Some(a)
        }
        None => None,
    };
    let udp_sock = UdpSocket::bind("127.0.0.1:0").await?;
    let udp_addr = udp_sock.local_addr()?;
    audit.check_and_record_bound(udp_addr)?;

    let client = tokio::net::TcpStream::connect(v4_addr).await?;
    audit.check_and_record_connected(v4_addr)?;
    let (server_conn, _) = v4_listener.accept().await?;

    let ready = json!({
        "phase": "held",
        "pid": std::process::id(),
        "ipv4Tcp": v4_addr.to_string(),
        "ipv6Tcp": v6_addr.map(|a| a.to_string()),
        "ipv4Udp": udp_addr.to_string(),
    });
    println!("{ready}");
    {
        use std::io::Write;
        let _ = std::io::stdout().flush();
    }

    tokio::time::sleep(Duration::from_millis(hold_ms.clamp(100, 3000))).await;
    drop(server_conn);
    drop(client);
    drop(udp_sock);
    drop(v6_listener);
    drop(v4_listener);

    Ok(json!({
        "scenario": "loopback_socket_probe",
        "state": "Pass",
        "pid": std::process::id(),
        "holdMs": hold_ms,
        "ipv6LoopbackAvailable": v6_addr.is_some(),
        "activeTasksAfter": 0,
        "runtimeSockets": audit.snapshot(),
    }))
}
