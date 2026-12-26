// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "DEC-016 策略开关回归测试以 panic 断言失败"
)]
//! 规格 `01` §12「策略开关」：α/β 构建恒发 `Forbid`；对端在 `SessionOpen` / `SessionAccept` 中宣告
//! `Allow` 时按 `Forbid` 处理并记**脱敏**日志。本测试用审计故障 `AdvertiseChatRelayAllow` 让真实对端
//! 在线上发出 `Allow`，验证三件事：
//!
//! 1. 默认握手（双方恒发 `Forbid`）不产生任何策略日志；
//! 2. 对端宣告 `Allow` 时，`SessionOpen`（接收端路径）与 `SessionAccept`（发起端路径）各记恰好一条
//!    `DEBUG` 日志：对端只以 `peer:<前 8 位 hex>` 出现、字段集固定，绝无完整 `peer_id` / 公钥 / 设备名；
//! 3. 生效策略仍为 `Forbid`：双方都宣告了 `Allow`，中继路径上的聊天依旧 `ChatRelayForbidden`、零投递。
//!
//! 事件捕获依赖线程局部的作用域订阅者（`tracing::subscriber::with_default`）：只有与订阅者同一线程派发
//! 的事件可见，所以这里自建单线程 Tokio runtime，把全部节点任务都跑在测试线程上。

mod support;

use gridyard_net::audit::Fault;
use gridyard_net::tap::RecordedKind;
use gridyard_net::{NetCommand, api::PeerTarget};
use gridyard_proto::control::LinkTier;
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::SessionId;
use gridyard_proto::msg_type::MsgType;
use std::net::SocketAddr;
use std::time::Duration;
use support::{CapturedEvent, EventCapture, Node};
use tokio::sync::oneshot;

/// `session.rs` 策略日志的事件目标。
const POLICY_TARGET: &str = "gridyard_net::session";

fn prefix(node: &Node) -> String {
    format!("peer:{}", &node.owner.peer_id().to_hex_string()[..8])
}

/// 目标为 [`POLICY_TARGET`] 的事件。
fn policy_events(capture: &EventCapture) -> Vec<CapturedEvent> {
    capture
        .events()
        .into_iter()
        .filter(|event| event.target == POLICY_TARGET)
        .collect()
}

/// 文本里最长的一段连续 hex 字符（完整 `peer_id` / 公钥 / 会话标识都会以 ≥ `16` 的长度暴露）。
fn longest_hex_run(text: &str) -> usize {
    let mut longest = 0;
    let mut current = 0;
    for byte in text.bytes() {
        if byte.is_ascii_hexdigit() {
            current += 1;
            longest = longest.max(current);
        } else {
            current = 0;
        }
    }
    longest
}

async fn direct(a: &Node, b: &Node) -> PeerTarget {
    let target = PeerTarget {
        peer_id: b.owner.peer_id(),
        addrs: vec![SocketAddr::from((
            [127, 0, 0, 1],
            b.owner.local_addr().port(),
        ))],
        relay: None,
    };
    let (reply, rx) = oneshot::channel();
    a.handle
        .command_tx()
        .send(NetCommand::Connect {
            target: target.clone(),
            reply,
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), rx)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    target
}

#[test]
fn peer_advertising_allow_is_logged_redacted_and_still_treated_as_forbid() {
    let capture = EventCapture::default();
    tracing::subscriber::with_default(capture.clone(), || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let host = Node::configured(1, |config| config.relay_host_enabled = true).await;
            let a = Node::start(1).await;
            let b = Node::start(1).await;

            // 阶段 1：默认握手（α/β 恒发 `Forbid`）——不得产生任何策略日志。
            let sender = direct(&host, &a).await;
            let receiver = direct(&host, &b).await;
            assert!(
                policy_events(&capture).is_empty(),
                "default Forbid advertisement must not be logged: {:?}",
                policy_events(&capture)
            );

            // 阶段 2：注入两张「宣告 Allow」故障，恰好被中继链路的 SessionOpen / SessionAccept 消耗。
            let (reply, rx) = oneshot::channel();
            host.handle
                .command_tx()
                .send(NetCommand::StartRelayHost { reply })
                .await
                .unwrap();
            rx.await.unwrap().unwrap();
            let (reply, rx) = oneshot::channel();
            host.handle
                .command_tx()
                .send(NetCommand::IssueRelayInvites {
                    pairing_id: SessionId::from_bytes([0x16; 16]),
                    sender,
                    receiver,
                    reply,
                })
                .await
                .unwrap();
            let (sender, receiver) = rx.await.unwrap().unwrap();
            gridyard_net::audit::inject(Fault::AdvertiseChatRelayAllow);
            gridyard_net::audit::inject(Fault::AdvertiseChatRelayAllow);
            let (a_reply, a_rx) = oneshot::channel();
            let (b_reply, b_rx) = oneshot::channel();
            a.handle
                .command_tx()
                .send(NetCommand::Connect {
                    target: PeerTarget {
                        peer_id: b.owner.peer_id(),
                        addrs: vec![],
                        relay: Some(sender),
                    },
                    reply: a_reply,
                })
                .await
                .unwrap();
            b.handle
                .command_tx()
                .send(NetCommand::JoinViaRelay {
                    invite: receiver,
                    reply: b_reply,
                })
                .await
                .unwrap();
            let (a_info, b_info) = tokio::time::timeout(Duration::from_secs(5), async {
                (a_rx.await.unwrap().unwrap(), b_rx.await.unwrap().unwrap())
            })
            .await
            .unwrap();
            assert_eq!(a_info.path_tier, LinkTier::Tier2PeerRelay);
            assert_eq!(b_info.path_tier, LinkTier::Tier2PeerRelay);
            assert!(
                gridyard_net::audit::pending_faults().is_empty(),
                "both Allow advertisements must be consumed by the relay handshake"
            );

            let events = policy_events(&capture);
            assert_eq!(
                events.len(),
                2,
                "exactly one redacted note per endpoint: {events:?}"
            );
            let (a_prefix, b_prefix) = (prefix(&a), prefix(&b));
            let mut noted_peers = Vec::new();
            for event in &events {
                assert_eq!(event.level, tracing::Level::DEBUG);
                assert_eq!(event.target, POLICY_TARGET);
                assert_eq!(
                    event.message,
                    "peer advertised chat_relay_policy=Allow; applied as Forbid (DEC-016)"
                );
                // 字段集固定：除下列四个字段外不得有任何其它字段（没有 peer_id / pubkey / 设备名 / 地址）。
                let names: Vec<&str> = event.fields.iter().map(|(name, _)| name.as_str()).collect();
                assert_eq!(
                    names,
                    [
                        "peer",
                        "local_role",
                        "peer_chat_relay_policy",
                        "effective_chat_relay_policy"
                    ]
                );
                assert_eq!(event.field("peer_chat_relay_policy"), Some("Allow"));
                assert_eq!(event.field("effective_chat_relay_policy"), Some("Forbid"));
                assert!(
                    matches!(
                        event.field("local_role"),
                        Some("Initiator") | Some("Responder")
                    ),
                    "unexpected local_role: {:?}",
                    event.field("local_role")
                );
                // 脱敏：对端只以 8 位前缀出现，整行不得出现更长的 hex 串，也不得出现设备名。
                let rendered = event.render();
                assert!(
                    longest_hex_run(&rendered) <= 8,
                    "log line leaks a long hex identifier: {rendered}"
                );
                assert!(
                    !rendered.contains("T0-loopback"),
                    "log line leaks the device name: {rendered}"
                );
                noted_peers.push(event.field("peer").unwrap().to_owned());
            }
            // 每一端只记「对端」的前缀，各恰好一次；两条路径（SessionOpen / SessionAccept）都被覆盖。
            noted_peers.sort();
            let mut expected = vec![a_prefix.clone(), b_prefix.clone()];
            expected.sort();
            assert_eq!(noted_peers, expected);
            let roles: Vec<&str> = events
                .iter()
                .filter_map(|event| event.field("local_role"))
                .collect();
            assert!(roles.contains(&"Initiator") && roles.contains(&"Responder"));

            // 阶段 3：双方都宣告了 `Allow`，生效策略仍是 `Forbid`——中继路径聊天本地即拒、零字节出站。
            let (reply, rx) = oneshot::channel();
            a.handle
                .command_tx()
                .send(NetCommand::SendChat {
                    target: PeerTarget {
                        peer_id: b.owner.peer_id(),
                        addrs: vec![],
                        relay: None,
                    },
                    body: "must remain a draft".to_owned(),
                    reply,
                })
                .await
                .unwrap();
            assert_eq!(
                rx.await.unwrap().unwrap_err().code,
                ErrorCode::ChatRelayForbidden
            );
            assert!(a.tap.frames_for(&b.owner.peer_id()).iter().all(|frame| {
                !matches!(
                    &frame.kind,
                    RecordedKind::Control { msg_type, .. }
                        if *msg_type == MsgType::ChatMsg.to_u16()
                )
            }));
            for node in [&a, &b] {
                let snapshot = gridyard_net::audit::link_counters_for(&prefix(node));
                assert_eq!(snapshot.delivered_chat_bytes, 0);
                assert_eq!(snapshot.delivered_chat_count, 0);
            }
            assert_eq!(policy_events(&capture).len(), 2, "no extra policy notes");

            let (stop_tx, stop_rx) = oneshot::channel();
            host.handle
                .command_tx()
                .send(NetCommand::StopRelayHost { reply: stop_tx })
                .await
                .unwrap();
            stop_rx.await.unwrap().unwrap();
            tokio::time::timeout(Duration::from_secs(2), async {
                while gridyard_net::audit::relay_counters().live_sockets != 0 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
            a.shutdown().await;
            b.shutdown().await;
            host.shutdown().await;
        });
    });
}
