// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! Two CoreRuntime nodes + real independent server. No changes to the lockfile.
//! A loopback observation point checks both legs without decoding TLS.
#[path = "support/endpoints.rs"]
mod endpoints;
use endpoints::{Endpoint, TestDir, TestResult};
use gridyard_core::{CoreCommand, CoreEvent, dto::CoordState};
use gridyard_net::api::RelayChatState;
use gridyard_proto::error_code::ErrorCode;
use ring::{
    digest::{SHA256, digest},
    rand::{SecureRandom, SystemRandom},
};
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{Ipv4Addr, SocketAddr},
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::JoinSet,
    time::timeout,
};
#[test]
fn t028_fixture_round_trips_and_rejects_invalid_states() -> TestResult {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/core_dtos.v1_5_t028.json"))?;
    assert_eq!(fixture["schema"], "gridyard.core_dto.v1_5_t028");
    assert_eq!(fixture["u64Encoding"], "decimal-string");
    assert_eq!(CoreCommand::TAGS.len(), 38);
    assert_eq!(CoreEvent::TAGS.len(), 47);
    for entry in fixture["commands"].as_array().ok_or("commands")? {
        let json = &entry["json"];
        let command: CoreCommand = serde_json::from_value(json.clone())?;
        assert_eq!(&serde_json::to_value(&command)?, json);
        assert_eq!(command.tag(), json["type"]);
        command.validate()?;
    }
    for entry in fixture["events"].as_array().ok_or("events")? {
        let json = &entry["json"];
        let event: CoreEvent = serde_json::from_value(json.clone())?;
        assert_eq!(&serde_json::to_value(&event)?, json);
        assert_eq!(event.tag(), json["type"]);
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

const FILE: &str = "t028-private-file-marker-29ab67.bin";
const CHAT: &str = "t028-private-conversation-ccd583";
const BODY: &str = "t028-opaque-file-bytes-a1b2c3d4";
fn contains(data: &[u8], needle: &str) -> bool {
    data.windows(needle.len()).any(|w| w == needle.as_bytes())
}

// Check a rolling window (including reads straddling a marker). Never log bytes.
async fn copy(
    mut input: impl AsyncRead + Unpin,
    mut output: impl AsyncWrite + Unpin,
) -> TestResult {
    let mut data = [0; 8192];
    let mut tail = 0;
    loop {
        let n = input.read(&mut data[tail..]).await?;
        if n == 0 {
            output.shutdown().await?;
            return Ok(());
        }
        let end = tail + n;
        for marker in [FILE, CHAT, BODY] {
            assert!(!contains(&data[..end], marker));
        }
        output.write_all(&data[tail..end]).await?;
        tail = end.min(64);
        data.copy_within(end - tail..end, 0);
    }
}
async fn observe(
    listener: TcpListener,
    server: SocketAddr,
    mut stop: oneshot::Receiver<()>,
) -> TestResult {
    let mut legs = JoinSet::new();
    loop {
        tokio::select! {
            _=&mut stop=>break,
            accepted=listener.accept()=>{
                let (socket,_)=accepted?;
                let other=TcpStream::connect(server).await?;
                let (cr,cw)=socket.into_split();
                let (sr,sw)=other.into_split();
                legs.spawn(copy(cr,sw));
                legs.spawn(copy(sr,cw));
            }
        }
    }
    while let Some(result) = legs.join_next().await {
        if let Err(err) = result? {
            // Closing TLS legs may reset the peer's socket on Windows.
            if !err.downcast_ref::<std::io::Error>().is_some_and(|e| {
                matches!(
                    e.kind(),
                    std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::BrokenPipe
                        | std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::NotConnected
                )
            }) {
                return Err(err);
            }
        }
    }
    Ok(())
}

fn configure(socket: SocketAddr, token: &str) -> CoreCommand {
    CoreCommand::ConfigureCoordServer {
        enabled: true,
        addr: socket.to_string(),
        partition: "lab".into(),
        auth_token: Some(token.to_owned()),
    }
}

fn check_disk(dir: &Path, secret: &str) -> TestResult {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            check_disk(&path, secret)?;
        } else {
            assert!(!contains(&fs::read(path)?, secret));
        }
    }
    Ok(())
}

async fn assert_cached_endpoint(a: &mut Endpoint, b: &Endpoint, port: Option<u16>) -> TestResult {
    a.core.command(CoreCommand::ListKnownPeers).await?;
    let CoreEvent::KnownPeersSnapshot { peers, .. } = a
        .wait("known peers", |e| {
            matches!(e, CoreEvent::KnownPeersSnapshot { .. })
        })
        .await?
    else {
        return Err("missing snapshot".into());
    };
    let peer = peers
        .iter()
        .find(|p| p.peer_id == b.target.peer_id)
        .ok_or("missing peer")?;
    assert_eq!(peer.display_name, "b");
    assert_eq!(peer.last_tcp_port, port);
    let expected = port.map(|_| vec!["127.0.0.1"]).unwrap_or_default();
    assert_eq!(peer.last_addrs, expected);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn discovery_sas_t3_transfer_chat_reset_and_unregister() -> TestResult {
    use RelayChatState::*;
    let root = TestDir::new()?;
    let cwd = root.0.join("server");
    fs::create_dir(&cwd)?;
    let mut random = [0; 24];
    SystemRandom::new().fill(&mut random).map_err(|_| "rng")?;
    let mut token = String::new();
    gridyard_proto::json_scalar::encode_hex_into(&random, &mut token);

    // This standalone example keeps the server out of both Core and desktop dependency trees.
    let mut server = Command::new(env!("CARGO"))
        .args([
            "run",
            "--offline",
            "--locked",
            "--quiet",
            "--manifest-path",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../gridyard-server/Cargo.toml"),
            "--example",
            "t028_loopback",
        ])
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdin = server.stdin.take().ok_or("stdin")?;
    writeln!(stdin, "{token}")?;
    let mut lines = BufReader::new(server.stdout.take().ok_or("stdout")?).lines();
    let server_addr: SocketAddr = lines.next().ok_or("server failed to start")??.parse()?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let addr = listener.local_addr()?;
    let (stop, rx) = oneshot::channel();
    let observer = tokio::spawn(observe(listener, server_addr, rx));
    let mut a = Endpoint::start(&root.0, "a").await?;
    let mut b = Endpoint::start(&root.0, "b").await?;
    let direct = b.target.clone();
    // A real, nonempty loopback candidate that cannot establish RPK. Keep its
    // port reserved so a different test cannot accidentally answer it.
    let isolated = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    b.target.tcp_port = isolated.local_addr()?.port();
    let (release, released) = oneshot::channel();
    let blocked = tokio::spawn(async move {
        tokio::pin!(released);
        let mut attempts = 0;
        loop {
            tokio::select! {
                _ = &mut released => break,
                result = isolated.accept() => {
                    drop(result?);
                    attempts+=1;
                }
            }
        }
        Ok::<_, std::io::Error>(attempts)
    });
    let candidate_chat = |target: &gridyard_core::DtoTarget| CoreCommand::SendChat {
        target: target.clone(),
        body: CHAT.to_owned(),
        correlation_id: None,
    };
    // A failed command before configuration must not seed a later cache write.
    assert!(a.core.command(candidate_chat(&b.target)).await.is_err());
    a.core.command(configure(addr, "incorrect")).await?;
    a.wait("access denied", |e| {
        matches!(e,
            CoreEvent::CoordServerStatusChanged {state: CoordState::Error, error:Some(reason), ..}
            if reason == "permission_denied"
        )
    })
    .await?;
    for endpoint in [&mut a, &mut b] {
        let cmd = configure(addr, &token);
        assert!(!format!("{cmd:?}").contains(&token));
        endpoint.core.command(cmd).await?;
    }
    let discovered = |e: &CoreEvent, expected: &str| {
        matches!(e,
            CoreEvent::PeerDiscovered {peer_id,source:Some(s),..}
            if s == "directory" && peer_id == expected
        )
    };
    a.wait("directory", |e| discovered(e, &b.target.peer_id))
        .await?;
    b.wait("directory", |e| discovered(e, &a.target.peer_id))
        .await?;
    a.pair(&mut b).await?;
    a.disconnect(&mut b).await?;
    assert_cached_endpoint(&mut a, &b, None).await?;
    let file = root.0.join(FILE);
    let data = BODY.repeat(4096);
    fs::write(&file, &data)?;
    a.core
        .command(CoreCommand::SendFiles {
            target: b.target.clone(),
            sources: vec![file.to_string_lossy().into_owned()],
        })
        .await?;
    let generation = a.policy(Forbid).await?;
    assert_eq!(b.policy(Forbid).await?, generation);
    let CoreEvent::TransferOffered { session_id, .. } = b
        .wait("offer", |e| matches!(e, CoreEvent::TransferOffered { .. }))
        .await?
    else {
        return Err("offer".into());
    };
    b.core
        .command(CoreCommand::AcceptTransfer {
            session_id: session_id.clone(),
        })
        .await?;
    for endpoint in [&mut a, &mut b] {
        endpoint
            .wait("PeerSaved", |e| {
                matches!(e,
                    CoreEvent::TransferFinished { session_id:id, terminal_state, .. }
                    if id == &session_id && terminal_state == "PeerSaved"
                )
            })
            .await?;
    }
    let received = fs::read(root.0.join("b/received").join(FILE))?;
    assert_eq!(
        digest(&SHA256, &received).as_ref(),
        digest(&SHA256, data.as_bytes()).as_ref()
    );
    a.core.refresh_host_state().await?;
    a.wait("server relay", |e| {
        matches!(e,
            CoreEvent::PeerConnectionChanged { path_tier:Some(tier), connected:true, .. }
            if tier == "Tier3ServerRelay"
        )
    })
    .await?;
    assert!(
        matches!(a.core.command(b.chat(CHAT)).await,Err(e) if e.code==ErrorCode::ChatRelayForbidden)
    );
    a.core.command(b.toggle(generation, true)).await?;
    a.policy(AwaitingPeer).await?;
    b.core.command(a.toggle(generation, true)).await?;
    a.policy(Allowed).await?;
    b.policy(Allowed).await?;
    a.core.command(b.chat(CHAT)).await?;
    b.wait(
        "relayed chat",
        |e| matches!(e,CoreEvent::ChatReceived{body,..} if body==CHAT),
    )
    .await?;
    a.wait("delivered", |e| {
        matches!(e, CoreEvent::ChatDelivered { .. })
    })
    .await?;
    a.disconnect(&mut b).await?;
    assert!(
        matches!(a.core.command(b.chat(CHAT)).await,Err(e) if e.code==ErrorCode::ChatRelayForbidden)
    );
    assert_ne!(a.policy(Forbid).await?, generation);
    assert!(!a.tap.frames_for(&b.peer()?).is_empty());
    assert_cached_endpoint(&mut a, &b, None).await?;
    a.disconnect(&mut b).await?;

    // Prove that a real T0 socket is retained even after another command
    // falls back to T3, disconnects and restarts.
    a.core.command(candidate_chat(&direct)).await?;
    a.wait("direct delivered", |e| {
        matches!(e, CoreEvent::ChatDelivered { .. })
    })
    .await?;
    a.disconnect(&mut b).await?;
    assert_cached_endpoint(&mut a, &b, Some(direct.tcp_port)).await?;
    assert!(matches!(a.core.command(candidate_chat(&b.target)).await,
        Err(e) if e.code==ErrorCode::ChatRelayForbidden));
    a.policy(Forbid).await?;
    a.disconnect(&mut b).await?;
    assert_cached_endpoint(&mut a, &b, Some(direct.tcp_port)).await?;
    let _ = release.send(());
    assert!(blocked.await?? >= 4);
    a.stop().await?;
    // Startup restores the explicit public settings, never the credential.
    let mut restarted = Endpoint::start(&root.0, "a").await?;
    restarted.wait("restart requires token",|e|matches!(e,
        CoreEvent::CoordServerStatusChanged { enabled:true, state:CoordState::Error, error:Some(reason), .. }
        if reason=="permission_denied"
    )).await?;
    restarted
        .core
        .command(CoreCommand::ConfigureCoordServer {
            enabled: false,
            addr: addr.to_string(),
            partition: "lab".into(),
            auth_token: None,
        })
        .await?;
    restarted
        .wait("disabled", |e| {
            matches!(
                e,
                CoreEvent::CoordServerStatusChanged {
                    enabled: false,
                    state: CoordState::Disabled,
                    error: None,
                    ..
                }
            )
        })
        .await?;
    assert_cached_endpoint(&mut restarted, &b, Some(direct.tcp_port)).await?;
    restarted.stop().await?;
    b.stop().await?;
    drop(stdin);
    let stats: Value = serde_json::from_str(&lines.next().ok_or("no stats")??)?;
    assert!(server.wait()?.success());
    let _ = stop.send(());
    timeout(Duration::from_secs(5), observer).await???;
    assert_eq!(fs::read_dir(cwd)?.count(), 0);
    check_disk(&root.0, &token)?;
    for field in [
        "registered_peers",
        "active_partitions",
        "active_pairs",
        "pending_pairs",
        "live_connections",
    ] {
        assert_eq!(stats[field], 0);
    }
    assert!(stats["pairs_matched"].as_u64().is_some_and(|n| n >= 3));
    assert!(stats["bytes_relayed"].as_u64().is_some_and(|n| n > 0));
    Ok(())
}
