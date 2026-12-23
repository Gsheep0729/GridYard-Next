// SPDX-License-Identifier: MIT OR Apache-2.0
//! UDP 双脉冲发现：无流头 `10 B` 数据报、未认证候选线索与有界响应。
//!
//! 发现报文不经过 TLS，也不改变信任库、连接表或传输状态。收到的 `Hello` 只生成
//! [`NetEvent::PeerDiscovered`] 候选；主动连接仍必须由组合根显式发出 `NetCommand::Connect`。

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use gridyard_proto::control::ControlMessage;
use gridyard_proto::control::hello::peer_id_from_pubkey;
use gridyard_proto::control::{DiscoPing, DiscoPong, Hello};
use gridyard_proto::msg_type::MsgType;
use tokio::net::UdpSocket;
use tokio::time::Instant;

use crate::api::{DiscoveredPeer, NetEvent};
use crate::error::NetError;
use crate::node::NodeCtx;
use crate::util::is_lan_or_loopback;

const MAX_DISCOVERY_RESPONSES_PER_SECOND: usize = 32;
const DISCOVERY_RECV_TIMEOUT: Duration = Duration::from_secs(3);

/// 在节点任务跟踪器中启动已绑定的 UDP 发现监听器。
pub(crate) fn spawn_discovery(ctx: Arc<NodeCtx>, socket: UdpSocket) {
    let tracker = Arc::clone(&ctx.tracker);
    tracker.spawn(async move {
        if let Err(error) = run_discovery(ctx, socket).await {
            tracing::debug!(target: "gridyard_net::discovery", reason = error.detail.as_str(), "discovery listener stopped");
        }
    });
}

async fn run_discovery(ctx: Arc<NodeCtx>, socket: UdpSocket) -> Result<(), NetError> {
    let mut buffer = [0u8; crate::framing::MAX_DATAGRAM_LEN];
    let mut response_times = VecDeque::new();
    loop {
        let received = tokio::select! {
            biased;
            _ = ctx.cancel.cancelled() => return Ok(()),
            result = tokio::time::timeout(DISCOVERY_RECV_TIMEOUT, socket.recv_from(&mut buffer)) => {
                match result {
                    Ok(Ok((length, source))) => Some((length, source)),
                    Ok(Err(_)) => return Err(NetError::io("discovery_recv_failed")),
                    Err(_) => None,
                }
            }
        };
        let Some((length, source)) = received else {
            continue;
        };
        if !is_lan_or_loopback(source.ip()) {
            continue;
        }
        let now = Instant::now();
        while response_times
            .front()
            .is_some_and(|at| now.duration_since(*at) >= Duration::from_secs(1))
        {
            response_times.pop_front();
        }
        if response_times.len() >= MAX_DISCOVERY_RESPONSES_PER_SECOND {
            continue;
        }
        let datagram = &buffer[..length];
        let Ok(frame) = crate::framing::decode_datagram(datagram) else {
            continue;
        };
        match frame.header.msg_type {
            MsgType::DiscoPing => {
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
                if crate::audit::check_egress(crate::audit::EgressKind::UdpSend, source).is_err() {
                    continue;
                }
                if socket.send_to(&packet, source).await.is_ok() {
                    response_times.push_back(now);
                }
            }
            MsgType::Hello => {
                let Ok(declared) = serde_json::from_slice::<Hello>(&frame.payload) else {
                    continue;
                };
                // UDP is unauthenticated: the declared key is only used to make the frozen
                // Hello schema validator run. It is never accepted as a trust pin.
                let Ok(hello) = Hello::from_payload(&frame.payload, declared.pubkey.as_bytes())
                else {
                    continue;
                };
                let expected_peer = peer_id_from_pubkey(hello.pubkey.as_bytes());
                if hello.peer_id != expected_peer || hello.tcp_port == 0 {
                    continue;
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
                ctx.emit(NetEvent::PeerDiscovered {
                    info: DiscoveredPeer {
                        peer_id: hello.peer_id,
                        pubkey: hello.pubkey,
                        device_name: hello.device_name,
                        tcp_port: hello.tcp_port,
                        candidate_addrs,
                        observed_at_ms: crate::util::now_ms(),
                    },
                })
                .await;
            }
            MsgType::DiscoPong => {
                // A Pong has no authenticated identity and therefore cannot be promoted to a
                // candidate by itself. The initiating probe owner correlates it locally.
            }
            _ => {}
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
