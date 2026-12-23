// SPDX-License-Identifier: MIT OR Apache-2.0
//! T-013 Wave 2 集成测试：`SetCompatPublishMode` 与 `ExportBackupSummary` 贯穿
//! `gridyard-core` ↔ `gridyard-storage` / `gridyard-net` / `gridyard-web-portal`。

#![allow(clippy::expect_used)]

use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gridyard_core::{CoreCommand, CoreConfig, CoreEvent, CoreRuntime, WebPortalSettings};
use gridyard_net::config::{EngineParams, ListenConfig};
use gridyard_proto::error_code::ErrorCode;
use gridyard_storage::{
    ChatDeliveryState, ChatDirection, ChatMessage, ChatPathTier, MaterialMode, PreferenceValue,
    SessionDirection, Storage, TerminalState, TransferSession, TransportTier,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "gy-t013-wiring-{}-{tag}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind free port");
    listener.local_addr().expect("local addr").port()
}

fn core_config(app_data_dir: PathBuf, receive_dir: PathBuf, portal_port: u16) -> CoreConfig {
    CoreConfig {
        app_data_dir,
        device_name: "T013-Lab".to_owned(),
        listen: ListenConfig { preferred_port: 0 },
        disco_bind: None,
        announced_addrs: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
        relay_host_enabled: false,
        params: EngineParams::default(),
        receive_dir: Some(receive_dir),
        auto_accept_incoming: false,
        web_portal: Some(WebPortalSettings {
            port: portal_port,
            host_local_name: Some("t013-lab".to_owned()),
        }),
        outbound_tap: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compat_publish_mode_and_backup_summary_are_wired_end_to_end() {
    let dir = TempDir::new("e2e");
    let app_dir = dir.path().join("app");
    let recv_dir = dir.path().join("recv");
    fs::create_dir_all(&app_dir).expect("mkdir app");
    fs::create_dir_all(&recv_dir).expect("mkdir recv");

    // 1. 启动 CoreRuntime：兼容发布默认关闭（fail-closed），备份摘要计数为 0 且零秘密。
    let (runtime, handle, mut events) =
        CoreRuntime::start(core_config(app_dir.clone(), recv_dir.clone(), free_port()))
            .await
            .expect("start core");
    let portal = runtime.portal_handle().expect("portal handle");
    let runner = tokio::spawn(async move { runtime.run().await });

    assert!(matches!(
        events.recv().await,
        Some(CoreEvent::Started { .. })
    ));
    assert!(!handle.compat_publish_mode());
    assert!(!portal.compat_publish_mode().await.expect("portal query"));

    let empty = handle
        .export_backup_summary()
        .await
        .expect("empty backup summary");
    assert_eq!(empty.schema_version, 1);
    assert!(empty.exclude_secrets);
    assert!(empty.requires_repairing_on_import);
    assert_eq!(empty.session_count, 0);
    assert_eq!(empty.chat_count, 0);
    assert!(!empty.preferences.compat_publish_mode);
    assert_eq!(empty.preferences.device_name, "T013-Lab");

    // 2. 显式开启与关闭兼容发布模式，核对 CoreHandle 与 PortalHandle 同步更新。
    handle
        .command(CoreCommand::SetCompatPublishMode { enabled: true })
        .await
        .expect("enable compat publish");
    assert!(handle.compat_publish_mode());
    assert!(portal.compat_publish_mode().await.expect("portal enabled"));

    let summary_on = handle
        .export_backup_summary()
        .await
        .expect("summary while enabled");
    assert!(summary_on.preferences.compat_publish_mode);

    handle
        .command(CoreCommand::SetCompatPublishMode { enabled: false })
        .await
        .expect("disable compat publish");
    assert!(!handle.compat_publish_mode());
    assert!(!portal.compat_publish_mode().await.expect("portal disabled"));

    // 3. 停机并释放 OS 单实例锁，向真实 SQLite 历史库写入会话/聊天/偏好，并模拟一条崩溃中断的兼容日志。
    handle
        .command(CoreCommand::Shutdown)
        .await
        .expect("shutdown cmd");
    let report = runner
        .await
        .expect("join core")
        .expect("core shutdown report");
    assert_eq!(report.orphan_tasks, 0);

    let app_for_seed = app_dir.clone();
    let recv_for_seed = recv_dir.clone();
    tokio::task::spawn_blocking(move || {
        let (storage, _) = Storage::open(&app_for_seed).expect("reopen storage");
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("seed rt");
        rt.block_on(async {
            let sid = "0123456789abcdef0123456789abcdef".to_owned();
            let pid = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned();
            storage
                .history()
                .insert_session(TransferSession {
                    session_id: sid,
                    peer_id: Some(pid.clone()),
                    direction: SessionDirection::Send,
                    generation: 1,
                    transport_tier: TransportTier::Direct,
                    terminal_state: TerminalState::PeerSaved,
                    total_files: 1,
                    saved_files: 1,
                    failed_files: 0,
                    created_at_ms: 1_766_200_000_000,
                    finished_at_ms: Some(1_766_200_000_500),
                })
                .await
                .expect("insert session");
            storage
                .history()
                .insert_chat_message(ChatMessage {
                    msg_id: "0123abcd-ef01-2304-5678-000000000001".to_owned(),
                    peer_id: pid,
                    direction: ChatDirection::Send,
                    path_tier: ChatPathTier::Direct,
                    delivery_state: ChatDeliveryState::Delivered,
                    body: "hello".to_owned(),
                    utc_ms: 1_766_200_001_000,
                })
                .await
                .expect("insert chat");
            storage
                .history()
                .set_preference(PreferenceValue::MaterialMode(MaterialMode::Solid))
                .await
                .expect("set pref");
        });
        let target = recv_for_seed.join("interrupted.bin");
        let part = recv_for_seed.join("interrupted.bin.part");
        fs::write(&target, b"half").expect("write target");
        fs::write(&part, b"full-part").expect("write part");
        let journal_line = serde_json::json!({
            "id": "11111111111111111111111111111111",
            "target": target,
            "part": part,
            "len": 9u64
        });
        let journal_path = app_for_seed.join("compat-publish.journal");
        fs::write(&journal_path, format!("{journal_line}\n")).expect("write journal");
        let _ = storage.shutdown();
    })
    .await
    .expect("seed task");

    // 4. 重启 CoreRuntime：验证 ① 收到 CompatPublishIncomplete 告警且绝不自动删用户文件；② export_backup_summary 读到真实 DB 计数且零秘密。
    let (runtime2, handle2, mut events2) =
        CoreRuntime::start(core_config(app_dir, recv_dir.clone(), free_port()))
            .await
            .expect("restart core");
    let runner2 = tokio::spawn(async move { runtime2.run().await });

    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(2), events2.recv())
            .await
            .expect("started"),
        Some(CoreEvent::Started { .. })
    ));
    let alert = tokio::time::timeout(Duration::from_secs(2), events2.recv())
        .await
        .expect("compat incomplete alert")
        .expect("event");
    assert!(matches!(
        alert,
        CoreEvent::Error { code, .. } if code == ErrorCode::CompatPublishIncomplete.code()
    ));
    assert!(recv_dir.join("interrupted.bin").exists());
    assert!(recv_dir.join("interrupted.bin.part").exists());
    assert!(!handle2.compat_publish_mode());

    let seeded = handle2
        .export_backup_summary()
        .await
        .expect("seeded backup summary");
    assert_eq!(seeded.session_count, 1);
    assert_eq!(seeded.chat_count, 1);
    assert_eq!(seeded.preferences.material_mode.as_deref(), Some("solid"));
    assert!(!seeded.preferences.compat_publish_mode);
    let json = serde_json::to_string(&seeded).expect("serialize");
    for forbidden in ["private_key", "trust_pins", "token", "spki", "pin"] {
        assert!(
            !json.contains(forbidden),
            "unexpected {forbidden} in {json}"
        );
    }

    handle2
        .command(CoreCommand::Shutdown)
        .await
        .expect("shutdown 2");
    let report2 = runner2
        .await
        .expect("join core 2")
        .expect("shutdown report 2");
    assert_eq!(report2.orphan_tasks, 0);
}
