// SPDX-License-Identifier: MIT OR Apache-2.0
//! Wave 2 只读分页查询与 B18 仅删索引行事务（`DEC-025` B4 / B18 / B16）。
//!
//! 严格复用 `v1`/`v2` 既有三表与 `peers_cache`，不新建表、不升 schema 版本；
//! 全部读写经历史库 FIFO 单写 Actor 串行执行；B18 删除**仅删 `transfer_items` 行**，
//! 严禁删父 `transfer_sessions` 行，严禁触碰任何磁盘文件。

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{Connection, TransactionBehavior};

use crate::error::{CorruptReason, StorageError, invalid_argument, unwide, wide};
use crate::model::{
    CHAT_COLUMNS, ChatMessage, ITEM_COLUMNS, SESSION_COLUMNS, SessionDirection, TerminalState,
    TransferItem, TransferSession, check_hex64, check_session_id, collect,
};

/// B4 `load_peer_timeline` 单页硬上限（`DEC-025`）。
pub const MAX_PEER_TIMELINE_LIMIT: u32 = 100;
/// B4 `list_recent_conversations` 单页硬上限（`DEC-025`）。
pub const MAX_RECENT_CONVERSATIONS_LIMIT: u32 = 50;
/// B18 `list_received_files` 单页硬上限（`DEC-025`）。
pub const MAX_RECEIVED_FILES_LIMIT: u32 = 100;
/// B18 `remove_received_records` 单批硬上限（`DEC-025`）。
pub const MAX_REMOVE_RECEIVED_RECORDS: usize = 100;
/// `last_preview` 最大字符数（Unicode 标量值）。
pub const MAX_CONVERSATION_PREVIEW_CHARS: usize = 80;
/// B18 检索关键词最大 UTF-8 字节数。
pub const MAX_RECEIVED_FILES_QUERY_BYTES: usize = 256;

/// B4 统一时间线游标种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineKind {
    /// 聊天消息。
    Chat,
    /// 传输会话。
    Transfer,
}

impl TimelineKind {
    /// 协议与 SQLite 字符串名。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Transfer => "transfer",
        }
    }

    /// 严格解析封闭枚举。
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "chat" => Some(Self::Chat),
            "transfer" => Some(Self::Transfer),
            _ => None,
        }
    }

    const fn rank(self) -> u8 {
        match self {
            Self::Transfer => 1,
            Self::Chat => 0,
        }
    }
}

/// B4 时间线条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerTimelineEntry {
    /// 聊天记录。
    Chat(ChatMessage),
    /// 传输会话及其现存条目。
    Transfer {
        /// 父会话行。
        session: TransferSession,
        /// 仍存在于 `transfer_items` 的条目（按 `file_index ASC`）。
        items: Vec<TransferItem>,
    },
}

impl PeerTimelineEntry {
    /// 归并排序时间戳。
    #[must_use]
    pub const fn timestamp_ms(&self) -> u64 {
        match self {
            Self::Chat(chat) => chat.utc_ms,
            Self::Transfer { session, .. } => session.created_at_ms,
        }
    }

    /// 归并排序种类。
    #[must_use]
    pub const fn kind(&self) -> TimelineKind {
        match self {
            Self::Chat(_) => TimelineKind::Chat,
            Self::Transfer { .. } => TimelineKind::Transfer,
        }
    }

    /// 归并稳定主键 ID。
    #[must_use]
    pub fn stable_id(&self) -> &str {
        match self {
            Self::Chat(chat) => &chat.msg_id,
            Self::Transfer { session, .. } => &session.session_id,
        }
    }
}

/// B4 `load_peer_timeline` 查询参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerTimelineQuery {
    /// 目标对端 64 位小写 hex。
    pub peer_id: String,
    /// 游标时间戳。
    pub before_ms: Option<u64>,
    /// 游标种类。
    pub before_kind: Option<TimelineKind>,
    /// 游标 ID（32-hex 或小写 UUID）。
    pub before_id: Option<String>,
    /// 页大小（`1..=100`）。
    pub limit: u32,
}

impl PeerTimelineQuery {
    /// 严格校验入参。
    pub fn validate(&self) -> Result<(), StorageError> {
        check_hex64(&self.peer_id, "peer_id")?;
        if self.limit == 0 || self.limit > MAX_PEER_TIMELINE_LIMIT {
            return Err(invalid_argument("limit"));
        }
        match (self.before_ms, self.before_kind, self.before_id.as_deref()) {
            (None, None, None) => Ok(()),
            (Some(ms), Some(kind), Some(id)) => {
                wide(ms, "before_ms")?;
                match kind {
                    TimelineKind::Transfer => check_session_id(id),
                    TimelineKind::Chat => check_lower_uuid(id, "before_id"),
                }
            }
            _ => Err(invalid_argument("cursor")),
        }
    }
}

/// B4 `load_peer_timeline` 返回页。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerTimelinePage {
    /// 倒序页条目。
    pub items: Vec<PeerTimelineEntry>,
    /// 是否仍有更早记录。
    pub has_more: bool,
}

/// B4 最近会话摘要行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentConversationRecord {
    /// 对端 64-hex ID。
    pub peer_id: String,
    /// 最近活动时间戳。
    pub last_activity_ms: u64,
    /// 最近活动种类。
    pub last_kind: TimelineKind,
    /// 脱敏预览文本（无装饰分隔符、无内部枚举、无路径）。
    pub last_preview: String,
    /// 本端内存 `last_viewed_ms` 之后的入站聊天条数。
    pub unread_count: u64,
}

/// B4 最近会话列表结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentConversationsPage {
    /// 排序后的最近会话。
    pub conversations: Vec<RecentConversationRecord>,
    /// 是否超过 `limit` 被截断。
    pub truncated: bool,
}

/// B18 虚拟文件分类（7 值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceivedFileCategory {
    /// 全部（仅用于筛选入参）。
    All,
    /// 文档。
    Document,
    /// 图片。
    Image,
    /// 音视频。
    AudioVideo,
    /// 压缩包。
    Archive,
    /// 文件夹。
    Folder,
    /// 其他。
    Other,
}

impl ReceivedFileCategory {
    /// 字符串名。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Document => "document",
            Self::Image => "image",
            Self::AudioVideo => "audio_video",
            Self::Archive => "archive",
            Self::Folder => "folder",
            Self::Other => "other",
        }
    }

    /// 严格解析。
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "all" => Some(Self::All),
            "document" => Some(Self::Document),
            "image" => Some(Self::Image),
            "audio_video" => Some(Self::AudioVideo),
            "archive" => Some(Self::Archive),
            "folder" => Some(Self::Folder),
            "other" => Some(Self::Other),
            _ => None,
        }
    }
}

/// B18 来源筛选（3 值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceivedFileSource {
    /// 全部来源。
    All,
    /// 指定 P2P 设备。
    Peer,
    /// 手机网页上传。
    WebPortal,
}

impl ReceivedFileSource {
    /// 严格解析。
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "all" => Some(Self::All),
            "peer" => Some(Self::Peer),
            "web_portal" => Some(Self::WebPortal),
            _ => None,
        }
    }
}

/// B18 排序方式（3 值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceivedFileSort {
    /// 保存时间降序。
    TimeDesc,
    /// 体积降序。
    SizeDesc,
    /// 文件名升序（小写折叠后原串破并列）。
    NameAsc,
}

impl ReceivedFileSort {
    /// 严格解析。
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "time_desc" => Some(Self::TimeDesc),
            "size_desc" => Some(Self::SizeDesc),
            "name_asc" => Some(Self::NameAsc),
            _ => None,
        }
    }
}

/// B18 原始已收文件记录（含父会话方向与 `peers_cache` 展示名，不含绝对路径）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedFileRow {
    /// 稳定项 ID：`<session_id>:<file_index>`。
    pub item_id: String,
    /// 父会话 ID（32-hex）。
    pub session_id: String,
    /// 文件索引。
    pub file_index: u32,
    /// 展示文件名（`final_name` 优先，回退 `rel_path` 末段）。
    pub file_name: String,
    /// 相对路径（脱敏）。
    pub rel_path: String,
    /// 会话方向（仅 `recv` / `web_recv`）。
    pub direction: SessionDirection,
    /// 避让后落盘单段文件名（若有）。
    pub final_name: Option<String>,
    /// 来源对端 64-hex（`web_recv` 为 `None`）。
    pub peer_id: Option<String>,
    /// 展示来源名（`web_portal` 恒 `"手机网页上传"`；P2P 绝不回退为 `"手机网页上传"`）。
    pub source_label: String,
    /// 具体分类（非 `All`）。
    pub category: ReceivedFileCategory,
    /// 文件大小（字节）。
    pub size_bytes: u64,
    /// 保存时刻（`finished_at_ms.unwrap_or(created_at_ms)`）。
    pub saved_at_ms: u64,
}

/// B18 查询过滤条件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedFilesQuery {
    /// 关键词（匹配文件名、相对路径或来源展示名）。
    pub query: Option<String>,
    /// 分类筛选。
    pub category: ReceivedFileCategory,
    /// 来源筛选。
    pub source: ReceivedFileSource,
    /// 当 `source == Peer` 时必填。
    pub peer_id: Option<String>,
    /// 排序。
    pub sort: ReceivedFileSort,
    /// 分页游标排序键。
    pub before_sort_key: Option<String>,
    /// 分页游标项 ID（`<session_id>:<file_index>`）。
    pub before_item_id: Option<String>,
    /// 页大小（`1..=100`）。
    pub limit: u32,
}

fn parse_decimal_u64(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if text.len() > 1 && text.starts_with('0') {
        return None;
    }
    text.parse::<u64>().ok()
}

fn corrupt_row() -> StorageError {
    StorageError::HistoryStoreCorrupt {
        reason: CorruptReason::SqliteCorrupt,
    }
}

impl ReceivedFilesQuery {
    /// 严格校验入参。
    pub fn validate(&self) -> Result<(), StorageError> {
        if self.limit == 0 || self.limit > MAX_RECEIVED_FILES_LIMIT {
            return Err(invalid_argument("limit"));
        }
        if let Some(q) = &self.query
            && (q.len() > MAX_RECEIVED_FILES_QUERY_BYTES || q.contains('\0'))
        {
            return Err(invalid_argument("query"));
        }
        match self.source {
            ReceivedFileSource::All => {
                if self.peer_id.is_some() {
                    return Err(invalid_argument("peer_id"));
                }
            }
            ReceivedFileSource::Peer => {
                let peer_id = self
                    .peer_id
                    .as_deref()
                    .ok_or_else(|| invalid_argument("peer_id"))?;
                check_hex64(peer_id, "peer_id")?;
            }
            ReceivedFileSource::WebPortal => {
                if self.peer_id.is_some() {
                    return Err(invalid_argument("peer_id"));
                }
            }
        }
        match (&self.before_sort_key, &self.before_item_id) {
            (None, None) => Ok(()),
            (Some(key), Some(item_id)) => {
                parse_item_id(item_id)?;
                match self.sort {
                    ReceivedFileSort::TimeDesc | ReceivedFileSort::SizeDesc => {
                        if parse_decimal_u64(key).is_none() {
                            return Err(invalid_argument("before_sort_key"));
                        }
                    }
                    ReceivedFileSort::NameAsc => {
                        if key.is_empty() || key.contains('\0') {
                            return Err(invalid_argument("before_sort_key"));
                        }
                    }
                }
                Ok(())
            }
            _ => Err(invalid_argument("cursor")),
        }
    }
}

/// B18 查询页结果（存在性校验由上层在接收目录边界内只读补齐）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedFilesPageRows {
    /// 当页行。
    pub items: Vec<ReceivedFileRow>,
    /// 是否仍有更多匹配行。
    pub has_more: bool,
    /// 下一页游标排序键。
    pub next_before_sort_key: Option<String>,
    /// 下一页游标项 ID。
    pub next_before_item_id: Option<String>,
    /// 过滤后总匹配数。
    pub total_matched: u64,
}

/// B18 仅删记录回执。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveRecordsResult {
    /// 已从 `transfer_items` 移除的 `<session_id>:<file_index>`。
    pub removed_item_ids: Vec<String>,
    /// 跳过（不存在、非 `saved`、非接收方向或权限异常）的项 ID。
    pub skipped_item_ids: Vec<String>,
}

/// 校验 `<32位小写hex>:<u32>` 项 ID。
pub fn parse_item_id(text: &str) -> Result<(String, u32), StorageError> {
    let (session_id, idx_raw) = text
        .split_once(':')
        .ok_or_else(|| invalid_argument("item_id"))?;
    check_session_id(session_id)?;
    if idx_raw.is_empty() || !idx_raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid_argument("item_id"));
    }
    if idx_raw.len() > 1 && idx_raw.starts_with('0') {
        return Err(invalid_argument("item_id"));
    }
    let file_index = idx_raw
        .parse::<u32>()
        .map_err(|_| invalid_argument("item_id"))?;
    Ok((session_id.to_owned(), file_index))
}

/// 校验小写带连字符 UUID（`8-4-4-4-12`）。
pub fn check_lower_uuid(text: &str, field: &'static str) -> Result<(), StorageError> {
    let bytes = text.as_bytes();
    if bytes.len() != 36 {
        return Err(invalid_argument(field));
    }
    for (i, &b) in bytes.iter().enumerate() {
        let is_dash = i == 8 || i == 13 || i == 18 || i == 23;
        if is_dash {
            if b != b'-' {
                return Err(invalid_argument(field));
            }
        } else if !matches!(b, b'0'..=b'9' | b'a'..=b'f') {
            return Err(invalid_argument(field));
        }
    }
    Ok(())
}

/// 按冻结 `04` §2 v1.3 扩展名映射判定文件分类。
#[must_use]
pub fn classify_file_category(file_name: &str, size_bytes: u64) -> ReceivedFileCategory {
    let trimmed = file_name.trim_end_matches(['/', '\\']);
    let base = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let ext = base
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .filter(|e| !e.is_empty());
    match ext.as_deref() {
        Some("pdf" | "doc" | "docx" | "txt" | "md" | "xls" | "xlsx" | "ppt" | "pptx" | "csv") => {
            ReceivedFileCategory::Document
        }
        Some("jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "svg" | "heic") => {
            ReceivedFileCategory::Image
        }
        Some("mp4" | "mkv" | "mov" | "avi" | "mp3" | "flac" | "wav" | "ogg" | "m4a") => {
            ReceivedFileCategory::AudioVideo
        }
        Some("zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" | "zst") => {
            ReceivedFileCategory::Archive
        }
        None if size_bytes == 0 => ReceivedFileCategory::Folder,
        _ => ReceivedFileCategory::Other,
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for ch in text.chars().take(max_chars) {
        if ch.is_control() {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
}

fn transfer_preview_summary(direction: SessionDirection, terminal: TerminalState) -> String {
    let action = match direction {
        SessionDirection::Send => "发送文件",
        SessionDirection::Recv => "接收文件",
        SessionDirection::WebRecv => "手机网页上传",
    };
    let status = match terminal {
        TerminalState::PeerSaved => "对方已完整保存",
        TerminalState::Cancelled => "已取消",
        TerminalState::Rejected => "已拒绝",
        TerminalState::Failed => "失败",
    };
    let saved_status =
        if direction == SessionDirection::Recv && terminal == TerminalState::PeerSaved {
            "已完整保存"
        } else {
            status
        };
    format!("{action}（{saved_status}）")
}

pub(crate) fn list_peer_timeline(
    connection: &Connection,
    query: &PeerTimelineQuery,
) -> Result<PeerTimelinePage, StorageError> {
    query.validate()?;
    let fetch_limit = i64::from(query.limit.saturating_add(1));

    let sessions = match (
        query.before_ms,
        query.before_kind,
        query.before_id.as_deref(),
    ) {
        (Some(before_ms), Some(before_kind), Some(before_id)) => {
            let ms = wide(before_ms, "before_ms")?;
            if before_kind == TimelineKind::Transfer {
                collect(
                    connection,
                    &format!(
                        "SELECT {SESSION_COLUMNS} FROM transfer_sessions \
                         WHERE peer_id = ?1 AND (created_at_ms < ?2 OR (created_at_ms = ?2 AND session_id < ?3)) \
                         ORDER BY created_at_ms DESC, session_id DESC LIMIT ?4"
                    ),
                    rusqlite::params![query.peer_id, ms, before_id, fetch_limit],
                    TransferSession::from_row,
                )?
            } else {
                // Before cursor is (ms, chat=0, id): any transfer (rank=1) strictly earlier than ms qualifies.
                collect(
                    connection,
                    &format!(
                        "SELECT {SESSION_COLUMNS} FROM transfer_sessions \
                         WHERE peer_id = ?1 AND created_at_ms < ?2 \
                         ORDER BY created_at_ms DESC, session_id DESC LIMIT ?3"
                    ),
                    rusqlite::params![query.peer_id, ms, fetch_limit],
                    TransferSession::from_row,
                )?
            }
        }
        _ => collect(
            connection,
            &format!(
                "SELECT {SESSION_COLUMNS} FROM transfer_sessions \
                 WHERE peer_id = ?1 ORDER BY created_at_ms DESC, session_id DESC LIMIT ?2"
            ),
            rusqlite::params![query.peer_id, fetch_limit],
            TransferSession::from_row,
        )?,
    };

    let chats = match (
        query.before_ms,
        query.before_kind,
        query.before_id.as_deref(),
    ) {
        (Some(before_ms), Some(before_kind), Some(before_id)) => {
            let ms = wide(before_ms, "before_ms")?;
            if before_kind == TimelineKind::Chat {
                collect(
                    connection,
                    &format!(
                        "SELECT {CHAT_COLUMNS} FROM chat_messages \
                         WHERE peer_id = ?1 AND (utc_ms < ?2 OR (utc_ms = ?2 AND msg_id < ?3)) \
                         ORDER BY utc_ms DESC, msg_id DESC LIMIT ?4"
                    ),
                    rusqlite::params![query.peer_id, ms, before_id, fetch_limit],
                    ChatMessage::from_row,
                )?
            } else {
                // Before cursor is (ms, transfer=1, id): any chat (rank=0) with utc_ms <= ms is strictly earlier.
                collect(
                    connection,
                    &format!(
                        "SELECT {CHAT_COLUMNS} FROM chat_messages \
                         WHERE peer_id = ?1 AND utc_ms <= ?2 \
                         ORDER BY utc_ms DESC, msg_id DESC LIMIT ?3"
                    ),
                    rusqlite::params![query.peer_id, ms, fetch_limit],
                    ChatMessage::from_row,
                )?
            }
        }
        _ => collect(
            connection,
            &format!(
                "SELECT {CHAT_COLUMNS} FROM chat_messages \
                 WHERE peer_id = ?1 ORDER BY utc_ms DESC, msg_id DESC LIMIT ?2"
            ),
            rusqlite::params![query.peer_id, fetch_limit],
            ChatMessage::from_row,
        )?,
    };

    let mut merged: Vec<PeerTimelineEntry> =
        Vec::with_capacity(sessions.len().saturating_add(chats.len()));
    for session in sessions {
        merged.push(PeerTimelineEntry::Transfer {
            session,
            items: Vec::new(),
        });
    }
    for chat in chats {
        merged.push(PeerTimelineEntry::Chat(chat));
    }
    merged.sort_by(|a, b| {
        b.timestamp_ms()
            .cmp(&a.timestamp_ms())
            .then_with(|| b.kind().rank().cmp(&a.kind().rank()))
            .then_with(|| b.stable_id().cmp(a.stable_id()))
    });

    let limit = usize::try_from(query.limit).unwrap_or(MAX_PEER_TIMELINE_LIMIT as usize);
    let has_more = merged.len() > limit;
    merged.truncate(limit);

    for entry in &mut merged {
        if let PeerTimelineEntry::Transfer { session, items } = entry {
            *items = collect(
                connection,
                &format!(
                    "SELECT {ITEM_COLUMNS} FROM transfer_items WHERE session_id = ?1 ORDER BY file_index ASC"
                ),
                [&session.session_id],
                TransferItem::from_row,
            )?;
        }
    }

    Ok(PeerTimelinePage {
        items: merged,
        has_more,
    })
}

pub(crate) fn list_recent_conversations(
    connection: &Connection,
    limit: u32,
    last_viewed: &HashMap<String, u64>,
) -> Result<RecentConversationsPage, StorageError> {
    if limit == 0 || limit > MAX_RECENT_CONVERSATIONS_LIMIT {
        return Err(invalid_argument("limit"));
    }

    let mut map: BTreeMap<String, (u64, TimelineKind, String, String)> = BTreeMap::new();

    // Latest chat per peer
    let latest_chats: Vec<(String, i64, String, String)> = collect(
        connection,
        "SELECT c.peer_id, c.utc_ms, c.msg_id, c.body FROM chat_messages c \
         INNER JOIN (SELECT peer_id, MAX(utc_ms) AS max_ts FROM chat_messages GROUP BY peer_id) m \
         ON c.peer_id = m.peer_id AND c.utc_ms = m.max_ts \
         ORDER BY c.utc_ms DESC, c.msg_id DESC",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    for (peer_id, ts_raw, msg_id, body) in latest_chats {
        let ts = unwide(ts_raw, 1)?;
        let replace = map
            .get(&peer_id)
            .is_none_or(|(prev_ts, prev_k, prev_id, _)| {
                (ts, TimelineKind::Chat.rank(), msg_id.as_str())
                    > (*prev_ts, prev_k.rank(), prev_id.as_str())
            });
        if replace {
            map.insert(
                peer_id,
                (
                    ts,
                    TimelineKind::Chat,
                    msg_id,
                    truncate_chars(&body, MAX_CONVERSATION_PREVIEW_CHARS),
                ),
            );
        }
    }

    // Latest transfer session per peer (excluding web_recv where peer_id IS NULL)
    let latest_sessions: Vec<(String, i64, String, String, String)> = collect(
        connection,
        "SELECT s.peer_id, s.created_at_ms, s.session_id, s.direction, s.terminal_state \
         FROM transfer_sessions s \
         INNER JOIN (SELECT peer_id, MAX(created_at_ms) AS max_ts FROM transfer_sessions \
                     WHERE peer_id IS NOT NULL GROUP BY peer_id) m \
         ON s.peer_id = m.peer_id AND s.created_at_ms = m.max_ts \
         WHERE s.peer_id IS NOT NULL \
         ORDER BY s.created_at_ms DESC, s.session_id DESC",
        [],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        },
    )?;
    for (peer_id, ts_raw, session_id, dir_raw, term_raw) in latest_sessions {
        let ts = unwide(ts_raw, 1)?;
        let direction = SessionDirection::parse(&dir_raw).ok_or_else(corrupt_row)?;
        let terminal = TerminalState::parse(&term_raw).ok_or_else(corrupt_row)?;
        let replace = map
            .get(&peer_id)
            .is_none_or(|(prev_ts, prev_k, prev_id, _)| {
                (ts, TimelineKind::Transfer.rank(), session_id.as_str())
                    > (*prev_ts, prev_k.rank(), prev_id.as_str())
            });
        if replace {
            map.insert(
                peer_id,
                (
                    ts,
                    TimelineKind::Transfer,
                    session_id,
                    transfer_preview_summary(direction, terminal),
                ),
            );
        }
    }

    let mut items: Vec<RecentConversationRecord> = Vec::with_capacity(map.len());
    for (peer_id, (last_activity_ms, last_kind, _, last_preview)) in map {
        let viewed_ms = last_viewed.get(&peer_id).copied().unwrap_or(0);
        let viewed_i64 = i64::try_from(viewed_ms).unwrap_or(i64::MAX);
        let unread_raw: i64 = connection.query_row(
            "SELECT COUNT(*) FROM chat_messages WHERE peer_id = ?1 AND direction = 'recv' AND utc_ms > ?2",
            rusqlite::params![peer_id, viewed_i64],
            |row| row.get(0),
        )?;
        items.push(RecentConversationRecord {
            peer_id,
            last_activity_ms,
            last_kind,
            last_preview,
            unread_count: unwide(unread_raw, 0)?,
        });
    }

    items.sort_by(|a, b| {
        b.last_activity_ms
            .cmp(&a.last_activity_ms)
            .then_with(|| a.peer_id.cmp(&b.peer_id))
    });
    let cap = usize::try_from(limit).unwrap_or(MAX_RECENT_CONVERSATIONS_LIMIT as usize);
    let truncated = items.len() > cap;
    items.truncate(cap);
    Ok(RecentConversationsPage {
        conversations: items,
        truncated,
    })
}

fn format_source_label(
    direction: SessionDirection,
    peer_id: Option<&str>,
    alias: Option<&str>,
    display_name: Option<&str>,
) -> String {
    if direction == SessionDirection::WebRecv {
        return "手机网页上传".to_owned();
    }
    if let Some(a) = alias.map(str::trim).filter(|s| !s.is_empty()) {
        return a.to_owned();
    }
    if let Some(d) = display_name.map(str::trim).filter(|s| !s.is_empty()) {
        return d.to_owned();
    }
    let prefix: String = peer_id.unwrap_or("").chars().take(8).collect();
    format!("peer:{prefix}")
}

fn sort_key_for(row: &ReceivedFileRow, sort: ReceivedFileSort) -> String {
    match sort {
        ReceivedFileSort::TimeDesc => row.saved_at_ms.to_string(),
        ReceivedFileSort::SizeDesc => row.size_bytes.to_string(),
        ReceivedFileSort::NameAsc => row.file_name.clone(),
    }
}

pub(crate) fn list_all_received_file_rows(
    connection: &Connection,
) -> Result<Vec<ReceivedFileRow>, StorageError> {
    // Only the explicit whole-library cleanup needs the full set.
    let mut rows = Vec::new();
    scan_received_files(connection, |row| rows.push(row))?;
    Ok(rows)
}

fn scan_received_files(
    connection: &Connection,
    mut visit: impl FnMut(ReceivedFileRow),
) -> Result<(), StorageError> {
    fn to_u64(v: i64, col: usize) -> rusqlite::Result<u64> {
        u64::try_from(v).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(col, v))
    }
    let mut stmt = connection.prepare(
        "SELECT i.session_id, i.file_index, i.rel_path, i.final_name, i.size_bytes, \
                s.direction, s.peer_id, s.created_at_ms, s.finished_at_ms, \
                p.alias, p.display_name, i.blake3_root IS NOT NULL \
         FROM transfer_items i \
         INNER JOIN transfer_sessions s ON i.session_id = s.session_id \
         LEFT JOIN peers_cache p ON s.peer_id = p.peer_id \
         WHERE s.direction IN ('recv', 'web_recv') \
           AND i.item_state = 'saved' \
           AND s.terminal_state = 'PeerSaved'",
    )?;
    let rows = stmt.query_map([], |row| {
        let session_id: String = row.get(0)?;
        let idx_raw: i64 = row.get(1)?;
        let file_index = u32::try_from(idx_raw)
            .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(1, idx_raw))?;
        let rel_path: String = row.get(2)?;
        let final_name: Option<String> = row.get(3)?;
        let size_bytes = to_u64(row.get(4)?, 4)?;
        let dir_raw: String = row.get(5)?;
        let direction = SessionDirection::parse(&dir_raw).ok_or_else(|| {
            rusqlite::Error::InvalidColumnType(5, dir_raw, rusqlite::types::Type::Text)
        })?;
        let peer_id: Option<String> = row.get(6)?;
        let created_at_ms = to_u64(row.get(7)?, 7)?;
        let finished_raw: Option<i64> = row.get(8)?;
        let finished_at_ms = finished_raw.map(|v| to_u64(v, 8)).transpose()?;
        let alias: Option<String> = row.get(9)?;
        let display_name: Option<String> = row.get(10)?;

        let file_name = final_name
            .clone()
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| {
                rel_path
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(&rel_path)
                    .to_owned()
            });
        // 文件名只能区分文件子类。入库类型优先，避免把带点的目录当文件、把空文件当目录。
        let category = if crate::model::received_directory(direction, size_bytes, row.get(11)?) {
            ReceivedFileCategory::Folder
        } else {
            match classify_file_category(&file_name, size_bytes) {
                ReceivedFileCategory::Folder => ReceivedFileCategory::Other,
                category => category,
            }
        };
        let source_label = format_source_label(
            direction,
            peer_id.as_deref(),
            alias.as_deref(),
            display_name.as_deref(),
        );
        Ok(ReceivedFileRow {
            item_id: format!("{session_id}:{file_index}"),
            session_id,
            file_index,
            file_name,
            rel_path,
            direction,
            final_name,
            peer_id,
            source_label,
            category,
            size_bytes,
            saved_at_ms: finished_at_ms.unwrap_or(created_at_ms),
        })
    })?;
    for row in rows {
        visit(row?);
    }
    Ok(())
}

// Preserve the same Unicode case-folding, exact-case and item-id tie breaks for
// the cursor and the page. Numeric order is descending, even for tied values.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum ReceivedOrder {
    Descending(Reverse<u64>),
    Name(String, String),
}

impl ReceivedOrder {
    fn name(name: &str) -> Self {
        Self::Name(name.to_lowercase(), name.to_owned())
    }
}

pub(crate) fn list_received_files(
    connection: &Connection,
    query: &ReceivedFilesQuery,
) -> Result<ReceivedFilesPageRows, StorageError> {
    query.validate()?;
    let needle = query
        .query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);

    let cursor = match (&query.before_sort_key, &query.before_item_id) {
        (Some(key), Some(id)) => {
            let order = match query.sort {
                ReceivedFileSort::TimeDesc | ReceivedFileSort::SizeDesc => {
                    let value = parse_decimal_u64(key)
                        .ok_or_else(|| invalid_argument("before_sort_key"))?;
                    ReceivedOrder::Descending(Reverse(value))
                }
                ReceivedFileSort::NameAsc => ReceivedOrder::name(key),
            };
            Some((order, id.clone()))
        }
        _ => None,
    };
    // Count all matches, including earlier pages, but keep at most limit rows.
    // SQLite's built-in lower() is ASCII-only, so fold Unicode in this streaming pass.
    let cap = query.limit as usize;
    let mut page = BTreeMap::new();
    let mut total_matched = 0_u64;
    let mut has_more = false;
    scan_received_files(connection, |row| {
        let matches_source = match query.source {
            ReceivedFileSource::All => true,
            ReceivedFileSource::Peer => {
                row.direction == SessionDirection::Recv
                    && row.peer_id.as_deref() == query.peer_id.as_deref()
            }
            ReceivedFileSource::WebPortal => row.direction == SessionDirection::WebRecv,
        };
        if !matches_source
            || (query.category != ReceivedFileCategory::All && row.category != query.category)
            || needle.as_deref().is_some_and(|q| {
                !row.file_name.to_lowercase().contains(q)
                    && !row.rel_path.to_lowercase().contains(q)
                    && !row.source_label.to_lowercase().contains(q)
            })
        {
            return;
        }
        total_matched += 1;
        let order = match query.sort {
            ReceivedFileSort::TimeDesc => ReceivedOrder::Descending(Reverse(row.saved_at_ms)),
            ReceivedFileSort::SizeDesc => ReceivedOrder::Descending(Reverse(row.size_bytes)),
            ReceivedFileSort::NameAsc => ReceivedOrder::name(&row.file_name),
        };
        let key = (order, row.item_id.clone());
        if cursor.as_ref().is_some_and(|after| &key <= after) {
            return;
        }
        if page.len() == cap {
            has_more = true;
            if page.last_key_value().is_some_and(|(last, _)| &key >= last) {
                return;
            }
            page.pop_last();
        }
        page.insert(key, row);
    })?;
    let rows: Vec<_> = page.into_values().collect();
    let (next_before_sort_key, next_before_item_id) = if has_more {
        match rows.last() {
            Some(last) => (
                Some(sort_key_for(last, query.sort)),
                Some(last.item_id.clone()),
            ),
            None => (None, None),
        }
    } else {
        (None, None)
    };
    Ok(ReceivedFilesPageRows {
        items: rows,
        has_more,
        next_before_sort_key,
        next_before_item_id,
        total_matched,
    })
}

/// B18 仅硬删 `transfer_items` 已保存的接收记录行；严禁删父 `transfer_sessions`，严禁触碰磁盘。
pub(crate) fn remove_received_records(
    connection: &mut Connection,
    item_ids: &[String],
) -> Result<RemoveRecordsResult, StorageError> {
    if item_ids.is_empty() || item_ids.len() > MAX_REMOVE_RECEIVED_RECORDS {
        return Err(invalid_argument("item_ids"));
    }
    let mut parsed = Vec::with_capacity(item_ids.len());
    let mut seen = HashSet::new();
    for raw in item_ids {
        let (session_id, file_index) = parse_item_id(raw)?;
        if seen.insert((session_id.clone(), file_index)) {
            parsed.push((raw.clone(), session_id, file_index));
        }
    }

    let mut removed_item_ids = Vec::new();
    let mut skipped_item_ids = Vec::new();
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for (raw, session_id, file_index) in parsed {
        let changed = transaction.execute(
            "DELETE FROM transfer_items \
             WHERE session_id = ?1 AND file_index = ?2 AND item_state = 'saved' \
               AND EXISTS (SELECT 1 FROM transfer_sessions s \
                           WHERE s.session_id = transfer_items.session_id \
                             AND s.direction IN ('recv', 'web_recv'))",
            rusqlite::params![session_id, i64::from(file_index)],
        )?;
        if changed > 0 {
            removed_item_ids.push(raw);
        } else {
            skipped_item_ids.push(raw);
        }
    }
    transaction.commit()?;
    Ok(RemoveRecordsResult {
        removed_item_ids,
        skipped_item_ids,
    })
}

/// B16 / DEC-028a：`USING` 合并两个同名主键，保持 `ITEM_COLUMNS` 的列序不变。
pub(crate) fn get_received_item_for_reveal(
    connection: &Connection,
    session_id: &str,
    file_index: u32,
) -> Result<Option<(SessionDirection, TerminalState, TransferItem)>, StorageError> {
    check_session_id(session_id)?;
    let mut items = collect(
        connection,
        &format!(
            "SELECT {ITEM_COLUMNS}, direction, terminal_state
             FROM transfer_items JOIN transfer_sessions USING (session_id)
             WHERE session_id = ?1 AND file_index = ?2"
        ),
        rusqlite::params![session_id, i64::from(file_index)],
        |row| {
            Ok((
                row.get("direction")?,
                row.get("terminal_state")?,
                TransferItem::from_row(row)?,
            ))
        },
    )?;
    Ok(items.pop())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn received_pages_match_reference_order_with_ties_and_unicode() -> Result<(), StorageError> {
        let db = Connection::open_in_memory()?;
        for (_, ddl) in crate::schema::MIGRATIONS {
            db.execute_batch(ddl)?;
        }
        db.execute_batch(
            "INSERT INTO transfer_sessions VALUES
                ('11111111111111111111111111111111', NULL, 'web_recv', 1, 'WebPortal',
                 'PeerSaved', 513, 513, 0, 123, 456);
             WITH RECURSIVE files(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM files WHERE n<512)
             INSERT INTO transfer_items(session_id, file_index, rel_path, size_bytes, item_state)
             SELECT '11111111111111111111111111111111', n,
                 CASE n%4 WHEN 0 THEN 'É.txt' WHEN 1 THEN 'é.txt'
                          WHEN 2 THEN 'é小.txt' ELSE 'skipped.txt' END,
                 n%11, 'saved' FROM files;",
        )?;
        let mut expected = list_all_received_file_rows(&db)?;
        expected.retain(|r| r.file_name != "skipped.txt");
        assert_eq!(expected.len(), 385);
        for sort in [
            ReceivedFileSort::TimeDesc,
            ReceivedFileSort::SizeDesc,
            ReceivedFileSort::NameAsc,
        ] {
            expected.sort_by(|a, b| {
                match sort {
                    ReceivedFileSort::TimeDesc => b.saved_at_ms.cmp(&a.saved_at_ms),
                    ReceivedFileSort::SizeDesc => b.size_bytes.cmp(&a.size_bytes),
                    ReceivedFileSort::NameAsc => a
                        .file_name
                        .to_lowercase()
                        .cmp(&b.file_name.to_lowercase())
                        .then_with(|| a.file_name.cmp(&b.file_name)),
                }
                .then_with(|| a.item_id.cmp(&b.item_id))
            });
            let mut query = ReceivedFilesQuery {
                query: Some("É".to_owned()),
                category: ReceivedFileCategory::All,
                source: ReceivedFileSource::WebPortal,
                peer_id: None,
                sort,
                before_sort_key: None,
                before_item_id: None,
                limit: 37,
            };
            let mut seen = 0;
            for chunk in expected.chunks(37) {
                let page = list_received_files(&db, &query)?;
                seen += page.items.len();
                assert_eq!(page.total_matched, 385);
                assert_eq!(page.items, chunk);
                assert_eq!(page.has_more, seen < expected.len());
                query.before_sort_key = page.next_before_sort_key;
                query.before_item_id = page.next_before_item_id;
            }
            assert_eq!(seen, expected.len());
            assert_eq!(query.before_item_id, None);
        }
        Ok(())
    }
}
