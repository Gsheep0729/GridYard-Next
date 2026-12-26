// SPDX-License-Identifier: MIT OR Apache-2.0
//! R3 导出：仅记录本次授权范围内实测的 UDP/TLS 结果，不推断 AP/路由根因或物理留域。
use crate::{
    api::PeerTarget,
    error::NetError,
    node::NodeCtx,
    tls::TransportStream,
    util::{is_lan_or_loopback, now_ms, peer_prefix},
};
use gridyard_proto::{
    control::{ControlMessage, DiscoPong, PathTier},
    r3::{ObservedFact, R3DiagnosticReport, RateBudget, RetentionStatus},
};
use ring::rand::{SecureRandom, SystemRandom};
use std::{sync::Arc, time::Duration};
use tokio::{net::UdpSocket, time::Instant};

fn fact(
    target: &PeerTarget,
    tier: &str,
    protocol: &str,
    outcome: &str,
    start: Instant,
    detail: &str,
) -> ObservedFact {
    ObservedFact {
        tier: tier.to_owned(),
        target: peer_prefix(&target.peer_id),
        protocol: protocol.to_owned(),
        outcome: outcome.to_owned(),
        elapsed_ms: u64::try_from(start.elapsed().as_millis())
            .unwrap_or(u64::MAX)
            .into(),
        detail: detail.to_owned(),
    }
}

pub(crate) async fn probe(
    ctx: Arc<NodeCtx>,
    target: PeerTarget,
) -> Result<R3DiagnosticReport, NetError> {
    let _permit = ctx
        .probe_gate
        .try_acquire()
        .map_err(|_| NetError::io("probe_already_running"))?;
    tokio::select! {
        biased;
        _ = ctx.cancel.cancelled() => Err(NetError::io("probe_cancelled")),
        result = collect(ctx.clone(), target) => result,
    }
}

async fn collect(ctx: Arc<NodeCtx>, target: PeerTarget) -> Result<R3DiagnosticReport, NetError> {
    let mut facts = Vec::new();
    // 只向调用方明确给出的一个留域 IP:port 发两次单播，绝不扫描/广播或以发现结果自动建连。
    if let Some(addr) = target.addrs.iter().copied().find(|a| {
        is_lan_or_loopback(a.ip()) && a.port() != 0 && ctx.config.params.probe_max_pkt_per_sec != 0
    }) {
        let bind: std::net::SocketAddr = if addr.is_ipv6() {
            "[::]:0"
        } else {
            "0.0.0.0:0"
        }
        .parse()
        .map_err(|_| NetError::io("probe_bind_address"))?;
        let socket = UdpSocket::bind(bind)
            .await
            .map_err(|_| NetError::io("probe_udp_bind_failed"))?;
        for _ in 0..2 {
            let started = Instant::now();
            let mut id = [0u8; 12];
            SystemRandom::new()
                .fill(&mut id)
                .map_err(|_| NetError::io("probe_rng_failed"))?;
            let sent = crate::disco::send_ping(&socket, addr, id).await;
            let outcome = if sent.is_ok() {
                let wait = ctx
                    .config
                    .params
                    .probe_per_attempt_timeout
                    .min(Duration::from_millis(250));
                let mut buffer = [0u8; crate::framing::MAX_DATAGRAM_LEN + 1];
                let observed = tokio::time::timeout(wait, async {
                    loop {
                        let (n, source) = socket.recv_from(&mut buffer).await?;
                        if source != addr {
                            continue;
                        }
                        let Ok(frame) = crate::framing::decode_datagram(&buffer[..n]) else {
                            continue;
                        };
                        if frame.header.msg_type != gridyard_proto::msg_type::MsgType::DiscoPong {
                            continue;
                        }
                        if let Ok(pong) = DiscoPong::from_payload(&frame.payload, &[0; 32])
                            && pong.tx_id.as_bytes() == &id
                        {
                            return Ok::<(), std::io::Error>(());
                        }
                    }
                })
                .await;
                if matches!(observed, Ok(Ok(()))) {
                    "response"
                } else {
                    "no_response"
                }
            } else {
                "send_failed"
            };
            facts.push(fact(
                &target,
                "discovery",
                "udp",
                outcome,
                started,
                "未认证单播探测，仅观察回执",
            ));
            // 尊重调用方更低的预算；零预算不发包，并保持全节点串行探测。
            let interval = Duration::from_nanos(
                1_000_000_000u64
                    .div_ceil(u64::from(ctx.config.params.probe_max_pkt_per_sec.min(32))),
            );
            tokio::time::sleep_until(started + interval).await;
        }
    }
    let started = Instant::now();
    let direct = crate::node::connect_happy_eyeballs(Arc::clone(&ctx), target.clone()).await;
    let mut selected_tier = PathTier::Tier4Unreachable;
    let mut connection_established = false;
    match direct {
        Ok(stream) => {
            facts.push(fact(
                &target,
                "Tier0Direct",
                "tcp+tls",
                "established",
                started,
                "本次端到端 RPK/TLS 握手完成；未发送业务数据",
            ));
            selected_tier = PathTier::Tier0Direct;
            connection_established = true;
            drop(stream);
        }
        Err(error) => {
            facts.push(fact(
                &target,
                "Tier0Direct",
                "tcp+tls",
                "not_established",
                started,
                safe_code(&error.code),
            ));
            if let Some(invite) = target.relay.clone() {
                let started = Instant::now();
                match crate::relay::join(
                    Arc::clone(&ctx),
                    invite,
                    gridyard_proto::control::LinkTier::Tier2PeerRelay,
                )
                .await
                {
                    Ok((stream, _))
                        if gridyard_proto::control::hello::peer_id_from_pubkey(
                            &stream.peer_pubkey(),
                        ) == target.peer_id =>
                    {
                        facts.push(fact(
                            &target,
                            "Tier2PeerRelay",
                            "tcp+tls",
                            "established",
                            started,
                            "本次经授权中继的端到端 RPK/TLS 握手完成；未发送业务数据",
                        ));
                        selected_tier = PathTier::Tier2PeerRelay;
                        connection_established = true;
                    }
                    Ok(_) => facts.push(fact(
                        &target,
                        "Tier2PeerRelay",
                        "tcp+tls",
                        "identity_mismatch",
                        started,
                        "TrustMismatch",
                    )),
                    Err(error) => facts.push(fact(
                        &target,
                        "Tier2PeerRelay",
                        "tcp+tls",
                        "not_established",
                        started,
                        safe_code(&error.code),
                    )),
                }
            }
        }
    }
    let report = R3DiagnosticReport {
        schema_version: 1,
        sampled_at_utc: utc_timestamp(now_ms())?,
        selected_tier,
        connection_established,
        rate_budget: Some(RateBudget {
            max_pkt_per_sec: 32,
            per_attempt_timeout_ms: u32::try_from(
                ctx.config.params.probe_per_attempt_timeout.as_millis(),
            )
            .unwrap_or(3000)
            .min(3000),
        }),
        retention_status: RetentionStatus::Unknown,
        claimed_root_cause: serde_json::Value::Null,
        guesses_allowed: false,
        redacted: true,
        observed_facts: facts,
        unknown_items: vec![
            "未测量物理路径，无法证明物理留域".to_owned(),
            "未确定网络未应答/超时的根因；不能据此归因 AP 隔离".to_owned(),
            "未测试授权目标之外的路径、T1 或 T3".to_owned(),
        ],
        guidance: vec![
            "仅检查所选对端及获准的临时 Peer Relay；需要进一步诊断时显式扩大授权范围".to_owned(),
        ],
    };
    report.validate().map_err(|e| NetError::from_proto(&e))?;
    Ok(report)
}

// 未知远端错误码的自由文本不能进入脱敏诊断。
fn safe_code(code: &gridyard_proto::error_code::ErrorCode) -> &str {
    if matches!(code, gridyard_proto::error_code::ErrorCode::Unknown(_)) {
        "UnknownRemoteError"
    } else {
        code.code()
    }
}

// 零新增依赖的 UTC 公历格式化；输入来自本次 SystemTime。
fn utc_timestamp(ms: u64) -> Result<String, NetError> {
    if ms > 253_402_300_799_999 {
        return Err(NetError::io("r3_clock_out_of_range"));
    }
    let seconds = ms / 1000;
    let mut days = seconds / 86_400;
    let mut year = 1970u64;
    loop {
        let leap =
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let count = if leap { 366 } else { 365 };
        if days < count {
            break;
        }
        days -= count;
        year += 1;
    }
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let lengths = [
        31u64,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut month = 1;
    for length in lengths {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    Ok(format!(
        "{year:04}-{month:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        days + 1,
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60,
        ms % 1000
    ))
}
