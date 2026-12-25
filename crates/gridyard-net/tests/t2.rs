// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "公共命令边界回归测试"
)]
mod support;

use gridyard_net::{NetCommand, api::PeerTarget};
use gridyard_proto::control::LinkTier;
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::SessionId;
use std::{net::SocketAddr, time::Duration};
use support::Node;
use tokio::sync::oneshot;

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

#[tokio::test]
async fn relay_rendezvous_uses_endpoint_tls_and_forbids_chat_then_cleans_sockets() {
    let disabled = Node::start(1).await;
    // B9 (DEC-026): explicit StartRelayHost authorizes the session-level atomic flag and emits RelayHostChanged.
    let (reply, rx) = oneshot::channel();
    disabled
        .handle
        .command_tx()
        .send(NetCommand::StartRelayHost { reply })
        .await
        .unwrap();
    let disabled_info = rx.await.unwrap().unwrap();
    assert!(disabled_info.addr.ip().is_loopback());
    let (stop_tx, stop_rx) = oneshot::channel();
    disabled
        .handle
        .command_tx()
        .send(NetCommand::StopRelayHost { reply: stop_tx })
        .await
        .unwrap();
    stop_rx.await.unwrap().unwrap();
    disabled.shutdown().await;

    let host = Node::configured(1, |config| config.relay_host_enabled = true).await;
    let a = Node::start(1).await;
    let mut b = Node::start(1).await;
    let sender = direct(&host, &a).await;
    let receiver = direct(&host, &b).await;
    let (reply, rx) = oneshot::channel();
    host.handle
        .command_tx()
        .send(NetCommand::StartRelayHost { reply })
        .await
        .unwrap();
    let info = rx.await.unwrap().unwrap();
    assert!(info.addr.ip().is_loopback());
    assert_ne!(info.addr.port(), 0);
    let (reply, rx) = oneshot::channel();
    host.handle
        .command_tx()
        .send(NetCommand::IssueRelayInvites {
            pairing_id: SessionId::from_bytes([0x73; 16]),
            sender,
            receiver,
            reply,
        })
        .await
        .unwrap();
    let (sender, receiver) = rx.await.unwrap().unwrap();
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
    assert_eq!(a_info.peer_id, b.owner.peer_id());
    assert_eq!(b_info.peer_id, a.owner.peer_id());
    assert_eq!(a_info.path_tier, LinkTier::Tier2PeerRelay);
    assert_eq!(b_info.path_tier, LinkTier::Tier2PeerRelay);
    assert_eq!(a_info.sas_exporter, b_info.sas_exporter);
    let (reply, rx) = oneshot::channel();
    a.handle
        .command_tx()
        .send(NetCommand::SendChat {
            target: PeerTarget {
                peer_id: b.owner.peer_id(),
                addrs: vec![],
                relay: None,
            },
            body: "must remain a draft".into(),
            reply,
        })
        .await
        .unwrap();
    assert_eq!(
        rx.await.unwrap().unwrap_err().code,
        ErrorCode::ChatRelayForbidden
    );
    assert!(a.tap.frames_for(&b.owner.peer_id()).iter().all(|f| !matches!(f.kind, gridyard_net::tap::RecordedKind::Control { msg_type, .. } if msg_type == gridyard_proto::msg_type::MsgType::ChatMsg.to_u16())));
    let prefix = format!("peer:{}", &a.owner.peer_id().to_hex_string()[..8]);
    for (skip_header, ack_instead) in [(false, false), (true, false), (true, true)] {
        let before = gridyard_net::audit::link_counters_for(&prefix).rejected_relay_chat;
        gridyard_net::audit::inject(gridyard_net::audit::Fault::OpenChatDespiteRelay);
        if skip_header {
            gridyard_net::audit::inject(gridyard_net::audit::Fault::SkipChatStreamGuardOnce);
        }
        if ack_instead {
            gridyard_net::audit::inject(gridyard_net::audit::Fault::ChatAckInsteadOfMsg);
        }
        let (reply, _pending) = oneshot::channel();
        a.handle
            .command_tx()
            .send(NetCommand::SendChat {
                target: PeerTarget {
                    peer_id: b.owner.peer_id(),
                    addrs: vec![],
                    relay: None,
                },
                body: "injected relay chat must be discarded".into(),
                reply,
            })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while gridyard_net::audit::link_counters_for(&prefix).rejected_relay_chat <= before {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert!(gridyard_net::audit::pending_faults().is_empty());
        assert_eq!(
            gridyard_net::audit::link_counters_for(&prefix).delivered_chat_bytes,
            0
        );
        assert_eq!(
            gridyard_net::audit::link_counters_for(&prefix).delivered_chat_count,
            0
        );
    }
    let (reply, rx) = oneshot::channel();
    a.handle
        .command_tx()
        .send(NetCommand::SendPairReq {
            target: PeerTarget {
                peer_id: b.owner.peer_id(),
                addrs: vec![],
                relay: None,
            },
            request: gridyard_proto::control::PairReq {
                method: gridyard_proto::control::PairMethod::Sas6,
                peer_id: a.owner.peer_id(),
                spake2_msg: None,
                key_confirm_mac: None,
            },
            reply,
        })
        .await
        .unwrap();
    rx.await.unwrap().unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match b.observed.recv().await {
                Some(support::Observed::Pair) => break,
                Some(support::Observed::Chat(_)) => panic!("relay delivered chat"),
                Some(_) => {}
                None => panic!("event receiver closed"),
            }
        }
    })
    .await
    .unwrap();
    // 双端主动 Probe 消耗新的独立双角色票据，导出真实 T2/T4 事实而非复用既有 link 状态。
    let (reply, rx) = oneshot::channel();
    host.handle
        .command_tx()
        .send(NetCommand::IssueRelayInvites {
            pairing_id: SessionId::from_bytes([0x74; 16]),
            sender: direct(&host, &a).await,
            receiver: direct(&host, &b).await,
            reply,
        })
        .await
        .unwrap();
    let (sender, receiver) = rx.await.unwrap().unwrap();
    let (a_reply, a_rx) = oneshot::channel();
    let (b_reply, b_rx) = oneshot::channel();
    a.handle
        .command_tx()
        .send(NetCommand::Probe {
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
        .send(NetCommand::Probe {
            target: PeerTarget {
                peer_id: a.owner.peer_id(),
                addrs: vec![],
                relay: Some(receiver),
            },
            reply: b_reply,
        })
        .await
        .unwrap();
    let (a_report, b_report) = tokio::time::timeout(Duration::from_secs(5), async {
        (a_rx.await.unwrap().unwrap(), b_rx.await.unwrap().unwrap())
    })
    .await
    .unwrap();
    for report in [a_report, b_report] {
        report.validate().unwrap();
        assert!(report.connection_established);
        assert_eq!(
            report.selected_tier,
            gridyard_proto::control::PathTier::Tier2PeerRelay
        );
        assert!(
            report
                .observed_facts
                .iter()
                .any(|f| f.tier == "Tier0Direct" && f.outcome == "not_established")
        );
        assert!(
            report
                .observed_facts
                .iter()
                .any(|f| f.tier == "Tier2PeerRelay" && f.outcome == "established")
        );
        assert_eq!(
            report.retention_status,
            gridyard_proto::r3::RetentionStatus::Unknown
        );
    }
    assert!(gridyard_net::audit::relay_counters().relayed_bytes > 0);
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
}
