// SPDX-License-Identifier: MIT OR Apache-2.0
//! The single command router and host-driven Core actor loop.

use std::sync::Arc;

use gridyard_net::{NetError, TransferDecision};
use gridyard_proto::control::{ChatAckStatus, LinkTier, RelayInvite, RelayRole, RelayTicket};
use gridyard_storage::{
    ChatDeliveryState, ChatDirection, ChatMessage, ChatPathTier, PreferenceValue,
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
                }
            }
            self.sync_peer_connection_events().await?;
        }
    }

    pub(super) async fn sync_peer_connection_events(&mut self) -> Result<(), CoreError> {
        let current: HashMap<Hex64, LinkTier> =
            self.pairing.connection_tiers().into_iter().collect();
        let mut closed: Vec<Hex64> = self
            .last_reported_tiers
            .keys()
            .copied()
            .filter(|peer_id| !current.contains_key(peer_id))
            .collect();
        closed.sort_by_key(Hex64::to_hex_string);
        for peer_id in closed {
            self.last_reported_tiers.remove(&peer_id);
            self.publish_event(CoreEvent::PeerConnectionChanged {
                peer_id: peer_id.to_hex_string(),
                path_tier: None,
                connected: false,
            })
            .await?;
        }
        let mut changed: Vec<(Hex64, LinkTier)> = current
            .into_iter()
            .filter(|(peer_id, tier)| self.last_reported_tiers.get(peer_id) != Some(tier))
            .collect();
        changed.sort_by_key(|(peer_id, _)| peer_id.to_hex_string());
        for (peer_id, tier) in changed {
            self.last_reported_tiers.insert(peer_id, tier);
            self.publish_event(CoreEvent::PeerConnectionChanged {
                peer_id: peer_id.to_hex_string(),
                path_tier: Some(crate::pairing_actor::link_tier_name(tier).to_owned()),
                connected: true,
            })
            .await?;
        }
        Ok(())
    }

    pub(super) async fn execute_request(&mut self, request: CoreRequest) {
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
            command @ (CoreCommand::SendFiles { .. } | CoreCommand::BroadcastFiles { .. }) => {
                self.handle_transfer_command(command).await
            }
            command @ CoreCommand::WebPortal { .. } => self.handle_portal_command(command).await,
            command @ CoreCommand::Probe { .. } => self.handle_probe_command(command).await,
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
                self.await_net_reply(response).await?;
                Ok(())
            }
            CoreCommand::StopRelayHost => self
                .net_handle
                .command_tx()
                .send(NetCommand::StopRelayHost)
                .await
                .map_err(|_| channel_closed()),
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
                self.await_net_reply(response).await?;
                Ok(())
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
            CoreCommand::SetReceiveDir { path } => {
                let destination = PathBuf::from(&path);
                validate_receive_dir(&destination).await?;
                if self.portal.is_some() {
                    return Err(CoreError::new(
                        ErrorCode::ProtocolViolation,
                        "stop the web portal before changing its receive directory",
                    ));
                }
                self.storage_ref()?
                    .history()
                    .set_preference(PreferenceValue::ReceiveDir(path))
                    .await
                    .map_err(storage_error)?;
                self.receive_dir = Some(destination);
                Ok(())
            }
            CoreCommand::SetCompatPublishMode { enabled } => {
                let prev = self.compat_publish_mode.load(Ordering::SeqCst);
                let (reply, ack) = oneshot::channel();
                self.net_handle
                    .command_tx()
                    .send(NetCommand::SetCompatPublishMode { enabled, reply })
                    .await
                    .map_err(|_| channel_closed())?;
                ack.await.map_err(|_| channel_closed())?;
                if let Some(portal) = self.portal_handle()
                    && let Err(error) = portal.set_compat_publish_mode(enabled).await
                {
                    let (rb_reply, rb_ack) = oneshot::channel();
                    let rb_ok = match self
                        .net_handle
                        .command_tx()
                        .send(NetCommand::SetCompatPublishMode {
                            enabled: prev,
                            reply: rb_reply,
                        })
                        .await
                    {
                        Ok(()) => rb_ack.await.is_ok(),
                        Err(_) => false,
                    };
                    if !rb_ok {
                        tracing::error!(
                            target: "gridyard_core",
                            prev,
                            enabled,
                            "failed to roll back net compat_publish_mode after portal error"
                        );
                    }
                    return Err(portal_error(error));
                }
                self.compat_publish_mode.store(enabled, Ordering::SeqCst);
                Ok(())
            }
            CoreCommand::ExportBackupSummary => {
                let _ = self.export_backup_summary().await?;
                Ok(())
            }
            CoreCommand::Shutdown => {
                self.shutdown_requested = true;
                self.commands.close();
                Ok(())
            }
        }
    }

    fn storage_ref(&self) -> Result<&Storage, CoreError> {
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
        let info = self.connect_command_target(target.clone()).await?;
        let (reply, response) = oneshot::channel();
        self.net_handle
            .command_tx()
            .send(NetCommand::SendChat {
                target,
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
                path_tier: if info.path_tier == LinkTier::Tier1HolePunch {
                    ChatPathTier::HolePunch
                } else {
                    ChatPathTier::Direct
                },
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
            NetEvent::ChatReceived {
                peer_id,
                message,
                reply,
            } => {
                let Some(info) = self.authorized_connection(peer_id).await? else {
                    drop(reply);
                    return Ok(None);
                };
                if matches!(
                    info.path_tier,
                    LinkTier::Tier2PeerRelay | LinkTier::Tier3ServerRelay
                ) {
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
                        path_tier: if info.path_tier == LinkTier::Tier1HolePunch {
                            ChatPathTier::HolePunch
                        } else {
                            ChatPathTier::Direct
                        },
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
                self.publish_event(CoreEvent::RelayHostChanged {
                    listening: info.is_some(),
                    address: info.as_ref().map(|info| info.addr.to_string()),
                    expires_at_ms: info.map(|info| info.expires_at_ms),
                })
                .await?;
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
            NetEvent::PeerDiscovered { info } => {
                let address = info
                    .candidate_addrs
                    .first()
                    .map(|candidate| candidate.ip().to_string())
                    .unwrap_or_default();
                self.publish_event(CoreEvent::PeerDiscovered {
                    peer_id: info.peer_id.to_hex_string(),
                    device_name: info.device_name,
                    tcp_port: info.tcp_port,
                    address,
                })
                .await?;
                Ok(None)
            }
            event => Ok(Some(event)),
        }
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

fn parse_peer(value: &str) -> Result<Hex64, CoreError> {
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

async fn validate_receive_dir(path: &std::path::Path) -> Result<(), CoreError> {
    let metadata = tokio::fs::symlink_metadata(path).await.map_err(|_| {
        CoreError::new(
            ErrorCode::PermissionDenied,
            "receive directory is unavailable",
        )
    })?;
    if !path.is_absolute() || metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(CoreError::new(
            ErrorCode::UnsafePath,
            "receive directory must be a real absolute directory",
        ));
    }
    Ok(())
}

fn channel_closed() -> CoreError {
    CoreError::new(
        ErrorCode::IoError,
        "network command or reply channel is closed",
    )
}
