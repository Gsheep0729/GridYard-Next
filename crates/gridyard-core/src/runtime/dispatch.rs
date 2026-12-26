// SPDX-License-Identifier: MIT OR Apache-2.0
//! The single command router and host-driven Core actor loop.

use std::sync::Arc;

use gridyard_net::{NetError, TransferDecision};
use gridyard_proto::control::{ChatAckStatus, LinkTier, RelayInvite, RelayRole, RelayTicket};
use gridyard_storage::{
    ChatDeliveryState, ChatDirection, ChatMessage, ChatPathTier, PeerCacheUpsert, PeerTier,
    TrustState,
};

use super::*;
use crate::ledger::IncomingRegistration;
use crate::{DtoFile, ShutdownReport};

enum Input {
    Command(Option<CoreRequest>),
    Network(Option<NetEvent>),
    Portal(Result<PortalEvent, broadcast::error::RecvError>),
    PairingTimeout,
    TrustRefresh(Result<(), NetError>),
}

impl CoreRuntime {
    /// Run the serialized Core actor until Shutdown or all command senders close. Every receive
    /// branch is cancellation-safe; no partially executed command or I/O future is discarded.
    pub async fn run(mut self) -> Result<ShutdownReport, CoreError> {
        let result = self.drive().await;
        let shutdown = self.shutdown().await;
        match result {
            Ok(Some(request)) => {
                request.reply(shutdown.as_ref().map(|_| ()).map_err(Clone::clone));
                shutdown
            }
            Ok(None) => shutdown,
            Err(error) => Err(error),
        }
    }

    async fn drive(&mut self) -> Result<Option<CoreRequest>, CoreError> {
        let mut portal_open = self.portal.is_some();
        let mut network_open = true;
        loop {
            if self.shutdown_requested {
                return Ok(None);
            }
            if let Some(event) = self.pairing.pop_deferred_net_event() {
                self.handle_net_event(event).await?;
                self.sync_peer_connection_events().await?;
                continue;
            }
            let pairing_remaining = self.pairing.timeout_remaining_ms();
            let input = tokio::select! {
                biased;
                _ = sleep(Duration::from_millis(pairing_remaining.unwrap_or(0))), if pairing_remaining.is_some() => Input::PairingTimeout,
                refresh = self.pairing.next_trust_refresh() => Input::TrustRefresh(refresh),
                command = self.commands.recv() => Input::Command(command),
                event = self.net_events.recv(), if network_open => Input::Network(event),
                event = async {
                    match self.portal.as_mut() {
                        Some(portal) => portal.events().recv().await,
                        None => std::future::pending().await,
                    }
                }, if portal_open => Input::Portal(event),
            };
            match input {
                Input::Command(Some(request)) => {
                    if matches!(request.command(), CoreCommand::Shutdown) {
                        return Ok(Some(request));
                    }
                    self.execute_request(request).await;
                    portal_open = self.portal.is_some();
                }
                Input::Command(None) => return Ok(None),
                Input::Network(Some(event)) => {
                    self.handle_net_event(event).await?;
                }
                Input::Network(None) => network_open = false,
                Input::Portal(event) => {
                    portal_open = self.handle_portal_receive(event).await?;
                }
                Input::PairingTimeout => {
                    let trust = self
                        .storage
                        .as_ref()
                        .ok_or_else(|| CoreError::new(ErrorCode::IoError, "storage is shut down"))?
                        .trust();
                    self.pairing
                        .expire_active_timeout(trust, self.net_handle.command_tx(), &self.events)
                        .await?;
                }
                Input::TrustRefresh(refresh) => {
                    let trust = self
                        .storage
                        .as_ref()
                        .ok_or_else(|| CoreError::new(ErrorCode::IoError, "storage is shut down"))?
                        .trust();
                    if let Err(error) = self
                        .pairing
                        .finish_trust_refresh(
                            refresh,
                            trust,
                            self.net_handle.command_tx(),
                            &self.events,
                        )
                        .await
                    {
                        tracing::warn!(
                            target: "gridyard_core::pairing",
                            code = error.code.code(),
                            "pairing trust refresh failed; connection rolled back and Core stays alive"
                        );
                    }
                    let paired_ids: Vec<Hex64> = self
                        .pairing
                        .connection_tiers()
                        .into_iter()
                        .map(|(peer_id, _)| peer_id)
                        .collect();
                    for peer_id in paired_ids {
                        self.sync_paired_peer_from_live(peer_id, true).await;
                    }
                }
            }
            self.sync_peer_connection_events().await?;
        }
    }

    pub(super) async fn sync_peer_connection_events(&mut self) -> Result<(), CoreError> {
        self.publish_peer_connections(false).await
    }

    /// A newly subscribed WebView has no previous connection state. Replay every
    /// live tier without treating unchanged connections as new peer activity.
    pub(super) async fn publish_peer_connections(&mut self, replay: bool) -> Result<(), CoreError> {
        let live = self.pairing.connection_tiers(); // already sorted by peer id
        let current: std::collections::HashSet<_> = live.iter().map(|(peer, _)| *peer).collect();
        let mut closed: Vec<Hex64> = self
            .last_reported_tiers
            .keys()
            .copied()
            .filter(|peer_id| !current.contains(peer_id))
            .collect();
        closed.sort_by_key(Hex64::to_hex_string);
        for peer_id in closed {
            self.last_reported_tiers.remove(&peer_id);
            self.relay_policies.remove(&peer_id);
            self.sync_paired_peer_from_live(peer_id, false).await;
            self.publish_event(CoreEvent::PeerConnectionChanged {
                peer_id: peer_id.to_hex_string(),
                path_tier: None,
                connected: false,
            })
            .await?;
        }
        for (peer_id, tier) in live {
            let Some(info) = self.pairing.connection(&peer_id) else {
                continue;
            };
            let conn_gen = info.conn_gen;
            let new_relay = tier.is_relay()
                && self
                    .relay_policies
                    .get(&peer_id)
                    .is_none_or(|p| p.conn_gen != conn_gen);
            if new_relay {
                self.relay_policies
                    .insert(peer_id, RelayChatSnapshot::initial(conn_gen));
            } else if !tier.is_relay() {
                self.relay_policies.remove(&peer_id);
            }
            if new_relay || self.last_reported_tiers.get(&peer_id) != Some(&tier) {
                self.last_reported_tiers.insert(peer_id, tier);
                self.sync_paired_peer_from_live(peer_id, false).await;
            } else if !replay {
                continue;
            }
            self.publish_event(CoreEvent::PeerConnectionChanged {
                peer_id: peer_id.to_hex_string(),
                path_tier: Some(crate::pairing_actor::link_tier_name(tier).to_owned()),
                connected: true,
            })
            .await?;
            if let Some(snapshot) = self.relay_policies.get(&peer_id).copied() {
                self.publish_chat_policy(peer_id, snapshot).await?;
            }
        }
        Ok(())
    }

    async fn publish_chat_policy(
        &self,
        peer_id: Hex64,
        snapshot: RelayChatSnapshot,
    ) -> Result<(), CoreError> {
        self.publish_event(CoreEvent::RelayChatPolicyChanged {
            peer_id: peer_id.to_hex_string(),
            session_id: snapshot.conn_gen,
            state: snapshot.state,
        })
        .await
    }

    async fn apply_chat_policy(
        &mut self,
        peer_id: Hex64,
        snapshot: RelayChatSnapshot,
        local: bool,
    ) -> Result<(), CoreError> {
        let Some(info) = self.pairing.connection(&peer_id) else {
            return Ok(());
        };
        if !info.path_tier.is_relay() || info.conn_gen != snapshot.conn_gen {
            return Ok(());
        }
        self.sync_peer_connection_events().await?;
        let Some(previous) = self.relay_policies.get(&peer_id) else {
            return Ok(());
        };
        if snapshot.revision < previous.revision
            || (!local
                && (snapshot.revision == previous.revision
                    || (previous.state == RelayChatState::Forbid
                        && snapshot.state != RelayChatState::Forbid)))
        {
            return Ok(());
        }
        if snapshot.state != RelayChatState::Forbid
            && self.authorized_connection(peer_id).await?.is_none()
        {
            return Ok(());
        }
        self.relay_policies.insert(peer_id, snapshot);
        self.publish_chat_policy(peer_id, snapshot).await
    }

    async fn set_relay_chat_policy(
        &mut self,
        peer_id: Hex64,
        conn_gen: u64,
        allow: bool,
    ) -> Result<(), CoreError> {
        let Some(info) = self.authorized_connection(peer_id).await? else {
            return Err(CoreError::new(
                ErrorCode::TrustRequired,
                "no trusted relay connection",
            ));
        };
        if info.conn_gen != conn_gen {
            return Err(CoreError::new(
                ErrorCode::StaleGeneration,
                "stale relay connection",
            ));
        }
        if !info.path_tier.is_relay() {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "relay connection required",
            ));
        }
        let (reply, response) = oneshot::channel();
        self.net_handle
            .command_tx()
            .send(NetCommand::SetRelayChatPolicy {
                peer_id,
                conn_gen,
                allow,
                reply,
            })
            .await
            .map_err(|_| channel_closed())?;
        if !allow && let Some(current) = self.relay_policies.get_mut(&peer_id) {
            current.state = RelayChatState::Forbid;
        }
        let snapshot = self.await_net_reply(response).await?;
        self.apply_chat_policy(peer_id, snapshot, true).await
    }

    pub(super) async fn execute_request(&mut self, mut request: CoreRequest) {
        if let Some(host_query) = request.host_query.take() {
            match host_query {
                HostQuery::ResolveSavedItem {
                    session_id,
                    item_index,
                    require_complete_file,
                    reply,
                } => {
                    let result = match self.storage.as_ref() {
                        Some(storage) => {
                            wave2_handlers::resolve_saved_item_for_host(
                                storage.history(),
                                &self.live_receive_dir,
                                self.receive_dir_anchor.clone(),
                                &session_id,
                                item_index,
                                require_complete_file,
                            )
                            .await
                        }
                        None => Err(CoreError::new(
                            ErrorCode::HistoryStoreCorrupt,
                            "storage unavailable",
                        )),
                    };
                    let _ = reply.send(result);
                }
                HostQuery::RefreshState { reply } => {
                    let _ = reply.send(self.refresh_host_state().await);
                }
            }
            request.reply(Ok(()));
            return;
        }
        if matches!(request.command(), CoreCommand::ExportBackupSummary) {
            let result = self.export_backup_summary().await;
            request.reply_summary(result);
            return;
        }
        let result = self.handle_command(request.command().clone()).await;
        request.reply(result);
    }

    pub(super) async fn export_backup_summary(&self) -> Result<BackupSummaryDto, CoreError> {
        let summary = self
            .storage_ref()?
            .history()
            .export_backup_summary()
            .await
            .map_err(storage_error)?;
        Ok(BackupSummaryDto {
            schema_version: summary.schema_version,
            exported_at_ms: summary.exported_at_ms,
            exclude_secrets: true,
            requires_repairing_on_import: true,
            preferences: BackupSummaryPreferencesDto {
                device_name: self.device_name.clone(),
                material_mode: summary.preferences.material_mode,
                compat_publish_mode: self.compat_publish_mode.load(Ordering::SeqCst),
                receive_dir: self
                    .receive_dir
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned()),
            },
            session_count: summary.session_count,
            chat_count: summary.chat_count,
        })
    }

    /// Apply an already-received command using the same exhaustive router as all queue consumers.
    /// Shutdown marks this host-driven runtime for shutdown; `run` also awaits the four phases.
    pub async fn handle_command(&mut self, command: CoreCommand) -> Result<(), CoreError> {
        command.validate()?;
        match command {
            command @ (CoreCommand::StartPairing { .. }
            | CoreCommand::ConfirmPairing { .. }
            | CoreCommand::ReportPairingMismatch { .. }
            | CoreCommand::CancelPairing { .. }) => self.handle_pairing_command(command).await,
            command @ (CoreCommand::SendFiles { .. }
            | CoreCommand::BroadcastFiles { .. }
            | CoreCommand::BroadcastBatch(_)) => self.handle_transfer_command(command).await,
            command @ CoreCommand::WebPortal { .. } => self.handle_portal_command(command).await,
            command @ CoreCommand::Probe { .. } => self.handle_probe_command(command).await,
            CoreCommand::SetRelayChatPolicy {
                peer_id,
                session_id,
                allow,
            } => {
                self.set_relay_chat_policy(parse_peer(&peer_id)?, session_id, allow)
                    .await
            }
            CoreCommand::RevokeTrust { peer_id } => {
                let peer_id = parse_peer(&peer_id)?;
                self.storage_ref()?
                    .trust()
                    .revoke(peer_id.to_hex_string())
                    .await
                    .map_err(|error| storage_error(error.into()))?;
                self.net_handle
                    .command_tx()
                    .send(NetCommand::DisconnectPeer { peer_id })
                    .await
                    .map_err(|_| channel_closed())?;
                if let Some(snapshot) = self.relay_policies.get_mut(&peer_id) {
                    snapshot.state = RelayChatState::Forbid;
                    let closed = *snapshot;
                    self.publish_chat_policy(peer_id, closed).await?;
                }
                self.sync_paired_peer_cache(
                    peer_id,
                    None,
                    now_ms(),
                    self.last_reported_tiers.get(&peer_id).copied(),
                    None,
                    None,
                    false,
                )
                .await;
                self.publish_event(CoreEvent::TrustChanged {
                    peer_id: peer_id.to_hex_string(),
                    visual_state: "Revoked".to_owned(),
                })
                .await
            }
            CoreCommand::RepairTrustStore => {
                self.storage_ref()?
                    .trust()
                    .repair_after_backup()
                    .await
                    .map_err(|error| storage_error(error.into()))?;
                Ok(())
            }
            CoreCommand::AcceptTransfer { session_id } => {
                let id = parse_session(&session_id)?;
                let destination = self.receive_dir.clone().ok_or_else(|| {
                    CoreError::new(
                        ErrorCode::PermissionDenied,
                        "receive directory is not configured",
                    )
                })?;
                validate_receive_dir(&destination).await?;
                self.decide_transfer(
                    id,
                    TransferDecision::Accept {
                        dest_dir: destination,
                    },
                )
            }
            CoreCommand::RejectTransfer { session_id, reason } => self.decide_transfer(
                parse_session(&session_id)?,
                TransferDecision::Reject {
                    error_code: ErrorCode::PermissionDenied,
                    reason: reason.map(|text| crate::logging::redact(&text)),
                },
            ),
            CoreCommand::CancelTransfer { session_id, reason } => {
                let session_id = parse_session(&session_id)?;
                self.require_live_transfer(&session_id)?;
                self.net_handle
                    .command_tx()
                    .send(NetCommand::CancelTransfer {
                        session_id,
                        reason: reason.map(|text| crate::logging::redact(&text)),
                    })
                    .await
                    .map_err(|_| channel_closed())
            }
            CoreCommand::ResumeTransfer { session_id } => {
                self.resume_transfer(parse_session(&session_id)?).await
            }
            CoreCommand::SendChat {
                target,
                body,
                correlation_id,
            } => self.send_chat(target, body, correlation_id).await,
            CoreCommand::StartRelayHost => {
                let (reply, response) = oneshot::channel();
                self.net_handle
                    .command_tx()
                    .send(NetCommand::StartRelayHost { reply })
                    .await
                    .map_err(|_| channel_closed())?;
                // Net acknowledges before queueing RelayHostChanged. A host query can
                // arrive in between, so expose the acknowledged listener immediately.
                self.relay_host = Some(self.await_net_reply(response).await?);
                self.relay_change_pending = true;
                Ok(())
            }
            CoreCommand::StopRelayHost => {
                let (reply, response) = oneshot::channel();
                self.net_handle
                    .command_tx()
                    .send(NetCommand::StopRelayHost { reply })
                    .await
                    .map_err(|_| channel_closed())?;
                self.await_net_reply(response).await?;
                self.relay_host = None;
                self.relay_change_pending = true;
                Ok(())
            }
            CoreCommand::IssueRelayInvites { sender, receiver } => {
                let mut pairing_id = [0; 16];
                SystemRandom::new()
                    .fill(&mut pairing_id)
                    .map_err(|_| channel_closed())?;
                let (reply, response) = oneshot::channel();
                self.net_handle
                    .command_tx()
                    .send(NetCommand::IssueRelayInvites {
                        pairing_id: SessionId::from_bytes(pairing_id),
                        sender: parse_target(sender)?,
                        receiver: parse_target(receiver)?,
                        reply,
                    })
                    .await
                    .map_err(|_| channel_closed())?;
                let (sender_invite, receiver_invite) = self.await_net_reply(response).await?;
                let sender_code = crate::wave2::encode_relay_invite_code(&sender_invite)?;
                let receiver_code = crate::wave2::encode_relay_invite_code(&receiver_invite)?;
                self.publish_event(CoreEvent::RelayInviteIssued {
                    role: crate::RelayInviteRoleDto::Sender,
                    invite_code: sender_code,
                })
                .await?;
                self.publish_event(CoreEvent::RelayInviteIssued {
                    role: crate::RelayInviteRoleDto::Receiver,
                    invite_code: receiver_code,
                })
                .await
            }
            CoreCommand::JoinRelay {
                relay_addr,
                pairing_id,
                ticket_id,
                role,
                expires_at_ms,
                mac_hex,
            } => {
                let invite = RelayInvite {
                    relay_addr,
                    ticket: RelayTicket {
                        session_id: parse_session(&pairing_id)?,
                        ticket_id,
                        role: match role.as_str() {
                            "sender" => RelayRole::Sender,
                            "receiver" => RelayRole::Receiver,
                            _ => {
                                return Err(CoreError::new(
                                    ErrorCode::ProtocolViolation,
                                    "invalid relay role",
                                ));
                            }
                        },
                        expires_at_ms,
                        mac_hex: parse_peer(&mac_hex)?,
                    },
                };
                let (reply, response) = oneshot::channel();
                self.net_handle
                    .command_tx()
                    .send(NetCommand::JoinViaRelay { invite, reply })
                    .await
                    .map_err(|_| channel_closed())?;
                let info = self.await_net_reply(response).await?;
                let _ = self.pairing.record_connection(info);
                Ok(())
            }
            CoreCommand::SetReceiveDir { path } => self.set_receive_dir_inner(path).await,
            CoreCommand::SetCompatPublishMode { enabled } => {
                self.apply_compat_publish_mode(enabled).await
            }
            CoreCommand::ExportBackupSummary => {
                let _ = self.export_backup_summary().await?;
                Ok(())
            }
            CoreCommand::RescanPeers => {
                let (reply, response) = oneshot::channel();
                self.net_handle
                    .command_tx()
                    .send(NetCommand::RescanPeers { reply })
                    .await
                    .map_err(|_| channel_closed())?;
                match self.await_net_reply(response).await {
                    Ok(()) => Ok(()),
                    Err(error) => {
                        if error.detail == "discovery_unavailable" {
                            let _ = self
                                .publish_event(CoreEvent::DiscoveryStateChanged {
                                    listening: false,
                                    port_is_default: false,
                                })
                                .await;
                        }
                        Err(error)
                    }
                }
            }
            CoreCommand::InquirePeer { address } => {
                let ip: IpAddr = address.parse().map_err(|_| {
                    CoreError::new(
                        ErrorCode::ProtocolViolation,
                        "inquire address must be a private or loopback IP literal",
                    )
                })?;
                let (reply, response) = oneshot::channel();
                self.net_handle
                    .command_tx()
                    .send(NetCommand::InquirePeer {
                        address: ip,
                        port: self.disco_inquiry_port,
                        reply,
                    })
                    .await
                    .map_err(|_| channel_closed())?;
                match self.await_net_reply(response).await {
                    Ok(discovered) => {
                        self.handle_discovered_peer(discovered).await?;
                        Ok(())
                    }
                    Err(error) => {
                        let reason = match error.detail.as_str() {
                            "invalid_address" => "invalid_address",
                            "rate_limited" => "rate_limited",
                            "discovery_unavailable" => "discovery_unavailable",
                            _ => "no_reply",
                        };
                        self.publish_event(CoreEvent::InquiryFailed {
                            address,
                            reason: reason.to_owned(),
                        })
                        .await
                    }
                }
            }
            CoreCommand::ListKnownPeers => self.list_known_peers().await,
            CoreCommand::SetPeerAlias { peer_id, alias } => {
                self.set_peer_alias(peer_id, alias).await
            }
            CoreCommand::RefreshPresence {} => self.handle_refresh_presence().await,
            CoreCommand::LoadPeerTimeline {
                peer_id,
                before_ms,
                before_kind,
                before_id,
                limit,
            } => {
                self.handle_load_peer_timeline(peer_id, before_ms, before_kind, before_id, limit)
                    .await
            }
            CoreCommand::ListRecentConversations { limit } => {
                self.handle_list_recent_conversations(limit).await
            }
            CoreCommand::MarkConversationRead { peer_id } => {
                self.handle_mark_conversation_read(peer_id)
            }
            CoreCommand::GetPreferences => {
                self.handle_get_preferences().await?;
                self.publish_event(self.coord.event()).await
            }
            CoreCommand::ConfigureCoordServer {
                enabled,
                addr,
                partition,
                auth_token,
            } => {
                self.configure_coord(enabled, addr, partition, auth_token)
                    .await
            }
            CoreCommand::SetPreference { key, value } => {
                self.handle_set_preference(key, value).await
            }
            CoreCommand::ListReceivedFiles {
                query,
                category,
                source,
                peer_id,
                sort,
                before_sort_key,
                before_item_id,
                limit,
            } => {
                self.handle_list_received_files(
                    query,
                    category,
                    source,
                    peer_id,
                    sort,
                    before_sort_key,
                    before_item_id,
                    limit,
                )
                .await
            }
            CoreCommand::RemoveReceivedRecords { item_ids } => {
                self.handle_remove_received_records(item_ids).await
            }
            CoreCommand::ClearMissingReceivedRecords => {
                self.handle_clear_missing_received_records().await
            }
            CoreCommand::Shutdown => {
                self.shutdown_requested = true;
                self.commands.close();
                Ok(())
            }
        }
    }

    pub(super) fn storage_ref(&self) -> Result<&Storage, CoreError> {
        self.storage
            .as_ref()
            .ok_or_else(|| CoreError::new(ErrorCode::IoError, "storage is shut down"))
    }

    fn require_live_transfer(&self, id: &SessionId) -> Result<(), CoreError> {
        let record = self.ledger.get(id).ok_or_else(|| {
            CoreError::new(ErrorCode::ProtocolViolation, "unknown transfer session")
        })?;
        if record.state.is_terminal() {
            return Err(CoreError::new(
                ErrorCode::TerminalSession,
                "transfer is already terminal",
            ));
        }
        Ok(())
    }

    fn decide_transfer(
        &mut self,
        id: SessionId,
        decision: TransferDecision,
    ) -> Result<(), CoreError> {
        let reply = self.incoming_decisions.remove(&id).ok_or_else(|| {
            CoreError::new(
                ErrorCode::ProtocolViolation,
                "transfer is not awaiting a decision",
            )
        })?;
        reply.send(decision).map_err(|_| {
            CoreError::new(
                ErrorCode::PeerDisconnected,
                "transfer decision receiver is closed",
            )
        })
    }

    async fn resume_transfer(&mut self, id: SessionId) -> Result<(), CoreError> {
        self.require_live_transfer(&id)?;
        let record = self.ledger.get(&id).ok_or_else(|| {
            CoreError::new(ErrorCode::ProtocolViolation, "unknown transfer session")
        })?;
        if record.state != TransferState::Interrupted || record.direction != SessionDirection::Send
        {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "resume requires an interrupted sender",
            ));
        }
        let peer_id = record.peer_id.ok_or_else(|| {
            CoreError::new(ErrorCode::ProtocolViolation, "transfer peer is unavailable")
        })?;
        let (target, sources) = self.outgoing_sources.get(&id).cloned().ok_or_else(|| {
            CoreError::new(
                ErrorCode::ProtocolViolation,
                "original transfer sources are unavailable",
            )
        })?;
        if target.peer_id != peer_id {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "resume target changed",
            ));
        }
        self.connect_command_target(target.clone()).await?;
        let (reply, response) = oneshot::channel();
        self.net_handle
            .command_tx()
            .send(NetCommand::ResumeTransfer {
                target,
                session_id: id,
                sources,
                reply,
            })
            .await
            .map_err(|_| channel_closed())?;
        let resumed = self.await_net_reply(response).await?;
        if resumed != id {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "resume changed the session id",
            ));
        }
        Ok(())
    }

    async fn send_chat(
        &mut self,
        target: DtoTarget,
        body: String,
        correlation_id: Option<String>,
    ) -> Result<(), CoreError> {
        if self.pending_chats.len() >= CORE_CHANNEL_CAPACITY {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "too many pending chats",
            ));
        }
        let target = parse_target(target)?;
        let peer_id = target.peer_id;
        let info = self.connect_command_target(target).await?;
        let relay_revision = if info.path_tier.is_relay() {
            let policy = self
                .relay_policies
                .get(&peer_id)
                .filter(|policy| {
                    policy.conn_gen == info.conn_gen && policy.state == RelayChatState::Allowed
                })
                .ok_or_else(|| {
                    CoreError::new(ErrorCode::ChatRelayForbidden, "relay chat not authorized")
                })?;
            Some(policy.revision)
        } else {
            None
        };
        let (reply, response) = oneshot::channel();
        self.net_handle
            .command_tx()
            .send(NetCommand::SendChatOnConnection {
                peer_id,
                conn_gen: info.conn_gen,
                relay_revision,
                body: body.clone(),
                reply,
            })
            .await
            .map_err(|_| channel_closed())?;
        let msg_id = self.await_net_reply(response).await?;
        self.pending_chats.insert(
            msg_id.clone(),
            ChatMessage {
                msg_id: msg_id.clone(),
                peer_id: peer_id.to_hex_string(),
                direction: ChatDirection::Send,
                path_tier: chat_path_tier(info.path_tier),
                delivery_state: ChatDeliveryState::Delivered,
                body,
                utc_ms: now_ms(),
            },
        );
        self.publish_event(CoreEvent::ChatSent {
            msg_id,
            peer_id: Some(peer_id.to_hex_string()),
            correlation_id,
        })
        .await
    }

    async fn connect_command_target(
        &mut self,
        target: PeerTarget,
    ) -> Result<ConnectionInfo, CoreError> {
        let (reply, response) = oneshot::channel();
        self.net_handle
            .command_tx()
            .send(NetCommand::Connect { target, reply })
            .await
            .map_err(|_| channel_closed())?;
        let info = self.await_net_reply(response).await?;
        crate::pairing_actor::authorize_with_mismatch_event(
            self.storage_ref()?.trust(),
            info.peer_id,
            info.peer_pubkey,
            &self.events,
        )
        .await
        .map_err(|error| storage_error(error.into()))?;
        Ok(info)
    }

    // Commands can require Net authorization callbacks before their oneshot completes. Keep
    // consuming and routing those events instead of blocking the actor on the oneshot alone.
    async fn await_net_reply<T>(
        &mut self,
        mut response: oneshot::Receiver<Result<T, NetError>>,
    ) -> Result<T, CoreError> {
        loop {
            tokio::select! {
                biased;
                result = &mut response => return result.map_err(|_| channel_closed())?.map_err(net_error),
                event = self.net_events.recv() => {
                    let event = event.ok_or_else(channel_closed)?;
                    self.handle_net_event(event).await?;
                }
            }
        }
    }

    pub(super) async fn handle_business_event(
        &mut self,
        event: NetEvent,
    ) -> Result<Option<NetEvent>, CoreError> {
        match event {
            NetEvent::TransferOffered {
                session_id,
                peer_id,
                path_tier,
                request,
                reply,
            } => {
                let Some(info) = self.authorized_connection(peer_id).await? else {
                    let _ = reply.send(TransferDecision::Reject {
                        error_code: ErrorCode::TrustRequired,
                        reason: None,
                    });
                    return Ok(None);
                };
                self.incoming_decisions
                    .retain(|_, pending| !pending.is_closed());
                if self.incoming_decisions.len() >= CORE_CHANNEL_CAPACITY {
                    let _ = reply.send(TransferDecision::Reject {
                        error_code: ErrorCode::PermissionDenied,
                        reason: None,
                    });
                    return Ok(None);
                }
                self.ledger.register_incoming(IncomingRegistration {
                    session_id,
                    peer_id,
                    peer_pubkey: info.peer_pubkey,
                    device_name: info.device_name.clone(),
                    tier: path_tier,
                    manifest: Arc::clone(&request),
                    created_at_ms: now_ms(),
                });
                self.incoming_decisions.insert(session_id, reply);
                if self.auto_accept_incoming
                    && let Some(destination) = self.receive_dir.clone()
                {
                    validate_receive_dir(&destination).await?;
                    self.decide_transfer(
                        session_id,
                        TransferDecision::Accept {
                            dest_dir: destination,
                        },
                    )?;
                    return Ok(None);
                }
                {
                    self.publish_event(CoreEvent::TransferOffered {
                        session_id: session_id.to_hex_string(),
                        peer_id: peer_id.to_hex_string(),
                        device_name: info.device_name,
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
                        decide_deadline_ms: now_ms().saturating_add(120_000),
                    })
                    .await?;
                }
                Ok(None)
            }
            NetEvent::RelayChatPolicyChanged { peer_id, snapshot } => {
                self.apply_chat_policy(peer_id, snapshot, false).await?;
                Ok(None)
            }
            NetEvent::ChatReceived {
                conn_gen,
                policy_revision,
                peer_id,
                message,
                reply,
            } => {
                let Some(info) = self.authorized_connection(peer_id).await? else {
                    drop(reply);
                    return Ok(None);
                };
                if info.conn_gen != conn_gen
                    || info.path_tier.is_relay()
                        && !self.relay_policies.get(&peer_id).is_some_and(|policy| {
                            policy.conn_gen == conn_gen
                                && policy.state == RelayChatState::Allowed
                                && policy.revision == policy_revision
                        })
                {
                    drop(reply);
                    return Ok(None);
                }
                if message.body.len() > crate::dto::MAX_CHAT_BODY_BYTES
                    || message.body.contains('\0')
                {
                    drop(reply);
                    self.publish_event(CoreEvent::ChatFailed {
                        msg_id: Some(message.msg_id),
                        code: ErrorCode::ProtocolViolation.code().to_owned(),
                    })
                    .await?;
                    return Ok(None);
                }
                let persisted = self
                    .storage_ref()?
                    .history()
                    .insert_chat_message(ChatMessage {
                        msg_id: message.msg_id.clone(),
                        peer_id: peer_id.to_hex_string(),
                        direction: ChatDirection::Recv,
                        path_tier: chat_path_tier(info.path_tier),
                        delivery_state: ChatDeliveryState::Delivered,
                        body: message.body.clone(),
                        utc_ms: message.utc_ms,
                    })
                    .await
                    .map_err(storage_error);
                let inserted = match persisted {
                    Ok(inserted) => inserted,
                    Err(error) => {
                        drop(reply);
                        tracing::warn!(
                            target: "gridyard_core::history",
                            code = error.code.code(),
                            "inbound chat was not persisted; history degraded"
                        );
                        self.publish_event(CoreEvent::Error {
                            code: error.code.code().to_owned(),
                            detail: "history unavailable; inbound chat was not persisted"
                                .to_owned(),
                            session_id: None,
                        })
                        .await?;
                        return Ok(None);
                    }
                };
                let _ = reply.send(if inserted {
                    ChatAckStatus::Delivered
                } else {
                    ChatAckStatus::Duplicate
                });
                if inserted {
                    self.publish_event(CoreEvent::ChatReceived {
                        peer_id: peer_id.to_hex_string(),
                        msg_id: message.msg_id,
                        utc_ms: message.utc_ms,
                        body: message.body,
                    })
                    .await?;
                }
                Ok(None)
            }
            NetEvent::ChatStatus { msg_id, status } => {
                let pending = self.pending_chats.remove(&msg_id);
                match status {
                    Ok(status) => {
                        if let Some(row) = pending
                            && let Err(error) = self
                                .storage_ref()?
                                .history()
                                .insert_chat_message(row)
                                .await
                                .map_err(storage_error)
                        {
                            tracing::warn!(
                                target: "gridyard_core::history",
                                code = error.code.code(),
                                "outbound chat archive failed; history degraded"
                            );
                            self.publish_event(CoreEvent::Error {
                                code: error.code.code().to_owned(),
                                detail: "history unavailable; outbound chat was not archived"
                                    .to_owned(),
                                session_id: None,
                            })
                            .await?;
                        }
                        self.publish_event(CoreEvent::ChatDelivered {
                            msg_id,
                            status: match status {
                                ChatAckStatus::Delivered => "Delivered",
                                ChatAckStatus::Duplicate => "Duplicate",
                            }
                            .to_owned(),
                        })
                        .await?;
                    }
                    Err(error) => {
                        self.publish_event(CoreEvent::ChatFailed {
                            msg_id: Some(msg_id),
                            code: error.code.code().to_owned(),
                        })
                        .await?
                    }
                }
                Ok(None)
            }
            NetEvent::RelayHostChanged { info } => {
                // A rapid start/stop can leave the previous event behind its newer
                // acknowledgement in the other queue. Don't resurrect that listener.
                if self.relay_change_pending && info != self.relay_host {
                    return Ok(None);
                }
                self.relay_change_pending = false;
                self.relay_host = info;
                self.publish_relay_state().await?;
                Ok(None)
            }
            NetEvent::RelayInvited { from, invite } => {
                self.publish_event(CoreEvent::RelayInvited {
                    from: from.to_hex_string(),
                    relay_addr: invite.relay_addr,
                    expires_at_ms: invite.ticket.expires_at_ms,
                })
                .await?;
                Ok(None)
            }
            // 未认证发现线索：仅作脱敏状态快照呈现给前端，绝不触发信任写入、自动建连或业务帧
            // 投递。`candidate_addrs` 由 disco 以「观察到的报文源地址」作为首项，故取其 IP 作为
            // 呈现的来源地址（不含端口）。
            NetEvent::CoordStatus { generation, error } => {
                if generation == self.coord.generation {
                    self.coord.update(error);
                    self.publish_event(self.coord.event()).await?;
                }
                Ok(None)
            }
            NetEvent::DirectoryPeer { generation, info } => {
                if generation == self.coord.generation {
                    self.handle_discovered_peer(info).await?;
                }
                Ok(None)
            }
            NetEvent::PeerDiscovered { info } => {
                self.handle_discovered_peer(info).await?;
                Ok(None)
            }
            event => Ok(Some(event)),
        }
    }

    pub(super) async fn handle_discovered_peer(
        &mut self,
        info: gridyard_net::api::DiscoveredPeer,
    ) -> Result<(), CoreError> {
        let address = info
            .candidate_addrs
            .first()
            .map(|candidate| candidate.ip().to_string())
            .unwrap_or_default();
        // The directory is not authenticated. Never let directory-only hints
        // replace a paired peer's address/port or trigger future presence probes.
        if info.source != gridyard_net::api::DiscoverySource::Directory {
            let last_addrs = filter_allowed_last_addrs(
                info.candidate_addrs
                    .iter()
                    .map(|candidate| candidate.ip().to_string())
                    .collect::<Vec<_>>()
                    .iter()
                    .map(String::as_str),
            );
            self.sync_paired_peer_cache(
                info.peer_id,
                Some(info.device_name.clone()),
                info.observed_at_ms,
                None,
                (!last_addrs.is_empty()).then_some(last_addrs),
                (info.tcp_port > 0).then_some(info.tcp_port),
                true,
            )
            .await;
        }
        self.publish_event(CoreEvent::PeerDiscovered {
            peer_id: info.peer_id.to_hex_string(),
            device_name: info.device_name,
            tcp_port: info.tcp_port,
            address,
            source: Some(info.source.as_str().to_owned()),
        })
        .await
    }

    pub(super) async fn sync_paired_peer_from_live(
        &self,
        peer_id: Hex64,
        require_trusted_only: bool,
    ) {
        let live = self.pairing.connection(&peer_id);
        // A failed candidate, a reused link, and a directory-mediated relay
        // prove nothing about any address in the submitted command. Persist
        // only a socket actually authenticated for this live direct generation.
        let direct = live
            .filter(|info| info.path_tier == LinkTier::Tier0Direct)
            .and_then(|info| info.direct_endpoint)
            .filter(|addr| addr.port() != 0 && crate::dto::is_lan_or_loopback(addr.ip()));
        let display_name = live.map(|info| info.device_name.clone());
        let last_tier = live
            .map(|info| info.path_tier)
            .or_else(|| self.last_reported_tiers.get(&peer_id).copied());
        let last_addrs = direct.map(|addr| vec![addr.ip().to_string()]);
        let last_tcp_port = direct.map(|addr| addr.port());
        self.sync_paired_peer_cache(
            peer_id,
            display_name,
            now_ms(),
            last_tier,
            last_addrs,
            last_tcp_port,
            require_trusted_only,
        )
        .await;
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn sync_paired_peer_cache(
        &self,
        peer_id: Hex64,
        display_name: Option<String>,
        last_seen_ms: u64,
        last_tier: Option<LinkTier>,
        last_addrs: Option<Vec<String>>,
        last_tcp_port: Option<u16>,
        require_trusted_only: bool,
    ) {
        let Some(storage) = self.storage.as_ref() else {
            return;
        };
        if !storage.history().is_available() || storage.history().is_read_only() {
            return;
        }
        let Ok(pins) = storage.trust().inspect().await else {
            return;
        };
        let peer_hex = peer_id.to_hex_string();
        let Some(entry) = pins.iter().find(|entry| entry.peer_id == peer_hex) else {
            return;
        };
        let paired_allowed = if require_trusted_only {
            entry.state == TrustState::Trusted && !entry.mismatch_locked
        } else {
            entry.mismatch_locked
                || matches!(entry.state, TrustState::Trusted | TrustState::Revoked)
        };
        if !paired_allowed {
            return;
        }
        let clean_name = display_name.map(|s| s.trim().to_owned()).filter(|s| {
            !s.is_empty()
                && s.len() <= gridyard_storage::MAX_DISPLAY_NAME_BYTES
                && !s.contains('\0')
        });
        let upsert = PeerCacheUpsert {
            peer_id: peer_hex,
            display_name: clean_name,
            last_seen_ms,
            last_tier: last_tier.map(peer_tier_from_link),
            last_addrs,
            last_tcp_port,
        };
        if let Err(error) = storage.history().upsert_known_peer(upsert).await {
            tracing::warn!(
                target: "gridyard_core::history",
                code = error.code(),
                "failed to update paired peer cache"
            );
        }
    }

    pub(super) async fn list_known_peers(&self) -> Result<(), CoreError> {
        let storage = self.storage_ref()?;
        let pins = storage
            .trust()
            .inspect()
            .await
            .map_err(|error| storage_error(error.into()))?;
        let mut cache_map: HashMap<String, gridyard_storage::PeerCacheRecord> = HashMap::new();
        if storage.history().is_available()
            && let Ok(rows) = storage
                .history()
                .list_known_peer_cache(gridyard_storage::MAX_LIST_LIMIT)
                .await
        {
            for row in rows {
                cache_map.insert(row.peer_id.clone(), row);
            }
        }
        let now = now_ms();
        let mut peers = Vec::new();
        for entry in pins {
            let visual_state = if entry.mismatch_locked {
                "MismatchLocked"
            } else {
                match entry.state {
                    TrustState::Trusted => "Trusted",
                    TrustState::Revoked => "Revoked",
                    TrustState::Untrusted | TrustState::Pending => continue,
                }
            };
            let cached = cache_map.remove(&entry.peer_id);
            let is_online = Hex64::from_hex(&entry.peer_id)
                .is_some_and(|peer_id| self.pairing.connection(&peer_id).is_some());
            let last_seen_ms = cached
                .as_ref()
                .map(|row| row.last_seen_ms)
                .filter(|&v| v > 0);
            let presence = if is_online {
                "online"
            } else if last_seen_ms.is_some_and(|seen| now.saturating_sub(seen) <= 120_000) {
                "recently_seen"
            } else {
                "unknown"
            };
            let fallback_name = {
                let prefix: String = entry.peer_id.chars().take(8).collect();
                format!("peer:{prefix}")
            };
            peers.push(crate::DtoKnownPeer {
                peer_id: entry.peer_id,
                display_name: cached
                    .as_ref()
                    .map(|row| row.display_name.clone())
                    .unwrap_or(fallback_name),
                alias: cached.as_ref().and_then(|row| row.alias.clone()),
                visual_state: visual_state.to_owned(),
                last_addrs: cached
                    .as_ref()
                    .map(|row| row.last_addrs.clone())
                    .unwrap_or_default(),
                last_tcp_port: cached.as_ref().and_then(|row| row.last_tcp_port),
                last_seen_ms,
                last_tier: cached
                    .as_ref()
                    .and_then(|row| row.last_tier.map(|tier| tier.as_str().to_owned())),
                presence: presence.to_owned(),
            });
        }
        peers.sort_by(|a, b| {
            b.last_seen_ms
                .unwrap_or(0)
                .cmp(&a.last_seen_ms.unwrap_or(0))
                .then_with(|| a.peer_id.cmp(&b.peer_id))
        });
        let truncated = peers.len() > crate::MAX_KNOWN_PEERS;
        peers.truncate(crate::MAX_KNOWN_PEERS);
        self.publish_event(CoreEvent::KnownPeersSnapshot { peers, truncated })
            .await
    }

    async fn set_peer_alias(
        &self,
        peer_id: String,
        alias: Option<String>,
    ) -> Result<(), CoreError> {
        let storage = self.storage_ref()?;
        let pins = storage
            .trust()
            .inspect()
            .await
            .map_err(|error| storage_error(error.into()))?;
        let is_paired = pins.iter().any(|entry| {
            entry.peer_id == peer_id && entry.state == TrustState::Trusted && !entry.mismatch_locked
        });
        if !is_paired {
            return Err(CoreError::new(
                ErrorCode::TrustRequired,
                "peer is not paired",
            ));
        }
        if !storage.history().is_available() || storage.history().is_read_only() {
            return Err(CoreError::new(
                ErrorCode::HistoryStoreCorrupt,
                "history store is unavailable",
            ));
        }
        let fallback_name = {
            let prefix: String = peer_id.chars().take(8).collect();
            format!("peer:{prefix}")
        };
        let normalized = storage
            .history()
            .set_peer_alias(peer_id.clone(), alias, fallback_name, now_ms())
            .await
            .map_err(|error| match error {
                StorageError::InvalidArgument { .. } => {
                    CoreError::new(ErrorCode::ProtocolViolation, "invalid peer alias")
                }
                _ => CoreError::new(ErrorCode::HistoryStoreCorrupt, "history store unavailable"),
            })?;
        self.publish_event(CoreEvent::PeerAliasUpdated {
            peer_id,
            alias: normalized,
        })
        .await
    }

    async fn authorized_connection(
        &self,
        peer_id: Hex64,
    ) -> Result<Option<ConnectionInfo>, CoreError> {
        let Some(info) = self.pairing.connection(&peer_id).cloned() else {
            return Ok(None);
        };
        if crate::pairing_actor::authorize_with_mismatch_event(
            self.storage_ref()?.trust(),
            peer_id,
            info.peer_pubkey,
            &self.events,
        )
        .await
        .is_err()
        {
            return Ok(None);
        }
        Ok(Some(info))
    }
}

fn chat_path_tier(tier: LinkTier) -> ChatPathTier {
    match tier {
        LinkTier::Tier0Direct => ChatPathTier::Direct,
        LinkTier::Tier1HolePunch => ChatPathTier::HolePunch,
        LinkTier::Tier2PeerRelay => ChatPathTier::PeerRelay,
        LinkTier::Tier3ServerRelay => ChatPathTier::ServerRelay,
    }
}

pub(super) fn parse_peer(value: &str) -> Result<Hex64, CoreError> {
    Hex64::from_hex(value)
        .ok_or_else(|| CoreError::new(ErrorCode::ProtocolViolation, "invalid hex identifier"))
}

fn parse_session(value: &str) -> Result<SessionId, CoreError> {
    SessionId::from_hex(value)
        .ok_or_else(|| CoreError::new(ErrorCode::ProtocolViolation, "invalid session id"))
}

fn parse_target(target: DtoTarget) -> Result<PeerTarget, CoreError> {
    Ok(PeerTarget {
        peer_id: parse_peer(&target.peer_id)?,
        addrs: target
            .addresses
            .iter()
            .map(|value| {
                value
                    .parse::<IpAddr>()
                    .map(|ip| SocketAddr::new(ip, target.tcp_port))
                    .map_err(|_| CoreError::new(ErrorCode::ProtocolViolation, "invalid IP literal"))
            })
            .collect::<Result<_, _>>()?,
        relay: None,
    })
}

pub(super) async fn validate_receive_dir(path: &std::path::Path) -> Result<(), CoreError> {
    if !crate::dto::is_safe_absolute_source(path) {
        return Err(CoreError::new(
            ErrorCode::UnsafePath,
            "invalid receive directory",
        ));
    }
    let metadata = tokio::fs::symlink_metadata(path).await.map_err(|_| {
        CoreError::new(
            ErrorCode::PermissionDenied,
            "receive directory is unavailable",
        )
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(CoreError::new(
            ErrorCode::UnsafePath,
            "receive directory must be a real absolute directory",
        ));
    }
    Ok(())
}

pub(super) fn channel_closed() -> CoreError {
    CoreError::new(
        ErrorCode::IoError,
        "network command or reply channel is closed",
    )
}

const fn peer_tier_from_link(tier: LinkTier) -> PeerTier {
    match tier {
        LinkTier::Tier0Direct => PeerTier::Direct,
        LinkTier::Tier1HolePunch => PeerTier::HolePunch,
        LinkTier::Tier2PeerRelay => PeerTier::PeerRelay,
        LinkTier::Tier3ServerRelay => PeerTier::ServerRelay,
    }
}

fn filter_allowed_last_addrs<'a>(iter: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out = Vec::new();
    for text in iter {
        if let Ok(ip) = text.parse::<IpAddr>()
            && crate::dto::is_lan_or_loopback(ip)
        {
            let canonical = ip.to_string();
            if !out.contains(&canonical) {
                out.push(canonical);
            }
            if out.len() >= gridyard_storage::MAX_PEER_LAST_ADDRS {
                break;
            }
        }
    }
    out
}
