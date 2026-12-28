// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "停机边界测试用 panic 断言两秒预算与零后台任务"
)]
//! Oracle #10：计划构建与信任回执等待均须响应停机，总汇合预算 `≤ 2000 ms`。

mod support;

use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use gridyard_net::NetNode;
use gridyard_net::api::{NetCommand, NetEvent, PeerTarget, TransferSource};
use support::{Dir, Node};
use tokio::sync::oneshot;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pending_trust_reply_does_not_delay_shutdown() {
    let dir = Dir::new();
    let (mut waiting, handle, mut events) = NetNode::start(dir.config()).await.unwrap();
    let peer = Node::start(1).await;
    let target = PeerTarget {
        peer_id: peer.owner.peer_id(),
        addrs: vec![SocketAddr::from((
            Ipv4Addr::LOCALHOST,
            peer.owner.local_addr().port(),
        ))],
        relay: None,
    };
    let (reply, _response) = oneshot::channel();
    handle
        .command_tx()
        .send(NetCommand::Connect { target, reply })
        .await
        .unwrap();
    let held_reply = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Some(NetEvent::AuthorizePeer { reply, .. }) = events.recv().await {
                return reply;
            }
        }
    })
    .await
    .unwrap();
    let started = Instant::now();
    tokio::time::timeout(Duration::from_secs(2), waiting.shutdown())
        .await
        .unwrap()
        .unwrap();
    assert!(started.elapsed() <= Duration::from_millis(2000));
    assert_eq!(waiting.live_task_count(), 0);
    drop(held_reply);
    peer.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_command_interrupts_in_progress_manifest_hashing() {
    let source_dir = Dir::new();
    let source_path = source_dir.0.join("slow-plan.bin");
    let file = std::fs::File::create(&source_path).unwrap();
    // Sparse: the test writes no terabyte of data. Hashing cannot finish before cancellation.
    // Windows 不会自动得到稀疏文件：`set_len` 同步零填充，1 TiB 直接 `ERROR_DISK_FULL`
    //（exFAT 更无稀疏支持）。改用真实分配的 1 GiB，哈希耗时仍远超下方的 30 ms 窗口。
    let bytes: u64 = if cfg!(windows) { 1 << 30 } else { 1 << 40 };
    file.set_len(bytes).unwrap();
    let mut sender = Node::start(1).await;
    let receiver = Node::start(1).await;
    let target = sender.connect(&receiver).await;
    let (reply, mut started_response) = oneshot::channel();
    sender
        .handle
        .command_tx()
        .send(NetCommand::SendTransfer {
            target,
            sources: vec![TransferSource::File { path: source_path }],
            reply,
        })
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(matches!(
        started_response.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    let started = Instant::now();
    let (reply, shutdown_response) = oneshot::channel();
    sender
        .handle
        .command_tx()
        .send(NetCommand::Shutdown { reply })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), shutdown_response)
        .await
        .unwrap()
        .unwrap();
    sender.owner.shutdown().await.unwrap();
    assert!(started.elapsed() <= Duration::from_millis(2000));
    assert_eq!(sender.owner.live_task_count(), 0);
    receiver.shutdown().await;
}
