// SPDX-License-Identifier: MIT OR Apache-2.0
//! 历史库行模型：`03` §3.2 DDL 的 Rust 映射、字段级校验与 JSON 编码口径。
//!
//! 口径（`03` §3.1）：`session_id` 32 位小写 hex、`peer_id` / `blake3_root` 64 位小写 hex；
//! `u64` 一律以 `i64::try_from` 校验后存 `INTEGER`；JSON 中 `u64` 一律为十进制字符串（`DEC-021`）。
//! 备份导入与导出共用本文件的 serde 模型（`deny_unknown_fields`）。
//!
//! 物理隔离铁律（`03` §2）：本文件的任何结构都不含私钥、PIN/Token 或信任锚点字段，历史库中
//! 也没有可承载它们的列——业务备份「零秘密」由类型构造保证。

use std::fmt;

use rusqlite::Connection;
use rusqlite::Row;
use rusqlite::types::Value;
use serde::de::{Unexpected, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use crate::error::{StorageError, invalid_argument, unwide, wide};
use crate::string_enum::string_enum;
use crate::util::{
    is_canonical_error_code, is_lower_hex, is_lower_uuid, is_safe_file_name, is_safe_relative_path,
    parse_decimal_u64,
};

/// `rel_path` 的字节上限。
pub const MAX_REL_PATH_BYTES: usize = 4096;
/// `final_name` 的字节上限。
pub const MAX_FILE_NAME_BYTES: usize = 1024;
/// 聊天正文的字节上限。
pub const MAX_CHAT_BODY_BYTES: usize = 65_536;
/// `peers_cache.display_name` 的字节上限。
pub const MAX_DISPLAY_NAME_BYTES: usize = 256;
/// 列表查询 `limit` 上限。
pub const MAX_LIST_LIMIT: u32 = 10_000;
/// 列表查询默认 `limit`。
pub const DEFAULT_LIST_LIMIT: u32 = 100;

string_enum! {
    /// 传输会话方向（`transfer_sessions.direction`）。
    pub enum SessionDirection {
        /// 本机发送。
        Send = "send",
        /// 本机接收。
        Recv = "recv",
        /// 经 Web 门户接收（此时 `peer_id` 为 NULL）。
        WebRecv = "web_recv",
    }
}

string_enum! {
    /// 传输会话实际使用的路径层（`transfer_sessions.transport_tier`）。
    pub enum TransportTier {
        /// 直连。
        Direct = "Tier0Direct",
        /// 打洞。
        HolePunch = "Tier1HolePunch",
        /// 对等中继。
        PeerRelay = "Tier2PeerRelay",
        /// 服务器中继。
        ServerRelay = "Tier3ServerRelay",
        /// Web 门户。
        WebPortal = "WebPortal",
    }
}

string_enum! {
    /// 会话终态（`transfer_sessions.terminal_state`；`DEC-008`：仅成功才落库）。
    pub enum TerminalState {
        /// 对端已保存。
        PeerSaved = "PeerSaved",
        /// 用户取消。
        Cancelled = "Cancelled",
        /// 对端拒绝。
        Rejected = "Rejected",
        /// 失败。
        Failed = "Failed",
    }
}

string_enum! {
    /// 单条目状态（`transfer_items.item_state`）。
    pub enum ItemState {
        /// 已保存。
        Saved = "saved",
        /// 失败。
        Failed = "failed",
        /// 未完成。
        Incomplete = "incomplete",
    }
}

string_enum! {
    /// 聊天消息方向（`chat_messages.direction`）。
    pub enum ChatDirection {
        /// 本机发出。
        Send = "send",
        /// 对端发来。
        Recv = "recv",
    }
}

string_enum! {
    /// 聊天所经路径层（`chat_messages.path_tier`；仅记录实际路径，不保存中继聊天授权）。
    pub enum ChatPathTier {
        /// 直连。
        Direct = "Tier0Direct",
        /// 打洞。
        HolePunch = "Tier1HolePunch",
        /// 对等中继。
        PeerRelay = "Tier2PeerRelay",
        /// 服务器中继。
        ServerRelay = "Tier3ServerRelay",
    }
}

string_enum! {
    /// 聊天送达状态（`chat_messages.delivery_state`，绝无 `read`）。
    pub enum ChatDeliveryState {
        /// 已发出。
        Sent = "sent",
        /// 已送达。
        Delivered = "delivered",
    }
}

string_enum! {
    /// 对端最近一次可达的路径层（`peers_cache.last_tier`，仅展示缓存）。
    pub enum PeerTier {
        /// 直连。
        Direct = "Tier0Direct",
        /// 打洞。
        HolePunch = "Tier1HolePunch",
        /// 对等中继。
        PeerRelay = "Tier2PeerRelay",
        /// 服务器中继。
        ServerRelay = "Tier3ServerRelay",
        /// 不可达。
        Unreachable = "Tier4Unreachable",
    }
}

struct DecimalU64Visitor;

impl Visitor<'_> for DecimalU64Visitor {
    type Value = u64;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a decimal integer string")
    }

    fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<u64, E> {
        parse_decimal_u64(value).ok_or_else(|| E::invalid_value(Unexpected::Str(value), &self))
    }
}

/// JSON 中以十进制字符串表示的 `u64`（只接受字符串，拒绝 JSON 数字）。
pub mod decimal_u64_string {
    use super::DecimalU64Visitor;
    use serde::{Deserializer, Serializer};

    /// 序列化为十进制字符串。
    pub fn serialize<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.to_string())
    }

    /// 仅从十进制字符串反序列化。
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        deserializer.deserialize_str(DecimalU64Visitor)
    }
}

struct OptionalDecimalU64Visitor;

impl<'de> Visitor<'de> for OptionalDecimalU64Visitor {
    type Value = Option<u64>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a decimal integer string or null")
    }

    fn visit_none<E: serde::de::Error>(self) -> Result<Option<u64>, E> {
        Ok(None)
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<Option<u64>, E> {
        Ok(None)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Option<u64>, D::Error> {
        deserializer.deserialize_str(DecimalU64Visitor).map(Some)
    }
}

/// 可空 `u64` 的十进制字符串编码（`null` 或字符串）。
pub mod optional_decimal_u64_string {
    use super::OptionalDecimalU64Visitor;
    use serde::{Deserializer, Serializer};

    /// 序列化为十进制字符串或 `null`。
    pub fn serialize<S: Serializer>(value: &Option<u64>, serializer: S) -> Result<S::Ok, S::Error> {
        match value {
            None => serializer.serialize_none(),
            Some(value) => serializer.serialize_str(&value.to_string()),
        }
    }

    /// 仅从十进制字符串或 `null` 反序列化。
    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<u64>, D::Error> {
        deserializer.deserialize_option(OptionalDecimalU64Visitor)
    }
}

/// 校验 64 位小写 hex 标识字段。
pub(crate) fn check_hex64(text: &str, field: &'static str) -> Result<(), StorageError> {
    if is_lower_hex(text, 64) {
        Ok(())
    } else {
        Err(invalid_argument(field))
    }
}

/// 校验 32 位小写 hex 会话标识字段。
pub(crate) fn check_session_id(text: &str) -> Result<(), StorageError> {
    if is_lower_hex(text, 32) {
        Ok(())
    } else {
        Err(invalid_argument("session_id"))
    }
}

/// `transfer_sessions` 行。会话仅在成功节点或终态落库（`DEC-008`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransferSession {
    /// 会话标识：32 位小写 hex。
    pub session_id: String,
    /// 对端标识：64 位小写 hex；`web_recv` 会话为 `None`。
    pub peer_id: Option<String>,
    /// 方向。
    pub direction: SessionDirection,
    /// 传输代次，必须 `> 0`。
    #[serde(with = "decimal_u64_string")]
    pub generation: u64,
    /// 实际使用的路径层。
    pub transport_tier: TransportTier,
    /// 终态。
    pub terminal_state: TerminalState,
    /// 文件总数。
    #[serde(with = "decimal_u64_string")]
    pub total_files: u64,
    /// 已保存数。
    #[serde(with = "decimal_u64_string")]
    pub saved_files: u64,
    /// 失败数。
    #[serde(with = "decimal_u64_string")]
    pub failed_files: u64,
    /// 创建时刻（Unix 毫秒）。
    #[serde(with = "decimal_u64_string")]
    pub created_at_ms: u64,
    /// 结束时刻（Unix 毫秒）；未结束为 `None`。
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "optional_decimal_u64_string"
    )]
    pub finished_at_ms: Option<u64>,
}

impl TransferSession {
    /// 字段级校验（镜像 DDL 的全部 `CHECK` 与 hex 口径）。`field` 级错误取
    /// [`StorageError::InvalidArgument`]。
    pub fn validate(&self) -> Result<(), StorageError> {
        check_session_id(&self.session_id)?;
        match (&self.peer_id, self.direction) {
            (None, SessionDirection::WebRecv) => {}
            (None, _) | (Some(_), SessionDirection::WebRecv) => {
                return Err(invalid_argument("peer_id"));
            }
            (Some(peer_id), _) => check_hex64(peer_id, "peer_id")?,
        }
        if self.generation == 0 {
            return Err(invalid_argument("generation"));
        }
        wide(self.total_files, "total_files")?;
        wide(self.saved_files, "saved_files")?;
        wide(self.failed_files, "failed_files")?;
        wide(self.created_at_ms, "created_at_ms")?;
        if let Some(finished_at_ms) = self.finished_at_ms {
            wide(finished_at_ms, "finished_at_ms")?;
        }
        Ok(())
    }

    /// 按 `SESSION_COLUMNS` 的列序生成绑定值（`u64` 已在此校验为 `i64`）。
    pub(crate) fn to_values(&self) -> Result<[Value; 11], StorageError> {
        Ok([
            Value::Text(self.session_id.clone()),
            self.peer_id.clone().map_or(Value::Null, Value::Text),
            Value::Text(self.direction.as_str().to_owned()),
            Value::Integer(wide(self.generation, "generation")?),
            Value::Text(self.transport_tier.as_str().to_owned()),
            Value::Text(self.terminal_state.as_str().to_owned()),
            Value::Integer(wide(self.total_files, "total_files")?),
            Value::Integer(wide(self.saved_files, "saved_files")?),
            Value::Integer(wide(self.failed_files, "failed_files")?),
            Value::Integer(wide(self.created_at_ms, "created_at_ms")?),
            match self.finished_at_ms {
                Some(value) => Value::Integer(wide(value, "finished_at_ms")?),
                None => Value::Null,
            },
        ])
    }

    /// 依 `SESSION_COLUMNS` 的列序从查询结果读出一行。
    pub(crate) fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            session_id: row.get(0)?,
            peer_id: row.get(1)?,
            direction: row.get(2)?,
            generation: unwide(row.get(3)?, 3)?,
            transport_tier: row.get(4)?,
            terminal_state: row.get(5)?,
            total_files: unwide(row.get(6)?, 6)?,
            saved_files: unwide(row.get(7)?, 7)?,
            failed_files: unwide(row.get(8)?, 8)?,
            created_at_ms: unwide(row.get(9)?, 9)?,
            finished_at_ms: row
                .get::<_, Option<i64>>(10)?
                .map(|value| unwide(value, 10))
                .transpose()?,
        })
    }
}

/// 依 `from_row` 把一条查询的全部结果读入向量（历史库 Actor 串行执行，结果在返回前完整物化）。
pub(crate) fn collect<T>(
    connection: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
    from_row: fn(&Row<'_>) -> rusqlite::Result<T>,
) -> rusqlite::Result<Vec<T>> {
    let mut statement = connection.prepare(sql)?;
    let mut rows = statement.query(params)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(from_row(row)?);
    }
    Ok(out)
}

/// `transfer_sessions` 的查询列序（与 [`TransferSession::from_row`] 一一对应）。
pub(crate) const SESSION_COLUMNS: &str = "session_id, peer_id, direction, generation, transport_tier, \
     terminal_state, total_files, saved_files, failed_files, created_at_ms, finished_at_ms";

/// `transfer_items` 行。`rel_path` / `final_name` 仅作历史展示，绝不据此写磁盘。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransferItem {
    /// 所属会话标识：32 位小写 hex。
    pub session_id: String,
    /// 会话内条目序号。
    pub file_index: u32,
    /// 清单内的相对路径（安全的相对路径）。
    pub rel_path: String,
    /// 含 `name (n)` 避让后的最终名称。
    pub final_name: Option<String>,
    /// 字节数。
    #[serde(with = "decimal_u64_string")]
    pub size_bytes: u64,
    /// 两级 blake3 根摘要：64 位小写 hex；空目录与 Web 接收项可为 `None`。
    pub blake3_root: Option<String>,
    /// 条目状态。
    pub item_state: ItemState,
    /// 失败时的 `02` §2.2 规范码。
    pub error_code: Option<String>,
}

impl TransferItem {
    /// 原生文件即使长度为零也记录摘要。网页接收仅支持文件，不按零字节推断为目录。
    #[must_use]
    pub fn is_received_directory(&self, direction: SessionDirection) -> bool {
        received_directory(direction, self.size_bytes, self.blake3_root.is_some())
    }

    /// 字段级校验（镜像 DDL 的全部 `CHECK`、hex 口径与路径安全口径）。
    pub fn validate(&self) -> Result<(), StorageError> {
        check_session_id(&self.session_id)?;
        if !is_safe_relative_path(&self.rel_path, MAX_REL_PATH_BYTES) {
            return Err(invalid_argument("rel_path"));
        }
        match &self.final_name {
            Some(name) if !is_safe_file_name(name, MAX_FILE_NAME_BYTES) => {
                return Err(invalid_argument("final_name"));
            }
            _ => {}
        }
        wide(self.size_bytes, "size_bytes")?;
        if let Some(root) = &self.blake3_root {
            check_hex64(root, "blake3_root")?;
        }
        if let Some(code) = &self.error_code
            && !is_canonical_error_code(code)
        {
            return Err(invalid_argument("error_code"));
        }
        Ok(())
    }

    /// 按 `ITEM_COLUMNS` 的列序生成绑定值。
    pub(crate) fn to_values(&self) -> Result<[Value; 8], StorageError> {
        Ok([
            Value::Text(self.session_id.clone()),
            Value::Integer(i64::from(self.file_index)),
            Value::Text(self.rel_path.clone()),
            self.final_name.clone().map_or(Value::Null, Value::Text),
            Value::Integer(wide(self.size_bytes, "size_bytes")?),
            self.blake3_root.clone().map_or(Value::Null, Value::Text),
            Value::Text(self.item_state.as_str().to_owned()),
            self.error_code.clone().map_or(Value::Null, Value::Text),
        ])
    }

    /// 依 `ITEM_COLUMNS` 的列序从查询结果读出一行。
    pub(crate) fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let file_index: i64 = row.get(1)?;
        Ok(Self {
            session_id: row.get(0)?,
            file_index: u32::try_from(file_index)
                .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(1, file_index))?,
            rel_path: row.get(2)?,
            final_name: row.get(3)?,
            size_bytes: unwide(row.get(4)?, 4)?,
            blake3_root: row.get(5)?,
            item_state: row.get(6)?,
            error_code: row.get(7)?,
        })
    }
}

pub(crate) fn received_directory(
    direction: SessionDirection,
    size_bytes: u64,
    has_blake3_root: bool,
) -> bool {
    direction == SessionDirection::Recv && size_bytes == 0 && !has_blake3_root
}

/// `transfer_items` 的查询列序（与 [`TransferItem::from_row`] 一一对应）。
pub(crate) const ITEM_COLUMNS: &str =
    "session_id, file_index, rel_path, final_name, size_bytes, blake3_root, item_state, error_code";

/// `chat_messages` 行。发送失败的消息仅留 UI 失败态、不落库（`DEC-008`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatMessage {
    /// 幂等去重键：小写带连字符 UUID。
    pub msg_id: String,
    /// 对端标识：64 位小写 hex。
    pub peer_id: String,
    /// 方向。
    pub direction: ChatDirection,
    /// 所经路径层。
    pub path_tier: ChatPathTier,
    /// 送达状态。
    pub delivery_state: ChatDeliveryState,
    /// 正文。
    pub body: String,
    /// 时刻（Unix 毫秒）。
    #[serde(with = "decimal_u64_string")]
    pub utc_ms: u64,
}

impl ChatMessage {
    /// 字段级校验。
    pub fn validate(&self) -> Result<(), StorageError> {
        if !is_lower_uuid(&self.msg_id) {
            return Err(invalid_argument("msg_id"));
        }
        check_hex64(&self.peer_id, "peer_id")?;
        if self.body.len() > MAX_CHAT_BODY_BYTES || self.body.contains('\0') {
            return Err(invalid_argument("body"));
        }
        wide(self.utc_ms, "utc_ms")?;
        Ok(())
    }

    /// 按 `CHAT_COLUMNS` 的列序生成绑定值。
    pub(crate) fn to_values(&self) -> Result<[Value; 7], StorageError> {
        Ok([
            Value::Text(self.msg_id.clone()),
            Value::Text(self.peer_id.clone()),
            Value::Text(self.direction.as_str().to_owned()),
            Value::Text(self.path_tier.as_str().to_owned()),
            Value::Text(self.delivery_state.as_str().to_owned()),
            Value::Text(self.body.clone()),
            Value::Integer(wide(self.utc_ms, "utc_ms")?),
        ])
    }

    /// 依 `CHAT_COLUMNS` 的列序从查询结果读出一行。
    pub(crate) fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            msg_id: row.get(0)?,
            peer_id: row.get(1)?,
            direction: row.get(2)?,
            path_tier: row.get(3)?,
            delivery_state: row.get(4)?,
            body: row.get(5)?,
            utc_ms: unwide(row.get(6)?, 6)?,
        })
    }
}

/// `chat_messages` 的查询列序（与 [`ChatMessage::from_row`] 一一对应）。
pub(crate) const CHAT_COLUMNS: &str =
    "msg_id, peer_id, direction, path_tier, delivery_state, body, utc_ms";

/// `peers_cache` 行：仅本机展示缓存，**不是信任依据**，不进入业务备份。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerCacheEntry {
    /// 对端标识：64 位小写 hex。
    pub peer_id: String,
    /// 展示名。
    pub display_name: String,
    /// 最近可见时刻（Unix 毫秒）。
    pub last_seen_ms: u64,
    /// 最近一次可达的路径层。
    pub last_tier: Option<PeerTier>,
}

impl PeerCacheEntry {
    /// 字段级校验。
    pub fn validate(&self) -> Result<(), StorageError> {
        check_hex64(&self.peer_id, "peer_id")?;
        if self.display_name.is_empty()
            || self.display_name.len() > MAX_DISPLAY_NAME_BYTES
            || self.display_name.contains('\0')
        {
            return Err(invalid_argument("display_name"));
        }
        wide(self.last_seen_ms, "last_seen_ms")?;
        Ok(())
    }

    /// 按 `PEER_CACHE_COLUMNS` 的列序生成绑定值。
    pub(crate) fn to_values(&self) -> Result<[Value; 4], StorageError> {
        Ok([
            Value::Text(self.peer_id.clone()),
            Value::Text(self.display_name.clone()),
            Value::Integer(wide(self.last_seen_ms, "last_seen_ms")?),
            self.last_tier
                .map_or(Value::Null, |tier| Value::Text(tier.as_str().to_owned())),
        ])
    }

    /// 依 `PEER_CACHE_COLUMNS` 的列序从查询结果读出一行。
    pub(crate) fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            peer_id: row.get(0)?,
            display_name: row.get(1)?,
            last_seen_ms: unwide(row.get(2)?, 2)?,
            last_tier: row.get(3)?,
        })
    }
}

/// `peers_cache` 的查询列序（与 [`PeerCacheEntry::from_row`] 一一对应）。
pub(crate) const PEER_CACHE_COLUMNS: &str = "peer_id, display_name, last_seen_ms, last_tier";

/// 会话列表筛选条件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionFilter {
    /// 仅该对端（64 位小写 hex）；`None` 为全部。
    pub peer_id: Option<String>,
    /// 仅该时刻（Unix 毫秒）之前创建的会话；`None` 为不限。
    pub before_created_ms: Option<u64>,
    /// 与 `before_created_ms` 组成复合游标的会话 ID；两者同时存在时包含同毫秒的后续记录。
    pub before_session_id: Option<String>,
    /// 返回条数上限。
    pub limit: u32,
}

impl Default for SessionFilter {
    fn default() -> Self {
        Self {
            peer_id: None,
            before_created_ms: None,
            before_session_id: None,
            limit: DEFAULT_LIST_LIMIT,
        }
    }
}

impl SessionFilter {
    /// 校验筛选条件。
    pub fn validate(&self) -> Result<(), StorageError> {
        if let Some(peer_id) = &self.peer_id {
            check_hex64(peer_id, "peer_id")?;
        }
        if self.limit == 0 || self.limit > MAX_LIST_LIMIT {
            return Err(invalid_argument("limit"));
        }
        if let Some(before) = self.before_created_ms {
            wide(before, "before_created_ms")?;
            if let Some(session_id) = &self.before_session_id {
                check_session_id(session_id)?;
            }
        } else if self.before_session_id.is_some() {
            return Err(invalid_argument("before_session_id"));
        }
        Ok(())
    }
}

/// 聊天列表筛选条件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatFilter {
    /// 仅该对端（64 位小写 hex）；`None` 为全部。
    pub peer_id: Option<String>,
    /// 仅该时刻（Unix 毫秒）之前的消息；`None` 为不限。
    pub before_utc_ms: Option<u64>,
    /// 与 `before_utc_ms` 组成复合游标的消息 ID；两者同时存在时包含同毫秒的后续记录。
    pub before_msg_id: Option<String>,
    /// 返回条数上限。
    pub limit: u32,
}

impl Default for ChatFilter {
    fn default() -> Self {
        Self {
            peer_id: None,
            before_utc_ms: None,
            before_msg_id: None,
            limit: DEFAULT_LIST_LIMIT,
        }
    }
}

impl ChatFilter {
    /// 校验筛选条件。
    pub fn validate(&self) -> Result<(), StorageError> {
        if let Some(peer_id) = &self.peer_id {
            check_hex64(peer_id, "peer_id")?;
        }
        if self.limit == 0 || self.limit > MAX_LIST_LIMIT {
            return Err(invalid_argument("limit"));
        }
        if let Some(before) = self.before_utc_ms {
            wide(before, "before_utc_ms")?;
            if let Some(msg_id) = &self.before_msg_id
                && !is_lower_uuid(msg_id)
            {
                return Err(invalid_argument("before_msg_id"));
            }
        } else if self.before_msg_id.is_some() {
            return Err(invalid_argument("before_msg_id"));
        }
        Ok(())
    }
}

/// 历史库各表行数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HistoryStats {
    /// `transfer_sessions` 行数。
    pub transfer_sessions: u64,
    /// `transfer_items` 行数。
    pub transfer_items: u64,
    /// `chat_messages` 行数。
    pub chat_messages: u64,
    /// `peers_cache` 行数。
    pub peer_cache_entries: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION: &str = "0123456789abcdef0123456789abcdef";
    const PEER: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const ROOT: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";

    fn session() -> TransferSession {
        TransferSession {
            session_id: SESSION.to_owned(),
            peer_id: Some(PEER.to_owned()),
            direction: SessionDirection::Send,
            generation: 7,
            transport_tier: TransportTier::Direct,
            terminal_state: TerminalState::PeerSaved,
            total_files: 2,
            saved_files: 2,
            failed_files: 0,
            created_at_ms: 1_700_000_000_000,
            finished_at_ms: Some(1_700_000_000_500),
        }
    }

    fn item() -> TransferItem {
        TransferItem {
            session_id: SESSION.to_owned(),
            file_index: 0,
            rel_path: "docs/report.pdf".to_owned(),
            final_name: Some("report (1).pdf".to_owned()),
            size_bytes: 4096,
            blake3_root: Some(ROOT.to_owned()),
            item_state: ItemState::Saved,
            error_code: None,
        }
    }

    fn chat() -> ChatMessage {
        ChatMessage {
            msg_id: "0123abcd-ef01-2304-5678-9abcdef01234".to_owned(),
            peer_id: PEER.to_owned(),
            direction: ChatDirection::Send,
            path_tier: ChatPathTier::Direct,
            delivery_state: ChatDeliveryState::Sent,
            body: "hello".to_owned(),
            utc_ms: 1_700_000_000_000,
        }
    }

    #[test]
    fn string_enums_round_trip_and_reject_unknown() {
        for tier in TransportTier::ALL {
            assert_eq!(TransportTier::parse(tier.as_str()), Some(*tier));
        }
        assert_eq!(TransportTier::Direct.as_str(), "Tier0Direct");
        assert_eq!(SessionDirection::WebRecv.as_str(), "web_recv");
        assert_eq!(ItemState::Incomplete.as_str(), "incomplete");
        assert_eq!(PeerTier::Unreachable.as_str(), "Tier4Unreachable");
        assert_eq!(ChatDeliveryState::ALL.len(), 2);
        assert!(TransportTier::parse("direct").is_none());
        assert!(TransportTier::parse("").is_none());
        let json = serde_json::to_string(&TransportTier::HolePunch).unwrap();
        assert_eq!(json, "\"Tier1HolePunch\"");
        assert!(serde_json::from_str::<ChatDeliveryState>("\"read\"").is_err());
        assert_eq!(
            serde_json::from_str::<TerminalState>("\"PeerSaved\"").unwrap(),
            TerminalState::PeerSaved
        );
    }

    #[test]
    fn u64_fields_are_decimal_strings_and_strict() {
        let value = session();
        let json = serde_json::to_value(&value).unwrap();
        assert_eq!(json["generation"], "7");
        assert_eq!(json["total_files"], "2");
        assert_eq!(json["created_at_ms"], "1700000000000");
        assert_eq!(json["finished_at_ms"], "1700000000500");
        let back: TransferSession = serde_json::from_value(json).unwrap();
        assert_eq!(back, value);
        // JSON 数字被拒；前导零、正号被拒；null 还原为 None
        let mut numbered = serde_json::to_value(&value).unwrap();
        numbered["generation"] = serde_json::json!(7);
        assert!(serde_json::from_value::<TransferSession>(numbered).is_err());
        let mut padded = serde_json::to_value(&value).unwrap();
        padded["generation"] = serde_json::json!("07");
        assert!(serde_json::from_value::<TransferSession>(padded).is_err());
        let mut null = serde_json::to_value(&value).unwrap();
        null["finished_at_ms"] = serde_json::Value::Null;
        assert_eq!(
            serde_json::from_value::<TransferSession>(null)
                .unwrap()
                .finished_at_ms,
            None
        );
        // 序列化省略 None
        let mut unfinished = session();
        unfinished.finished_at_ms = None;
        assert!(
            !serde_json::to_string(&unfinished)
                .unwrap()
                .contains("finished_at_ms")
        );
        // 未知字段拒收
        let mut extra = serde_json::to_value(&value).unwrap();
        extra["spki"] = serde_json::json!("x");
        assert!(serde_json::from_value::<TransferSession>(extra).is_err());
    }

    #[test]
    fn validation_mirrors_check_constraints() {
        assert!(session().validate().is_ok());
        assert!(item().validate().is_ok());
        assert!(chat().validate().is_ok());

        let mut bad = session();
        bad.peer_id = None;
        assert_eq!(bad.validate().unwrap_err().code(), "ProtocolViolation");
        let mut bad = session();
        bad.direction = SessionDirection::WebRecv;
        assert!(bad.validate().is_err());
        let mut bad = session();
        bad.direction = SessionDirection::WebRecv;
        bad.peer_id = None;
        assert!(bad.validate().is_ok());
        let mut bad = session();
        bad.generation = 0;
        assert!(bad.validate().is_err());
        let mut bad = session();
        bad.session_id = SESSION.to_uppercase();
        assert!(bad.validate().is_err());
        let mut bad = session();
        bad.total_files = u64::MAX;
        assert!(bad.validate().is_err());
        let mut bad = session();
        bad.finished_at_ms = Some(u64::MAX);
        assert!(bad.validate().is_err());

        let mut bad = item();
        bad.rel_path = "../escape".to_owned();
        assert!(bad.validate().is_err());
        let mut bad = item();
        bad.final_name = Some("a/b".to_owned());
        assert!(bad.validate().is_err());
        let mut bad = item();
        bad.blake3_root = Some(ROOT.to_uppercase());
        assert!(bad.validate().is_err());
        let mut bad = item();
        bad.error_code = Some("digestMismatch".to_owned());
        assert!(bad.validate().is_err());
        let mut bad = item();
        bad.item_state = ItemState::Failed;
        bad.error_code = Some("DigestMismatch".to_owned());
        assert!(bad.validate().is_ok());

        let mut bad = chat();
        bad.msg_id = bad.msg_id.to_uppercase();
        assert!(bad.validate().is_err());
        let mut bad = chat();
        bad.body = "x".repeat(MAX_CHAT_BODY_BYTES + 1);
        assert!(bad.validate().is_err());
    }
}
