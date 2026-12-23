// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "Oracle #4 跨进程重启集成测试在断言失败时立即报告上下文"
)]

//! Oracle #4 跨进程重启补充测试：
//! 1. 子进程 #1 作为接收端运行真实 `CoreRuntime`（SQLite + trust + NetNode），接收 10 文件目录，
//!    在第 6 个文件（index 5）出现进度后移除其 `.part` 注入失败，确认终态 `Failed (5/1/4)` 后正常停机退出；
//! 2. 子进程 #2 以全新 OS 进程重启同一 `app_data_dir` 与 `receive_dir`，从 SQLite 历史库与磁盘
//!    重建接收端 `saved` 集合，断言仅 0..=4 处于 `Saved` 且与磁盘字节一致、5 为 `Failed`、
//!    6..=9 为 `Incomplete`、无 `.part.*` 或 `part-meta` 残留。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use gridyard_core::{CoreConfig, CoreEvent, CoreRuntime};
use gridyard_net::api::{NetCommand, NetEvent, PeerTarget, TransferDecision, TransferUpdate};
use gridyard_net::config::ListenConfig;
use gridyard_net::{NetConfig, NetNode, TrustGate};
use gridyard_proto::control::{ChatAckStatus, TransferReq};
use gridyard_proto::json_scalar::Hex64;
use gridyard_storage::{ItemState, Storage, TerminalState, TrustState};
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

const WAIT: Duration = Duration::from_secs(30);
const ROLE_ENV: &str = "GY_ORACLE4_ROLE";
const ROOT_ENV: &str = "GY_ORACLE4_ROOT";
const SENDER_ID_ENV: &str = "GY_ORACLE4_SENDER_ID";
const SENDER_PK_ENV: &str = "GY_ORACLE4_SENDER_PK";

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let seq = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "gridyard-oracle4-restart-{}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create isolated oracle4 restart temp dir");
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

#[derive(Debug, Serialize, Deserialize)]
struct ReadyBeacon {
    pid: u32,
    peer_id: String,
    port: u16,
}

#[derive(Debug, Serialize, Deserialize)]
struct SavedReceipt {
    file_index: u32,
    rel_path: String,
    final_name: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Run1Result {
    pid: u32,
    session_id: String,
    sender_peer_id: String,
    error_code: Option<String>,
    saved: Vec<SavedReceipt>,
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

fn write_source_tree(root: &Path) {
    for index in 0..10u32 {
        let parent = if index < 5 { "a" } else { "b" };
        let path = root
            .join("e2e-set")
            .join(parent)
            .join(format!("f{index:02}.bin"));
        fs::create_dir_all(path.parent().expect("source parent")).expect("mkdir source");
        let length = if index == 0 || index == 5 {
            4 * 1024 * 1024
        } else {
            64 * 1024
        };
        let byte = u8::try_from(index + 41).expect("source byte");
        fs::write(path, vec![byte; length]).expect("write source file");
    }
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

fn disk_files(directory: &Path, files: &mut HashSet<PathBuf>) {
    if !directory.exists() {
        return;
    }
    for entry in fs::read_dir(directory).expect("read dir") {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            disk_files(&path, files);
        } else {
            assert!(files.insert(path));
        }
    }
}

async fn seed_trusted_peer(app_data_dir: &Path, peer_id: Hex64, pubkey: Hex64) {
    let (storage, _) = Storage::open(app_data_dir).expect("open trust store");
    let trust = storage.trust();
    trust
        .set_pin(
            peer_id.to_hex_string(),
            pubkey.to_hex_string(),
            TrustState::Pending,
        )
        .await
        .expect("seed pending");
    trust
        .set_pin(
            peer_id.to_hex_string(),
            pubkey.to_hex_string(),
            TrustState::Trusted,
        )
        .await
        .expect("seed trusted");
    let report = tokio::task::spawn_blocking(move || storage.shutdown())
        .await
        .expect("join trust shutdown");
    assert!(!report.history_actor_panicked && !report.trust_actor_panicked);
}

async fn run_receiver_child_1(root: &Path) {
    let core_app = root.join("core-app");
    let receive = root.join("receive");
    let ready_path = root.join("ready.json");
    let result_path = root.join("run1-result.json");
    fs::create_dir_all(&core_app).expect("mkdir core-app");
    fs::create_dir_all(&receive).expect("mkdir receive");

    let sender_id_hex = std::env::var(SENDER_ID_ENV).expect("sender id env");
    let sender_pk_hex = std::env::var(SENDER_PK_ENV).expect("sender pk env");
    let sender_id = Hex64::from_hex(&sender_id_hex).expect("valid sender peer id");
    let sender_pk = Hex64::from_hex(&sender_pk_hex).expect("valid sender pubkey");

    // 预置发送端为受信任对端，确保真实 TLS/RPK 与信任闸门路径走通。
    seed_trusted_peer(&core_app, sender_id, sender_pk).await;

    let (mut runtime, _handle, mut events) = CoreRuntime::start(CoreConfig {
        app_data_dir: core_app.clone(),
        device_name: "oracle4-recv-proc1".to_owned(),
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
    .expect("start receiver CoreRuntime process #1");

    let (device_id, listen_port) = match events.recv().await {
        Some(CoreEvent::Started {
            device_id,
            listen_port,
            ..
        }) => (device_id, listen_port),
        other => panic!("expected Started event, got {other:?}"),
    };

    let beacon = ReadyBeacon {
        pid: std::process::id(),
        peer_id: device_id,
        port: listen_port,
    };
    let tmp_beacon = root.join("ready.json.tmp");
    fs::write(
        &tmp_beacon,
        serde_json::to_vec(&beacon).expect("encode beacon"),
    )
    .expect("write beacon");
    fs::rename(&tmp_beacon, &ready_path).expect("publish beacon");

    let deadline = Instant::now() + WAIT;
    let mut manifest: Option<Arc<TransferReq>> = None;
    let mut saved_events: HashMap<u32, SavedReceipt> = HashMap::new();
    let mut failure_injected = false;

    let finished = loop {
        let mut terminal = None;
        while let Ok(event) = events.try_recv() {
            match event {
                CoreEvent::TransferItemSaved {
                    file_index,
                    rel_path,
                    final_name,
                    ..
                } => {
                    assert!(
                        saved_events
                            .insert(
                                file_index,
                                SavedReceipt {
                                    file_index,
                                    rel_path,
                                    final_name,
                                },
                            )
                            .is_none(),
                        "duplicate TransferItemSaved"
                    );
                }
                event @ CoreEvent::TransferFinished { .. } => {
                    assert!(terminal.replace(event).is_none(), "duplicate terminal");
                }
                CoreEvent::Error { code, detail, .. } => {
                    panic!("unexpected Core error {code}: {detail}");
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
            "timed out waiting for partial failure"
        );
        let event = tokio::time::timeout(remaining, runtime.next_net_event())
            .await
            .expect("net event timeout")
            .expect("net event stream open");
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
                .expect("manifest precedes progress")
                .files
                .iter()
                .find(|file| file.index == 5)
                .expect("sixth file");
            let path = receive.join(&sixth.rel_path);
            assert!(
                remove_one_staging_file(path.parent().expect("sixth parent")),
                "must remove live sixth .part file"
            );
            failure_injected = true;
        }
        assert!(
            runtime
                .handle_net_event(event)
                .await
                .expect("handle net event")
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
        panic!("expected TransferFinished");
    };
    assert_eq!(terminal_state, "Failed");
    assert_eq!((saved, failed, incomplete), (5, 1, 4));
    assert_eq!(saved_events.len(), 5);

    runtime.shutdown().await.expect("clean shutdown process #1");

    let mut saved_vec: Vec<SavedReceipt> = saved_events.into_values().collect();
    saved_vec.sort_by_key(|item| item.file_index);
    let result = Run1Result {
        pid: std::process::id(),
        session_id,
        sender_peer_id: sender_id_hex,
        error_code,
        saved: saved_vec,
    };
    fs::write(
        &result_path,
        serde_json::to_vec(&result).expect("encode run1 result"),
    )
    .expect("write run1 result");
}

async fn run_receiver_child_2(root: &Path) {
    let core_app = root.join("core-app");
    let receive = root.join("receive");
    let source_root = root.join("source");
    let result_path = root.join("run1-result.json");
    let run1: Run1Result =
        serde_json::from_slice(&fs::read(&result_path).expect("read run1 result"))
            .expect("decode run1 result");
    assert_ne!(
        std::process::id(),
        run1.pid,
        "restart check must run in a distinct OS process"
    );

    // 以全新进程重启 CoreRuntime，重新获取单实例锁、加载 trust_pins 与 SQLite WAL。
    let (runtime, _handle, mut events) = CoreRuntime::start(CoreConfig {
        app_data_dir: core_app.clone(),
        device_name: "oracle4-recv-proc2".to_owned(),
        listen: ListenConfig { preferred_port: 0 },
        disco_bind: None,
        announced_addrs: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
        relay_host_enabled: false,
        params: Default::default(),
        receive_dir: Some(receive.clone()),
        auto_accept_incoming: false,
        web_portal: None,
        outbound_tap: None,
    })
    .await
    .expect("restart receiver CoreRuntime process #2");
    match events.recv().await {
        Some(CoreEvent::Started {
            history_available: true,
            trust_store_state,
            receive_dir_set: true,
            ..
        }) => {
            assert_eq!(trust_store_state, "healthy");
        }
        other => panic!("unexpected restarted Started event: {other:?}"),
    }

    let history = runtime.storage().expect("restarted storage").history();
    let session = history
        .get_session(run1.session_id.clone())
        .await
        .expect("query restarted session")
        .expect("session persisted across process restart");
    assert_eq!(
        session.peer_id.as_deref(),
        Some(run1.sender_peer_id.as_str())
    );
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
        .list_transfer_items(run1.session_id.clone())
        .await
        .expect("query restarted transfer_items");
    items.sort_by_key(|item| item.file_index);
    assert_eq!(items.len(), 10);

    let run1_saved: HashMap<u32, &SavedReceipt> =
        run1.saved.iter().map(|s| (s.file_index, s)).collect();
    let mut reconstructed_saved_paths = HashSet::new();
    for (idx, item) in items.iter().enumerate() {
        let file_index = u32::try_from(idx).expect("file index");
        assert_eq!(item.file_index, file_index);
        let expected_state = match idx {
            0..=4 => ItemState::Saved,
            5 => ItemState::Failed,
            _ => ItemState::Incomplete,
        };
        assert_eq!(item.item_state, expected_state, "item {file_index} state");
        if idx < 5 {
            let receipt = run1_saved
                .get(&file_index)
                .expect("run1 receipt exists for saved item");
            assert_eq!(item.rel_path, receipt.rel_path);
            assert_eq!(
                item.final_name.as_deref(),
                Some(receipt.final_name.as_str())
            );
            assert_eq!(item.error_code, None);
            let final_path = receive
                .join(&item.rel_path)
                .parent()
                .expect("saved parent")
                .join(&receipt.final_name);
            assert_eq!(
                fs::read(&final_path).expect("saved file present on disk after restart"),
                fs::read(source_root.join(&item.rel_path)).expect("source bytes"),
                "reconstructed saved item {file_index} bytes match"
            );
            assert!(reconstructed_saved_paths.insert(final_path));
        } else {
            assert_eq!(item.final_name, None);
            assert!(!receive.join(&item.rel_path).exists());
            assert_eq!(
                item.error_code,
                if idx == 5 {
                    run1.error_code.clone()
                } else {
                    None
                }
            );
        }
    }

    let mut actual_disk = HashSet::new();
    disk_files(&receive, &mut actual_disk);
    assert_eq!(
        actual_disk, reconstructed_saved_paths,
        "after restart, disk files must equal exactly the 5 Saved items reconstructed from history"
    );

    let mut meta_leftovers = HashSet::new();
    disk_files(&core_app.join("staging/part-meta"), &mut meta_leftovers);
    assert!(
        meta_leftovers.is_empty(),
        "no staging part-meta may survive restart: {meta_leftovers:?}"
    );

    runtime.shutdown().await.expect("clean shutdown process #2");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn oracle_4_cross_process_restart_rebuilds_saved_set() {
    if let Ok(role) = std::env::var(ROLE_ENV) {
        let root = PathBuf::from(std::env::var(ROOT_ENV).expect("root env"));
        match role.as_str() {
            "receiver_run1" => {
                run_receiver_child_1(&root).await;
                return;
            }
            "receiver_restart" => {
                run_receiver_child_2(&root).await;
                return;
            }
            other => panic!("unexpected {ROLE_ENV}={other}"),
        }
    }

    let root = TempDir::new();
    let source_root = root.path().join("source");
    write_source_tree(&source_root);
    let sender_app = root.path().join("sender-app");
    fs::create_dir_all(&sender_app).expect("mkdir sender-app");

    let (mut sender_node, sender_handle, mut sender_events) =
        NetNode::start(net_config(sender_app, "oracle4-sender".to_owned()))
            .await
            .expect("start sender NetNode");
    let sender_id = sender_node.peer_id();
    let sender_pk = sender_node.local_pubkey();
    let sender_task = tokio::spawn(async move {
        while let Some(event) = sender_events.recv().await {
            match event {
                NetEvent::AuthorizePeer { reply, .. } => {
                    let _ = reply.send(TrustGate::TrustedMatch);
                }
                NetEvent::ChatReceived { reply, .. } => {
                    let _ = reply.send(ChatAckStatus::Delivered);
                }
                NetEvent::TransferOffered { reply, .. } => {
                    let _ = reply.send(TransferDecision::Reject {
                        error_code: gridyard_proto::error_code::ErrorCode::InvalidTransition,
                        reason: Some("sender_only".to_owned()),
                    });
                }
                _ => {}
            }
        }
    });

    let exe = std::env::current_exe().expect("current test executable");
    let mut child1 = Command::new(&exe)
        .arg("--exact")
        .arg("oracle_4_cross_process_restart_rebuilds_saved_set")
        .arg("--nocapture")
        .env(ROLE_ENV, "receiver_run1")
        .env(ROOT_ENV, root.path())
        .env(SENDER_ID_ENV, sender_id.to_hex_string())
        .env(SENDER_PK_ENV, sender_pk.to_hex_string())
        .spawn()
        .expect("spawn receiver child process #1");

    let ready_path = root.path().join("ready.json");
    let deadline = Instant::now() + WAIT;
    let beacon: ReadyBeacon = loop {
        if let Ok(bytes) = fs::read(&ready_path) {
            break serde_json::from_slice(&bytes).expect("decode ready beacon");
        }
        assert!(
            Instant::now() < deadline,
            "receiver process #1 did not start"
        );
        assert!(
            child1.try_wait().expect("poll child1").is_none(),
            "receiver process #1 exited prematurely"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_ne!(beacon.pid, std::process::id());

    let target = PeerTarget {
        peer_id: Hex64::from_hex(&beacon.peer_id).expect("valid receiver peer id"),
        addrs: vec![SocketAddr::new(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            beacon.port,
        )],
        relay: None,
    };
    let (conn_tx, conn_rx) = oneshot::channel();
    sender_handle
        .command_tx()
        .send(NetCommand::Connect {
            target: target.clone(),
            reply: conn_tx,
        })
        .await
        .expect("send Connect");
    tokio::time::timeout(WAIT, conn_rx)
        .await
        .expect("connect timeout")
        .expect("connect reply dropped")
        .expect("connect to child1");

    let (send_tx, send_rx) = oneshot::channel();
    sender_handle
        .command_tx()
        .send(NetCommand::SendTransfer {
            target,
            sources: vec![gridyard_net::api::TransferSource::Directory {
                path: source_root.join("e2e-set"),
            }],
            reply: send_tx,
        })
        .await
        .expect("send transfer command");
    let sent_session = tokio::time::timeout(WAIT, send_rx)
        .await
        .expect("send start timeout")
        .expect("send reply dropped")
        .expect("send started");

    // 等待子进程 #1 完整收敛并退出 OS 进程。
    let status1 = tokio::task::spawn_blocking(move || child1.wait())
        .await
        .expect("join child1 wait")
        .expect("child1 wait ok");
    assert!(status1.success(), "receiver process #1 failed: {status1}");

    let run1: Run1Result =
        serde_json::from_slice(&fs::read(root.path().join("run1-result.json")).expect("read run1"))
            .expect("decode run1");
    assert_eq!(run1.session_id, sent_session.to_hex_string());

    drop(sender_handle);
    sender_node.shutdown().await.expect("shutdown sender");
    sender_task.await.expect("join sender task");

    // 以全新 OS 进程重启接收端并校验历史库与磁盘重建的 saved 集合一致。
    let status2 = tokio::task::spawn_blocking(move || {
        Command::new(&exe)
            .arg("--exact")
            .arg("oracle_4_cross_process_restart_rebuilds_saved_set")
            .arg("--nocapture")
            .env(ROLE_ENV, "receiver_restart")
            .env(ROOT_ENV, root.path())
            .status()
    })
    .await
    .expect("join child2 wait")
    .expect("spawn/wait child2 ok");
    assert!(
        status2.success(),
        "receiver restart process #2 failed: {status2}"
    );
}
