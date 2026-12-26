// SPDX-License-Identifier: MIT OR Apache-2.0
//! `gridyard-storage` — SQLite 历史库与物理隔离的 `trust_pins.json` 信任库
//! （冻结规格 `docs/specs/03-storage-sqlite-and-backup.md`）。
//!
//! 组成：
//! - [`Storage`]：单实例锁 → 信任库 → 历史库 → 兼容发布意图日志的打开编排与四阶段有序停机；
//! - [`HistoryHandle`]：`rusqlite`（bundled）+ WAL + FIFO 单写 Actor（专用阻塞线程、有界 `mpsc`、
//!   `oneshot` 回执）、损坏库三元组同序号隔离重建、降级只读、封闭白名单偏好与零秘密备份；
//! - [`TrustHandle`]：严格四态 fail-closed 信任库，与历史库 Actor 物理隔离。
//!
//! 不变量：无 UI、不含任何不安全代码、无覆写型改名（历史库隔离只经 `gridyard-fs-atomic` 的无覆盖
//! 发布；
//! 信任库既有文件的原子替换是该 crate 的 `DEC-020` 例外 API，全 crate 唯一调用点）；SQLite 库中
//! 严禁存储任何私钥、身份密钥、PIN/Token 或信任锚点。
//!
//! 错误统一经 [`StorageError`] / [`TrustError`] 的 `code()` 映射到 `02` §2.2 的规范码闭集。

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;

use gridyard_fs_atomic::process_lock::acquire_single_instance_lock;
use gridyard_fs_atomic::{CompatInterrupted, CompatJournal, SingleInstanceLock};
use tokio::sync::mpsc;

mod actor;
mod backup;
mod corrupt;
mod error;
mod history;
mod model;
mod open;
mod prefs;
mod schema;
mod string_enum;
mod trust;
mod util;
mod wave2_queries;

pub use backup::{
    AddedSkipped, BACKUP_FILE_PREFIX, BACKUP_SCHEMA_VERSION, BackupDocument, BackupPreferences,
    BackupSummary, ImportReport, MAX_BACKUP_IMPORT_BYTES, SENSITIVE_KEY_MARKERS, read_backup_file,
    write_backup_file,
};
pub use corrupt::MAX_CORRUPT_BACKUP_ATTEMPTS;
pub use error::{
    CorruptReason, HistoryFailure, QuarantineInfo, StorageError, TrustError, TrustRequiredDetail,
};
pub use gridyard_fs_atomic::process_lock::{windows_directory_hash, windows_instance_hash};
pub use history::{
    HistoryHandle, HistoryMeta, MAX_PEER_ALIAS_BYTES, MAX_PEER_LAST_ADDRS, PeerCacheRecord,
    PeerCacheUpsert, STORAGE_QUEUE_CAPACITY, normalize_peer_alias,
};
pub use model::{
    ChatDeliveryState, ChatDirection, ChatFilter, ChatMessage, ChatPathTier, DEFAULT_LIST_LIMIT,
    HistoryStats, ItemState, MAX_CHAT_BODY_BYTES, MAX_DISPLAY_NAME_BYTES, MAX_FILE_NAME_BYTES,
    MAX_LIST_LIMIT, MAX_REL_PATH_BYTES, PeerCacheEntry, PeerTier, SessionDirection, SessionFilter,
    TerminalState, TransferItem, TransferSession, TransportTier,
};
pub use open::HistoryStatus;
pub use prefs::{
    Appearance, DEFAULT_RESUME_QUOTA_BYTES, DEFAULT_RESUME_TTL_HOURS, DEFAULT_WEB_PORTAL_PORT,
    MAX_DEVICE_NAME_BYTES, MAX_RECEIVE_DIR_BYTES, MAX_RESUME_TTL_HOURS, MIN_LISTEN_PORT,
    MIN_WEB_PORTAL_PORT, MaterialMode, Motion, NotificationPrivacy, PreferenceKey, PreferenceValue,
    RetentionPathPolicy,
};
pub use schema::{
    LATEST_SCHEMA_VERSION, MIGRATIONS, PragmaSnapshot, SPEC_BUSY_TIMEOUT_MS, SPEC_FOREIGN_KEYS,
    SPEC_JOURNAL_MODE, SPEC_SYNCHRONOUS, SPEC_WAL_AUTOCHECKPOINT_PAGES,
};
pub use trust::{
    MAX_TMP_CREATE_ATTEMPTS, MAX_TRUST_PINS_BYTES, PinFileSchema, TRUST_PINS_VERSION,
    TRUST_QUEUE_CAPACITY, TrustBackendState, TrustEntry, TrustHandle, TrustState, TrustStatus,
    TrustVisualState,
};
pub use wave2_queries::{
    MAX_CONVERSATION_PREVIEW_CHARS, MAX_PEER_TIMELINE_LIMIT, MAX_RECEIVED_FILES_LIMIT,
    MAX_RECEIVED_FILES_QUERY_BYTES, MAX_RECENT_CONVERSATIONS_LIMIT, MAX_REMOVE_RECEIVED_RECORDS,
    PeerTimelineEntry, PeerTimelinePage, PeerTimelineQuery, ReceivedFileCategory, ReceivedFileRow,
    ReceivedFileSort, ReceivedFileSource, ReceivedFilesPageRows, ReceivedFilesQuery,
    RecentConversationRecord, RecentConversationsPage, RemoveRecordsResult, TimelineKind,
    check_lower_uuid, classify_file_category, parse_item_id,
};

/// 两个 Actor 线程的句柄（停机时取出并显式 `join`）。
struct Actors {
    history: Option<JoinHandle<history::HistoryExit>>,
    trust: Option<JoinHandle<trust::TrustExit>>,
}

/// 打开报告：历史库与信任库的状态、启动扫描发现的兼容发布中断，以及另行隔离的残留侧车。
#[derive(Debug, Clone)]
pub struct OpenReport {
    /// 历史库状态。
    pub history: HistoryStatus,
    /// 信任库状态。
    pub trust: TrustStatus,
    /// 兼容发布模式复制中途崩溃遗留的半成品（UI 须告警 `CompatPublishIncomplete`；系统绝不自动
    /// 删除用户侧文件名）。
    pub interrupted_compat_publishes: Vec<CompatInterrupted>,
    /// 兼容发布意图日志无法打开或扫描（此时上一字段为空，不应据此断言「无中断」）。
    pub compat_journal_scan_failed: bool,
    /// 打开时主库不存在而 `-wal` / `-shm` 仍在（上一次三元组隔离在主库改名之后中断的残留）：已
    /// 另行无覆盖隔离的侧车。为空表示无此情形。UI 须据此提示「历史可能不完整，隔离文件待人工处置」。
    pub leftover_quarantine: Vec<QuarantineInfo>,
}

/// 四阶段有序停机中「存储 FIFO 排空」阶段的收据（`03` §9 阶段 3）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DrainReport {
    /// 被历史库 Actor 受理（自队列取出）的写命令总数。
    pub accepted: u64,
    /// 其中事务 `COMMIT` 成功并已回执的条数。
    pub committed: u64,
    /// 其中执行失败并已回执错误的条数。只读降级下的写入在句柄层即被拒绝，不进入队列、不计入
    /// 受理数。
    pub failed: u64,
    /// 停机 `PRAGMA wal_checkpoint(TRUNCATE)` 是否完成；只读降级或历史库不可用时为 `None`。
    pub wal_checkpoint_completed: Option<bool>,
    /// 停机关闭历史库连接时是否出错。
    pub history_close_failed: bool,
    /// 历史库 Actor 线程未能正常汇合（异常终止）。
    pub history_actor_panicked: bool,
    /// 信任库最终钉扎记录数；信任 Actor 未能正常汇合时为 `None`。
    pub trust_pins: Option<usize>,
    /// 退出时信任库仍处于「最近一次落盘失败」。
    pub trust_persist_failed: bool,
    /// 退出时信任库仍处于 `StoreCorruptOrUnreadable`。
    pub trust_corrupt: bool,
    /// 信任库 Actor 线程未能正常汇合（异常终止）。
    pub trust_actor_panicked: bool,
}

/// 应用数据目录的存储入口：持有 OS 级进程单实例锁与两个 Actor 句柄。
///
/// - [`Storage::open`] 是同步阻塞调用（打开、自检、迁移、可能的隔离重建）；应在 Tokio 运行时之外的
///   线程或 `spawn_blocking` 中调用，不要直接在 Tokio 工作线程上调用。
/// - [`Storage::shutdown`] 同样是同步阻塞调用（排空队列、检查点、显式 `join` 线程）；可重复调用，
///   幂等并返回同一份 [`DrainReport`]。忘记调用时 [`Drop`] 会执行同一流程（但拿不到收据）。
///   排空的完成不依赖 Tokio 运行时继续推进：即使与在途请求并发、或在运行时线程上调用也不会死锁，
///   每个在途请求都拿到真实回执或明确的「未被受理」。
/// - 停机后一切请求立即以「未被受理」回执。
/// - 单实例锁在实例对象存活期间持有（`03` §8「进程生命周期内持有」，锁文件从不删除）：
///   [`Storage::shutdown`] 之后对象尚未释放时锁仍被占用，同一进程内要重新打开同一目录须先释放旧实例。
pub struct Storage {
    app_data_dir: PathBuf,
    history: HistoryHandle,
    trust: TrustHandle,
    actors: Mutex<Option<Actors>>,
    // 结构体字段按声明顺序析构：锁最后释放，保证它覆盖两个 Actor 的整个生命周期。
    instance_lock: SingleInstanceLock,
    drain_report: OnceLock<DrainReport>,
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    // `Storage` 可安全地置于 `Arc` 后跨任务共享。
    assert_send_sync::<Storage>();
    assert_send_sync::<StorageError>();
    assert_send_sync::<TrustError>();
};

impl Storage {
    /// 打开应用数据目录（`03` §8：先取单实例锁，再打开信任库、历史库，最后扫描兼容发布意图日志）。
    ///
    /// - 目录不存在时递归创建（本进程新建的目录权限 `0700`）。
    /// - 另一个实例已持有锁 → [`StorageError::AnotherInstanceRunning`]，此时尚未打开、未改动任何库文件。
    /// - 信任库损坏或历史库不可用都**不会**让打开失败：它们以 [`OpenReport`] 中的状态上报
    ///   （`StoreCorruptOrUnreadable` / `HistoryStatus::Unavailable`），由上层呈现横幅。
    pub fn open(app_data_dir: &Path) -> Result<(Storage, OpenReport), StorageError> {
        util::ensure_dir_all(app_data_dir)?;
        let dir = fs::canonicalize(app_data_dir)?;
        let instance_lock = acquire_single_instance_lock(&dir).map_err(StorageError::from)?;

        // ① 信任库：严格加载；任何失败 → StoreCorruptOrUnreadable（绝不重建覆盖）。
        let (trust_store, trust_status) = trust::TrustStore::load(&dir);

        // ② 历史库：PRAGMA、自检、迁移；损坏时三元组隔离并重建；失败则 fail-closed。
        let (history, history_status, history_thread, leftover_quarantine) =
            match open::open_history(&dir) {
                open::HistoryOpen::Ready(opened) => {
                    let open::HistoryOpened {
                        connection,
                        read_only,
                        status,
                        leftover_quarantine,
                    } = *opened;
                    let (sender, receiver) = mpsc::channel(history::STORAGE_QUEUE_CAPACITY);
                    let thread = history::spawn_history_actor(receiver, connection, read_only)?;
                    (
                        HistoryHandle::new(sender, read_only),
                        status,
                        Some(thread),
                        leftover_quarantine,
                    )
                }
                open::HistoryOpen::Unavailable(failure) => {
                    let error = failure.error.clone();
                    (
                        HistoryHandle::unavailable(error),
                        HistoryStatus::Unavailable(failure),
                        None,
                        Vec::new(),
                    )
                }
            };

        // 信任库 Actor：独立线程、独立队列，与历史库 Actor 物理隔离。
        let (trust_sender, trust_receiver) = mpsc::channel(trust::TRUST_QUEUE_CAPACITY);
        let trust_thread = match trust::spawn_trust_actor(trust_receiver, trust_store) {
            Ok(thread) => thread,
            Err(error) => {
                // 启动失败：先把已启动的历史库 Actor 按同一顺序排空并汇合，再返回错误。
                history.close();
                if let Some(thread) = history_thread {
                    let _ = thread.join();
                }
                return Err(error.into());
            }
        };

        // ③ 兼容发布意图日志：只读取与上报，绝不删除任何用户侧文件。
        let mut compat_journal_scan_failed = false;
        let interrupted_compat_publishes: Vec<CompatInterrupted> =
            match CompatJournal::open(&dir).and_then(|journal| journal.scan_interrupted()) {
                Ok(interrupted) => interrupted,
                Err(_) => {
                    compat_journal_scan_failed = true;
                    Vec::new()
                }
            };

        let storage = Storage {
            app_data_dir: dir,
            history,
            trust: TrustHandle::new(trust_sender),
            actors: Mutex::new(Some(Actors {
                history: history_thread,
                trust: Some(trust_thread),
            })),
            instance_lock,
            drain_report: OnceLock::new(),
        };
        Ok((
            storage,
            OpenReport {
                history: history_status,
                trust: trust_status,
                interrupted_compat_publishes,
                compat_journal_scan_failed,
                leftover_quarantine,
            },
        ))
    }

    /// 应用数据目录（已规范化的绝对路径）。
    #[must_use]
    pub fn app_data_dir(&self) -> &Path {
        &self.app_data_dir
    }

    /// 历史库句柄。
    #[must_use]
    pub fn history(&self) -> &HistoryHandle {
        &self.history
    }

    /// 信任库句柄。
    #[must_use]
    pub fn trust(&self) -> &TrustHandle {
        &self.trust
    }

    /// OS 级进程单实例锁的载体路径（`<app_data_dir>/gridyard.lock`；诊断用）。
    #[must_use]
    pub fn lock_path(&self) -> &Path {
        &self.instance_lock.lock_path
    }

    /// 兼容发布意图日志句柄（供上层在兼容发布模式下记录 / 清除意图）。
    pub fn compat_journal(&self) -> Result<CompatJournal, StorageError> {
        CompatJournal::open(&self.app_data_dir).map_err(StorageError::from)
    }

    /// 四阶段有序停机的存储阶段（`03` §9 阶段 3）：历史库停止受理新命令并把停机哨兵排到队列
    /// 尾部 → 排空哨兵之前的队列逐条提交 → `PRAGMA wal_checkpoint(TRUNCATE)` → 关闭连接 →
    /// **显式 `join`**；随后以同一顺序关闭并汇合信任库 Actor。
    ///
    /// 同步阻塞，直到两个线程都已汇合；可从任意线程调用（建议 `spawn_blocking`），幂等。
    pub fn shutdown(&self) -> DrainReport {
        if let Some(report) = self.drain_report.get() {
            return report.clone();
        }
        // 持锁期间完成全部汇合：并发调用者在此等待，随后读到同一份收据。
        let mut actors = self.actors.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(report) = self.drain_report.get() {
            return report.clone();
        }
        let report = match actors.take() {
            Some(actors) => self.drain(actors),
            None => DrainReport {
                history_actor_panicked: true,
                trust_actor_panicked: true,
                ..DrainReport::default()
            },
        };
        let _ = self.drain_report.set(report.clone());
        report
    }

    fn drain(&self, actors: Actors) -> DrainReport {
        // 阶段 3：历史库 FIFO 排空（置停机 + 哨兵排队 → Actor 排空后退出 → join）。
        self.history.close();
        let history = actors.history.map(|thread| thread.join());
        // 信任库：同样关闭、排空、join。
        self.trust.close();
        let trust = actors.trust.map(|thread| thread.join());
        DrainReport::from_exits(history, trust)
    }

    /// 停机收据；尚未停机时为 `None`。
    #[must_use]
    pub fn drain_report(&self) -> Option<&DrainReport> {
        self.drain_report.get()
    }

    /// 是否已停机（此后一切请求都不会被受理）。
    #[must_use]
    pub fn is_shut_down(&self) -> bool {
        self.drain_report.get().is_some()
    }
}

impl DrainReport {
    fn from_exits(
        history: Option<Result<history::HistoryExit, Box<dyn std::any::Any + Send>>>,
        trust: Option<Result<trust::TrustExit, Box<dyn std::any::Any + Send>>>,
    ) -> Self {
        let mut report = Self::default();
        match history {
            Some(Ok(exit)) => {
                report.accepted = exit.accepted;
                report.committed = exit.committed;
                report.failed = exit.failed;
                report.wal_checkpoint_completed = exit.checkpoint_completed;
                report.history_close_failed = exit.close_failed;
            }
            Some(Err(_)) => report.history_actor_panicked = true,
            None => {}
        }
        match trust {
            Some(Ok(exit)) => {
                report.trust_pins = Some(exit.pins);
                report.trust_persist_failed = exit.persist_failed;
                report.trust_corrupt = exit.corrupt;
            }
            Some(Err(_)) => report.trust_actor_panicked = true,
            None => {}
        }
        report
    }
}

impl Drop for Storage {
    /// 兜底：未被显式停机时执行同一有序停机流程（收据不可得）。显式 [`Storage::shutdown`] 才是
    /// 规范要求的路径。
    fn drop(&mut self) {
        if self.drain_report.get().is_none() {
            let _ = self.shutdown();
        }
    }
}
