// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "多进程 relay 测量测试需要清晰失败与实测指标输出"
)]
//! 三进程 Tier 2 Peer Relay 大流回归：宿主、接收端为子进程，当前测试进程为发送端。

#[cfg(target_os = "linux")]
mod support;

#[cfg(target_os = "linux")]
mod linux_impl {
    use std::fs::{self, File};
    use std::io::{BufRead, Read, Write};
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::path::{Path, PathBuf};
    use std::process::Stdio;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use gridyard_net::api::{NetCommand, PeerTarget, TransferSource, TransferUpdate};
    use gridyard_net::config::ListenConfig;
    use gridyard_net::{NetConfig, NetEvent, NetNode, TrustGate};
    use gridyard_proto::control::{LinkTier, RelayInvite};
    use gridyard_proto::json_scalar::SessionId;
    use gridyard_proto::state_machine::TransferState;
    use ring::rand::SecureRandom;
    use serde_json::{Value, json};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader as AsyncBufReader};
    use tokio::process::{Child, ChildStdin, Command};
    use tokio::sync::{mpsc, oneshot};

    use super::support::Node;

    const MIB: u64 = 1024 * 1024;
    const CHILD_WAIT: Duration = Duration::from_secs(50);
    const RELAY_HWM_LIMIT: u64 = 32 * MIB;
    const RECEIVED_FILE_NAME: &str = "relay-multiprocess-payload.bin";

    #[derive(Debug)]
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "gridyard-net-relay-mp-{label}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct ChildProcess {
        child: Child,
        input: ChildStdin,
        output: tokio::io::Lines<AsyncBufReader<tokio::process::ChildStdout>>,
    }

    impl ChildProcess {
        fn spawn(role: &str, dir: &Path) -> Self {
            let executable = std::env::current_exe().unwrap();
            let mut command = Command::new(executable);
            command
                .args(["--exact", "child_process_entry", "--nocapture"])
                .env("GRIDYARD_NET_RELAY_ROLE", role)
                .env("GRIDYARD_NET_RELAY_DIR", dir)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .kill_on_drop(true);
            let mut child = command.spawn().unwrap();
            let input = child.stdin.take().unwrap();
            let output = child.stdout.take().unwrap();
            Self {
                child,
                input,
                output: AsyncBufReader::new(output).lines(),
            }
        }

        async fn send(&mut self, message: Value) {
            let mut line = serde_json::to_vec(&message).unwrap();
            line.push(b'\n');
            self.input.write_all(&line).await.unwrap();
            self.input.flush().await.unwrap();
        }

        async fn receive_kind(&mut self, expected: &str) -> Value {
            tokio::time::timeout(CHILD_WAIT, async {
                loop {
                    let line = self.output.next_line().await.unwrap();
                    let Some(line) = line else {
                        panic!("child exited before JSON message {expected:?}");
                    };
                    let Ok(message) = serde_json::from_str::<Value>(&line) else {
                        // libtest prints its own non-JSON status lines around the entry test.
                        continue;
                    };
                    if message.get("kind").and_then(Value::as_str) == Some(expected) {
                        return message;
                    }
                }
            })
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for child JSON message {expected:?}"))
        }

        async fn finish(&mut self) {
            let status = tokio::time::timeout(CHILD_WAIT, self.child.wait())
                .await
                .unwrap()
                .unwrap();
            assert!(status.success(), "child process exited with {status}");
        }
    }

    fn loopback_addr(addr: SocketAddr) -> SocketAddr {
        SocketAddr::from((Ipv4Addr::LOCALHOST, addr.port()))
    }

    fn config(dir: PathBuf, name: &str, relay_host_enabled: bool) -> NetConfig {
        NetConfig {
            app_data_dir: dir,
            device_name: name.to_owned(),
            listen: ListenConfig { preferred_port: 0 },
            disco_bind: None,
            announced_addrs: vec![IpAddr::V4(Ipv4Addr::LOCALHOST), "::1".parse().unwrap()],
            relay_host_enabled,
            params: gridyard_net::config::EngineParams::default(),
            outbound_tap: None,
        }
    }

    #[allow(
        clippy::print_stdout,
        reason = "子进程用 stdout 发送 JSON 行协议给父测试进程"
    )]
    fn emit(message: Value) {
        println!("{}", serde_json::to_string(&message).unwrap());
    }

    fn input_channel() -> mpsc::UnboundedReceiver<String> {
        let (tx, rx) = mpsc::unbounded_channel();
        std::thread::spawn(move || {
            let stdin = std::io::stdin();
            for line in stdin.lock().lines() {
                let Ok(line) = line else {
                    break;
                };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        rx
    }

    async fn next_input(input: &mut mpsc::UnboundedReceiver<String>) -> Value {
        let line = input.recv().await.unwrap();
        serde_json::from_str(&line).unwrap()
    }

    async fn child_host(dir: PathBuf) {
        let (mut owner, handle, mut events) = NetNode::start(config(dir, "Relay-MP-host", true))
            .await
            .unwrap();
        let stop_events = tokio_util::sync::CancellationToken::new();
        let event_stop = stop_events.clone();
        let event_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = event_stop.cancelled() => return,
                    event = events.recv() => match event {
                        Some(NetEvent::AuthorizePeer { reply, .. }) => {
                            let _ = reply.send(TrustGate::TrustedMatch);
                        }
                        Some(_) => {}
                        None => return,
                    }
                }
            }
        });

        let (reply, response) = oneshot::channel();
        handle
            .command_tx()
            .send(NetCommand::StartRelayHost { reply })
            .await
            .unwrap();
        let info = response.await.unwrap().unwrap();
        emit(json!({
            "kind": "ready",
            "role": "host",
            "peer_id": owner.peer_id(),
            "addr": info.addr.to_string()
        }));

        let mut input = input_channel();
        loop {
            let message = next_input(&mut input).await;
            match message.get("op").and_then(Value::as_str).unwrap() {
                "issue" => {
                    let sender_peer_id =
                        serde_json::from_value(message["sender_peer_id"].clone()).unwrap();
                    let receiver_peer_id =
                        serde_json::from_value(message["receiver_peer_id"].clone()).unwrap();
                    let sender_addr: SocketAddr =
                        message["sender_addr"].as_str().unwrap().parse().unwrap();
                    let receiver_addr: SocketAddr =
                        message["receiver_addr"].as_str().unwrap().parse().unwrap();
                    for (peer_id, addr) in [
                        (sender_peer_id, sender_addr),
                        (receiver_peer_id, receiver_addr),
                    ] {
                        let (reply, response) = oneshot::channel();
                        handle
                            .command_tx()
                            .send(NetCommand::Connect {
                                target: PeerTarget {
                                    peer_id,
                                    addrs: vec![addr],
                                    relay: None,
                                },
                                reply,
                            })
                            .await
                            .unwrap();
                        response.await.unwrap().unwrap();
                    }
                    let (reply, response) = oneshot::channel();
                    handle
                        .command_tx()
                        .send(NetCommand::IssueRelayInvites {
                            pairing_id: SessionId::from_bytes([0x88; 16]),
                            sender: PeerTarget {
                                peer_id: sender_peer_id,
                                addrs: vec![sender_addr],
                                relay: None,
                            },
                            receiver: PeerTarget {
                                peer_id: receiver_peer_id,
                                addrs: vec![receiver_addr],
                                relay: None,
                            },
                            reply,
                        })
                        .await
                        .unwrap();
                    let (sender_invite, receiver_invite) = response.await.unwrap().unwrap();
                    emit(json!({
                        "kind": "relay_invites",
                        "sender": sender_invite,
                        "receiver": receiver_invite
                    }));
                }
                "transfer_trigger" => {
                    emit(json!({
                        "kind": "transfer_triggered",
                        "session_id": message["session_id"]
                    }));
                }
                "stats" => {
                    emit(json!({
                        "kind": "stats",
                        "relayed_bytes": gridyard_net::audit::relay_counters().relayed_bytes
                    }));
                }
                "shutdown" => {
                    emit(json!({ "kind": "stopping", "role": "host" }));
                    break;
                }
                other => panic!("unknown host child command {other:?}"),
            }
        }
        stop_events.cancel();
        event_task.await.unwrap();
        owner.shutdown().await.unwrap();
        let _ = info;
    }

    fn hash_file(path: &Path) -> (u64, String) {
        let mut file = File::open(path).unwrap();
        let mut hasher = blake3::Hasher::new();
        let mut buffer = vec![0u8; 1024 * 1024];
        let mut bytes = 0u64;
        loop {
            let read = file.read(&mut buffer).unwrap();
            if read == 0 {
                break;
            }
            bytes += read as u64;
            hasher.update(&buffer[..read]);
        }
        (bytes, hasher.finalize().to_hex().to_string())
    }

    async fn child_receiver(dir: PathBuf) {
        let destination = dir.join("received");
        fs::create_dir_all(&destination).unwrap();
        let (mut owner, handle, mut events) =
            NetNode::start(config(dir, "Relay-MP-receiver", false))
                .await
                .unwrap();
        let event_stop = tokio_util::sync::CancellationToken::new();
        let event_cancel = event_stop.clone();
        let event_destination = destination.clone();
        let event_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = event_cancel.cancelled() => return,
                    event = events.recv() => match event {
                        Some(NetEvent::AuthorizePeer { reply, .. }) => {
                            let _ = reply.send(TrustGate::TrustedMatch);
                        }
                        Some(NetEvent::TransferOffered { reply, .. }) => {
                            let _ = reply.send(gridyard_net::api::TransferDecision::Accept {
                                dest_dir: event_destination.clone()
                            });
                        }
                        Some(NetEvent::TransferChanged { update: TransferUpdate::StateChanged {
                            session_id, state: TransferState::PeerSaved, ..
                        }}) => {
                            let path = event_destination.join(RECEIVED_FILE_NAME);
                            let (bytes, hash) = tokio::task::spawn_blocking(move || hash_file(&path))
                                .await
                                .unwrap();
                            emit(json!({
                                "kind": "complete",
                                "session_id": session_id,
                                "bytes": bytes,
                                "hash": hash
                            }));
                        }
                        Some(_) => {}
                        None => return,
                    }
                }
            }
        });

        emit(json!({
            "kind": "ready",
            "role": "receiver",
            "peer_id": owner.peer_id(),
            "addr": loopback_addr(owner.local_addr()).to_string()
        }));
        let mut input = input_channel();
        loop {
            let message = next_input(&mut input).await;
            match message.get("op").and_then(Value::as_str).unwrap() {
                "join" => {
                    let invite: RelayInvite =
                        serde_json::from_value(message["invite"].clone()).unwrap();
                    let (reply, response) = oneshot::channel();
                    handle
                        .command_tx()
                        .send(NetCommand::JoinViaRelay { invite, reply })
                        .await
                        .unwrap();
                    let info = tokio::time::timeout(Duration::from_secs(15), response)
                        .await
                        .unwrap()
                        .unwrap()
                        .unwrap();
                    emit(json!({
                        "kind": "joined",
                        "peer_id": owner.peer_id(),
                        "path_tier": info.path_tier
                    }));
                }
                "transfer_trigger" => {
                    assert_eq!(message["file_name"].as_str(), Some(RECEIVED_FILE_NAME));
                    emit(json!({
                        "kind": "transfer_triggered",
                        "file_name": RECEIVED_FILE_NAME,
                        "bytes": message["bytes"]
                    }));
                }
                "shutdown" => {
                    emit(json!({ "kind": "stopping", "role": "receiver" }));
                    break;
                }
                other => panic!("unknown receiver child command {other:?}"),
            }
        }
        event_stop.cancel();
        event_task.await.unwrap();
        owner.shutdown().await.unwrap();
    }

    pub(super) fn child_process_entry_impl() {
        let Ok(role) = std::env::var("GRIDYARD_NET_RELAY_ROLE") else {
            return;
        };
        let dir = PathBuf::from(std::env::var_os("GRIDYARD_NET_RELAY_DIR").unwrap());
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            match role.as_str() {
                "host" => child_host(dir).await,
                "receiver" => child_receiver(dir).await,
                other => panic!("unknown relay child role {other:?}"),
            }
        });
    }

    fn stream_mib() -> u64 {
        let mib = std::env::var("GRIDYARD_NET_RELAY_STREAM_MIB")
            .ok()
            .map(|value| value.parse::<u64>().unwrap())
            .unwrap_or(200);
        assert!(mib > 0, "GRIDYARD_NET_RELAY_STREAM_MIB must be positive");
        mib
    }

    fn create_random_source(path: &Path, bytes: u64) -> String {
        let mut file = File::create(path).unwrap();
        let mut remaining = bytes;
        let mut buffer = vec![0u8; 1024 * 1024];
        let rng = ring::rand::SystemRandom::new();
        let mut hasher = blake3::Hasher::new();
        while remaining > 0 {
            let count = usize::try_from(remaining.min(buffer.len() as u64)).unwrap();
            rng.fill(&mut buffer[..count]).unwrap();
            file.write_all(&buffer[..count]).unwrap();
            hasher.update(&buffer[..count]);
            remaining -= count as u64;
        }
        file.sync_all().unwrap();
        hasher.finalize().to_hex().to_string()
    }

    fn read_vm_hwm(pid: u32) -> u64 {
        let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
        let kib = status
            .lines()
            .find_map(|line| line.strip_prefix("VmHWM:").map(str::trim))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap();
        kib * 1024
    }

    pub(super) async fn run_three_process_relay() {
        let mib = stream_mib();
        let bytes = mib.checked_mul(MIB).unwrap();
        let source_dir = TempDir::new("source");
        let host_dir = TempDir::new("host");
        let receiver_dir = TempDir::new("receiver");
        let source_path = source_dir.0.join(RECEIVED_FILE_NAME);
        let expected_hash = create_random_source(&source_path, bytes);
        let mut sender = Node::start(1).await;

        let mut host = ChildProcess::spawn("host", &host_dir.0);
        let host_ready = host.receive_kind("ready").await;
        let host_peer_id: gridyard_net::PeerId =
            serde_json::from_value(host_ready["peer_id"].clone()).unwrap();
        assert!(!host_peer_id.is_zero());
        let host_addr: SocketAddr = host_ready["addr"].as_str().unwrap().parse().unwrap();
        let host_pid = host.child.id().unwrap();
        let host_hwm_before = read_vm_hwm(host_pid);

        let mut receiver = ChildProcess::spawn("receiver", &receiver_dir.0);
        let receiver_ready = receiver.receive_kind("ready").await;
        let receiver_peer_id: gridyard_net::PeerId =
            serde_json::from_value(receiver_ready["peer_id"].clone()).unwrap();
        let receiver_addr: SocketAddr = receiver_ready["addr"].as_str().unwrap().parse().unwrap();

        host.send(json!({
            "op": "issue",
            "sender_peer_id": sender.owner.peer_id(),
            "sender_addr": loopback_addr(sender.owner.local_addr()).to_string(),
            "receiver_peer_id": receiver_peer_id,
            "receiver_addr": receiver_addr.to_string()
        }))
        .await;
        let invites = host.receive_kind("relay_invites").await;
        let sender_invite: RelayInvite = serde_json::from_value(invites["sender"].clone()).unwrap();
        let receiver_invite: RelayInvite =
            serde_json::from_value(invites["receiver"].clone()).unwrap();
        assert_eq!(sender_invite.relay_addr, host_addr.to_string());
        assert_eq!(receiver_invite.relay_addr, host_addr.to_string());

        receiver
            .send(json!({ "op": "join", "invite": receiver_invite }))
            .await;
        let (sender_reply, sender_response) = oneshot::channel();
        sender
            .handle
            .command_tx()
            .send(NetCommand::Connect {
                target: PeerTarget {
                    peer_id: receiver_peer_id,
                    addrs: Vec::new(),
                    relay: Some(sender_invite),
                },
                reply: sender_reply,
            })
            .await
            .unwrap();
        let (receiver_joined, sender_info) = tokio::join!(
            receiver.receive_kind("joined"),
            tokio::time::timeout(Duration::from_secs(15), sender_response)
        );
        let sender_info = sender_info.unwrap().unwrap().unwrap();
        assert_eq!(sender_info.peer_id, receiver_peer_id);
        assert_eq!(sender_info.path_tier, LinkTier::Tier2PeerRelay);
        let joined_peer: gridyard_net::PeerId =
            serde_json::from_value(receiver_joined["peer_id"].clone()).unwrap();
        assert_eq!(joined_peer, receiver_peer_id);

        receiver
            .send(json!({
                "op": "transfer_trigger",
                "file_name": RECEIVED_FILE_NAME,
                "bytes": bytes
            }))
            .await;
        let armed = receiver.receive_kind("transfer_triggered").await;
        assert_eq!(armed["bytes"].as_u64(), Some(bytes));
        let transfer_started = Instant::now();
        let (send_reply, send_response) = oneshot::channel();
        sender
            .handle
            .command_tx()
            .send(NetCommand::SendTransfer {
                target: PeerTarget {
                    peer_id: receiver_peer_id,
                    addrs: Vec::new(),
                    relay: None,
                },
                sources: vec![TransferSource::File { path: source_path }],
                reply: send_reply,
            })
            .await
            .unwrap();
        let started_session = send_response.await.unwrap().unwrap();
        host.send(json!({
            "op": "transfer_trigger",
            "session_id": started_session,
            "bytes": bytes
        }))
        .await;
        let host_trigger = host.receive_kind("transfer_triggered").await;
        assert_eq!(host_trigger["session_id"], json!(started_session));
        let (sender_updates, receiver_complete) = tokio::join!(
            sender.await_state(&started_session, TransferState::PeerSaved),
            receiver.receive_kind("complete")
        );
        let elapsed = transfer_started.elapsed();
        assert!(
            matches!(
                sender_updates.last(),
                Some(TransferUpdate::StateChanged {
                    state: TransferState::PeerSaved,
                    ..
                })
            ),
            "sender did not reach PeerSaved: {sender_updates:#?}"
        );
        assert_eq!(receiver_complete["session_id"], json!(started_session));
        assert_eq!(receiver_complete["bytes"].as_u64(), Some(bytes));
        assert_eq!(
            receiver_complete["hash"].as_str(),
            Some(expected_hash.as_str())
        );
        assert!(
            elapsed < Duration::from_secs(60),
            "relay transfer exceeded host lifetime: {elapsed:?}"
        );

        host.send(json!({ "op": "stats" })).await;
        let stats = host.receive_kind("stats").await;
        let relayed_bytes = stats["relayed_bytes"].as_u64().unwrap();
        let host_hwm_after = read_vm_hwm(host_pid);
        let delta_hwm = host_hwm_after
            .checked_sub(host_hwm_before)
            .expect("VmHWM high-water mark must not decrease");
        assert!(
            delta_hwm <= RELAY_HWM_LIMIT,
            "relay host VmHWM delta {delta_hwm} exceeds {} bytes",
            RELAY_HWM_LIMIT
        );
        assert!(relayed_bytes > 0, "relay host reported no forwarded bytes");
        eprintln!(
            "relay_multiprocess: stream_bytes={bytes} deltaHwm={delta_hwm} elapsed_ms={} host_relayed_bytes={relayed_bytes}",
            elapsed.as_millis()
        );

        receiver.send(json!({ "op": "shutdown" })).await;
        receiver.receive_kind("stopping").await;
        receiver.finish().await;
        host.send(json!({ "op": "shutdown" })).await;
        host.receive_kind("stopping").await;
        host.finish().await;
        sender.shutdown().await;
    }
} // mod linux_impl

#[cfg(target_os = "linux")]
#[test]
fn child_process_entry() {
    linux_impl::child_process_entry_impl();
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_process_peer_relay_large_stream_delta_hwm() {
    linux_impl::run_three_process_relay().await;
}

#[cfg(not(target_os = "linux"))]
#[test]
fn three_process_peer_relay_large_stream_delta_hwm() {
    eprintln!("未测：3 进程 Peer Relay 大流 deltaHwm 仅在 Linux 运行");
}
