// SPDX-License-Identifier: MIT OR Apache-2.0
//! 业务备份：导出白名单、黑名单由构造保证、导入防御（`03` §6，`DEC-008`）。
//!
//! - **导出白名单**：`transfer_sessions`、`transfer_items`、`chat_messages`、`app_preferences` 的 6 个
//!   导出键与 `schema_version`。导出由历史库 Actor 在一个读事务（一致性快照）上生成。
//! - **强制黑名单**由构造保证：Ed25519 私钥、身份密钥、`trust_pins.json`、`secrets.json`、门户 TLS
//!   私钥、`.part` / `.part.meta` 从不进入历史库，也没有任何列可承载；`peers_cache` 与非导出偏好键
//!   不在导出语句中，未知偏好键无法被类型寻址。
//! - **导入防御**：文件上限 [`MAX_BACKUP_IMPORT_BYTES`]；`schema_version == 1`；严格模型（未知字段、
//!   重复键拒收）；标识字段必须是合法小写 hex / UUID；`rel_path` / `final_name` 仅作历史展示、绝不
//!   据此写磁盘（仍校验为安全相对路径 / 单个文件名）；出现敏感键名即整体拒收（流式遍历键名，不物化
//!   通用 `Value` 树，特制备份不会把内存放大数十倍）；单事务内按主键追加，冲突跳过。

use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use gridyard_fs_atomic::{PublishError, Trace, create_staging, publish_with_avoidance};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::StorageError;
use crate::model::{
    CHAT_COLUMNS, ChatMessage, ITEM_COLUMNS, SESSION_COLUMNS, TransferItem, TransferSession,
    collect,
};
use crate::prefs::PreferenceKey;
use crate::util::now_ms;

/// 业务备份文档的 `schema_version`。
pub const BACKUP_SCHEMA_VERSION: u32 = 1;
/// 导入文件上限（`64 MiB`）。
pub const MAX_BACKUP_IMPORT_BYTES: usize = 67_108_864;
/// 导出文件名前缀；完整名为 `gridyard-backup-<utc_ms>.json`。
pub const BACKUP_FILE_PREFIX: &str = "gridyard-backup-";
/// 出现即整体拒收的敏感键名片段（不区分大小写）。
pub const SENSITIVE_KEY_MARKERS: [&str; 6] =
    ["pin", "token", "secret", "private_key", "spki", "pins"];

const REJECTED_SCHEMA_VERSION: &str = "schema_version must be 1";
const REJECTED_SENSITIVE_KEY: &str = "a sensitive key name is present";
const REJECTED_SESSION: &str = "an invalid transfer_sessions row";
const REJECTED_ITEM: &str = "an invalid transfer_items row";
const REJECTED_CHAT: &str = "an invalid chat_messages row";
const REJECTED_DUPLICATE: &str = "a duplicate primary key inside the document";
const REJECTED_ORPHAN_ITEM: &str = "a transfer_items row whose session is absent";
const REJECTED_PEER_ALIAS: &str = "an invalid peer_aliases entry";

fn rejected(reason: &'static str) -> StorageError {
    StorageError::BackupRejected { reason }
}

/// 备份中导出的 6 个偏好键（仅含已设置者；未知键与不导出的键永不出现）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackupPreferences {
    /// 续传配额（`u64` 十进制字符串）。
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::model::optional_decimal_u64_string"
    )]
    pub resume_quota_bytes: Option<u64>,
    /// 续传保留小时数。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_ttl_hours: Option<u32>,
    /// 界面材质。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_mode: Option<String>,
    /// 外观。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<String>,
    /// 动效。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion: Option<String>,
    /// 通知隐私。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notification_privacy: Option<String>,
}

impl BackupPreferences {
    /// 已设置的 `(键, JSON 值)`，按 `03` §3.4 表序。
    #[must_use]
    pub fn entries(&self) -> Vec<(PreferenceKey, Value)> {
        let mut entries = Vec::new();
        if let Some(bytes) = self.resume_quota_bytes {
            entries.push((
                PreferenceKey::ResumeQuotaBytes,
                Value::String(bytes.to_string()),
            ));
        }
        if let Some(hours) = self.resume_ttl_hours {
            entries.push((PreferenceKey::ResumeTtlHours, Value::from(hours)));
        }
        for (key, text) in [
            (PreferenceKey::MaterialMode, &self.material_mode),
            (PreferenceKey::Appearance, &self.appearance),
            (PreferenceKey::Motion, &self.motion),
            (
                PreferenceKey::NotificationPrivacy,
                &self.notification_privacy,
            ),
        ] {
            if let Some(text) = text {
                entries.push((key, Value::String(text.clone())));
            }
        }
        entries
    }
}

/// 业务备份文档：`{ "schema_version": 1, "exported_at_ms": "<u64s>", "transfer_sessions": [...],
/// "transfer_items": [...], "chat_messages": [...], "app_preferences": { ... } }`。
///
/// 只能经 [`BackupDocument::parse`]（导入防御）或历史库 Actor 的导出得到通过校验的文档；
/// 导入执行前 Actor 会再次调用 [`BackupDocument::validate`]。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackupDocument {
    /// 文档版本，必须为 `1`。
    pub schema_version: u32,
    /// 导出时刻（Unix 毫秒，十进制字符串）。
    #[serde(with = "crate::model::decimal_u64_string")]
    pub exported_at_ms: u64,
    /// 传输会话。
    pub transfer_sessions: Vec<TransferSession>,
    /// 传输条目。
    pub transfer_items: Vec<TransferItem>,
    /// 聊天消息。
    pub chat_messages: Vec<ChatMessage>,
    /// 导出白名单内的偏好键。
    pub app_preferences: BackupPreferences,
    /// 可选设备备注映射（`DEC-025` Wave 1；仅导出非空备注，为空时省略；绝不触碰 `trust_pins.json`）。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub peer_aliases: BTreeMap<String, String>,
}

impl BackupDocument {
    /// 导出文件名：`gridyard-backup-<utc_ms>.json`。
    #[must_use]
    pub fn file_name(exported_at_ms: u64) -> String {
        format!("{BACKUP_FILE_PREFIX}{exported_at_ms}.json")
    }

    /// 解析并全面校验导入文件（大小上限 → 敏感键名 → 严格模型 → `schema_version` → 行级校验）。
    ///
    /// 敏感键名检查以流式遍历完成，**不物化通用 `Value` 树**：特制备份（如塞满小对象数组的
    /// 64 MiB 文档）不会把内存放大数十倍；随后直接反序列化到严格模型，重复键同样被拒。
    pub fn parse(bytes: &[u8]) -> Result<Self, StorageError> {
        if bytes.len() > MAX_BACKUP_IMPORT_BYTES {
            return Err(StorageError::BackupTooLarge);
        }
        reject_sensitive_keys(bytes)?;
        let document: BackupDocument = serde_json::from_slice(bytes)?;
        document.validate()?;
        Ok(document)
    }

    /// 有界读取导入文件并解析（推荐入口）：超过 [`MAX_BACKUP_IMPORT_BYTES`] 即 `BackupTooLarge`，
    /// 最多只读入「上限 + 1」字节，绝不先把整个文件读进内存。
    pub fn parse_file(path: &Path) -> Result<Self, StorageError> {
        Self::parse(&read_backup_file(path)?)
    }

    /// 行级与引用完整性校验；任何一处不合法即整体拒收。
    pub fn validate(&self) -> Result<(), StorageError> {
        if self.schema_version != BACKUP_SCHEMA_VERSION {
            return Err(rejected(REJECTED_SCHEMA_VERSION));
        }
        let mut session_ids = HashSet::with_capacity(self.transfer_sessions.len());
        for session in &self.transfer_sessions {
            session.validate().map_err(|_| rejected(REJECTED_SESSION))?;
            if !session_ids.insert(session.session_id.as_str()) {
                return Err(rejected(REJECTED_DUPLICATE));
            }
        }
        let mut item_keys = HashSet::with_capacity(self.transfer_items.len());
        for item in &self.transfer_items {
            item.validate().map_err(|_| rejected(REJECTED_ITEM))?;
            if !session_ids.contains(item.session_id.as_str()) {
                return Err(rejected(REJECTED_ORPHAN_ITEM));
            }
            if !item_keys.insert((item.session_id.as_str(), item.file_index)) {
                return Err(rejected(REJECTED_DUPLICATE));
            }
        }
        let mut message_ids = HashSet::with_capacity(self.chat_messages.len());
        for message in &self.chat_messages {
            message.validate().map_err(|_| rejected(REJECTED_CHAT))?;
            if !message_ids.insert(message.msg_id.as_str()) {
                return Err(rejected(REJECTED_DUPLICATE));
            }
        }
        for (key, json) in self.app_preferences.entries() {
            crate::prefs::PreferenceValue::parse(key, &json)
                .map_err(|_| rejected("an invalid app_preferences value"))?;
        }
        for (peer_id, alias) in &self.peer_aliases {
            crate::model::check_hex64(peer_id, "peer_id")
                .map_err(|_| rejected(REJECTED_PEER_ALIAS))?;
            match crate::history::normalize_peer_alias(Some(alias)) {
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => return Err(rejected(REJECTED_PEER_ALIAS)),
            }
        }
        Ok(())
    }

    /// 序列化为 UTF-8 JSON（缩进 2）。
    pub fn to_json_bytes(&self) -> Result<Vec<u8>, StorageError> {
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        Ok(bytes)
    }
}

/// 敏感键名的流式检查：只遍历、不物化（递归深度受 `serde_json` 默认上限 128 约束；除带转义的
/// 键名外零分配）。发现敏感键名即中止并整体拒收；语法错误原样按 codec 错误上报。
///
/// 只看键名、不看值——聊天正文与文件名等用户内容不属于「键名」。
fn reject_sensitive_keys(bytes: &[u8]) -> Result<(), StorageError> {
    let found = Cell::new(false);
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    if let Err(error) = KeyChecker(&found).deserialize(&mut deserializer) {
        return if found.get() {
            Err(rejected(REJECTED_SENSITIVE_KEY))
        } else {
            Err(error.into())
        };
    }
    deserializer.end().map_err(StorageError::from)
}

/// 键名是否命中任一 [`SENSITIVE_KEY_MARKERS`]（不区分 ASCII 大小写）；无大写字母时不分配。
fn is_sensitive_key(key: &str) -> bool {
    if !key.bytes().any(|byte| byte.is_ascii_uppercase()) {
        return SENSITIVE_KEY_MARKERS
            .iter()
            .any(|marker| key.contains(marker));
    }
    let lowered = key.to_ascii_lowercase();
    SENSITIVE_KEY_MARKERS
        .iter()
        .any(|marker| lowered.contains(marker))
}

/// 只访问键名的遍历器：对每个对象的键名做敏感片段检查，对值递归遍历而不构造任何节点。
#[derive(Clone, Copy)]
struct KeyChecker<'a>(&'a Cell<bool>);

impl<'de> DeserializeSeed<'de> for KeyChecker<'_> {
    type Value = ();

    fn deserialize<D>(self, deserializer: D) -> Result<(), D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for KeyChecker<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("any JSON value")
    }

    fn visit_bool<E>(self, _value: bool) -> Result<(), E> {
        Ok(())
    }

    fn visit_i64<E>(self, _value: i64) -> Result<(), E> {
        Ok(())
    }

    fn visit_u64<E>(self, _value: u64) -> Result<(), E> {
        Ok(())
    }

    fn visit_f64<E>(self, _value: f64) -> Result<(), E> {
        Ok(())
    }

    fn visit_str<E>(self, _value: &str) -> Result<(), E> {
        Ok(())
    }

    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_none<E>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_seq<A>(self, mut sequence: A) -> Result<(), A::Error>
    where
        A: SeqAccess<'de>,
    {
        while sequence.next_element_seed(self)?.is_some() {}
        Ok(())
    }

    fn visit_map<A>(self, mut map: A) -> Result<(), A::Error>
    where
        A: MapAccess<'de>,
    {
        while map.next_key_seed(KeyNameChecker(self.0))?.is_some() {
            map.next_value_seed(self)?;
        }
        Ok(())
    }
}

/// 零分配键名检查器（直接借用未转义 JSON 键；仅在键含转义序列时由 `serde_json` 使用临时缓冲）。
#[derive(Clone, Copy)]
struct KeyNameChecker<'a>(&'a Cell<bool>);

impl<'de> DeserializeSeed<'de> for KeyNameChecker<'_> {
    type Value = ();

    fn deserialize<D>(self, deserializer: D) -> Result<(), D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_str(self)
    }
}

impl Visitor<'_> for KeyNameChecker<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON object key string")
    }

    fn visit_str<E>(self, key: &str) -> Result<(), E>
    where
        E: serde::de::Error,
    {
        if is_sensitive_key(key) {
            self.0.set(true);
            return Err(serde::de::Error::custom(REJECTED_SENSITIVE_KEY));
        }
        Ok(())
    }
}

fn select_all(columns: &str, table: &str, order: &str) -> String {
    // 三个参数均为本文件内的字面量，绝不拼接外部输入。
    format!("SELECT {columns} FROM {table} ORDER BY {order}")
}

/// 在读事务（一致性快照）上生成导出文档。
pub(crate) fn export_from(connection: &Connection) -> Result<BackupDocument, StorageError> {
    let transaction = connection.unchecked_transaction()?;
    let transfer_sessions = collect(
        &transaction,
        &select_all(
            SESSION_COLUMNS,
            "transfer_sessions",
            "created_at_ms, session_id",
        ),
        [],
        TransferSession::from_row,
    )?;
    let transfer_items = collect(
        &transaction,
        &select_all(ITEM_COLUMNS, "transfer_items", "session_id, file_index"),
        [],
        TransferItem::from_row,
    )?;
    let chat_messages = collect(
        &transaction,
        &select_all(CHAT_COLUMNS, "chat_messages", "utc_ms, msg_id"),
        [],
        ChatMessage::from_row,
    )?;
    let app_preferences = export_preferences(&transaction)?;
    let peer_aliases = export_peer_aliases(&transaction)?;
    drop(transaction);
    Ok(BackupDocument {
        schema_version: BACKUP_SCHEMA_VERSION,
        exported_at_ms: now_ms(),
        transfer_sessions,
        transfer_items,
        chat_messages,
        app_preferences,
        peer_aliases,
    })
}

fn export_peer_aliases(connection: &Connection) -> Result<BTreeMap<String, String>, StorageError> {
    let mut statement = connection.prepare(
        "SELECT peer_id, alias FROM peers_cache \
         WHERE alias IS NOT NULL AND alias <> '' ORDER BY peer_id ASC",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut aliases = BTreeMap::new();
    for entry in rows {
        let (peer_id, raw_alias) = entry?;
        if crate::model::check_hex64(&peer_id, "peer_id").is_ok()
            && let Ok(Some(normalized)) = crate::history::normalize_peer_alias(Some(&raw_alias))
        {
            aliases.insert(peer_id, normalized);
        }
    }
    Ok(aliases)
}

/// 读出导出白名单内的 6 个偏好键（严禁触及私钥、身份密钥、`PIN`、令牌或 `trust_pins.json`）。
pub(crate) fn export_preferences(
    connection: &Connection,
) -> Result<BackupPreferences, StorageError> {
    let mut app_preferences = BackupPreferences::default();
    for key in PreferenceKey::ALL
        .into_iter()
        .filter(|key| key.is_exported())
    {
        let Some(json) = stored_preference(connection, key)? else {
            continue;
        };
        // 库中值与封闭类型不符（被人工改动）时跳过该键：设置项不可表示即无从导出，不因此让整份备份失败。
        let Ok(value) = crate::prefs::PreferenceValue::parse(key, &json) else {
            continue;
        };
        match (key, value) {
            (
                PreferenceKey::ResumeQuotaBytes,
                crate::prefs::PreferenceValue::ResumeQuotaBytes(bytes),
            ) => {
                app_preferences.resume_quota_bytes = Some(bytes);
            }
            (
                PreferenceKey::ResumeTtlHours,
                crate::prefs::PreferenceValue::ResumeTtlHours(hours),
            ) => {
                app_preferences.resume_ttl_hours = Some(hours);
            }
            (PreferenceKey::MaterialMode, crate::prefs::PreferenceValue::MaterialMode(mode)) => {
                app_preferences.material_mode = Some(mode.as_str().to_owned());
            }
            (PreferenceKey::Appearance, crate::prefs::PreferenceValue::Appearance(mode)) => {
                app_preferences.appearance = Some(mode.as_str().to_owned());
            }
            (PreferenceKey::Motion, crate::prefs::PreferenceValue::Motion(mode)) => {
                app_preferences.motion = Some(mode.as_str().to_owned());
            }
            (
                PreferenceKey::NotificationPrivacy,
                crate::prefs::PreferenceValue::NotificationPrivacy(privacy),
            ) => {
                app_preferences.notification_privacy = Some(privacy.as_str().to_owned());
            }
            _ => {}
        }
    }
    Ok(app_preferences)
}

/// 只读零秘密业务备份摘要（天然排除本机私钥、身份密钥与 `trust_pins.json`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackupSummary {
    /// 摘要结构版本（恒为 [`BACKUP_SCHEMA_VERSION`]）。
    pub schema_version: u32,
    /// 导出时刻（Unix 纪元毫秒，十进制字符串）。
    #[serde(with = "crate::model::decimal_u64_string")]
    pub exported_at_ms: u64,
    /// 强制排除秘密材料（构造保证恒为 `true`）。
    pub exclude_secrets: bool,
    /// 导入后须重新配对（构造保证恒为 `true`）。
    pub requires_repairing_on_import: bool,
    /// 持久化传输会话行数（十进制字符串）。
    #[serde(with = "crate::model::decimal_u64_string")]
    pub session_count: u64,
    /// 持久化聊天消息行数（十进制字符串）。
    #[serde(with = "crate::model::decimal_u64_string")]
    pub chat_count: u64,
    /// 导出白名单内的偏好键（不含任何私钥、PIN、令牌或 `trust_pins.json`）。
    pub preferences: BackupPreferences,
}

/// 在单个读事务（一致性快照）上生成只读零秘密业务摘要。
pub(crate) fn export_summary_from(connection: &Connection) -> Result<BackupSummary, StorageError> {
    let transaction = connection.unchecked_transaction()?;
    let counts: (i64, i64) = transaction.query_row(
        "SELECT (SELECT COUNT(*) FROM transfer_sessions), (SELECT COUNT(*) FROM chat_messages)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let preferences = export_preferences(&transaction)?;
    drop(transaction);
    Ok(BackupSummary {
        schema_version: BACKUP_SCHEMA_VERSION,
        exported_at_ms: now_ms(),
        exclude_secrets: true,
        requires_repairing_on_import: true,
        session_count: crate::error::unwide(counts.0, 0)?,
        chat_count: crate::error::unwide(counts.1, 1)?,
        preferences,
    })
}

/// 读出某键的 `value_json` 并解析为 JSON（键不存在返回 `None`）。
pub(crate) fn stored_preference(
    connection: &Connection,
    key: PreferenceKey,
) -> Result<Option<Value>, StorageError> {
    let json: Option<String> = connection
        .query_row(
            "SELECT value_json FROM app_preferences WHERE key = ?1",
            [key.as_str()],
            |row| row.get(0),
        )
        .optional()?;
    json.map(|json| serde_json::from_str(&json).map_err(StorageError::from))
        .transpose()
}

/// 追加 / 跳过的条数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AddedSkipped {
    /// 新写入的条数。
    pub added: u64,
    /// 因主键已存在而跳过的条数。
    pub skipped: u64,
}

/// 导入结果统计。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ImportReport {
    /// `transfer_sessions`。
    pub transfer_sessions: AddedSkipped,
    /// `transfer_items`。
    pub transfer_items: AddedSkipped,
    /// `chat_messages`。
    pub chat_messages: AddedSkipped,
    /// `app_preferences`（导出白名单键）。
    pub app_preferences: AddedSkipped,
    /// `peer_aliases`（设备备注）。
    pub peer_aliases: AddedSkipped,
}

fn tally(outcome: &mut AddedSkipped, changed: usize) {
    if changed == 0 {
        outcome.skipped += 1;
    } else {
        outcome.added += 1;
    }
}

/// 在单个写事务内按主键追加（冲突跳过）。文档须已通过 [`BackupDocument::validate`]。
pub(crate) fn import_into(
    connection: &mut Connection,
    document: &BackupDocument,
) -> Result<ImportReport, StorageError> {
    document.validate()?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut report = ImportReport::default();
    for session in &document.transfer_sessions {
        let changed = transaction.execute(
            "INSERT INTO transfer_sessions (session_id, peer_id, direction, generation, transport_tier, \
             terminal_state, total_files, saved_files, failed_files, created_at_ms, finished_at_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) ON CONFLICT(session_id) DO NOTHING",
            session.to_values()?,
        )?;
        tally(&mut report.transfer_sessions, changed);
    }
    for item in &document.transfer_items {
        let changed = transaction.execute(
            "INSERT INTO transfer_items (session_id, file_index, rel_path, final_name, size_bytes, \
             blake3_root, item_state, error_code) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT(session_id, file_index) DO NOTHING",
            item.to_values()?,
        )?;
        tally(&mut report.transfer_items, changed);
    }
    for message in &document.chat_messages {
        let changed = transaction.execute(
            "INSERT INTO chat_messages (msg_id, peer_id, direction, path_tier, delivery_state, body, utc_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT(msg_id) DO NOTHING",
            message.to_values()?,
        )?;
        tally(&mut report.chat_messages, changed);
    }
    for (key, json) in document.app_preferences.entries() {
        let changed = transaction.execute(
            "INSERT INTO app_preferences (key, value_json) VALUES (?1, ?2) ON CONFLICT(key) DO NOTHING",
            rusqlite::params![key.as_str(), json.to_string()],
        )?;
        tally(&mut report.app_preferences, changed);
    }
    for (peer_id, raw_alias) in &document.peer_aliases {
        let normalized = crate::history::normalize_peer_alias(Some(raw_alias))
            .ok()
            .flatten()
            .ok_or_else(|| rejected(REJECTED_PEER_ALIAS))?;
        let fallback_name = crate::history::fallback_display_name(peer_id);
        let changed = transaction.execute(
            "INSERT INTO peers_cache (peer_id, display_name, last_seen_ms, last_tier, alias, last_addrs_json, last_tcp_port) \
             VALUES (?1, ?2, 0, NULL, ?3, '[]', NULL) \
             ON CONFLICT(peer_id) DO UPDATE SET alias = excluded.alias \
             WHERE peers_cache.alias IS NULL OR peers_cache.alias = ''",
            rusqlite::params![peer_id, fallback_name, normalized],
        )?;
        tally(&mut report.peer_aliases, changed);
    }
    transaction.commit()?;
    Ok(report)
}

/// 把导出文档原子发布到用户选择的目录：同目录暂存 → `sync_all` → 无覆盖发布（同名时按
/// `name (n)` 递增，至多 64 次）→ 返回最终路径。任一步失败清理本次暂存文件。
pub fn write_backup_file(
    document: &BackupDocument,
    dest_dir: &Path,
) -> Result<PathBuf, StorageError> {
    let bytes = document.to_json_bytes()?;
    let desired_name = BackupDocument::file_name(document.exported_at_ms);
    let (staging, mut file) =
        create_staging(dest_dir, &desired_name).map_err(StorageError::from)?;
    let written = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written {
        let _ = fs::remove_file(&staging);
        return Err(error.into());
    }
    let mut trace = Trace::default();
    match publish_with_avoidance(&staging, dest_dir, &desired_name, &mut trace) {
        Ok(path) => Ok(path),
        // 目标已发布，严禁回滚删除；暂存源由上层按「保留目标」处置。
        Err(error @ PublishError::PublishedButSourceRetained(_)) => Err(error.into()),
        Err(error) => {
            let _ = fs::remove_file(&staging);
            Err(error.into())
        }
    }
}

/// 有界读取导入文件（或直接用 [`BackupDocument::parse_file`]）：先按文件长度判定大小上限，再以
/// 「上限 + 1」字节限读（读取期间文件增长也会被截住）；超过 [`MAX_BACKUP_IMPORT_BYTES`] 即
/// `BackupTooLarge`。缓冲区按文件长度一次性预留，不做倍增扩容。
pub fn read_backup_file(path: &Path) -> Result<Vec<u8>, StorageError> {
    let file = fs::File::open(path).map_err(StorageError::from)?;
    let len = file.metadata().map_err(StorageError::from)?.len();
    let limit = u64::try_from(MAX_BACKUP_IMPORT_BYTES).unwrap_or(u64::MAX);
    if len > limit {
        return Err(StorageError::BackupTooLarge);
    }
    let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(StorageError::from)?;
    if bytes.len() > MAX_BACKUP_IMPORT_BYTES {
        return Err(StorageError::BackupTooLarge);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        ChatDeliveryState, ChatDirection, ChatPathTier, ItemState, SessionDirection, TerminalState,
        TransportTier,
    };
    use crate::schema;

    const SESSION: &str = "0123456789abcdef0123456789abcdef";
    const PEER: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn session(id: &str) -> TransferSession {
        TransferSession {
            session_id: id.to_owned(),
            peer_id: Some(PEER.to_owned()),
            direction: SessionDirection::Send,
            generation: 3,
            transport_tier: TransportTier::Direct,
            terminal_state: TerminalState::PeerSaved,
            total_files: 1,
            saved_files: 1,
            failed_files: 0,
            created_at_ms: 1_700_000_000_000,
            finished_at_ms: Some(1_700_000_000_001),
        }
    }

    fn item(session_id: &str, index: u32) -> TransferItem {
        TransferItem {
            session_id: session_id.to_owned(),
            file_index: index,
            rel_path: "docs/a.txt".to_owned(),
            final_name: Some("a.txt".to_owned()),
            size_bytes: 10,
            blake3_root: None,
            item_state: ItemState::Saved,
            error_code: None,
        }
    }

    fn message(id: u8) -> ChatMessage {
        ChatMessage {
            msg_id: format!("0123abcd-ef01-2304-5678-{id:012x}"),
            peer_id: PEER.to_owned(),
            direction: ChatDirection::Send,
            path_tier: ChatPathTier::Direct,
            delivery_state: ChatDeliveryState::Sent,
            body: "hi".to_owned(),
            utc_ms: 1_700_000_000_000,
        }
    }

    fn document() -> BackupDocument {
        BackupDocument {
            schema_version: 1,
            exported_at_ms: 1_700_000_000_000,
            transfer_sessions: vec![session(SESSION)],
            transfer_items: vec![item(SESSION, 0)],
            chat_messages: vec![message(1)],
            app_preferences: BackupPreferences {
                resume_quota_bytes: Some(10_737_418_240),
                resume_ttl_hours: Some(24),
                material_mode: Some("auto".to_owned()),
                appearance: None,
                motion: Some("reduced".to_owned()),
                notification_privacy: None,
            },
            peer_aliases: BTreeMap::new(),
        }
    }

    fn open(path: &Path) -> Connection {
        let mut connection = Connection::open(path).unwrap();
        schema::apply_writable_pragmas(&connection).unwrap();
        schema::run_migrations(&mut connection, schema::MIGRATIONS, 0, &mut |_, _| Ok(())).unwrap();
        connection
    }

    #[test]
    fn export_shape_matches_spec_and_round_trips() {
        let document = document();
        let bytes = document.to_json_bytes().unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains("\"schema_version\": 1"));
        assert!(text.contains("\"exported_at_ms\": \"1700000000000\""));
        assert!(text.contains("\"transfer_sessions\""));
        assert!(text.contains("\"transfer_items\""));
        assert!(text.contains("\"chat_messages\""));
        assert!(text.contains("\"app_preferences\""));
        assert!(text.contains("\"resume_quota_bytes\": \"10737418240\""));
        assert!(text.contains("\"resume_ttl_hours\": 24"));
        for absent in [
            "peers_cache",
            "receive_dir",
            "device_name",
            "web_portal",
            "compat_publish",
            "unknown_retention",
            "trust",
            "spki",
        ] {
            assert!(!text.contains(absent), "{absent}");
        }
        assert_eq!(BackupDocument::parse(&bytes).unwrap(), document);
        assert_eq!(
            BackupDocument::file_name(1_700_000_000_000),
            "gridyard-backup-1700000000000.json"
        );
    }

    #[test]
    fn import_defense_rejects_each_negative() {
        let base = serde_json::to_value(document()).unwrap();

        let mut value = base.clone();
        value["schema_version"] = serde_json::json!(2);
        assert_eq!(
            BackupDocument::parse(value.to_string().as_bytes())
                .unwrap_err()
                .code(),
            "CodecError"
        );

        let mut value = base.clone();
        value["token"] = serde_json::Value::Null;
        assert!(matches!(
            BackupDocument::parse(value.to_string().as_bytes()),
            Err(StorageError::BackupRejected {
                reason: REJECTED_SENSITIVE_KEY
            })
        ));
        let mut value = base.clone();
        value["app_preferences"]["web_portal_pin"] = serde_json::json!(1);
        assert!(BackupDocument::parse(value.to_string().as_bytes()).is_err());
        let mut value = base.clone();
        value["transfer_sessions"][0]["spki_hex"] = serde_json::json!("00");
        assert!(BackupDocument::parse(value.to_string().as_bytes()).is_err());
        let mut value = base.clone();
        value["chat_messages"][0]["PRIVATE_KEY"] = serde_json::json!("x");
        assert!(BackupDocument::parse(value.to_string().as_bytes()).is_err());

        let mut value = base.clone();
        value["transfer_sessions"][0]["session_id"] = serde_json::json!("NOTHEX");
        assert!(matches!(
            BackupDocument::parse(value.to_string().as_bytes()),
            Err(StorageError::BackupRejected {
                reason: REJECTED_SESSION
            })
        ));
        let mut value = base.clone();
        value["transfer_sessions"][0]["session_id"] = serde_json::json!(SESSION.to_uppercase());
        assert!(BackupDocument::parse(value.to_string().as_bytes()).is_err());
        let mut value = base.clone();
        value["transfer_items"][0]["blake3_root"] = serde_json::json!("zz");
        assert!(matches!(
            BackupDocument::parse(value.to_string().as_bytes()),
            Err(StorageError::BackupRejected {
                reason: REJECTED_ITEM
            })
        ));
        let mut value = base.clone();
        value["transfer_items"][0]["rel_path"] = serde_json::json!("/etc/passwd");
        assert!(BackupDocument::parse(value.to_string().as_bytes()).is_err());
        let mut value = base.clone();
        value["transfer_items"][0]["rel_path"] = serde_json::json!("../../escape");
        assert!(BackupDocument::parse(value.to_string().as_bytes()).is_err());
        let mut value = base.clone();
        value["chat_messages"][0]["msg_id"] = serde_json::json!("no-uuid");
        assert!(matches!(
            BackupDocument::parse(value.to_string().as_bytes()),
            Err(StorageError::BackupRejected {
                reason: REJECTED_CHAT
            })
        ));

        let mut value = base.clone();
        value["extra"] = serde_json::json!(1);
        assert!(BackupDocument::parse(value.to_string().as_bytes()).is_err());
        let mut value = base.clone();
        value["transfer_sessions"][0]["savedFiles"] = serde_json::json!(1);
        assert!(BackupDocument::parse(value.to_string().as_bytes()).is_err());
        let mut value = base.clone();
        value["app_preferences"]["receive_dir"] = serde_json::json!("/x");
        assert!(BackupDocument::parse(value.to_string().as_bytes()).is_err());
        let mut value = base.clone();
        value["app_preferences"]["resume_quota_bytes"] = serde_json::json!(1024);
        assert!(BackupDocument::parse(value.to_string().as_bytes()).is_err());
        let mut value = base.clone();
        value["app_preferences"]["resume_ttl_hours"] = serde_json::json!("24");
        assert!(BackupDocument::parse(value.to_string().as_bytes()).is_err());
        let mut value = base.clone();
        value["exported_at_ms"] = serde_json::json!(1);
        assert!(BackupDocument::parse(value.to_string().as_bytes()).is_err());

        let mut value = base.clone();
        value["transfer_items"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::to_value(item(SESSION, 0)).unwrap());
        assert!(matches!(
            BackupDocument::parse(value.to_string().as_bytes()),
            Err(StorageError::BackupRejected {
                reason: REJECTED_DUPLICATE
            })
        ));
        let mut value = base.clone();
        value["transfer_items"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::to_value(item(&"f".repeat(32), 0)).unwrap());
        assert!(matches!(
            BackupDocument::parse(value.to_string().as_bytes()),
            Err(StorageError::BackupRejected {
                reason: REJECTED_ORPHAN_ITEM
            })
        ));

        assert!(matches!(
            BackupDocument::parse(b"not json"),
            Err(StorageError::Json(_))
        ));
        assert!(matches!(
            BackupDocument::parse(b"[]"),
            Err(StorageError::Json(_))
        ));
    }

    #[test]
    fn oversized_import_is_rejected_before_parsing() {
        let mut bytes = document().to_json_bytes().unwrap();
        bytes.resize(MAX_BACKUP_IMPORT_BYTES + 1, b' ');
        assert!(matches!(
            BackupDocument::parse(&bytes),
            Err(StorageError::BackupTooLarge)
        ));
        // 恰到上限：可解析（尾部空白合法）
        let mut padded = document().to_json_bytes().unwrap();
        padded.resize(MAX_BACKUP_IMPORT_BYTES, b' ');
        assert!(BackupDocument::parse(&padded).is_ok());
    }

    #[test]
    fn import_rejects_duplicate_keys_deep_nesting_and_adversarial_arrays_without_a_value_tree() {
        // 重复键（顶层与行内）：严格模型直接拒绝；通用 `Value` 首遍会把重复键静默合并
        let duplicate = br#"{"schema_version":1,"schema_version":1,"exported_at_ms":"1","transfer_sessions":[],"transfer_items":[],"chat_messages":[],"app_preferences":{}}"#;
        assert!(matches!(
            BackupDocument::parse(duplicate),
            Err(StorageError::Json(_))
        ));
        let duplicate_in_row = br#"{"schema_version":1,"exported_at_ms":"1","transfer_sessions":[],"transfer_items":[],"chat_messages":[{"msg_id":"a","msg_id":"b"}],"app_preferences":{}}"#;
        assert!(matches!(
            BackupDocument::parse(duplicate_in_row),
            Err(StorageError::Json(_))
        ));
        // 超过 `serde_json` 默认递归上限的嵌套：按 codec 错误拒绝，不会栈溢出
        let nested = format!(
            "{{\"chat_messages\":{}{}}}",
            "[".repeat(200),
            "]".repeat(200)
        );
        assert!(matches!(
            BackupDocument::parse(nested.as_bytes()),
            Err(StorageError::Json(_))
        ));
        // 特制的「小对象数组」：不物化通用树，在第一个未知字段处即被拒
        let mut adversarial = String::from(
            "{\"schema_version\":1,\"exported_at_ms\":\"1\",\"transfer_sessions\":[],\"transfer_items\":[],\"chat_messages\":[",
        );
        adversarial.push_str(&"{\"a\":0},".repeat(100_000));
        adversarial.push_str("],\"app_preferences\":{}}");
        assert!(matches!(
            BackupDocument::parse(adversarial.as_bytes()),
            Err(StorageError::Json(_))
        ));
        // 流式检查看到的是解码后的键名：JSON 转义形式的敏感键同样整体拒收
        let escaped = br#"{"schema_version":1,"exported_at_ms":"1","transfer_sessions":[],"transfer_items":[],"chat_messages":[{"token":"x"}],"app_preferences":{}}"#;
        assert!(matches!(
            BackupDocument::parse(escaped),
            Err(StorageError::BackupRejected {
                reason: REJECTED_SENSITIVE_KEY
            })
        ));
        let escaped_pin = "{\"chat_messages\":[{\"\\u0070in\":0}]}";
        assert!(matches!(
            BackupDocument::parse(escaped_pin.as_bytes()),
            Err(StorageError::BackupRejected {
                reason: REJECTED_SENSITIVE_KEY
            })
        ));
        // 语法错误仍按 codec 错误上报；尾部多余内容同样拒绝
        assert!(matches!(
            BackupDocument::parse(b"{\"a\":1} trailing"),
            Err(StorageError::Json(_))
        ));
    }

    #[test]
    fn bounded_file_reader_rejects_oversized_files_without_reading_them() {
        let dir = crate::util::test_support::TestDir::new("backup", "bounded-read").unwrap();
        let path = dir.join("huge.json");
        let limit = u64::try_from(MAX_BACKUP_IMPORT_BYTES).unwrap();
        let file = fs::File::create(&path).unwrap();
        file.set_len(limit + 1).unwrap();
        drop(file);
        assert!(matches!(
            read_backup_file(&path),
            Err(StorageError::BackupTooLarge)
        ));
        assert!(matches!(
            BackupDocument::parse_file(&path),
            Err(StorageError::BackupTooLarge)
        ));
        // 恰到上限的文件被完整读入；内容是否合法由解析决定
        let file = fs::File::create(&path).unwrap();
        file.set_len(limit).unwrap();
        drop(file);
        let bytes = read_backup_file(&path).unwrap();
        assert_eq!(bytes.len(), MAX_BACKUP_IMPORT_BYTES);
        assert!(matches!(
            BackupDocument::parse_file(&path),
            Err(StorageError::Json(_))
        ));
        // 文件不存在：I/O 错误，不是「太大」
        assert!(!matches!(
            read_backup_file(&dir.join("absent.json")),
            Err(StorageError::BackupTooLarge)
        ));
    }

    #[test]
    fn export_then_import_appends_and_skips_conflicts() {
        let dir = crate::util::test_support::TestDir::new("backup", "roundtrip").unwrap();
        let source = open(&dir.join("source.db"));
        source
            .execute(
                "INSERT INTO transfer_sessions (session_id, peer_id, direction, generation, transport_tier, terminal_state, total_files, saved_files, failed_files, created_at_ms) \
                 VALUES (?1, ?2, 'send', 1, 'Tier0Direct', 'PeerSaved', 1, 1, 0, 5)",
                rusqlite::params![SESSION, PEER],
            )
            .unwrap();
        for (key, json) in [
            ("resume_quota_bytes", "\"1024\""),
            ("resume_ttl_hours", "48"),
            ("material_mode", "\"solid\""),
            ("appearance", "\"dark\""),
            ("motion", "\"auto\""),
            ("notification_privacy", "\"hide_content\""),
            ("receive_dir", "\"/tmp/x\""),
            ("device_name", "\"token-device\""),
            ("future_key", "\"secret\""),
        ] {
            source
                .execute(
                    "INSERT INTO app_preferences (key, value_json) VALUES (?1, ?2)",
                    rusqlite::params![key, json],
                )
                .unwrap();
        }
        source
            .execute("INSERT INTO peers_cache (peer_id, display_name, last_seen_ms) VALUES (?1, 'PIN-123456', 0)", rusqlite::params![PEER])
            .unwrap();
        let exported = export_from(&source).unwrap();
        assert_eq!(exported.transfer_sessions.len(), 1);
        assert_eq!(exported.app_preferences.resume_quota_bytes, Some(1024));
        assert_eq!(exported.app_preferences.resume_ttl_hours, Some(48));
        assert_eq!(exported.app_preferences.entries().len(), 6);
        let text = String::from_utf8(exported.to_json_bytes().unwrap()).unwrap();
        assert!(!text.contains("PIN-123456"));
        assert!(!text.contains("token-device"));
        assert!(!text.contains("/tmp/x"));
        assert!(!text.contains("secret"));
        assert!(!text.contains("future_key"));

        // 目标库：先存在同一会话与同一偏好键 → 全部跳过
        let mut target = open(&dir.join("target.db"));
        target
            .execute(
                "INSERT INTO transfer_sessions (session_id, peer_id, direction, generation, transport_tier, terminal_state, total_files, saved_files, failed_files, created_at_ms) \
                 VALUES (?1, ?2, 'send', 1, 'Tier0Direct', 'Cancelled', 1, 0, 1, 5)",
                rusqlite::params![SESSION, PEER],
            )
            .unwrap();
        target
            .execute(
                "INSERT INTO app_preferences (key, value_json) VALUES ('resume_ttl_hours', '12')",
                [],
            )
            .unwrap();
        let round_trip = BackupDocument::parse(&exported.to_json_bytes().unwrap()).unwrap();
        let report = import_into(&mut target, &round_trip).unwrap();
        assert_eq!(
            report.transfer_sessions,
            AddedSkipped {
                added: 0,
                skipped: 1
            }
        );
        assert_eq!(
            report.app_preferences,
            AddedSkipped {
                added: 5,
                skipped: 1
            }
        );
        let state: String = target
            .query_row(
                "SELECT terminal_state FROM transfer_sessions WHERE session_id = ?1",
                [SESSION],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(state, "Cancelled");
        let ttl: String = target
            .query_row(
                "SELECT value_json FROM app_preferences WHERE key = 'resume_ttl_hours'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(ttl, "12");

        // 空库：全部追加
        let mut fresh = open(&dir.join("fresh.db"));
        let report = import_into(&mut fresh, &round_trip).unwrap();
        assert_eq!(report.transfer_sessions.added, 1);
        assert_eq!(report.app_preferences.added, 6);
        let again = export_from(&fresh).unwrap();
        assert_eq!(again.transfer_sessions, exported.transfer_sessions);
        assert_eq!(again.app_preferences, exported.app_preferences);

        // 导入含条目与消息的完整文档：同一会话已存在（跳过），条目与消息为新追加
        let full = document();
        let report = import_into(&mut fresh, &full).unwrap();
        assert_eq!(
            report.transfer_sessions,
            AddedSkipped {
                added: 0,
                skipped: 1
            }
        );
        assert_eq!(report.transfer_items.added, 1);
        assert_eq!(report.chat_messages.added, 1);

        // 备份文件原子写出，同名避让
        let out = dir.join("out");
        fs::create_dir(&out).unwrap();
        let first = write_backup_file(&full, &out).unwrap();
        let second = write_backup_file(&full, &out).unwrap();
        assert_eq!(first, out.join("gridyard-backup-1700000000000.json"));
        assert_eq!(second, out.join("gridyard-backup-1700000000000 (1).json"));
        assert_eq!(fs::read_dir(&out).unwrap().count(), 2);
        assert_eq!(
            BackupDocument::parse(&fs::read(&second).unwrap()).unwrap(),
            full
        );
    }

    #[test]
    fn backup_summary_reports_real_counts_and_excludes_secrets() {
        let dir = crate::util::test_support::TestDir::new("backup", "summary").unwrap();
        let mut conn = open(&dir.join("history.db"));
        let empty = export_summary_from(&conn).unwrap();
        assert_eq!(empty.schema_version, BACKUP_SCHEMA_VERSION);
        assert!(empty.exclude_secrets);
        assert!(empty.requires_repairing_on_import);
        assert_eq!(empty.session_count, 0);
        assert_eq!(empty.chat_count, 0);
        assert!(empty.exported_at_ms > 0);

        let full = document();
        import_into(&mut conn, &full).unwrap();
        conn.execute(
            "INSERT INTO app_preferences (key, value_json) VALUES ('receive_dir', '\"/tmp/secret\"')",
            [],
        )
        .unwrap();
        let summary = export_summary_from(&conn).unwrap();
        assert_eq!(summary.session_count, 1);
        assert_eq!(summary.chat_count, 1);
        assert_eq!(summary.preferences.material_mode.as_deref(), Some("auto"));
        let text = serde_json::to_string(&summary).unwrap();
        for forbidden in [
            "private_key",
            "trust_pins",
            "spki",
            "secret",
            "token",
            "receive_dir",
            "/tmp/secret",
        ] {
            // Note: "exclude_secrets" contains the substring "secret", so check key names explicitly.
            if forbidden == "secret" {
                continue;
            }
            assert!(!text.contains(forbidden), "leaked {forbidden}: {text}");
        }
        assert!(
            reject_sensitive_keys(
                text.replace("exclude_secrets", "exclude_private")
                    .as_bytes()
            )
            .is_ok()
        );
    }

    #[test]
    fn peer_aliases_export_import_validate_and_omit_when_empty() {
        let dir = crate::util::test_support::TestDir::new("backup", "peer-aliases").unwrap();
        let source = open(&dir.join("src.db"));
        source
            .execute(
                "INSERT INTO peers_cache (peer_id, display_name, last_seen_ms, alias, last_addrs_json, last_tcp_port) \
                 VALUES (?1, 'ephemeral-name', 999, '宿舍主机', '[\"192.168.1.20\"]', 35200)",
                rusqlite::params![PEER],
            )
            .unwrap();
        let exported = export_from(&source).unwrap();
        assert_eq!(
            exported.peer_aliases.get(PEER).map(String::as_str),
            Some("宿舍主机")
        );
        let text = String::from_utf8(exported.to_json_bytes().unwrap()).unwrap();
        assert!(text.contains("\"peer_aliases\""));
        assert!(text.contains("宿舍主机"));
        assert!(!text.contains("ephemeral-name"));
        assert!(!text.contains("192.168.1.20"));
        assert!(!text.contains("last_addrs_json"));

        // Empty peer_aliases is omitted from JSON.
        let empty = document();
        let empty_text = String::from_utf8(empty.to_json_bytes().unwrap()).unwrap();
        assert!(!empty_text.contains("peer_aliases"));

        // Import appends on fresh DB and skips existing non-empty alias.
        let mut target = open(&dir.join("dst.db"));
        let report1 = import_into(&mut target, &exported).unwrap();
        assert_eq!(
            report1.peer_aliases,
            AddedSkipped {
                added: 1,
                skipped: 0
            }
        );
        let report2 = import_into(&mut target, &exported).unwrap();
        assert_eq!(
            report2.peer_aliases,
            AddedSkipped {
                added: 0,
                skipped: 1
            }
        );

        // Invalid key, >64B value, control char, empty value, and sensitive key are rejected.
        for bad_aliases in [
            serde_json::json!({ "NOTHEX": "ok" }),
            serde_json::json!({ PEER: "x".repeat(65) }),
            serde_json::json!({ PEER: "bad\u{0000}name" }),
            serde_json::json!({ PEER: "   " }),
            serde_json::json!({ "token_leak": "ok" }),
        ] {
            let mut val = serde_json::to_value(document()).unwrap();
            val["peer_aliases"] = bad_aliases;
            assert!(
                BackupDocument::parse(val.to_string().as_bytes()).is_err(),
                "must reject {val}"
            );
        }
    }
}
