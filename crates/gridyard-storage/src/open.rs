// SPDX-License-Identifier: MIT OR Apache-2.0
//! 历史库打开流程（`03` §1、§3.3、§4）：PRAGMA、启动自检、迁移、损坏三元组隔离与重建、降级只读。
//!
//! 一次打开尝试的步骤与失败处置：
//!
//! | 步骤 | 失败 | 处置 |
//! | :--- | :--- | :--- |
//! | 主库文件头自检（不打开 SQLite） | 不是数据库 | `03` §4 触发：隔离重建 |
//! | `journal_mode = WAL` 等 5 项 PRAGMA 并读回 | 读回不符 | `HistoryStoreCorrupt`，不隔离（库未必损坏） |
//! | `PRAGMA quick_check` | 不返回 `ok` / `SQLITE_CORRUPT` / `SQLITE_NOTADB` | 隔离重建 |
//! | 迁移 / 版本一致性 | 库自身问题（SQL 错误、约束、结构不符） | 隔离重建 |
//! | 同上 | 环境类错误（磁盘满、权限、I/O、快照失败） | 上报，不隔离 |
//! | `user_version` 高于本构建 | — | 降级只读打开，任何失败都只上报、绝不隔离 |
//!
//! 隔离流程：关闭连接（不做关闭时 checkpoint，保留 `-wal` / `-shm` 原样）→ 三元组同序号隔离 →
//! `sync_dir` → 重建空库并迁移。任一步失败即整体中止：不删除任何原文件、不重建，历史不可用但
//! 传输与信任照常。全程不读不写 `trust_pins.json`。
//!
//! 主库不存在而 `-wal` / `-shm` 仍在（隔离在主库改名之后中断的残留）时，新建空库之前先把残留侧车
//! 另行隔离并在打开报告中上报，隔离不了即 fail-closed。主库与侧车在 Unix 下一律收紧为 `0600`。

use std::path::Path;

use rusqlite::config::DbConfig;
use rusqlite::{Connection, ErrorCode, OpenFlags};

use crate::corrupt::{self, Quarantined};
use crate::error::{CorruptReason, HistoryFailure, QuarantineInfo, StorageError};
use crate::schema::{self, BringUp, BringUpError, LATEST_SCHEMA_VERSION};
use crate::util::{DB_FILE_NAME, DB_SHM_NAME, DB_WAL_NAME, path_exists, restrict_to_owner};

/// 说明文本的截断长度（不含路径，只取 SQLite 给出的首行信息）。
const DETAIL_CHARS: usize = 512;
/// 主库缺失而侧车残留时的说明前缀。
const LEFTOVER_DETAIL: &str =
    "the main database is absent while -wal/-shm remain (an interrupted quarantine)";

/// 历史库打开后的状态（打开报告）。
#[derive(Debug, Clone)]
pub enum HistoryStatus {
    /// 正常读写；`created` 表示本次打开新建了空库。
    ReadWrite {
        /// 是否为本次新建。
        created: bool,
    },
    /// 降级只读：库由更高版本创建（`user_version` 高于本构建），不迁移、不写；传输与信任不受影响。
    ReadOnlyDowngrade {
        /// 库的 `user_version`。
        user_version: u32,
    },
    /// 打开时发现损坏，已三元组隔离并重建空库（历史列表已重置，隔离文件不自动回收）。
    IsolatedAndRebuilt {
        /// 触发原因。
        reason: CorruptReason,
        /// 不含路径的说明。
        detail: String,
        /// 实际被隔离的文件。
        quarantine: QuarantineInfo,
    },
    /// 历史库不可用（fail-closed）；传输与信任照常。
    Unavailable(Box<HistoryFailure>),
}

impl HistoryStatus {
    /// 历史库不可用时应上报的规范码；可用时为 `None`。
    #[must_use]
    pub fn unavailable_code(&self) -> Option<&'static str> {
        match self {
            Self::Unavailable(failure) => Some(failure.error.code()),
            Self::ReadWrite { .. }
            | Self::ReadOnlyDowngrade { .. }
            | Self::IsolatedAndRebuilt { .. } => None,
        }
    }

    /// 是否以只读方式打开（写入会被拒绝）。
    #[must_use]
    pub fn is_read_only(&self) -> bool {
        matches!(self, Self::ReadOnlyDowngrade { .. } | Self::Unavailable(_))
    }

    /// 是否可用（可读写或只读）。
    #[must_use]
    pub fn is_available(&self) -> bool {
        !matches!(self, Self::Unavailable(_))
    }
}

/// 一次成功打开得到的连接与其模式。
pub(crate) struct HistoryOpened {
    /// 由历史库 Actor 独占持有的连接。
    pub connection: Connection,
    /// 是否只读降级。
    pub read_only: bool,
    /// 打开状态。
    pub status: HistoryStatus,
    /// 打开时另行隔离的残留侧车（主库不存在而 `-wal` / `-shm` 仍在）；无则为空。
    pub leftover_quarantine: Vec<QuarantineInfo>,
}

/// 历史库打开结果：可用（含只读降级）或不可用。
pub(crate) enum HistoryOpen {
    /// 可用。
    Ready(Box<HistoryOpened>),
    /// 不可用（fail-closed）。
    Unavailable(Box<HistoryFailure>),
}

/// 打开历史库（在取得单实例锁之后调用）。
pub(crate) fn open_history(dir: &Path) -> HistoryOpen {
    match attempt(dir, true) {
        Ok(opened) => HistoryOpen::Ready(Box::new(opened)),
        Err(failure) => HistoryOpen::Unavailable(failure),
    }
}

/// 一次打开尝试的失败：`connection` 为尚需关闭的连接。
enum Step {
    /// `03` §4 触发集内的损坏：允许隔离时走三元组隔离并重建。
    Corrupt {
        /// 触发原因。
        reason: CorruptReason,
        /// 说明。
        detail: String,
        /// 尚未关闭的连接（装箱以压小 `Step`，满足 `clippy::result_large_err`）。
        connection: Option<Box<Connection>>,
    },
    /// 触发集之外的失败：只上报，不隔离。
    Failed {
        /// 错误。
        error: StorageError,
        /// 说明。
        detail: String,
        /// 尚未关闭的连接（装箱以压小 `Step`）。
        connection: Option<Box<Connection>>,
    },
}

impl Step {
    /// 以 `HistoryStoreCorrupt` 上报（只读降级路径：损坏也不隔离）。
    fn reported(
        reason: CorruptReason,
        detail: String,
        connection: Option<Box<Connection>>,
    ) -> Self {
        Self::Failed {
            error: StorageError::HistoryStoreCorrupt { reason },
            detail,
            connection,
        }
    }
}

/// 自检通过得到的连接与分流信息。
struct Probed {
    connection: Connection,
    /// 仅降级只读时为 `Some(user_version)`。
    newer_user_version: Option<u32>,
}

fn sanitize(text: impl AsRef<str>) -> String {
    text.as_ref().chars().take(DETAIL_CHARS).collect()
}

fn failure(error: StorageError, detail: impl Into<String>) -> Box<HistoryFailure> {
    Box::new(HistoryFailure {
        error,
        detail: detail.into(),
        quarantine: None,
    })
}

fn is_corruption(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

/// 读写路径上的 SQLite 错误：损坏类进入触发集，其余只上报。
fn from_sqlite(error: rusqlite::Error, connection: Option<Box<Connection>>) -> Step {
    if is_corruption(&error) {
        Step::Corrupt {
            reason: CorruptReason::SqliteCorrupt,
            detail: sanitize(error.to_string()),
            connection,
        }
    } else {
        Step::Failed {
            error: error.into(),
            detail: "history store open failed".to_owned(),
            connection,
        }
    }
}

/// 关闭连接且**不做关闭时 checkpoint**：保留 `-wal` / `-shm` 原样，避免 SQLite 在关闭时把 WAL
/// 合并进损坏的主库或删除副文件。
fn close_without_checkpoint(connection: Option<Box<Connection>>) {
    if let Some(connection) = connection {
        let _ = connection.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true);
        if let Err((connection, _error)) = connection.close() {
            drop(connection);
        }
    }
}

/// 一次完整的打开尝试；`allow_isolation == false` 时（重建出的新库）发现损坏只上报。
fn attempt(dir: &Path, allow_isolation: bool) -> Result<HistoryOpened, Box<HistoryFailure>> {
    let db_path = dir.join(DB_FILE_NAME);
    let existed = match path_exists(&db_path) {
        Ok(existed) => existed,
        Err(error) => return Err(failure(error.into(), "cannot inspect the database file")),
    };
    // 主库不存在而 `-wal` / `-shm` 仍在：上一次三元组隔离在主库改名之后中断的残留。绝不让随后的
    // 新建空库把它们交给 SQLite 静默删除——先无覆盖发布另行隔离，并在打开报告中如实上报；隔离
    // 不了即 fail-closed（`03` §4「不删除任何原文件」）。
    let leftover_quarantine = if existed {
        Vec::new()
    } else {
        match corrupt::quarantine_leftover_sidecars(dir) {
            Ok(quarantined) if quarantined.files.is_empty() => Vec::new(),
            Ok(quarantined) => vec![quarantine_info(&quarantined)],
            Err(error) => {
                return Err(failure(
                    StorageError::HistoryStoreCorrupt {
                        reason: CorruptReason::IsolationFailed,
                    },
                    format!("{LEFTOVER_DETAIL}; quarantine failed ({})", error.code()),
                ));
            }
        }
    };
    let probed = match probe(dir, &db_path) {
        Ok(probed) => probed,
        Err(Step::Corrupt {
            reason,
            detail,
            connection,
        }) => {
            return recover(dir, reason, detail, connection, allow_isolation);
        }
        Err(Step::Failed {
            error,
            detail,
            connection,
        }) => {
            close_without_checkpoint(connection);
            return Err(failure(error, detail));
        }
    };
    let status = match probed.newer_user_version {
        Some(user_version) => HistoryStatus::ReadOnlyDowngrade { user_version },
        None => HistoryStatus::ReadWrite { created: !existed },
    };
    Ok(HistoryOpened {
        read_only: probed.newer_user_version.is_some(),
        connection: probed.connection,
        status,
        leftover_quarantine,
    })
}

/// 历史库文件在 Unix 下一律 `0600`（WAL 里是尚未 checkpoint 的聊天与传输记录）。
///
/// SQLite 新建 `-wal` / `-shm` 时复制的是**主库当时**的权限位：主库不存在时它以默认权限（受 umask
/// 影响，通常是 `0644`）创建主库，侧车也随之放宽。所以主库必须先由本 crate 以 `0600` 预建（已存在
/// 的则先收紧），再交给 SQLite。均为尽力而为：数据目录本身已受 `0700` 保护。
fn restrict_database_file_to_owner(db_path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        if !matches!(path_exists(db_path), Ok(true)) {
            let _ = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(db_path);
        }
        restrict_to_owner(db_path);
    }
    #[cfg(not(unix))]
    let _ = db_path;
}

/// 把已存在的 `-wal` / `-shm` 收紧为 `0600`（Unix）：崩溃遗留的侧车，或由此前以放宽权限建库的
/// 版本留下的侧车。不存在即无事可做。
fn restrict_sidecars_to_owner(dir: &Path) {
    for name in [DB_WAL_NAME, DB_SHM_NAME] {
        restrict_to_owner(&dir.join(name));
    }
}

/// 打开并自检：文件头自检 → PRAGMA → 版本分流 → 读回断言 → `quick_check` → 迁移。
fn probe(dir: &Path, db_path: &Path) -> Result<Probed, Step> {
    match corrupt::inspect_header(db_path) {
        Ok(None) => {}
        Ok(Some(reason)) => {
            return Err(Step::Corrupt {
                reason: CorruptReason::NotADatabase,
                detail: reason.to_owned(),
                connection: None,
            });
        }
        Err(error) => {
            return Err(Step::Failed {
                error: error.into(),
                detail: "cannot read the database header".to_owned(),
                connection: None,
            });
        }
    }
    restrict_database_file_to_owner(db_path);
    let connection = open_rw(db_path).map_err(|error| from_sqlite(error, None))?;
    // 先读 `user_version` 再执行可写 `PRAGMA journal_mode = WAL`：遇到更高版本库时绝不改写其库头
    // （即便它使用非 WAL 日志模式）。
    let user_version = match schema::read_user_version(&connection) {
        Ok(raw) => match u32::try_from(raw) {
            Ok(user_version) => user_version,
            Err(_) => {
                return Err(Step::Corrupt {
                    reason: CorruptReason::SchemaInconsistent,
                    detail: format!("user_version is negative: {raw}"),
                    connection: Some(Box::new(connection)),
                });
            }
        },
        Err(error) => return Err(from_sqlite(error, Some(Box::new(connection)))),
    };
    if user_version > LATEST_SCHEMA_VERSION {
        return open_read_only(db_path, user_version, connection);
    }
    if let Err(error) = schema::apply_writable_pragmas(&connection) {
        return Err(from_sqlite(error, Some(Box::new(connection))));
    }
    // 此刻 WAL 模式已启用、侧车已由 SQLite 建立（继承上面收紧后的主库权限）；遗留的旧侧车一并收紧。
    restrict_sidecars_to_owner(dir);
    let snapshot = match schema::read_pragmas(&connection) {
        Ok(snapshot) => snapshot,
        Err(error) => return Err(from_sqlite(error, Some(Box::new(connection)))),
    };
    if !snapshot.matches_spec() {
        return Err(Step::Failed {
            error: StorageError::HistoryStoreCorrupt {
                reason: CorruptReason::PragmaMismatch,
            },
            detail: format!("pragma read-back mismatch: {}", snapshot.describe()),
            connection: Some(Box::new(connection)),
        });
    }
    match schema::quick_check(&connection) {
        Ok(text) if text == "ok" => {}
        Ok(text) => {
            return Err(Step::Corrupt {
                reason: CorruptReason::QuickCheckFailed,
                detail: sanitize(text),
                connection: Some(Box::new(connection)),
            });
        }
        Err(error) => return Err(from_sqlite(error, Some(Box::new(connection)))),
    }
    let mut connection = connection;
    match schema::bring_up_to_date(&mut connection, dir, user_version) {
        Ok(bring_up) => {
            if matches!(bring_up, BringUp::Fresh) {
                restrict_to_owner(db_path);
            }
        }
        Err(BringUpError::Corrupt { reason, detail }) => {
            return Err(Step::Corrupt {
                reason,
                detail: sanitize(detail),
                connection: Some(Box::new(connection)),
            });
        }
        Err(BringUpError::Failed(error)) => {
            return Err(Step::Failed {
                error,
                detail: "migration could not be applied".to_owned(),
                connection: Some(Box::new(connection)),
            });
        }
    }
    Ok(Probed {
        connection,
        newer_user_version: None,
    })
}

fn open_rw(db_path: &Path) -> rusqlite::Result<Connection> {
    Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
}

/// 降级只读打开：不迁移、不写；任何失败都只上报，绝不隔离（隔离并重建会毁掉更高版本的数据）。
fn open_read_only(
    db_path: &Path,
    user_version: u32,
    probe_connection: Connection,
) -> Result<Probed, Step> {
    close_without_checkpoint(Some(Box::new(probe_connection)));
    let connection = match Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) {
        Ok(connection) => connection,
        Err(error) => {
            return Err(Step::Failed {
                error: error.into(),
                detail: "cannot open the newer database read-only".to_owned(),
                connection: None,
            });
        }
    };
    let readonly_failure = |error: rusqlite::Error, connection: Connection| match from_sqlite(
        error,
        Some(Box::new(connection)),
    ) {
        Step::Corrupt {
            reason,
            detail,
            connection,
        } => Step::reported(reason, detail, connection),
        failed => failed,
    };
    if let Err(error) = schema::apply_per_connection_pragmas(&connection) {
        return Err(readonly_failure(error, connection));
    }
    let snapshot = match schema::read_pragmas(&connection) {
        Ok(snapshot) => snapshot,
        Err(error) => return Err(readonly_failure(error, connection)),
    };
    if !snapshot.matches_spec() {
        return Err(Step::Failed {
            error: StorageError::HistoryStoreCorrupt {
                reason: CorruptReason::PragmaMismatch,
            },
            detail: format!("pragma read-back mismatch: {}", snapshot.describe()),
            connection: Some(Box::new(connection)),
        });
    }
    match schema::quick_check(&connection) {
        Ok(text) if text == "ok" => {}
        Ok(text) => {
            return Err(Step::reported(
                CorruptReason::QuickCheckFailed,
                sanitize(text),
                Some(Box::new(connection)),
            ));
        }
        Err(error) => return Err(readonly_failure(error, connection)),
    }
    Ok(Probed {
        connection,
        newer_user_version: Some(user_version),
    })
}

fn quarantine_info(quarantined: &Quarantined) -> QuarantineInfo {
    QuarantineInfo {
        ts_ms: quarantined.ts_ms,
        seq: quarantined.seq,
        file_names: quarantined
            .files
            .iter()
            .map(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
            .collect(),
    }
}

/// 处置触发集内的损坏：关闭连接、（允许时）三元组隔离并重建空库。
fn recover(
    dir: &Path,
    reason: CorruptReason,
    detail: String,
    connection: Option<Box<Connection>>,
    allow_isolation: bool,
) -> Result<HistoryOpened, Box<HistoryFailure>> {
    close_without_checkpoint(connection);
    if !allow_isolation {
        return Err(failure(
            StorageError::HistoryStoreCorrupt { reason },
            format!("{detail}; the database was not isolated"),
        ));
    }
    let quarantined = match corrupt::quarantine(dir) {
        Ok(quarantined) => quarantined,
        Err(error) => {
            return Err(failure(
                StorageError::HistoryStoreCorrupt {
                    reason: CorruptReason::IsolationFailed,
                },
                format!("{detail}; quarantine failed ({})", error.code()),
            ));
        }
    };
    let quarantine = quarantine_info(&quarantined);
    match attempt(dir, false) {
        Ok(opened) => Ok(HistoryOpened {
            connection: opened.connection,
            read_only: false,
            status: HistoryStatus::IsolatedAndRebuilt {
                reason,
                detail,
                quarantine,
            },
            leftover_quarantine: opened.leftover_quarantine,
        }),
        Err(rebuilt) => Err(Box::new(HistoryFailure {
            error: StorageError::HistoryStoreCorrupt {
                reason: CorruptReason::RebuildFailed,
            },
            detail: format!("{detail}; rebuilding failed ({})", rebuilt.error.code()),
            quarantine: Some(quarantine),
        })),
    }
}
