// SPDX-License-Identifier: MIT OR Apache-2.0
//! 错误类型与 `02` §2.2 规范码映射。
//!
//! 两个错误类型都保持小巧（`Copy` / 指针级），以满足 `clippy::result_large_err`；
//! [`StorageError::code`] / [`TrustError::code`] 给出全仓统一的 ASCII 规范码，供上层查
//! `error_catalog`。`Display` 只输出规范码与不含路径、不含秘密的固定说明（`02` §1 零信息泄露）；
//! 底层 `io` / `rusqlite` 文本只经 `source()` 进入脱敏日志。
//!
//! 规范码取值全部来自 `02` §2.2 的 53 码闭集，本 crate 不新增任何码。规范码未覆盖的内部情形
//! （调用方传入非法参数、写命令被只读降级拒绝、Actor 已停机、通用存储后端失败）按语义取最接近的
//! 规范码，并在各变体文档中逐条注明——这些情形属内部不变量，正常流程不会到达 UI。

use std::fmt;
use std::io;

use gridyard_fs_atomic::{LockError, PublishError, StateFileError};
use thiserror::Error;

/// `TrustRequired` 的 `detail` 限定符（`02` §2.2：仅 `Untrusted` / `Pending` / `Revoked` 三值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrustRequiredDetail {
    /// 尚未配对（无记录或 `state = Untrusted`）。
    Untrusted,
    /// 信任确认尚未完成（`state = Pending`）。
    Pending,
    /// 信任已被吊销（`state = Revoked`）。
    Revoked,
}

impl TrustRequiredDetail {
    /// 规范 `detail` 字符串。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Untrusted => "Untrusted",
            Self::Pending => "Pending",
            Self::Revoked => "Revoked",
        }
    }
}

/// 信任库访问错误（`trust-pairing` 层，`02` §2.2 / §3）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum TrustError {
    /// 信任库处于 `StoreCorruptOrUnreadable`：加载/解析/版本/长度失败，或无法安全写入。
    #[error("TrustPinsCorrupted: the trust store is corrupt or unreadable")]
    Corrupted,
    /// 对端未处于 `TrustedMatch`（`NotPaired` 的三种条目态），已被阻断。
    #[error("TrustRequired: {}", detail.as_str())]
    Required {
        /// 被阻断的具体原因。
        detail: TrustRequiredDetail,
    },
    /// 呈交公钥与钉扎不符，或对端已处于 `TrustedMismatch`（错配锁定，含落盘失败后的内存锁定）。
    #[error("TrustMismatch: the presented public key does not match the pinned key")]
    Mismatch,
    /// 错配锁定已置入内存但落盘失败；内存保持锁定，禁放行。
    #[error("TrustMismatchPersistFailed: the mismatch lock could not be persisted")]
    MismatchPersistFailed,
    /// 调用方传入的 `peer_id` / `spki_hex` 不合法（非 64 位小写 hex）。内部不变量：取最接近的
    /// 规范码 `ProtocolViolation`（字段级违约）。
    #[error("ProtocolViolation: malformed trust argument")]
    InvalidArgument,
    /// 信任库 Actor 已停机（仅在停机竞争中出现）：fail-closed 一律拒绝。规范码闭集无专属码，取
    /// `TrustPinsCorrupted`（「已停用所有自动信任」的语义）。
    #[error("TrustPinsCorrupted: the trust actor is shutting down")]
    Unavailable,
}

impl TrustError {
    /// 对应的 `02` §2.2 规范码。
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Corrupted => "TrustPinsCorrupted",
            Self::Required { .. } => "TrustRequired",
            Self::Mismatch => "TrustMismatch",
            Self::MismatchPersistFailed => "TrustMismatchPersistFailed",
            Self::InvalidArgument => "ProtocolViolation",
            Self::Unavailable => "TrustPinsCorrupted",
        }
    }
}

/// 历史库损坏的具体触发原因（`03` §4 触发集 + 仅上报不隔离的两类）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CorruptReason {
    /// 文件头自检或 `SQLITE_NOTADB`：主库不是 SQLite 数据库。
    NotADatabase,
    /// 打开、自检或迁移期间返回 `SQLITE_CORRUPT`。
    SqliteCorrupt,
    /// 启动 `PRAGMA quick_check` 不返回 `ok`。
    QuickCheckFailed,
    /// 迁移前快照（`VACUUM INTO`）失败。
    SnapshotFailed,
    /// 迁移执行失败（任一版本事务未提交）。
    MigrationFailed,
    /// `user_version` 与 `schema_migrations` / 表集合不一致。
    SchemaInconsistent,
    /// PRAGMA 读回与规格不符（仅上报，不隔离：数据库本身未必损坏）。
    PragmaMismatch,
    /// 三元组隔离未完成，已整体中止且未重建（fail-closed）。
    IsolationFailed,
    /// 隔离已完成，但重建空库并迁移失败。
    RebuildFailed,
}

/// 存储层错误；[`StorageError::code`] 给出 `02` §2.2 规范码。
///
/// 可 `Clone`：底层错误源以 `Arc` 共享（`io::Error` / `rusqlite::Error` / `serde_json::Error` 自身
/// 不可克隆），因此本类型的 `Display` / `Error` 手写而非派生。`Display` 只输出规范码与固定说明。
#[derive(Debug, Clone)]
pub enum StorageError {
    /// 另一个进程已持有单实例锁（打开任何库之前即返回）。
    AnotherInstanceRunning,
    /// 历史库损坏、不可读或迁移失败；`reason` 说明是否已完成三元组隔离与重建。
    HistoryStoreCorrupt {
        /// 触发原因。
        reason: CorruptReason,
    },
    /// 历史库以只读降级打开（由更高版本创建），拒绝一切写入。规范码闭集无专属码，取最接近的
    /// `IoError`；上层应以打开报告中的只读降级状态为准，不应把本错误直接呈现给用户。
    HistoryReadOnly,
    /// 信任库错误，原样透传。
    Trust(TrustError),
    /// 兼容发布模式复制中途崩溃，最终文件名下遗留半成品。仅由上层依据打开报告构造，用于统一
    /// 查表；`Display` 不输出目标路径。
    CompatPublishIncomplete,
    /// 无覆盖发布遇目标已存在且序号重试耗尽。
    Collision,
    /// 应用自有状态文件路径校验未通过。
    OwnedStatePathRejected,
    /// 目标文件系统既不支持无覆盖原子改名也不支持硬链。
    DiskPublishUnsupportedFs,
    /// 当前平台不支持安全原子发布。
    UnsupportedPlatform,
    /// 硬链已发布但暂存源未能清理（目标保留，严禁回滚删除）。
    PublishedButSourceRetained,
    /// 磁盘空间不足。
    DiskFull,
    /// 没有写入权限。
    PermissionDenied,
    /// 调用方传入的字段值不合法（参数为字段名，不含字段值）。内部不变量：取最接近的规范码
    /// `ProtocolViolation`（字段级违约）。
    InvalidArgument {
        /// 不合法的字段名。
        field: &'static str,
    },
    /// 写入违反了数据库约束（外键、唯一、CHECK）。内部不变量：取最接近的规范码 `ProtocolViolation`。
    Constraint,
    /// 备份导入被整体拒收（参数为固定的拒收原因，不含导入内容）。取规范码 `CodecError`
    /// （数据格式解析失败）。
    BackupRejected {
        /// 拒收原因（固定文本）。
        reason: &'static str,
    },
    /// 备份导入文件超过 `64 MiB` 上限。取规范码 `PayloadTooLarge`。
    BackupTooLarge,
    /// 历史库 Actor 已停机，命令未被受理。内部情形：取规范码 `IoError`。
    HistoryActorClosed,
    /// 历史库 Actor 未回执即退出（线程异常终止）。内部情形：取规范码 `IoError`。
    HistoryActorFailed,
    /// 底层 OS 错误（已按类别细分出 `PermissionDenied` / `DiskFull`）。
    Io(std::sync::Arc<io::Error>),
    /// 其他 `rusqlite` 错误（损坏、磁盘满、权限、约束已先行细分）。
    Sqlite(std::sync::Arc<rusqlite::Error>),
    /// JSON 编解码或严格值类型校验失败。取规范码 `CodecError`。
    Json(std::sync::Arc<serde_json::Error>),
}

impl StorageError {
    /// 对应的 `02` §2.2 规范码。
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::AnotherInstanceRunning => "AnotherInstanceRunning",
            Self::HistoryStoreCorrupt { .. } => "HistoryStoreCorrupt",
            Self::HistoryReadOnly => "IoError",
            Self::Trust(error) => error.code(),
            Self::CompatPublishIncomplete => "CompatPublishIncomplete",
            Self::Collision => "Collision",
            Self::OwnedStatePathRejected => "OwnedStatePathRejected",
            Self::DiskPublishUnsupportedFs => "DiskPublishUnsupportedFs",
            Self::UnsupportedPlatform => "UnsupportedPlatform",
            Self::PublishedButSourceRetained => "PublishedButSourceRetained",
            Self::DiskFull => "DiskFull",
            Self::PermissionDenied => "PermissionDenied",
            Self::InvalidArgument { .. } | Self::Constraint => "ProtocolViolation",
            Self::BackupRejected { .. } => "CodecError",
            Self::BackupTooLarge => "PayloadTooLarge",
            Self::HistoryActorClosed | Self::HistoryActorFailed => "IoError",
            Self::Io(_) | Self::Sqlite(_) => "IoError",
            Self::Json(_) => "CodecError",
        }
    }
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AnotherInstanceRunning => f.write_str("AnotherInstanceRunning"),
            Self::HistoryStoreCorrupt { reason } => write!(f, "HistoryStoreCorrupt: {reason:?}"),
            Self::HistoryReadOnly => f.write_str("IoError: the history store is open read-only"),
            Self::Trust(error) => fmt::Display::fmt(error, f),
            Self::CompatPublishIncomplete => f.write_str("CompatPublishIncomplete"),
            Self::Collision => f.write_str("Collision"),
            Self::OwnedStatePathRejected => f.write_str("OwnedStatePathRejected"),
            Self::DiskPublishUnsupportedFs => f.write_str("DiskPublishUnsupportedFs"),
            Self::UnsupportedPlatform => f.write_str("UnsupportedPlatform"),
            Self::PublishedButSourceRetained => f.write_str("PublishedButSourceRetained"),
            Self::DiskFull => f.write_str("DiskFull"),
            Self::PermissionDenied => f.write_str("PermissionDenied"),
            Self::InvalidArgument { field } => {
                write!(f, "ProtocolViolation: invalid storage argument {field:?}")
            }
            Self::Constraint => f.write_str("ProtocolViolation: database constraint violated"),
            Self::BackupRejected { reason } => write!(f, "CodecError: backup rejected ({reason})"),
            Self::BackupTooLarge => {
                f.write_str("PayloadTooLarge: backup exceeds the import size limit")
            }
            Self::HistoryActorClosed => f.write_str("IoError: the history actor is shutting down"),
            Self::HistoryActorFailed => {
                f.write_str("IoError: the history actor stopped without replying")
            }
            Self::Io(_) => f.write_str("IoError: underlying os error"),
            Self::Sqlite(_) => f.write_str("IoError: sqlite returned an error"),
            Self::Json(_) => f.write_str("CodecError: json encode or decode failed"),
        }
    }
}

impl std::error::Error for StorageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Trust(error) => Some(error),
            Self::Io(error) => Some(error.as_ref()),
            Self::Sqlite(error) => Some(error.as_ref()),
            Self::Json(error) => Some(error.as_ref()),
            _ => None,
        }
    }
}

impl From<io::Error> for StorageError {
    fn from(value: io::Error) -> Self {
        match value.kind() {
            io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            io::ErrorKind::StorageFull => Self::DiskFull,
            _ => Self::Io(std::sync::Arc::new(value)),
        }
    }
}

impl From<rusqlite::Error> for StorageError {
    fn from(value: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode;
        match value.sqlite_error_code() {
            Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => {
                Self::HistoryStoreCorrupt {
                    reason: CorruptReason::SqliteCorrupt,
                }
            }
            Some(ErrorCode::DiskFull) => Self::DiskFull,
            Some(ErrorCode::PermissionDenied) => Self::PermissionDenied,
            Some(ErrorCode::ConstraintViolation) => Self::Constraint,
            _ => Self::Sqlite(std::sync::Arc::new(value)),
        }
    }
}

impl From<PublishError> for StorageError {
    fn from(value: PublishError) -> Self {
        match value {
            PublishError::Collision => Self::Collision,
            PublishError::DiskPublishUnsupportedFs => Self::DiskPublishUnsupportedFs,
            PublishError::UnsupportedPlatform => Self::UnsupportedPlatform,
            PublishError::PublishedButSourceRetained(_) => Self::PublishedButSourceRetained,
            PublishError::Io(error) => Self::from(error),
        }
    }
}

impl From<StateFileError> for StorageError {
    fn from(value: StateFileError) -> Self {
        match value {
            StateFileError::OwnedStatePathRejected => Self::OwnedStatePathRejected,
            StateFileError::Io(error) => Self::from(error),
        }
    }
}

impl From<LockError> for StorageError {
    fn from(value: LockError) -> Self {
        match value {
            LockError::AnotherInstanceRunning => Self::AnotherInstanceRunning,
            LockError::Io(error) => Self::from(error),
        }
    }
}

impl From<serde_json::Error> for StorageError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(std::sync::Arc::new(value))
    }
}

impl From<TrustError> for StorageError {
    fn from(value: TrustError) -> Self {
        Self::Trust(value)
    }
}

/// 构造字段级非法参数错误。
pub(crate) fn invalid_argument(field: &'static str) -> StorageError {
    StorageError::InvalidArgument { field }
}

/// 把 `u64` 转为 SQLite `INTEGER`（`03` §3.1：Rust 侧必须校验，禁止依赖数据库约束拦截）。
pub(crate) fn wide(value: u64, field: &'static str) -> Result<i64, StorageError> {
    i64::try_from(value).map_err(|_| invalid_argument(field))
}

/// 把 SQLite `INTEGER` 读回为 `u64`；负数按损坏数据处理。
pub(crate) fn unwide(value: i64, column: usize) -> rusqlite::Result<u64> {
    u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(column, value))
}

/// 已完成隔离的三元组信息（打开报告用，只含文件名，不含绝对路径）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarantineInfo {
    /// 同一事件共用的 Unix 毫秒时间戳。
    pub ts_ms: u64,
    /// 同一事件共用的进程级序号。
    pub seq: u64,
    /// 实际被隔离的文件名（主库、`-wal`、`-shm` 中存在者，按此顺序）。
    pub file_names: Vec<String>,
}

/// 历史库不可用（fail-closed）的详情：规范错误、不含路径的说明文本，以及（若已完成隔离）被隔离
/// 的文件。
#[derive(Debug, Clone, Error)]
#[error("{error}; {detail}")]
pub struct HistoryFailure {
    /// 上报的错误（通常为 `HistoryStoreCorrupt`）。
    #[source]
    pub error: StorageError,
    /// 不含绝对路径与秘密的说明文本。
    pub detail: String,
    /// 三元组隔离已成功但后续重建失败时的隔离文件；其余为 `None`。
    pub quarantine: Option<QuarantineInfo>,
}
