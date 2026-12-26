// SPDX-License-Identifier: MIT OR Apache-2.0
//! Shared real runtime harness for T2/T3 end-to-end tests.
use gridyard_core::{CoreCommand, CoreConfig, CoreEvent, CoreHandle, CoreRuntime, DtoTarget};
use gridyard_net::{
    NetCommand, NetHandle,
    api::RelayChatState,
    config::{EngineParams, ListenConfig},
    tap::OutboundTap,
};
use gridyard_proto::json_scalar::Hex64;
use std::{
    fs,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::mpsc, time::timeout};

pub type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub const WAIT: Duration = Duration::from_secs(10);
pub struct TestDir(pub PathBuf);
impl TestDir {
    pub fn new() -> TestResult<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "gy-relay-{}-{}-{}",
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

pub struct Endpoint {
    pub core: CoreHandle,
    pub net: NetHandle,
    pub target: DtoTarget,
    pub events: mpsc::Receiver<CoreEvent>,
    task: tokio::task::JoinHandle<Result<gridyard_core::ShutdownReport, gridyard_core::CoreError>>,
    pub tap: Arc<OutboundTap>,
}
impl Endpoint {
    pub async fn start(root: &Path, name: &str) -> TestResult<Self> {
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
    pub fn peer(&self) -> TestResult<Hex64> {
        Ok(Hex64::from_hex(&self.target.peer_id).ok_or("peer_id")?)
    }
    pub async fn wait(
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
    pub async fn pair(&mut self, other: &mut Self) -> TestResult {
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
    pub async fn disconnect(&mut self, other: &mut Self) -> TestResult {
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
    pub async fn stop(self) -> TestResult {
        self.core.command(CoreCommand::Shutdown).await?;
        let report = self.task.await??;
        assert_eq!(report.orphan_tasks, 0);
        assert!(report.is_strictly_monotonic());
        Ok(())
    }
    pub async fn policy(&mut self, expected: RelayChatState) -> TestResult<u64> {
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
    pub fn toggle(&self, conn_gen: u64, allow: bool) -> CoreCommand {
        CoreCommand::SetRelayChatPolicy {
            peer_id: self.target.peer_id.clone(),
            session_id: conn_gen,
            allow,
        }
    }
    pub fn chat(&self, body: &str) -> CoreCommand {
        let mut target = self.target.clone();
        target.addresses.clear();
        CoreCommand::SendChat {
            target,
            body: body.to_owned(),
            correlation_id: None,
        }
    }
}
