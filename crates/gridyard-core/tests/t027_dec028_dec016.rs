// SPDX-License-Identifier: MIT OR Apache-2.0
//! T-027 真实回环端点、已收路径重检与 v1.4 增量契约。

use gridyard_core::{
    BroadcastStartResult, CoreCommand, CoreConfig, CoreEvent, CoreHandle, CoreRuntime, DtoTarget,
};
use gridyard_net::{
    NetCommand, NetHandle,
    api::{PeerTarget, RelayChatState},
    config::{EngineParams, ListenConfig},
    tap::OutboundTap,
};
use gridyard_proto::{
    control::{RelayInvite, RelayRole},
    error_code::ErrorCode,
    json_scalar::{Hex64, SessionId},
};
use gridyard_storage::{
    ChatFilter, ChatPathTier, ItemState, SessionDirection, Storage, TerminalState, TransferItem,
    TransferSession, TransportTier,
};
use serde_json::Value;
use std::{
    fs,
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot, watch},
    time::timeout,
};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
const WAIT: Duration = Duration::from_secs(10);
const BATCH: &str = "9876543210abcdef0123456789abcdef";

#[test]
fn t027_fixture_round_trips_and_rejects_invalid_states() -> TestResult {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/core_dtos.v1_4_t027.json"))?;
    assert_eq!(fixture["schema"], "gridyard.core_dto.v1_4_t027");
    assert_eq!(fixture["u64Encoding"], "decimal-string");
    assert_eq!(CoreCommand::TAGS.len(), 37);
    assert_eq!(CoreEvent::TAGS.len(), 46);
    for entry in fixture["commands"].as_array().ok_or("commands")? {
        let json = &entry["json"];
        let command: CoreCommand = serde_json::from_value(json.clone())?;
        assert_eq!(&serde_json::to_value(&command)?, json);
        assert_eq!(command.tag(), json["type"]);
        #[cfg(windows)]
        let command = match command {
            CoreCommand::BroadcastBatch(mut batch) => {
                batch.sources = vec![r"C:\share\report.pdf".to_owned()];
                CoreCommand::BroadcastBatch(batch)
            }
            other => other,
        };
        command.validate()?;
    }
    for entry in fixture["events"].as_array().ok_or("events")? {
        let json = &entry["json"];
        let event: CoreEvent = serde_json::from_value(json.clone())?;
        assert_eq!(&serde_json::to_value(&event)?, json);
        assert_eq!(event.tag(), json["type"]);
    }
    for (field, value) in [("session_id", "0"), ("peer_id", "bad-id")] {
        let mut policy = fixture["events"][0]["json"].clone();
        policy[field] = Value::from(value);
        assert!(serde_json::from_value::<CoreEvent>(policy).is_err());
    }
    for entry in fixture["invalid"].as_array().ok_or("invalid")? {
        let json = entry["json"].clone();
        let rejected = match (entry["kind"].as_str(), entry["stage"].as_str()) {
            (Some("command"), Some("validate")) => serde_json::from_value::<CoreCommand>(json)?
                .validate()
                .is_err(),
            (Some("command"), Some("serde")) => {
                serde_json::from_value::<CoreCommand>(json).is_err()
            }
            (Some("event"), Some("serde")) => serde_json::from_value::<CoreEvent>(json).is_err(),
            _ => false,
        };
        assert!(rejected, "{}", entry["name"]);
    }
    Ok(())
}

struct TestDir(PathBuf);
impl TestDir {
    fn new() -> TestResult<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "gy-t027-{}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Endpoint {
    core: CoreHandle,
    net: NetHandle,
    target: DtoTarget,
    events: mpsc::Receiver<CoreEvent>,
    task: tokio::task::JoinHandle<Result<gridyard_core::ShutdownReport, gridyard_core::CoreError>>,
    tap: Arc<OutboundTap>,
}
impl Endpoint {
    async fn start(root: &Path, name: &str) -> TestResult<Self> {
        let receive = root.join(name).join("received");
        fs::create_dir_all(&receive)?;
        let tap = Arc::new(OutboundTap::new());
        let (runtime, core, mut events) = CoreRuntime::start(CoreConfig {
            app_data_dir: root.join(name).join("app"),
            device_name: name.to_owned(),
            listen: ListenConfig { preferred_port: 0 },
            disco_bind: None,
            announced_addrs: vec![Ipv4Addr::LOCALHOST.into()],
            relay_host_enabled: false,
            params: EngineParams::default(),
            receive_dir: Some(receive),
            auto_accept_incoming: false,
            web_portal: None,
            outbound_tap: Some(tap.clone()),
        })
        .await?;
        let Some(CoreEvent::Started {
            device_id,
            listen_port,
            ..
        }) = events.recv().await
        else {
            return Err("missing Started".into());
        };
        let net = runtime.net_handle().clone();
        let task = tokio::spawn(runtime.run());
        Ok(Self {
            core,
            net,
            target: DtoTarget {
                peer_id: device_id,
                addresses: vec!["127.0.0.1".into()],
                tcp_port: listen_port,
            },
            events,
            task,
            tap,
        })
    }
    fn peer(&self) -> TestResult<Hex64> {
        Ok(Hex64::from_hex(&self.target.peer_id).ok_or("peer_id")?)
    }
    fn net_target(&self) -> TestResult<PeerTarget> {
        Ok(PeerTarget {
            peer_id: self.peer()?,
            addrs: vec![SocketAddr::from((
                Ipv4Addr::LOCALHOST,
                self.target.tcp_port,
            ))],
            relay: None,
        })
    }
    async fn wait(
        &mut self,
        label: &str,
        pred: impl Fn(&CoreEvent) -> bool,
    ) -> TestResult<CoreEvent> {
        timeout(WAIT, async {
            while let Some(event) = self.events.recv().await {
                if pred(&event) {
                    return Ok(event);
                }
            }
            Err(format!("closed waiting for {label}").into())
        })
        .await
        .map_err(|_| format!("timeout waiting for {label}"))?
    }
    async fn pair(&mut self, other: &mut Self) -> TestResult {
        self.core
            .command(CoreCommand::StartPairing {
                target: other.target.clone(),
            })
            .await?;
        let mut codes = Vec::new();
        for end in [&mut *self, &mut *other] {
            if let CoreEvent::PairingCode { code, .. } = end
                .wait("pairing code", |ev| {
                    matches!(ev, CoreEvent::PairingCode { .. })
                })
                .await?
            {
                codes.push(code);
            }
        }
        assert_eq!(codes[0], codes[1]);
        self.core
            .command(CoreCommand::ConfirmPairing {
                peer_id: other.target.peer_id.clone(),
            })
            .await?;
        other
            .core
            .command(CoreCommand::ConfirmPairing {
                peer_id: self.target.peer_id.clone(),
            })
            .await?;
        for end in [self, other] {
            end.wait("pairing completion", |ev| {
                matches!(ev, CoreEvent::PairingCompleted { .. })
            })
            .await?;
        }
        Ok(())
    }
    async fn disconnect(&mut self, other: &mut Self) -> TestResult {
        self.net
            .command_tx()
            .send(NetCommand::DisconnectPeer {
                peer_id: other.peer()?,
            })
            .await
            .map_err(|_| "disconnect")?;
        for end in [self, other] {
            end.wait("disconnect", |ev| {
                matches!(
                    ev,
                    CoreEvent::PeerConnectionChanged {
                        connected: false,
                        ..
                    }
                )
            })
            .await?;
        }
        Ok(())
    }
    async fn stop(self) -> TestResult {
        self.core.command(CoreCommand::Shutdown).await?;
        self.task.await??;
        Ok(())
    }
    async fn received(
        &mut self,
        category: &str,
    ) -> TestResult<Vec<gridyard_core::DtoReceivedFile>> {
        self.core
            .command(CoreCommand::ListReceivedFiles {
                query: None,
                category: category.into(),
                source: "all".into(),
                peer_id: None,
                sort: "time_desc".into(),
                before_sort_key: None,
                before_item_id: None,
                limit: 50,
            })
            .await?;
        let CoreEvent::ReceivedFilesPage { items, .. } = self
            .wait("received files", |ev| {
                matches!(ev, CoreEvent::ReceivedFilesPage { .. })
            })
            .await?
        else {
            return Err("received files".into());
        };
        Ok(items)
    }
    async fn received_presence(&mut self) -> TestResult<Vec<(u32, bool)>> {
        let mut flags: Vec<_> = self
            .received("all")
            .await?
            .into_iter()
            .map(|i| (i.file_index, i.exists_on_disk))
            .collect();
        flags.sort_unstable();
        Ok(flags)
    }
    async fn clear_missing(&mut self) -> TestResult<(Vec<String>, Vec<String>)> {
        self.core
            .command(CoreCommand::ClearMissingReceivedRecords)
            .await?;
        let CoreEvent::ReceivedRecordsRemoved {
            removed_item_ids,
            mut skipped_item_ids,
        } = self
            .wait("clear missing", |ev| {
                matches!(ev, CoreEvent::ReceivedRecordsRemoved { .. })
            })
            .await?
        else {
            return Err("clear missing".into());
        };
        skipped_item_ids.sort_unstable();
        Ok((removed_item_ids, skipped_item_ids))
    }
    async fn policy(&mut self, expected: RelayChatState) -> TestResult<u64> {
        match self
            .wait(
                "relay chat state",
                |ev| matches!(ev,CoreEvent::RelayChatPolicyChanged{state,..} if *state == expected),
            )
            .await?
        {
            CoreEvent::RelayChatPolicyChanged { session_id, .. } => Ok(session_id),
            _ => Err("policy".into()),
        }
    }
    fn toggle(&self, conn_gen: u64, allow: bool) -> CoreCommand {
        CoreCommand::SetRelayChatPolicy {
            peer_id: self.target.peer_id.clone(),
            session_id: conn_gen,
            allow,
        }
    }
    fn chat(&self, body: &str) -> CoreCommand {
        let mut target = self.target.clone();
        target.addresses.clear();
        CoreCommand::SendChat {
            target,
            body: body.to_owned(),
            correlation_id: None,
        }
    }
    async fn invites(
        &self,
        a: &Self,
        b: &Self,
        sequence: u8,
    ) -> TestResult<(RelayInvite, RelayInvite)> {
        let (reply, rx) = oneshot::channel();
        self.net
            .command_tx()
            .send(NetCommand::IssueRelayInvites {
                pairing_id: SessionId::from_bytes([sequence; 16]),
                sender: a.net_target()?,
                receiver: b.net_target()?,
                reply,
            })
            .await
            .map_err(|_| "issue invites")?;
        Ok(rx.await??)
    }
    async fn batch(
        &mut self,
        targets: Vec<DtoTarget>,
        sources: Vec<String>,
    ) -> TestResult<Vec<BroadcastStartResult>> {
        self.core
            .command(CoreCommand::broadcast_batch(
                BATCH.to_owned(),
                targets,
                sources,
            ))
            .await?;
        match self
            .wait("batch report", |ev| {
                matches!(
                    ev,
                    CoreEvent::BroadcastStartReport { .. } | CoreEvent::Error { .. }
                )
            })
            .await?
        {
            CoreEvent::BroadcastStartReport { batch_id, results } if batch_id == BATCH => {
                Ok(results)
            }
            _ => Err("unexpected batch event".into()),
        }
    }
}

fn join(invite: RelayInvite) -> CoreCommand {
    CoreCommand::JoinRelay {
        relay_addr: invite.relay_addr,
        pairing_id: invite.ticket.session_id.to_hex_string(),
        ticket_id: invite.ticket.ticket_id,
        role: match invite.ticket.role {
            RelayRole::Sender => "sender",
            RelayRole::Receiver => "receiver",
        }
        .to_owned(),
        expires_at_ms: invite.ticket.expires_at_ms,
        mac_hex: invite.ticket.mac_hex.to_hex_string(),
    }
}

async fn check_legacy_relay(
    host: &Endpoint,
    a: &mut Endpoint,
    b: &mut Endpoint,
    root: &Path,
) -> TestResult {
    let (left, right) = host.invites(a, b, 3).await?;
    gridyard_net::audit::inject(gridyard_net::audit::Fault::LegacyRelayHello);
    tokio::try_join!(a.core.command(join(left)), b.core.command(join(right)))?;
    let generation = a.policy(RelayChatState::Forbid).await?;
    assert_eq!(b.policy(RelayChatState::Forbid).await?, generation);
    let mut caps = Vec::new();
    for (sender, peer) in [(&*a, &*b), (&*b, &*a)] {
        let id = peer.peer()?;
        let previous = sender.tap.frames_for(&id);
        let hello = previous
            .iter()
            .rev()
            .filter_map(|frame| frame.payload_text())
            .filter_map(|payload| serde_json::from_str::<Value>(&payload).ok())
            .find_map(|json| json["caps_bitmask"].as_u64())
            .ok_or("missing Hello")?;
        caps.push(hello);
        assert!(matches!(
            sender.core.command(peer.toggle(generation, true)).await,
            Err(e) if e.code == ErrorCode::ChatRelayForbidden
        ));
        assert_eq!(sender.tap.frames_for(&id).len(), previous.len());
    }
    caps.sort_unstable();
    assert_eq!(caps, [3, 7]);

    // 旧端仍可接收文件请求。避免意外另开直连，目标不提供任何候选地址。
    let path = root.join("legacy.txt");
    fs::write(&path, b"file-only relay")?;
    let mut target = b.target.clone();
    target.addresses.clear();
    a.core
        .command(CoreCommand::SendFiles {
            target,
            sources: vec![path.to_string_lossy().into_owned()],
        })
        .await?;
    let CoreEvent::TransferOffered {session_id, ..} = b.wait("legacy file offer", |event| {
        matches!(event, CoreEvent::TransferOffered {root_name, ..} if root_name=="legacy.txt")
    }).await? else {
        return Err("missing legacy file offer".into());
    };
    b.core
        .command(CoreCommand::RejectTransfer {
            session_id,
            reason: None,
        })
        .await?;
    a.disconnect(b).await
}

// 测试专用的本机只读观察点，端点和中继之间双向转运字节，不接触任何解密密钥。
async fn observe_relay_leg(
    listener: TcpListener,
    relay: String,
    mut pause_reply: watch::Receiver<bool>,
) -> TestResult<Vec<u8>> {
    let (mut client, _) = listener.accept().await?;
    let mut upstream = TcpStream::connect(relay).await?;
    let (mut cr, mut cw) = client.split();
    let (mut ur, mut uw) = upstream.split();
    let mut observed = Vec::new();
    let mut buf = [0u8; 4096];
    let mut return_buf = [0u8; 4096];
    loop {
        tokio::select! {
            n=cr.read(&mut buf)=> {
                let n=n?;
                if n==0 {break}
                observed.extend_from_slice(&buf[..n]);
                uw.write_all(&buf[..n]).await?;
            }
            n=ur.read(&mut return_buf)=> {
                let n=n?;
                if n==0 {break}
                pause_reply.wait_for(|paused| !*paused).await?;
                observed.extend_from_slice(&return_buf[..n]);
                cw.write_all(&return_buf[..n]).await?;
            }
        }
    }
    Ok(observed)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn relay_requires_both_peers_and_resets_on_reconnect() -> TestResult {
    timeout(Duration::from_secs(40), async {
        use RelayChatState::*;
        let root = TestDir::new()?;
        let mut host = Endpoint::start(&root.0, "host").await?;
        let mut a = Endpoint::start(&root.0, "sender").await?;
        let mut b = Endpoint::start(&root.0, "receiver").await?;
        host.pair(&mut a).await?;
        host.pair(&mut b).await?;
        a.pair(&mut b).await?;
        a.disconnect(&mut b).await?;
        host.core.command(CoreCommand::StartRelayHost).await?;
        let (mut left, right) = host.invites(&a, &b, 1).await?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let address = listener.local_addr()?;
        let (pause, paused) = watch::channel(false);
        let observer = tokio::spawn(observe_relay_leg(listener, left.relay_addr.clone(), paused));
        left.relay_addr = address.to_string();
        tokio::try_join!(a.core.command(join(left)), b.core.command(join(right)))?;
        let generation = a.policy(Forbid).await?;
        assert_eq!(b.policy(Forbid).await?, generation);
        a.core.command(b.toggle(generation, true)).await?;
        a.policy(AwaitingPeer).await?;
        assert_eq!(
            a.core
                .command(b.chat("draft"))
                .await
                .err()
                .ok_or("one-sided authorization")?
                .code,
            ErrorCode::ChatRelayForbidden
        );
        b.core.command(a.toggle(generation, true)).await?;
        a.policy(Allowed).await?;
        b.policy(Allowed).await?;
        a.core.refresh_host_state().await?;
        assert_eq!(a.policy(Allowed).await?, generation);
        let body = "relay-private-body-abcde12345";
        a.core.command(b.chat(body)).await?;
        b.wait(
            "relayed chat",
            |event| matches!(event,CoreEvent::ChatReceived{body:text,..} if text==body),
        )
        .await?;
        a.wait("chat delivered", |event| {
            matches!(event, CoreEvent::ChatDelivered { .. })
        })
        .await?;
        b.core.command(a.toggle(generation, false)).await?;
        b.policy(Forbid).await?;
        a.policy(AwaitingPeer).await?;
        assert_eq!(
            a.core
                .command(b.chat("blocked"))
                .await
                .err()
                .ok_or("authorization survived close")?
                .code,
            ErrorCode::ChatRelayForbidden
        );
        b.core.command(a.toggle(generation, true)).await?;
        a.policy(Allowed).await?;
        b.policy(Allowed).await?;
        // 不允许先前一次授权排队的发送复用重开后的授权。
        let (reply, result) = oneshot::channel();
        a.net
            .command_tx()
            .send(NetCommand::SendChatOnConnection {
                peer_id: b.peer()?,
                conn_gen: generation,
                relay_revision: Some(2),
                body: "expired permission".to_owned(),
                reply,
            })
            .await
            .map_err(|_| "stale revision request")?;
        assert!(matches!(result.await?, Err(e) if e.code == ErrorCode::StaleGeneration));

        // 对端已收、回执仍在途时，一键关闭不能等待聊天 ACK。迟到的 ACK 不应
        // 生成已送达记录，重新打开也不能恢复这个待决回执。
        let in_flight = "relay-pending-ack-ef6a2b";
        pause.send(true)?;
        timeout(WAIT, a.core.command(b.chat(in_flight))).await??;
        b.wait("in-flight message", |ev| {
            matches!(ev,
                CoreEvent::ChatReceived { body, .. } if body == in_flight
            )
        })
        .await?;
        timeout(WAIT, a.core.command(b.toggle(generation, false))).await??;
        a.policy(Forbid).await?;
        pause.send(false)?;
        b.policy(AwaitingPeer).await?;
        assert!(matches!(
            b.core.command(a.chat("peer closed")).await,
            Err(e) if e.code == ErrorCode::ChatRelayForbidden
        ));
        a.core.command(b.toggle(generation, true)).await?;
        a.policy(Allowed).await?;
        b.policy(Allowed).await?;
        a.disconnect(&mut b).await?;
        let observed = timeout(WAIT, observer).await???;
        assert!(observed.len() > body.len());
        for plaintext in [body, in_flight] {
            assert!(
                !observed
                    .windows(plaintext.len())
                    .any(|bytes| bytes == plaintext.as_bytes())
            );
        }
        assert!(gridyard_net::audit::relay_counters().relayed_bytes > 0);
        check_legacy_relay(&host, &mut a, &mut b, &root.0).await?;
        let (left, right) = host.invites(&a, &b, 2).await?;
        tokio::try_join!(a.core.command(join(left)), b.core.command(join(right)))?;
        let next = a.policy(Forbid).await?;
        assert!(next > generation);
        assert_eq!(b.policy(Forbid).await?, next);
        assert_eq!(
            a.core
                .command(b.toggle(generation, true))
                .await
                .err()
                .ok_or("old generation")?
                .code,
            ErrorCode::StaleGeneration
        );
        assert_eq!(
            a.core
                .command(b.chat("not authorized again"))
                .await
                .err()
                .ok_or("reconnect")?
                .code,
            ErrorCode::ChatRelayForbidden
        );
        tokio::try_join!(
            a.core.command(b.toggle(next, true)),
            b.core.command(a.toggle(next, true)),
        )?;
        a.policy(Allowed).await?;
        b.policy(Allowed).await?;
        a.core
            .command(CoreCommand::RevokeTrust {
                peer_id: b.target.peer_id.clone(),
            })
            .await?;
        a.policy(Forbid).await?;
        a.stop().await?;
        b.stop().await?;
        host.stop().await?;
        for (name, expected) in [
            ("sender", vec![body]),
            ("receiver", vec![body, in_flight]),
            ("host", vec![]),
        ] {
            let (storage, _) = Storage::open(&root.0.join(name).join("app"))?;
            let history = storage
                .history()
                .list_chat_messages(ChatFilter::default())
                .await?;
            assert_eq!(history.len(), expected.len());
            for text in expected {
                assert!(
                    history
                        .iter()
                        .any(|m| m.path_tier == ChatPathTier::PeerRelay && m.body == text)
                );
            }
        }
        Ok(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn partial_batch_retries_only_unstarted_targets_and_never_discloses_batch() -> TestResult {
    timeout(Duration::from_secs(30), async {
        let root = TestDir::new()?;
        let mut sender = Endpoint::start(&root.0, "fanout").await?;
        let mut a = Endpoint::start(&root.0, "one").await?;
        let mut b = Endpoint::start(&root.0, "two").await?;
        sender.pair(&mut a).await?;
        let path = root.0.join("report.pdf");
        fs::write(&path, b"batch payload")?;
        let sources = vec![path.to_string_lossy().into_owned()];
        let targets = vec![a.target.clone(), b.target.clone()];
        let first = sender.batch(targets.clone(), sources.clone()).await?;
        assert_eq!(first.len(), 2);
        assert!(first[0].started && first[0].code.is_none());
        assert_eq!(first[0].peer_id, a.target.peer_id);
        let a_id = first[0]
            .session_id
            .clone()
            .ok_or("missing real session ID")?;
        assert!(!first[1].started && first[1].session_id.is_none());
        assert_eq!(first[1].peer_id, b.target.peer_id);
        assert_eq!(first[1].code, Some(ErrorCode::TrustRequired));
        a.wait(
            "first actual transfer",
            |ev| matches!(ev,CoreEvent::TransferOffered{session_id,..} if *session_id==a_id),
        )
        .await?;
        sender.pair(&mut b).await?;
        let retried = sender
            .batch(vec![b.target.clone()], sources.clone())
            .await?;
        assert_eq!(retried.len(), 1);
        let b_id = retried[0]
            .session_id
            .clone()
            .ok_or("missing retry session")?;
        assert_ne!(a_id, b_id);
        b.wait(
            "retried transfer",
            |ev| matches!(ev,CoreEvent::TransferOffered{session_id,..} if *session_id==b_id),
        )
        .await?;
        let duplicate = sender.batch(targets.clone(), sources.clone()).await?;
        assert_eq!(duplicate, [first[0].clone(), retried[0].clone()]);
        let altered = sender
            .core
            .command(CoreCommand::broadcast_batch(
                BATCH.to_owned(),
                targets,
                vec![root.0.join("different.pdf").to_string_lossy().into_owned()],
            ))
            .await;
        assert!(matches!(altered,Err(e) if e.code==ErrorCode::ProtocolViolation));
        for (peer, other) in [(&a, &b), (&b, &a)] {
            let payloads: Vec<_> = sender
                .tap
                .frames_for(&peer.peer()?)
                .iter()
                .filter_map(|frame| frame.payload_text())
                .collect();
            assert!(
                payloads
                    .iter()
                    .all(|text| !text.contains(BATCH) && !text.contains(&other.target.peer_id))
            );
            assert_eq!(
                payloads
                    .iter()
                    .filter(|text| text.contains("report.pdf"))
                    .count(),
                1
            );
        }
        sender.stop().await?;
        a.stop().await?;
        b.stop().await?;
        Ok(())
    })
    .await?
}

#[tokio::test]
async fn missing_source_reports_no_starts_and_does_not_guess_from_timeout() -> TestResult {
    let root = TestDir::new()?;
    let mut sender = Endpoint::start(&root.0, "batch").await?;
    let path = root.0.join("missing.txt").to_string_lossy().into_owned();
    let mut other = sender.target.clone();
    other.peer_id = "a".repeat(64);
    let result = sender
        .batch(vec![sender.target.clone(), other], vec![path])
        .await?;
    assert_eq!(result.len(), 2);
    assert!(
        result
            .iter()
            .all(|r| !r.started && r.session_id.is_none() && r.code == Some(ErrorCode::IoError))
    );
    sender.stop().await
}

#[tokio::test]
async fn received_files_match_host_checks_and_only_clear_definite_absences() -> TestResult {
    let root = TestDir::new()?;
    let app = root.0.join("inventory");
    let receive = app.join("received");
    fs::create_dir_all(receive.join("docs/replaced.txt"))?;
    let saved = receive.join("docs/edited.txt");
    fs::write(&saved, b"changed after receipt")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        fs::write(app.join("outside.txt"), b"outside")?;
        symlink(&saved, receive.join("alias.txt"))?;
        symlink(app.join("outside.txt"), receive.join("escape.txt"))?;
        symlink("missing.txt", receive.join("dangling.txt"))?;
        symlink("docs", receive.join("alias"))?;
    }
    let paths = [
        "docs/edited.txt",
        "missing.txt",
        "docs/replaced.txt",
        "docs/edited.txt/child.txt",
        #[cfg(unix)]
        "alias.txt",
        #[cfg(unix)]
        "escape.txt",
        #[cfg(unix)]
        "dangling.txt",
        #[cfg(unix)]
        "alias/edited.txt",
        #[cfg(unix)]
        "alias/missing.txt",
    ];
    let id = "1".repeat(32);
    let count = u32::try_from(paths.len())?;
    {
        let (storage, _) = Storage::open(&app.join("app"))?;
        storage
            .history()
            .insert_session(TransferSession {
                session_id: id.clone(),
                peer_id: Some("b".repeat(64)),
                direction: SessionDirection::Recv,
                generation: 1,
                transport_tier: TransportTier::Direct,
                terminal_state: TerminalState::PeerSaved,
                total_files: u64::from(count),
                saved_files: u64::from(count),
                failed_files: 0,
                created_at_ms: 1,
                finished_at_ms: Some(4),
            })
            .await?;
        for (file_index, path) in (0..count).zip(paths) {
            storage
                .history()
                .upsert_transfer_item(TransferItem {
                    session_id: id.clone(),
                    file_index,
                    rel_path: path.into(),
                    final_name: path.rsplit('/').next().map(str::to_owned),
                    size_bytes: 7,
                    blake3_root: None,
                    item_state: ItemState::Saved,
                    error_code: None,
                })
                .await?;
        }
    }
    let mut endpoint = Endpoint::start(&root.0, "inventory").await?;
    let mut expected: Vec<_> = (0..count).map(|i| (i, i == 0)).collect();
    for &(index, available) in &expected {
        let result = endpoint.core.resolve_saved_file_path(&id, index).await;
        let reveal = endpoint.core.resolve_saved_item_path(&id, index).await;
        if available {
            assert_eq!(result?, saved.canonicalize()?);
            assert_eq!(reveal?, saved.canonicalize()?);
        } else {
            assert!(matches!(result, Err(e) if e.code == ErrorCode::UnsafePath));
            assert!(matches!(reveal, Err(e) if e.code == ErrorCode::UnsafePath));
        }
    }
    assert_eq!(endpoint.received_presence().await?, expected);
    let item_id = |i| format!("{id}:{i}");
    assert_eq!(
        endpoint.clear_missing().await?,
        (vec![item_id(1)], (2..count).map(item_id).collect())
    );
    expected.retain(|&(index, _)| index != 1);
    assert_eq!(endpoint.received_presence().await?, expected);
    assert_eq!(fs::read(&saved)?, b"changed after receipt");
    assert!(receive.join("docs/replaced.txt").is_dir());
    // 无法验证接收根目录时，不能把整个接收列表当成已删除。
    fs::rename(&receive, app.join("previous"))?;
    expected[0].1 = false;
    let all_skipped = || {
        (
            Vec::new(),
            expected.iter().map(|&(i, _)| item_id(i)).collect(),
        )
    };
    assert_eq!(endpoint.received_presence().await?, expected);
    assert_eq!(endpoint.clear_missing().await?, all_skipped());
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let alternate = app.join("elsewhere/alternate");
        fs::create_dir_all(alternate.join("docs"))?;
        fs::write(alternate.join("docs/edited.txt"), b"unrelated")?;
        symlink(&alternate, &receive)?;
        assert_eq!(endpoint.received_presence().await?, expected);
        assert_eq!(endpoint.clear_missing().await?, all_skipped());
        let parent = app.join("selected");
        let selected = parent.join("alternate");
        fs::create_dir_all(&selected)?;
        endpoint
            .core
            .command(CoreCommand::SetReceiveDir {
                path: selected.to_string_lossy().into_owned(),
            })
            .await?;
        fs::rename(&parent, app.join("old-selection"))?;
        symlink(app.join("elsewhere"), parent)?;
        assert_eq!(endpoint.received_presence().await?, expected);
        assert_eq!(endpoint.clear_missing().await?, all_skipped());
    }
    endpoint.stop().await
}

#[tokio::test]
async fn real_received_directories_are_reveal_only_and_empty_files_remain_files() -> TestResult {
    let root = TestDir::new()?;
    let receive = root.0.join("collector/received");
    fs::create_dir_all(&receive)?;
    fs::write(receive.join("web-empty"), [])?;
    {
        let (storage, _) = Storage::open(&root.0.join("collector/app"))?;
        let (session, items) =
            gridyard_core::web_recv_rows(&SessionId::from_bytes([0x31; 16]), "web-empty", 0, 1, 2)?;
        storage.history().insert_session(session).await?;
        for item in items {
            storage.history().upsert_transfer_item(item).await?;
        }
    }
    let mut sender = Endpoint::start(&root.0, "origin").await?;
    let mut receiver = Endpoint::start(&root.0, "collector").await?;
    sender.pair(&mut receiver).await?;
    let source = root.0.join("bundle");
    fs::create_dir_all(source.join("empty.pdf"))?;
    fs::create_dir(source.join("empty"))?;
    fs::write(source.join("zero"), [])?;
    let batch = sender
        .batch(
            vec![receiver.target.clone()],
            vec![source.to_string_lossy().into_owned()],
        )
        .await?;
    let id = batch
        .first()
        .and_then(|row| row.session_id.clone())
        .ok_or("missing transfer")?;
    receiver
        .wait(
            "offer",
            |ev| matches!(ev, CoreEvent::TransferOffered {session_id, ..} if session_id == &id),
        )
        .await?;
    receiver
        .core
        .command(CoreCommand::AcceptTransfer {
            session_id: id.clone(),
        })
        .await?;
    let done = receiver
        .wait(
            "transfer",
            |ev| matches!(ev, CoreEvent::TransferFinished {session_id, ..} if session_id == &id),
        )
        .await?;
    assert!(
        matches!(done, CoreEvent::TransferFinished{terminal_state, saved:3, ..} if terminal_state=="PeerSaved")
    );
    let directories = receiver.received("folder").await?;
    let files = receiver.received("other").await?;
    assert_eq!(directories.len(), 2);
    assert_eq!(files.len(), 2);
    for item in directories.iter().chain(&files) {
        assert!(item.exists_on_disk);
        let path = receiver
            .core
            .resolve_saved_item_path(&item.session_id, item.file_index)
            .await?;
        let file = receiver
            .core
            .resolve_saved_file_path(&item.session_id, item.file_index)
            .await;
        if item.category == "folder" {
            assert!(path.is_dir());
            assert!(matches!(file, Err(e) if e.code == ErrorCode::UnsafePath));
        } else {
            assert!(path.is_file());
            assert_eq!(file?, path);
        }
    }
    let folder = directories
        .iter()
        .find(|i| i.file_name == "empty.pdf")
        .ok_or("folder with dot")?;
    let replaced = receive.join(&folder.rel_path);
    fs::rename(&replaced, root.0.join("old-folder"))?;
    fs::write(&replaced, b"unrelated file")?;
    assert!(
        matches!(receiver.core.resolve_saved_file_path(&id, folder.file_index).await, Err(e) if e.code == ErrorCode::UnsafePath)
    );
    assert!(
        matches!(receiver.core.resolve_saved_item_path(&id, folder.file_index).await, Err(e) if e.code == ErrorCode::UnsafePath)
    );
    let remaining = receiver.received("folder").await?;
    assert_eq!(remaining.len(), 2);
    assert!(
        remaining
            .iter()
            .all(|i| i.exists_on_disk == (i.item_id != folder.item_id))
    );
    assert_eq!(
        receiver.clear_missing().await?,
        (vec![], vec![folder.item_id.clone()])
    );
    assert_eq!(fs::read(replaced)?, b"unrelated file");
    receiver.stop().await?;
    sender.stop().await
}

#[tokio::test]
async fn saved_item_rechecks_current_root_completed_direction_and_regular_file() -> TestResult {
    let root = TestDir::new()?;
    let app = root.0.join("files");
    let receive = app.join("received");
    fs::create_dir_all(receive.join("docs"))?;
    let saved = receive.join("docs/report (1).pdf");
    fs::write(&saved, b"content")?;
    let id = |i: u32| format!("{i:032x}");
    {
        let (storage, _) = Storage::open(&app.join("app"))?;
        for (i, direction, terminal_state, item_state) in [
            (
                1,
                SessionDirection::Recv,
                TerminalState::PeerSaved,
                ItemState::Saved,
            ),
            (
                2,
                SessionDirection::WebRecv,
                TerminalState::PeerSaved,
                ItemState::Saved,
            ),
            (
                3,
                SessionDirection::Send,
                TerminalState::PeerSaved,
                ItemState::Saved,
            ),
            (
                4,
                SessionDirection::Recv,
                TerminalState::Failed,
                ItemState::Saved,
            ),
            (
                5,
                SessionDirection::Recv,
                TerminalState::Failed,
                ItemState::Failed,
            ),
        ] {
            let web = direction == SessionDirection::WebRecv;
            storage
                .history()
                .insert_session(TransferSession {
                    session_id: id(i),
                    peer_id: (!web).then(|| "b".repeat(64)),
                    direction,
                    generation: 1,
                    transport_tier: if web {
                        TransportTier::WebPortal
                    } else {
                        TransportTier::Direct
                    },
                    terminal_state,
                    total_files: 1,
                    saved_files: u64::from(item_state == ItemState::Saved),
                    failed_files: u64::from(item_state == ItemState::Failed),
                    created_at_ms: 1,
                    finished_at_ms: Some(4),
                })
                .await?;
            storage
                .history()
                .upsert_transfer_item(TransferItem {
                    session_id: id(i),
                    file_index: 0,
                    rel_path: "docs/report.pdf".into(),
                    final_name: Some("report (1).pdf".into()),
                    size_bytes: 7,
                    blake3_root: None,
                    item_state,
                    error_code: None,
                })
                .await?;
        }
    }
    let endpoint = Endpoint::start(&root.0, "files").await?;
    let core = &endpoint.core;
    for i in [1, 2] {
        assert_eq!(
            core.resolve_saved_file_path(&id(i), 0).await?,
            saved.canonicalize()?
        );
    }
    // 先前成功的核验不能跨过后续记录移除。移除只影响本条记录，文件仍在。
    core.command(CoreCommand::RemoveReceivedRecords {
        item_ids: vec![format!("{}:0", id(2))],
    })
    .await?;
    assert!(matches!(
        core.resolve_saved_file_path(&id(2), 0).await,
        Err(e) if e.code == ErrorCode::ProtocolViolation
    ));
    assert_eq!(
        core.resolve_saved_file_path(&id(1), 0).await?,
        saved.canonicalize()?
    );
    for (i, expected) in [
        (3, ErrorCode::UnsafePath),
        (4, ErrorCode::ProtocolViolation),
        (5, ErrorCode::ProtocolViolation),
    ] {
        assert!(matches!(core.resolve_saved_file_path(&id(i),0).await,Err(e) if e.code==expected));
    }
    let elsewhere = app.join("received2");
    fs::create_dir_all(&elsewhere)?;
    core.command(CoreCommand::SetReceiveDir {
        path: elsewhere.to_string_lossy().into_owned(),
    })
    .await?;
    assert!(
        matches!(core.resolve_saved_file_path(&id(1),0).await,Err(e) if e.code==ErrorCode::UnsafePath)
    );
    let relocated = app.join("relocated");
    fs::rename(&elsewhere, &relocated)?;
    assert!(matches!(
        core.resolve_saved_file_path(&id(1), 0).await,
        Err(e) if e.code == ErrorCode::PermissionDenied
    ));
    fs::rename(&relocated, &elsewhere)?;
    #[cfg(unix)]
    {
        let parent = app.join("selected");
        let alternate = app.join("alternate");
        for dir in [&parent, &alternate] {
            fs::create_dir_all(dir.join("downloads/docs"))?;
            fs::copy(&saved, dir.join("downloads/docs/report (1).pdf"))?;
        }
        let selected = parent.join("downloads");
        core.command(CoreCommand::SetReceiveDir {
            path: selected.to_string_lossy().into_owned(),
        })
        .await?;
        assert_eq!(
            core.resolve_saved_file_path(&id(1), 0).await?,
            selected.join("docs/report (1).pdf").canonicalize()?
        );
        fs::rename(&parent, app.join("formerly-selected"))?;
        std::os::unix::fs::symlink(&alternate, &parent)?;
        assert!(matches!(
            core.resolve_saved_file_path(&id(1), 0).await,
            Err(e) if e.code == ErrorCode::UnsafePath
        ));
    }
    core.command(CoreCommand::SetReceiveDir {
        path: receive.to_string_lossy().into_owned(),
    })
    .await?;
    let moved = elsewhere.join("moved.pdf");
    fs::rename(&saved, &moved)?;
    assert!(
        matches!(core.resolve_saved_file_path(&id(1),0).await,Err(e) if e.code==ErrorCode::UnsafePath)
    );
    fs::create_dir(&saved)?;
    assert!(
        matches!(core.resolve_saved_file_path(&id(1),0).await,Err(e) if e.code==ErrorCode::UnsafePath)
    );
    #[cfg(unix)]
    {
        fs::remove_dir(&saved)?;
        std::os::unix::fs::symlink(&moved, &saved)?;
        assert!(
            matches!(core.resolve_saved_file_path(&id(1),0).await,Err(e) if e.code==ErrorCode::UnsafePath)
        );
        let moved_root = app.join("moved-root");
        fs::rename(&receive, &moved_root)?;
        std::os::unix::fs::symlink(&elsewhere, &receive)?;
        fs::create_dir(elsewhere.join("docs"))?;
        fs::copy(&moved, &saved)?;
        assert!(
            matches!(core.resolve_saved_file_path(&id(1),0).await,Err(e) if e.code==ErrorCode::UnsafePath)
        );
    }
    assert_eq!(fs::read(moved)?, b"content");
    endpoint.stop().await
}
