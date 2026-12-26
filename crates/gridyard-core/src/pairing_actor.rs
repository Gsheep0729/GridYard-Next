// SPDX-License-Identifier: MIT OR Apache-2.0
//! Core 组合根中的信任授权与 SAS 配对事件编排。

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use tokio::time::Instant;

use gridyard_net::api::{ConnectionInfo, NetCommand, NetEvent, PairFrame, PeerId, PeerTarget};
use gridyard_proto::control::{LinkTier, PairMethod, PairReq, PairRsp};
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::Hex64;
use gridyard_storage::{TrustError, TrustHandle, TrustRequiredDetail, TrustState};
use tokio::sync::{mpsc, oneshot};

use crate::dto::{CoreCommand, CoreEvent, DtoTarget};
use crate::error::CoreError;
use crate::pairing::{PairingAction, PairingError, PairingGate, PairingRole, SasInput};
use crate::trust_gate::gate_from_authorize;

/// Pending pairing handshakes are bounded independently from Net's own event queue.
const MAX_PENDING_PAIR_PEERS: usize = 32;

pub(crate) const fn link_tier_name(tier: LinkTier) -> &'static str {
    match tier {
        LinkTier::Tier0Direct => "Tier0Direct",
        LinkTier::Tier1HolePunch => "Tier1HolePunch",
        LinkTier::Tier2PeerRelay => "Tier2PeerRelay",
        LinkTier::Tier3ServerRelay => "Tier3ServerRelay",
    }
}

pub(crate) async fn authorize_with_mismatch_event(
    trust: &TrustHandle,
    peer_id: PeerId,
    pubkey: Hex64,
    events: &mpsc::Sender<CoreEvent>,
) -> Result<(), TrustError> {
    let peer_id_hex = peer_id.to_hex_string();
    let pubkey_hex = pubkey.to_hex_string();
    let result = trust
        .authorize(peer_id_hex.clone(), pubkey_hex.clone())
        .await;
    if let Err(TrustError::Mismatch | TrustError::MismatchPersistFailed) = result {
        let persist_failed = matches!(result, Err(TrustError::MismatchPersistFailed));
        match trust.inspect().await {
            Ok(entries) => {
                if let Some(entry) = entries
                    .into_iter()
                    .find(|entry| entry.peer_id == peer_id_hex)
                {
                    let _ = events
                        .send(CoreEvent::TrustChanged {
                            peer_id: peer_id_hex.clone(),
                            visual_state: "MismatchLocked".to_owned(),
                        })
                        .await;
                    let _ = events
                        .send(CoreEvent::TrustMismatchDetected {
                            peer_id: peer_id_hex,
                            pinned_fingerprint: entry.spki_hex,
                            received_fingerprint: pubkey_hex,
                            persist_failed,
                        })
                        .await;
                } else {
                    tracing::warn!(
                        "trust mismatch detected but pinned entry was not found in trust store"
                    );
                }
            }
            Err(_) => {
                tracing::warn!("trust mismatch detected but trust store inspect failed");
            }
        }
    }
    result
}

/// The serialized pairing state owned by the Core actor.
pub(crate) struct PairingActor {
    local_peer_id: PeerId,
    local_pubkey: Hex64,
    gate: PairingGate,
    connections: HashMap<PeerId, ConnectionInfo>,
    last_closed_conn_gen: HashMap<PeerId, u64>,
    pending_pair_frames: HashMap<PeerId, Vec<PairFrame>>,
    deferred_net_events: VecDeque<NetEvent>,
    pending_trust_refresh: Option<PendingTrustRefresh>,
    clock_origin: Instant,
}

struct PendingTrustRefresh {
    peer_id: PeerId,
    info: ConnectionInfo,
    reply_accepted: bool,
    method: PairMethod,
    receiver: oneshot::Receiver<Result<(), gridyard_net::NetError>>,
}

struct PairingFailure {
    method: PairMethod,
    code: ErrorCode,
    retry_in_ms: Option<u64>,
    reply_peer: bool,
}

impl PairingActor {
    pub(crate) fn new(local_peer_id: PeerId, local_pubkey: Hex64) -> Self {
        Self {
            local_peer_id,
            local_pubkey,
            gate: PairingGate::new(),
            connections: HashMap::new(),
            last_closed_conn_gen: HashMap::new(),
            pending_pair_frames: HashMap::new(),
            deferred_net_events: VecDeque::new(),
            pending_trust_refresh: None,
            clock_origin: Instant::now(),
        }
    }

    pub(crate) async fn handle_command(
        &mut self,
        command: CoreCommand,
        trust: &TrustHandle,
        net: &mpsc::Sender<NetCommand>,
        events: &mpsc::Sender<CoreEvent>,
        net_events: Option<&mut mpsc::Receiver<NetEvent>>,
    ) -> Result<(), CoreError> {
        command.validate()?;
        match command {
            CoreCommand::StartPairing { target } => {
                self.start_pairing(target, trust, net, events, net_events)
                    .await
            }
            CoreCommand::ConfirmPairing { peer_id } => {
                self.confirm_pairing(parse_peer_id(&peer_id)?, trust, net, events)
                    .await
            }
            CoreCommand::ReportPairingMismatch { peer_id } => {
                self.report_mismatch(parse_peer_id(&peer_id)?, trust, net, events)
                    .await
            }
            CoreCommand::CancelPairing { peer_id } => {
                self.cancel_pairing(parse_peer_id(&peer_id)?, trust, net, events)
                    .await
            }
            _ => Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "command is outside the pairing actor",
            )),
        }
    }

    pub(crate) async fn handle_net_event(
        &mut self,
        event: NetEvent,
        trust: &TrustHandle,
        net: &mpsc::Sender<NetCommand>,
        events: &mpsc::Sender<CoreEvent>,
    ) -> Result<Option<NetEvent>, CoreError> {
        match event {
            NetEvent::AuthorizePeer {
                peer_id,
                pubkey,
                reply,
            } => {
                let decision = gate_from_authorize(
                    authorize_with_mismatch_event(trust, peer_id, pubkey, events).await,
                );
                let _ = reply.send(decision);
                Ok(None)
            }
            NetEvent::ConnectionOpened { info } => {
                let peer_id = info.peer_id;
                if !self.record_connection(info) {
                    return Ok(None);
                }
                if let Some(frames) = self.pending_pair_frames.remove(&peer_id) {
                    for frame in frames {
                        self.handle_pair_frame(frame, trust, net, events).await?;
                    }
                }
                Ok(None)
            }
            NetEvent::ConnectionClosed {
                peer_id, conn_gen, ..
            } => {
                if self
                    .connections
                    .get(&peer_id)
                    .is_some_and(|live| Some(live.conn_gen) != conn_gen)
                {
                    return Ok(None);
                }
                self.pending_pair_frames.remove(&peer_id);
                let info = self.connections.remove(&peer_id);
                if let Some(closed) = conn_gen {
                    // 先收到关闭时亦记住代次，迟到的 ConnectionOpened 不得恢复原连接。
                    let prev = self.last_closed_conn_gen.entry(peer_id).or_insert(0);
                    *prev = (*prev).max(closed);
                }
                if self
                    .pending_trust_refresh
                    .as_ref()
                    .is_some_and(|pending| pending.peer_id == peer_id)
                {
                    let pending = self.pending_trust_refresh.take();
                    self.gate.cancel();
                    if let Some(pending) = pending {
                        let _ = trust
                            .set_pin(
                                pending.peer_id.to_hex_string(),
                                pending.info.peer_pubkey.to_hex_string(),
                                TrustState::Untrusted,
                            )
                            .await;
                        self.publish_trust(pending.peer_id, "Untrusted", events)
                            .await?;
                        self.publish_failure(
                            Some(pending.peer_id),
                            ErrorCode::PeerDisconnected,
                            None,
                            events,
                        )
                        .await?;
                    }
                    return Ok(None);
                }
                if self.gate.active_peer() == Some(&peer_id) {
                    self.gate.cancel();
                    if let Some(info) = info
                        && set_untrusted_if_pending(trust, &info)
                            .await
                            .map_err(trust_error)?
                    {
                        self.publish_trust(peer_id, "Untrusted", events).await?;
                    }
                }
                Ok(None)
            }
            NetEvent::PairFrameReceived { frame } => {
                let peer_id = match &frame {
                    PairFrame::Request { peer_id, .. } | PairFrame::Response { peer_id, .. } => {
                        *peer_id
                    }
                };
                if !self.connections.contains_key(&peer_id) {
                    if !self.pending_pair_frames.contains_key(&peer_id)
                        && self.pending_pair_frames.len() >= MAX_PENDING_PAIR_PEERS
                    {
                        disconnect_peer(net, peer_id).await?;
                        return Err(CoreError::new(
                            ErrorCode::ProtocolViolation,
                            "too many peers are awaiting connection authorization",
                        ));
                    }
                    let frames = self.pending_pair_frames.entry(peer_id).or_default();
                    if frames.len() < 4 {
                        frames.push(frame);
                        return Ok(None);
                    }
                    disconnect_peer(net, peer_id).await?;
                    return Err(CoreError::new(
                        ErrorCode::ProtocolViolation,
                        "too many pairing frames arrived before connection authorization",
                    ));
                }
                self.handle_pair_frame(frame, trust, net, events).await?;
                Ok(None)
            }
            other => Ok(Some(other)),
        }
    }

    /// Connect one explicitly selected transfer target while servicing authorization events.
    pub(crate) async fn connect_target_for_transfer(
        &mut self,
        target: DtoTarget,
        trust: &TrustHandle,
        net: &mpsc::Sender<NetCommand>,
        events: &mpsc::Sender<CoreEvent>,
        net_events: &mut mpsc::Receiver<NetEvent>,
    ) -> Result<ConnectionInfo, CoreError> {
        let target = peer_target(target)?;
        let mut info = if let Some(info) = self.connections.get(&target.peer_id) {
            info.clone()
        } else {
            self.connect_with_events(&target, trust, net, events, net_events)
                .await?
        };
        if info.peer_id != target.peer_id {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "connected peer does not match transfer target",
            ));
        }
        // ConnectionInfo is a handshake snapshot. Pairing/revocation may have changed the
        // durable verdict since then; never dispatch on that stale snapshot.
        info.trust = gate_from_authorize(
            authorize_with_mismatch_event(trust, info.peer_id, info.peer_pubkey, events).await,
        );
        self.connections.insert(info.peer_id, info.clone());
        Ok(info)
    }

    async fn start_pairing(
        &mut self,
        target: DtoTarget,
        trust: &TrustHandle,
        net: &mpsc::Sender<NetCommand>,
        events: &mpsc::Sender<CoreEvent>,
        net_events: Option<&mut mpsc::Receiver<NetEvent>>,
    ) -> Result<(), CoreError> {
        let target = peer_target(target)?;
        let info = if let Some(info) = self.connections.get(&target.peer_id) {
            info.clone()
        } else if let Some(net_events) = net_events {
            self.connect_with_events(&target, trust, net, events, net_events)
                .await?
        } else {
            return Err(CoreError::new(
                ErrorCode::IoError,
                "network event receiver is required to connect for pairing",
            ));
        };
        if info.peer_id != target.peer_id {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "connected peer does not match pairing target",
            ));
        }
        self.connections.insert(info.peer_id, info.clone());
        let method = self.ensure_repair_allowed(trust, &info, events).await?;
        let action = self
            .begin(&info, method, PairingRole::Initiator)
            .map_err(pairing_error)?;
        // Keep the durable Revoked marker until full fingerprint verification succeeds; otherwise
        // cancelling or restarting a Pending re-pair could silently downgrade it to ordinary SAS.
        if method != PairMethod::Fingerprint
            && let Err(error) = trust
                .set_pin(
                    info.peer_id.to_hex_string(),
                    info.peer_pubkey.to_hex_string(),
                    TrustState::Pending,
                )
                .await
        {
            self.gate.cancel();
            return Err(trust_error(error));
        }
        let request = PairReq {
            method,
            peer_id: self.local_peer_id,
            spake2_msg: None,
            key_confirm_mac: None,
        };
        let (reply, response) = oneshot::channel();
        if net
            .send(NetCommand::SendPairReq {
                target,
                request,
                reply,
            })
            .await
            .is_err()
        {
            self.gate.cancel();
            let reverted = set_untrusted_if_pending(trust, &info)
                .await
                .map_err(trust_error)?;
            if reverted {
                self.publish_trust(info.peer_id, "Untrusted", events)
                    .await?;
            }
            return Err(CoreError::new(
                ErrorCode::IoError,
                "network command channel is closed",
            ));
        }
        if let Err(error) = response.await.map_err(|_| {
            CoreError::new(
                ErrorCode::IoError,
                "pair request acknowledgement was dropped",
            )
        })? {
            self.gate.cancel();
            let reverted = set_untrusted_if_pending(trust, &info)
                .await
                .map_err(trust_error)?;
            if reverted {
                self.publish_trust(info.peer_id, "Untrusted", events)
                    .await?;
            }
            return Err(net_error(error));
        }
        self.publish_pending_and_code(info.peer_id, action, events)
            .await
    }

    async fn connect_with_events(
        &mut self,
        target: &PeerTarget,
        trust: &TrustHandle,
        net: &mpsc::Sender<NetCommand>,
        events: &mpsc::Sender<CoreEvent>,
        net_events: &mut mpsc::Receiver<NetEvent>,
    ) -> Result<ConnectionInfo, CoreError> {
        let (reply, response) = oneshot::channel();
        net.send(NetCommand::Connect {
            target: target.clone(),
            reply,
        })
        .await
        .map_err(|_| CoreError::new(ErrorCode::IoError, "network command channel is closed"))?;
        tokio::pin!(response);
        loop {
            tokio::select! {
                connected = &mut response => {
                    return connected
                        .map_err(|_| CoreError::new(ErrorCode::IoError, "connection acknowledgement was dropped"))?
                        .map_err(net_error);
                }
                event = net_events.recv(), if self.deferred_net_events.len() < crate::runtime::CORE_CHANNEL_CAPACITY => {
                    let event = event.ok_or_else(|| {
                        CoreError::new(ErrorCode::IoError, "network event channel is closed")
                    })?;
                    if let Some(deferred) = self.handle_net_event(event, trust, net, events).await? {
                        self.deferred_net_events.push_back(deferred);
                    }
                }
            }
        }
    }

    pub(crate) fn pop_deferred_net_event(&mut self) -> Option<NetEvent> {
        self.deferred_net_events.pop_front()
    }

    pub(crate) fn connection(&self, peer_id: &PeerId) -> Option<&ConnectionInfo> {
        self.connections.get(peer_id)
    }

    pub(crate) fn connection_tiers(&self) -> Vec<(PeerId, LinkTier)> {
        let mut tiers: Vec<(PeerId, LinkTier)> = self
            .connections
            .iter()
            .map(|(peer_id, info)| (*peer_id, info.path_tier))
            .collect();
        tiers.sort_by_key(|(peer_id, _)| peer_id.to_hex_string());
        tiers
    }

    pub(crate) fn record_connection(&mut self, info: ConnectionInfo) -> bool {
        if self
            .last_closed_conn_gen
            .get(&info.peer_id)
            .is_some_and(|closed_gen| info.conn_gen <= *closed_gen)
        {
            return false;
        }
        if self
            .connections
            .get(&info.peer_id)
            .is_none_or(|current| current.conn_gen <= info.conn_gen)
        {
            self.connections.insert(info.peer_id, info);
            return true;
        }
        false
    }

    #[cfg(test)]
    pub(crate) fn remove_connection(&mut self, peer_id: &PeerId) {
        self.connections.remove(peer_id);
    }

    async fn handle_pair_frame(
        &mut self,
        frame: PairFrame,
        trust: &TrustHandle,
        net: &mpsc::Sender<NetCommand>,
        events: &mpsc::Sender<CoreEvent>,
    ) -> Result<(), CoreError> {
        match frame {
            PairFrame::Request { peer_id, request } => {
                self.handle_pair_request(peer_id, request, trust, net, events)
                    .await
            }
            PairFrame::Response { peer_id, response } => {
                self.handle_pair_response(peer_id, response, trust, net, events)
                    .await
            }
        }
    }

    async fn handle_pair_request(
        &mut self,
        peer_id: PeerId,
        request: PairReq,
        trust: &TrustHandle,
        net: &mpsc::Sender<NetCommand>,
        events: &mpsc::Sender<CoreEvent>,
    ) -> Result<(), CoreError> {
        let Some(info) = self.connections.get(&peer_id).cloned() else {
            return disconnect_peer(net, peer_id).await;
        };
        if request.peer_id != peer_id {
            self.publish_failure(Some(peer_id), ErrorCode::ProtocolViolation, None, events)
                .await?;
            return disconnect_peer(net, peer_id).await;
        }
        if let Some(PairingAction::RejectAndDisconnect { .. }) =
            PairingGate::reject_unsupported_method(request.method)
        {
            return self
                .reject_incoming(peer_id, request.method, None, None, net, events)
                .await;
        }
        let required_method = match self.ensure_repair_allowed(trust, &info, events).await {
            Ok(method) => method,
            Err(error) => {
                return self
                    .reject_incoming(peer_id, request.method, Some(error.code), None, net, events)
                    .await;
            }
        };
        if required_method == PairMethod::Fingerprint && request.method != PairMethod::Fingerprint {
            return self
                .reject_incoming(
                    peer_id,
                    request.method,
                    Some(ErrorCode::TrustRequired),
                    None,
                    net,
                    events,
                )
                .await;
        }
        let action = match self.begin(&info, request.method, PairingRole::Responder) {
            Ok(action) => action,
            Err(PairingError::CooldownLocked { remaining_ms }) => {
                return self
                    .reject_incoming(
                        peer_id,
                        request.method,
                        Some(ErrorCode::PairingCooldownLocked),
                        Some(remaining_ms),
                        net,
                        events,
                    )
                    .await;
            }
            Err(error) => {
                return self
                    .reject_incoming(
                        peer_id,
                        request.method,
                        Some(error.code()),
                        None,
                        net,
                        events,
                    )
                    .await;
            }
        };
        if required_method != PairMethod::Fingerprint
            && let Err(error) = trust
                .set_pin(
                    peer_id.to_hex_string(),
                    info.peer_pubkey.to_hex_string(),
                    TrustState::Pending,
                )
                .await
        {
            self.gate.cancel();
            return self
                .reject_incoming(
                    peer_id,
                    request.method,
                    Some(parse_error_code(error.code())),
                    None,
                    net,
                    events,
                )
                .await;
        }
        self.publish_pending_and_code(peer_id, action, events).await
    }

    async fn handle_pair_response(
        &mut self,
        peer_id: PeerId,
        response: PairRsp,
        trust: &TrustHandle,
        net: &mpsc::Sender<NetCommand>,
        events: &mpsc::Sender<CoreEvent>,
    ) -> Result<(), CoreError> {
        let Some(info) = self.connections.get(&peer_id).cloned() else {
            return disconnect_peer(net, peer_id).await;
        };
        if response.peer_id != peer_id || self.gate.active_method() != Some(response.method) {
            self.gate.cancel();
            self.publish_failure(Some(peer_id), ErrorCode::ProtocolViolation, None, events)
                .await?;
            return disconnect_peer(net, peer_id).await;
        }
        if !response.accepted && response.error_code != Some(ErrorCode::SasMismatch) {
            self.gate.cancel();
            return self
                .fail_pairing(
                    peer_id,
                    PairingFailure {
                        method: response.method,
                        code: response.error_code.unwrap_or(ErrorCode::ProtocolViolation),
                        retry_in_ms: None,
                        reply_peer: false,
                    },
                    trust,
                    net,
                    events,
                )
                .await;
        }
        match self
            .gate
            .peer_replied(&peer_id, response.accepted, self.now_ms())
        {
            Ok(PairingAction::AwaitPeer) => Ok(()),
            Ok(action @ PairingAction::TrustPeer { .. }) => {
                self.complete_pairing(peer_id, info, action, trust, net, events)
                    .await
            }
            Ok(PairingAction::Disconnect { code }) => {
                self.fail_pairing(
                    peer_id,
                    PairingFailure {
                        method: response.method,
                        code,
                        retry_in_ms: None,
                        reply_peer: false,
                    },
                    trust,
                    net,
                    events,
                )
                .await
            }
            Ok(PairingAction::CooldownLocked { remaining_ms }) => {
                self.fail_pairing(
                    peer_id,
                    PairingFailure {
                        method: response.method,
                        code: ErrorCode::PairingCooldownLocked,
                        retry_in_ms: Some(remaining_ms),
                        reply_peer: false,
                    },
                    trust,
                    net,
                    events,
                )
                .await
            }
            Ok(PairingAction::RejectAndDisconnect { code, .. }) => {
                self.fail_pairing(
                    peer_id,
                    PairingFailure {
                        method: response.method,
                        code: code.unwrap_or(ErrorCode::ProtocolViolation),
                        retry_in_ms: None,
                        reply_peer: false,
                    },
                    trust,
                    net,
                    events,
                )
                .await
            }
            Ok(PairingAction::ShowCode { .. }) => Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "unexpected pairing action for response",
            )),
            Err(error) => {
                self.publish_failure(Some(peer_id), error.code(), None, events)
                    .await?;
                disconnect_peer(net, peer_id).await
            }
        }
    }

    async fn confirm_pairing(
        &mut self,
        peer_id: PeerId,
        trust: &TrustHandle,
        net: &mpsc::Sender<NetCommand>,
        events: &mpsc::Sender<CoreEvent>,
    ) -> Result<(), CoreError> {
        self.ensure_active_peer(peer_id)?;
        let Some(info) = self.connections.get(&peer_id).cloned() else {
            return Err(CoreError::new(
                ErrorCode::PeerDisconnected,
                "pairing peer is disconnected",
            ));
        };
        let action = match self.gate.confirm_local(self.now_ms()) {
            Ok(action) => action,
            Err(error) => {
                if error == PairingError::TimedOut
                    && set_untrusted_if_pending(trust, &info)
                        .await
                        .map_err(trust_error)?
                {
                    self.publish_trust(peer_id, "Untrusted", events).await?;
                    self.publish_failure(Some(peer_id), ErrorCode::SasMismatch, None, events)
                        .await?;
                    disconnect_peer(net, peer_id).await?;
                }
                return Err(pairing_error(error));
            }
        };
        match action {
            PairingAction::AwaitPeer => {
                // Each side transmits its local confirmation independently. Neither side writes
                // Trusted until both the local intent and the peer's accepted response exist.
                send_pair_response(
                    net,
                    peer_id,
                    PairRsp {
                        method: self.gate.active_method().unwrap_or(PairMethod::Sas6),
                        peer_id: self.local_peer_id,
                        accepted: true,
                        reason: None,
                        error_code: None,
                    },
                )
                .await?;
                Ok(())
            }
            action @ PairingAction::TrustPeer { .. } => {
                self.complete_pairing(peer_id, info, action, trust, net, events)
                    .await
            }
            PairingAction::RejectAndDisconnect { code, .. } => {
                self.fail_pairing(
                    peer_id,
                    PairingFailure {
                        method: self.gate.active_method().unwrap_or(PairMethod::Sas6),
                        code: code.unwrap_or(ErrorCode::ProtocolViolation),
                        retry_in_ms: None,
                        reply_peer: true,
                    },
                    trust,
                    net,
                    events,
                )
                .await
            }
            PairingAction::Disconnect { code } => {
                self.fail_pairing(
                    peer_id,
                    PairingFailure {
                        method: self.gate.active_method().unwrap_or(PairMethod::Sas6),
                        code,
                        retry_in_ms: None,
                        reply_peer: false,
                    },
                    trust,
                    net,
                    events,
                )
                .await
            }
            PairingAction::CooldownLocked { remaining_ms } => {
                self.fail_pairing(
                    peer_id,
                    PairingFailure {
                        method: self.gate.active_method().unwrap_or(PairMethod::Sas6),
                        code: ErrorCode::PairingCooldownLocked,
                        retry_in_ms: Some(remaining_ms),
                        reply_peer: true,
                    },
                    trust,
                    net,
                    events,
                )
                .await
            }
            PairingAction::ShowCode { .. } => Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "unexpected pairing action for local confirmation",
            )),
        }
    }

    async fn report_mismatch(
        &mut self,
        peer_id: PeerId,
        trust: &TrustHandle,
        net: &mpsc::Sender<NetCommand>,
        events: &mpsc::Sender<CoreEvent>,
    ) -> Result<(), CoreError> {
        self.ensure_active_peer(peer_id)?;
        let method = self.gate.active_method().unwrap_or(PairMethod::Sas6);
        let info = self.connections.get(&peer_id).cloned();
        match self.gate.report_local_mismatch(self.now_ms()) {
            Ok(PairingAction::RejectAndDisconnect { code, .. }) => {
                self.fail_pairing(
                    peer_id,
                    PairingFailure {
                        method,
                        code: code.unwrap_or(ErrorCode::SasMismatch),
                        retry_in_ms: None,
                        reply_peer: true,
                    },
                    trust,
                    net,
                    events,
                )
                .await
            }
            Ok(PairingAction::CooldownLocked { remaining_ms }) => {
                self.fail_pairing(
                    peer_id,
                    PairingFailure {
                        method,
                        code: ErrorCode::PairingCooldownLocked,
                        retry_in_ms: Some(remaining_ms),
                        reply_peer: true,
                    },
                    trust,
                    net,
                    events,
                )
                .await
            }
            Ok(_) => Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "unexpected pairing action for mismatch",
            )),
            Err(error) => {
                if error == PairingError::TimedOut
                    && let Some(info) = info
                    && set_untrusted_if_pending(trust, &info)
                        .await
                        .map_err(trust_error)?
                {
                    self.publish_trust(info.peer_id, "Untrusted", events)
                        .await?;
                    self.publish_failure(Some(info.peer_id), ErrorCode::SasMismatch, None, events)
                        .await?;
                    disconnect_peer(net, info.peer_id).await?;
                }
                Err(pairing_error(error))
            }
        }
    }

    async fn cancel_pairing(
        &mut self,
        peer_id: PeerId,
        trust: &TrustHandle,
        net: &mpsc::Sender<NetCommand>,
        events: &mpsc::Sender<CoreEvent>,
    ) -> Result<(), CoreError> {
        if self.gate.active_peer() != Some(&peer_id) {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "no pairing for peer",
            ));
        }
        let info = self.connections.get(&peer_id).cloned();
        let pending_refresh = self
            .pending_trust_refresh
            .as_ref()
            .is_some_and(|pending| pending.peer_id == peer_id)
            .then(|| self.pending_trust_refresh.take())
            .flatten();
        self.gate.cancel();
        if let Some(pending) = pending_refresh {
            trust
                .set_pin(
                    peer_id.to_hex_string(),
                    pending.info.peer_pubkey.to_hex_string(),
                    TrustState::Untrusted,
                )
                .await
                .map_err(trust_error)?;
            self.publish_trust(peer_id, "Untrusted", events).await?;
        } else if let Some(info) = info
            && set_untrusted_if_pending(trust, &info)
                .await
                .map_err(trust_error)?
        {
            self.publish_trust(peer_id, "Untrusted", events).await?;
        }
        disconnect_peer(net, peer_id).await
    }

    async fn complete_pairing(
        &mut self,
        peer_id: PeerId,
        info: ConnectionInfo,
        action: PairingAction,
        trust: &TrustHandle,
        net: &mpsc::Sender<NetCommand>,
        events: &mpsc::Sender<CoreEvent>,
    ) -> Result<(), CoreError> {
        let reply_accepted = match action {
            PairingAction::TrustPeer { reply_accepted } => reply_accepted,
            _ => {
                return Err(CoreError::new(
                    ErrorCode::ProtocolViolation,
                    "pairing completion action is invalid",
                ));
            }
        };
        if self.gate.active_method() == Some(PairMethod::Fingerprint) {
            trust
                .set_pin(
                    peer_id.to_hex_string(),
                    info.peer_pubkey.to_hex_string(),
                    TrustState::Pending,
                )
                .await
                .map_err(trust_error)?;
        }
        if let Err(error) = trust
            .set_pin(
                peer_id.to_hex_string(),
                info.peer_pubkey.to_hex_string(),
                TrustState::Trusted,
            )
            .await
        {
            let code = parse_error_code(error.code());
            self.gate.cancel();
            let _ = disconnect_peer(net, peer_id).await;
            self.publish_failure(Some(peer_id), code, None, events)
                .await?;
            return Err(trust_error(error));
        }
        if self.pending_trust_refresh.is_some() {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "pairing trust refresh is already in progress",
            ));
        }
        let method = self.gate.active_method().unwrap_or(PairMethod::Sas6);
        let (refresh_reply, refresh_result) = oneshot::channel();
        net.send(NetCommand::RefreshTrust {
            peer_id,
            reply: refresh_reply,
        })
        .await
        .map_err(|_| CoreError::new(ErrorCode::IoError, "network command channel is closed"))?;
        // 绝不在 Core 事件循环里同步 await `RefreshTrust`：真实网络刷新会先发回
        // `NetEvent::AuthorizePeer`，必须把后续收口拆为独立可取消安全的等待态。
        self.pending_trust_refresh = Some(PendingTrustRefresh {
            peer_id,
            info,
            reply_accepted,
            method,
            receiver: refresh_result,
        });
        Ok(())
    }

    /// 取消安全地等待在途 `RefreshTrust` 回执；无在途刷新时保持挂起。
    pub(crate) async fn next_trust_refresh(&mut self) -> Result<(), gridyard_net::NetError> {
        match self.pending_trust_refresh.as_mut() {
            Some(pending) => match (&mut pending.receiver).await {
                Ok(inner) => inner,
                Err(_) => Err(gridyard_net::NetError::io(
                    "trust refresh acknowledgement was dropped",
                )),
            },
            None => std::future::pending().await,
        }
    }

    /// 完成在途信任刷新：只有真实重裁为 `TrustedMatch` 才发送确认并上报 `PairingCompleted`；
    /// 否则回滚为 `Untrusted`、断开连接并上报 `PairingFailed`。
    pub(crate) async fn finish_trust_refresh(
        &mut self,
        refresh: Result<(), gridyard_net::NetError>,
        trust: &TrustHandle,
        net: &mpsc::Sender<NetCommand>,
        events: &mpsc::Sender<CoreEvent>,
    ) -> Result<(), CoreError> {
        let Some(pending) = self.pending_trust_refresh.take() else {
            return Ok(());
        };
        if let Err(error) = refresh {
            let code = error.code.clone();
            self.gate.cancel();
            let _ = trust
                .set_pin(
                    pending.peer_id.to_hex_string(),
                    pending.info.peer_pubkey.to_hex_string(),
                    TrustState::Untrusted,
                )
                .await;
            let _ = disconnect_peer(net, pending.peer_id).await;
            self.publish_failure(Some(pending.peer_id), code, None, events)
                .await?;
            return Err(net_error(error));
        }
        if pending.reply_accepted {
            send_pair_response(
                net,
                pending.peer_id,
                PairRsp {
                    method: pending.method,
                    peer_id: self.local_peer_id,
                    accepted: true,
                    reason: None,
                    error_code: None,
                },
            )
            .await?;
        }
        self.gate.completed();
        self.publish_trust(pending.peer_id, "Trusted", events)
            .await?;
        events
            .send(CoreEvent::PairingCompleted {
                peer_id: pending.peer_id.to_hex_string(),
            })
            .await
            .map_err(|_| CoreError::new(ErrorCode::IoError, "core event channel is closed"))
    }

    async fn fail_pairing(
        &mut self,
        peer_id: PeerId,
        failure: PairingFailure,
        trust: &TrustHandle,
        net: &mpsc::Sender<NetCommand>,
        events: &mpsc::Sender<CoreEvent>,
    ) -> Result<(), CoreError> {
        let info = self.connections.get(&peer_id).cloned();
        let trust_result = match info.as_ref() {
            Some(info) => set_untrusted_if_pending(trust, info)
                .await
                .map_err(trust_error),
            None => Ok(false),
        };
        let response_result = if failure.reply_peer {
            send_pair_response(
                net,
                peer_id,
                PairRsp {
                    method: failure.method,
                    peer_id: self.local_peer_id,
                    accepted: false,
                    reason: None,
                    error_code: Some(failure.code.clone()),
                },
            )
            .await
        } else {
            Ok(())
        };
        let disconnect_result = disconnect_peer(net, peer_id).await;
        if trust_result? {
            self.publish_trust(peer_id, "Untrusted", events).await?;
        }
        self.publish_failure(Some(peer_id), failure.code, failure.retry_in_ms, events)
            .await?;
        response_result?;
        disconnect_result
    }

    async fn reject_incoming(
        &mut self,
        peer_id: PeerId,
        method: PairMethod,
        code: Option<ErrorCode>,
        retry_in_ms: Option<u64>,
        net: &mpsc::Sender<NetCommand>,
        events: &mpsc::Sender<CoreEvent>,
    ) -> Result<(), CoreError> {
        send_pair_response(
            net,
            peer_id,
            PairRsp {
                method,
                peer_id: self.local_peer_id,
                accepted: false,
                reason: None,
                error_code: code.clone(),
            },
        )
        .await?;
        let _ = disconnect_peer(net, peer_id).await;
        if let Some(code) = code {
            self.publish_failure(Some(peer_id), code, retry_in_ms, events)
                .await?;
        }
        Ok(())
    }

    async fn ensure_repair_allowed(
        &self,
        trust: &TrustHandle,
        info: &ConnectionInfo,
        events: &mpsc::Sender<CoreEvent>,
    ) -> Result<PairMethod, CoreError> {
        match authorize_with_mismatch_event(trust, info.peer_id, info.peer_pubkey, events).await {
            Ok(()) => Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "peer is already trusted",
            )),
            Err(TrustError::Required {
                detail: TrustRequiredDetail::Revoked,
            }) => Ok(PairMethod::Fingerprint),
            Err(TrustError::Required {
                detail: TrustRequiredDetail::Untrusted | TrustRequiredDetail::Pending,
            }) => Ok(PairMethod::Sas6),
            Err(error) => Err(trust_error(error)),
        }
    }

    fn ensure_active_peer(&self, peer_id: PeerId) -> Result<(), CoreError> {
        if self.gate.active_peer() == Some(&peer_id) {
            Ok(())
        } else {
            Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "pairing command does not match the active peer",
            ))
        }
    }

    fn begin(
        &mut self,
        info: &ConnectionInfo,
        method: PairMethod,
        role: PairingRole,
    ) -> Result<PairingAction, PairingError> {
        self.gate.begin(
            info.peer_id,
            &SasInput {
                local_pubkey: &self.local_pubkey,
                peer_pubkey: &info.peer_pubkey,
                exporter: info.sas_exporter.as_bytes(),
            },
            method,
            role,
            self.now_ms(),
        )
    }

    async fn publish_pending_and_code(
        &self,
        peer_id: PeerId,
        action: PairingAction,
        events: &mpsc::Sender<CoreEvent>,
    ) -> Result<(), CoreError> {
        self.publish_trust(peer_id, "Pending", events).await?;
        match action {
            PairingAction::ShowCode { code } => events
                .send(CoreEvent::PairingCode {
                    peer_id: peer_id.to_hex_string(),
                    code,
                })
                .await
                .map_err(|_| CoreError::new(ErrorCode::IoError, "core event channel is closed")),
            _ => Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "pairing start did not produce a code",
            )),
        }
    }

    async fn publish_trust(
        &self,
        peer_id: PeerId,
        visual_state: &str,
        events: &mpsc::Sender<CoreEvent>,
    ) -> Result<(), CoreError> {
        events
            .send(CoreEvent::TrustChanged {
                peer_id: peer_id.to_hex_string(),
                visual_state: visual_state.to_owned(),
            })
            .await
            .map_err(|_| CoreError::new(ErrorCode::IoError, "core event channel is closed"))
    }

    async fn publish_failure(
        &self,
        peer_id: Option<PeerId>,
        code: ErrorCode,
        retry_in_ms: Option<u64>,
        events: &mpsc::Sender<CoreEvent>,
    ) -> Result<(), CoreError> {
        events
            .send(CoreEvent::PairingFailed {
                peer_id: peer_id.map(|peer_id| peer_id.to_hex_string()),
                code: code.code().to_owned(),
                retry_in_ms,
            })
            .await
            .map_err(|_| CoreError::new(ErrorCode::IoError, "core event channel is closed"))
    }

    pub(crate) fn timeout_remaining_ms(&self) -> Option<u64> {
        if self.pending_trust_refresh.is_some() {
            return None;
        }
        self.gate.timeout_remaining_ms(self.now_ms())
    }

    pub(crate) async fn expire_active_timeout(
        &mut self,
        trust: &TrustHandle,
        net: &mpsc::Sender<NetCommand>,
        events: &mpsc::Sender<CoreEvent>,
    ) -> Result<bool, CoreError> {
        let Some(peer_id) = self.gate.expire_if_due(self.now_ms()) else {
            return Ok(false);
        };
        if let Some(info) = self.connections.get(&peer_id).cloned()
            && set_untrusted_if_pending(trust, &info)
                .await
                .map_err(trust_error)?
        {
            self.publish_trust(peer_id, "Untrusted", events).await?;
        }
        self.publish_failure(Some(peer_id), ErrorCode::SasMismatch, None, events)
            .await?;
        disconnect_peer(net, peer_id).await?;
        Ok(true)
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.clock_origin.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

fn parse_peer_id(peer_id: &str) -> Result<PeerId, CoreError> {
    Hex64::from_hex(peer_id)
        .ok_or_else(|| CoreError::new(ErrorCode::ProtocolViolation, "invalid peer_id"))
}

fn peer_target(target: DtoTarget) -> Result<PeerTarget, CoreError> {
    let peer_id = parse_peer_id(&target.peer_id)?;
    let addrs = target
        .addresses
        .iter()
        .map(|address| {
            address
                .parse::<std::net::IpAddr>()
                .map(|ip| SocketAddr::new(ip, target.tcp_port))
                .map_err(|_| CoreError::new(ErrorCode::ProtocolViolation, "invalid IP literal"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(PeerTarget {
        peer_id,
        addrs,
        relay: None,
    })
}

async fn send_pair_response(
    net: &mpsc::Sender<NetCommand>,
    peer_id: PeerId,
    response: PairRsp,
) -> Result<(), CoreError> {
    let (reply, acknowledgement) = oneshot::channel();
    net.send(NetCommand::SendPairRsp {
        peer_id,
        response,
        reply,
    })
    .await
    .map_err(|_| CoreError::new(ErrorCode::IoError, "network command channel is closed"))?;
    acknowledgement
        .await
        .map_err(|_| {
            CoreError::new(
                ErrorCode::IoError,
                "pair response acknowledgement was dropped",
            )
        })?
        .map_err(net_error)
}

async fn disconnect_peer(net: &mpsc::Sender<NetCommand>, peer_id: PeerId) -> Result<(), CoreError> {
    net.send(NetCommand::DisconnectPeer { peer_id })
        .await
        .map_err(|_| CoreError::new(ErrorCode::IoError, "network command channel is closed"))
}

async fn set_untrusted_if_pending(
    trust: &TrustHandle,
    info: &ConnectionInfo,
) -> Result<bool, TrustError> {
    let entries = trust.inspect().await?;
    if entries.iter().any(|entry| {
        entry.peer_id == info.peer_id.to_hex_string() && entry.state == TrustState::Pending
    }) {
        trust
            .set_pin(
                info.peer_id.to_hex_string(),
                info.peer_pubkey.to_hex_string(),
                TrustState::Untrusted,
            )
            .await?;
        Ok(true)
    } else {
        Ok(false)
    }
}

fn pairing_error(error: PairingError) -> CoreError {
    CoreError::new(error.code(), "pairing operation was rejected")
}

fn trust_error(error: TrustError) -> CoreError {
    CoreError::new(
        parse_error_code(error.code()),
        "trust store rejected pairing",
    )
}

fn parse_error_code(code: &str) -> ErrorCode {
    match ErrorCode::parse(code) {
        Ok(code) => code,
        Err(_) => ErrorCode::TrustPinsCorrupted,
    }
}

fn net_error(error: gridyard_net::NetError) -> CoreError {
    CoreError::new(error.code, error.detail)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use gridyard_net::api::{NotPairedDetail, SasExporter, TrustGate};
    use gridyard_proto::control::hello::peer_id_from_pubkey;
    use gridyard_proto::json_scalar::Hex64;
    use gridyard_storage::{Storage, TrustState};

    use super::*;
    use crate::trust_gate::allows_business_frames;

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "gridyard-core-pairing-{}-{sequence}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create pair test directory");
            Self(path)
        }

        fn app_dir(&self) -> PathBuf {
            self.0.join("app")
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    type TestSetup = (
        TestDirectory,
        Storage,
        PairingActor,
        mpsc::Sender<NetCommand>,
        mpsc::Receiver<NetCommand>,
        mpsc::Sender<CoreEvent>,
        mpsc::Receiver<CoreEvent>,
        ConnectionInfo,
    );

    fn setup() -> TestSetup {
        let directory = TestDirectory::new();
        let (storage, _) = Storage::open(&directory.app_dir()).expect("open test storage");
        let local_bytes = [0x11; 32];
        let peer_bytes = [0x22; 32];
        let local_pubkey = Hex64::from_bytes(local_bytes);
        let peer_pubkey = Hex64::from_bytes(peer_bytes);
        let peer_id = peer_id_from_pubkey(&peer_bytes);
        let actor = PairingActor::new(peer_id_from_pubkey(&local_bytes), local_pubkey);
        let info = ConnectionInfo {
            peer_id,
            peer_pubkey,
            device_name: "pair-test".to_owned(),
            path_tier: gridyard_proto::control::LinkTier::Tier0Direct,
            conn_gen: 1,
            trust: TrustGate::NotPaired {
                detail: NotPairedDetail::Untrusted,
            },
            direct_endpoint: None,
            sas_exporter: SasExporter::from_bytes([0x33; 32]),
        };
        let (net_tx, net_rx) = mpsc::channel(16);
        let (event_tx, event_rx) = mpsc::channel(16);
        (
            directory, storage, actor, net_tx, net_rx, event_tx, event_rx, info,
        )
    }

    async fn connect_test_peer(
        actor: &mut PairingActor,
        info: &ConnectionInfo,
        storage: &Storage,
        net: &mpsc::Sender<NetCommand>,
        events: &mpsc::Sender<CoreEvent>,
    ) -> TrustGate {
        let (reply, response) = oneshot::channel();
        actor
            .handle_net_event(
                NetEvent::AuthorizePeer {
                    peer_id: info.peer_id,
                    pubkey: info.peer_pubkey,
                    reply,
                },
                storage.trust(),
                net,
                events,
            )
            .await
            .expect("authorize event handling");
        actor
            .handle_net_event(
                NetEvent::ConnectionOpened { info: info.clone() },
                storage.trust(),
                net,
                events,
            )
            .await
            .expect("connection event handling");
        response.await.expect("trust gate reply")
    }

    fn incoming_request(info: &ConnectionInfo, method: PairMethod) -> NetEvent {
        NetEvent::PairFrameReceived {
            frame: PairFrame::Request {
                peer_id: info.peer_id,
                request: PairReq {
                    method,
                    peer_id: info.peer_id,
                    spake2_msg: None,
                    key_confirm_mac: None,
                },
            },
        }
    }

    fn take_pair_response(command: NetCommand) -> (PeerId, PairRsp) {
        match command {
            NetCommand::SendPairRsp {
                peer_id,
                response,
                reply,
            } => {
                let _ = reply.send(Ok(()));
                (peer_id, response)
            }
            _ => panic!("expected pair response command"),
        }
    }

    /// 取出 `RefreshTrust` 命令的 `(peer_id, reply)`，便于测试显式回执「刷新已完成」。
    fn take_refresh_trust(
        command: NetCommand,
    ) -> (PeerId, oneshot::Sender<Result<(), gridyard_net::NetError>>) {
        match command {
            NetCommand::RefreshTrust { peer_id, reply } => (peer_id, reply),
            other => panic!("expected refresh trust command, got {other:?}"),
        }
    }

    fn take_disconnect(command: NetCommand) -> PeerId {
        match command {
            NetCommand::DisconnectPeer { peer_id } => peer_id,
            other => panic!("expected disconnect, got {other:?}"),
        }
    }

    async fn shutdown(storage: Storage) {
        tokio::task::spawn_blocking(move || storage.shutdown())
            .await
            .expect("join storage shutdown");
    }

    #[tokio::test]
    async fn pairing_frame_waits_for_authenticated_connection_info() {
        let (_directory, storage, mut actor, net_tx, mut net_rx, event_tx, mut event_rx, info) =
            setup();
        actor
            .handle_net_event(
                incoming_request(&info, PairMethod::Sas6),
                storage.trust(),
                &net_tx,
                &event_tx,
            )
            .await
            .expect("early pair request is deferred");
        assert!(net_rx.try_recv().is_err());
        assert!(event_rx.try_recv().is_err());
        assert!(
            storage
                .trust()
                .inspect()
                .await
                .expect("trust snapshot")
                .is_empty()
        );

        actor
            .handle_net_event(
                NetEvent::ConnectionOpened { info: info.clone() },
                storage.trust(),
                &net_tx,
                &event_tx,
            )
            .await
            .expect("authenticated connection releases deferred pair frame");
        assert!(matches!(
            event_rx.recv().await,
            Some(CoreEvent::TrustChanged { visual_state, .. }) if visual_state == "Pending"
        ));
        assert!(matches!(
            event_rx.recv().await,
            Some(CoreEvent::PairingCode { code, .. }) if code.len() == 6
        ));
        let entries = storage.trust().inspect().await.expect("trust snapshot");
        assert_eq!(entries[0].spki_hex, info.peer_pubkey.to_hex_string());
        assert_eq!(entries[0].state, TrustState::Pending);
        shutdown(storage).await;
    }

    #[tokio::test]
    async fn untrusted_peer_is_zero_business_and_success_persists_then_refreshes() {
        let (_directory, storage, mut actor, net_tx, mut net_rx, event_tx, mut event_rx, info) =
            setup();
        let gate = connect_test_peer(&mut actor, &info, &storage, &net_tx, &event_tx).await;
        assert_eq!(
            gate,
            TrustGate::NotPaired {
                detail: NotPairedDetail::Untrusted
            }
        );
        assert!(!allows_business_frames(&gate));

        actor
            .handle_net_event(
                incoming_request(&info, PairMethod::Sas6),
                storage.trust(),
                &net_tx,
                &event_tx,
            )
            .await
            .expect("pair request handling");
        assert!(
            matches!(event_rx.recv().await, Some(CoreEvent::TrustChanged { visual_state, .. }) if visual_state == "Pending")
        );
        assert!(
            matches!(event_rx.recv().await, Some(CoreEvent::PairingCode { code, .. }) if code.len() == 6)
        );

        let (reply_peer, response) = {
            let confirm = actor.handle_command(
                CoreCommand::ConfirmPairing {
                    peer_id: info.peer_id.to_hex_string(),
                },
                storage.trust(),
                &net_tx,
                &event_tx,
                None,
            );
            tokio::pin!(confirm);
            let response_command = tokio::select! {
                result = &mut confirm => panic!("confirmation finished before peer-acceptance reply: {result:?}"),
                command = net_rx.recv() => command.expect("local positive confirmation response"),
            };
            let response = take_pair_response(response_command);
            confirm.await.expect("record local confirmation");
            response
        };
        assert_eq!(reply_peer, info.peer_id);
        assert!(response.accepted);
        assert!(matches!(
            storage
                .trust()
                .authorize(
                    info.peer_id.to_hex_string(),
                    info.peer_pubkey.to_hex_string()
                )
                .await,
            Err(TrustError::Required {
                detail: TrustRequiredDetail::Pending
            })
        ));
        {
            actor
                .handle_net_event(
                    NetEvent::PairFrameReceived {
                        frame: PairFrame::Response {
                            peer_id: info.peer_id,
                            response: PairRsp {
                                method: PairMethod::Sas6,
                                peer_id: info.peer_id,
                                accepted: true,
                                reason: None,
                                error_code: None,
                            },
                        },
                    },
                    storage.trust(),
                    &net_tx,
                    &event_tx,
                )
                .await
                .expect("peer confirmation starts non-blocking trust refresh");
            let refresh = net_rx.recv().await.expect("trusted peer refresh command");
            let (refresh_peer, refresh_reply) = take_refresh_trust(refresh);
            assert_eq!(refresh_peer, info.peer_id);
            refresh_reply.send(Ok(())).expect("refresh trust ack");
            let refreshed = actor.next_trust_refresh().await;
            actor
                .finish_trust_refresh(refreshed, storage.trust(), &net_tx, &event_tx)
                .await
                .expect("peer has independently confirmed the SAS");
        }
        assert_eq!(
            storage
                .trust()
                .authorize(
                    info.peer_id.to_hex_string(),
                    info.peer_pubkey.to_hex_string()
                )
                .await,
            Ok(())
        );
        assert!(
            matches!(event_rx.recv().await, Some(CoreEvent::TrustChanged { visual_state, .. }) if visual_state == "Trusted")
        );
        assert!(matches!(
            event_rx.recv().await,
            Some(CoreEvent::PairingCompleted { .. })
        ));

        let (reply, response) = oneshot::channel();
        actor
            .handle_net_event(
                NetEvent::AuthorizePeer {
                    peer_id: info.peer_id,
                    pubkey: info.peer_pubkey,
                    reply,
                },
                storage.trust(),
                &net_tx,
                &event_tx,
            )
            .await
            .expect("refresh authorization");
        assert_eq!(
            response.await.expect("trusted gate reply"),
            TrustGate::TrustedMatch
        );
        shutdown(storage).await;
    }

    #[tokio::test]
    async fn refresh_trust_failure_does_not_report_pairing_completed() {
        let (_directory, storage, mut actor, net_tx, mut net_rx, event_tx, mut event_rx, info) =
            setup();
        let _ = connect_test_peer(&mut actor, &info, &storage, &net_tx, &event_tx).await;
        // 走到「本机已确认、随后收到对端接受」的配对成功收口路径。
        actor
            .handle_net_event(
                incoming_request(&info, PairMethod::Sas6),
                storage.trust(),
                &net_tx,
                &event_tx,
            )
            .await
            .expect("pair request handling");
        let _ = event_rx.recv().await; // TrustChanged Pending
        let _ = event_rx.recv().await; // PairingCode
        // 本机确认：对端尚未接受 → 返回 AwaitPeer 并发送 accepted PairRsp。
        {
            let confirm = actor.handle_command(
                CoreCommand::ConfirmPairing {
                    peer_id: info.peer_id.to_hex_string(),
                },
                storage.trust(),
                &net_tx,
                &event_tx,
                None,
            );
            tokio::pin!(confirm);
            let pair_rsp = tokio::select! {
                result = &mut confirm => panic!("local confirmation finished before pair response: {result:?}"),
                command = net_rx.recv() => command.expect("local positive confirmation response"),
            };
            let _ = take_pair_response(pair_rsp);
            confirm.await.expect("record local confirmation");
        }

        // 对端接受 → 触发 complete_pairing：先发 RefreshTrust，等回执后才算完成。
        {
            actor
                .handle_net_event(
                    NetEvent::PairFrameReceived {
                        frame: PairFrame::Response {
                            peer_id: info.peer_id,
                            response: PairRsp {
                                method: PairMethod::Sas6,
                                peer_id: info.peer_id,
                                accepted: true,
                                reason: None,
                                error_code: None,
                            },
                        },
                    },
                    storage.trust(),
                    &net_tx,
                    &event_tx,
                )
                .await
                .expect("complete_pairing enqueues non-blocking trust refresh");
            let refresh = net_rx.recv().await.expect("refresh command");
            let (refresh_peer, refresh_reply) = take_refresh_trust(refresh);
            assert_eq!(refresh_peer, info.peer_id);
            // 刷新失败（链路不存在/对端拒绝/超时）：Core 不得报告配对完成。
            refresh_reply
                .send(Err(gridyard_net::NetError::new(
                    ErrorCode::TrustRequired,
                    "Revoked",
                )))
                .expect("send refresh failure");
            let refreshed = actor.next_trust_refresh().await;
            let outcome = actor
                .finish_trust_refresh(refreshed, storage.trust(), &net_tx, &event_tx)
                .await;
            assert!(
                outcome.is_err(),
                "refresh failure must fail pairing completion"
            );
        }
        // 必须回滚为 Untrusted 并断开，绝不发 PairingCompleted。
        assert_eq!(
            take_disconnect(
                net_rx
                    .recv()
                    .await
                    .expect("disconnect after refresh failure")
            ),
            info.peer_id
        );
        assert!(matches!(
            event_rx.recv().await,
            Some(CoreEvent::PairingFailed { code, .. }) if code == "TrustRequired"
        ));
        assert_eq!(
            storage.trust().inspect().await.expect("inspect trust")[0].state,
            TrustState::Untrusted
        );
        shutdown(storage).await;
    }

    #[tokio::test]
    async fn responder_waits_for_initiator_confirmation_when_it_arrives_first() {
        let (_directory, storage, mut actor, net_tx, mut net_rx, event_tx, mut event_rx, info) =
            setup();
        let _gate = connect_test_peer(&mut actor, &info, &storage, &net_tx, &event_tx).await;
        actor
            .handle_net_event(
                incoming_request(&info, PairMethod::Sas6),
                storage.trust(),
                &net_tx,
                &event_tx,
            )
            .await
            .expect("pair request handling");
        assert!(
            matches!(event_rx.recv().await, Some(CoreEvent::TrustChanged { visual_state, .. }) if visual_state == "Pending")
        );
        assert!(
            matches!(event_rx.recv().await, Some(CoreEvent::PairingCode { code, .. }) if code.len() == 6)
        );

        actor
            .handle_net_event(
                NetEvent::PairFrameReceived {
                    frame: PairFrame::Response {
                        peer_id: info.peer_id,
                        response: PairRsp {
                            method: PairMethod::Sas6,
                            peer_id: info.peer_id,
                            accepted: true,
                            reason: None,
                            error_code: None,
                        },
                    },
                },
                storage.trust(),
                &net_tx,
                &event_tx,
            )
            .await
            .expect("record the initiator's positive confirmation");
        assert!(net_rx.try_recv().is_err());
        assert!(matches!(
            storage
                .trust()
                .authorize(
                    info.peer_id.to_hex_string(),
                    info.peer_pubkey.to_hex_string()
                )
                .await,
            Err(TrustError::Required {
                detail: TrustRequiredDetail::Pending
            })
        ));

        {
            actor
                .handle_command(
                    CoreCommand::ConfirmPairing {
                        peer_id: info.peer_id.to_hex_string(),
                    },
                    storage.trust(),
                    &net_tx,
                    &event_tx,
                    None,
                )
                .await
                .expect("local confirmation enqueues non-blocking trust refresh");
            let refresh = net_rx.recv().await.expect("trusted peer refresh command");
            let (refresh_peer, refresh_reply) = take_refresh_trust(refresh);
            assert_eq!(refresh_peer, info.peer_id);
            // 回执「刷新完成」后，配对才继续向对端发出 accepted 响应。
            refresh_reply.send(Ok(())).expect("refresh trust ack");
            let refreshed = actor.next_trust_refresh().await;
            let complete =
                actor.finish_trust_refresh(refreshed, storage.trust(), &net_tx, &event_tx);
            tokio::pin!(complete);
            let reply = tokio::select! {
                result = &mut complete => panic!("local confirmation completed before accepted response: {result:?}"),
                command = net_rx.recv() => command.expect("responder's accepted confirmation"),
            };
            let (reply_peer, response) = take_pair_response(reply);
            assert_eq!(reply_peer, info.peer_id);
            assert!(response.accepted);
            complete.await.expect("complete after both confirmations");
        }

        assert_eq!(
            storage
                .trust()
                .authorize(
                    info.peer_id.to_hex_string(),
                    info.peer_pubkey.to_hex_string()
                )
                .await,
            Ok(())
        );
        assert!(
            matches!(event_rx.recv().await, Some(CoreEvent::TrustChanged { visual_state, .. }) if visual_state == "Trusted")
        );
        assert!(matches!(
            event_rx.recv().await,
            Some(CoreEvent::PairingCompleted { .. })
        ));
        shutdown(storage).await;
    }

    #[tokio::test]
    async fn revoked_peer_requires_full_fingerprint_pairing() {
        let (_directory, storage, mut actor, net_tx, mut net_rx, event_tx, mut event_rx, info) =
            setup();
        storage
            .trust()
            .set_pin(
                info.peer_id.to_hex_string(),
                info.peer_pubkey.to_hex_string(),
                TrustState::Pending,
            )
            .await
            .expect("seed pending trust record");
        storage
            .trust()
            .revoke(info.peer_id.to_hex_string())
            .await
            .expect("revoke peer");
        let gate = connect_test_peer(&mut actor, &info, &storage, &net_tx, &event_tx).await;
        assert_eq!(
            gate,
            TrustGate::NotPaired {
                detail: NotPairedDetail::Revoked
            }
        );

        let response = {
            let reject = actor.handle_net_event(
                incoming_request(&info, PairMethod::Sas6),
                storage.trust(),
                &net_tx,
                &event_tx,
            );
            tokio::pin!(reject);
            let command = tokio::select! {
                result = &mut reject => panic!("revoked SAS request returned before rejection command: {result:?}"),
                command = net_rx.recv() => command.expect("reject revoked SAS request"),
            };
            let (_, response) = take_pair_response(command);
            reject.await.expect("reject revoked SAS request");
            response
        };
        assert!(
            matches!(event_rx.recv().await, Some(CoreEvent::PairingFailed { code, .. }) if code == "TrustRequired")
        );
        assert!(!response.accepted);
        assert_eq!(response.error_code, Some(ErrorCode::TrustRequired));
        assert_eq!(
            take_disconnect(net_rx.recv().await.expect("disconnect revoked SAS request")),
            info.peer_id
        );
        assert_eq!(
            storage.trust().inspect().await.expect("inspect trust")[0].state,
            TrustState::Revoked
        );

        actor
            .handle_net_event(
                incoming_request(&info, PairMethod::Fingerprint),
                storage.trust(),
                &net_tx,
                &event_tx,
            )
            .await
            .expect("accept required full-fingerprint method");
        assert!(matches!(
            event_rx.recv().await,
            Some(CoreEvent::TrustChanged { visual_state, .. }) if visual_state == "Pending"
        ));
        assert!(matches!(
            event_rx.recv().await,
            Some(CoreEvent::PairingCode { code, .. })
                if code == info.peer_pubkey.to_hex_string() && code.len() == 64
        ));
        shutdown(storage).await;
    }

    #[tokio::test(start_paused = true)]
    async fn silent_pairing_expires_and_disconnects_without_user_input() {
        let (_directory, storage, mut actor, net_tx, mut net_rx, event_tx, mut event_rx, info) =
            setup();
        let _ = connect_test_peer(&mut actor, &info, &storage, &net_tx, &event_tx).await;
        actor
            .handle_net_event(
                incoming_request(&info, PairMethod::Sas6),
                storage.trust(),
                &net_tx,
                &event_tx,
            )
            .await
            .expect("receive silent peer request");
        let _ = event_rx.recv().await;
        let _ = event_rx.recv().await;
        tokio::time::advance(std::time::Duration::from_millis(
            crate::pairing::PAIRING_WAIT_TIMEOUT_MS,
        ))
        .await;
        assert!(
            actor
                .expire_active_timeout(storage.trust(), &net_tx, &event_tx)
                .await
                .expect("expire silent session")
        );
        assert_eq!(
            take_disconnect(net_rx.recv().await.expect("timeout disconnect")),
            info.peer_id
        );
        assert!(matches!(
            event_rx.recv().await,
            Some(CoreEvent::TrustChanged { visual_state, .. }) if visual_state == "Untrusted"
        ));
        assert!(matches!(
            event_rx.recv().await,
            Some(CoreEvent::PairingFailed { code, .. }) if code == "SasMismatch"
        ));
        assert_eq!(
            storage.trust().inspect().await.expect("inspect trust")[0].state,
            TrustState::Untrusted
        );
        shutdown(storage).await;
    }

    #[tokio::test]
    async fn initiator_uses_exporter_and_promotes_after_peer_acceptance() {
        let (_directory, storage, mut actor, net_tx, mut net_rx, event_tx, mut event_rx, info) =
            setup();
        let gate = connect_test_peer(&mut actor, &info, &storage, &net_tx, &event_tx).await;
        assert!(!allows_business_frames(&gate));

        {
            let start = actor.handle_command(
                CoreCommand::StartPairing {
                    target: DtoTarget {
                        peer_id: info.peer_id.to_hex_string(),
                        addresses: vec!["127.0.0.1".to_owned()],
                        tcp_port: 35_001,
                    },
                },
                storage.trust(),
                &net_tx,
                &event_tx,
                None,
            );
            tokio::pin!(start);
            let pair_request = tokio::select! {
                result = &mut start => panic!("pair command finished before sending: {result:?}"),
                command = net_rx.recv() => command.expect("pair request"),
            };
            match pair_request {
                NetCommand::SendPairReq {
                    target,
                    request,
                    reply,
                } => {
                    assert_eq!(target.peer_id, info.peer_id);
                    assert_eq!(request.method, PairMethod::Sas6);
                    assert_eq!(
                        request.peer_id,
                        peer_id_from_pubkey(&Hex64::from_bytes([0x11; 32]).to_bytes())
                    );
                    let _ = reply.send(Ok(()));
                }
                other => panic!("expected pair request, got {other:?}"),
            }
            start.await.expect("start pairing");
        }
        assert!(matches!(
            event_rx.recv().await,
            Some(CoreEvent::TrustChanged { visual_state, .. }) if visual_state == "Pending"
        ));
        assert!(matches!(
            event_rx.recv().await,
            Some(CoreEvent::PairingCode { code, .. }) if code.len() == 6
        ));

        {
            let confirm = actor.handle_command(
                CoreCommand::ConfirmPairing {
                    peer_id: info.peer_id.to_hex_string(),
                },
                storage.trust(),
                &net_tx,
                &event_tx,
                None,
            );
            tokio::pin!(confirm);
            let command = tokio::select! {
                result = &mut confirm => panic!("local confirmation returned before sending its response: {result:?}"),
                command = net_rx.recv() => command.expect("local positive confirmation"),
            };
            assert!(take_pair_response(command).1.accepted);
            confirm.await.expect("local confirmation waits for peer");
        }
        assert!(net_rx.try_recv().is_err());
        assert!(matches!(
            storage
                .trust()
                .authorize(
                    info.peer_id.to_hex_string(),
                    info.peer_pubkey.to_hex_string()
                )
                .await,
            Err(TrustError::Required {
                detail: TrustRequiredDetail::Pending
            })
        ));
        {
            actor
                .handle_net_event(
                    NetEvent::PairFrameReceived {
                        frame: PairFrame::Response {
                            peer_id: info.peer_id,
                            response: PairRsp {
                                method: PairMethod::Sas6,
                                peer_id: info.peer_id,
                                accepted: true,
                                reason: None,
                                error_code: None,
                            },
                        },
                    },
                    storage.trust(),
                    &net_tx,
                    &event_tx,
                )
                .await
                .expect("accepted peer response enqueues non-blocking trust refresh");
            let refresh = net_rx.recv().await.expect("trusted peer refresh command");
            let (refresh_peer, refresh_reply) = take_refresh_trust(refresh);
            assert_eq!(refresh_peer, info.peer_id);
            refresh_reply.send(Ok(())).expect("refresh trust ack");
            let refreshed = actor.next_trust_refresh().await;
            actor
                .finish_trust_refresh(refreshed, storage.trust(), &net_tx, &event_tx)
                .await
                .expect("accepted peer response");
        }
        assert_eq!(
            storage
                .trust()
                .authorize(
                    info.peer_id.to_hex_string(),
                    info.peer_pubkey.to_hex_string()
                )
                .await,
            Ok(())
        );
        assert!(matches!(
            event_rx.recv().await,
            Some(CoreEvent::TrustChanged { visual_state, .. }) if visual_state == "Trusted"
        ));
        assert!(matches!(
            event_rx.recv().await,
            Some(CoreEvent::PairingCompleted { .. })
        ));
        shutdown(storage).await;
    }

    #[tokio::test]
    async fn one_mismatch_rejects_and_disconnects_immediately() {
        let (_directory, storage, mut actor, net_tx, mut net_rx, event_tx, mut event_rx, info) =
            setup();
        let _ = connect_test_peer(&mut actor, &info, &storage, &net_tx, &event_tx).await;
        actor
            .handle_net_event(
                incoming_request(&info, PairMethod::Sas6),
                storage.trust(),
                &net_tx,
                &event_tx,
            )
            .await
            .expect("pair request handling");
        let _ = event_rx.recv().await;
        let _ = event_rx.recv().await;

        let (peer_id, response) = {
            let mismatch = actor.handle_command(
                CoreCommand::ReportPairingMismatch {
                    peer_id: info.peer_id.to_hex_string(),
                },
                storage.trust(),
                &net_tx,
                &event_tx,
                None,
            );
            tokio::pin!(mismatch);
            let response_command = tokio::select! {
                result = &mut mismatch => panic!("mismatch handling finished before network acknowledgement: {result:?}"),
                command = net_rx.recv() => command.expect("negative response"),
            };
            let response = take_pair_response(response_command);
            mismatch.await.expect("report mismatch");
            response
        };
        assert_eq!(peer_id, info.peer_id);
        assert!(!response.accepted);
        assert_eq!(response.error_code, Some(ErrorCode::SasMismatch));
        assert_eq!(
            take_disconnect(net_rx.recv().await.expect("disconnect")),
            info.peer_id
        );
        assert!(
            matches!(event_rx.recv().await, Some(CoreEvent::TrustChanged { visual_state, .. }) if visual_state == "Untrusted")
        );
        assert!(
            matches!(event_rx.recv().await, Some(CoreEvent::PairingFailed { code, .. }) if code == "SasMismatch")
        );
        let entry = storage.trust().inspect().await.expect("trust snapshot");
        assert_eq!(entry[0].state, TrustState::Untrusted);
        shutdown(storage).await;
    }

    /// 回归（SAS 拒绝帧可见性根因）：Core 必须以「Net 回执拒绝帧整帧写出」为前置条件，之后才下断连。
    /// 若回退为「发完即断连」，本测试在写回执未发送时会立刻观察到 `DisconnectPeer`，从而确定性失败。
    #[tokio::test]
    async fn sas_reject_write_ack_precedes_disconnect() {
        let (_directory, storage, mut actor, net_tx, mut net_rx, event_tx, mut event_rx, info) =
            setup();
        let _ = connect_test_peer(&mut actor, &info, &storage, &net_tx, &event_tx).await;
        actor
            .handle_net_event(
                incoming_request(&info, PairMethod::Sas6),
                storage.trust(),
                &net_tx,
                &event_tx,
            )
            .await
            .expect("pair request handling");
        let _ = event_rx.recv().await;
        let _ = event_rx.recv().await;

        let (reply_peer, response) = {
            let mismatch = actor.handle_command(
                CoreCommand::ReportPairingMismatch {
                    peer_id: info.peer_id.to_hex_string(),
                },
                storage.trust(),
                &net_tx,
                &event_tx,
                None,
            );
            tokio::pin!(mismatch);
            let reject_cmd = tokio::select! {
                result = &mut mismatch => panic!("mismatch finished before emitting the reject PairRsp: {result:?}"),
                command = net_rx.recv() => command.expect("reject PairRsp command"),
            };
            let (reply_peer, response, write_ack) = match reject_cmd {
                NetCommand::SendPairRsp {
                    peer_id,
                    response,
                    reply,
                } => (peer_id, response, reply),
                other => panic!("expected SendPairRsp, got {other:?}"),
            };

            // 关键不变量：拒绝帧写回执尚未到达时，Core 绝不允许下发 DisconnectPeer。
            assert!(
                net_rx.try_recv().is_err(),
                "DisconnectPeer must not be issued before the reject-frame write is acknowledged"
            );

            // 回执整帧写出后，Core 才继续，随后必须发出 DisconnectPeer。
            write_ack
                .send(Ok(()))
                .expect("acknowledge reject-frame write");
            mismatch.await.expect("mismatch completes after write ack");
            (reply_peer, response)
        };
        assert_eq!(reply_peer, info.peer_id);
        assert!(!response.accepted);
        assert_eq!(response.error_code, Some(ErrorCode::SasMismatch));
        assert_eq!(
            take_disconnect(net_rx.recv().await.expect("disconnect after write ack")),
            info.peer_id
        );
        assert!(
            matches!(event_rx.recv().await, Some(CoreEvent::TrustChanged { visual_state, .. }) if visual_state == "Untrusted")
        );
        assert!(
            matches!(event_rx.recv().await, Some(CoreEvent::PairingFailed { code, .. }) if code == "SasMismatch")
        );
        shutdown(storage).await;
    }

    #[tokio::test]
    async fn third_consecutive_mismatch_locks_for_sixty_seconds() {
        let (_directory, storage, mut actor, net_tx, mut net_rx, event_tx, mut event_rx, info) =
            setup();
        let _ = connect_test_peer(&mut actor, &info, &storage, &net_tx, &event_tx).await;
        for attempt in 0..3 {
            actor
                .handle_net_event(
                    incoming_request(&info, PairMethod::Sas6),
                    storage.trust(),
                    &net_tx,
                    &event_tx,
                )
                .await
                .expect("pair request handling");
            let _ = event_rx.recv().await;
            let _ = event_rx.recv().await;
            let mismatch = actor.handle_command(
                CoreCommand::ReportPairingMismatch {
                    peer_id: info.peer_id.to_hex_string(),
                },
                storage.trust(),
                &net_tx,
                &event_tx,
                None,
            );
            tokio::pin!(mismatch);
            let response_command = tokio::select! {
                result = &mut mismatch => panic!("mismatch handling finished before network acknowledgement: {result:?}"),
                command = net_rx.recv() => command.expect("negative response"),
            };
            let (_, response) = take_pair_response(response_command);
            mismatch.await.expect("report mismatch");
            assert!(!response.accepted);
            let expected = if attempt == 2 {
                ErrorCode::PairingCooldownLocked
            } else {
                ErrorCode::SasMismatch
            };
            assert_eq!(response.error_code, Some(expected));
            let _ = take_disconnect(net_rx.recv().await.expect("disconnect"));
            let _ = event_rx.recv().await;
            let _ = event_rx.recv().await;
        }
        assert!(
            actor
                .gate
                .cooldown_remaining_ms(actor.now_ms())
                .is_some_and(|ms| ms > 0)
        );

        let response = {
            let cooldown = actor.handle_net_event(
                incoming_request(&info, PairMethod::Sas6),
                storage.trust(),
                &net_tx,
                &event_tx,
            );
            tokio::pin!(cooldown);
            let response_command = tokio::select! {
                result = &mut cooldown => panic!("cooldown handling finished before network acknowledgement: {result:?}"),
                command = net_rx.recv() => command.expect("cooldown response"),
            };
            let (_, response) = take_pair_response(response_command);
            cooldown.await.expect("cooldown request handling");
            response
        };
        assert!(!response.accepted);
        assert_eq!(response.error_code, Some(ErrorCode::PairingCooldownLocked));
        let _ = take_disconnect(net_rx.recv().await.expect("cooldown disconnect"));
        assert!(
            matches!(event_rx.recv().await, Some(CoreEvent::PairingFailed { retry_in_ms: Some(ms), .. }) if ms > 0)
        );
        shutdown(storage).await;
    }
}
