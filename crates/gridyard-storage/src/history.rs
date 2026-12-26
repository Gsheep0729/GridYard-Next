// SPDX-License-Identifier: MIT OR Apache-2.0
//! 历史库 FIFO 单写 Actor（`03` §1、§9 阶段 3）。
//!
//! - `rusqlite::Connection` 由 Actor 在**专用阻塞线程**上独占持有；Tokio 侧经有界
//!   `mpsc::channel(STORAGE_QUEUE_CAPACITY)` 投递命令、以 `oneshot` 回传结果。读查询同样经 Actor
//!   串行，不另开读连接。
//! - **受理语义**：写命令在被 Actor 成功提交（事务 `COMMIT` 返回）后才回执成功；未获回执的命令
//!   视为未受理。每条写命令各走一个 `BEGIN IMMEDIATE` 短事务（`DEC-008`）。
//! - **有序停机**：置停机标志（新请求不再受理）→ 停机哨兵排队 → 排空哨兵之前的队列逐条提交 →
//!   `PRAGMA wal_checkpoint(TRUNCATE)` → 关闭连接；线程由 [`crate::Storage::shutdown`] 显式
//!   `join`，绝不以 `drop` 代替。哨兵之后仍在队列里的迟到请求被明确回执「未被受理」。
//! - 物理隔离铁律：本模块的任何命令都不携带私钥、PIN/Token 或信任锚点。

use std::io;
use std::net::IpAddr;
use std::thread::JoinHandle;

use rusqlite::{Connection, TransactionBehavior};
use tokio::sync::{mpsc, oneshot};

use crate::actor::ActorLink;
use crate::backup::{self, BackupDocument, BackupSummary, ImportReport};
use crate::error::{StorageError, invalid_argument, unwide, wide};
use crate::model::{
    CHAT_COLUMNS, ChatDeliveryState, ChatFilter, ChatMessage, HistoryStats, ITEM_COLUMNS,
    MAX_DISPLAY_NAME_BYTES, MAX_LIST_LIMIT, PEER_CACHE_COLUMNS, PeerCacheEntry, PeerTier,
    SESSION_COLUMNS, SessionFilter, TerminalState, TransferItem, TransferSession, check_hex64,
    check_session_id, collect,
};
use crate::prefs::{PreferenceKey, PreferenceValue};
use crate::schema::{self, LATEST_SCHEMA_VERSION, PragmaSnapshot};

/// `peers_cache.alias` 最大 UTF-8 字节数（`03` §3.2，`DEC-025`）。
pub const MAX_PEER_ALIAS_BYTES: usize = 64;
/// `peers_cache.last_addrs_json` 最多保留的地址数（`03` §3.2）。
pub const MAX_PEER_LAST_ADDRS: usize = 4;

/// 规范化并校验设备备注：`None` 或裁剪后空串存 `NULL`；拒绝任何控制字符（含 `\0`）与 `> 64 B` UTF-8。
pub fn normalize_peer_alias(alias: Option<&str>) -> Result<Option<String>, StorageError> {
    let Some(raw) = alias else {
        return Ok(None);
    };
    if raw.chars().any(char::is_control) {
        return Err(invalid_argument("alias"));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > MAX_PEER_ALIAS_BYTES {
        return Err(invalid_argument("alias"));
    }
    Ok(Some(trimmed.to_owned()))
}

fn is_allowed_peer_last_addr(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            let is_cgnat = octets[0] == 100 && (octets[1] & 0xc0) == 64;
            let is_tun_bench = octets[0] == 198 && (octets[1] & 0xfe) == 18;
            if is_cgnat || is_tun_bench {
                return false;
            }
            v4.is_loopback() || v4.is_private() || v4.is_link_local()
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                return true;
            }
            if let Some(mapped) = v6.to_ipv4() {
                return is_allowed_peer_last_addr(IpAddr::V4(mapped));
            }
            let seg0 = v6.segments()[0];
            (seg0 & 0xfe00) == 0xfc00 || (seg0 & 0xffc0) == 0xfe80
        }
    }
}

/// `peers_cache` `v2` 完整行（含备注、最近地址与最近端口；仅展示缓存，非信任依据）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerCacheRecord {
    /// 对端标识：64 位小写 hex。
    pub peer_id: String,
    /// 对端自称展示名。
    pub display_name: String,
    /// 用户本地备注（`≤ 64 B` UTF-8，无控制字符）。
    pub alias: Option<String>,
    /// 最近地址列表（最多 4 个留域 IP 字面量）。
    pub last_addrs: Vec<String>,
    /// 最近 TCP 监听端口（`1..=65535`）。
    pub last_tcp_port: Option<u16>,
    /// 最近可见时刻（Unix 毫秒）。
    pub last_seen_ms: u64,
    /// 最近可达路径层。
    pub last_tier: Option<PeerTier>,
}

/// `peers_cache` `v2` 增量更新载荷（永不覆盖 `alias`，未传字段保留既有值）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerCacheUpsert {
    /// 对端标识：64 位小写 hex。
    pub peer_id: String,
    /// 展示名（`None` 时新行回退 `peer:<前8位>`，既有行保留原值）。
    pub display_name: Option<String>,
    /// 最近可见时刻（Unix 毫秒；冲突取较大值）。
    pub last_seen_ms: u64,
    /// 最近路径层（`None` 时保留既有值）。
    pub last_tier: Option<PeerTier>,
    /// 最近地址列表（`None` 时保留既有值；传入则校验上限 4 且为留域 IP 字面量）。
    pub last_addrs: Option<Vec<String>>,
    /// 最近端口（`None` 时保留既有值；传入须 `>= 1`）。
    pub last_tcp_port: Option<u16>,
}

impl PeerCacheUpsert {
    /// 字段级校验。
    pub fn validate(&self) -> Result<(), StorageError> {
        check_hex64(&self.peer_id, "peer_id")?;
        if let Some(name) = &self.display_name
            && (name.is_empty() || name.len() > MAX_DISPLAY_NAME_BYTES || name.contains('\0'))
        {
            return Err(invalid_argument("display_name"));
        }
        wide(self.last_seen_ms, "last_seen_ms")?;
        if let Some(addrs) = &self.last_addrs {
            if addrs.len() > MAX_PEER_LAST_ADDRS {
                return Err(invalid_argument("last_addrs"));
            }
            for text in addrs {
                let ip: IpAddr = text.parse().map_err(|_| invalid_argument("last_addrs"))?;
                if !is_allowed_peer_last_addr(ip) {
                    return Err(invalid_argument("last_addrs"));
                }
            }
        }
        if let Some(port) = self.last_tcp_port
            && port == 0
        {
            return Err(invalid_argument("last_tcp_port"));
        }
        Ok(())
    }
}

pub(crate) fn fallback_display_name(peer_id: &str) -> String {
    let prefix: String = peer_id.chars().take(8).collect();
    format!("peer:{prefix}")
}

/// 历史库 Actor 的有界队列容量（`03` §1）。
pub const STORAGE_QUEUE_CAPACITY: usize = 512;

/// Actor 线程名（≤ 15 字节，便于在 `/proc` 中核对无孤儿线程）。
const ACTOR_THREAD_NAME: &str = "gy-hist-actor";

/// 写命令回执通道。
type Reply<T> = oneshot::Sender<Result<T, StorageError>>;

/// 历史库 Actor 处理的命令（内部协议；全部经 [`HistoryHandle`] 的方法构造）。
pub(crate) enum HistoryCommand {
    /// 插入会话（主键冲突报错）。
    InsertSession {
        row: TransferSession,
        reply: Reply<()>,
    },
    /// 更新会话终态与计数；返回是否存在该会话。
    FinishSession {
        session_id: String,
        terminal_state: TerminalState,
        saved_files: u64,
        failed_files: u64,
        finished_at_ms: u64,
        reply: Reply<bool>,
    },
    /// 插入或更新条目（绝不回滚已完成兄弟项：每条独立短事务）。
    UpsertTransferItem { row: TransferItem, reply: Reply<()> },
    /// 插入聊天消息（`msg_id` 幂等去重）；返回是否为新插入。
    InsertChatMessage {
        row: ChatMessage,
        reply: Reply<bool>,
    },
    /// 更新送达状态；返回是否存在该消息。
    UpdateChatDelivery {
        msg_id: String,
        delivery_state: ChatDeliveryState,
        reply: Reply<bool>,
    },
    /// 写入封闭键集内的偏好。
    SetPreferences {
        values: Vec<PreferenceValue>,
        reply: Reply<()>,
    },
    /// 更新对端展示缓存。
    UpsertPeerCache {
        row: PeerCacheEntry,
        reply: Reply<()>,
    },
    /// 列出会话。
    ListSessions {
        filter: SessionFilter,
        reply: Reply<Vec<TransferSession>>,
    },
    /// 读取单个会话。
    GetSession {
        session_id: String,
        reply: Reply<Option<TransferSession>>,
    },
    /// 列出某会话的全部条目。
    ListTransferItems {
        session_id: String,
        reply: Reply<Vec<TransferItem>>,
    },
    /// 列出聊天消息。
    ListChatMessages {
        filter: ChatFilter,
        reply: Reply<Vec<ChatMessage>>,
    },
    /// 读取某偏好键。
    GetPreference {
        key: PreferenceKey,
        reply: Reply<Option<PreferenceValue>>,
    },
    /// 列出对端展示缓存。
    ListPeerCache { reply: Reply<Vec<PeerCacheEntry>> },
    /// 增量更新已配对对端的 `v2` 展示缓存（绝不覆盖 `alias`）。
    UpsertKnownPeer {
        row: PeerCacheUpsert,
        reply: Reply<()>,
    },
    /// 更新或清除设备备注。
    SetPeerAlias {
        peer_id: String,
        alias: Option<String>,
        fallback_display_name: String,
        now_ms: u64,
        reply: Reply<Option<String>>,
    },
    /// 按 `last_seen_ms DESC, peer_id ASC` 列出 `v2` 对端展示缓存。
    ListKnownPeerCache {
        limit: u32,
        reply: Reply<Vec<PeerCacheRecord>>,
    },
    /// B4：按合并游标读取单对端历史时间线。
    ListPeerTimeline {
        query: crate::wave2_queries::PeerTimelineQuery,
        reply: Reply<crate::wave2_queries::PeerTimelinePage>,
    },
    /// B4：聚合最近会话列表。
    ListRecentConversations {
        limit: u32,
        last_viewed: std::collections::HashMap<String, u64>,
        reply: Reply<crate::wave2_queries::RecentConversationsPage>,
    },
    /// B18：查询已完整保存的接收文件分页。
    ListReceivedFiles {
        query: crate::wave2_queries::ReceivedFilesQuery,
        reply: Reply<crate::wave2_queries::ReceivedFilesPageRows>,
    },
    /// B18：列出全部已保存的接收文件原始行（供 `ClearMissingReceivedRecords` 边界核查）。
    ListAllReceivedFileRows {
        reply: Reply<Vec<crate::wave2_queries::ReceivedFileRow>>,
    },
    /// B18：仅硬删 `transfer_items` 行（严禁删父会话、严禁删磁盘）。
    RemoveReceivedRecords {
        item_ids: Vec<String>,
        reply: Reply<crate::wave2_queries::RemoveRecordsResult>,
    },
    /// B16 / DEC-028a：同一快照内读取定位目标、方向和父会话终态。
    GetReceivedItemForReveal {
        session_id: String,
        file_index: u32,
        reply: Reply<Option<(crate::model::SessionDirection, TerminalState, TransferItem)>>,
    },
    /// 各表行数。
    Stats { reply: Reply<HistoryStats> },
    /// 版本与 PRAGMA 读回。
    Meta { reply: Reply<HistoryMeta> },
    /// 导出业务备份（一致性快照）。
    ExportBackup { reply: Reply<BackupDocument> },
    /// 导出只读零秘密业务摘要（一致性快照；含真实会话/聊天计数与导出白名单偏好）。
    ExportBackupSummary { reply: Reply<BackupSummary> },
    /// 导入业务备份（单事务）。
    ImportBackup {
        document: BackupDocument,
        reply: Reply<ImportReport>,
    },
    /// 停机哨兵：排在其后的命令一律不执行。由 [`ActorLink::close`] 排入队列尾部。
    Shutdown,
}

impl HistoryCommand {
    /// 是否为停机哨兵。
    fn is_shutdown(&self) -> bool {
        matches!(self, Self::Shutdown)
    }

    /// 是否为写命令（只读降级时一律拒绝）。
    fn is_write(&self) -> bool {
        matches!(
            self,
            Self::InsertSession { .. }
                | Self::FinishSession { .. }
                | Self::UpsertTransferItem { .. }
                | Self::InsertChatMessage { .. }
                | Self::UpdateChatDelivery { .. }
                | Self::SetPreferences { .. }
                | Self::UpsertPeerCache { .. }
                | Self::UpsertKnownPeer { .. }
                | Self::SetPeerAlias { .. }
                | Self::ImportBackup { .. }
        )
    }

    /// 不执行、直接以错误回执（覆盖全部携带回执通道的命令，含读查询）。
    fn reject(self, error: StorageError) {
        macro_rules! reject {
            ($($variant:ident),* $(,)?) => {
                match self {
                    $(Self::$variant { reply, .. } => {
                        let _ = reply.send(Err(error));
                    })*
                    Self::Shutdown => {}
                }
            };
        }
        reject!(
            InsertSession,
            FinishSession,
            UpsertTransferItem,
            InsertChatMessage,
            UpdateChatDelivery,
            SetPreferences,
            UpsertPeerCache,
            ListSessions,
            GetSession,
            ListTransferItems,
            ListChatMessages,
            GetPreference,
            ListPeerCache,
            UpsertKnownPeer,
            SetPeerAlias,
            ListKnownPeerCache,
            ListPeerTimeline,
            ListRecentConversations,
            ListReceivedFiles,
            ListAllReceivedFileRows,
            RemoveReceivedRecords,
            GetReceivedItemForReveal,
            Stats,
            Meta,
            ExportBackup,
            ExportBackupSummary,
            ImportBackup,
        );
    }
}

/// 历史库版本与 PRAGMA 读回（诊断与门禁用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryMeta {
    /// 是否只读降级。
    pub read_only: bool,
    /// `PRAGMA user_version`。
    pub user_version: u32,
    /// 本构建的最新迁移版本。
    pub latest_version: u32,
    /// `schema_migrations` 的最大 `version`；只读降级的库若表结构不同可能为 `None`。
    pub schema_migrations_max: Option<i64>,
    /// 5 项 PRAGMA 读回值。
    pub pragmas: PragmaSnapshot,
}

/// 历史库 Actor 的 Tokio 侧句柄；所有方法都是异步请求，返回值即 Actor 的回执。
pub struct HistoryHandle {
    link: ActorLink<HistoryCommand>,
    /// 历史库不可用时的错误（打开失败且 fail-closed）。
    unavailable: Option<Box<StorageError>>,
    /// 只读降级：拒绝一切写入。
    read_only: bool,
}

impl HistoryHandle {
    pub(crate) fn new(sender: mpsc::Sender<HistoryCommand>, read_only: bool) -> Self {
        Self {
            link: ActorLink::new(sender, || HistoryCommand::Shutdown),
            unavailable: None,
            read_only,
        }
    }

    /// 历史库不可用：每个请求都以 `error` 回执。
    pub(crate) fn unavailable(error: StorageError) -> Self {
        Self {
            link: ActorLink::closed(|| HistoryCommand::Shutdown),
            unavailable: Some(Box::new(error)),
            read_only: false,
        }
    }

    /// 停机：置停机标志并把停机哨兵排到队尾（Actor 排空哨兵之前的命令后退出，迟到请求不受理）。
    pub(crate) fn close(&self) {
        self.link.close();
    }

    /// 历史库是否可用。
    #[must_use]
    pub fn is_available(&self) -> bool {
        self.unavailable.is_none()
    }

    /// 是否只读降级（写入会被拒绝）。
    #[must_use]
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    async fn request<T>(
        &self,
        build: impl FnOnce(Reply<T>) -> HistoryCommand,
    ) -> Result<T, StorageError> {
        if let Some(error) = &self.unavailable {
            return Err((**error).clone());
        }
        let (reply, receiver) = oneshot::channel();
        {
            // 发送端克隆只在入队期间存活，绝不跨「等待回执」持有。
            let Some(sender) = self.link.sender() else {
                return Err(StorageError::HistoryActorClosed);
            };
            sender
                .send(build(reply))
                .await
                .map_err(|_| StorageError::HistoryActorClosed)?;
        }
        match receiver.await {
            Ok(result) => result,
            // 回执通道被丢弃：停机后未被受理的迟到请求，或 Actor 未经回执即终止。
            Err(_) => Err(if self.link.is_closing() {
                StorageError::HistoryActorClosed
            } else {
                StorageError::HistoryActorFailed
            }),
        }
    }

    fn writable(&self) -> Result<(), StorageError> {
        if self.read_only {
            Err(StorageError::HistoryReadOnly)
        } else {
            Ok(())
        }
    }

    /// 插入会话（会话仅在成功节点或终态落库）。主键已存在即报错。
    pub async fn insert_session(&self, row: TransferSession) -> Result<(), StorageError> {
        self.writable()?;
        row.validate()?;
        self.request(move |reply| HistoryCommand::InsertSession { row, reply })
            .await
    }

    /// 更新会话终态与计数；返回 `false` 表示不存在该会话。
    pub async fn finish_session(
        &self,
        session_id: String,
        terminal_state: TerminalState,
        saved_files: u64,
        failed_files: u64,
        finished_at_ms: u64,
    ) -> Result<bool, StorageError> {
        self.writable()?;
        check_session_id(&session_id)?;
        wide(saved_files, "saved_files")?;
        wide(failed_files, "failed_files")?;
        wide(finished_at_ms, "finished_at_ms")?;
        self.request(move |reply| HistoryCommand::FinishSession {
            session_id,
            terminal_state,
            saved_files,
            failed_files,
            finished_at_ms,
            reply,
        })
        .await
    }

    /// 插入或更新单个条目（按 `(session_id, file_index)`）。每条独立短事务，绝不回滚兄弟项。
    pub async fn upsert_transfer_item(&self, row: TransferItem) -> Result<(), StorageError> {
        self.writable()?;
        row.validate()?;
        self.request(move |reply| HistoryCommand::UpsertTransferItem { row, reply })
            .await
    }

    /// 插入聊天消息（`msg_id` 幂等）；返回 `false` 表示已存在、未重复写入。
    pub async fn insert_chat_message(&self, row: ChatMessage) -> Result<bool, StorageError> {
        self.writable()?;
        row.validate()?;
        self.request(move |reply| HistoryCommand::InsertChatMessage { row, reply })
            .await
    }

    /// 更新送达状态（`sent → delivered`）；返回 `false` 表示不存在该消息。
    pub async fn update_chat_delivery(
        &self,
        msg_id: String,
        delivery_state: ChatDeliveryState,
    ) -> Result<bool, StorageError> {
        self.writable()?;
        if !crate::util::is_lower_uuid(&msg_id) {
            return Err(invalid_argument("msg_id"));
        }
        self.request(move |reply| HistoryCommand::UpdateChatDelivery {
            msg_id,
            delivery_state,
            reply,
        })
        .await
    }

    /// 写入封闭键集内的偏好（严格类型）。
    pub async fn set_preference(&self, value: PreferenceValue) -> Result<(), StorageError> {
        self.write_preferences(vec![value]).await
    }

    /// DEC-029：三项协调服配置同一事务提交，访问口令不进入存储层。
    pub async fn save_coord_server(
        &self,
        enabled: bool,
        addr: String,
        partition: String,
    ) -> Result<(), StorageError> {
        self.write_preferences(vec![
            PreferenceValue::CoordServerEnabled(enabled),
            PreferenceValue::CoordServerAddr(addr),
            PreferenceValue::CoordPartition(partition),
        ])
        .await
    }

    /// B7: only an explicit port is saved, atomically with enabled=true.
    pub async fn save_portal_start(&self, port: Option<u16>) -> Result<(), StorageError> {
        let mut values = vec![PreferenceValue::WebPortalEnabled(true)];
        if let Some(port) = port {
            values.push(PreferenceValue::WebPortalPort(port));
        }
        self.write_preferences(values).await
    }

    async fn write_preferences(&self, values: Vec<PreferenceValue>) -> Result<(), StorageError> {
        self.writable()?;
        for value in &values {
            value.validate()?;
        }
        self.request(move |reply| HistoryCommand::SetPreferences { values, reply })
            .await
    }

    /// 读取偏好；未设置返回 `None`（由上层套用规格默认值）。
    pub async fn get_preference(
        &self,
        key: PreferenceKey,
    ) -> Result<Option<PreferenceValue>, StorageError> {
        self.request(move |reply| HistoryCommand::GetPreference { key, reply })
            .await
    }

    /// 更新对端展示缓存（仅展示，非信任依据）。
    pub async fn upsert_peer_cache(&self, row: PeerCacheEntry) -> Result<(), StorageError> {
        self.writable()?;
        row.validate()?;
        self.request(move |reply| HistoryCommand::UpsertPeerCache { row, reply })
            .await
    }

    /// 列出会话（按创建时刻倒序分页）。
    pub async fn list_sessions(
        &self,
        filter: SessionFilter,
    ) -> Result<Vec<TransferSession>, StorageError> {
        filter.validate()?;
        self.request(move |reply| HistoryCommand::ListSessions { filter, reply })
            .await
    }

    /// 读取单个会话。
    pub async fn get_session(
        &self,
        session_id: String,
    ) -> Result<Option<TransferSession>, StorageError> {
        check_session_id(&session_id)?;
        self.request(move |reply| HistoryCommand::GetSession { session_id, reply })
            .await
    }

    /// 列出某会话的全部条目（按 `file_index` 升序）。
    pub async fn list_transfer_items(
        &self,
        session_id: String,
    ) -> Result<Vec<TransferItem>, StorageError> {
        check_session_id(&session_id)?;
        self.request(move |reply| HistoryCommand::ListTransferItems { session_id, reply })
            .await
    }

    /// 列出聊天消息（按时刻倒序分页）。
    pub async fn list_chat_messages(
        &self,
        filter: ChatFilter,
    ) -> Result<Vec<ChatMessage>, StorageError> {
        filter.validate()?;
        self.request(move |reply| HistoryCommand::ListChatMessages { filter, reply })
            .await
    }

    /// 列出对端展示缓存（按最近可见时刻倒序）。
    pub async fn list_peer_cache(&self) -> Result<Vec<PeerCacheEntry>, StorageError> {
        self.request(|reply| HistoryCommand::ListPeerCache { reply })
            .await
    }

    /// 增量更新已配对对端的 `v2` 展示缓存（保留既有 `alias`）。
    pub async fn upsert_known_peer(&self, row: PeerCacheUpsert) -> Result<(), StorageError> {
        self.writable()?;
        row.validate()?;
        self.request(move |reply| HistoryCommand::UpsertKnownPeer { row, reply })
            .await
    }

    /// 更新或清除设备备注（返回规范化后的值）。
    pub async fn set_peer_alias(
        &self,
        peer_id: String,
        alias: Option<String>,
        fallback_display_name: String,
        now_ms: u64,
    ) -> Result<Option<String>, StorageError> {
        self.writable()?;
        check_hex64(&peer_id, "peer_id")?;
        let normalized = normalize_peer_alias(alias.as_deref())?;
        if fallback_display_name.is_empty()
            || fallback_display_name.len() > MAX_DISPLAY_NAME_BYTES
            || fallback_display_name.contains('\0')
        {
            return Err(invalid_argument("display_name"));
        }
        wide(now_ms, "now_ms")?;
        self.request(move |reply| HistoryCommand::SetPeerAlias {
            peer_id,
            alias: normalized,
            fallback_display_name,
            now_ms,
            reply,
        })
        .await
    }

    /// 按 `last_seen_ms DESC, peer_id ASC` 列出 `v2` 对端展示缓存。
    pub async fn list_known_peer_cache(
        &self,
        limit: u32,
    ) -> Result<Vec<PeerCacheRecord>, StorageError> {
        if limit == 0 || limit > MAX_LIST_LIMIT {
            return Err(invalid_argument("limit"));
        }
        self.request(move |reply| HistoryCommand::ListKnownPeerCache { limit, reply })
            .await
    }

    /// B4：按合并游标读取单对端历史时间线。
    pub async fn list_peer_timeline(
        &self,
        query: crate::wave2_queries::PeerTimelineQuery,
    ) -> Result<crate::wave2_queries::PeerTimelinePage, StorageError> {
        query.validate()?;
        self.request(move |reply| HistoryCommand::ListPeerTimeline { query, reply })
            .await
    }

    /// B4：聚合最近会话列表。
    pub async fn list_recent_conversations(
        &self,
        limit: u32,
        last_viewed: std::collections::HashMap<String, u64>,
    ) -> Result<crate::wave2_queries::RecentConversationsPage, StorageError> {
        if limit == 0 || limit > crate::wave2_queries::MAX_RECENT_CONVERSATIONS_LIMIT {
            return Err(invalid_argument("limit"));
        }
        self.request(move |reply| HistoryCommand::ListRecentConversations {
            limit,
            last_viewed,
            reply,
        })
        .await
    }

    /// B18：查询已完整保存的接收文件分页。
    pub async fn list_received_files(
        &self,
        query: crate::wave2_queries::ReceivedFilesQuery,
    ) -> Result<crate::wave2_queries::ReceivedFilesPageRows, StorageError> {
        query.validate()?;
        self.request(move |reply| HistoryCommand::ListReceivedFiles { query, reply })
            .await
    }

    /// B18：列出全部已保存接收文件行（仅供 `ClearMissingReceivedRecords` 逐项只读检查）。
    pub async fn list_all_received_file_rows(
        &self,
    ) -> Result<Vec<crate::wave2_queries::ReceivedFileRow>, StorageError> {
        self.request(|reply| HistoryCommand::ListAllReceivedFileRows { reply })
            .await
    }

    /// B18：仅硬删 `transfer_items` 已保存的接收记录行（严禁删父会话、严禁碰磁盘）。
    pub async fn remove_received_records(
        &self,
        item_ids: Vec<String>,
    ) -> Result<crate::wave2_queries::RemoveRecordsResult, StorageError> {
        self.writable()?;
        if item_ids.is_empty() || item_ids.len() > crate::wave2_queries::MAX_REMOVE_RECEIVED_RECORDS
        {
            return Err(invalid_argument("item_ids"));
        }
        self.request(move |reply| HistoryCommand::RemoveReceivedRecords { item_ids, reply })
            .await
    }

    /// B16：只读获取某会话指定条目的方向与记录。
    pub async fn get_received_item_for_reveal(
        &self,
        session_id: String,
        file_index: u32,
    ) -> Result<Option<(crate::model::SessionDirection, TransferItem)>, StorageError> {
        Ok(self
            .get_received_item_for_host(session_id, file_index)
            .await?
            .map(|(direction, _, item)| (direction, item)))
    }

    /// DEC-028a：同一查询重查条目及其父会话，避免对两次独立查询结果做授权。
    pub async fn get_received_item_for_host(
        &self,
        session_id: String,
        file_index: u32,
    ) -> Result<Option<(crate::model::SessionDirection, TerminalState, TransferItem)>, StorageError>
    {
        check_session_id(&session_id)?;
        self.request(move |reply| HistoryCommand::GetReceivedItemForReveal {
            session_id,
            file_index,
            reply,
        })
        .await
    }

    /// 各表行数。
    pub async fn stats(&self) -> Result<HistoryStats, StorageError> {
        self.request(|reply| HistoryCommand::Stats { reply }).await
    }

    /// 版本与 PRAGMA 读回。
    pub async fn meta(&self) -> Result<HistoryMeta, StorageError> {
        self.request(|reply| HistoryCommand::Meta { reply }).await
    }

    /// 导出业务备份（Actor 在一致性快照上生成；零秘密由构造保证）。
    pub async fn export_backup(&self) -> Result<BackupDocument, StorageError> {
        self.request(|reply| HistoryCommand::ExportBackup { reply })
            .await
    }

    /// 导出只读零秘密业务摘要（真实持久化计数、版本与时间戳；只读降级下仍可用）。
    pub async fn export_backup_summary(&self) -> Result<BackupSummary, StorageError> {
        self.request(|reply| HistoryCommand::ExportBackupSummary { reply })
            .await
    }

    /// 导入业务备份（文档须已经 [`BackupDocument::parse`]；Actor 会再次校验后单事务追加）。
    pub async fn import_backup(
        &self,
        document: BackupDocument,
    ) -> Result<ImportReport, StorageError> {
        self.writable()?;
        self.request(move |reply| HistoryCommand::ImportBackup { document, reply })
            .await
    }
}

/// Actor 线程退出时的收据（并入 [`crate::DrainReport`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HistoryExit {
    /// 受理（自队列取出）的写命令数。
    pub accepted: u64,
    /// 其中 `COMMIT` 成功并已回执的条数。
    pub committed: u64,
    /// 其中失败并已回执错误的条数。
    pub failed: u64,
    /// 停机 `wal_checkpoint(TRUNCATE)` 是否完成（`None`：只读降级，无需检查点）。
    pub checkpoint_completed: Option<bool>,
    /// 关闭连接时是否出错。
    pub close_failed: bool,
}

/// 启动历史库 Actor 线程：独占 `connection`，排空 `receiver` 后退出并返回收据。
pub(crate) fn spawn_history_actor(
    receiver: mpsc::Receiver<HistoryCommand>,
    connection: Connection,
    read_only: bool,
) -> io::Result<JoinHandle<HistoryExit>> {
    std::thread::Builder::new()
        .name(ACTOR_THREAD_NAME.to_owned())
        .spawn(move || run(receiver, connection, read_only))
}

fn run(
    mut receiver: mpsc::Receiver<HistoryCommand>,
    mut connection: Connection,
    read_only: bool,
) -> HistoryExit {
    let mut exit = HistoryExit {
        accepted: 0,
        committed: 0,
        failed: 0,
        checkpoint_completed: None,
        close_failed: false,
    };
    // blocking_recv 依序返回停机哨兵之前的全部命令（FIFO 排空），见到哨兵即停。
    while let Some(command) = receiver.blocking_recv() {
        if command.is_shutdown() {
            break;
        }
        if read_only && command.is_write() {
            command.reject(StorageError::HistoryReadOnly);
            exit.accepted += 1;
            exit.failed += 1;
            continue;
        }
        let outcome = execute(&mut connection, command);
        match outcome {
            Outcome::Read => {}
            Outcome::Write { committed } => {
                // 受理语义：只有 COMMIT 成功才计入 committed，停机时不得虚报已落库。
                exit.accepted += 1;
                if committed {
                    exit.committed += 1;
                } else {
                    exit.failed += 1;
                }
            }
        }
    }
    // 哨兵之后仍滞留在队列里的迟到请求（越过停机检查才入队）：明确回执「未被受理」。
    while let Ok(command) = receiver.try_recv() {
        command.reject(StorageError::HistoryActorClosed);
    }
    if !read_only {
        exit.checkpoint_completed = Some(checkpoint(&connection));
    }
    match connection.close() {
        Ok(()) => {}
        Err((connection, _error)) => {
            drop(connection);
            exit.close_failed = true;
        }
    }
    exit
}

/// 一条命令的处理归类：读查询，或已回执的写命令及其成败。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// 读查询（不计入受理数）。
    Read,
    /// 写命令：`committed` 表示 `COMMIT` 成功并已回执。
    Write {
        /// 是否提交成功。
        committed: bool,
    },
}

impl Outcome {
    fn from_result<T>(result: &Result<T, StorageError>) -> Self {
        Self::Write {
            committed: result.is_ok(),
        }
    }
}

fn execute(connection: &mut Connection, command: HistoryCommand) -> Outcome {
    match command {
        // 哨兵在 Actor 循环中即被截下，不会到达这里；归为「不执行」而非 panic。
        HistoryCommand::Shutdown => Outcome::Read,
        HistoryCommand::InsertSession { row, reply } => {
            let result = insert_session(connection, &row);
            let outcome = Outcome::from_result(&result);
            let _ = reply.send(result);
            outcome
        }
        HistoryCommand::FinishSession {
            session_id,
            terminal_state,
            saved_files,
            failed_files,
            finished_at_ms,
            reply,
        } => {
            let result = finish_session(
                connection,
                &session_id,
                terminal_state,
                saved_files,
                failed_files,
                finished_at_ms,
            );
            let outcome = Outcome::from_result(&result);
            let _ = reply.send(result);
            outcome
        }
        HistoryCommand::UpsertTransferItem { row, reply } => {
            let result = upsert_transfer_item(connection, &row);
            let outcome = Outcome::from_result(&result);
            let _ = reply.send(result);
            outcome
        }
        HistoryCommand::InsertChatMessage { row, reply } => {
            let result = insert_chat_message(connection, &row);
            let outcome = Outcome::from_result(&result);
            let _ = reply.send(result);
            outcome
        }
        HistoryCommand::UpdateChatDelivery {
            msg_id,
            delivery_state,
            reply,
        } => {
            let result = update_chat_delivery(connection, &msg_id, delivery_state);
            let outcome = Outcome::from_result(&result);
            let _ = reply.send(result);
            outcome
        }
        HistoryCommand::SetPreferences { values, reply } => {
            let result = set_preferences(connection, &values);
            let outcome = Outcome::from_result(&result);
            let _ = reply.send(result);
            outcome
        }
        HistoryCommand::UpsertPeerCache { row, reply } => {
            let result = upsert_peer_cache(connection, &row);
            let outcome = Outcome::from_result(&result);
            let _ = reply.send(result);
            outcome
        }
        HistoryCommand::ImportBackup { document, reply } => {
            let result = backup::import_into(connection, &document);
            let outcome = Outcome::from_result(&result);
            let _ = reply.send(result);
            outcome
        }
        HistoryCommand::ListSessions { filter, reply } => {
            let _ = reply.send(list_sessions(connection, &filter));
            Outcome::Read
        }
        HistoryCommand::GetSession { session_id, reply } => {
            let _ = reply.send(get_session(connection, &session_id));
            Outcome::Read
        }
        HistoryCommand::ListTransferItems { session_id, reply } => {
            let _ = reply.send(list_transfer_items(connection, &session_id));
            Outcome::Read
        }
        HistoryCommand::ListChatMessages { filter, reply } => {
            let _ = reply.send(list_chat_messages(connection, &filter));
            Outcome::Read
        }
        HistoryCommand::GetPreference { key, reply } => {
            let _ = reply.send(get_preference(connection, key));
            Outcome::Read
        }
        HistoryCommand::ListPeerCache { reply } => {
            let _ = reply.send(list_peer_cache(connection));
            Outcome::Read
        }
        HistoryCommand::UpsertKnownPeer { row, reply } => {
            let result = upsert_known_peer(connection, &row);
            let outcome = Outcome::from_result(&result);
            let _ = reply.send(result);
            outcome
        }
        HistoryCommand::SetPeerAlias {
            peer_id,
            alias,
            fallback_display_name,
            now_ms,
            reply,
        } => {
            let result = set_peer_alias(
                connection,
                &peer_id,
                alias.as_deref(),
                &fallback_display_name,
                now_ms,
            );
            let outcome = Outcome::from_result(&result);
            let _ = reply.send(result);
            outcome
        }
        HistoryCommand::ListKnownPeerCache { limit, reply } => {
            let _ = reply.send(list_known_peer_cache(connection, limit));
            Outcome::Read
        }
        HistoryCommand::ListPeerTimeline { query, reply } => {
            let _ = reply.send(crate::wave2_queries::list_peer_timeline(connection, &query));
            Outcome::Read
        }
        HistoryCommand::ListRecentConversations {
            limit,
            last_viewed,
            reply,
        } => {
            let _ = reply.send(crate::wave2_queries::list_recent_conversations(
                connection,
                limit,
                &last_viewed,
            ));
            Outcome::Read
        }
        HistoryCommand::ListReceivedFiles { query, reply } => {
            let _ = reply.send(crate::wave2_queries::list_received_files(
                connection, &query,
            ));
            Outcome::Read
        }
        HistoryCommand::ListAllReceivedFileRows { reply } => {
            let _ = reply.send(crate::wave2_queries::list_all_received_file_rows(
                connection,
            ));
            Outcome::Read
        }
        HistoryCommand::RemoveReceivedRecords { item_ids, reply } => {
            let result = crate::wave2_queries::remove_received_records(connection, &item_ids);
            let outcome = Outcome::from_result(&result);
            let _ = reply.send(result);
            outcome
        }
        HistoryCommand::GetReceivedItemForReveal {
            session_id,
            file_index,
            reply,
        } => {
            let _ = reply.send(crate::wave2_queries::get_received_item_for_reveal(
                connection,
                &session_id,
                file_index,
            ));
            Outcome::Read
        }
        HistoryCommand::Stats { reply } => {
            let _ = reply.send(stats(connection));
            Outcome::Read
        }
        HistoryCommand::Meta { reply } => {
            let _ = reply.send(meta(connection));
            Outcome::Read
        }
        HistoryCommand::ExportBackup { reply } => {
            let _ = reply.send(backup::export_from(connection));
            Outcome::Read
        }
        HistoryCommand::ExportBackupSummary { reply } => {
            let _ = reply.send(backup::export_summary_from(connection));
            Outcome::Read
        }
    }
}

fn begin(connection: &mut Connection) -> Result<rusqlite::Transaction<'_>, StorageError> {
    Ok(connection.transaction_with_behavior(TransactionBehavior::Immediate)?)
}

fn insert_session(connection: &mut Connection, row: &TransferSession) -> Result<(), StorageError> {
    row.validate()?;
    let transaction = begin(connection)?;
    transaction.execute(
        "INSERT INTO transfer_sessions (session_id, peer_id, direction, generation, transport_tier, \
         terminal_state, total_files, saved_files, failed_files, created_at_ms, finished_at_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        row.to_values()?,
    )?;
    transaction.commit()?;
    Ok(())
}

fn finish_session(
    connection: &mut Connection,
    session_id: &str,
    terminal_state: TerminalState,
    saved_files: u64,
    failed_files: u64,
    finished_at_ms: u64,
) -> Result<bool, StorageError> {
    let transaction = begin(connection)?;
    let changed = transaction.execute(
        "UPDATE transfer_sessions SET terminal_state = ?2, saved_files = ?3, failed_files = ?4, \
         finished_at_ms = ?5 WHERE session_id = ?1",
        rusqlite::params![
            session_id,
            terminal_state.as_str(),
            wide(saved_files, "saved_files")?,
            wide(failed_files, "failed_files")?,
            wide(finished_at_ms, "finished_at_ms")?,
        ],
    )?;
    transaction.commit()?;
    Ok(changed == 1)
}

fn upsert_transfer_item(
    connection: &mut Connection,
    row: &TransferItem,
) -> Result<(), StorageError> {
    row.validate()?;
    let transaction = begin(connection)?;
    transaction.execute(
        "INSERT INTO transfer_items (session_id, file_index, rel_path, final_name, size_bytes, \
         blake3_root, item_state, error_code) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
         ON CONFLICT(session_id, file_index) DO UPDATE SET rel_path = excluded.rel_path, \
         final_name = excluded.final_name, size_bytes = excluded.size_bytes, \
         blake3_root = excluded.blake3_root, item_state = excluded.item_state, \
         error_code = excluded.error_code",
        row.to_values()?,
    )?;
    transaction.commit()?;
    Ok(())
}

fn insert_chat_message(
    connection: &mut Connection,
    row: &ChatMessage,
) -> Result<bool, StorageError> {
    row.validate()?;
    let transaction = begin(connection)?;
    let changed = transaction.execute(
        "INSERT INTO chat_messages (msg_id, peer_id, direction, path_tier, delivery_state, body, utc_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT(msg_id) DO NOTHING",
        row.to_values()?,
    )?;
    transaction.commit()?;
    Ok(changed == 1)
}

fn update_chat_delivery(
    connection: &mut Connection,
    msg_id: &str,
    delivery_state: ChatDeliveryState,
) -> Result<bool, StorageError> {
    let transaction = begin(connection)?;
    let changed = transaction.execute(
        "UPDATE chat_messages SET delivery_state = ?2 WHERE msg_id = ?1",
        rusqlite::params![msg_id, delivery_state.as_str()],
    )?;
    transaction.commit()?;
    Ok(changed == 1)
}

fn set_preferences(
    connection: &mut Connection,
    values: &[PreferenceValue],
) -> Result<(), StorageError> {
    let transaction = begin(connection)?;
    for value in values {
        value.validate()?;
        transaction.execute(
            "INSERT INTO app_preferences (key, value_json) VALUES (?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
            rusqlite::params![value.key().as_str(), value.to_json().to_string()],
        )?;
    }
    transaction.commit()?;
    Ok(())
}

fn upsert_peer_cache(
    connection: &mut Connection,
    row: &PeerCacheEntry,
) -> Result<(), StorageError> {
    row.validate()?;
    let transaction = begin(connection)?;
    transaction.execute(
        "INSERT INTO peers_cache (peer_id, display_name, last_seen_ms, last_tier) \
         VALUES (?1, ?2, ?3, ?4) ON CONFLICT(peer_id) DO UPDATE SET \
         display_name = excluded.display_name, last_seen_ms = excluded.last_seen_ms, \
         last_tier = excluded.last_tier",
        row.to_values()?,
    )?;
    transaction.commit()?;
    Ok(())
}

fn list_sessions(
    connection: &Connection,
    filter: &SessionFilter,
) -> Result<Vec<TransferSession>, StorageError> {
    Ok(collect(
        connection,
        &format!(
            "SELECT {SESSION_COLUMNS} FROM transfer_sessions WHERE (?1 IS NULL OR peer_id = ?1) \
             AND (?2 IS NULL OR created_at_ms < ?2 OR (?3 IS NOT NULL AND created_at_ms = ?2 AND session_id < ?3)) \
             ORDER BY created_at_ms DESC, session_id DESC LIMIT ?4"
        ),
        rusqlite::params![
            filter.peer_id,
            filter
                .before_created_ms
                .map(i64::try_from)
                .transpose()
                .map_err(|_| invalid_argument("before_created_ms"))?,
            filter.before_session_id,
            i64::from(filter.limit),
        ],
        TransferSession::from_row,
    )?)
}

fn get_session(
    connection: &Connection,
    session_id: &str,
) -> Result<Option<TransferSession>, StorageError> {
    let mut statement = connection.prepare(&format!(
        "SELECT {SESSION_COLUMNS} FROM transfer_sessions WHERE session_id = ?1"
    ))?;
    let mut rows = statement.query([session_id])?;
    match rows.next()? {
        Some(row) => Ok(Some(TransferSession::from_row(row)?)),
        None => Ok(None),
    }
}

fn list_transfer_items(
    connection: &Connection,
    session_id: &str,
) -> Result<Vec<TransferItem>, StorageError> {
    Ok(collect(
        connection,
        &format!(
            "SELECT {ITEM_COLUMNS} FROM transfer_items WHERE session_id = ?1 ORDER BY file_index ASC"
        ),
        [session_id],
        TransferItem::from_row,
    )?)
}

fn list_chat_messages(
    connection: &Connection,
    filter: &ChatFilter,
) -> Result<Vec<ChatMessage>, StorageError> {
    Ok(collect(
        connection,
        &format!(
            "SELECT {CHAT_COLUMNS} FROM chat_messages WHERE (?1 IS NULL OR peer_id = ?1) \
             AND (?2 IS NULL OR utc_ms < ?2 OR (?3 IS NOT NULL AND utc_ms = ?2 AND msg_id < ?3)) \
             ORDER BY utc_ms DESC, msg_id DESC LIMIT ?4"
        ),
        rusqlite::params![
            filter.peer_id,
            filter
                .before_utc_ms
                .map(i64::try_from)
                .transpose()
                .map_err(|_| invalid_argument("before_utc_ms"))?,
            filter.before_msg_id,
            i64::from(filter.limit),
        ],
        ChatMessage::from_row,
    )?)
}

fn get_preference(
    connection: &Connection,
    key: PreferenceKey,
) -> Result<Option<PreferenceValue>, StorageError> {
    match backup::stored_preference(connection, key)? {
        None => Ok(None),
        Some(json) => Ok(Some(PreferenceValue::parse(key, &json)?)),
    }
}

fn list_peer_cache(connection: &Connection) -> Result<Vec<PeerCacheEntry>, StorageError> {
    Ok(collect(
        connection,
        &format!(
            "SELECT {PEER_CACHE_COLUMNS} FROM peers_cache ORDER BY last_seen_ms DESC, peer_id ASC"
        ),
        [],
        PeerCacheEntry::from_row,
    )?)
}

fn upsert_known_peer(
    connection: &mut Connection,
    row: &PeerCacheUpsert,
) -> Result<(), StorageError> {
    row.validate()?;
    let has_display_name = row.display_name.is_some();
    let display_name = row
        .display_name
        .clone()
        .unwrap_or_else(|| fallback_display_name(&row.peer_id));
    let has_addrs = row.last_addrs.is_some();
    let last_addrs_json = match &row.last_addrs {
        Some(addrs) => serde_json::to_string(addrs)?,
        None => "[]".to_owned(),
    };
    let last_tier = row.last_tier.map(|tier| tier.as_str().to_owned());
    let last_tcp_port = row.last_tcp_port.map(i64::from);
    let last_seen_ms = wide(row.last_seen_ms, "last_seen_ms")?;
    let transaction = begin(connection)?;
    transaction.execute(
        "INSERT INTO peers_cache (peer_id, display_name, last_seen_ms, last_tier, alias, last_addrs_json, last_tcp_port) \
         VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6) \
         ON CONFLICT(peer_id) DO UPDATE SET \
         display_name = CASE WHEN ?7 THEN excluded.display_name ELSE peers_cache.display_name END, \
         last_seen_ms = MAX(peers_cache.last_seen_ms, excluded.last_seen_ms), \
         last_tier = COALESCE(excluded.last_tier, peers_cache.last_tier), \
         last_addrs_json = CASE WHEN ?8 THEN excluded.last_addrs_json ELSE peers_cache.last_addrs_json END, \
         last_tcp_port = COALESCE(excluded.last_tcp_port, peers_cache.last_tcp_port)",
        rusqlite::params![
            row.peer_id,
            display_name,
            last_seen_ms,
            last_tier,
            last_addrs_json,
            last_tcp_port,
            has_display_name,
            has_addrs,
        ],
    )?;
    transaction.commit()?;
    Ok(())
}

fn set_peer_alias(
    connection: &mut Connection,
    peer_id: &str,
    alias: Option<&str>,
    fallback_name: &str,
    now_ms: u64,
) -> Result<Option<String>, StorageError> {
    check_hex64(peer_id, "peer_id")?;
    let normalized = normalize_peer_alias(alias)?;
    let seen = wide(now_ms, "now_ms")?;
    let transaction = begin(connection)?;
    transaction.execute(
        "INSERT INTO peers_cache (peer_id, display_name, last_seen_ms, last_tier, alias, last_addrs_json, last_tcp_port) \
         VALUES (?1, ?2, ?3, NULL, ?4, '[]', NULL) \
         ON CONFLICT(peer_id) DO UPDATE SET alias = excluded.alias",
        rusqlite::params![peer_id, fallback_name, seen, normalized],
    )?;
    transaction.commit()?;
    Ok(normalized)
}

fn list_known_peer_cache(
    connection: &Connection,
    limit: u32,
) -> Result<Vec<PeerCacheRecord>, StorageError> {
    Ok(collect(
        connection,
        "SELECT peer_id, display_name, last_seen_ms, last_tier, alias, last_addrs_json, last_tcp_port \
         FROM peers_cache ORDER BY last_seen_ms DESC, peer_id ASC LIMIT ?1",
        [i64::from(limit)],
        |row| {
            let addrs_json: String = row.get(5)?;
            let last_addrs: Vec<String> = serde_json::from_str::<Vec<String>>(&addrs_json)
                .unwrap_or_default()
                .into_iter()
                .filter(|text| text.parse::<IpAddr>().is_ok_and(is_allowed_peer_last_addr))
                .take(MAX_PEER_LAST_ADDRS)
                .collect();
            let port_raw: Option<i64> = row.get(6)?;
            let last_tcp_port = port_raw
                .and_then(|value| u16::try_from(value).ok())
                .filter(|&port| port >= 1);
            Ok(PeerCacheRecord {
                peer_id: row.get(0)?,
                display_name: row.get(1)?,
                last_seen_ms: unwide(row.get(2)?, 2)?,
                last_tier: row.get(3)?,
                alias: row.get(4)?,
                last_addrs,
                last_tcp_port,
            })
        },
    )?)
}

fn stats(connection: &Connection) -> Result<HistoryStats, StorageError> {
    let counts: (i64, i64, i64, i64) = connection.query_row(
        "SELECT (SELECT COUNT(*) FROM transfer_sessions), (SELECT COUNT(*) FROM transfer_items), \
         (SELECT COUNT(*) FROM chat_messages), (SELECT COUNT(*) FROM peers_cache)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    Ok(HistoryStats {
        transfer_sessions: unwide(counts.0, 0)?,
        transfer_items: unwide(counts.1, 1)?,
        chat_messages: unwide(counts.2, 2)?,
        peer_cache_entries: unwide(counts.3, 3)?,
    })
}

/// 停机检查点：`PRAGMA wal_checkpoint(TRUNCATE)`；返回是否完成（`busy == 0`）。
fn checkpoint(connection: &Connection) -> bool {
    let mut completed = false;
    let outcome = connection.pragma(None, "wal_checkpoint", "TRUNCATE", |row| {
        let busy: i64 = row.get(0)?;
        completed = busy == 0;
        Ok(())
    });
    outcome.is_ok() && completed
}

fn meta(connection: &Connection) -> Result<HistoryMeta, StorageError> {
    let user_version = schema::read_user_version(connection)?;
    Ok(HistoryMeta {
        read_only: connection.is_readonly("main")?,
        user_version: u32::try_from(user_version).unwrap_or(u32::MAX),
        latest_version: LATEST_SCHEMA_VERSION,
        schema_migrations_max: schema::schema_migrations_summary(connection)?
            .map(|(_, max, _)| max),
        pragmas: schema::read_pragmas(connection)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_start_uses_one_transaction_even_when_port_write_fails() -> Result<(), StorageError> {
        let mut db = Connection::open_in_memory()?;
        for (_, ddl) in schema::MIGRATIONS {
            db.execute_batch(ddl)?;
        }
        db.execute_batch(
            "CREATE TRIGGER reject_port BEFORE INSERT ON app_preferences
              WHEN NEW.key = 'web_portal_port' BEGIN SELECT RAISE(ABORT, 'test error'); END;",
        )?;
        let values = [
            PreferenceValue::WebPortalEnabled(true),
            PreferenceValue::WebPortalPort(8444),
        ];
        assert!(set_preferences(&mut db, &values).is_err());
        assert_eq!(get_preference(&db, PreferenceKey::WebPortalEnabled)?, None);
        assert_eq!(get_preference(&db, PreferenceKey::WebPortalPort)?, None);
        Ok(())
    }
}
