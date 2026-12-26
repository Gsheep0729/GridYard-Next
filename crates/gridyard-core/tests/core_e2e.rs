// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "组件端到端测试需要在断言失败时立即给出上下文"
)]

use std::collections::{HashMap, HashSet};
use std::fs;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::task::Poll;
use std::time::{Duration, Instant};

use gridyard_core::{
    CoreCommand, CoreConfig, CoreEvent, CoreRuntime, DtoTarget, WebPortalSettings,
};
use gridyard_net::api::{ConnectionInfo, NetCommand, NetEvent, PeerTarget, TransferUpdate};
use gridyard_net::config::ListenConfig;
use gridyard_net::tap::{OutboundTap, RecordedKind};
use gridyard_net::{NetConfig, NetNode, TransferDecision, TrustGate};
use gridyard_proto::control::{ChatAckStatus, PairRsp, TransferReq, TransferRsp};
use gridyard_proto::json_scalar::{Hex64, SessionId};
use gridyard_proto::msg_type::MsgType;
use gridyard_proto::stream_header::{RawStreamHeader, StreamKind};
use gridyard_storage::{ChatFilter, ItemState, SessionFilter, Storage, TerminalState, TrustState};
use gridyard_web_portal::PortalEvent;
use tokio::sync::{mpsc, oneshot};
use tokio_util::task::TaskTracker;

const WAIT: Duration = Duration::from_secs(30);
const FANOUT_PEERS: usize = 10;

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "gridyard-core-e2e-{}-{sequence}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create isolated Core E2E directory");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct ReceiverBehavior {
    cancel_on_progress: AtomicBool,
    cancel_issued: AtomicBool,
    fail_file_five: AtomicBool,
    failure_injected: AtomicBool,
    disconnect_on_progress: AtomicBool,
    disconnect_issued: AtomicBool,
    chat_received: AtomicU64,
}

struct Endpoint {
    owner: Option<NetNode>,
    _handle: gridyard_net::NetHandle,
    peer_id: Hex64,
    device_name: String,
    pubkey: Hex64,
    address: IpAddr,
    port: u16,
    tap: Arc<OutboundTap>,
    destination: PathBuf,
    app_data: PathBuf,
    behavior: Arc<ReceiverBehavior>,
    connections: Arc<std::sync::Mutex<HashMap<Hex64, ConnectionInfo>>>,
    tasks: TaskTracker,
}

fn net_config(app_data_dir: PathBuf, device_name: String) -> NetConfig {
    NetConfig {
        app_data_dir,
        device_name,
        listen: ListenConfig { preferred_port: 0 },
        disco_bind: None,
        announced_addrs: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
        relay_host_enabled: false,
        params: Default::default(),
        outbound_tap: None,
    }
}

async fn probe_identity(app_data_dir: &Path, device_name: &str) -> (Hex64, Hex64) {
    let (mut node, _handle, _events) = NetNode::start(net_config(
        app_data_dir.to_path_buf(),
        device_name.to_owned(),
    ))
    .await
    .expect("start identity probe node");
    let result = (node.peer_id(), node.local_pubkey());
    node.shutdown()
        .await
        .expect("stop and join identity probe node");
    result
}

async fn seed_trusted_peer(app_data_dir: &Path, peer_id: Hex64, pubkey: Hex64) {
    let (storage, _) = Storage::open(app_data_dir).expect("open isolated trust store");
    let trust = storage.trust();
    trust
        .set_pin(
            peer_id.to_hex_string(),
            pubkey.to_hex_string(),
            TrustState::Pending,
        )
        .await
        .expect("seed Pending trust record");
    trust
        .set_pin(
            peer_id.to_hex_string(),
            pubkey.to_hex_string(),
            TrustState::Trusted,
        )
        .await
        .expect("promote seeded trust record");
    let report = tokio::task::spawn_blocking(move || storage.shutdown())
        .await
        .expect("join trust store shutdown");
    assert!(!report.history_actor_panicked && !report.trust_actor_panicked);
}

fn remove_one_staging_file(directory: &Path) -> bool {
    let Ok(entries) = fs::read_dir(directory) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry.file_name().to_string_lossy().contains(".part.")
            && fs::remove_file(entry.path()).is_ok()
    })
}

async fn start_endpoint(
    app_data: PathBuf,
    destination: PathBuf,
    address: IpAddr,
    device_name: String,
) -> Endpoint {
    let tap = Arc::new(OutboundTap::new());
    let mut config = net_config(app_data.clone(), device_name.clone());
    config.outbound_tap = Some(Arc::clone(&tap));
    let (owner, handle, mut events) = NetNode::start(config)
        .await
        .expect("start real receiver NetNode");
    let peer_id = owner.peer_id();
    let pubkey = owner.local_pubkey();
    let port = owner.local_addr().port();
    let behavior = Arc::new(ReceiverBehavior::default());
    let task_behavior = Arc::clone(&behavior);
    let task_destination = destination.clone();
    let connections = Arc::new(std::sync::Mutex::new(HashMap::new()));
    let task_connections = Arc::clone(&connections);
    let tasks = TaskTracker::new();
    tasks.spawn(async move {
        while let Some(event) = events.recv().await {
            match event {
                NetEvent::AuthorizePeer { reply, .. } => {
                    let _ = reply.send(TrustGate::TrustedMatch);
                }
                NetEvent::ConnectionOpened { info } => {
                    task_connections
                        .lock()
                        .expect("endpoint connection snapshot lock")
                        .insert(info.peer_id, info);
                }
                NetEvent::ChatReceived { reply, .. } => {
                    task_behavior.chat_received.fetch_add(1, Ordering::SeqCst);
                    let _ = reply.send(ChatAckStatus::Delivered);
                }
                NetEvent::TransferOffered { reply, .. } => {
                    let _ = reply.send(TransferDecision::Accept {
                        dest_dir: task_destination.clone(),
                    });
                }
                NetEvent::TransferChanged { update } => {
                    if let TransferUpdate::Progress { file_index, .. } = &update {
                        if task_behavior
                            .cancel_on_progress
                            .swap(false, Ordering::SeqCst)
                        {
                            task_behavior.cancel_issued.store(true, Ordering::SeqCst);
                        }
                        if task_behavior
                            .disconnect_on_progress
                            .swap(false, Ordering::SeqCst)
                        {
                            task_behavior
                                .disconnect_issued
                                .store(true, Ordering::SeqCst);
                        }
                        if *file_index == 5
                            && task_behavior.fail_file_five.swap(false, Ordering::SeqCst)
                        {
                            let failed_parent = task_destination.join("e2e-set/b");
                            let removed = remove_one_staging_file(&failed_parent);
                            task_behavior
                                .failure_injected
                                .store(removed, Ordering::SeqCst);
                        }
                    }
                    let _ = update;
                }
                _ => {}
            }
        }
    });
    Endpoint {
        owner: Some(owner),
        _handle: handle,
        peer_id,
        device_name,
        pubkey,
        address,
        port,
        tap,
        destination,
        app_data,
        behavior,
        connections,
        tasks,
    }
}

impl Endpoint {
    fn dto_target(&self) -> DtoTarget {
        DtoTarget {
            peer_id: self.peer_id.to_hex_string(),
            addresses: vec![self.address.to_string()],
            tcp_port: self.port,
        }
    }

    fn peer_target(&self) -> PeerTarget {
        PeerTarget {
            peer_id: self.peer_id,
            addrs: vec![SocketAddr::new(self.address, self.port)],
            relay: None,
        }
    }

    async fn shutdown(&mut self) {
        if let Some(mut owner) = self.owner.take() {
            owner
                .shutdown()
                .await
                .expect("stop and join receiver NetNode");
            // 真实读取 net 的任务账本，确认停机汇合后零残留后台任务（非对常量的恒真断言）。
            // 这依赖 `[dev-dependencies] gridyard-net { features = ["audit-guard"] }`（Cargo.toml:25-30）
            // 提供的 `NetNode::live_task_count`（`node.rs` 中 `#[cfg(any(test, feature="audit-guard"))]`）。
            assert_eq!(
                owner.live_task_count(),
                0,
                "receiver NetNode task ledger must be empty after shutdown"
            );
        }
        self.tasks.close();
        self.tasks.wait().await;
        assert_eq!(self.tasks.len(), 0, "endpoint event task must be joined");
    }
}

fn control_transfer_requests(frames: &[gridyard_net::tap::RecordedFrame]) -> Vec<TransferReq> {
    frames
        .iter()
        .filter_map(|frame| match &frame.kind {
            RecordedKind::Control { msg_type, payload }
                if *msg_type == MsgType::TransferReq.to_u16() =>
            {
                Some(serde_json::from_slice(payload).expect("decode observed TransferReq"))
            }
            _ => None,
        })
        .collect()
}

fn control_transfer_responses(frames: &[gridyard_net::tap::RecordedFrame]) -> Vec<TransferRsp> {
    frames
        .iter()
        .filter_map(|frame| match &frame.kind {
            RecordedKind::Control { msg_type, payload }
                if *msg_type == MsgType::TransferRsp.to_u16() =>
            {
                Some(serde_json::from_slice(payload).expect("decode observed TransferRsp"))
            }
            _ => None,
        })
        .collect()
}

fn control_pair_responses(frames: &[gridyard_net::tap::RecordedFrame]) -> Vec<PairRsp> {
    frames
        .iter()
        .filter_map(|frame| match &frame.kind {
            RecordedKind::Control { msg_type, payload }
                if *msg_type == MsgType::PairRsp.to_u16() =>
            {
                Some(serde_json::from_slice(payload).expect("decode observed PairRsp"))
            }
            _ => None,
        })
        .collect()
}

async fn wait_for_response_count(
    tap: &OutboundTap,
    peer: &Hex64,
    count: usize,
) -> Vec<TransferRsp> {
    let deadline = Instant::now() + WAIT;
    loop {
        let responses = control_transfer_responses(&tap.frames_for(peer));
        if responses.len() >= count {
            return responses;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for TransferRsp"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn wait_for_request_count(tap: &OutboundTap, peer: &Hex64, count: usize) -> Vec<TransferReq> {
    let deadline = Instant::now() + WAIT;
    loop {
        let requests = control_transfer_requests(&tap.frames_for(peer));
        if requests.len() >= count {
            return requests;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for TransferReq"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn wait_for_flag(flag: &AtomicBool) {
    let deadline = Instant::now() + WAIT;
    while !flag.load(Ordering::SeqCst) {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for receiver progress"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

async fn endpoint_connection_info(endpoint: &Endpoint, peer: Hex64) -> ConnectionInfo {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(info) = endpoint
            .connections
            .lock()
            .expect("endpoint connection snapshot lock")
            .get(&peer)
            .cloned()
        {
            return info;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for endpoint ConnectionInfo"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

async fn connect_endpoint_to_core(
    runtime: &mut CoreRuntime,
    endpoint: &Endpoint,
    core_target: PeerTarget,
) -> ConnectionInfo {
    let (reply, response) = oneshot::channel();
    endpoint
        ._handle
        .command_tx()
        .send(NetCommand::Connect {
            target: core_target.clone(),
            reply,
        })
        .await
        .expect("enqueue endpoint-to-Core Connect");
    tokio::pin!(response);
    let mut connect_result = None;
    let mut core_opened = false;
    let deadline = Instant::now() + WAIT;
    while connect_result.is_none() || !core_opened {
        assert!(
            Instant::now() < deadline,
            "timed out connecting endpoint to Core"
        );
        tokio::select! {
            result = &mut response, if connect_result.is_none() => {
                connect_result = Some(result.expect("endpoint Connect response dropped").expect("endpoint Connect failed"));
            }
            event = runtime.next_net_event(), if !core_opened => {
                let event = event.expect("Core NetEvent stream closed while accepting endpoint");
                core_opened = matches!(&event, NetEvent::ConnectionOpened { info } if info.peer_id == endpoint.peer_id);
                let unhandled = runtime.handle_net_event(event).await.expect("handle Core connection event");
                assert!(unhandled.is_none(), "unexpected Core NetEvent during test connection");
            }
        }
    }
    let peer_info = connect_result.expect("endpoint connection result was collected");
    assert_eq!(peer_info.peer_id, core_target.peer_id);
    endpoint_connection_info(endpoint, core_target.peer_id).await
}

async fn connect_core_to_endpoint(
    runtime: &mut CoreRuntime,
    endpoint: &Endpoint,
) -> ConnectionInfo {
    let (reply, response) = oneshot::channel();
    runtime
        .net_handle()
        .command_tx()
        .send(NetCommand::Connect {
            target: endpoint.peer_target(),
            reply,
        })
        .await
        .expect("enqueue Core-to-endpoint Connect");
    tokio::pin!(response);
    let deadline = Instant::now() + WAIT;
    loop {
        tokio::select! {
            result = &mut response => {
                let info = result.expect("Core Connect response dropped").expect("Core Connect failed");
                assert_eq!(info.peer_id, endpoint.peer_id);
                return info;
            }
            event = runtime.next_net_event() => {
                let event = event.expect("Core NetEvent stream closed during direct Connect");
                let unhandled = runtime.handle_net_event(event).await.expect("handle Core direct-connect event");
                if let Some(NetEvent::RelayHostChanged { .. }) = unhandled {
                    continue;
                }
                assert!(unhandled.is_none(), "unexpected Core NetEvent during direct Connect");
            }
            () = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
                panic!("timed out connecting Core to endpoint");
            }
        }
    }
}

fn has_stream_kind(tap: &OutboundTap, peer: &Hex64, kind: StreamKind) -> bool {
    tap.frames_for(peer).iter().any(|frame| match &frame.kind {
        RecordedKind::StreamHeader(bytes) => {
            RawStreamHeader::decode(bytes).is_ok_and(|header| header.kind == kind.to_u8())
        }
        _ => false,
    })
}

async fn wait_for_stream_kind(tap: &OutboundTap, peer: &Hex64, kind: StreamKind) {
    let deadline = Instant::now() + WAIT;
    while !has_stream_kind(tap, peer, kind) {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for stream header"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

async fn enqueue_history_write(
    future: impl Future<Output = Result<(), gridyard_storage::StorageError>>,
) {
    let mut future = std::pin::pin!(future);
    let first_poll =
        std::future::poll_fn(|context| Poll::Ready(future.as_mut().poll(context))).await;
    if let Poll::Ready(result) = first_poll {
        result.expect("queued Storage write must commit successfully");
    }
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

fn assert_outbound_isolated(
    tap: &OutboundTap,
    endpoints: &[Endpoint],
    selected_sessions: &HashMap<Hex64, SessionId>,
) {
    const GROUP_MARKERS: &[&str] = &[
        "\"targets\"",
        "\"recipients\"",
        "\"receivers\"",
        "\"fanout\"",
        "\"broadcast\"",
        "\"group_size\"",
        "\"peer_count\"",
        "\"recipient_count\"",
        "\"batch\"",
        "\"selected\"",
        "\"skipped\"",
    ];
    assert_eq!(
        tap.dropped_count(),
        0,
        "tap overflow cannot count as zero disclosure"
    );
    let session_ids: HashSet<String> = selected_sessions
        .values()
        .map(SessionId::to_hex_string)
        .collect();
    assert_eq!(
        session_ids.len(),
        FANOUT_PEERS,
        "sessions must be pairwise distinct"
    );

    for endpoint in endpoints {
        let frames = tap.frames_for(&endpoint.peer_id);
        assert!(
            !frames.is_empty(),
            "selected peer must have actual outbound frames"
        );
        let own_session = selected_sessions
            .get(&endpoint.peer_id)
            .expect("each selected endpoint has one session");
        let own_session_text = own_session.to_hex_string();
        let requests = control_transfer_requests(&frames);
        assert_eq!(requests.len(), 1, "one session per target in the broadcast");
        assert_eq!(requests[0].session_id, *own_session);
        assert_eq!(requests[0].transfer_generation, 1);

        for frame in &frames {
            assert_eq!(
                frame.peer, endpoint.peer_id,
                "tap records must be target-specific"
            );
            if let RecordedKind::Control { payload, .. } = &frame.kind {
                let text = String::from_utf8_lossy(payload).to_ascii_lowercase();
                assert!(text.contains(&own_session_text) || !text.contains("session_id"));
                for marker in GROUP_MARKERS {
                    assert!(!text.contains(marker), "outbound group-size field {marker}");
                }
                for other in endpoints
                    .iter()
                    .filter(|other| other.peer_id != endpoint.peer_id)
                {
                    for secret in [
                        other.peer_id.to_hex_string(),
                        other.pubkey.to_hex_string(),
                        other.device_name.clone(),
                        format!("{}:{}", other.address, other.port),
                    ] {
                        assert!(
                            !text.contains(&secret.to_ascii_lowercase()),
                            "other receiver metadata appeared in peer {} frame: {secret}",
                            endpoint.peer_id
                        );
                    }
                }
                for other_session in session_ids
                    .iter()
                    .filter(|id| id.as_str() != own_session_text)
                {
                    assert!(
                        !text.contains(other_session),
                        "another session id leaked on wire"
                    );
                }
            }
            if let RecordedKind::StreamHeader(bytes) = &frame.kind {
                for other_session in selected_sessions.values().filter(|id| **id != *own_session) {
                    assert!(
                        !contains_subslice(bytes, other_session.as_bytes()),
                        "another session id leaked in a stream header"
                    );
                }
            }
        }
    }
}

fn write_source_tree(root: &Path) {
    for index in 0..10u32 {
        let parent = if index < 5 { "a" } else { "b" };
        let path = root
            .join("e2e-set")
            .join(parent)
            .join(format!("f{index:02}.bin"));
        fs::create_dir_all(path.parent().expect("source parent"))
            .expect("create source subdirectory");
        let length = if index == 0 || index == 5 {
            8 * 1024 * 1024
        } else {
            128 * 1024
        };
        let byte = u8::try_from(index + 31).expect("source byte");
        fs::write(path, vec![byte; length]).expect("write source file");
    }
}

fn make_offline_target(index: u8) -> DtoTarget {
    DtoTarget {
        peer_id: Hex64::from_bytes([0xe0 + index; 32]).to_hex_string(),
        addresses: vec![Ipv4Addr::new(127, 0, 0, 20 + index).to_string()],
        tcp_port: 1,
    }
}

fn core_event_finished(event: &CoreEvent) -> Option<&str> {
    match event {
        CoreEvent::TransferFinished { session_id, .. } => Some(session_id),
        _ => None,
    }
}

async fn collect_finished(
    runtime: &mut CoreRuntime,
    events: &mut mpsc::Receiver<CoreEvent>,
    expected: usize,
    observed: &mut Vec<CoreEvent>,
) -> Vec<CoreEvent> {
    let deadline = Instant::now() + WAIT;
    let mut finished = Vec::new();
    loop {
        while let Ok(event) = events.try_recv() {
            if core_event_finished(&event).is_some() {
                finished.push(event.clone());
            }
            observed.push(event);
        }
        if finished.len() >= expected {
            return finished;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for terminal Core events"
        );
        let event = tokio::time::timeout(remaining, runtime.next_net_event())
            .await
            .expect("timed out waiting for Core NetEvent")
            .expect("Core NetEvent stream closed");
        let unhandled = runtime
            .handle_net_event(event)
            .await
            .expect("route real NetEvent through CoreRuntime");
        assert!(
            unhandled.is_none(),
            "unexpected NetEvent escaped Core dispatch"
        );
    }
}

async fn drive_until_core_event(
    runtime: &mut CoreRuntime,
    events: &mut mpsc::Receiver<CoreEvent>,
    observed: &mut Vec<CoreEvent>,
    wanted: impl Fn(&CoreEvent) -> bool,
) -> CoreEvent {
    let deadline = Instant::now() + WAIT;
    loop {
        while let Ok(event) = events.try_recv() {
            let matches = wanted(&event);
            observed.push(event.clone());
            if matches {
                return event;
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for requested Core event"
        );
        let event = tokio::time::timeout(remaining, runtime.next_net_event())
            .await
            .expect("timed out waiting for Core NetEvent")
            .expect("Core NetEvent stream closed");
        let unhandled = runtime
            .handle_net_event(event)
            .await
            .expect("route real NetEvent through CoreRuntime");
        assert!(
            unhandled.is_none(),
            "unexpected NetEvent escaped Core dispatch"
        );
    }
}

async fn reconnect_core(runtime: &mut CoreRuntime, target: PeerTarget) {
    let (reply, response) = oneshot::channel();
    runtime
        .net_handle()
        .command_tx()
        .send(NetCommand::Connect { target, reply })
        .await
        .expect("enqueue real NetNode reconnect");
    tokio::pin!(response);
    let deadline = Instant::now() + WAIT;
    loop {
        tokio::select! {
            result = &mut response => {
                result.expect("reconnect response dropped").expect("reconnect rejected");
                return;
            }
            event = runtime.next_net_event() => {
                let event = event.expect("Core NetEvent stream closed during reconnect");
                let unhandled = runtime.handle_net_event(event).await.expect("route reconnect event");
                assert!(unhandled.is_none(), "unexpected reconnect NetEvent escaped Core dispatch");
            }
            () = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
                panic!("timed out reconnecting real Core NetNode");
            }
        }
    }
}

fn assert_saved_batch(endpoint: &Endpoint, source_batch: &Path, skipped_first_name: bool) {
    for index in 0..10u32 {
        let parent = if index < 5 { "a" } else { "b" };
        let file_name = if index == 0 && skipped_first_name {
            "f00 (1).bin".to_owned()
        } else {
            format!("f{index:02}.bin")
        };
        let destination = endpoint
            .destination
            .join(format!("e2e-set/{parent}/{file_name}"));
        let source = source_batch.join(format!("{parent}/f{index:02}.bin"));
        assert_eq!(
            fs::read(&destination).unwrap_or_else(|error| {
                panic!("missing atomically published target {destination:?}: {error}")
            }),
            fs::read(source).expect("read corresponding source file"),
            "published item {index} must contain the complete source bytes"
        );
    }
}

fn assert_no_staging(endpoint: &Endpoint) {
    let mut leftovers = Vec::new();
    fn find_parts(root: &Path, current: &Path, leftovers: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(current) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_name().to_string_lossy().contains(".part.") {
                leftovers.push(path.clone());
            }
            if path.is_dir() && path.starts_with(root) {
                find_parts(root, &path, leftovers);
            }
        }
    }
    find_parts(&endpoint.destination, &endpoint.destination, &mut leftovers);
    let meta_dir = endpoint.app_data.join("staging/part-meta");
    if let Ok(entries) = fs::read_dir(meta_dir) {
        leftovers.extend(entries.flatten().map(|entry| entry.path()));
    }
    assert!(
        leftovers.is_empty(),
        "terminal session left staging files: {leftovers:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn oracle_1_to_5_real_components() {
    let root = TempDir::new();
    let core_app = root.path().join("core-app");
    let source_root = root.path().join("source");
    let source_batch = source_root.join("e2e-set");
    fs::create_dir_all(&source_batch).expect("create source root");
    write_source_tree(&source_root);

    // 首先只创建持久化身份文件；随后关掉探针，再由 Storage 公共 API 预置双向 Trusted。
    fs::create_dir_all(&core_app).expect("create Core app directory");
    let (core_peer, core_pubkey) = probe_identity(&core_app, "oracle-core").await;
    let mut endpoints = Vec::with_capacity(FANOUT_PEERS);
    let mut endpoint_identities = Vec::with_capacity(FANOUT_PEERS);
    for index in 0..FANOUT_PEERS {
        let app_data = root.path().join(format!("receiver-{index}/app"));
        fs::create_dir_all(&app_data).expect("create receiver app directory");
        let (peer_id, pubkey) =
            probe_identity(&app_data, &format!("oracle-receiver-{index}")).await;
        endpoint_identities.push((app_data, peer_id, pubkey));
    }
    for (app_data, peer_id, pubkey) in &endpoint_identities {
        seed_trusted_peer(&core_app, *peer_id, *pubkey).await;
        seed_trusted_peer(app_data, core_peer, core_pubkey).await;
    }

    for (index, (app_data, peer_id, pubkey)) in endpoint_identities.into_iter().enumerate() {
        let destination = root.path().join(format!("receiver-{index}/received"));
        fs::create_dir_all(&destination).expect("create receiver destination");
        // macOS `lo0` only configures `127.0.0.1` by default; each endpoint has a distinct port.
        let address = IpAddr::V4(Ipv4Addr::LOCALHOST);
        endpoints.push(
            start_endpoint(
                app_data,
                destination,
                address,
                format!("oracle-receiver-{index}"),
            )
            .await,
        );
        assert_eq!(endpoints[index].peer_id, peer_id);
        assert_eq!(endpoints[index].pubkey, pubkey);
    }

    // Oracle #1: 既有哨兵保持原字节，真实 Net 传输只能无覆盖避让；Oracle #2/#4 由两个接收端分别取消与在第六条目失败。
    let collision_destination = endpoints[2].destination.clone();
    let sentinel_path = collision_destination.join("e2e-set/a/f00.bin");
    fs::create_dir_all(sentinel_path.parent().expect("sentinel parent"))
        .expect("create sentinel parent");
    let sentinel = b"existing receiver sentinel must not be overwritten";
    fs::write(&sentinel_path, sentinel).expect("write collision sentinel");
    endpoints[0]
        .behavior
        .cancel_on_progress
        .store(true, Ordering::SeqCst);
    endpoints[1]
        .behavior
        .fail_file_five
        .store(true, Ordering::SeqCst);

    let tap = Arc::new(OutboundTap::new());
    let portal_probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("reserve portal port");
    let portal_port = portal_probe.local_addr().expect("read portal port").port();
    drop(portal_probe);
    let core_config = CoreConfig {
        app_data_dir: core_app.clone(),
        device_name: "oracle-core".to_owned(),
        listen: ListenConfig { preferred_port: 0 },
        disco_bind: None,
        announced_addrs: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
        relay_host_enabled: false,
        params: Default::default(),
        receive_dir: Some(root.path().join("core-receive")),
        auto_accept_incoming: false,
        web_portal: Some(WebPortalSettings {
            port: portal_port,
            host_local_name: Some("oracle-core.local".to_owned()),
        }),
        outbound_tap: Some(Arc::clone(&tap)),
    };
    fs::create_dir_all(core_config.receive_dir.as_ref().expect("Core receive dir"))
        .expect("create Core receive directory");
    let (mut runtime, _core_handle, mut core_events) = CoreRuntime::start(core_config)
        .await
        .expect("start real CoreRuntime / Storage / NetNode / Portal");
    assert!(matches!(
        core_events.recv().await,
        Some(CoreEvent::Started { device_id, .. }) if device_id == core_peer.to_hex_string()
    ));
    let portal = runtime.portal_handle().expect("real PortalHandle");
    let portal_info = portal.info().await.expect("read real portal info");
    assert_eq!(portal_info.port, portal_port);
    assert!(
        runtime
            .process_next_portal_event()
            .await
            .expect("route actual Portal event")
    );
    assert!(matches!(
        core_events.recv().await,
        Some(CoreEvent::WebPortalStarted { port, .. }) if port == portal_port
    ));

    let mut targets: Vec<DtoTarget> = endpoints.iter().map(Endpoint::dto_target).collect();
    targets.push(make_offline_target(0));
    targets.push(make_offline_target(1));
    let cancel_handle = runtime.net_handle().clone();
    let cancel_tap = Arc::clone(&tap);
    let cancel_peer = endpoints[0].peer_id;
    let cancel_behavior = Arc::clone(&endpoints[0].behavior);
    let cancellation = tokio::spawn(async move {
        let requests = wait_for_request_count(&cancel_tap, &cancel_peer, 1).await;
        wait_for_flag(&cancel_behavior.cancel_issued).await;
        cancel_handle
            .command_tx()
            .send(NetCommand::CancelTransfer {
                session_id: requests[0].session_id,
                reason: Some("core_e2e_cancel".to_owned()),
            })
            .await
            .expect("cancel through the actual Core-owned NetNode");
    });
    runtime
        .handle_transfer_command(CoreCommand::BroadcastFiles {
            targets,
            sources: vec![source_batch.to_string_lossy().into_owned()],
        })
        .await
        .expect("dispatch 12-candidate Core broadcast");
    cancellation.await.expect("join cancellation driver");

    let mut selected_sessions = HashMap::new();
    for endpoint in &endpoints {
        let request = wait_for_request_count(&tap, &endpoint.peer_id, 1)
            .await
            .into_iter()
            .next()
            .expect("target TransferReq");
        selected_sessions.insert(endpoint.peer_id, request.session_id);
    }
    assert_eq!(selected_sessions.len(), FANOUT_PEERS);
    assert_outbound_isolated(&tap, &endpoints, &selected_sessions);
    let mut observed_core_events = Vec::new();
    let finished = collect_finished(
        &mut runtime,
        &mut core_events,
        FANOUT_PEERS,
        &mut observed_core_events,
    )
    .await;
    assert_eq!(finished.len(), FANOUT_PEERS);
    // Re-scan after all terminal acknowledgements so zero-disclosure covers each target's entire
    // actual outbound frame sequence, not only the initial request snapshot.
    assert_outbound_isolated(&tap, &endpoints, &selected_sessions);
    let terminal_by_session: HashMap<String, &CoreEvent> = finished
        .iter()
        .map(|event| {
            let id = core_event_finished(event)
                .expect("finished Core event")
                .to_owned();
            (id, event)
        })
        .collect();
    assert_eq!(terminal_by_session.len(), FANOUT_PEERS);

    let cancelled_sid = selected_sessions[&endpoints[0].peer_id].to_hex_string();
    let cancelled = terminal_by_session[&cancelled_sid];
    assert!(matches!(
        cancelled,
        CoreEvent::TransferFinished {
            terminal_state,
            ..
        } if terminal_state == "Cancelled"
    ));
    assert!(endpoints[0].behavior.cancel_issued.load(Ordering::SeqCst));
    let cancelled_record = runtime
        .storage()
        .expect("live Storage")
        .history()
        .get_session(cancelled_sid.clone())
        .await
        .expect("read cancelled history")
        .expect("cancelled session is archived");
    assert_eq!(cancelled_record.terminal_state, TerminalState::Cancelled);

    let failed_sid = selected_sessions[&endpoints[1].peer_id].to_hex_string();
    let failed = terminal_by_session[&failed_sid];
    assert!(matches!(
        failed,
        CoreEvent::TransferFinished {
            terminal_state,
            saved: 5,
            failed: 1,
            incomplete: 4,
            ..
        } if terminal_state == "Failed"
    ));
    assert!(
        endpoints[1]
            .behavior
            .failure_injected
            .load(Ordering::SeqCst)
    );
    assert!(
        !endpoints[1].destination.join("e2e-set/b/f05.bin").exists(),
        "failed sixth file must not appear under its final name"
    );
    for index in 0..5u32 {
        let path = endpoints[1]
            .destination
            .join(format!("e2e-set/a/f{index:02}.bin"));
        assert_eq!(
            fs::read(path).expect("read saved sibling after partial failure"),
            fs::read(source_batch.join(format!("a/f{index:02}.bin")))
                .expect("read matching source")
        );
    }
    for index in 6..10u32 {
        assert!(
            !endpoints[1]
                .destination
                .join(format!("e2e-set/b/f{index:02}.bin"))
                .exists(),
            "later incomplete file {index} must never appear"
        );
    }

    for index in 2..FANOUT_PEERS {
        let sid = selected_sessions[&endpoints[index].peer_id].to_hex_string();
        assert!(matches!(
            terminal_by_session[&sid],
            CoreEvent::TransferFinished { terminal_state, .. } if terminal_state == "PeerSaved"
        ));
    }
    assert_eq!(
        fs::read(&sentinel_path).expect("read original sentinel"),
        sentinel
    );
    assert_saved_batch(&endpoints[2], &source_batch, true);
    for endpoint in &endpoints[3..] {
        assert_saved_batch(endpoint, &source_batch, false);
    }
    let cancelled_first = endpoints[0].destination.join("e2e-set/a/f00.bin");
    if cancelled_first.exists() {
        assert_eq!(
            fs::read(cancelled_first).expect("read any published cancelled item"),
            fs::read(source_batch.join("a/f00.bin")).expect("read complete source item")
        );
    }

    // Storage has exactly the ten selected histories. The two unreachable candidates create no row.
    let sessions = runtime
        .storage()
        .expect("live Storage")
        .history()
        .list_sessions(SessionFilter::default())
        .await
        .expect("list broadcast history");
    assert_eq!(sessions.len(), FANOUT_PEERS);
    let history_ids: HashSet<String> = sessions
        .iter()
        .map(|session| session.session_id.clone())
        .collect();
    let broadcast_ids: HashSet<String> = selected_sessions
        .values()
        .map(SessionId::to_hex_string)
        .collect();
    assert_eq!(
        history_ids, broadcast_ids,
        "offline targets must have no history"
    );
    let failed_record = runtime
        .storage()
        .expect("live Storage")
        .history()
        .get_session(failed_sid.clone())
        .await
        .expect("read partial-failure history")
        .expect("partial-failure row");
    assert_eq!(failed_record.terminal_state, TerminalState::Failed);
    assert_eq!(
        (failed_record.saved_files, failed_record.failed_files),
        (5, 1)
    );
    let failed_items = runtime
        .storage()
        .expect("live Storage")
        .history()
        .list_transfer_items(failed_sid)
        .await
        .expect("read partial-failure items");
    assert_eq!(failed_items.len(), 10);
    for (index, item) in failed_items.iter().enumerate() {
        let parent = if index < 5 { "a" } else { "b" };
        assert_eq!(item.rel_path, format!("e2e-set/{parent}/f{index:02}.bin"));
        assert_eq!(
            item.item_state,
            match index {
                0..=4 => ItemState::Saved,
                5 => ItemState::Failed,
                _ => ItemState::Incomplete,
            }
        );
        // FileVerifyAck confirms the saved prefix; only the receiver knows its collision-avoided
        // final basename, so the sender must not manufacture that optional history field.
        assert_eq!(item.final_name, None);
    }
    assert_eq!(
        failed_items
            .iter()
            .filter(|item| item.item_state == ItemState::Saved)
            .count(),
        5
    );
    for endpoint in endpoints.iter().take(FANOUT_PEERS) {
        assert_no_staging(endpoint);
    }

    // One Core DTO is target-local: the 10 session ids and other 9 peer identities never co-occur.
    let session_strings: HashSet<String> = selected_sessions
        .values()
        .map(SessionId::to_hex_string)
        .collect();
    for event in &observed_core_events {
        let rendered = serde_json::to_string(event).expect("serialize observed Core DTO");
        for (peer, sid) in &selected_sessions {
            if !rendered.contains(&sid.to_hex_string()) {
                continue;
            }
            for other in endpoints
                .iter()
                .filter(|endpoint| endpoint.peer_id != *peer)
            {
                assert!(!rendered.contains(&other.peer_id.to_hex_string()));
                assert!(!rendered.contains(&other.pubkey.to_hex_string()));
                assert!(!rendered.contains(&other.address.to_string()));
                assert!(!rendered.contains(&format!("{}:{}", other.address, other.port)));
            }
            let own_session_text = sid.to_hex_string();
            for other_sid in session_strings
                .iter()
                .filter(|other| other.as_str() != own_session_text)
            {
                assert!(!rendered.contains(other_sid.as_str()));
            }
        }
    }

    // Oracle #3: a real native interruption is not archived; reconnect and ResumeTransfer advance the same ledger row.
    let resume_endpoint = &endpoints[3];
    let resume_source = root.path().join("resume.bin");
    fs::write(&resume_source, vec![0x5a; 8 * 1024 * 1024]).expect("write resume source");
    resume_endpoint
        .behavior
        .disconnect_on_progress
        .store(true, Ordering::SeqCst);
    let before_resume_requests =
        control_transfer_requests(&tap.frames_for(&resume_endpoint.peer_id)).len();
    let before_receiver_responses =
        control_transfer_responses(&resume_endpoint.tap.frames_for(&core_peer)).len();
    let disconnect_handle = runtime.net_handle().clone();
    let disconnect_tap = Arc::clone(&tap);
    let disconnect_peer = resume_endpoint.peer_id;
    let disconnect_behavior = Arc::clone(&resume_endpoint.behavior);
    let disconnect_after_data = tokio::spawn(async move {
        let requests = wait_for_request_count(
            &disconnect_tap,
            &disconnect_peer,
            before_resume_requests + 1,
        )
        .await;
        wait_for_flag(&disconnect_behavior.disconnect_issued).await;
        disconnect_handle
            .command_tx()
            .send(NetCommand::DisconnectPeer {
                peer_id: disconnect_peer,
            })
            .await
            .expect("disconnect through the Core-owned NetNode");
        requests
    });
    runtime
        .handle_transfer_command(CoreCommand::SendFiles {
            target: resume_endpoint.dto_target(),
            sources: vec![resume_source.to_string_lossy().into_owned()],
        })
        .await
        .expect("start real resumable Core transfer");
    let request_before_interrupt = disconnect_after_data
        .await
        .expect("join interruption driver")
        .pop()
        .expect("initial resume-test TransferReq");
    let resume_sid = request_before_interrupt.session_id;
    let resume_sid_text = resume_sid.to_hex_string();
    let interrupted = drive_until_core_event(
        &mut runtime,
        &mut core_events,
        &mut observed_core_events,
        |event| {
            matches!(event, CoreEvent::TransferInterrupted { session_id, .. } if session_id == &resume_sid_text)
        },
    )
    .await;
    assert!(matches!(interrupted, CoreEvent::TransferInterrupted { .. }));
    assert!(
        runtime
            .storage()
            .expect("live Storage")
            .history()
            .get_session(resume_sid_text.clone())
            .await
            .expect("query interrupted history")
            .is_none()
    );

    reconnect_core(&mut runtime, resume_endpoint.peer_target()).await;
    let (reply, response) = oneshot::channel();
    runtime
        .net_handle()
        .command_tx()
        .send(NetCommand::ResumeTransfer {
            target: resume_endpoint.peer_target(),
            session_id: resume_sid,
            sources: vec![gridyard_net::api::TransferSource::File {
                path: resume_source.clone(),
            }],
            reply,
        })
        .await
        .expect("enqueue real NetNode ResumeTransfer");
    tokio::time::timeout(WAIT, response)
        .await
        .expect("resume command acknowledgement timeout")
        .expect("resume command reply dropped")
        .expect("resume command rejected");
    let resume_finished =
        collect_finished(&mut runtime, &mut core_events, 1, &mut observed_core_events).await;
    assert!(matches!(
        resume_finished.first(),
        Some(CoreEvent::TransferFinished {
            session_id,
            terminal_state,
            ..
        }) if session_id == &resume_sid_text && terminal_state == "PeerSaved"
    ));
    let resumed_requests =
        wait_for_request_count(&tap, &resume_endpoint.peer_id, before_resume_requests + 2).await;
    assert_eq!(
        resumed_requests[before_resume_requests].session_id,
        resume_sid
    );
    assert_eq!(
        resumed_requests[before_resume_requests].transfer_generation,
        1
    );
    assert_eq!(
        resumed_requests[before_resume_requests + 1].session_id,
        resume_sid
    );
    assert_eq!(
        resumed_requests[before_resume_requests + 1].transfer_generation,
        2
    );
    let receiver_responses = wait_for_response_count(
        &resume_endpoint.tap,
        &core_peer,
        before_receiver_responses + 2,
    )
    .await;
    let resumed_response = &receiver_responses[before_receiver_responses + 1];
    assert_eq!(resumed_response.session_id, resume_sid);
    assert_eq!(resumed_response.transfer_generation, 2);
    assert!(
        resumed_response
            .resume_offsets
            .iter()
            .any(|offset| offset.verified_uncompressed_offset > 0),
        "resume response must demonstrate a persisted, validated prefix"
    );
    let resumed_record = runtime
        .storage()
        .expect("live Storage")
        .history()
        .get_session(resume_sid_text)
        .await
        .expect("query resumed history")
        .expect("resumed terminal row");
    assert_eq!(resumed_record.generation, 2);
    assert_eq!(resumed_record.terminal_state, TerminalState::PeerSaved);
    assert_eq!(
        fs::read(resume_endpoint.destination.join("resume.bin")).expect("read resumed file"),
        fs::read(&resume_source).expect("read original resume source")
    );
    assert_no_staging(resume_endpoint);

    // The Portal was started and its public info/event boundary was exercised above; all real actors are explicitly joined here.
    runtime
        .shutdown()
        .await
        .expect("four-phase CoreRuntime shutdown");
    for endpoint in &mut endpoints {
        endpoint.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn oracle_6_all_four_untrusted_states_have_zero_business_side_effects() {
    for state in ["Untrusted", "Pending", "Revoked", "MismatchLocked"] {
        let root = TempDir::new();
        let core_app = root.path().join("core-app");
        let core_receive = root.path().join("core-receive");
        fs::create_dir_all(&core_receive).unwrap();
        let mut endpoint = start_endpoint(
            root.path().join("peer-app"),
            root.path().join("peer-receive"),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            format!("untrusted-{state}"),
        )
        .await;
        let (mut runtime, _handle, mut events) = CoreRuntime::start(CoreConfig {
            app_data_dir: core_app,
            device_name: "four-state-core".to_owned(),
            listen: ListenConfig { preferred_port: 0 },
            disco_bind: None,
            announced_addrs: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
            relay_host_enabled: false,
            params: Default::default(),
            receive_dir: Some(core_receive.clone()),
            auto_accept_incoming: true,
            web_portal: None,
            outbound_tap: None,
        })
        .await
        .unwrap();
        let (core_peer, core_port) = match events.recv().await.unwrap() {
            CoreEvent::Started {
                device_id,
                listen_port,
                ..
            } => (Hex64::from_hex(&device_id).unwrap(), listen_port),
            event => panic!("unexpected first event: {event:?}"),
        };
        if state != "Untrusted" {
            let trust = runtime.storage().unwrap().trust();
            trust
                .set_pin(
                    endpoint.peer_id.to_hex_string(),
                    endpoint.pubkey.to_hex_string(),
                    TrustState::Pending,
                )
                .await
                .unwrap();
            match state {
                "Revoked" => trust
                    .revoke(endpoint.peer_id.to_hex_string())
                    .await
                    .unwrap(),
                "MismatchLocked" => {
                    trust
                        .set_pin(
                            endpoint.peer_id.to_hex_string(),
                            endpoint.pubkey.to_hex_string(),
                            TrustState::Trusted,
                        )
                        .await
                        .unwrap();
                    assert!(matches!(
                        trust
                            .authorize(
                                endpoint.peer_id.to_hex_string(),
                                Hex64::from_bytes([0x5a; 32]).to_hex_string()
                            )
                            .await,
                        Err(gridyard_storage::TrustError::Mismatch)
                    ));
                }
                _ => {}
            }
        }
        let target = PeerTarget {
            peer_id: core_peer,
            addrs: vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), core_port)],
            relay: None,
        };
        let mut delivered = 0;
        if state != "MismatchLocked" {
            connect_endpoint_to_core(&mut runtime, &endpoint, target.clone()).await;
            let (reply, result) = oneshot::channel();
            endpoint
                ._handle
                .command_tx()
                .send(NetCommand::SendChat {
                    target: target.clone(),
                    body: format!("blocked-{state}"),
                    reply,
                })
                .await
                .unwrap();
            drop(result);
            wait_for_stream_kind(&endpoint.tap, &core_peer, StreamKind::Chat).await;
        } else {
            // MismatchLocked is stronger than NotPaired: real RPK authorization closes the
            // connection before any business stream can be opened. A real SendChat attempt must fail.
            let (reply, result) = oneshot::channel();
            endpoint
                ._handle
                .command_tx()
                .send(NetCommand::SendChat {
                    target: target.clone(),
                    body: "blocked-MismatchLocked".to_owned(),
                    reply,
                })
                .await
                .unwrap();
            tokio::pin!(result);
            loop {
                tokio::select! {
                    response = &mut result => {
                        assert!(response.unwrap().is_err(), "locked peer cannot send chat");
                        break;
                    }
                    event = runtime.next_net_event() => {
                        let event = event.unwrap();
                        assert!(!matches!(&event, NetEvent::ChatReceived { .. } | NetEvent::TransferOffered { .. }));
                        runtime.handle_net_event(event).await.unwrap();
                    }
                    _ = tokio::time::sleep(WAIT) => panic!("locked peer did not fail closed"),
                }
            }
            assert!(!has_stream_kind(
                &endpoint.tap,
                &core_peer,
                StreamKind::Chat
            ));
        }
        let source = root.path().join("blocked.bin");
        fs::write(&source, b"four-state-file-canary").unwrap();
        let (reply, result) = oneshot::channel();
        endpoint
            ._handle
            .command_tx()
            .send(NetCommand::SendTransfer {
                target,
                sources: vec![gridyard_net::api::TransferSource::File { path: source }],
                reply,
            })
            .await
            .unwrap();
        drop(result);
        if state != "MismatchLocked" {
            wait_for_request_count(&endpoint.tap, &core_peer, 1).await;
        }
        let observe_until = tokio::time::sleep(Duration::from_millis(100));
        tokio::pin!(observe_until);
        loop {
            tokio::select! {
                _ = &mut observe_until => break,
                event = runtime.next_net_event() => {
                    let event = event.unwrap();
                    if matches!(&event, NetEvent::ChatReceived { .. } | NetEvent::TransferOffered { .. }) {
                        delivered += 1;
                    }
                    runtime.handle_net_event(event).await.unwrap();
                }
            }
        }
        assert_eq!(delivered, 0, "{state}: zero Net business delivery");
        assert_eq!(endpoint.behavior.chat_received.load(Ordering::SeqCst), 0);
        while let Ok(event) = events.try_recv() {
            assert!(
                !matches!(
                    event,
                    CoreEvent::ChatReceived { .. }
                        | CoreEvent::TransferOffered { .. }
                        | CoreEvent::TransferItemSaved { .. }
                        | CoreEvent::TransferFinished { .. }
                ),
                "{state}: zero business notifications"
            );
        }
        assert!(
            runtime
                .storage()
                .unwrap()
                .history()
                .list_chat_messages(ChatFilter::default())
                .await
                .unwrap()
                .is_empty(),
            "{state}: zero chat history writes"
        );
        assert!(
            runtime
                .storage()
                .unwrap()
                .history()
                .list_sessions(SessionFilter::default())
                .await
                .unwrap()
                .is_empty(),
            "{state}: zero transfer history writes"
        );
        assert!(
            fs::read_dir(&core_receive).unwrap().next().is_none(),
            "{state}: no receive artifacts"
        );
        runtime.shutdown().await.unwrap();
        endpoint.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn oracle_4_receiver_items_events_history_and_disk_agree_after_sixth_failure() {
    let root = TempDir::new();
    let source_root = root.path().join("receiver-oracle-source");
    write_source_tree(&source_root);
    let core_app = root.path().join("receiver-oracle-core-app");
    let receive = root.path().join("receiver-oracle-received");
    fs::create_dir_all(&core_app).expect("create receiver Core app directory");
    fs::create_dir_all(&receive).expect("create receiver destination");
    let (core_peer, _) = probe_identity(&core_app, "receiver-oracle-core").await;
    let mut sender = start_endpoint(
        root.path().join("receiver-oracle-sender-app"),
        root.path().join("receiver-oracle-sender-received"),
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        "receiver-oracle-sender".to_owned(),
    )
    .await;
    seed_trusted_peer(&core_app, sender.peer_id, sender.pubkey).await;
    let (mut runtime, _handle, mut events) = CoreRuntime::start(CoreConfig {
        app_data_dir: core_app.clone(),
        device_name: "receiver-oracle-core".to_owned(),
        listen: ListenConfig { preferred_port: 0 },
        disco_bind: None,
        announced_addrs: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
        relay_host_enabled: false,
        params: Default::default(),
        receive_dir: Some(receive.clone()),
        auto_accept_incoming: true,
        web_portal: None,
        outbound_tap: None,
    })
    .await
    .expect("start actual receiving Core, Storage and NetNode");
    let core_port = match events.recv().await {
        Some(CoreEvent::Started { listen_port, .. }) => listen_port,
        event => panic!("expected receiving Core startup, got {event:?}"),
    };
    let target = PeerTarget {
        peer_id: core_peer,
        addrs: vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), core_port)],
        relay: None,
    };
    connect_endpoint_to_core(&mut runtime, &sender, target.clone()).await;
    let (reply, started) = oneshot::channel();
    sender
        ._handle
        .command_tx()
        .send(NetCommand::SendTransfer {
            target,
            sources: vec![gridyard_net::api::TransferSource::Directory {
                path: source_root.join("e2e-set"),
            }],
            reply,
        })
        .await
        .expect("send actual ten-file directory to receiving Core");

    let deadline = Instant::now() + WAIT;
    let mut manifest: Option<Arc<gridyard_proto::control::TransferReq>> = None;
    let mut saved_events = HashMap::new();
    let mut failure_injected = false;
    let finished = loop {
        let mut terminal = None;
        while let Ok(event) = events.try_recv() {
            match event {
                CoreEvent::TransferItemSaved {
                    session_id,
                    file_index,
                    rel_path,
                    final_name,
                } => {
                    assert!(
                        saved_events
                            .insert(file_index, (session_id, rel_path, final_name))
                            .is_none(),
                        "a receiver item may be reported saved only once"
                    );
                }
                event @ CoreEvent::TransferFinished { .. } => {
                    assert!(terminal.replace(event).is_none(), "one terminal receipt");
                }
                CoreEvent::Error { code, detail, .. } => {
                    panic!("unexpected receiving Core error {code}: {detail}");
                }
                _ => {}
            }
        }
        if let Some(terminal) = terminal {
            break terminal;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "receiver did not archive partial failure"
        );
        let event = tokio::time::timeout(remaining, runtime.next_net_event())
            .await
            .expect("receiving Core NetEvent deadline")
            .expect("receiving Core NetEvent stream stays open");
        if let NetEvent::TransferOffered { request, .. } = &event {
            assert!(manifest.replace(Arc::clone(request)).is_none());
        }
        if let NetEvent::TransferChanged {
            update: TransferUpdate::Progress { file_index: 5, .. },
        } = &event
            && !failure_injected
        {
            let sixth = manifest
                .as_ref()
                .expect("real receive manifest precedes progress")
                .files
                .iter()
                .find(|file| file.index == 5)
                .expect("sixth file in real manifest");
            let path = receive.join(&sixth.rel_path);
            // Remove the sixth file's live .part after actual progress, as in Oracle #1-#5's
            // Net receiver, but route every update through the receiving Core this time.
            assert!(
                remove_one_staging_file(path.parent().expect("sixth receive parent")),
                "must remove the live sixth staging file, not skip fault injection"
            );
            failure_injected = true;
        }
        assert!(
            runtime
                .handle_net_event(event)
                .await
                .expect("route actual receiver update through Core")
                .is_none()
        );
    };
    assert!(failure_injected);
    let CoreEvent::TransferFinished {
        session_id,
        terminal_state,
        saved,
        failed,
        incomplete,
        error_code,
        ..
    } = finished
    else {
        panic!("expected receiver terminal receipt");
    };
    assert_eq!(terminal_state, "Failed");
    assert_eq!((saved, failed, incomplete), (5, 1, 4));
    // 03 §3.2 permits a NULL item error_code, and the terminal DTO also makes it optional.
    // Check its consistency with the failed history item below rather than inventing a code.
    let sent_session = tokio::time::timeout(WAIT, started)
        .await
        .expect("sender start acknowledgement deadline")
        .expect("sender start acknowledgement remains live")
        .expect("real sender allocates the receive session");
    assert_eq!(session_id, sent_session.to_hex_string());

    let history = runtime.storage().expect("live receiving Storage").history();
    let session = history
        .get_session(session_id.clone())
        .await
        .expect("query receiving session history")
        .expect("receiver terminal session is archived");
    assert_eq!(session.peer_id, Some(sender.peer_id.to_hex_string()));
    assert_eq!(session.terminal_state, TerminalState::Failed);
    assert_eq!(
        (
            session.total_files,
            session.saved_files,
            session.failed_files
        ),
        (10, 5, 1)
    );
    let mut items = history
        .list_transfer_items(session_id.clone())
        .await
        .expect("query receiver transfer_items, not sender history");
    items.sort_by_key(|item| item.file_index);
    assert_eq!(items.len(), 10);
    let manifest = manifest.expect("actual incoming manifest");
    assert_eq!(manifest.files.len(), 10);
    assert_eq!(saved_events.len(), 5);
    let mut published = HashSet::new();
    for (index, item) in items.iter().enumerate() {
        let file_index = u32::try_from(index).expect("file index");
        let file = manifest
            .files
            .iter()
            .find(|file| file.index == file_index)
            .expect("history item matches a real incoming manifest entry");
        assert_eq!(item.session_id, session_id);
        assert_eq!(item.file_index, file_index);
        assert_eq!(item.rel_path, file.rel_path);
        assert_eq!(item.size_bytes, file.size);
        assert_eq!(
            item.item_state,
            match index {
                0..=4 => ItemState::Saved,
                5 => ItemState::Failed,
                _ => ItemState::Incomplete,
            }
        );
        if index < 5 {
            let (event_session, event_path, final_name) = saved_events
                .get(&file_index)
                .expect("each Saved receiver item has a local ItemSaved event");
            assert_eq!(event_session, &session_id);
            assert_eq!(event_path, &item.rel_path);
            assert_eq!(item.final_name.as_deref(), Some(final_name.as_str()));
            let nominal_path = receive.join(&item.rel_path);
            let final_path = nominal_path
                .parent()
                .expect("published file parent")
                .join(final_name);
            assert_eq!(
                fs::read(&final_path).expect("Saved exists at its recorded final name"),
                fs::read(source_root.join(&item.rel_path)).expect("actual source bytes")
            );
            assert!(published.insert(final_path));
            assert_eq!(item.error_code, None);
        } else {
            assert!(!saved_events.contains_key(&file_index));
            assert_eq!(item.final_name, None);
            assert!(!receive.join(&item.rel_path).exists());
            assert_eq!(
                item.error_code,
                if index == 5 { error_code.clone() } else { None }
            );
        }
    }
    fn disk_files(directory: &Path, files: &mut HashSet<PathBuf>) {
        for entry in fs::read_dir(directory).expect("enumerate receiving disk") {
            let path = entry.expect("receiving directory entry").path();
            if path.is_dir() {
                disk_files(&path, files);
            } else {
                assert!(files.insert(path));
            }
        }
    }
    let mut actual = HashSet::new();
    disk_files(&receive, &mut actual);
    assert_eq!(
        actual, published,
        "only the five archived Saved files may remain"
    );
    let metadata = core_app.join("staging/part-meta");
    if metadata.exists() {
        let mut files = HashSet::new();
        disk_files(&metadata, &mut files);
        assert!(
            files.is_empty(),
            "terminal receive leaves no staging metadata"
        );
    }
    runtime.shutdown().await.expect("join receiving Core");
    sender.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn oracle_6_to_10_core_trust_r3_relay_web_and_shutdown() {
    let root = TempDir::new();
    let core_app = root.path().join("oracle-6-10-core-app");
    let core_receive = root.path().join("oracle-6-10-core-receive");
    fs::create_dir_all(&core_app).expect("create Core app directory");
    fs::create_dir_all(&core_receive).expect("create Core receive directory");
    let (core_peer, core_pubkey) = probe_identity(&core_app, "oracle-6-10-core").await;

    let mut untrusted = start_endpoint(
        root.path().join("oracle-6-10-untrusted/app"),
        root.path().join("oracle-6-10-untrusted/received"),
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        "oracle-untrusted".to_owned(),
    )
    .await;
    let mut relay_sender = start_endpoint(
        root.path().join("oracle-6-10-relay-sender/app"),
        root.path().join("oracle-6-10-relay-sender/received"),
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        "oracle-relay-sender".to_owned(),
    )
    .await;
    let mut relay_receiver = start_endpoint(
        root.path().join("oracle-6-10-relay-receiver/app"),
        root.path().join("oracle-6-10-relay-receiver/received"),
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        "oracle-relay-receiver".to_owned(),
    )
    .await;

    // Only the two authorized relay peers are pre-pinned; the first peer must stay untrusted.
    seed_trusted_peer(&core_app, relay_sender.peer_id, relay_sender.pubkey).await;
    seed_trusted_peer(&core_app, relay_receiver.peer_id, relay_receiver.pubkey).await;
    let portal_probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("reserve portal port");
    let portal_port = portal_probe.local_addr().expect("read portal port").port();
    drop(portal_probe);
    let core_tap = Arc::new(OutboundTap::new());
    let config = CoreConfig {
        app_data_dir: core_app.clone(),
        device_name: "oracle-6-10-core".to_owned(),
        listen: ListenConfig { preferred_port: 0 },
        disco_bind: None,
        announced_addrs: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
        relay_host_enabled: true,
        params: Default::default(),
        receive_dir: Some(core_receive.clone()),
        auto_accept_incoming: false,
        web_portal: Some(WebPortalSettings {
            port: portal_port,
            host_local_name: Some("oracle-6-10-core.local".to_owned()),
        }),
        outbound_tap: Some(Arc::clone(&core_tap)),
    };
    let (mut runtime, _core_handle, mut core_events) = CoreRuntime::start(config)
        .await
        .expect("start real CoreRuntime / Storage / NetNode / Portal");
    let (started_peer, core_port) = match core_events.recv().await {
        Some(CoreEvent::Started {
            device_id,
            listen_port,
            ..
        }) => (
            Hex64::from_hex(&device_id).expect("Core peer id is valid hex"),
            listen_port,
        ),
        event => panic!("expected Core Started event, got {event:?}"),
    };
    assert_eq!(started_peer, core_peer);
    assert!(
        runtime
            .process_next_portal_event()
            .await
            .expect("route actual Portal Started event")
    );
    assert!(matches!(
        core_events.recv().await,
        Some(CoreEvent::WebPortalStarted { port, .. }) if port == portal_port
    ));

    // Oracle #6: a real peer connects without a pin; the Core gate stays fail-closed and rejects
    // an actual Chat stream before it can become a notification or a history write.
    let core_target = PeerTarget {
        peer_id: core_peer,
        addrs: vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), core_port)],
        relay: None,
    };
    let untrusted_connection =
        connect_endpoint_to_core(&mut runtime, &untrusted, core_target.clone()).await;
    assert_eq!(untrusted_connection.peer_id, core_peer);
    assert!(matches!(
        runtime
            .storage()
            .expect("live Storage")
            .trust()
            .authorize(
                untrusted.peer_id.to_hex_string(),
                untrusted.pubkey.to_hex_string()
            )
            .await,
        Err(gridyard_storage::TrustError::Required {
            detail: gridyard_storage::TrustRequiredDetail::Untrusted
        })
    ));
    let (chat_reply, chat_result) = oneshot::channel();
    untrusted
        ._handle
        .command_tx()
        .send(NetCommand::SendChat {
            target: PeerTarget {
                peer_id: core_peer,
                addrs: Vec::new(),
                relay: None,
            },
            body: "oracle-6-untrusted-chat-canary".to_owned(),
            reply: chat_reply,
        })
        .await
        .expect("send an actual pre-trust Chat attempt");
    drop(chat_result);
    wait_for_stream_kind(&untrusted.tap, &core_peer, StreamKind::Chat).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(untrusted.behavior.chat_received.load(Ordering::SeqCst), 0);
    assert!(
        runtime
            .storage()
            .expect("live Storage")
            .history()
            .list_chat_messages(ChatFilter::default())
            .await
            .expect("read untrusted chat history")
            .is_empty()
    );
    assert!(
        runtime
            .storage()
            .expect("live Storage")
            .history()
            .list_sessions(SessionFilter::default())
            .await
            .expect("read pre-trust transfer history")
            .is_empty()
    );
    assert!(
        fs::read_dir(&core_receive)
            .expect("read untouched Core receive directory")
            .next()
            .is_none()
    );
    assert!(!has_stream_kind(
        &core_tap,
        &untrusted.peer_id,
        StreamKind::Chat
    ));
    let mut unexpected_deliveries = 0usize;
    while let Ok(event) = runtime.net_events().try_recv() {
        match event {
            NetEvent::ChatReceived { reply, .. } => {
                unexpected_deliveries += 1;
                let _ = reply.send(ChatAckStatus::Delivered);
            }
            NetEvent::TransferOffered { reply, .. } => {
                unexpected_deliveries += 1;
                let _ = reply.send(TransferDecision::Reject {
                    error_code: gridyard_proto::error_code::ErrorCode::PermissionDenied,
                    reason: None,
                });
            }
            _ => {}
        }
    }
    assert_eq!(
        unexpected_deliveries, 0,
        "untrusted business events are not delivered"
    );

    // An actual TLS exporter and both raw public keys derive the displayed SAS; reporting a
    // mismatch emits SasMismatch and leaves the persistent entry Untrusted, never Trusted.
    runtime
        .handle_pairing_command(CoreCommand::StartPairing {
            target: untrusted.dto_target(),
        })
        .await
        .expect("start Core SAS pairing on the existing RPK connection");
    assert!(matches!(
        core_events.recv().await,
        Some(CoreEvent::TrustChanged { peer_id, visual_state })
            if peer_id == untrusted.peer_id.to_hex_string() && visual_state == "Pending"
    ));
    let emitted_sas = match core_events.recv().await {
        Some(CoreEvent::PairingCode { peer_id, code })
            if peer_id == untrusted.peer_id.to_hex_string() =>
        {
            code
        }
        event => panic!("expected actual Core SAS DTO, got {event:?}"),
    };
    let expected_sas = gridyard_proto::sas::derive_sas(
        untrusted_connection.sas_exporter.as_bytes(),
        core_pubkey.as_bytes(),
        untrusted.pubkey.as_bytes(),
    )
    .sas_text();
    assert_eq!(emitted_sas, expected_sas);
    assert_eq!(emitted_sas.len(), 6);
    assert!(emitted_sas.bytes().all(|byte| byte.is_ascii_digit()));
    runtime
        .handle_pairing_command(CoreCommand::ReportPairingMismatch {
            peer_id: untrusted.peer_id.to_hex_string(),
        })
        .await
        .expect("report one real SAS mismatch");
    assert!(matches!(
        core_events.recv().await,
        Some(CoreEvent::TrustChanged { peer_id, visual_state })
            if peer_id == untrusted.peer_id.to_hex_string() && visual_state == "Untrusted"
    ));
    assert!(matches!(
        core_events.recv().await,
        Some(CoreEvent::PairingFailed { code, .. }) if code == "SasMismatch"
    ));
    // A successful mismatch command must acknowledge the complete reject-frame write before
    // disconnecting. Polling here would conceal a queue-only acknowledgement followed by teardown.
    let pair_responses = control_pair_responses(&core_tap.frames_for(&untrusted.peer_id));
    assert!(pair_responses.iter().any(|response| {
        !response.accepted
            && response.error_code == Some(gridyard_proto::error_code::ErrorCode::SasMismatch)
    }));
    let untrusted_pin = runtime
        .storage()
        .expect("live Storage")
        .trust()
        .inspect()
        .await
        .expect("inspect trust pins")
        .into_iter()
        .find(|pin| pin.peer_id == untrusted.peer_id.to_hex_string())
        .expect("SAS failure leaves a trust record");
    assert_eq!(untrusted_pin.state, TrustState::Untrusted);

    // Oracle #7: route a real Net Probe through a Core DTO and assert only observed facts,
    // redacted target prefixes, unknown retention and no guessed root cause.
    runtime
        .handle_probe_command(CoreCommand::Probe {
            target: relay_sender.dto_target(),
        })
        .await
        .expect("probe reachable peer and publish R3 DTO");
    let r3 = match core_events.recv().await {
        Some(CoreEvent::DiagnosticReady { report }) => report,
        event => panic!("expected DiagnosticReady DTO, got {event:?}"),
    };
    assert!(r3.connection_established);
    assert_eq!(
        r3.selected_tier,
        gridyard_proto::control::PathTier::Tier0Direct
    );
    assert_eq!(
        r3.retention_status,
        gridyard_proto::r3::RetentionStatus::Unknown
    );
    assert!(r3.claimed_root_cause.is_null());
    assert!(!r3.guesses_allowed);
    assert!(r3.redacted);
    assert!(!r3.observed_facts.is_empty());
    assert!(
        r3.observed_facts
            .iter()
            .all(|fact| gridyard_proto::r3::is_redacted_target(&fact.target))
    );
    let r3_json = String::from_utf8(r3.to_json().expect("serialize honest R3 report"))
        .expect("R3 report is utf8 JSON");
    assert!(!r3_json.contains(&relay_sender.peer_id.to_hex_string()));
    assert!(!r3_json.contains(&relay_sender.address.to_string()));
    assert!(!r3_json.contains(&core_app.to_string_lossy().to_string()));

    // Oracle #8: the real Core node acts as a Tier-2 relay host. Relay invitations are target-local;
    // the sender rejects Chat before opening Kind=0x03, and no receiving endpoint or history sees it.
    let sender_direct = connect_core_to_endpoint(&mut runtime, &relay_sender).await;
    let receiver_direct = connect_core_to_endpoint(&mut runtime, &relay_receiver).await;
    assert_eq!(sender_direct.trust, TrustGate::TrustedMatch);
    assert_eq!(receiver_direct.trust, TrustGate::TrustedMatch);
    let (reply, host_response) = oneshot::channel();
    runtime
        .net_handle()
        .command_tx()
        .send(NetCommand::StartRelayHost { reply })
        .await
        .expect("start Core-hosted Tier-2 relay");
    let relay_info = tokio::time::timeout(WAIT, host_response)
        .await
        .expect("relay host start timed out")
        .expect("relay host reply dropped")
        .expect("relay host start rejected");
    assert!(relay_info.addr.port() > 0);
    let pairing_id = SessionId::from_bytes([0x9a; 16]);
    let (reply, invite_response) = oneshot::channel();
    runtime
        .net_handle()
        .command_tx()
        .send(NetCommand::IssueRelayInvites {
            pairing_id,
            sender: relay_sender.peer_target(),
            receiver: relay_receiver.peer_target(),
            reply,
        })
        .await
        .expect("issue two role-bound relay invitations");
    let (sender_invite, receiver_invite) = tokio::time::timeout(WAIT, invite_response)
        .await
        .expect("relay invites timed out")
        .expect("relay invite reply dropped")
        .expect("relay invite issuance failed");
    for (recipient, other) in [
        (&relay_sender, &relay_receiver),
        (&relay_receiver, &relay_sender),
    ] {
        let frames = core_tap.frames_for(&recipient.peer_id);
        assert!(frames.iter().any(|frame| {
            matches!(&frame.kind, RecordedKind::Control { msg_type, .. }
                if *msg_type == MsgType::RelayInvite.to_u16())
        }));
        for frame in &frames {
            if let RecordedKind::Control { payload, .. } = &frame.kind {
                let text = String::from_utf8_lossy(payload).to_ascii_lowercase();
                for secret in [
                    other.peer_id.to_hex_string(),
                    other.pubkey.to_hex_string(),
                    other.device_name.clone(),
                    format!("{}:{}", other.address, other.port),
                ] {
                    assert!(
                        !text.contains(&secret.to_ascii_lowercase()),
                        "relay invite leaked peer metadata"
                    );
                }
            }
        }
    }
    let (sender_reply, sender_connected) = oneshot::channel();
    let (receiver_reply, receiver_connected) = oneshot::channel();
    relay_sender
        ._handle
        .command_tx()
        .send(NetCommand::Connect {
            target: PeerTarget {
                peer_id: relay_receiver.peer_id,
                addrs: Vec::new(),
                relay: Some(sender_invite),
            },
            reply: sender_reply,
        })
        .await
        .expect("enqueue relay sender join");
    relay_receiver
        ._handle
        .command_tx()
        .send(NetCommand::JoinViaRelay {
            invite: receiver_invite,
            reply: receiver_reply,
        })
        .await
        .expect("enqueue relay receiver join");
    let (sender_info, receiver_info) = tokio::time::timeout(WAIT, async {
        let sender = sender_connected
            .await
            .expect("relay sender response dropped")
            .expect("relay sender failed");
        let receiver = receiver_connected
            .await
            .expect("relay receiver response dropped")
            .expect("relay receiver failed");
        (sender, receiver)
    })
    .await
    .expect("Tier-2 endpoint handshake timed out");
    assert_eq!(
        sender_info.path_tier,
        gridyard_proto::control::LinkTier::Tier2PeerRelay
    );
    assert_eq!(
        receiver_info.path_tier,
        gridyard_proto::control::LinkTier::Tier2PeerRelay
    );
    assert_eq!(
        endpoint_connection_info(&relay_sender, relay_receiver.peer_id)
            .await
            .path_tier,
        gridyard_proto::control::LinkTier::Tier2PeerRelay
    );
    let (reply, chat_response) = oneshot::channel();
    relay_sender
        ._handle
        .command_tx()
        .send(NetCommand::SendChat {
            target: PeerTarget {
                peer_id: relay_receiver.peer_id,
                addrs: Vec::new(),
                relay: None,
            },
            body: "oracle-8-relay-chat-canary".to_owned(),
            reply,
        })
        .await
        .expect("enqueue forbidden relay Chat");
    let chat_error = tokio::time::timeout(WAIT, chat_response)
        .await
        .expect("relay Chat response timed out")
        .expect("relay Chat response dropped")
        .expect_err("relay Chat must be rejected");
    assert_eq!(
        chat_error.code,
        gridyard_proto::error_code::ErrorCode::ChatRelayForbidden
    );
    assert!(!has_stream_kind(
        &relay_sender.tap,
        &relay_receiver.peer_id,
        StreamKind::Chat
    ));
    assert!(!has_stream_kind(
        &core_tap,
        &relay_sender.peer_id,
        StreamKind::Chat
    ));
    assert!(!has_stream_kind(
        &core_tap,
        &relay_receiver.peer_id,
        StreamKind::Chat
    ));
    assert_eq!(
        relay_receiver.behavior.chat_received.load(Ordering::SeqCst),
        0
    );
    assert!(
        runtime
            .storage()
            .expect("live Storage")
            .history()
            .list_chat_messages(ChatFilter::default())
            .await
            .expect("read relay chat history")
            .is_empty()
    );

    // Oracle #9 core boundary: an aborted Portal event creates no history; a completed public
    // PortalEvent is archived as WebRecv/PeerSaved/Saved. This does not simulate a browser request.
    runtime
        .handle_portal_event(PortalEvent::UploadAborted {
            error_code: "IoError",
            cleanup_ms: 1,
        })
        .await
        .expect("route aborted Portal upload event");
    assert!(matches!(
        core_events.recv().await,
        Some(CoreEvent::WebPortalUploadAborted { error_code }) if error_code == "IoError"
    ));
    assert!(
        runtime
            .storage()
            .expect("live Storage")
            .history()
            .list_sessions(SessionFilter::default())
            .await
            .expect("check aborted Portal upload history")
            .is_empty()
    );
    let upload_file_name = "oracle-web-recv.bin";
    let upload_bytes = b"completed portal upload boundary";
    fs::write(core_receive.join(upload_file_name), upload_bytes)
        .expect("materialize uploaded file");
    let upload_digest = ring::digest::digest(&ring::digest::SHA256, upload_bytes);
    let upload_sha256 = Hex64::from_bytes(
        upload_digest
            .as_ref()
            .try_into()
            .expect("SHA-256 digest length"),
    )
    .to_hex_string();
    runtime
        .handle_portal_event(PortalEvent::UploadCompleted {
            file_name: upload_file_name.to_owned(),
            bytes: upload_bytes.len() as u64,
            sha256_hex: upload_sha256.clone(),
        })
        .await
        .expect("route successful Portal upload event");
    assert!(matches!(
        core_events.recv().await,
        Some(CoreEvent::WebPortalUploadCompleted { file_name, bytes, sha256_hex })
            if file_name == upload_file_name && bytes == upload_bytes.len() as u64 && sha256_hex == upload_sha256
    ));
    assert_eq!(
        fs::read(core_receive.join(upload_file_name)).expect("read completed upload"),
        upload_bytes
    );
    let web_sessions = runtime
        .storage()
        .expect("live Storage")
        .history()
        .list_sessions(SessionFilter::default())
        .await
        .expect("read Web receive history");
    assert_eq!(web_sessions.len(), 1);
    let web_session = &web_sessions[0];
    let web_session_id = web_session.session_id.clone();
    assert_eq!(
        web_session.direction,
        gridyard_storage::SessionDirection::WebRecv
    );
    assert_eq!(web_session.peer_id, None);
    assert_eq!(
        web_session.transport_tier,
        gridyard_storage::TransportTier::WebPortal
    );
    assert_eq!(web_session.terminal_state, TerminalState::PeerSaved);
    assert_eq!((web_session.saved_files, web_session.failed_files), (1, 0));
    let web_items = runtime
        .storage()
        .expect("live Storage")
        .history()
        .list_transfer_items(web_session_id.clone())
        .await
        .expect("read Web receive item history");
    assert_eq!(web_items.len(), 1);
    assert_eq!(web_items[0].item_state, ItemState::Saved);
    assert_eq!(web_items[0].final_name.as_deref(), Some(upload_file_name));

    // Oracle #10: enqueue real session/item writes without awaiting their replies, then stop Core.
    // The shutdown receipt carries Storage's actual FIFO accepted/committed/checkpoint counts.
    let mut fifo_session_ids = Vec::new();
    for index in 0..12u8 {
        let session_id = SessionId::from_bytes([0x60 + index; 16]);
        let (session, items) = gridyard_core::web_recv_rows(
            &session_id,
            &format!("fifo-{index:02}.bin"),
            u64::from(index),
            10_000 + u64::from(index),
            10_001 + u64::from(index),
        )
        .expect("build valid FIFO probe rows");
        fifo_session_ids.push(session_id.to_hex_string());
        let history = runtime.storage().expect("live Storage").history();
        enqueue_history_write(history.insert_session(session)).await;
        for item in items {
            enqueue_history_write(history.upsert_transfer_item(item)).await;
        }
    }
    let shutdown = runtime.shutdown().await.expect("four-phase Core shutdown");
    assert!(shutdown.is_strictly_monotonic());
    assert!(shutdown.net_drain_duration <= Duration::from_secs(2));
    assert_eq!(shutdown.history_accepted, 26);
    assert_eq!(shutdown.history_committed, 26);
    assert_eq!(shutdown.history_failed, 0);
    assert_eq!(shutdown.history_wal_checkpoint_completed, Some(true));
    assert_eq!(shutdown.orphan_tasks, 0);
    tracing::debug!(
        stop_accept = ?shutdown.stop_accept_duration,
        net_drain = ?shutdown.net_drain_duration,
        storage_fifo_drain = ?shutdown.storage_fifo_drain_duration,
        exit_release = ?shutdown.exit_release_duration,
        history_accepted = shutdown.history_accepted,
        history_committed = shutdown.history_committed,
        history_failed = shutdown.history_failed,
        wal_checkpoint = ?shutdown.history_wal_checkpoint_completed,
        orphan_tasks = shutdown.orphan_tasks,
        "Oracle #10 actual shutdown receipt"
    );

    for endpoint in [&mut untrusted, &mut relay_sender, &mut relay_receiver] {
        endpoint.shutdown().await;
        assert_eq!(endpoint.tasks.len(), 0);
    }
    let (reopened, _) = tokio::task::spawn_blocking({
        let core_app = core_app.clone();
        move || Storage::open(&core_app)
    })
    .await
    .expect("join Storage reopen after Core shutdown")
    .expect("Core shutdown released single-instance lock");
    let persisted = reopened
        .history()
        .list_sessions(SessionFilter::default())
        .await
        .expect("read persisted FIFO rows");
    assert_eq!(persisted.len(), 13);
    let persisted_ids: HashSet<String> = persisted.into_iter().map(|row| row.session_id).collect();
    assert!(persisted_ids.contains(&web_session_id));
    for session_id in &fifo_session_ids {
        assert!(
            persisted_ids.contains(session_id),
            "FIFO session row was lost: {session_id}"
        );
        let items = reopened
            .history()
            .list_transfer_items(session_id.clone())
            .await
            .expect("read persisted FIFO item row");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].item_state, ItemState::Saved);
    }
    let reopened_drain = tokio::task::spawn_blocking(move || reopened.shutdown())
        .await
        .expect("join reopened Storage shutdown");
    assert!(!reopened_drain.history_actor_panicked);
    assert!(!reopened_drain.trust_actor_panicked);
}
