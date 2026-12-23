// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "公共 Probe 边界断言"
)]
mod support;
use gridyard_net::{NetCommand, api::PeerTarget};
use gridyard_proto::{
    control::PathTier,
    r3::{R3DiagnosticReport, RetentionStatus},
};
use std::time::Duration;
use tokio::sync::oneshot;

#[tokio::test]
async fn r3_reports_only_actual_tls_observations_and_keeps_root_cause_unknown() {
    let a = support::Node::configured(1, |c| c.params.probe_max_pkt_per_sec = 16).await;
    let b = support::Node::configured(1, |c| {
        c.disco_bind = Some(([127, 0, 0, 1], 0).into());
    })
    .await;
    assert_eq!(
        b.owner.disco_local_addr().unwrap().port(),
        b.owner.local_addr().port()
    );
    let target = PeerTarget {
        peer_id: b.owner.peer_id(),
        addrs: vec![([127, 0, 0, 1], b.owner.local_addr().port()).into()],
        relay: None,
    };
    let (reply, rx) = oneshot::channel();
    a.handle
        .command_tx()
        .send(NetCommand::Probe {
            target: target.clone(),
            reply,
        })
        .await
        .unwrap();
    let report = tokio::time::timeout(Duration::from_secs(4), rx)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(report.connection_established);
    assert_eq!(
        report
            .observed_facts
            .iter()
            .filter(|f| f.protocol == "udp")
            .count(),
        2
    );
    assert!(
        report
            .observed_facts
            .iter()
            .any(|f| f.protocol == "udp" && f.outcome == "response")
    );
    assert_eq!(report.selected_tier, PathTier::Tier0Direct);
    assert_eq!(report.retention_status, RetentionStatus::Unknown);
    assert!(report.claimed_root_cause.is_null());
    assert!(!report.guesses_allowed);
    assert!(report.redacted);
    report.validate().unwrap();
    assert!(
        report
            .observed_facts
            .iter()
            .any(|f| f.outcome == "established")
    );
    let encoded = report.to_json().unwrap();
    assert_eq!(R3DiagnosticReport::from_json(&encoded).unwrap(), report);
    let text = String::from_utf8(encoded).unwrap();
    assert!(!text.contains("127.0.0.1"));
    assert!(!text.contains("unknowns"));
    assert!(!text.contains(&target.peer_id.to_hex_string()));
    let (reply, rx) = oneshot::channel();
    a.handle
        .command_tx()
        .send(NetCommand::Probe {
            target: PeerTarget {
                addrs: vec![],
                ..target
            },
            reply,
        })
        .await
        .unwrap();
    let unreachable = rx.await.unwrap().unwrap();
    assert!(!unreachable.connection_established);
    assert_eq!(unreachable.selected_tier, PathTier::Tier4Unreachable);
    assert!(unreachable.unknown_items.len() >= 2);
    assert!(unreachable.claimed_root_cause.is_null());
    assert!(!unreachable.guesses_allowed);
    a.shutdown().await;
    b.shutdown().await;
}
