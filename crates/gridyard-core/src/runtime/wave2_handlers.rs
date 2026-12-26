// SPDX-License-Identifier: MIT OR Apache-2.0
//! Wave 2 命令处理器（`DEC-024` B14 / `DEC-025` B4, B11, B18 / `DEC-026` B7, B9）。

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gridyard_net::api::NetCommand;
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::Hex64;
use gridyard_storage::{
    ItemState, PeerTimelineEntry, PeerTimelineQuery, ReceivedFileCategory, ReceivedFileRow,
    ReceivedFileSort, ReceivedFileSource, ReceivedFilesQuery, SessionDirection, StorageError,
    TimelineKind, TrustState,
};
use serde_json::Value as JsonValue;
use tokio::sync::oneshot;

use super::dispatch::{channel_closed, parse_peer, validate_receive_dir};
use super::*;
use crate::dto::{DtoReceivedFile, DtoRecentConversation, DtoTimelineFileItem, DtoTimelineItem};
use crate::wave2::{DiskPresence, check_recorded_disk_presence};

const PRESENCE_WINDOW_MS: u64 = 2_592_000_000;
const MAX_PRESENCE_TARGETS: usize = 20;
const PORTAL_STOP_BUDGET: Duration = Duration::from_millis(500);

#[derive(Clone, Copy)]
pub(super) enum PortalChange {
    Start(Option<u16>),
    Port(u16),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StopIntent {
    Explicit,
    Preference,
}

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

    /// All three paged views share a single warning per degraded runtime; every
    /// command still gets its own empty page so no loading indicator is stranded.
    async fn history_empty_page(&mut self, page: CoreEvent) -> Result<(), CoreError> {
        // Mark the snapshot as degraded before an empty page can clear live unread counts.
        if !self.history_warning_sent {
            self.publish_event(CoreEvent::Error {
                code: ErrorCode::HistoryStoreCorrupt.code().to_owned(),
                detail: "history unavailable".to_owned(),
                session_id: None,
            })
            .await?;
            self.history_warning_sent = true;
        }
        self.publish_event(page).await
    }

    pub(super) async fn handle_load_peer_timeline(
        &mut self,
        peer_id: String,
        before_ms: Option<u64>,
        before_kind: Option<String>,
        before_id: Option<String>,
        limit: u32,
    ) -> Result<(), CoreError> {
        let storage = self.storage_ref()?;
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
        let history = storage.history();
        let page = if history_writable(history)
            && let Ok(page) = history.list_peer_timeline(query).await
        {
            page
        } else {
            return self
                .history_empty_page(CoreEvent::PeerTimelinePage {
                    peer_id,
                    items: Vec::new(),
                    has_more: false,
                    next_before_ms: None,
                    next_before_kind: None,
                    next_before_id: None,
                })
                .await;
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
        &mut self,
        limit: u32,
    ) -> Result<(), CoreError> {
        let storage = self.storage_ref()?;
        let viewed: HashMap<String, u64> = self
            .last_viewed_ms
            .iter()
            .map(|(k, v)| (k.to_hex_string(), *v))
            .collect();
        let history = storage.history();
        let page = if history_writable(history)
            && let Ok(page) = history.list_recent_conversations(limit, viewed).await
        {
            page
        } else {
            return self
                .history_empty_page(CoreEvent::RecentConversationsSnapshot {
                    conversations: Vec::new(),
                    truncated: false,
                })
                .await;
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
            // Desktop startup has validated live values, including environment overrides.
            // Report only the coherent, validated runtime tuple (including fail-closed startup).
            let stored = if let Some(value) = self.coord.preference(key) {
                Some(value)
            } else if self.desktop
                && matches!(key, PreferenceKey::ReceiveDir | PreferenceKey::DeviceName)
            {
                None
            } else {
                match storage.history().get_preference(key).await {
                    Ok(v) => v,
                    Err(StorageError::Json(_)) => {
                        return Err(CoreError::new(ErrorCode::CodecError, key.as_str()));
                    }
                    Err(_) => None,
                }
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
                    self.change_portal(PortalChange::Start(None)).await?;
                } else {
                    self.stop_portal_inner(StopIntent::Preference).await?;
                }
                return self
                    .publish_event(CoreEvent::PreferenceUpdated {
                        key: parsed_key.as_str().to_owned(),
                        value: parsed_val.to_json(),
                    })
                    .await;
            }
            PreferenceValue::WebPortalPort(port) => {
                self.change_portal(PortalChange::Port(port)).await?;
                return self
                    .publish_event(CoreEvent::PreferenceUpdated {
                        key: parsed_key.as_str().to_owned(),
                        value: parsed_val.to_json(),
                    })
                    .await;
            }
            other => {
                self.persist_preference(other.clone()).await?;
                match &other {
                    PreferenceValue::DeviceName(name) => {
                        if let Some(net) = &self.net {
                            net.update_device_name(name.clone()).map_err(net_error)?;
                        }
                        self.device_name = name.clone();
                    }
                    PreferenceValue::NotificationPrivacy(privacy) => {
                        self.show_sender_and_count.store(
                            *privacy == NotificationPrivacy::ShowSenderAndCount,
                            Ordering::Release,
                        )
                    }
                    _ => {}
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
        let anchor = tokio::fs::canonicalize(&destination).await.map_err(|_| {
            CoreError::new(
                ErrorCode::PermissionDenied,
                "receive directory is unavailable",
            )
        })?;
        self.persist_preference(PreferenceValue::ReceiveDir(path))
            .await?;
        self.receive_dir_anchor = Some(anchor);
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
        &mut self,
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
        let history = storage.history();
        let page = if history_writable(history)
            && let Ok(page) = history.list_received_files(req).await
        {
            page
        } else {
            return self
                .history_empty_page(CoreEvent::ReceivedFilesPage {
                    items: Vec::new(),
                    has_more: false,
                    next_before_sort_key: None,
                    next_before_item_id: None,
                    total_matched: "0".to_owned(),
                })
                .await;
        };
        let items: Vec<DtoReceivedFile> = self
            .check_received_rows(page.items)
            .await?
            .into_iter()
            .map(|(row, presence)| DtoReceivedFile {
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

    async fn check_received_rows(
        &self,
        rows: Vec<ReceivedFileRow>,
    ) -> Result<Vec<(ReceivedFileRow, DiskPresence)>, CoreError> {
        let root = self.receive_dir.clone();
        let anchor = self.receive_dir_anchor.clone();
        tokio::task::spawn_blocking(move || {
            let verify = || {
                root.as_deref()
                    .and_then(|dir| verified_receive_root(dir, anchor.as_deref()).ok())
            };
            let canonical_root = verify();
            let mut checked: Vec<_> = rows
                .into_iter()
                .map(|row| {
                    let presence = check_recorded_disk_presence(
                        canonical_root.as_deref(),
                        row.direction,
                        ItemState::Saved,
                        &row.rel_path,
                        row.final_name.as_deref(),
                        row.category == ReceivedFileCategory::Folder,
                    );
                    (row, presence)
                })
                .collect();
            // 整库清理可能耗时较长。扫描期间根目录发生变化，整批保留。
            if canonical_root.is_some() && verify() != canonical_root {
                for (_, presence) in &mut checked {
                    *presence = DiskPresence::Unreadable;
                }
            }
            checked
        })
        .await
        .map_err(|_| CoreError::new(ErrorCode::IoError, "file check failed"))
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
        let mut to_remove = Vec::new();
        let mut skipped = Vec::new();
        for (row, presence) in self.check_received_rows(all_rows).await? {
            match presence {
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

    async fn open_portal(&self, port: u16) -> Result<Portal, CoreError> {
        let receive_dir = self.receive_dir.clone().ok_or_else(|| {
            CoreError::new(
                ErrorCode::ProtocolViolation,
                "web portal requires a configured receive directory",
            )
        })?;
        validate_receive_dir(&receive_dir).await?;
        let portal = start_portal(PortalConfig {
            app_data_dir: self.storage_ref()?.app_data_dir().to_path_buf(),
            listen_port: port,
            bind_ip: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            receive_dir,
            allowed_hosts: Vec::new(),
            lan_addrs: self.announced_addrs.clone(),
            host_local_name: self.portal_host_local_name.clone(),
            compat_listen_port: if port == 8080 { 0 } else { 8080 },
        })
        .await
        .map_err(portal_error)?;
        if self.compat_publish_mode.load(Ordering::SeqCst)
            && let Err(error) = portal.handle().set_compat_publish_mode(true).await
        {
            shutdown_portal(&portal).await?;
            return Err(portal_error(error));
        }
        Ok(portal)
    }

    async fn install_portal(&mut self, portal: Portal) {
        *self.portal_handle_slot.write().await = Some(portal.handle());
        self.portal = Some(portal);
    }

    async fn detach_portal(&mut self) -> Result<(), CoreError> {
        *self.portal_handle_slot.write().await = None;
        if let Some(portal) = self.portal.take() {
            shutdown_portal(&portal).await?;
        }
        Ok(())
    }

    async fn save_portal_change(&self, change: PortalChange) -> Result<(), CoreError> {
        let history = self.storage_ref()?.history();
        match change {
            PortalChange::Start(port) => history.save_portal_start(port).await,
            PortalChange::Port(port) => {
                history
                    .set_preference(PreferenceValue::WebPortalPort(port))
                    .await
            }
        }
        .map_err(|_| {
            CoreError::new(
                ErrorCode::HistoryStoreCorrupt,
                "portal settings unavailable",
            )
        })
    }

    /// Start and both port-edit entry points share one commit and rollback path.
    pub(super) async fn change_portal(&mut self, change: PortalChange) -> Result<(), CoreError> {
        let explicit_port = match change {
            PortalChange::Start(_) if self.portal_disabled_by_env => {
                return Err(CoreError::new(
                    ErrorCode::PermissionDenied,
                    "web_portal_disabled_by_env",
                ));
            }
            PortalChange::Start(port) => port,
            PortalChange::Port(port) => Some(port),
        };
        let history = self.storage_ref()?.history();
        if !history_writable(history) {
            return Err(CoreError::new(
                ErrorCode::HistoryStoreCorrupt,
                "portal settings unavailable",
            ));
        }

        let info = if let Some(handle) = self.portal_handle() {
            let previous = handle.info().await.map_err(portal_error)?;
            let active = match explicit_port {
                Some(port) if port != previous.port => {
                    handle.change_port(port).await.map_err(portal_error)?
                }
                _ => previous.clone(),
            };
            if let Err(error) = self.save_portal_change(change).await {
                if active.port != previous.port && handle.change_port(previous.port).await.is_err()
                {
                    // The old port was taken: do not expose an unintended listener.
                    self.detach_portal().await?;
                    self.publish_event(CoreEvent::WebPortalStopped).await?;
                }
                return Err(error);
            }
            active
        } else {
            if matches!(change, PortalChange::Port(_)) {
                return self.save_portal_change(change).await;
            }
            let port = match explicit_port.or(self.portal_port_override) {
                Some(port) => port,
                None => match history.get_preference(PreferenceKey::WebPortalPort).await {
                    Ok(Some(PreferenceValue::WebPortalPort(port))) => port,
                    _ => gridyard_storage::DEFAULT_WEB_PORTAL_PORT,
                },
            };
            let portal = self.open_portal(port).await?;
            if let Err(error) = self.save_portal_change(change).await {
                shutdown_portal(&portal).await?;
                return Err(error);
            }
            let info = portal.info().clone();
            self.install_portal(portal).await;
            info
        };

        if matches!(change, PortalChange::Start(_)) {
            self.publish_portal_started(info).await?;
        }
        Ok(())
    }

    async fn publish_portal_started(&self, info: PortalInfo) -> Result<(), CoreError> {
        self.publish_event(CoreEvent::WebPortalStarted {
            urls: info.urls,
            fingerprint_hex: info.fingerprint_hex,
            port: info.port,
        })
        .await
    }

    pub(super) async fn stop_portal_inner(&mut self, intent: StopIntent) -> Result<(), CoreError> {
        // A preference transaction may restore the old listener on write failure.
        // Explicit Stop must always revoke and stay stopped, including read-only history.
        let restore_port = if intent == StopIntent::Preference {
            if !history_writable(self.storage_ref()?.history()) {
                return Err(CoreError::new(
                    ErrorCode::HistoryStoreCorrupt,
                    "portal settings unavailable",
                ));
            }
            match self.portal_handle() {
                Some(handle) => Some(handle.info().await.map_err(portal_error)?.port),
                None => None,
            }
        } else {
            None
        };
        self.detach_portal().await?;
        let saved = self
            .persist_preference(PreferenceValue::WebPortalEnabled(false))
            .await;
        if saved.is_err()
            && let Some(port) = restore_port
        {
            match self.open_portal(port).await {
                Ok(portal) => {
                    let info = portal.info().clone();
                    self.install_portal(portal).await;
                    self.publish_portal_started(info).await?;
                    return saved;
                }
                Err(err) => {
                    tracing::error!(code = err.code.code(), "portal listener rollback failed")
                }
            }
        }
        self.publish_event(CoreEvent::WebPortalStopped).await?;
        saved
    }
}

async fn shutdown_portal(portal: &Portal) -> Result<(), CoreError> {
    tokio::time::timeout(PORTAL_STOP_BUDGET, portal.shutdown())
        .await
        .map_err(|_| CoreError::new(ErrorCode::IoError, "web portal operation timed out"))?
        .map_err(portal_error)
}

fn verified_receive_root(root: &Path, anchor: Option<&Path>) -> Result<PathBuf, CoreError> {
    let unavailable = || CoreError::new(ErrorCode::PermissionDenied, "receive_dir unavailable");
    if std::fs::symlink_metadata(root)
        .map_err(|_| unavailable())?
        .is_symlink()
    {
        return Err(CoreError::new(
            ErrorCode::UnsafePath,
            "receive_dir unavailable",
        ));
    }
    let canonical_root = std::fs::canonicalize(root).map_err(|_| unavailable())?;
    if !canonical_root.is_dir() {
        return Err(unavailable());
    }
    // 父目录也可能在用户选定后被替换成链接。允许平台自己的既有别名（如 macOS /tmp）。
    if anchor != Some(canonical_root.as_path()) {
        return Err(CoreError::new(
            ErrorCode::UnsafePath,
            "receive directory changed",
        ));
    }
    Ok(canonical_root)
}

/// B16 宿主纯只读解析辅助（严格位于当前生效 `receive_dir` 内）。
pub(super) async fn resolve_saved_item_for_host(
    storage_history: &gridyard_storage::HistoryHandle,
    live_receive_dir: &Arc<tokio::sync::RwLock<Option<PathBuf>>>,
    receive_dir_anchor: Option<PathBuf>,
    session_id: &str,
    item_index: u32,
    require_complete_file: bool,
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
        .get_received_item_for_host(session_id.to_owned(), item_index)
        .await
        .map_err(|_| CoreError::new(ErrorCode::HistoryStoreCorrupt, "history unavailable"))?;
    let Some((direction, terminal, item)) = record else {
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
    if require_complete_file && terminal != gridyard_storage::TerminalState::PeerSaved {
        return Err(CoreError::new(
            ErrorCode::ProtocolViolation,
            "item not fully saved",
        ));
    }
    let recorded_directory = item.is_received_directory(direction);
    if require_complete_file && recorded_directory {
        return Err(CoreError::new(
            ErrorCode::UnsafePath,
            "expected a saved file",
        ));
    }
    let root = live_receive_dir
        .read()
        .await
        .clone()
        .ok_or_else(|| CoreError::new(ErrorCode::PermissionDenied, "receive_dir unset"))?;
    tokio::task::spawn_blocking(move || {
        let canonical_root = verified_receive_root(&root, receive_dir_anchor.as_deref())?;
        crate::wave2::resolve_received_path(
            &canonical_root,
            direction,
            item.item_state,
            &item.rel_path,
            item.final_name.as_deref(),
            recorded_directory,
        )
        .map_err(|_| CoreError::new(ErrorCode::UnsafePath, "saved item path unavailable"))
    })
    .await
    .map_err(|_| CoreError::new(ErrorCode::IoError, "file check failed"))?
}
