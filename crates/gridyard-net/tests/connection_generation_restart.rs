// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "连接代次重启回归测试用 panic 断言协商结果"
)]
//! 规格 `01` §3：发起方进程重启后按最高代次回执 +1 重试一次。

mod support;

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use gridyard_net::api::{NetCommand, NetEvent, PeerTarget};
use gridyard_net::{NetError, NetHandle, NetNode, TrustGate};
use support::Dir;
use tokio::sync::{mpsc, oneshot};

fn authorize(events: mpsc::Receiver<NetEvent>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut events = events;
        while let Some(event) = events.recv().await {
            if let NetEvent::AuthorizePeer { reply, .. } = event {
                let _ = reply.send(TrustGate::TrustedMatch);
            }
        }
    })
}

async fn connect(
    handle: &NetHandle,
    target: PeerTarget,
) -> Result<gridyard_net::api::ConnectionInfo, NetError> {
    let (reply, response) = oneshot::channel();
    handle
        .command_tx()
        .send(NetCommand::Connect { target, reply })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(8), response)
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restarted_initiator_learns_highest_and_retries_with_next_generation() {
    gridyard_net::audit::reset_all();
    let server_dir = Dir::new();
    let client_dir = Dir::new();
    let (mut server, _server_handle, server_events) =
        NetNode::start(server_dir.config()).await.unwrap();
    let server_auth = authorize(server_events);
    let target = PeerTarget {
        peer_id: server.peer_id(),
        addrs: vec![SocketAddr::from((
            Ipv4Addr::LOCALHOST,
            server.local_addr().port(),
        ))],
        relay: None,
    };

    let (mut first_client, first_handle, first_events) =
        NetNode::start(client_dir.config()).await.unwrap();
    let first_auth = authorize(first_events);
    let first = connect(&first_handle, target.clone()).await.unwrap();
    assert_eq!(first.conn_gen, 1);
    let client_peer = first_client.peer_id();
    first_client.shutdown().await.unwrap();
    first_auth.abort();

    let (mut restarted_client, restarted_handle, restarted_events) =
        NetNode::start(client_dir.config()).await.unwrap();
    assert_eq!(restarted_client.peer_id(), client_peer);
    let restarted_auth = authorize(restarted_events);
    let recovered = connect(&restarted_handle, target).await;
    assert_eq!(
        gridyard_net::audit::link_counters_for(&format!(
            "peer:{}",
            &client_peer.to_hex_string()[..8]
        ))
        .rejected_non_monotonic_opens,
        1,
        "server must have rejected the restarted client's old proposal"
    );
    let recovered = recovered.unwrap();
    assert_eq!(recovered.conn_gen, 2);

    restarted_client.shutdown().await.unwrap();
    server.shutdown().await.unwrap();
    restarted_auth.abort();
    server_auth.abort();
}
