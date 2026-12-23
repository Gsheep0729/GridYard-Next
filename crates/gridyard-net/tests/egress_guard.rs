// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "R3 公网字面量零出口护栏的公共边界断言"
)]
mod support;

use std::time::Duration;

use gridyard_net::{
    NetCommand,
    api::{PeerId, PeerTarget},
    audit::{self, EgressGuard},
};
use gridyard_proto::control::PathTier;
use support::Node;
use tokio::sync::oneshot;

#[tokio::test]
async fn public_probe_target_is_rejected_without_any_non_loopback_egress_fact() {
    audit::reset_all();
    audit::set_egress_guard(EgressGuard::RejectNonLoopback);
    let node = Node::start(1).await;
    let target = PeerTarget {
        peer_id: PeerId::from_bytes([0x84; 32]),
        addrs: vec!["8.8.8.8:53".parse().unwrap()],
        relay: None,
    };
    let (reply, response) = oneshot::channel();
    node.handle
        .command_tx()
        .send(NetCommand::Probe { target, reply })
        .await
        .unwrap();
    let report = tokio::time::timeout(Duration::from_secs(3), response)
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    assert_eq!(report.selected_tier, PathTier::Tier4Unreachable);
    assert_eq!(
        report
            .observed_facts
            .iter()
            .filter(|fact| fact.protocol == "udp")
            .count(),
        0
    );
    assert_eq!(audit::non_loopback_count(), 0);
    assert!(audit::egress_ledger().iter().all(|record| record.loopback));

    node.shutdown().await;
    audit::reset_all();
}
