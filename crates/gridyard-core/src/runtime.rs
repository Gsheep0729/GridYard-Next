// SPDX-License-Identifier: MIT OR Apache-2.0
//! 组合根启动边界：先启动 Storage，再启动 NetNode 与可选 Web Portal。

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use gridyard_net::NetNode;
use gridyard_net::api::{
    ConnectionInfo, NetCommand, NetEvent, NetHandle, PeerTarget, RelayHostInfo, TransferSource,
    TrustGate,
};
use gridyard_net::api::{RelayChatSnapshot, RelayChatState};
use gridyard_net::config::NetConfig;
use gridyard_proto::control::LinkTier;
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::{Hex64, SessionId};
use gridyard_proto::state_machine::TransferState;
use gridyard_storage::{
    NotificationPrivacy, OpenReport, PreferenceKey, PreferenceValue, SessionDirection, Storage,
    StorageError,
};
use gridyard_web_portal::{
    Portal, PortalConfig, PortalError, PortalEvent, PortalHandle, PortalInfo, start_portal,
};
use ring::rand::{SecureRandom, SystemRandom};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::time::{Duration, sleep};

use crate::fanout::{FanoutSession, FanoutTarget, assign_sessions, plan_fanout};
use crate::ledger::{LedgerChange, TransferLedger, rows, web_recv_rows};
use crate::pairing_actor::PairingActor;
use crate::{
    BackupSummaryDto, BackupSummaryPreferencesDto, CoreCommand, CoreConfig, CoreError, CoreEvent,
    DtoFile, DtoTarget,
};

mod batches;
use batches::{BatchLedger, BatchOutcomes, StartFailure};
mod dispatch;
mod wave2_handlers;
use wave2_handlers::{PortalChange, StopIntent};

/// Desktop-shell startup options for B7/B13 persisted preferences without altering `CoreConfig`.
#[derive(Debug, Clone, Default)]
pub struct DesktopStartOptions {
    /// An explicit GY_RECEIVE_DIR has precedence over the saved directory.
    pub receive_dir_overridden: bool,
    /// An explicit GY_DEVICE_NAME has precedence over the saved name.
    pub device_name_overridden: bool,
    /// Persist OS-assigned/fallback `listen_port` into `app_preferences.listen_port`.
    pub persist_listen_port: bool,
    /// Read `web_portal_enabled` (default `false`) and `web_portal_port` (default `8443`) on start.
    pub persist_portal_preferences: bool,
    /// Optional dev override from `GY_PORTAL_PORT` (`1024..=65535`); never auto-enables or persists.
    pub portal_port_override: Option<u16>,
    /// Process-level highest-priority force disable from `GY_DISABLE_PORTAL=1/true`.
    pub portal_disabled_by_env: bool,
    /// Optional `<host>.local` SAN passed to portal certificate creation.
    pub portal_host_local_name: Option<String>,
}

/// Core command/event channel capacity; sends wait rather than dropping commands or events.
pub const CORE_CHANNEL_CAPACITY: usize = 256;

type HostState = (String, Option<PathBuf>);

/// Non-IPC host-only queries routed through the Core actor (never enter `CoreCommand` / DTOs).
enum HostQuery {
    ResolveSavedItem {
        session_id: String,
        item_index: u32,
        require_complete_file: bool,
        reply: oneshot::Sender<Result<PathBuf, CoreError>>,
    },
    RefreshState {
        reply: oneshot::Sender<Result<HostState, CoreError>>,
    },
}

/// A command together with its explicit oneshot acknowledgement.
pub struct CoreRequest {
    command: CoreCommand,
    reply: oneshot::Sender<Result<(), CoreError>>,
    summary_reply: Option<oneshot::Sender<Result<BackupSummaryDto, CoreError>>>,
    host_query: Option<HostQuery>,
}

impl CoreRequest {
    /// Command received from the bounded core queue.
    #[must_use]
    pub const fn command(&self) -> &CoreCommand {
        &self.command
    }

    /// Complete the request and notify its caller.
    pub fn reply(self, result: Result<(), CoreError>) {
        if let Some(summary_reply) = self.summary_reply {
            let err =
                result.as_ref().err().cloned().unwrap_or_else(|| {
                    CoreError::new(ErrorCode::IoError, "backup summary missing")
                });
            let _ = summary_reply.send(Err(err));
        }
        let _ = self.reply.send(result);
    }

    /// Complete a backup-summary request with its typed payload.
    pub(super) fn reply_summary(self, result: Result<BackupSummaryDto, CoreError>) {
        let ack = result.as_ref().map(|_| ()).map_err(Clone::clone);
        if let Some(summary_reply) = self.summary_reply {
            let _ = summary_reply.send(result);
        }
        let _ = self.reply.send(ack);
    }
}

/// Bounded command sender used by the host/UI boundary.
#[derive(Clone)]
pub struct CoreHandle {
    commands: mpsc::Sender<CoreRequest>,
    compat_publish_mode: Arc<AtomicBool>,
    show_sender_and_count: Arc<AtomicBool>,
    portal_handle_slot: Arc<tokio::sync::RwLock<Option<PortalHandle>>>,
    live_receive_dir: Arc<tokio::sync::RwLock<Option<PathBuf>>>,
}

impl CoreHandle {
    /// Send a command and wait for the core actor's explicit acknowledgement.
    pub async fn command(&self, command: CoreCommand) -> Result<(), CoreError> {
        let (reply, acknowledgement) = oneshot::channel();
        self.commands
            .send(CoreRequest {
                command,
                reply,
                summary_reply: None,
                host_query: None,
            })
            .await
            .map_err(|_| CoreError::new(ErrorCode::IoError, "core command channel is closed"))?;
        acknowledgement.await.map_err(|_| {
            CoreError::new(
                ErrorCode::IoError,
                "core command acknowledgement was dropped",
            )
        })?
    }

    /// Execute `CoreCommand::ExportBackupSummary` via the Core actor and return the zero-secret summary.
    pub async fn export_backup_summary(&self) -> Result<BackupSummaryDto, CoreError> {
        let (reply, _ack) = oneshot::channel();
        let (summary_tx, summary_rx) = oneshot::channel();
        self.commands
            .send(CoreRequest {
                command: CoreCommand::ExportBackupSummary,
                reply,
                summary_reply: Some(summary_tx),
                host_query: None,
            })
            .await
            .map_err(|_| CoreError::new(ErrorCode::IoError, "core command channel is closed"))?;
        summary_rx.await.map_err(|_| {
            CoreError::new(
                ErrorCode::IoError,
                "backup summary acknowledgement was dropped",
            )
        })?
    }

    /// Read the authoritative compat-publish mode switch owned by `CoreRuntime` (default `false`).
    #[must_use]
    pub fn compat_publish_mode(&self) -> bool {
        self.compat_publish_mode.load(Ordering::SeqCst)
    }

    /// Read the live optional web-portal handle (updated dynamically on B7 `start`/`stop`).
    pub async fn portal_handle(&self) -> Option<PortalHandle> {
        self.portal_handle_slot.read().await.clone()
    }

    /// Read the authoritative currently effective `receive_dir` (updated on `SetReceiveDir`).
    pub async fn receive_dir(&self) -> Option<PathBuf> {
        self.live_receive_dir.read().await.clone()
    }

    /// Non-IPC B16 helper: resolve a saved received item strictly inside the live `receive_dir`.
    pub async fn resolve_saved_item_path(
        &self,
        session_id: &str,
        item_index: u32,
    ) -> Result<PathBuf, CoreError> {
        self.resolve_saved_item(session_id, item_index, false).await
    }

    /// DEC-028a: reauthorize a single completed regular file for the desktop host.
    pub async fn resolve_saved_file_path(
        &self,
        session_id: &str,
        item_index: u32,
    ) -> Result<PathBuf, CoreError> {
        self.resolve_saved_item(session_id, item_index, true).await
    }

    async fn resolve_saved_item(
        &self,
        session_id: &str,
        item_index: u32,
        require_complete_file: bool,
    ) -> Result<PathBuf, CoreError> {
        let (reply, _ack) = oneshot::channel();
        let (q_tx, q_rx) = oneshot::channel();
        self.commands
            .send(CoreRequest {
                command: CoreCommand::GetPreferences,
                reply,
                summary_reply: None,
                host_query: Some(HostQuery::ResolveSavedItem {
                    require_complete_file,
                    session_id: session_id.to_owned(),
                    item_index,
                    reply: q_tx,
                }),
            })
            .await
            .map_err(|_| CoreError::new(ErrorCode::IoError, "core command channel is closed"))?;
        q_rx.await.map_err(|_| {
            CoreError::new(
                ErrorCode::IoError,
                "resolve saved item acknowledgement dropped",
            )
        })?
    }

    /// Non-IPC B16 helper: canonicalize the live `receive_dir` if it exists and is a directory.
    pub async fn resolve_receive_dir_for_open(&self) -> Result<PathBuf, CoreError> {
        let root = self
            .live_receive_dir
            .read()
            .await
            .clone()
            .ok_or_else(|| CoreError::new(ErrorCode::PermissionDenied, "receive_dir unset"))?;
        let canonical = std::fs::canonicalize(&root)
            .map_err(|_| CoreError::new(ErrorCode::PermissionDenied, "receive_dir unavailable"))?;
        if !canonical.is_dir() {
            return Err(CoreError::new(
                ErrorCode::PermissionDenied,
                "receive_dir unavailable",
            ));
        }
        Ok(canonical)
    }

    /// Non-IPC snapshot requested *after* the host subscribes to events.
    /// Re-publish live startup, discovery, listener and connection status, never old trust or invitations.
    pub async fn refresh_host_state(&self) -> Result<(String, Option<PathBuf>), CoreError> {
        let (reply, _ack) = oneshot::channel();
        let (q_tx, q_rx) = oneshot::channel();
        self.commands
            .send(CoreRequest {
                command: CoreCommand::GetPreferences,
                reply,
                summary_reply: None,
                host_query: Some(HostQuery::RefreshState { reply: q_tx }),
            })
            .await
            .map_err(|_| CoreError::new(ErrorCode::IoError, "core command channel is closed"))?;
        q_rx.await.map_err(|_| {
            CoreError::new(ErrorCode::IoError, "host snapshot acknowledgement dropped")
        })?
    }

    /// B15: the event consumer must never wait for the producer to run another command.
    #[must_use]
    pub fn notification_privacy(&self) -> NotificationPrivacy {
        if !self.commands.is_closed() && self.show_sender_and_count.load(Ordering::Acquire) {
            NotificationPrivacy::ShowSenderAndCount
        } else {
            NotificationPrivacy::HideContent
        }
    }
}

/// Started backend components and the bounded command/event boundary.
///
/// `run` owns the unified command, network, portal, and pairing-timeout dispatcher. The
/// `next_command` and `handle_*` methods remain available to hosts that drive individual inputs.
pub struct CoreRuntime {
    pub(super) storage: Option<Storage>,
    open_report: OpenReport,
    history_warning_sent: bool,
    desktop: bool,
    pub(super) net: Option<NetNode>,
    pub(super) net_handle: NetHandle,
    net_events: mpsc::Receiver<NetEvent>,
    pairing: PairingActor,
    last_reported_tiers: HashMap<Hex64, LinkTier>,
    relay_policies: HashMap<Hex64, RelayChatSnapshot>,
    // Public address and ticket-time reference only. The listener has no ticket TTL.
    relay_host: Option<RelayHostInfo>,
    relay_change_pending: bool,
    disco_inquiry_port: u16,
    known_target_hints: HashMap<Hex64, (Vec<String>, u16)>,
    ledger: TransferLedger,
    batches: HashMap<String, BatchLedger>,
    receive_dir: Option<PathBuf>,
    // Bind the host's read-only path grant to the directory selected at startup or by the user.
    receive_dir_anchor: Option<PathBuf>,
    device_name: String,
    compat_publish_mode: Arc<AtomicBool>,
    show_sender_and_count: Arc<AtomicBool>,
    auto_accept_incoming: bool,
    incoming_decisions: HashMap<SessionId, oneshot::Sender<gridyard_net::TransferDecision>>,
    outgoing_sources: HashMap<SessionId, (PeerTarget, Vec<TransferSource>)>,
    pending_chats: HashMap<String, gridyard_storage::ChatMessage>,
    shutdown_requested: bool,
    last_viewed_ms: HashMap<Hex64, u64>,
    portal_port_override: Option<u16>,
    portal_disabled_by_env: bool,
    portal_host_local_name: Option<String>,
    announced_addrs: Vec<IpAddr>,
    portal_handle_slot: Arc<tokio::sync::RwLock<Option<PortalHandle>>>,
    live_receive_dir: Arc<tokio::sync::RwLock<Option<PathBuf>>>,
    pub(super) portal: Option<Portal>,
    pub(super) commands: mpsc::Receiver<CoreRequest>,
    events: mpsc::Sender<CoreEvent>,
}

impl CoreRuntime {
    /// Start Storage, then NetNode, then the optional Portal. Failed later startup explicitly
    /// stops and joins the already-started components before returning an error.
    pub async fn start(
        config: CoreConfig,
    ) -> Result<(Self, CoreHandle, mpsc::Receiver<CoreEvent>), CoreError> {
        Self::start_inner(config, DesktopStartOptions::default(), false).await
    }

    /// Start Core with persistent `app_preferences.listen_port` binding/fallback/write-back
    /// (B13). Used by desktop shell so ports stay stable across restarts while keeping
    /// `CoreRuntime::start` free of implicit preference writes.
    pub async fn start_with_persisted_listen_port(
        config: CoreConfig,
    ) -> Result<(Self, CoreHandle, mpsc::Receiver<CoreEvent>), CoreError> {
        Self::start_inner(
            config,
            DesktopStartOptions {
                persist_listen_port: true,
                ..DesktopStartOptions::default()
            },
            false,
        )
        .await
    }

    /// Start Core for the desktop shell with persisted `listen_port`, `web_portal_enabled`,
    /// `web_portal_port`, and explicit env overrides (`GY_PORTAL_PORT`, `GY_DISABLE_PORTAL`).
    pub async fn start_desktop(
        config: CoreConfig,
        options: DesktopStartOptions,
    ) -> Result<(Self, CoreHandle, mpsc::Receiver<CoreEvent>), CoreError> {
        Self::start_inner(config, options, true).await
    }

    async fn start_inner(
        mut config: CoreConfig,
        options: DesktopStartOptions,
        desktop: bool,
    ) -> Result<(Self, CoreHandle, mpsc::Receiver<CoreEvent>), CoreError> {
        let persist_listen_port = options.persist_listen_port;
        if config.web_portal.is_some() && config.receive_dir.is_none() {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "web portal requires a configured receive directory",
            ));
        }

        let (command_tx, commands) = mpsc::channel(CORE_CHANNEL_CAPACITY);
        let (events, event_rx) = mpsc::channel(CORE_CHANNEL_CAPACITY);

        // Storage::open internally acquires the single-instance lock before trust/history/logs.
        let app_data_dir = config.app_data_dir.clone();
        let (storage, open_report) =
            tokio::task::spawn_blocking(move || Storage::open(&app_data_dir))
                .await
                .map_err(|_| CoreError::new(ErrorCode::IoError, "storage startup task failed"))?
                .map_err(storage_error)?;

        let resume_limits = if desktop {
            Some(restore_desktop_preferences(&mut config, &options, storage.history()).await)
        } else {
            None
        };
        let show_sender_and_count = Arc::new(AtomicBool::new(matches!(
            storage
                .history()
                .get_preference(PreferenceKey::NotificationPrivacy)
                .await,
            Ok(Some(PreferenceValue::NotificationPrivacy(
                NotificationPrivacy::ShowSenderAndCount
            )))
        )));

        let saved_listen_port = if persist_listen_port
            && config.listen.preferred_port == 0
            && storage.history().is_available()
        {
            match storage
                .history()
                .get_preference(gridyard_storage::PreferenceKey::ListenPort)
                .await
            {
                Ok(Some(gridyard_storage::PreferenceValue::ListenPort(port))) => Some(port),
                _ => None,
            }
        } else {
            None
        };
        let effective_listen = match saved_listen_port {
            Some(port) => gridyard_net::config::ListenConfig {
                preferred_port: port,
            },
            None => config.listen,
        };
        let net_config = NetConfig {
            app_data_dir: storage.app_data_dir().to_path_buf(),
            device_name: config.device_name.clone(),
            listen: effective_listen,
            disco_bind: config.disco_bind,
            announced_addrs: config.announced_addrs.clone(),
            relay_host_enabled: config.relay_host_enabled,
            params: config.params,
            outbound_tap: config.outbound_tap.clone(),
        };
        let start_net = async |config| match resume_limits {
            Some((quota, ttl_ms)) => NetNode::start_with_resume_limits(config, quota, ttl_ms).await,
            None => NetNode::start(config).await,
        };
        let started_net = match start_net(net_config.clone()).await {
            Ok(started) => Ok(started),
            Err(error)
                if saved_listen_port.is_some() && error.detail == "listen_candidates_exhausted" =>
            {
                let mut fallback = net_config;
                fallback.listen = gridyard_net::config::ListenConfig { preferred_port: 0 };
                start_net(fallback).await
            }
            Err(error) => Err(error),
        };
        let (net, net_handle, net_events) = match started_net {
            Ok(started) => started,
            Err(error) => {
                let original = net_error(error);
                return Err(rollback_storage(storage, original).await);
            }
        };
        let actual_listen_port = net.local_addr().port();
        if persist_listen_port
            && config.listen.preferred_port == 0
            && actual_listen_port >= gridyard_storage::MIN_LISTEN_PORT
            && saved_listen_port != Some(actual_listen_port)
            && storage.history().is_available()
            && !storage.history().is_read_only()
            && let Err(error) = storage
                .history()
                .set_preference(gridyard_storage::PreferenceValue::ListenPort(
                    actual_listen_port,
                ))
                .await
        {
            tracing::warn!(
                target: "gridyard_core::history",
                code = error.code(),
                "failed to persist stable listen_port preference"
            );
        }
        let disco_inquiry_port = config
            .disco_bind
            .map(|addr| addr.port())
            .filter(|&port| port != 0)
            .unwrap_or(gridyard_net::config::DEFAULT_DISCO_PORT);
        let pairing = PairingActor::new(net.peer_id(), net.local_pubkey());

        let effective_portal_settings = if options.persist_portal_preferences {
            if options.portal_disabled_by_env || config.receive_dir.is_none() {
                None
            } else {
                let enabled = if storage.history().is_available() {
                    matches!(
                        storage
                            .history()
                            .get_preference(gridyard_storage::PreferenceKey::WebPortalEnabled)
                            .await,
                        Ok(Some(gridyard_storage::PreferenceValue::WebPortalEnabled(
                            true
                        )))
                    )
                } else {
                    false
                };
                if enabled {
                    let saved_port = if storage.history().is_available() {
                        match storage
                            .history()
                            .get_preference(gridyard_storage::PreferenceKey::WebPortalPort)
                            .await
                        {
                            Ok(Some(gridyard_storage::PreferenceValue::WebPortalPort(p))) => {
                                Some(p)
                            }
                            _ => None,
                        }
                    } else {
                        None
                    }
                    .unwrap_or(gridyard_storage::DEFAULT_WEB_PORTAL_PORT);
                    Some(crate::WebPortalSettings {
                        port: options.portal_port_override.unwrap_or(saved_port),
                        host_local_name: options.portal_host_local_name.clone(),
                    })
                } else {
                    None
                }
            }
        } else {
            config.web_portal.clone()
        };

        let portal = if let Some(settings) = &effective_portal_settings {
            let Some(receive_dir) = config.receive_dir.as_ref() else {
                let original = CoreError::new(
                    ErrorCode::ProtocolViolation,
                    "web portal requires a configured receive directory",
                );
                let cleanup = rollback_net(net, net_handle).await;
                return Err(rollback_storage_after_error(storage, original, cleanup).await);
            };
            let compat_listen_port = if settings.port == 8080 { 0 } else { 8080 };
            let portal_config = PortalConfig {
                app_data_dir: storage.app_data_dir().to_path_buf(),
                listen_port: settings.port,
                bind_ip: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
                receive_dir: receive_dir.clone(),
                allowed_hosts: Vec::new(),
                lan_addrs: config.announced_addrs.clone(),
                host_local_name: settings.host_local_name.clone(),
                compat_listen_port,
            };
            match start_portal(portal_config).await {
                Ok(portal) => Some(portal),
                Err(error) => {
                    let original = portal_error(error);
                    let cleanup = rollback_net(net, net_handle).await;
                    return Err(rollback_storage_after_error(storage, original, cleanup).await);
                }
            }
        } else {
            None
        };

        let [started, discovery] = host_events(
            &net,
            matches!(open_report.trust, gridyard_storage::TrustStatus::Healthy),
            !open_report.history.is_read_only(),
            config.receive_dir.is_some(),
        );
        let _ = events.send(started).await;
        if config.disco_bind.is_some() {
            let _ = events.send(discovery).await;
        }
        if open_report.compat_journal_scan_failed {
            let _ = events
                .send(CoreEvent::Error {
                    code: ErrorCode::CompatPublishIncomplete.code().to_owned(),
                    detail:
                        "compat publish journal scan failed; verify app data directory manually"
                            .to_owned(),
                    session_id: None,
                })
                .await;
        }
        if !open_report.interrupted_compat_publishes.is_empty() {
            let count = open_report.interrupted_compat_publishes.len();
            let _ = events
                .send(CoreEvent::Error {
                    code: ErrorCode::CompatPublishIncomplete.code().to_owned(),
                    detail: format!(
                        "detected {count} interrupted compat publish item(s); user files were NOT deleted"
                    ),
                    session_id: None,
                })
                .await;
        }
        let compat_publish_mode = Arc::new(AtomicBool::new(false));
        let portal_handle_slot = Arc::new(tokio::sync::RwLock::new(
            portal.as_ref().map(Portal::handle),
        ));
        let live_receive_dir = Arc::new(tokio::sync::RwLock::new(config.receive_dir.clone()));
        let receive_dir_anchor = match config.receive_dir.as_deref() {
            Some(dir) => tokio::fs::canonicalize(dir).await.ok(),
            None => None,
        };

        Ok((
            Self {
                storage: Some(storage),
                open_report,
                history_warning_sent: false,
                desktop,
                net: Some(net),
                net_handle,
                net_events,
                pairing,
                last_reported_tiers: HashMap::new(),
                relay_policies: HashMap::new(),
                relay_host: None,
                relay_change_pending: false,
                disco_inquiry_port,
                known_target_hints: HashMap::new(),
                ledger: TransferLedger::new(),
                batches: HashMap::new(),
                receive_dir: config.receive_dir,
                receive_dir_anchor,
                device_name: config.device_name,
                compat_publish_mode: Arc::clone(&compat_publish_mode),
                show_sender_and_count: Arc::clone(&show_sender_and_count),
                auto_accept_incoming: config.auto_accept_incoming,
                incoming_decisions: HashMap::new(),
                outgoing_sources: HashMap::new(),
                pending_chats: HashMap::new(),
                shutdown_requested: false,
                last_viewed_ms: HashMap::new(),
                portal_port_override: options.portal_port_override,
                portal_disabled_by_env: options.portal_disabled_by_env,
                portal_host_local_name: options
                    .portal_host_local_name
                    .or_else(|| config.web_portal.and_then(|s| s.host_local_name)),
                announced_addrs: config.announced_addrs,
                portal_handle_slot: Arc::clone(&portal_handle_slot),
                live_receive_dir: Arc::clone(&live_receive_dir),
                portal,
                commands,
                events,
            },
            CoreHandle {
                commands: command_tx,
                show_sender_and_count,
                compat_publish_mode,
                portal_handle_slot,
                live_receive_dir,
            },
            event_rx,
        ))
    }

    async fn refresh_host_state(&mut self) -> Result<HostState, CoreError> {
        let net = self
            .net
            .as_ref()
            .ok_or_else(|| CoreError::new(ErrorCode::IoError, "network is shut down"))?;
        let storage = self.storage_ref()?;
        let trust_healthy = storage.trust().inspect().await.is_ok();
        for event in host_events(
            net,
            trust_healthy,
            !self.history_warning_sent && history_writable(storage.history()),
            self.receive_dir.is_some(),
        ) {
            self.publish_event(event).await?;
        }
        self.publish_relay_state().await?;
        self.publish_peer_connections(true).await?;
        Ok((self.device_name.clone(), self.receive_dir.clone()))
    }

    async fn publish_relay_state(&self) -> Result<(), CoreError> {
        self.publish_event(CoreEvent::RelayHostChanged {
            listening: self.relay_host.is_some(),
            address: self.relay_host.as_ref().map(|info| info.addr.to_string()),
            expires_at_ms: self.relay_host.as_ref().map(|info| info.expires_at_ms),
        })
        .await
    }

    /// Receive the next core command request; the caller must invoke `CoreRequest::reply`.
    pub async fn next_command(&mut self) -> Option<CoreRequest> {
        self.commands.recv().await
    }

    /// Consume one bounded Core request through the exhaustive router. While idle, also expire
    /// an active pairing. Hosts needing continuous network/portal processing should use `run`.
    pub async fn process_next_command(&mut self) -> Option<()> {
        self.process_next_routed_command().await
    }

    /// Compatibility entry point: all command variants now use the same router, not just pairing.
    pub async fn process_next_pairing_command(&mut self) -> Option<()> {
        self.process_next_command().await
    }

    /// Consume one request through the shared command router and acknowledge its result.
    pub async fn process_next_transfer_command(&mut self) -> Option<()> {
        self.process_next_routed_command().await
    }

    /// Consume one request through the shared command router and acknowledge its result.
    pub async fn process_next_portal_command(&mut self) -> Option<()> {
        self.process_next_routed_command().await
    }

    async fn process_next_routed_command(&mut self) -> Option<()> {
        let request = if let Some(remaining_ms) = self.pairing.timeout_remaining_ms() {
            tokio::select! {
                biased;
                _ = sleep(Duration::from_millis(remaining_ms)) => {
                    let result = match self.storage.as_ref() {
                        Some(storage) => self.pairing.expire_active_timeout(
                            storage.trust(),
                            self.net_handle.command_tx(),
                            &self.events,
                        ).await,
                        None => Err(CoreError::new(ErrorCode::IoError, "storage is shut down")),
                    };
                    if let Err(error) = result {
                        tracing::error!(code = error.code.code(), "pairing timeout cleanup failed");
                    }
                    return Some(());
                }
                request = self.commands.recv() => request?,
            }
        } else {
            self.commands.recv().await?
        };

        self.execute_request(request).await;
        Some(())
    }

    /// Route one web-portal state notification into the redacted Core DTO stream.
    ///
    /// A lagged broadcast receiver reports a generic sanitized error and remains usable for the
    /// retained events; a closed portal receiver is reported as `false`.
    pub async fn process_next_portal_event(&mut self) -> Result<bool, CoreError> {
        let received = match self.portal.as_mut() {
            Some(portal) => portal.events().recv().await,
            None => return Ok(false),
        };
        self.handle_portal_receive(received).await
    }

    /// Apply a web-portal command through the portal's bounded handle API.
    pub async fn handle_portal_command(&mut self, command: CoreCommand) -> Result<(), CoreError> {
        command.validate()?;
        let CoreCommand::WebPortal { action } = command else {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "command is outside the web portal actor",
            ));
        };
        match action {
            crate::WebPortalAction::Start { port } => {
                return self.change_portal(PortalChange::Start(port)).await;
            }
            crate::WebPortalAction::Stop => {
                return self.stop_portal_inner(StopIntent::Explicit).await;
            }
            crate::WebPortalAction::ChangePort { port } => {
                return self.change_portal(PortalChange::Port(port)).await;
            }
            other => {
                let portal = self.portal_handle().ok_or_else(|| {
                    CoreError::new(ErrorCode::ProtocolViolation, "web portal is disabled")
                })?;
                match other {
                    crate::WebPortalAction::RevokeSessions => {
                        let _ = portal.revoke_all_sessions().await.map_err(portal_error)?;
                    }
                    crate::WebPortalAction::RotatePin => {
                        // The returned PIN is intentionally never placed in a Core DTO or log.
                        let _ = portal.rotate_pin().await.map_err(portal_error)?;
                    }
                    crate::WebPortalAction::EnableCompatHttp { confirmation } => {
                        let _ = portal
                            .enable_compat_http(&confirmation)
                            .await
                            .map_err(portal_error)?;
                    }
                    crate::WebPortalAction::DisableCompatHttp => {
                        portal.disable_compat_http().await.map_err(portal_error)?;
                    }
                    crate::WebPortalAction::RefreshCertificate {
                        lan_addrs,
                        host_local_name,
                    } => {
                        let lan_addrs = lan_addrs
                            .into_iter()
                            .map(|address| {
                                address.parse::<IpAddr>().map_err(|_| {
                                    CoreError::new(
                                        ErrorCode::ProtocolViolation,
                                        "invalid portal address",
                                    )
                                })
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                        let _ = portal
                            .update_addresses(lan_addrs, host_local_name)
                            .await
                            .map_err(portal_error)?;
                    }
                    crate::WebPortalAction::Start { .. }
                    | crate::WebPortalAction::Stop
                    | crate::WebPortalAction::ChangePort { .. } => {}
                }
            }
        }
        Ok(())
    }

    /// Execute a user-authorized R3 probe and publish its honest, redacted report as a Core DTO.
    pub async fn handle_probe_command(&mut self, command: CoreCommand) -> Result<(), CoreError> {
        command.validate()?;
        let CoreCommand::Probe { target } = command else {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "command is outside the probe actor",
            ));
        };
        self.record_target_hint(&target);
        let peer_id = Hex64::from_hex(&target.peer_id)
            .ok_or_else(|| CoreError::new(ErrorCode::ProtocolViolation, "invalid peer id"))?;
        let addrs = target
            .addresses
            .into_iter()
            .map(|address| {
                address
                    .parse::<IpAddr>()
                    .map(|ip| SocketAddr::new(ip, target.tcp_port))
                    .map_err(|_| {
                        CoreError::new(ErrorCode::ProtocolViolation, "invalid probe address")
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let (reply, response) = oneshot::channel();
        self.net_handle
            .command_tx()
            .send(NetCommand::Probe {
                target: PeerTarget {
                    peer_id,
                    addrs,
                    relay: None,
                },
                reply,
            })
            .await
            .map_err(|_| CoreError::new(ErrorCode::IoError, "network command channel is closed"))?;
        let report = response
            .await
            .map_err(|_| CoreError::new(ErrorCode::IoError, "probe acknowledgement was dropped"))?
            .map_err(net_error)?;
        report
            .validate()
            .map_err(|_| CoreError::new(ErrorCode::ProtocolViolation, "invalid R3 report"))?;
        self.publish_event(CoreEvent::DiagnosticReady { report })
            .await
    }

    /// Route a single portal broadcast receive result. This method centralizes `Lagged` recovery
    /// so callers never mistake a dropped notification for a stopped portal.
    async fn handle_portal_receive(
        &mut self,
        received: Result<PortalEvent, broadcast::error::RecvError>,
    ) -> Result<bool, CoreError> {
        match received {
            Ok(event) => {
                self.handle_portal_event(event).await?;
                Ok(true)
            }
            Err(broadcast::error::RecvError::Lagged(_)) => {
                self.publish_event(CoreEvent::Error {
                    code: ErrorCode::IoError.code().to_owned(),
                    detail: "some web portal status events were skipped after receiver lag"
                        .to_owned(),
                    session_id: None,
                })
                .await?;
                Ok(true)
            }
            Err(broadcast::error::RecvError::Closed) => Ok(false),
        }
    }

    /// Translate a portal event into a sanitized Core DTO; archive only completed uploads.
    pub async fn handle_portal_event(&mut self, event: PortalEvent) -> Result<(), CoreError> {
        match event {
            PortalEvent::Started { info } | PortalEvent::ControlApplied { info } => {
                // A rebind and its rollback may both be queued. Never advertise the discarded port.
                if let Some(portal) = self.portal_handle()
                    && !matches!(portal.info().await, Ok(live) if live.port == info.port)
                {
                    return Ok(());
                }
                self.publish_event(CoreEvent::WebPortalStarted {
                    urls: info.urls,
                    fingerprint_hex: info.fingerprint_hex,
                    port: info.port,
                })
                .await
            }
            PortalEvent::CertificateReSigned { fingerprint_hex } => {
                self.publish_event(CoreEvent::WebPortalCertificateChanged { fingerprint_hex })
                    .await
            }
            PortalEvent::PinLocked { locked_until_ms } => {
                self.publish_event(CoreEvent::WebPortalPinLocked { locked_until_ms })
                    .await
            }
            PortalEvent::PinUnlocked => self.publish_event(CoreEvent::WebPortalPinUnlocked).await,
            PortalEvent::SessionAuthorized { verified } => {
                self.publish_event(CoreEvent::WebPortalSessionAuthorized { verified })
                    .await
            }
            PortalEvent::UploadCompleted {
                file_name,
                bytes,
                sha256_hex,
            } => {
                if !is_safe_portal_file_name(&file_name) {
                    return Err(CoreError::new(
                        ErrorCode::UnsafePath,
                        "unsafe web upload name",
                    ));
                }
                if !is_sha256_hex(&sha256_hex) {
                    return Err(CoreError::new(
                        ErrorCode::ProtocolViolation,
                        "invalid web upload digest",
                    ));
                }
                if let Err(error) = self.archive_web_upload(&file_name, bytes).await {
                    tracing::warn!(
                        target: "gridyard_core::history",
                        code = error.code.code(),
                        "web upload history archive failed; upload remains saved"
                    );
                    self.publish_event(CoreEvent::Error {
                        code: error.code.code().to_owned(),
                        detail: "history unavailable; web upload was preserved".to_owned(),
                        session_id: None,
                    })
                    .await?;
                }
                self.publish_event(CoreEvent::WebPortalUploadCompleted {
                    file_name,
                    bytes,
                    sha256_hex,
                })
                .await
            }
            PortalEvent::UploadAborted { error_code, .. } => {
                let code = ErrorCode::parse(error_code).unwrap_or(ErrorCode::IoError);
                self.publish_event(CoreEvent::WebPortalUploadAborted {
                    error_code: code.code().to_owned(),
                })
                .await
            }
            PortalEvent::CompatEnabled {
                port,
                expires_at_ms,
            } => {
                self.publish_event(CoreEvent::WebPortalCompatChanged {
                    enabled: true,
                    port: Some(port),
                    expires_at_ms: Some(expires_at_ms),
                })
                .await
            }
            PortalEvent::CompatDisabled => {
                self.publish_event(CoreEvent::WebPortalCompatChanged {
                    enabled: false,
                    port: None,
                    expires_at_ms: None,
                })
                .await
            }
            PortalEvent::Stopped => {
                *self.portal_handle_slot.write().await = None;
                self.publish_event(CoreEvent::WebPortalStopped).await
            }
        }
    }

    async fn archive_web_upload(&self, file_name: &str, bytes: u64) -> Result<(), CoreError> {
        let mut session_bytes = [0; 16];
        SystemRandom::new().fill(&mut session_bytes).map_err(|_| {
            CoreError::new(
                ErrorCode::IoError,
                "web upload history id generation failed",
            )
        })?;
        let session_id = SessionId::from_bytes(session_bytes);
        let created_at_ms = now_ms();
        let finished_at_ms = now_ms().max(created_at_ms);
        let (session, items) =
            web_recv_rows(&session_id, file_name, bytes, created_at_ms, finished_at_ms)?;
        let history = self
            .storage
            .as_ref()
            .ok_or_else(|| CoreError::new(ErrorCode::IoError, "storage is shut down"))?
            .history();
        history
            .insert_session(session)
            .await
            .map_err(storage_error)?;
        for item in items {
            history
                .upsert_transfer_item(item)
                .await
                .map_err(storage_error)?;
        }
        Ok(())
    }

    /// Dispatch a single-send or broadcast command through isolated per-target sessions.
    pub async fn handle_transfer_command(&mut self, command: CoreCommand) -> Result<(), CoreError> {
        command.validate()?;
        match command {
            CoreCommand::SendFiles { target, sources } => {
                self.start_broadcast(vec![target], sources, None).await
            }
            CoreCommand::BroadcastFiles { targets, sources } => {
                self.start_broadcast(targets, sources, None).await
            }
            CoreCommand::BroadcastBatch(batch) => self.start_batch(batch).await,
            _ => Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "command is outside the transfer actor",
            )),
        }
    }

    async fn start_broadcast(
        &mut self,
        targets: Vec<DtoTarget>,
        source_paths: Vec<String>,
        mut batch: Option<&mut BatchOutcomes>,
    ) -> Result<(), CoreError> {
        let sources = transfer_sources(&source_paths).await?;
        for target in &targets {
            self.record_target_hint(target);
        }
        let storage = self
            .storage
            .as_ref()
            .ok_or_else(|| CoreError::new(ErrorCode::IoError, "storage is shut down"))?;
        let trust = storage.trust();
        let pairing = &mut self.pairing;
        let net = self.net_handle.command_tx();
        let events = &self.events;
        let net_events = &mut self.net_events;
        let mut connected = HashMap::new();
        let mut candidates = Vec::new();
        let mut first_error = None;
        for target in targets {
            match pairing
                .connect_target_for_transfer(target.clone(), trust, net, events, net_events)
                .await
            {
                Ok(info) => {
                    let addresses = target
                        .addresses
                        .iter()
                        .filter_map(|address| {
                            address
                                .parse::<IpAddr>()
                                .ok()
                                .map(|ip| SocketAddr::new(ip, target.tcp_port))
                        })
                        .collect();
                    candidates.push(FanoutTarget {
                        peer_id: info.peer_id,
                        pubkey: info.peer_pubkey,
                        device_name: info.device_name.clone(),
                        addresses,
                        reachable: true,
                    });
                    connected.insert(info.peer_id, info);
                }
                Err(error) if batch.is_some() => {
                    if let Some(outcomes) = batch.as_deref_mut() {
                        outcomes.insert(
                            dispatch::parse_peer(&target.peer_id)?,
                            Err(StartFailure::Known(error.code)),
                        );
                    }
                }
                Err(error) if error.code == ErrorCode::NoReachablePath => {
                    // Offline candidates are excluded before session allocation and history.
                }
                Err(error) => {
                    first_error.get_or_insert(error.code.clone());
                    events
                        .send(CoreEvent::Error {
                            code: error.code.code().to_owned(),
                            detail: "a selected transfer target was unavailable".to_owned(),
                            session_id: None,
                        })
                        .await
                        .map_err(|_| {
                            CoreError::new(ErrorCode::IoError, "core event channel is closed")
                        })?;
                }
            }
        }
        let plan = plan_fanout(candidates);
        let random = SystemRandom::new();
        let sessions = assign_sessions(&plan, || {
            let mut bytes = [0u8; 16];
            random
                .fill(&mut bytes)
                .map_err(|_| "system random source unavailable")?;
            Ok(bytes)
        })
        .map_err(|detail| CoreError::new(ErrorCode::IoError, detail))?;
        let dispatch = start_fanout_sessions(
            self.net_handle.command_tx(),
            &self.events,
            &mut self.ledger,
            &sessions,
            &connected,
            &sources,
            batch,
        )
        .await;
        // Once Net has started any target, a later event-channel failure must not make
        // the caller retry the whole batch. Keep its resume sources in the ledger.
        let mut started = false;
        for session in sessions {
            if self.ledger.get(&session.session_id).is_some() {
                started = true;
                self.outgoing_sources.insert(
                    session.session_id,
                    (
                        PeerTarget {
                            peer_id: session.target.peer_id,
                            addrs: session.target.addresses.clone(),
                            relay: None,
                        },
                        sources.clone(),
                    ),
                );
            }
        }
        if started {
            Ok(())
        } else {
            dispatch.map_err(|err| match first_error {
                Some(code) => CoreError::new(code, "no selected transfer target started"),
                None => err,
            })
        }
    }

    /// Dispatch one pairing-related Core command through the serialized pairing state machine.
    pub async fn handle_pairing_command(&mut self, command: CoreCommand) -> Result<(), CoreError> {
        if let CoreCommand::StartPairing { target } = &command {
            self.record_target_hint(target);
        }
        let confirm_peer = match &command {
            CoreCommand::ConfirmPairing { peer_id } => Hex64::from_hex(peer_id),
            _ => None,
        };
        let trust = self
            .storage
            .as_ref()
            .map(Storage::trust)
            .ok_or_else(|| CoreError::new(ErrorCode::IoError, "storage is shut down"))?;
        let res = self
            .pairing
            .handle_command(
                command,
                trust,
                self.net_handle.command_tx(),
                &self.events,
                Some(&mut self.net_events),
            )
            .await;
        if let Some(peer_id) = confirm_peer {
            self.sync_paired_peer_from_live(peer_id, true).await;
        }
        res
    }

    /// 覆盖单播询问目标端口（供回环测试指向临时发现端口，默认 `35100`）。
    pub fn set_disco_inquiry_port(&mut self, port: u16) {
        if port > 0 {
            self.disco_inquiry_port = port;
        }
    }

    /// Receive the next native network event, including events deferred while pairing connects.
    pub async fn next_net_event(&mut self) -> Option<NetEvent> {
        if let Some(event) = self.pairing.pop_deferred_net_event() {
            Some(event)
        } else {
            self.net_events.recv().await
        }
    }

    /// Route a native network event through trust authorization and SAS pairing. `Some(event)` is
    /// returned for event types owned by another Core subsystem.
    ///
    /// Callers that step this method directly instead of running [`Self::run`] (`drive`) do not
    /// trigger `PeerConnectionChanged` snapshot-diff reconciliation (`sync_peer_connection_events`).
    pub async fn handle_net_event(
        &mut self,
        event: NetEvent,
    ) -> Result<Option<NetEvent>, CoreError> {
        let event = match event {
            NetEvent::TransferChanged { update } => {
                self.apply_transfer_update(update).await?;
                return Ok(None);
            }
            event => event,
        };
        let trust = self
            .storage
            .as_ref()
            .map(Storage::trust)
            .ok_or_else(|| CoreError::new(ErrorCode::IoError, "storage is shut down"))?;
        let event = self
            .pairing
            .handle_net_event(event, trust, self.net_handle.command_tx(), &self.events)
            .await?;
        match event {
            Some(event) => self.handle_business_event(event).await,
            None => Ok(None),
        }
    }

    async fn apply_transfer_update(
        &mut self,
        update: gridyard_net::api::TransferUpdate,
    ) -> Result<(), CoreError> {
        let session_id = match &update {
            gridyard_net::api::TransferUpdate::StateChanged { session_id, .. }
            | gridyard_net::api::TransferUpdate::Progress { session_id, .. }
            | gridyard_net::api::TransferUpdate::Resumed { session_id, .. }
            | gridyard_net::api::TransferUpdate::ItemSaved { session_id, .. } => *session_id,
        };
        let change = self.ledger.on_update(&update, now_ms());
        match change {
            LedgerChange::Terminal { record } => {
                self.outgoing_sources.remove(&record.session_id);
                self.incoming_decisions.remove(&record.session_id);
                let (session, items) = rows(&record)?;
                let history = self
                    .storage
                    .as_ref()
                    .ok_or_else(|| CoreError::new(ErrorCode::IoError, "storage is shut down"))?
                    .history();
                let mut archive_err = history
                    .insert_session(session)
                    .await
                    .map_err(storage_error)
                    .err();
                if archive_err.is_none() {
                    for item in items {
                        if let Err(error) = history
                            .upsert_transfer_item(item)
                            .await
                            .map_err(storage_error)
                        {
                            archive_err = Some(error);
                            break;
                        }
                    }
                }
                if let Some(error) = archive_err {
                    tracing::warn!(
                        target: "gridyard_core::history",
                        code = error.code.code(),
                        "transfer history archive failed; terminal outcome preserved"
                    );
                    self.publish_event(CoreEvent::Error {
                        code: error.code.code().to_owned(),
                        detail: "history unavailable; transfer outcome was preserved".to_owned(),
                        session_id: Some(record.session_id.to_hex_string()),
                    })
                    .await?;
                }
                self.publish_event(CoreEvent::TransferFinished {
                    session_id: record.session_id.to_hex_string(),
                    peer_id: record.peer_id.map(|peer_id| peer_id.to_hex_string()),
                    direction: direction_name(record.direction).to_owned(),
                    terminal_state: transfer_state_name(record.state).to_owned(),
                    saved: record.counts.saved,
                    failed: record.counts.failed,
                    incomplete: record.counts.incomplete,
                    error_code: record
                        .error
                        .as_ref()
                        .map(|error| error.code.code().to_owned()),
                })
                .await?;
                // 归档落库与终态事件均已成功后，从台账移除该已终结会话：`SessionRecord`
                // 持有清单 `Arc<TransferReq>` 与 `saved` 表，若不移除会随运行时长无界累积。
                // 这正是 `TransferLedger::remove`（ledger.rs）的既定职责，此前生产路径从未调用。
                self.ledger.remove(&record.session_id);
            }
            LedgerChange::Interrupted { session_id } => {
                if let Some(record) = self.ledger.get(&session_id)
                    && let Some(peer_id) = record.peer_id
                {
                    self.publish_event(CoreEvent::TransferInterrupted {
                        session_id: session_id.to_hex_string(),
                        peer_id: peer_id.to_hex_string(),
                    })
                    .await?;
                }
            }
            LedgerChange::Absorbed => match update {
                gridyard_net::api::TransferUpdate::Progress {
                    file_index,
                    bytes_done,
                    bytes_total,
                    ..
                } => {
                    self.publish_event(CoreEvent::TransferProgress {
                        session_id: session_id.to_hex_string(),
                        file_index,
                        bytes_done,
                        bytes_total,
                    })
                    .await?;
                }
                gridyard_net::api::TransferUpdate::ItemSaved {
                    file_index,
                    final_name,
                    ..
                } => {
                    if let Some(record) = self.ledger.get(&session_id)
                        && let Some(manifest) = &record.manifest
                    {
                        let rel_path = manifest
                            .files
                            .iter()
                            .find(|file| file.index == file_index)
                            .map(|file| file.rel_path.clone())
                            .or_else(|| {
                                manifest
                                    .empty_dirs
                                    .iter()
                                    .find(|dir| dir.index == file_index)
                                    .map(|dir| dir.rel_path.clone())
                            });
                        if let Some(rel_path) = rel_path {
                            self.publish_event(CoreEvent::TransferItemSaved {
                                session_id: session_id.to_hex_string(),
                                file_index,
                                rel_path,
                                final_name,
                            })
                            .await?;
                        }
                    }
                }
                gridyard_net::api::TransferUpdate::StateChanged { .. }
                | gridyard_net::api::TransferUpdate::Resumed { .. } => {}
            },
            LedgerChange::AlreadyArchived | LedgerChange::Unknown => {}
        }
        Ok(())
    }

    /// Publish a bounded, sanitized core event to the host/UI event receiver.
    pub async fn publish_event(&self, event: CoreEvent) -> Result<(), CoreError> {
        self.events
            .send(event)
            .await
            .map_err(|_| CoreError::new(ErrorCode::IoError, "core event channel is closed"))
    }

    /// Storage handles; the Storage owner keeps the OS single-instance lock alive.
    #[must_use]
    pub const fn storage(&self) -> Option<&Storage> {
        self.storage.as_ref()
    }

    /// Storage startup status, including fail-closed trust and unavailable-history states.
    #[must_use]
    pub const fn open_report(&self) -> &OpenReport {
        &self.open_report
    }

    /// Native-network command boundary.
    #[must_use]
    pub const fn net_handle(&self) -> &NetHandle {
        &self.net_handle
    }

    /// Direct native-network event receiver. Prefer `next_net_event` to include deferred events.
    pub fn net_events(&mut self) -> &mut mpsc::Receiver<NetEvent> {
        &mut self.net_events
    }

    /// Optional web-portal command boundary.
    #[must_use]
    pub fn portal_handle(&self) -> Option<PortalHandle> {
        self.portal.as_ref().map(Portal::handle)
    }

    /// Optional web-portal event receiver.
    pub fn portal_events(&mut self) -> Option<&mut broadcast::Receiver<PortalEvent>> {
        self.portal.as_mut().map(Portal::events)
    }
}

fn is_safe_portal_file_name(file_name: &str) -> bool {
    !file_name.is_empty()
        && file_name != "."
        && file_name != ".."
        && !file_name
            .chars()
            .any(|character| character == '/' || character == '\\' || character.is_control())
}

fn host_events(
    net: &NetNode,
    trust_healthy: bool,
    history_available: bool,
    receive_dir_set: bool,
) -> [CoreEvent; 2] {
    let disco = net.disco_local_addr();
    [
        CoreEvent::Started {
            device_id: net.peer_id().to_string(),
            listen_port: net.local_addr().port(),
            history_available,
            trust_store_state: if trust_healthy {
                "healthy"
            } else {
                "corrupt_or_unreadable"
            }
            .to_owned(),
            receive_dir_set,
        },
        CoreEvent::DiscoveryStateChanged {
            listening: disco.is_some(),
            port_is_default: disco
                .is_some_and(|addr| addr.port() == gridyard_net::config::DEFAULT_DISCO_PORT),
        },
    ]
}

fn history_writable(history: &gridyard_storage::HistoryHandle) -> bool {
    history.is_available() && !history.is_read_only()
}

/// Only desktop startup opts in. A missing or invalid saved directory is never re-created.
async fn restore_desktop_preferences(
    config: &mut CoreConfig,
    options: &DesktopStartOptions,
    history: &gridyard_storage::HistoryHandle,
) -> (u64, u64) {
    let mut quota = gridyard_storage::DEFAULT_RESUME_QUOTA_BYTES;
    let mut hours = gridyard_storage::DEFAULT_RESUME_TTL_HOURS;
    if !options.device_name_overridden
        && let Ok(Some(PreferenceValue::DeviceName(name))) =
            history.get_preference(PreferenceKey::DeviceName).await
    {
        config.device_name = name;
    }
    if let Ok(Some(PreferenceValue::ResumeQuotaBytes(saved))) = history
        .get_preference(PreferenceKey::ResumeQuotaBytes)
        .await
    {
        quota = saved;
    }
    if let Ok(Some(PreferenceValue::ResumeTtlHours(saved))) =
        history.get_preference(PreferenceKey::ResumeTtlHours).await
    {
        hours = saved;
    }

    if !options.receive_dir_overridden
        && let Ok(Some(PreferenceValue::ReceiveDir(path))) =
            history.get_preference(PreferenceKey::ReceiveDir).await
        && dispatch::validate_receive_dir(std::path::Path::new(&path))
            .await
            .is_ok()
    {
        config.receive_dir = Some(PathBuf::from(path));
    } else if let Some(fallback) = &config.receive_dir
        && (!crate::dto::is_safe_absolute_source(fallback)
            || tokio::fs::create_dir_all(fallback).await.is_err()
            || dispatch::validate_receive_dir(fallback).await.is_err())
    {
        config.receive_dir = None;
    }
    (quota, u64::from(hours) * 3_600_000)
}

fn is_sha256_hex(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

async fn transfer_sources(paths: &[String]) -> Result<Vec<TransferSource>, CoreError> {
    let mut sources = Vec::with_capacity(paths.len());
    for path in paths {
        let path = PathBuf::from(path);
        let metadata = tokio::fs::symlink_metadata(&path)
            .await
            .map_err(|_| CoreError::new(ErrorCode::IoError, "transfer source is unavailable"))?;
        if metadata.file_type().is_symlink() {
            return Err(CoreError::new(
                ErrorCode::UnsafePath,
                "symbolic link source",
            ));
        }
        if metadata.is_dir() {
            sources.push(TransferSource::Directory { path });
        } else if metadata.is_file() {
            sources.push(TransferSource::File { path });
        } else {
            return Err(CoreError::new(
                ErrorCode::UnsafePath,
                "unsupported transfer source",
            ));
        }
    }
    Ok(sources)
}

async fn start_fanout_target<'a>(
    net: &mpsc::Sender<NetCommand>,
    session: &FanoutSession,
    connected: &'a HashMap<Hex64, ConnectionInfo>,
    sources: &[TransferSource],
) -> Result<(&'a ConnectionInfo, gridyard_net::api::TransferStart), StartFailure> {
    let info = connected
        .get(&session.target.peer_id)
        .ok_or(ErrorCode::NoReachablePath)?;
    match info.trust {
        TrustGate::TrustedMatch => {}
        TrustGate::NotPaired { .. } => return Err(ErrorCode::TrustRequired.into()),
        TrustGate::TrustedMismatch => return Err(ErrorCode::TrustMismatch.into()),
        TrustGate::StoreCorrupt => return Err(ErrorCode::TrustPinsCorrupted.into()),
    }
    let target = PeerTarget {
        peer_id: session.target.peer_id,
        addrs: session.target.addresses.clone(),
        relay: None,
    };
    let (reply, response) = oneshot::channel();
    net.send(NetCommand::SendTransferWithSession {
        target,
        session_id: session.session_id,
        sources: sources.to_vec(),
        reply,
    })
    .await
    .map_err(|_| ErrorCode::IoError)?;
    let start = response
        .await
        .map_err(|_| StartFailure::Unknown)?
        .map_err(|err| err.code)?;
    if start.session_id != session.session_id
        || start.transfer_generation != 1
        || start.request.session_id != session.session_id
        || start.request.transfer_generation != 1
    {
        return Err(StartFailure::Unknown);
    }
    Ok((info, start))
}

async fn start_fanout_sessions(
    net: &mpsc::Sender<NetCommand>,
    events: &mpsc::Sender<CoreEvent>,
    ledger: &mut TransferLedger,
    sessions: &[FanoutSession],
    connected: &HashMap<Hex64, ConnectionInfo>,
    sources: &[TransferSource],
    mut batch: Option<&mut BatchOutcomes>,
) -> Result<(), CoreError> {
    let created_at_ms = now_ms();
    let mut first_error = None;
    let mut started = false;
    for session in sessions {
        let (info, start) = match start_fanout_target(net, session, connected, sources).await {
            Ok(started) => started,
            Err(failure) => {
                let code = failure.code();
                first_error.get_or_insert(code.clone());
                if let Some(outcomes) = batch.as_deref_mut() {
                    outcomes.insert(session.target.peer_id, Err(failure));
                } else {
                    report_start_error(events, code, Some(session.session_id)).await?;
                }
                continue;
            }
        };
        if let Some(outcomes) = batch.as_deref_mut() {
            outcomes.insert(session.target.peer_id, Ok(session.session_id));
        }
        started = true;
        ledger.register_outgoing(
            session.session_id,
            info.peer_id,
            info.peer_pubkey,
            session.target.device_name.clone(),
            info.path_tier,
            created_at_ms,
        );
        let request = start.request;
        let event = CoreEvent::TransferStarted {
            session_id: session.session_id.to_hex_string(),
            peer_id: info.peer_id.to_hex_string(),
            device_name: session.target.device_name.clone(),
            root_name: request.root_name.clone(),
            is_directory: request.is_directory,
            total_files: request.total_files,
            total_bytes: request.total_bytes,
            files: request
                .files
                .iter()
                .map(|file| DtoFile {
                    index: file.index,
                    rel_path: file.rel_path.clone(),
                    size: file.size,
                    chunk_size: file.chunk_size,
                })
                .collect(),
            transfer_generation: start.transfer_generation,
        };
        ledger.set_manifest(&session.session_id, request)?;
        events
            .send(event)
            .await
            .map_err(|_| CoreError::new(ErrorCode::IoError, "core event channel is closed"))?;
    }
    if !started {
        return Err(CoreError::new(
            first_error.unwrap_or(ErrorCode::NoReachablePath),
            "no selected transfer target started",
        ));
    }
    Ok(())
}

async fn report_start_error(
    events: &mpsc::Sender<CoreEvent>,
    code: ErrorCode,
    session_id: Option<SessionId>,
) -> Result<(), CoreError> {
    events
        .send(CoreEvent::Error {
            code: code.code().to_owned(),
            detail: "one transfer target did not start".to_owned(),
            session_id: session_id.map(|id| id.to_hex_string()),
        })
        .await
        .map_err(|_| CoreError::new(ErrorCode::IoError, "core event channel is closed"))
}

fn direction_name(direction: SessionDirection) -> &'static str {
    match direction {
        SessionDirection::Send => "send",
        SessionDirection::Recv => "recv",
        SessionDirection::WebRecv => "web_recv",
    }
}

fn transfer_state_name(state: TransferState) -> &'static str {
    match state {
        TransferState::PeerSaved => "PeerSaved",
        TransferState::Cancelled => "Cancelled",
        TransferState::Rejected => "Rejected",
        TransferState::Failed => "Failed",
        TransferState::Idle => "Idle",
        TransferState::Accepted => "Accepted",
        TransferState::Receiving => "Receiving",
        TransferState::Syncing => "Syncing",
        TransferState::Interrupted => "Interrupted",
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

async fn stop_net(net: NetNode, handle: NetHandle) -> Result<(), CoreError> {
    let (reply, acknowledgement) = oneshot::channel();
    let command_sent = handle
        .command_tx()
        .send(NetCommand::Shutdown { reply })
        .await
        .is_ok();
    let acknowledged = if command_sent {
        acknowledgement.await.is_ok()
    } else {
        false
    };
    let joined = net.wait().await.map_err(net_error);
    match joined {
        Err(error) => Err(error),
        Ok(()) if command_sent && acknowledged => Ok(()),
        Ok(()) => Err(CoreError::new(
            ErrorCode::IoError,
            "network shutdown acknowledgement was not received",
        )),
    }
}

async fn rollback_net(net: NetNode, handle: NetHandle) -> Result<(), CoreError> {
    stop_net(net, handle).await
}

async fn stop_storage(storage: Storage) -> Result<(), CoreError> {
    tokio::task::spawn_blocking(move || {
        let report = storage.shutdown();
        if report.history_actor_panicked || report.trust_actor_panicked {
            Err(CoreError::new(
                ErrorCode::IoError,
                "storage actors did not exit cleanly",
            ))
        } else {
            Ok(())
        }
    })
    .await
    .map_err(|_| CoreError::new(ErrorCode::IoError, "storage shutdown task failed"))?
}

async fn rollback_storage(storage: Storage, original: CoreError) -> CoreError {
    match stop_storage(storage).await {
        Ok(()) => original,
        Err(_) => CoreError::new(
            ErrorCode::IoError,
            "startup failed and storage cleanup failed",
        ),
    }
}

async fn rollback_storage_after_error(
    storage: Storage,
    original: CoreError,
    net_cleanup: Result<(), CoreError>,
) -> CoreError {
    let storage_cleanup = stop_storage(storage).await;
    if net_cleanup.is_err() || storage_cleanup.is_err() {
        CoreError::new(
            ErrorCode::IoError,
            "startup failed and partial runtime cleanup failed",
        )
    } else {
        original
    }
}

fn storage_error(error: StorageError) -> CoreError {
    let code = match ErrorCode::parse(error.code()) {
        Ok(code) => code,
        Err(_) => ErrorCode::IoError,
    };
    CoreError::new(code, "storage startup failed")
}

fn net_error(error: gridyard_net::NetError) -> CoreError {
    CoreError::new(error.code, error.detail)
}

fn portal_error(error: PortalError) -> CoreError {
    // Keep only the canonical code across the DTO boundary; never forward adapter details that
    // could contain a user path or a secret supplied with a portal command.
    CoreError::new(error.code, "web portal operation failed")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use gridyard_net::NetError;
    use gridyard_net::api::{SasExporter, TransferStart, TransferUpdate};
    use gridyard_net::config::ListenConfig;
    use gridyard_proto::control::{LinkTier, TransferReq};
    use gridyard_proto::manifest::{ManifestCore, ManifestFile};
    use gridyard_proto::state_machine::EntryCounts;
    use gridyard_storage::{ItemState, SessionFilter, TerminalState};

    use super::*;

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new(label: &str) -> Self {
            let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "gridyard-core-runtime-{}-{label}-{sequence}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create test directory");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn config(app_data_dir: PathBuf, receive_dir: PathBuf) -> CoreConfig {
        CoreConfig {
            app_data_dir,
            device_name: "runtime-test".to_owned(),
            listen: ListenConfig { preferred_port: 0 },
            disco_bind: None,
            announced_addrs: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
            relay_host_enabled: false,
            params: Default::default(),
            receive_dir: Some(receive_dir),
            auto_accept_incoming: false,
            web_portal: None,
            outbound_tap: None,
        }
    }

    #[tokio::test]
    async fn every_queue_entry_point_routes_other_domains_without_consuming_them_as_errors() {
        let directory = TestDirectory::new("shared-router");
        let receive = directory.path().join("receive");
        fs::create_dir_all(&receive).unwrap();
        let (mut runtime, handle, mut events) =
            CoreRuntime::start(config(directory.path().join("app"), receive.clone()))
                .await
                .unwrap();
        let _ = events.recv().await;
        let (result, handled) = tokio::join!(
            handle.command(CoreCommand::SetReceiveDir {
                path: receive.to_string_lossy().into_owned()
            }),
            runtime.process_next_pairing_command(),
        );
        assert!(
            result.is_ok(),
            "pairing entry must route receive-dir intent"
        );
        assert_eq!(handled, Some(()));
        assert_eq!(runtime.receive_dir, Some(receive));
        let (result, handled) = tokio::join!(
            handle.command(CoreCommand::RepairTrustStore),
            runtime.process_next_transfer_command(),
        );
        assert!(
            result.is_ok(),
            "transfer entry must route trust-store intent"
        );
        assert_eq!(handled, Some(()));
        let peer_id = Hex64::from_bytes([0x88; 32]);
        runtime
            .storage()
            .unwrap()
            .trust()
            .set_pin(
                peer_id.to_hex_string(),
                Hex64::from_bytes([0x89; 32]).to_hex_string(),
                gridyard_storage::TrustState::Pending,
            )
            .await
            .unwrap();
        let (result, handled) = tokio::join!(
            handle.command(CoreCommand::RevokeTrust {
                peer_id: peer_id.to_hex_string()
            }),
            runtime.process_next_portal_command(),
        );
        assert!(result.is_ok(), "portal entry must route revoke intent");
        assert_eq!(handled, Some(()));
        assert_eq!(
            runtime.storage().unwrap().trust().inspect().await.unwrap()[0].state,
            gridyard_storage::TrustState::Revoked
        );
        runtime.shutdown().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn unified_actor_expires_silent_pairing_while_idle() {
        let directory = TestDirectory::new("actor-pairing-timeout");
        let receive = directory.path().join("receive");
        fs::create_dir_all(&receive).unwrap();
        let (mut runtime, handle, mut events) =
            CoreRuntime::start(config(directory.path().join("app"), receive))
                .await
                .unwrap();
        let _ = events.recv().await;
        let local = Hex64::from_bytes([0x41; 32]);
        let remote = Hex64::from_bytes([0x42; 32]);
        let peer_id = gridyard_proto::control::hello::peer_id_from_pubkey(&remote.to_bytes());
        let info = ConnectionInfo {
            peer_id,
            peer_pubkey: remote,
            device_name: "silent-peer".to_owned(),
            path_tier: LinkTier::Tier0Direct,
            conn_gen: 1,
            trust: TrustGate::NotPaired {
                detail: gridyard_net::api::NotPairedDetail::Untrusted,
            },
            sas_exporter: SasExporter::from_bytes([0x43; 32]),
        };
        runtime
            .handle_net_event(NetEvent::ConnectionOpened { info })
            .await
            .unwrap();
        runtime
            .handle_net_event(NetEvent::PairFrameReceived {
                frame: gridyard_net::api::PairFrame::Request {
                    peer_id,
                    request: gridyard_proto::control::PairReq {
                        method: gridyard_proto::control::PairMethod::Sas6,
                        peer_id,
                        spake2_msg: None,
                        key_confirm_mac: None,
                    },
                },
            })
            .await
            .unwrap();
        let _pending = events.recv().await.unwrap();
        let _sas = events.recv().await.unwrap();
        let run = tokio::spawn(runtime.run());
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_millis(
            crate::pairing::PAIRING_WAIT_TIMEOUT_MS,
        ))
        .await;
        assert!(matches!(events.recv().await,
            Some(CoreEvent::TrustChanged { peer_id: value, visual_state })
                if value == peer_id.to_string() && visual_state == "Untrusted"));
        assert!(matches!(events.recv().await,
            Some(CoreEvent::PairingFailed { code, .. }) if code == "SasMismatch"));
        handle.command(CoreCommand::Shutdown).await.unwrap();
        assert_eq!(run.await.unwrap().unwrap().orphan_tasks, 0);
        let _ = local;
    }

    #[tokio::test]
    async fn unified_actor_runs_mixed_commands_and_acknowledges_shutdown_after_drain() {
        let directory = TestDirectory::new("actor-loop");
        let receive = directory.path().join("receive");
        fs::create_dir_all(&receive).unwrap();
        let (runtime, handle, mut events) =
            CoreRuntime::start(config(directory.path().join("app"), receive))
                .await
                .unwrap();
        let _ = events.recv().await;
        let (run_result, ()) = tokio::join!(runtime.run(), async {
            handle.command(CoreCommand::RepairTrustStore).await.unwrap();
            handle.command(CoreCommand::StopRelayHost).await.unwrap();
            handle.command(CoreCommand::Shutdown).await.unwrap();
        });
        assert_eq!(run_result.unwrap().orphan_tasks, 0);
        assert!(handle.command(CoreCommand::RepairTrustStore).await.is_err());
    }

    #[tokio::test]
    async fn t026_desktop_boot_restores_validated_preferences_and_respects_overrides()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = TestDirectory::new("boot-prefs");
        let app = directory.path().join("app");
        let saved = directory.path().join("chosen");
        let default = directory.path().join("default");
        fs::create_dir_all(&saved)?;
        let make_config = || config(app.clone(), default.clone());
        let options = DesktopStartOptions::default();
        let (mut runtime, handle, mut events) =
            CoreRuntime::start_desktop(make_config(), options.clone()).await?;
        runtime
            .handle_command(CoreCommand::SetReceiveDir {
                path: saved.to_string_lossy().into_owned(),
            })
            .await?;
        assert_eq!(
            handle.notification_privacy(),
            NotificationPrivacy::HideContent
        );
        for value in [
            PreferenceValue::DeviceName("校内设备".to_owned()),
            PreferenceValue::ResumeQuotaBytes(987_654),
            PreferenceValue::ResumeTtlHours(73),
            PreferenceValue::NotificationPrivacy(NotificationPrivacy::ShowSenderAndCount),
        ] {
            runtime
                .handle_command(CoreCommand::SetPreference {
                    key: value.key().as_str().to_owned(),
                    value: value.to_json(),
                })
                .await?;
        }
        // No Core actor is consuming commands, and the event channel has no capacity left.
        while runtime.events.capacity() > 0 {
            runtime.publish_event(CoreEvent::WebPortalStopped).await?;
        }
        assert_eq!(
            handle.notification_privacy(),
            NotificationPrivacy::ShowSenderAndCount
        );
        while events.try_recv().is_ok() {}
        runtime.shutdown().await?;
        assert_eq!(
            handle.notification_privacy(),
            NotificationPrivacy::HideContent
        );

        let (mut runtime, handle, mut events) =
            CoreRuntime::start_desktop(make_config(), options.clone()).await?;
        assert_eq!(handle.receive_dir().await.as_ref(), Some(&saved));
        assert_eq!(
            handle.notification_privacy(),
            NotificationPrivacy::ShowSenderAndCount
        );
        let limits = restore_desktop_preferences(
            &mut make_config(),
            &options,
            runtime.storage_ref()?.history(),
        )
        .await;
        assert_eq!(limits, (987_654, 73 * 3_600_000));
        let _ = events.try_recv()?;
        runtime.handle_command(CoreCommand::GetPreferences).await?;
        assert!(
            matches!(events.try_recv()?, CoreEvent::PreferencesSnapshot {values}
            if values["receive_dir"] == saved.to_string_lossy().as_ref() && values["device_name"] == "校内设备")
        );
        runtime.shutdown().await?;

        let overrides = DesktopStartOptions {
            receive_dir_overridden: true,
            device_name_overridden: true,
            ..DesktopStartOptions::default()
        };
        let (mut runtime, handle, mut events) =
            CoreRuntime::start_desktop(make_config(), overrides).await?;
        assert_eq!(handle.receive_dir().await.as_ref(), Some(&default));
        let _ = events.try_recv()?;
        runtime.handle_command(CoreCommand::GetPreferences).await?;
        assert!(
            matches!(events.try_recv()?, CoreEvent::PreferencesSnapshot {values}
            if values["receive_dir"] == default.to_string_lossy().as_ref() && values["device_name"] == "runtime-test")
        );
        runtime.shutdown().await?;

        let (runtime, handle, _) = CoreRuntime::start(make_config()).await?;
        assert_eq!(handle.receive_dir().await.as_ref(), Some(&default));
        assert_eq!(runtime.device_name, "runtime-test");
        runtime.shutdown().await?;

        fs::rename(&saved, directory.path().join("moved"))?;
        let (runtime, handle, _) = CoreRuntime::start_desktop(make_config(), options).await?;
        assert_eq!(handle.receive_dir().await.as_ref(), Some(&default));
        assert!(!saved.exists());
        runtime.shutdown().await?;
        Ok(())
    }

    #[tokio::test]
    async fn t026_late_subscriber_gets_live_trust_and_discovery_after_repair()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = TestDirectory::new("live-host");
        let app = directory.path().join("app");
        let dest = directory.path().join("recv");
        fs::create_dir_all(&app)?;
        fs::write(app.join("trust_pins.json"), b"invalid")?;
        let mut cfg = config(app, dest.clone());
        cfg.disco_bind = Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
        let (runtime, handle, mut events) =
            CoreRuntime::start_desktop(cfg, DesktopStartOptions::default()).await?;
        let CoreEvent::Started {
            device_id,
            listen_port,
            trust_store_state,
            ..
        } = events.try_recv()?
        else {
            return Err("missing startup event".into());
        };
        assert_eq!(trust_store_state, "corrupt_or_unreadable");
        let discovery = events.try_recv()?;
        assert!(matches!(
            discovery,
            CoreEvent::DiscoveryStateChanged {
                listening: true,
                ..
            }
        ));
        let actor = tokio::spawn(runtime.run());
        handle.command(CoreCommand::RepairTrustStore).await?;
        let (name, dir) = handle.refresh_host_state().await?;
        assert_eq!(name, "runtime-test");
        assert_eq!(dir.as_ref(), Some(&dest));
        assert_eq!(
            events.try_recv()?,
            CoreEvent::Started {
                device_id,
                listen_port,
                trust_store_state: "healthy".to_owned(),
                history_available: true,
                receive_dir_set: true,
            }
        );
        assert_eq!(events.try_recv()?, discovery);
        handle.command(CoreCommand::Shutdown).await?;
        assert_eq!(actor.await??.orphan_tasks, 0);
        assert!(handle.refresh_host_state().await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn startup_exposes_bounded_command_ack_and_started_event() {
        let directory = TestDirectory::new("channels");
        let app_data = directory.path().join("app");
        let receive = directory.path().join("receive");
        fs::create_dir_all(&receive).expect("create receive directory");
        let (mut runtime, handle, mut events) = CoreRuntime::start(config(app_data, receive))
            .await
            .expect("start runtime");
        let started = events.recv().await.expect("started event");
        assert!(matches!(
            started,
            CoreEvent::Started {
                history_available: true,
                ..
            }
        ));

        let command = tokio::spawn(async move { handle.command(CoreCommand::Shutdown).await });
        let request = runtime.commands.recv().await.expect("command request");
        assert_eq!(request.command().tag(), "shutdown");
        request.reply(Ok(()));
        assert!(command.await.expect("command task").is_ok());
        runtime.shutdown().await.expect("runtime shutdown");
    }

    /// 未认证发现线索必须在 Core 层映射为 `CoreEvent::PeerDiscovered`，而不是被组合根静默丢弃。
    /// 该线索仅作脱敏快照呈现（对端/端口/来源地址），绝不产生信任记录或自动建连。
    #[tokio::test]
    async fn peer_discovered_clue_is_published_as_core_event() {
        let directory = TestDirectory::new("peer-discovered");
        let receive = directory.path().join("receive");
        fs::create_dir_all(&receive).expect("create receive directory");
        let (mut runtime, _handle, mut events) =
            CoreRuntime::start(config(directory.path().join("app"), receive))
                .await
                .expect("start runtime");
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::Started { .. })
        ));

        let peer_id = Hex64::from_bytes([0x7a; 32]);
        let observed: SocketAddr = "192.168.1.21:35100".parse().expect("parse source addr");
        let handled = runtime
            .handle_net_event(NetEvent::PeerDiscovered {
                info: gridyard_net::api::DiscoveredPeer {
                    peer_id,
                    pubkey: Hex64::from_bytes([0x7b; 32]),
                    device_name: "LAB-PC-04".to_owned(),
                    tcp_port: 35100,
                    candidate_addrs: vec![observed],
                    observed_at_ms: 1_700_000_000_000,
                    source: gridyard_net::api::DiscoverySource::Broadcast,
                },
            })
            .await
            .expect("route peer discovered clue");
        assert!(
            handled.is_none(),
            "discovery clue must be consumed by the business router, not re-returned to the host"
        );

        let event = events
            .recv()
            .await
            .expect("published peer_discovered event");
        assert_eq!(
            event,
            CoreEvent::PeerDiscovered {
                peer_id: peer_id.to_hex_string(),
                device_name: "LAB-PC-04".to_owned(),
                tcp_port: 35100,
                address: "192.168.1.21".to_owned(),
                source: Some("broadcast".to_owned()),
            }
        );

        // 未认证线索不得写入任何信任记录。
        let pins = runtime
            .storage()
            .expect("live Storage")
            .trust()
            .inspect()
            .await
            .expect("read trust store");
        assert!(
            pins.iter()
                .all(|pin| pin.peer_id != peer_id.to_hex_string()),
            "peer discovery clue must not create a trust record"
        );

        runtime.shutdown().await.expect("runtime shutdown");
    }

    #[tokio::test]
    async fn shutdown_runs_four_phases_and_rejects_queued_commands() {
        let directory = TestDirectory::new("shutdown-four-phases");
        let app_data = directory.path().join("app");
        let receive = directory.path().join("receive");
        fs::create_dir_all(&receive).expect("create receive directory");
        let probe = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .expect("reserve a portal test port briefly");
        let portal_port = probe.local_addr().expect("read portal test port").port();
        drop(probe);
        let mut runtime_config = config(app_data.clone(), receive);
        runtime_config.web_portal = Some(crate::WebPortalSettings {
            port: portal_port,
            host_local_name: Some("shutdown-test".to_owned()),
        });
        let (runtime, handle, mut events) = CoreRuntime::start(runtime_config)
            .await
            .expect("start runtime and portal");
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::Started { .. })
        ));
        let portal_handle = runtime.portal_handle().expect("portal handle");

        let pending = tokio::spawn({
            let handle = handle.clone();
            async move { handle.command(CoreCommand::Shutdown).await }
        });
        tokio::task::yield_now().await;

        let report = runtime.shutdown().await.expect("runtime shutdown");
        tracing::debug!(
            stop_accept = report.stop_accept_ms,
            net_drain = report.net_drain_ms,
            storage_drain = report.storage_drain_ms,
            exit_ready = report.exit_ready_ms,
            orphan_tasks = report.orphan_tasks,
            "shutdown receipt"
        );
        assert!(report.is_strictly_monotonic());
        assert!(report.net_drain_elapsed_ms() <= 2_000);
        assert_eq!(report.orphan_tasks, 0);
        assert!(portal_handle.info().await.is_err());
        assert!(pending.await.expect("pending command task").is_err());

        let (storage, _) = tokio::task::spawn_blocking(move || Storage::open(&app_data))
            .await
            .expect("storage reopen task")
            .expect("shutdown released the single-instance lock");
        let drain = tokio::task::spawn_blocking(move || storage.shutdown())
            .await
            .expect("storage cleanup task");
        assert!(!drain.history_actor_panicked);
        assert!(!drain.trust_actor_panicked);
    }

    /// 网络阶段失败不阻断后续阶段：网络已在停机前干净移除（模拟网络阶段不可用），
    /// `shutdown` 必须如实返回错误，但仍要排空 Storage FIFO 并在阶段 4 释放 OS 单实例锁，
    /// 以便随后能重新打开 Storage（锁已释放）。
    #[tokio::test]
    async fn shutdown_releases_storage_lock_when_network_is_unavailable() {
        let directory = TestDirectory::new("shutdown-network-unavailable");
        let app_data = directory.path().join("app");
        let receive = directory.path().join("receive");
        fs::create_dir_all(&receive).expect("create receive directory");
        let (mut runtime, _handle, mut events) =
            CoreRuntime::start(config(app_data.clone(), receive))
                .await
                .expect("start runtime");
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::Started { .. })
        ));

        // 先干净停掉真实 Net 并置空，令 `shutdown()` 进入「网络阶段不可用」的失败路径。
        let net = runtime.net.take().expect("runtime owns a net node");
        net.wait().await.expect("standalone net shutdown");

        let error = runtime
            .shutdown()
            .await
            .expect_err("missing network must be reported, never faked as success");
        assert!(
            error.detail.contains("network"),
            "failure must name the network stage, got: {}",
            error.detail
        );

        // 失败仍必须释放单实例锁：重新打开 Storage 成功即证明锁已释放。
        let (storage, _) = tokio::task::spawn_blocking(move || Storage::open(&app_data))
            .await
            .expect("storage reopen task")
            .expect("shutdown released the single-instance lock even on network failure");
        let drain = tokio::task::spawn_blocking(move || storage.shutdown())
            .await
            .expect("storage cleanup task");
        assert!(!drain.history_actor_panicked);
        assert!(!drain.trust_actor_panicked);
    }

    #[tokio::test]
    async fn optional_portal_starts_and_shuts_down_with_runtime() {
        let directory = TestDirectory::new("portal-start");
        let app_data = directory.path().join("app");
        let receive = directory.path().join("receive");
        fs::create_dir_all(&receive).expect("create receive directory");
        let probe = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .expect("reserve a test port briefly");
        let port = probe.local_addr().expect("read test port").port();
        drop(probe);

        let mut config = config(app_data, receive);
        config.web_portal = Some(crate::WebPortalSettings {
            port,
            host_local_name: Some("runtime-test".to_owned()),
        });
        let (mut runtime, handle, mut events) = CoreRuntime::start(config)
            .await
            .expect("start runtime and portal");
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::Started { .. })
        ));
        let portal = runtime.portal_handle().expect("portal handle");
        assert_eq!(portal.info().await.expect("portal info").port, port);
        assert!(
            runtime
                .process_next_portal_event()
                .await
                .expect("adapt portal start event")
        );
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::WebPortalStarted { port: event_port, .. }) if event_port == port
        ));

        let command = tokio::spawn(async move {
            handle
                .command(CoreCommand::WebPortal {
                    action: crate::WebPortalAction::RotatePin,
                })
                .await
        });
        runtime
            .process_next_portal_command()
            .await
            .expect("receive portal control command");
        command
            .await
            .expect("portal command task")
            .expect("rotate portal PIN");
        let pin = runtime
            .portal_handle()
            .expect("portal handle")
            .current_pin()
            .await
            .expect("read rotated PIN for redaction assertion");
        assert!(
            runtime
                .process_next_portal_event()
                .await
                .expect("adapt portal control event")
        );
        let control_event = events.recv().await.expect("portal control DTO");
        assert!(matches!(control_event, CoreEvent::WebPortalStarted { .. }));
        let serialized = serde_json::to_string(&control_event).expect("serialize Core DTO");
        assert!(!serialized.contains(&pin));
        assert!(!serialized.to_ascii_lowercase().contains("pin"));
        runtime.shutdown().await.expect("runtime shutdown");
    }

    #[tokio::test]
    async fn successful_portal_upload_alone_creates_web_recv_history() {
        let directory = TestDirectory::new("portal-upload-history");
        let app_data = directory.path().join("app");
        let receive = directory.path().join("receive");
        fs::create_dir_all(&receive).expect("create receive directory");
        let (mut runtime, _handle, mut events) =
            CoreRuntime::start(config(app_data, receive.clone()))
                .await
                .expect("start runtime");
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::Started { .. })
        ));

        runtime
            .handle_portal_event(PortalEvent::UploadAborted {
                error_code: "BodyTimeout408",
                cleanup_ms: 2,
            })
            .await
            .expect("adapt aborted upload");
        assert_eq!(
            runtime
                .storage()
                .expect("storage open")
                .history()
                .stats()
                .await
                .expect("history stats")
                .transfer_sessions,
            0
        );
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::WebPortalUploadAborted { error_code })
                if error_code == "BodyTimeout408"
        ));

        let invalid = runtime
            .handle_portal_event(PortalEvent::UploadCompleted {
                file_name: receive
                    .join("secret-path.txt")
                    .to_string_lossy()
                    .into_owned(),
                bytes: 4,
                sha256_hex: "a".repeat(64),
            })
            .await
            .expect_err("absolute upload paths must not enter Core DTOs or history");
        assert_eq!(invalid.code, ErrorCode::UnsafePath);
        assert_eq!(
            runtime
                .storage()
                .expect("storage open")
                .history()
                .stats()
                .await
                .expect("history stats")
                .transfer_sessions,
            0
        );

        runtime
            .handle_portal_event(PortalEvent::UploadCompleted {
                file_name: "received.txt".to_owned(),
                bytes: 42,
                sha256_hex: "b".repeat(64),
            })
            .await
            .expect("archive completed web upload");
        let history = runtime.storage().expect("storage open").history();
        let sessions = history
            .list_sessions(SessionFilter::default())
            .await
            .expect("list web upload history");
        assert_eq!(sessions.len(), 1);
        assert_eq!(
            sessions[0].direction,
            gridyard_storage::SessionDirection::WebRecv
        );
        assert_eq!(sessions[0].peer_id, None);
        assert_eq!(sessions[0].terminal_state, TerminalState::PeerSaved);
        let items = history
            .list_transfer_items(sessions[0].session_id.clone())
            .await
            .expect("list web upload item");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].item_state, ItemState::Saved);
        assert_eq!(items[0].rel_path, "received.txt");
        assert_eq!(items[0].final_name.as_deref(), Some("received.txt"));
        let completed = events.recv().await.expect("successful upload DTO");
        assert!(matches!(
            &completed,
            CoreEvent::WebPortalUploadCompleted { file_name, bytes: 42, .. }
                if file_name == "received.txt"
        ));
        let serialized = serde_json::to_string(&completed).expect("serialize Core DTO");
        assert!(!serialized.contains(&receive.to_string_lossy().into_owned()));
        runtime.shutdown().await.expect("runtime shutdown");
    }

    #[tokio::test]
    async fn lagged_portal_broadcast_is_reported_and_receiver_recovers() {
        let directory = TestDirectory::new("portal-lag");
        let receive = directory.path().join("receive");
        fs::create_dir_all(&receive).expect("create receive directory");
        let (mut runtime, _handle, mut events) =
            CoreRuntime::start(config(directory.path().join("app"), receive))
                .await
                .expect("start runtime");
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::Started { .. })
        ));

        let (sender, mut receiver) = broadcast::channel(1);
        sender
            .send(PortalEvent::PinLocked {
                locked_until_ms: 10,
            })
            .expect("first test broadcast");
        sender
            .send(PortalEvent::PinUnlocked)
            .expect("second test broadcast");
        let lagged = receiver.recv().await;
        assert!(matches!(
            &lagged,
            Err(broadcast::error::RecvError::Lagged(1))
        ));
        assert!(
            runtime
                .handle_portal_receive(lagged)
                .await
                .expect("report lagged portal events")
        );
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::Error { code, detail, .. })
                if code == ErrorCode::IoError.code()
                    && detail.contains("status events were skipped")
        ));
        assert!(
            runtime
                .handle_portal_receive(receiver.recv().await)
                .await
                .expect("process retained portal event")
        );
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::WebPortalPinUnlocked)
        ));
        runtime.shutdown().await.expect("runtime shutdown");
    }

    #[tokio::test]
    async fn portal_state_events_map_to_redacted_core_dtos() {
        let directory = TestDirectory::new("portal-events");
        let receive = directory.path().join("receive");
        fs::create_dir_all(&receive).expect("create receive directory");
        let (mut runtime, _handle, mut events) =
            CoreRuntime::start(config(directory.path().join("app"), receive))
                .await
                .expect("start runtime");
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::Started { .. })
        ));

        runtime
            .handle_portal_event(PortalEvent::CertificateReSigned {
                fingerprint_hex: "a".repeat(64),
            })
            .await
            .expect("adapt certificate event");
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::WebPortalCertificateChanged { fingerprint_hex })
                if fingerprint_hex == "a".repeat(64)
        ));
        runtime
            .handle_portal_event(PortalEvent::PinLocked {
                locked_until_ms: 123,
            })
            .await
            .expect("adapt PIN lock event");
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::WebPortalPinLocked {
                locked_until_ms: 123
            })
        ));
        runtime
            .handle_portal_event(PortalEvent::SessionAuthorized { verified: false })
            .await
            .expect("adapt authorization event");
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::WebPortalSessionAuthorized { verified: false })
        ));
        runtime
            .handle_portal_event(PortalEvent::CompatEnabled {
                port: 8080,
                expires_at_ms: 456,
            })
            .await
            .expect("adapt compatibility enable event");
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::WebPortalCompatChanged {
                enabled: true,
                port: Some(8080),
                expires_at_ms: Some(456),
            })
        ));
        runtime
            .handle_portal_event(PortalEvent::CompatDisabled)
            .await
            .expect("adapt compatibility disable event");
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::WebPortalCompatChanged {
                enabled: false,
                port: None,
                expires_at_ms: None,
            })
        ));
        runtime
            .handle_portal_event(PortalEvent::Stopped)
            .await
            .expect("adapt stopped event");
        assert!(matches!(events.try_recv(), Ok(CoreEvent::WebPortalStopped)));
        runtime.shutdown().await.expect("runtime shutdown");
    }

    #[test]
    fn portal_errors_keep_the_code_but_redact_detail() {
        let mapped = portal_error(PortalError::new(
            ErrorCode::IoError,
            "/home/alice/app PIN=123456 Bearer=secret BEGIN PRIVATE KEY",
        ));
        assert_eq!(mapped.code, ErrorCode::IoError);
        assert_eq!(mapped.detail, "web portal operation failed");
        assert!(!mapped.detail.contains("/home/"));
        assert!(!mapped.detail.contains("123456"));
        assert!(!mapped.detail.contains("secret"));
        assert!(!mapped.detail.contains("PRIVATE KEY"));
    }

    fn test_manifest(session_id: SessionId) -> Arc<TransferReq> {
        let core = ManifestCore {
            is_directory: false,
            root_name: "entry.txt".to_owned(),
            empty_dirs: Vec::new(),
            total_files: 1,
            total_bytes: 0,
            files: vec![ManifestFile {
                index: 0,
                rel_path: "entry.txt".to_owned(),
                size: 0,
                blake3_root: gridyard_proto::data::blake3_root_from_hashes(&[]),
                chunk_size: gridyard_proto::data::DEFAULT_CHUNK_SIZE,
            }],
        };
        Arc::new(TransferReq {
            session_id,
            transfer_generation: 1,
            manifest_id: core.manifest_id().expect("manifest id"),
            is_directory: core.is_directory,
            root_name: core.root_name,
            empty_dirs: core.empty_dirs,
            total_files: core.total_files,
            total_bytes: core.total_bytes,
            files: core.files,
        })
    }

    fn target(index: u8) -> FanoutTarget {
        FanoutTarget {
            peer_id: Hex64::from_bytes([index; 32]),
            pubkey: Hex64::from_bytes([index.wrapping_add(20); 32]),
            device_name: format!("device-{index}"),
            addresses: vec!["127.0.0.1:35100".parse().expect("test address")],
            reachable: true,
        }
    }

    fn connection(info_for: &FanoutTarget) -> ConnectionInfo {
        ConnectionInfo {
            peer_id: info_for.peer_id,
            peer_pubkey: info_for.pubkey,
            device_name: info_for.device_name.clone(),
            path_tier: LinkTier::Tier0Direct,
            conn_gen: 1,
            trust: TrustGate::TrustedMatch,
            sas_exporter: SasExporter::from_bytes([9; 32]),
        }
    }

    #[tokio::test]
    async fn fanout_command_reports_all_offline_without_history() {
        let directory = TestDirectory::new("offline-fanout");
        let app_data = directory.path().join("app");
        let receive = directory.path().join("receive");
        fs::create_dir_all(&receive).expect("create receive directory");
        let source = directory.path().join("payload.bin");
        fs::write(&source, b"offline target").expect("write source file");
        let probe = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .expect("reserve an unused test port");
        let port = probe.local_addr().expect("read test port").port();
        drop(probe);

        let (mut runtime, handle, _events) = CoreRuntime::start(config(app_data, receive))
            .await
            .expect("start runtime");
        let command = tokio::spawn(async move {
            handle
                .command(CoreCommand::BroadcastFiles {
                    targets: vec![DtoTarget {
                        peer_id: Hex64::from_bytes([88; 32]).to_hex_string(),
                        addresses: vec![Ipv4Addr::LOCALHOST.to_string()],
                        tcp_port: port,
                    }],
                    sources: vec![source.to_string_lossy().into_owned()],
                })
                .await
        });
        runtime
            .process_next_transfer_command()
            .await
            .expect("receive broadcast command");
        let result = command.await;
        assert!(
            matches!(&result, Ok(Err(error)) if matches!(error.code, ErrorCode::IoError | ErrorCode::NoReachablePath)),
            "{result:?}"
        );
        assert!(runtime.ledger.active().is_empty());
        assert_eq!(
            runtime
                .storage()
                .expect("storage open")
                .history()
                .stats()
                .await
                .expect("history stats")
                .transfer_sessions,
            0
        );
        runtime.shutdown().await.expect("runtime shutdown");
    }

    #[tokio::test]
    async fn fanout_no_authorized_targets_preserves_first_failure() {
        let peer = target(7);
        let mut info = connection(&peer);
        info.trust = TrustGate::TrustedMismatch;
        let connected = HashMap::from([(peer.peer_id, info)]);
        let sessions = [
            FanoutSession {
                target: peer,
                session_id: SessionId::from_bytes([7; 16]),
            },
            FanoutSession {
                target: target(8),
                session_id: SessionId::from_bytes([8; 16]),
            },
        ];
        let (net_tx, mut net_rx) = mpsc::channel(1);
        let (event_tx, _events) = mpsc::channel(2);
        let mut ledger = TransferLedger::new();
        let result = start_fanout_sessions(
            &net_tx,
            &event_tx,
            &mut ledger,
            &sessions,
            &connected,
            &[],
            None,
        )
        .await;
        assert!(matches!(result, Err(err) if err.code == ErrorCode::TrustMismatch));
        assert!(net_rx.try_recv().is_err());
        assert!(ledger.active().is_empty());
    }

    #[tokio::test]
    async fn batch_dropped_net_ack_is_not_a_retryable_failure() -> Result<(), CoreError> {
        let sessions = [1, 2, 3].map(|idx| FanoutSession {
            target: target(idx),
            session_id: SessionId::from_bytes([idx; 16]),
        });
        let connected = sessions
            .iter()
            .map(|session| (session.target.peer_id, connection(&session.target)))
            .collect();
        let (net, mut commands) = mpsc::channel(3);
        let (events, mut observed) = mpsc::channel(3);
        let mut ledger = TransferLedger::new();
        let mut outcomes = BatchOutcomes::new();
        let launch = start_fanout_sessions(
            &net,
            &events,
            &mut ledger,
            &sessions,
            &connected,
            &[],
            Some(&mut outcomes),
        );
        let respond = async {
            for (index, session) in sessions.iter().enumerate() {
                let Some(NetCommand::SendTransferWithSession {
                    session_id, reply, ..
                }) = commands.recv().await
                else {
                    return false;
                };
                assert_eq!(session_id, session.session_id);
                match index {
                    0 => drop(reply),
                    1 => {
                        let _ =
                            reply.send(Err(NetError::new(ErrorCode::NoReachablePath, "offline")));
                    }
                    _ => {
                        let _ = reply.send(Ok(TransferStart {
                            session_id,
                            transfer_generation: 1,
                            request: test_manifest(session_id),
                        }));
                    }
                }
            }
            true
        };
        let (result, complete) = tokio::join!(launch, respond);
        result?;
        assert!(complete);
        assert!(matches!(
            outcomes.get(&sessions[0].target.peer_id),
            Some(Err(StartFailure::Unknown))
        ));
        assert!(matches!(
            outcomes.get(&sessions[1].target.peer_id),
            Some(Err(StartFailure::Known(ErrorCode::NoReachablePath)))
        ));
        assert!(
            matches!(outcomes.get(&sessions[2].target.peer_id), Some(Ok(id)) if *id == sessions[2].session_id)
        );
        assert!(
            matches!(observed.try_recv(), Ok(CoreEvent::TransferStarted {session_id, ..}) if session_id == sessions[2].session_id.to_hex_string())
        );
        assert!(observed.try_recv().is_err());
        Ok(())
    }

    #[tokio::test]
    async fn fanout_one_target_failure_does_not_stop_other_target() {
        let first_target = target(1);
        let second_target = target(2);
        let first = FanoutSession {
            target: first_target.clone(),
            session_id: SessionId::from_bytes([1; 16]),
        };
        let second = FanoutSession {
            target: second_target.clone(),
            session_id: SessionId::from_bytes([2; 16]),
        };
        let connected = HashMap::from([
            (first_target.peer_id, connection(&first_target)),
            (second_target.peer_id, connection(&second_target)),
        ]);
        let (net_tx, mut net_rx) = mpsc::channel(4);
        let (event_tx, mut event_rx) = mpsc::channel(4);
        let sources = vec![TransferSource::File {
            path: PathBuf::from("/tmp/entry.txt"),
        }];
        let failed_id = first.session_id;
        let accepted_id = second.session_id;
        let fake_net = tokio::spawn(async move {
            for _ in 0..2 {
                let Some(NetCommand::SendTransferWithSession {
                    session_id, reply, ..
                }) = net_rx.recv().await
                else {
                    panic!("expected preallocated transfer command");
                };
                if session_id == failed_id {
                    let _ = reply.send(Err(NetError::new(
                        ErrorCode::NoReachablePath,
                        "injected_target_failure",
                    )));
                } else {
                    let _ = reply.send(Ok(TransferStart {
                        session_id,
                        transfer_generation: 1,
                        request: test_manifest(session_id),
                    }));
                }
            }
        });

        let mut ledger = TransferLedger::new();
        start_fanout_sessions(
            &net_tx,
            &event_tx,
            &mut ledger,
            &[first, second],
            &connected,
            &sources,
            None,
        )
        .await
        .expect("dispatch continues after an individual target failure");
        fake_net.await.expect("fake network task");

        let active = ledger.active();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].session_id, accepted_id);
        assert!(active[0].manifest.is_some());
        assert!(matches!(
            event_rx.recv().await,
            Some(CoreEvent::Error { session_id: Some(id), .. }) if id == failed_id.to_hex_string()
        ));
        assert!(matches!(
            event_rx.recv().await,
            Some(CoreEvent::TransferStarted {
                session_id,
                transfer_generation: 1,
                ..
            }) if session_id == accepted_id.to_hex_string()
        ));
    }

    #[tokio::test]
    async fn t026_reconnect_replays_live_peer_tiers_only() -> Result<(), Box<dyn std::error::Error>>
    {
        let directory = TestDirectory::new("reconnect-live-peers");
        let receive = directory.path().join("receive");
        fs::create_dir_all(&receive)?;
        let (mut runtime, handle, mut events) =
            CoreRuntime::start(config(directory.path().join("app"), receive)).await?;
        let _ = events.try_recv()?;
        let mut relay = connection(&target(7));
        relay.path_tier = LinkTier::Tier2PeerRelay;
        let direct = connection(&target(8));
        runtime.pairing.record_connection(relay.clone());
        runtime.pairing.record_connection(direct.clone());
        runtime.sync_peer_connection_events().await?;
        let relay_event = events.try_recv()?;
        let policy_event = events.try_recv()?;
        assert!(matches!(
            &policy_event,
            CoreEvent::RelayChatPolicyChanged {
                state: RelayChatState::Forbid,
                session_id: 1,
                ..
            }
        ));
        let direct_event = events.try_recv()?;
        assert!(matches!(&relay_event, CoreEvent::PeerConnectionChanged {
            connected: true, path_tier: Some(tier), ..
        } if tier == "Tier2PeerRelay"));
        assert!(matches!(&direct_event, CoreEvent::PeerConnectionChanged {
            connected: true, path_tier: Some(tier), ..
        } if tier == "Tier0Direct"));

        // Simulate losing the first subscription. The third refresh must not
        // recover a peer from earlier events or the persisted last_tier cache.
        for remaining in (0..=2).rev() {
            let (snapshot, _) = tokio::time::timeout(Duration::from_secs(2), async {
                tokio::join!(handle.refresh_host_state(), runtime.process_next_command())
            })
            .await?;
            snapshot?;
            assert!(matches!(events.try_recv()?, CoreEvent::Started { .. }));
            assert!(matches!(
                events.try_recv()?,
                CoreEvent::DiscoveryStateChanged { .. }
            ));
            assert!(matches!(
                events.try_recv()?,
                CoreEvent::RelayHostChanged {
                    listening: false,
                    ..
                }
            ));
            if remaining > 0 {
                assert_eq!(events.try_recv()?, relay_event);
                assert_eq!(events.try_recv()?, policy_event);
            }
            if remaining == 2 {
                assert_eq!(events.try_recv()?, direct_event);
            }
            runtime.sync_peer_connection_events().await?;
            assert!(events.try_recv().is_err());
            if remaining > 0 {
                let peer_id = if remaining == 2 {
                    direct.peer_id
                } else {
                    relay.peer_id
                };
                runtime.pairing.remove_connection(&peer_id);
                runtime.sync_peer_connection_events().await?;
                assert_eq!(
                    events.try_recv()?,
                    CoreEvent::PeerConnectionChanged {
                        peer_id: peer_id.to_hex_string(),
                        path_tier: None,
                        connected: false,
                    }
                );
            }
        }
        runtime.shutdown().await?;
        Ok(())
    }

    #[tokio::test]
    async fn sync_peer_connection_events_tracks_open_dedup_tier_change_and_close() {
        let directory = TestDirectory::new("sync-peer-tiers");
        let receive = directory.path().join("receive");
        fs::create_dir_all(&receive).expect("create receive directory");
        let (mut runtime, _handle, mut events) =
            CoreRuntime::start(config(directory.path().join("app"), receive))
                .await
                .expect("start runtime");
        let _ = events.recv().await.expect("started event");

        let peer = target(7);
        let mut info = connection(&peer);
        info.path_tier = LinkTier::Tier2PeerRelay;
        runtime.pairing.record_connection(info.clone());
        runtime
            .sync_peer_connection_events()
            .await
            .expect("sync opened relay connection");
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::PeerConnectionChanged {
                peer_id,
                path_tier: Some(tier),
                connected: true,
            }) if peer_id == peer.peer_id.to_hex_string() && tier == "Tier2PeerRelay"
        ));

        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::RelayChatPolicyChanged {
                state: RelayChatState::Forbid,
                session_id: 1,
                ..
            })
        ));
        runtime
            .sync_peer_connection_events()
            .await
            .expect("deduplicate identical tier");
        assert!(events.try_recv().is_err());

        info.conn_gen = 2;
        info.path_tier = LinkTier::Tier0Direct;
        runtime.pairing.record_connection(info);
        runtime
            .sync_peer_connection_events()
            .await
            .expect("sync tier upgrade");
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::PeerConnectionChanged {
                peer_id,
                path_tier: Some(tier),
                connected: true,
            }) if peer_id == peer.peer_id.to_hex_string() && tier == "Tier0Direct"
        ));

        runtime.pairing.remove_connection(&peer.peer_id);
        runtime
            .sync_peer_connection_events()
            .await
            .expect("sync disconnect");
        assert!(matches!(
            events.recv().await,
            Some(CoreEvent::PeerConnectionChanged {
                peer_id,
                path_tier: None,
                connected: false,
            }) if peer_id == peer.peer_id.to_hex_string()
        ));

        runtime.shutdown().await.expect("shutdown runtime");
    }

    #[tokio::test]
    async fn ledger_writes_only_hard_terminal_and_keeps_published_items() {
        let directory = TestDirectory::new("terminal-ledger");
        let app_data = directory.path().join("app");
        let receive = directory.path().join("receive");
        fs::create_dir_all(&receive).expect("create receive directory");
        let (mut runtime, _handle, _events) = CoreRuntime::start(config(app_data, receive))
            .await
            .expect("start runtime");
        let session_id = SessionId::from_bytes([3; 16]);
        runtime.ledger.register_outgoing(
            session_id,
            Hex64::from_bytes([4; 32]),
            Hex64::from_bytes([5; 32]),
            "peer-device".to_owned(),
            LinkTier::Tier0Direct,
            10,
        );
        runtime
            .ledger
            .set_manifest(&session_id, test_manifest(session_id))
            .expect("set transfer manifest");

        runtime
            .handle_net_event(NetEvent::TransferChanged {
                update: TransferUpdate::ItemSaved {
                    session_id,
                    file_index: 0,
                    final_name: "entry.txt".to_owned(),
                },
            })
            .await
            .expect("record published item");
        let history = runtime.storage().expect("storage open").history();
        assert_eq!(
            history
                .stats()
                .await
                .expect("history stats")
                .transfer_sessions,
            0,
            "non-terminal updates must not create history"
        );

        runtime
            .handle_net_event(NetEvent::TransferChanged {
                update: TransferUpdate::StateChanged {
                    session_id,
                    state: TransferState::PeerSaved,
                    counts: EntryCounts {
                        saved: 1,
                        failed: 0,
                        incomplete: 0,
                    },
                    error: None,
                },
            })
            .await
            .expect("archive hard terminal");
        let history = runtime.storage().expect("storage open").history();
        let sessions = history
            .list_sessions(SessionFilter::default())
            .await
            .expect("list archived sessions");
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].terminal_state, TerminalState::PeerSaved);
        let items = history
            .list_transfer_items(session_id.to_hex_string())
            .await
            .expect("list archived items");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].item_state, ItemState::Saved);
        assert_eq!(items[0].final_name.as_deref(), Some("entry.txt"));
        // 回归：归档成功后必须从台账移除该已终结会话，避免 `SessionRecord`（含清单 `Arc` 与
        // `saved` 表）随运行时长无界累积（此前生产路径从不调用 `TransferLedger::remove`）。
        assert!(
            runtime.ledger.get(&session_id).is_none(),
            "archived terminal session must be removed from the ledger"
        );
        assert!(
            runtime.ledger.active().is_empty(),
            "no active session should remain after a hard terminal"
        );
        // 归档后同会话的迟到终态回调视为未知而静默忽略，不会被重新归档或复活。
        runtime
            .handle_net_event(NetEvent::TransferChanged {
                update: TransferUpdate::StateChanged {
                    session_id,
                    state: TransferState::PeerSaved,
                    counts: EntryCounts {
                        saved: 1,
                        failed: 0,
                        incomplete: 0,
                    },
                    error: None,
                },
            })
            .await
            .expect("late terminal callback after removal is ignored");
        let history = runtime.storage().expect("storage open").history();
        assert_eq!(
            history
                .stats()
                .await
                .expect("history stats")
                .transfer_sessions,
            1,
            "late duplicate terminal must not archive a second row"
        );
        runtime.shutdown().await.expect("runtime shutdown");
    }

    #[tokio::test]
    async fn shutdown_receipt_reports_real_net_orphan_task_ledger() {
        // 回归：`ShutdownReport::orphan_tasks` 不再是恒为 0 的字面量——测试构建下它由阶段 2
        // 汇合后组合根内部 NetNode 的真实 `live_task_count()` 读出。先启动一个中继宿主，向 net
        // 的统一 `TaskOwner` 登记真实后台任务（证明停机前确有待汇合任务），再验证收据实测为 0。
        let directory = TestDirectory::new("orphan-ledger");
        let app_data = directory.path().join("app");
        let receive = directory.path().join("receive");
        fs::create_dir_all(&receive).expect("create receive directory");
        let mut cfg = config(app_data, receive);
        cfg.relay_host_enabled = true;
        let (runtime, _handle, _events) = CoreRuntime::start(cfg).await.expect("start runtime");
        let (reply, acknowledgement) = oneshot::channel();
        runtime
            .net_handle()
            .command_tx()
            .send(NetCommand::StartRelayHost { reply })
            .await
            .expect("send StartRelayHost");
        acknowledgement
            .await
            .expect("relay host acknowledgement")
            .expect("relay host authorized and started");
        let live_before = runtime
            .net
            .as_ref()
            .expect("runtime owns a live NetNode")
            .live_task_count();
        assert!(
            live_before > 0,
            "NetNode must own live background tasks before shutdown (got {live_before})"
        );
        let report = runtime.shutdown().await.expect("four-phase shutdown");
        assert_eq!(
            report.orphan_tasks, 0,
            "receipt must report zero live net tasks after stage-2 join"
        );
    }

    #[tokio::test]
    async fn portal_start_failure_joins_net_and_releases_storage_lock() {
        let directory = TestDirectory::new("portal-rollback");
        let app_data = directory.path().join("app");
        let receive = directory.path().join("receive");
        fs::create_dir_all(&receive).expect("create receive directory");
        let mut config = config(app_data.clone(), receive);
        config.web_portal = Some(crate::WebPortalSettings {
            port: 80,
            host_local_name: Some("runtime-test".to_owned()),
        });

        let error = CoreRuntime::start(config)
            .await
            .err()
            .expect("invalid portal must fail");
        assert_eq!(error.code, ErrorCode::ProtocolViolation);
        let (storage, _) = Storage::open(&app_data).expect("startup rollback released lock");
        let report = storage.shutdown();
        assert!(!report.history_actor_panicked);
        assert!(!report.trust_actor_panicked);
    }
}
