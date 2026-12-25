// SPDX-License-Identifier: MIT OR Apache-2.0
//! Wave 2 命令处理器（`DEC-024` B14 / `DEC-025` B4, B11, B18 / `DEC-026` B7, B9）。

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gridyard_net::api::NetCommand;
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::Hex64;
use gridyard_storage::{
    ItemState, PeerTimelineEntry, PeerTimelineQuery, PreferenceKey, PreferenceValue,
    ReceivedFileCategory, ReceivedFileSort, ReceivedFileSource, ReceivedFilesQuery,
    SessionDirection, StorageError, TimelineKind, TrustState,
};
use serde_json::Value as JsonValue;
use tokio::sync::oneshot;

use super::dispatch::{channel_closed, parse_peer, validate_receive_dir};
use super::*;
use crate::dto::{DtoReceivedFile, DtoRecentConversation, DtoTimelineFileItem, DtoTimelineItem};
use crate::wave2::{DiskPresence, check_item_disk_presence};

const PRESENCE_WINDOW_MS: u64 = 2_592_000_000;
const MAX_PRESENCE_TARGETS: usize = 20;
const PORTAL_STOP_BUDGET: Duration = Duration::from_millis(500);

impl CoreRuntime {
    pub(super) async fn handle_refresh_presence(&mut self) -> Result<(), CoreError> {
        let Some(storage) = self.storage.as_ref() else {
            return Ok(());
        };
        let Ok(pins) = storage.trust().inspect().await else {
            // Trust store corrupt: fail-closed, silently skip automatic presence round.
            return Ok(());
        };
        let now = now_ms();
        let trusted_ids: std::collections::HashSet<String> = pins
            .into_iter()
            .filter(|entry| entry.state == TrustState::Trusted && !entry.mismatch_locked)
            .filter(|entry| {
                Hex64::from_hex(&entry.peer_id)
                    .is_some_and(|pid| self.pairing.connection(&pid).is_none())
            })
            .map(|entry| entry.peer_id)
            .collect();

        let targets: Vec<SocketAddr> = if storage.history().is_available() {
            match storage
                .history()
                .list_known_peer_cache(crate::MAX_KNOWN_PEERS as u32)
                .await
            {
                Ok(records) => {
                    let mut eligible: Vec<_> = records
                        .into_iter()
                        .filter(|row| trusted_ids.contains(&row.peer_id))
                        .filter(|row| {
                            row.last_seen_ms > 0
                                && now.saturating_sub(row.last_seen_ms) <= PRESENCE_WINDOW_MS
                        })
                        .filter(|row| !row.last_addrs.is_empty())
                        .collect();
                    eligible.sort_by(|a, b| {
                        b.last_seen_ms
                            .cmp(&a.last_seen_ms)
                            .then_with(|| a.peer_id.cmp(&b.peer_id))
                    });
                    eligible
                        .into_iter()
                        .filter_map(|row| {
                            row.last_addrs
                                .first()
                                .and_then(|s| s.parse::<IpAddr>().ok())
                                .map(|ip| SocketAddr::new(ip, self.disco_inquiry_port))
                        })
                        .take(MAX_PRESENCE_TARGETS)
                        .collect()
                }
                Err(_) => Vec::new(),
            }
        } else {
            Vec::new()
        };

        if !targets.is_empty() {
            let (reply, rx) = oneshot::channel();
            if self
                .net_handle
                .command_tx()
                .send(NetCommand::ProbePresence { targets, reply })
                .await
                .is_ok()
            {
                // Drain net events while waiting so PeerDiscovered(source="presence") flows promptly.
                let mut rx = rx;
                loop {
                    tokio::select! {
                        biased;
                        res = &mut rx => {
                            let _ = res;
                            break;
                        }
                        event = self.net_events.recv() => {
                            match event {
                                Some(ev) => { let _ = self.handle_net_event(ev).await; }
                                None => break,
                            }
                        }
                    }
                }
            }
        }
        // Re-emit known peers snapshot at end of round (best effort, silent on store issues).
        let _ = self.list_known_peers().await;
        Ok(())
    }

    pub(super) async fn handle_load_peer_timeline(
        &self,
        peer_id: String,
        before_ms: Option<u64>,
        before_kind: Option<String>,
        before_id: Option<String>,
        limit: u32,
    ) -> Result<(), CoreError> {
        let storage = self.storage_ref()?;
        if !storage.history().is_available() {
            let _ = self
                .publish_event(CoreEvent::PeerTimelinePage {
                    peer_id,
                    items: Vec::new(),
                    has_more: false,
                    next_before_ms: None,
                    next_before_kind: None,
                    next_before_id: None,
                })
                .await;
            return self
                .publish_event(CoreEvent::Error {
                    code: ErrorCode::HistoryStoreCorrupt.code().to_owned(),
                    detail: "history unavailable".to_owned(),
                    session_id: None,
                })
                .await;
        }
        let parsed_kind = match before_kind.as_deref() {
            Some(raw) => Some(
                TimelineKind::parse(raw)
                    .ok_or_else(|| CoreError::new(ErrorCode::ProtocolViolation, "before_kind"))?,
            ),
            None => None,
        };
        let query = PeerTimelineQuery {
            peer_id: peer_id.clone(),
            before_ms,
            before_kind: parsed_kind,
            before_id,
            limit,
        };
        let page = match storage.history().list_peer_timeline(query).await {
            Ok(page) => page,
            Err(_) => {
                let _ = self
                    .publish_event(CoreEvent::PeerTimelinePage {
                        peer_id,
                        items: Vec::new(),
                        has_more: false,
                        next_before_ms: None,
                        next_before_kind: None,
                        next_before_id: None,
                    })
                    .await;
                return self
                    .publish_event(CoreEvent::Error {
                        code: ErrorCode::HistoryStoreCorrupt.code().to_owned(),
                        detail: "history unavailable".to_owned(),
                        session_id: None,
                    })
                    .await;
            }
        };
        let (next_before_ms, next_before_kind, next_before_id) = if page.has_more {
            match page.items.last() {
                Some(last) => (
                    Some(last.timestamp_ms().to_string()),
                    Some(last.kind().as_str().to_owned()),
                    Some(last.stable_id().to_owned()),
                ),
                None => (None, None, None),
            }
        } else {
            (None, None, None)
        };
        let items: Vec<DtoTimelineItem> = page
            .items
            .into_iter()
            .map(|entry| match entry {
                PeerTimelineEntry::Chat(chat) => DtoTimelineItem::Chat {
                    msg_id: chat.msg_id,
                    direction: chat.direction.as_str().to_owned(),
                    body: chat.body,
                    delivery_state: chat.delivery_state.as_str().to_owned(),
                    path_tier: chat.path_tier.as_str().to_owned(),
                    timestamp_ms: chat.utc_ms,
                },
                PeerTimelineEntry::Transfer { session, items } => DtoTimelineItem::Transfer {
                    session_id: session.session_id,
                    direction: session.direction.as_str().to_owned(),
                    terminal_state: session.terminal_state.as_str().to_owned(),
                    transport_tier: session.transport_tier.as_str().to_owned(),
                    total_files: session.total_files,
                    saved_files: session.saved_files,
                    failed_files: session.failed_files,
                    created_at_ms: session.created_at_ms,
                    finished_at_ms: session.finished_at_ms,
                    items: items
                        .into_iter()
                        .map(|item| DtoTimelineFileItem {
                            file_index: item.file_index,
                            rel_path: item.rel_path,
                            final_name: item.final_name,
                            size_bytes: item.size_bytes,
                            item_state: item.item_state.as_str().to_owned(),
                        })
                        .collect(),
                },
            })
            .collect();
        self.publish_event(CoreEvent::PeerTimelinePage {
            peer_id,
            items,
            has_more: page.has_more,
            next_before_ms,
            next_before_kind,
            next_before_id,
        })
        .await
    }

    pub(super) async fn handle_list_recent_conversations(
        &self,
        limit: u32,
    ) -> Result<(), CoreError> {
        let storage = self.storage_ref()?;
        if !storage.history().is_available() {
            let _ = self
                .publish_event(CoreEvent::RecentConversationsSnapshot {
                    conversations: Vec::new(),
                    truncated: false,
                })
                .await;
            return self
                .publish_event(CoreEvent::Error {
                    code: ErrorCode::HistoryStoreCorrupt.code().to_owned(),
                    detail: "history unavailable".to_owned(),
                    session_id: None,
                })
                .await;
        }
        let viewed: HashMap<String, u64> = self
            .last_viewed_ms
            .iter()
            .map(|(k, v)| (k.to_hex_string(), *v))
            .collect();
        let page = match storage
            .history()
            .list_recent_conversations(limit, viewed)
            .await
        {
            Ok(page) => page,
            Err(_) => {
                let _ = self
                    .publish_event(CoreEvent::RecentConversationsSnapshot {
                        conversations: Vec::new(),
                        truncated: false,
                    })
                    .await;
                return self
                    .publish_event(CoreEvent::Error {
                        code: ErrorCode::HistoryStoreCorrupt.code().to_owned(),
                        detail: "history unavailable".to_owned(),
                        session_id: None,
                    })
                    .await;
            }
        };
        let conversations = page
            .conversations
            .into_iter()
            .map(|row| DtoRecentConversation {
                peer_id: row.peer_id,
                last_activity_ms: row.last_activity_ms,
                last_kind: row.last_kind.as_str().to_owned(),
                last_preview: row.last_preview,
                unread_count: row.unread_count,
            })
            .collect();
        self.publish_event(CoreEvent::RecentConversationsSnapshot {
            conversations,
            truncated: page.truncated,
        })
        .await
    }

    pub(super) fn handle_mark_conversation_read(
        &mut self,
        peer_id: String,
    ) -> Result<(), CoreError> {
        let parsed = parse_peer(&peer_id)?;
        let now = now_ms();
        let entry = self.last_viewed_ms.entry(parsed).or_insert(0);
        *entry = (*entry).max(now);
        Ok(())
    }

    pub(super) async fn handle_get_preferences(&self) -> Result<(), CoreError> {
        let storage = self.storage_ref()?;
        let mut values = BTreeMap::new();
        for key in PreferenceKey::ALL {
            let stored = if storage.history().is_available() {
                match storage.history().get_preference(key).await {
                    Ok(v) => v,
                    Err(StorageError::Json(_)) => {
                        return Err(CoreError::new(ErrorCode::CodecError, key.as_str()));
                    }
                    Err(_) => None,
                }
            } else {
                None
            };
            let json_val = match stored.or_else(|| key.default_value()) {
                Some(v) => v.to_json(),
                None => match key {
                    PreferenceKey::DeviceName if !self.device_name.is_empty() => {
                        JsonValue::String(self.device_name.clone())
                    }
                    PreferenceKey::ReceiveDir => match &self.receive_dir {
                        Some(p) => JsonValue::String(p.to_string_lossy().into_owned()),
                        None => JsonValue::Null,
                    },
                    _ => JsonValue::Null,
                },
            };
            values.insert(key.as_str().to_owned(), json_val);
        }
        self.publish_event(CoreEvent::PreferencesSnapshot { values })
            .await
    }

    pub(super) async fn handle_set_preference(
        &mut self,
        key: String,
        value: JsonValue,
    ) -> Result<(), CoreError> {
        let parsed_key = PreferenceKey::parse(&key)
            .ok_or_else(|| CoreError::new(ErrorCode::ProtocolViolation, "preference key"))?;
        let parsed_val = PreferenceValue::parse(parsed_key, &value)
            .map_err(|_| CoreError::new(ErrorCode::ProtocolViolation, parsed_key.as_str()))?;

        match parsed_val.clone() {
            PreferenceValue::ReceiveDir(path) => {
                self.set_receive_dir_inner(path).await?;
                return self
                    .publish_event(CoreEvent::PreferenceUpdated {
                        key: parsed_key.as_str().to_owned(),
                        value: parsed_val.to_json(),
                    })
                    .await;
            }
            PreferenceValue::CompatPublishMode(enabled) => {
                let prev = self.compat_publish_mode.load(Ordering::SeqCst);
                self.apply_compat_publish_mode(enabled).await?;
                if let Err(err) = self.persist_preference(parsed_val.clone()).await {
                    let _ = self.apply_compat_publish_mode(prev).await;
                    return Err(err);
                }
                return self
                    .publish_event(CoreEvent::PreferenceUpdated {
                        key: parsed_key.as_str().to_owned(),
                        value: parsed_val.to_json(),
                    })
                    .await;
            }
            PreferenceValue::WebPortalEnabled(enabled) => {
                if enabled {
                    self.start_portal_inner(None).await?;
                } else {
                    self.stop_portal_inner().await?;
                }
                return self
                    .publish_event(CoreEvent::PreferenceUpdated {
                        key: parsed_key.as_str().to_owned(),
                        value: parsed_val.to_json(),
                    })
                    .await;
            }
            PreferenceValue::WebPortalPort(port) => {
                if let Some(portal) = self.portal_handle() {
                    let _ = portal.change_port(port).await.map_err(portal_error)?;
                }
                self.persist_preference(parsed_val.clone()).await?;
                return self
                    .publish_event(CoreEvent::PreferenceUpdated {
                        key: parsed_key.as_str().to_owned(),
                        value: parsed_val.to_json(),
                    })
                    .await;
            }
            other => {
                self.persist_preference(other.clone()).await?;
                if let PreferenceValue::DeviceName(name) = &other {
                    self.device_name = name.clone();
                }
                return self
                    .publish_event(CoreEvent::PreferenceUpdated {
                        key: parsed_key.as_str().to_owned(),
                        value: other.to_json(),
                    })
                    .await;
            }
        }
    }

    pub(super) async fn persist_preference(&self, value: PreferenceValue) -> Result<(), CoreError> {
        let storage = self.storage_ref()?;
        if !storage.history().is_available() || storage.history().is_read_only() {
            return Err(CoreError::new(
                ErrorCode::HistoryStoreCorrupt,
                "history store is unavailable",
            ));
        }
        storage
            .history()
            .set_preference(value)
            .await
            .map_err(|err| match err {
                StorageError::InvalidArgument { field } => {
                    CoreError::new(ErrorCode::ProtocolViolation, field)
                }
                _ => CoreError::new(ErrorCode::HistoryStoreCorrupt, "history store unavailable"),
            })
    }

    pub(super) async fn set_receive_dir_inner(&mut self, path: String) -> Result<(), CoreError> {
        let destination = PathBuf::from(&path);
        validate_receive_dir(&destination).await?;
        if self.portal.is_some() {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "stop the web portal before changing its receive directory",
            ));
        }
        self.persist_preference(PreferenceValue::ReceiveDir(path))
            .await?;
        self.receive_dir = Some(destination.clone());
        *self.live_receive_dir.write().await = Some(destination);
        Ok(())
    }

    pub(super) async fn apply_compat_publish_mode(&self, enabled: bool) -> Result<(), CoreError> {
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

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn handle_list_received_files(
        &self,
        query: Option<String>,
        category: String,
        source: String,
        peer_id: Option<String>,
        sort: String,
        before_sort_key: Option<String>,
        before_item_id: Option<String>,
        limit: u32,
    ) -> Result<(), CoreError> {
        let storage = self.storage_ref()?;
        if !storage.history().is_available() {
            let _ = self
                .publish_event(CoreEvent::ReceivedFilesPage {
                    items: Vec::new(),
                    has_more: false,
                    next_before_sort_key: None,
                    next_before_item_id: None,
                    total_matched: "0".to_owned(),
                })
                .await;
            return self
                .publish_event(CoreEvent::Error {
                    code: ErrorCode::HistoryStoreCorrupt.code().to_owned(),
                    detail: "history unavailable".to_owned(),
                    session_id: None,
                })
                .await;
        }
        let parsed_cat = ReceivedFileCategory::parse(&category)
            .ok_or_else(|| CoreError::new(ErrorCode::ProtocolViolation, "category"))?;
        let parsed_src = ReceivedFileSource::parse(&source)
            .ok_or_else(|| CoreError::new(ErrorCode::ProtocolViolation, "source"))?;
        let parsed_sort = ReceivedFileSort::parse(&sort)
            .ok_or_else(|| CoreError::new(ErrorCode::ProtocolViolation, "sort"))?;
        let req = ReceivedFilesQuery {
            query,
            category: parsed_cat,
            source: parsed_src,
            peer_id,
            sort: parsed_sort,
            before_sort_key,
            before_item_id,
            limit,
        };
        let page = match storage.history().list_received_files(req).await {
            Ok(p) => p,
            Err(_) => {
                let _ = self
                    .publish_event(CoreEvent::ReceivedFilesPage {
                        items: Vec::new(),
                        has_more: false,
                        next_before_sort_key: None,
                        next_before_item_id: None,
                        total_matched: "0".to_owned(),
                    })
                    .await;
                return self
                    .publish_event(CoreEvent::Error {
                        code: ErrorCode::HistoryStoreCorrupt.code().to_owned(),
                        detail: "history unavailable".to_owned(),
                        session_id: None,
                    })
                    .await;
            }
        };
        let canonical_root = self
            .receive_dir
            .as_deref()
            .and_then(|dir| std::fs::canonicalize(dir).ok());
        let items: Vec<DtoReceivedFile> = page
            .items
            .into_iter()
            .map(|row| {
                let presence = check_item_disk_presence(
                    canonical_root.as_deref(),
                    row.direction,
                    ItemState::Saved,
                    &row.rel_path,
                    row.final_name.as_deref(),
                );
                DtoReceivedFile {
                    item_id: row.item_id,
                    session_id: row.session_id,
                    file_index: row.file_index,
                    file_name: row.file_name,
                    rel_path: row.rel_path,
                    source_kind: if row.direction == SessionDirection::WebRecv {
                        "web_portal".to_owned()
                    } else {
                        "p2p".to_owned()
                    },
                    peer_id: row.peer_id,
                    source_label: row.source_label,
                    category: row.category.as_str().to_owned(),
                    size_bytes: row.size_bytes,
                    saved_at_ms: row.saved_at_ms,
                    exists_on_disk: presence == DiskPresence::Present,
                }
            })
            .collect();
        self.publish_event(CoreEvent::ReceivedFilesPage {
            items,
            has_more: page.has_more,
            next_before_sort_key: page.next_before_sort_key,
            next_before_item_id: page.next_before_item_id,
            total_matched: page.total_matched.to_string(),
        })
        .await
    }

    pub(super) async fn handle_remove_received_records(
        &self,
        item_ids: Vec<String>,
    ) -> Result<(), CoreError> {
        let storage = self.storage_ref()?;
        if !storage.history().is_available() || storage.history().is_read_only() {
            return Err(CoreError::new(
                ErrorCode::HistoryStoreCorrupt,
                "history store unavailable",
            ));
        }
        let result = storage
            .history()
            .remove_received_records(item_ids)
            .await
            .map_err(|err| match err {
                StorageError::InvalidArgument { field } => {
                    CoreError::new(ErrorCode::ProtocolViolation, field)
                }
                _ => CoreError::new(ErrorCode::HistoryStoreCorrupt, "history store unavailable"),
            })?;
        self.publish_event(CoreEvent::ReceivedRecordsRemoved {
            removed_item_ids: result.removed_item_ids,
            skipped_item_ids: result.skipped_item_ids,
        })
        .await
    }

    pub(super) async fn handle_clear_missing_received_records(&self) -> Result<(), CoreError> {
        let storage = self.storage_ref()?;
        if !storage.history().is_available() || storage.history().is_read_only() {
            return Err(CoreError::new(
                ErrorCode::HistoryStoreCorrupt,
                "history store unavailable",
            ));
        }
        let all_rows = storage
            .history()
            .list_all_received_file_rows()
            .await
            .map_err(|_| {
                CoreError::new(ErrorCode::HistoryStoreCorrupt, "history store unavailable")
            })?;
        let canonical_root = self
            .receive_dir
            .as_deref()
            .and_then(|dir| std::fs::canonicalize(dir).ok());
        let mut to_remove = Vec::new();
        let mut skipped = Vec::new();
        for row in all_rows {
            match check_item_disk_presence(
                canonical_root.as_deref(),
                row.direction,
                ItemState::Saved,
                &row.rel_path,
                row.final_name.as_deref(),
            ) {
                DiskPresence::Missing => to_remove.push(row.item_id),
                DiskPresence::Unreadable | DiskPresence::UnsafeOrInvalid => {
                    skipped.push(row.item_id);
                }
                DiskPresence::Present => {}
            }
        }
        let mut removed = Vec::new();
        for chunk in to_remove.chunks(gridyard_storage::MAX_REMOVE_RECEIVED_RECORDS) {
            let res = storage
                .history()
                .remove_received_records(chunk.to_vec())
                .await
                .map_err(|_| {
                    CoreError::new(ErrorCode::HistoryStoreCorrupt, "history store unavailable")
                })?;
            removed.extend(res.removed_item_ids);
            skipped.extend(res.skipped_item_ids);
        }
        self.publish_event(CoreEvent::ReceivedRecordsRemoved {
            removed_item_ids: removed,
            skipped_item_ids: skipped,
        })
        .await
    }

    pub(super) async fn start_portal_inner(
        &mut self,
        explicit_port: Option<u16>,
    ) -> Result<(), CoreError> {
        if self.portal_disabled_by_env {
            return Err(CoreError::new(
                ErrorCode::PermissionDenied,
                "web_portal_disabled_by_env",
            ));
        }
        let Some(receive_dir) = self.receive_dir.clone() else {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "web portal requires a configured receive directory",
            ));
        };
        if let Some(port) = explicit_port
            && !(1024..=u16::MAX).contains(&port)
        {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "web portal port",
            ));
        }
        if let Some(existing) = self.portal_handle() {
            let info = existing.info().await.map_err(portal_error)?;
            let target_port = explicit_port.unwrap_or(info.port);
            if target_port != info.port {
                let updated = existing
                    .change_port(target_port)
                    .await
                    .map_err(portal_error)?;
                if explicit_port.is_some() {
                    let _ = self
                        .persist_preference(PreferenceValue::WebPortalPort(target_port))
                        .await;
                }
                return self
                    .publish_event(CoreEvent::WebPortalStarted {
                        urls: updated.urls,
                        fingerprint_hex: updated.fingerprint_hex,
                        port: updated.port,
                    })
                    .await;
            }
            return self
                .publish_event(CoreEvent::WebPortalStarted {
                    urls: info.urls,
                    fingerprint_hex: info.fingerprint_hex,
                    port: info.port,
                })
                .await;
        }

        let persisted_port = match self.storage.as_ref() {
            Some(storage) if storage.history().is_available() => storage
                .history()
                .get_preference(PreferenceKey::WebPortalPort)
                .await
                .ok()
                .flatten()
                .and_then(|v| match v {
                    PreferenceValue::WebPortalPort(p) => Some(p),
                    _ => None,
                }),
            _ => None,
        }
        .unwrap_or(gridyard_storage::DEFAULT_WEB_PORTAL_PORT);
        let port = explicit_port
            .or(self.portal_port_override)
            .unwrap_or(persisted_port);
        let compat_listen_port = if port == 8080 { 0 } else { 8080 };
        let app_data_dir = self.storage_ref()?.app_data_dir().to_path_buf();
        let portal_config = PortalConfig {
            app_data_dir,
            listen_port: port,
            bind_ip: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            receive_dir,
            allowed_hosts: Vec::new(),
            lan_addrs: self.announced_addrs.clone(),
            host_local_name: self.portal_host_local_name.clone(),
            compat_listen_port,
        };
        let portal = start_portal(portal_config).await.map_err(portal_error)?;
        let handle = portal.handle();
        let info = handle.info().await.map_err(portal_error)?;
        self.portal = Some(portal);
        *self.portal_handle_slot.write().await = Some(handle);
        if self.compat_publish_mode.load(Ordering::SeqCst)
            && let Some(h) = self.portal_handle()
        {
            let _ = h.set_compat_publish_mode(true).await;
        }
        if let Err(err) = self
            .persist_preference(PreferenceValue::WebPortalEnabled(true))
            .await
        {
            if let Some(p) = self.portal.take() {
                *self.portal_handle_slot.write().await = None;
                let _ = tokio::time::timeout(PORTAL_STOP_BUDGET, p.shutdown()).await;
            }
            return Err(err);
        }
        if let Some(user_port) = explicit_port {
            let _ = self
                .persist_preference(PreferenceValue::WebPortalPort(user_port))
                .await;
        }
        self.publish_event(CoreEvent::WebPortalStarted {
            urls: info.urls,
            fingerprint_hex: info.fingerprint_hex,
            port: info.port,
        })
        .await
    }

    pub(super) async fn stop_portal_inner(&mut self) -> Result<(), CoreError> {
        if let Some(portal) = self.portal.take() {
            *self.portal_handle_slot.write().await = None;
            match tokio::time::timeout(PORTAL_STOP_BUDGET, portal.shutdown()).await {
                Ok(Ok(())) => {}
                Ok(Err(err)) => return Err(portal_error(err)),
                Err(_) => {
                    return Err(CoreError::new(
                        ErrorCode::IoError,
                        "web portal operation failed",
                    ));
                }
            }
        } else {
            *self.portal_handle_slot.write().await = None;
        }
        let _ = self
            .persist_preference(PreferenceValue::WebPortalEnabled(false))
            .await;
        self.publish_event(CoreEvent::WebPortalStopped).await
    }
}

/// B16 宿主纯只读解析辅助（严格位于当前生效 `receive_dir` 内）。
pub(super) async fn resolve_saved_item_for_host(
    storage_history: &gridyard_storage::HistoryHandle,
    live_receive_dir: &Arc<tokio::sync::RwLock<Option<PathBuf>>>,
    session_id: &str,
    item_index: u32,
) -> Result<PathBuf, CoreError> {
    if gridyard_proto::json_scalar::SessionId::from_hex(session_id).is_none() {
        return Err(CoreError::new(ErrorCode::ProtocolViolation, "session_id"));
    }
    if !storage_history.is_available() {
        return Err(CoreError::new(
            ErrorCode::HistoryStoreCorrupt,
            "history unavailable",
        ));
    }
    let record = storage_history
        .get_received_item_for_reveal(session_id.to_owned(), item_index)
        .await
        .map_err(|_| CoreError::new(ErrorCode::HistoryStoreCorrupt, "history unavailable"))?;
    let Some((direction, item)) = record else {
        return Err(CoreError::new(ErrorCode::ProtocolViolation, "item_index"));
    };
    if item.item_state != ItemState::Saved {
        return Err(CoreError::new(ErrorCode::ProtocolViolation, "item_state"));
    }
    if !matches!(
        direction,
        SessionDirection::Recv | SessionDirection::WebRecv
    ) {
        return Err(CoreError::new(ErrorCode::UnsafePath, "direction"));
    }
    let root = live_receive_dir
        .read()
        .await
        .clone()
        .ok_or_else(|| CoreError::new(ErrorCode::PermissionDenied, "receive_dir unset"))?;
    let canonical_root = std::fs::canonicalize(&root)
        .map_err(|_| CoreError::new(ErrorCode::PermissionDenied, "receive_dir unavailable"))?;
    if !canonical_root.is_dir() {
        return Err(CoreError::new(
            ErrorCode::PermissionDenied,
            "receive_dir unavailable",
        ));
    }
    crate::wave2::resolve_item_inside_receive_dir(
        &canonical_root,
        direction,
        item.item_state,
        &item.rel_path,
        item.final_name.as_deref(),
    )
    .map_err(|_| CoreError::new(ErrorCode::UnsafePath, "saved item path unavailable"))
}
