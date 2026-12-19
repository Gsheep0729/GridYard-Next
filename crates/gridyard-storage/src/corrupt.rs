// SPDX-License-Identifier: MIT OR Apache-2.0
//! 损坏库三元组同序号隔离（`03` §4，`B2-D17`）。
//!
//! - 触发判定与重建编排见 [`crate::open`]；本模块只负责两件事：
//!   1. [`inspect_header`]：在不打开 SQLite 之前自检主库文件头，避免 SQLite 在打开损坏库时
//!      改写 `-shm`、在关闭时 checkpoint 合并 `-wal`，使隔离三元组保持字节原样；
//!   2. [`quarantine`]：同一事件的三个文件共用同一 `ts_ms` 与 `seq`，依次经
//!      [`gridyard_fs_atomic::publish_once`] 无覆盖原子发布隔离主库、`-wal`、`-shm`（不存在者跳过）。
//! - 遇 `Collision` 时三元组**整体**递增 `seq` 重试，至多 [`MAX_CORRUPT_BACKUP_ATTEMPTS`] 次，
//!   绝不覆盖历史隔离文件；任一步其他失败即整体中止（已隔离的文件保持隔离，不回滚、不删除）。
//! - [`quarantine_leftover_sidecars`]：主库不存在而 `-wal` / `-shm` 仍在（隔离在主库改名之后
//!   中断的残留）时，新建空库之前先把它们另行隔离，绝不让 SQLite 静默删除。
//! - **绝不触碰 `trust_pins.json`**（Oracle #10）。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use gridyard_fs_atomic::{PublishError, Trace, publish_once};

use crate::error::StorageError;
use crate::util::{
    DB_FILE_NAME, DB_SHM_NAME, DB_WAL_NAME, now_ms, path_exists, read_prefix, sync_dir,
};

/// 隔离序号重试上限（`03` §4）。
pub const MAX_CORRUPT_BACKUP_ATTEMPTS: u32 = 1024;

/// SQLite 文件头长度（字节）。
const HEADER_BYTES: usize = 100;
/// SQLite 库文件魔数。
const MAGIC: &[u8; 16] = b"SQLite format 3\0";

/// 历史库隔离序号的进程级原子计数器（`03` §4：`CORRUPT_BACKUP_SEQ`）。
static CORRUPT_BACKUP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 信任库显式修复时的隔离序号（与历史库隔离互不占用）。
static TRUST_REPAIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// 三元组的三个角色，按隔离顺序：主库、`-wal`、`-shm`。
const TRIPLE: [&str; 3] = [DB_FILE_NAME, DB_WAL_NAME, DB_SHM_NAME];

/// 一次成功隔离的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Quarantined {
    /// 同一事件共用的 Unix 毫秒时间戳。
    pub ts_ms: u64,
    /// 同一事件共用的序号。
    pub seq: u64,
    /// 被隔离的文件（按主库、`-wal`、`-shm` 顺序）。
    pub files: Vec<PathBuf>,
}

/// 隔离文件名：`<原名>.corrupt.<ts_ms>.<seq>`。
#[must_use]
pub(crate) fn corrupt_file_name(role: &str, ts_ms: u64, seq: u64) -> String {
    format!("{role}.corrupt.{ts_ms}.{seq}")
}

/// 主库文件头自检：返回 `Some(原因)` 表示该文件确定不是 SQLite 数据库（等价于打开必然得到
/// `SQLITE_NOTADB`），此时调用方不得再用 SQLite 打开它。文件不存在、为空或不是普通文件时返回
/// `None`，交给后续打开流程处理。
pub(crate) fn inspect_header(db_path: &Path) -> std::io::Result<Option<&'static str>> {
    let metadata = match fs::symlink_metadata(db_path) {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    if !metadata.file_type().is_file() || metadata.len() == 0 {
        return Ok(None);
    }
    let header = read_prefix(db_path, HEADER_BYTES)?;
    if header.len() < HEADER_BYTES {
        return Ok(Some("shorter than a SQLite header"));
    }
    if &header[0..16] != MAGIC {
        return Ok(Some("file is not a SQLite database"));
    }
    let raw_page_size = u16::from_be_bytes([header[16], header[17]]);
    let page_size = if raw_page_size == 1 {
        65_536
    } else {
        u32::from(raw_page_size)
    };
    if !(512..=65_536).contains(&page_size) || !page_size.is_power_of_two() {
        return Ok(Some("invalid page size"));
    }
    if header[19] > 2 {
        return Ok(Some("unsupported read version"));
    }
    if header[21] != 64 || header[22] != 32 || header[23] != 32 {
        return Ok(Some("invalid payload fractions"));
    }
    Ok(None)
}

/// 把 `(角色名, 当前路径)` 列表整体隔离为 `<角色名>.corrupt.<ts_ms>.<seq>`。
///
/// `entries` 始终是「每个角色此刻所在位置」的唯一事实来源，顺序即隔离顺序。任一文件 `Collision`
/// 即视为整组冲突：本轮已搬到旧序号的文件连同尚未处理的文件一起进入下一轮，整组始终同序号；
/// 重试至多 [`MAX_CORRUPT_BACKUP_ATTEMPTS`] 轮，耗尽返回 [`StorageError::Collision`]。其他失败立即
/// 返回——此刻各文件的位置以 `entries` 为准，已隔离者保持隔离，不回滚、不删除。
fn quarantine_group(
    dir: &Path,
    roles: &[(&str, PathBuf)],
    ts_ms: u64,
    seq_start: u64,
) -> Result<Quarantined, StorageError> {
    let mut entries: Vec<(&str, PathBuf)> = roles.to_vec();
    let mut seq = seq_start;
    for attempts_left in (1..=MAX_CORRUPT_BACKUP_ATTEMPTS).rev() {
        let mut collided = false;
        for (role, current) in entries.iter_mut() {
            let destination = dir.join(corrupt_file_name(role, ts_ms, seq));
            let mut trace = Trace::default();
            match publish_once(current, &destination, &mut trace) {
                Ok(()) => *current = destination,
                Err(PublishError::Collision) => {
                    collided = true;
                    break;
                }
                Err(error) => return Err(StorageError::from(error)),
            }
        }
        if !collided {
            sync_dir(dir)?;
            return Ok(Quarantined {
                ts_ms,
                seq,
                files: entries.into_iter().map(|(_, path)| path).collect(),
            });
        }
        if attempts_left <= 1 {
            return Err(StorageError::Collision);
        }
        seq = seq.wrapping_add(1);
    }
    Err(StorageError::Collision)
}

/// 三元组同序号隔离：主库、`-wal`、`-shm` 中存在者。`seq` 起点取进程级原子计数器
/// `CORRUPT_BACKUP_SEQ`。
pub(crate) fn quarantine(dir: &Path) -> Result<Quarantined, StorageError> {
    let seq_start = CORRUPT_BACKUP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut roles = Vec::with_capacity(TRIPLE.len());
    for role in TRIPLE {
        let path = dir.join(role);
        if path_exists(&path)? {
            roles.push((role, path));
        }
    }
    quarantine_group(dir, &roles, now_ms(), seq_start)
}

/// 主库不存在而 `-wal` / `-shm` 仍在时的残留隔离。
///
/// 这一盘面来自三元组隔离在主库改名之后中断。[`crate::open`] 随后新建空库时，SQLite 会把残留的
/// WAL 静默删除——其中可能仍有已提交但未 checkpoint 的历史，违反 `03` §4 fail-closed「不删除任何
/// 原文件」。这里先把残留侧车以新的 `<ts_ms>.<seq>` 无覆盖发布另行隔离（与原主库的隔离文件分属
/// 两组，字节全部保留）；无残留时 `files` 为空，且不触碰目录。
pub(crate) fn quarantine_leftover_sidecars(dir: &Path) -> Result<Quarantined, StorageError> {
    let mut roles = Vec::with_capacity(TRIPLE.len() - 1);
    for role in TRIPLE.iter().skip(1) {
        let path = dir.join(role);
        if path_exists(&path)? {
            roles.push((*role, path));
        }
    }
    if roles.is_empty() {
        return Ok(Quarantined {
            ts_ms: 0,
            seq: 0,
            files: Vec::new(),
        });
    }
    let seq_start = CORRUPT_BACKUP_SEQ.fetch_add(1, Ordering::Relaxed);
    quarantine_group(dir, &roles, now_ms(), seq_start)
}

/// 单文件隔离（信任库显式「备份并修复」用）：`<name>.corrupt.<ts_ms>.<seq>`；文件不存在则无事可做。
pub(crate) fn quarantine_single(dir: &Path, name: &str) -> Result<Quarantined, StorageError> {
    let seq_start = TRUST_REPAIR_SEQ.fetch_add(1, Ordering::Relaxed);
    let ts_ms = now_ms();
    let path = dir.join(name);
    let roles: [(&str, PathBuf); 1] = [(name, path.clone())];
    if !path_exists(&path)? {
        return Ok(Quarantined {
            ts_ms,
            seq: seq_start,
            files: Vec::new(),
        });
    }
    quarantine_group(dir, &roles, ts_ms, seq_start)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::test_support::TestDir;

    fn temp_dir(tag: &str) -> TestDir {
        TestDir::new("corrupt", tag).unwrap()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn header_inspection_matches_sqlite_verdicts() {
        let dir = temp_dir("header");
        let db = dir.join("gridyard.db");
        assert_eq!(inspect_header(&db).unwrap(), None);
        fs::write(&db, []).unwrap();
        assert_eq!(inspect_header(&db).unwrap(), None);
        fs::write(&db, b"A".repeat(50)).unwrap();
        assert_eq!(
            inspect_header(&db).unwrap(),
            Some("shorter than a SQLite header")
        );
        let mut header = vec![0_u8; HEADER_BYTES];
        header[0..16].copy_from_slice(MAGIC);
        fs::write(&db, &header).unwrap();
        assert_eq!(inspect_header(&db).unwrap(), Some("invalid page size"));
        header[16] = 0x10;
        fs::write(&db, &header).unwrap();
        assert_eq!(
            inspect_header(&db).unwrap(),
            Some("invalid payload fractions")
        );
        header[21] = 64;
        header[22] = 32;
        header[23] = 32;
        fs::write(&db, &header).unwrap();
        assert_eq!(inspect_header(&db).unwrap(), None);
        header[19] = 3;
        fs::write(&db, &header).unwrap();
        assert_eq!(
            inspect_header(&db).unwrap(),
            Some("unsupported read version")
        );
        // 65 536 页大小的编码（大端 2 字节取值 1）
        header[19] = 2;
        header[16] = 0;
        header[17] = 1;
        fs::write(&db, &header).unwrap();
        assert_eq!(inspect_header(&db).unwrap(), None);
        // 非普通文件交回给后续打开流程
        fs::remove_file(&db).unwrap();
        fs::create_dir(&db).unwrap();
        assert_eq!(inspect_header(&db).unwrap(), None);
    }

    #[test]
    fn real_database_header_passes_and_garbage_fails() {
        let dir = temp_dir("real");
        let db = dir.join("gridyard.db");
        {
            let connection = rusqlite::Connection::open(&db).unwrap();
            connection.execute_batch("CREATE TABLE t(x)").unwrap();
        }
        assert_eq!(inspect_header(&db).unwrap(), None);
        let mut bytes = fs::read(&db).unwrap();
        bytes[0] = b'X';
        fs::write(&db, &bytes).unwrap();
        assert_eq!(
            inspect_header(&db).unwrap(),
            Some("file is not a SQLite database")
        );
    }

    #[test]
    fn triple_is_isolated_under_one_seq_and_missing_sidecars_are_skipped() {
        let dir = temp_dir("triple");
        fs::write(dir.join(DB_FILE_NAME), b"main-corrupt").unwrap();
        fs::write(dir.join(DB_WAL_NAME), b"wal-corrupt").unwrap();
        let result = quarantine(&dir).unwrap();
        assert_eq!(result.files.len(), 2);
        let mut expected = [
            corrupt_file_name(DB_FILE_NAME, result.ts_ms, result.seq),
            corrupt_file_name(DB_WAL_NAME, result.ts_ms, result.seq),
        ];
        expected.sort();
        assert_eq!(names(&dir), expected);
        assert_eq!(
            fs::read(dir.join(corrupt_file_name(DB_FILE_NAME, result.ts_ms, result.seq))).unwrap(),
            b"main-corrupt"
        );
        assert_eq!(
            fs::read(dir.join(corrupt_file_name(DB_WAL_NAME, result.ts_ms, result.seq))).unwrap(),
            b"wal-corrupt"
        );
        assert!(!dir.join(DB_FILE_NAME).exists());
        assert!(!dir.join(DB_WAL_NAME).exists());

        // 空的 -wal 与 -shm 同样被隔离（存在的才隔离），且与上一次互不覆盖
        fs::write(dir.join(DB_FILE_NAME), b"m2").unwrap();
        fs::write(dir.join(DB_WAL_NAME), []).unwrap();
        fs::write(dir.join(DB_SHM_NAME), vec![0_u8; 32 * 1024]).unwrap();
        let second = quarantine(&dir).unwrap();
        assert_eq!(second.files.len(), 3);
        assert!(second.seq > result.seq);
        assert_eq!(
            fs::read(dir.join(corrupt_file_name(DB_WAL_NAME, second.ts_ms, second.seq))).unwrap(),
            b""
        );
        let mut all = names(&dir);
        all.retain(|name| name.contains(".corrupt."));
        assert_eq!(all.len(), 5);
        assert!(expected.iter().all(|name| all.contains(name)));
    }

    #[test]
    fn collision_bumps_the_whole_triple_and_never_overwrites() {
        let dir = temp_dir("collision");
        fs::write(dir.join(DB_FILE_NAME), b"fresh-main").unwrap();
        fs::write(dir.join(DB_WAL_NAME), b"fresh-wal").unwrap();
        fs::write(dir.join(DB_SHM_NAME), b"fresh-shm").unwrap();
        // 预占 (ts, 40) 的主库名与 (ts, 41) 的 -wal 名：整组必须一路递增到 42 才能同序号落地
        let ts_ms = 1_700_000_000_000;
        let occupied_main = dir.join(corrupt_file_name(DB_FILE_NAME, ts_ms, 40));
        let occupied_wal = dir.join(corrupt_file_name(DB_WAL_NAME, ts_ms, 41));
        fs::write(&occupied_main, b"old-main").unwrap();
        fs::write(&occupied_wal, b"old-wal").unwrap();
        let roles = [
            (DB_FILE_NAME, dir.join(DB_FILE_NAME)),
            (DB_WAL_NAME, dir.join(DB_WAL_NAME)),
            (DB_SHM_NAME, dir.join(DB_SHM_NAME)),
        ];
        let result = quarantine_group(&dir, &roles, ts_ms, 40).unwrap();
        assert_eq!(result.seq, 42);
        let landed: Vec<String> = result
            .files
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            landed,
            [
                corrupt_file_name(DB_FILE_NAME, ts_ms, 42),
                corrupt_file_name(DB_WAL_NAME, ts_ms, 42),
                corrupt_file_name(DB_SHM_NAME, ts_ms, 42),
            ]
        );
        // 中间序号 41 上不留残余：主库曾被隔离到 40 失败/41 后又整体搬走
        assert_eq!(
            names(&dir)
                .iter()
                .filter(|name| name.ends_with(".41") || name.ends_with(".40"))
                .count(),
            2
        );
        assert_eq!(fs::read(&occupied_main).unwrap(), b"old-main");
        assert_eq!(fs::read(&occupied_wal).unwrap(), b"old-wal");
        assert!(!dir.join(DB_FILE_NAME).exists());

        // 全部 1024 个序号都被占用 → Collision，原文件原地保留
        let dir = temp_dir("exhausted");
        fs::write(dir.join("x.bin"), b"keep").unwrap();
        for seq in 0..u64::from(MAX_CORRUPT_BACKUP_ATTEMPTS) {
            fs::write(
                dir.join(corrupt_file_name("x.bin", ts_ms, seq)),
                b"occupied",
            )
            .unwrap();
        }
        let roles = [("x.bin", dir.join("x.bin"))];
        let error = quarantine_group(&dir, &roles, ts_ms, 0).unwrap_err();
        assert!(matches!(error, StorageError::Collision));
        assert_eq!(fs::read(dir.join("x.bin")).unwrap(), b"keep");
    }

    #[test]
    fn single_file_quarantine_for_trust_repair() {
        let dir = temp_dir("single");
        fs::write(dir.join("trust_pins.json"), b"{broken").unwrap();
        let result = quarantine_single(&dir, "trust_pins.json").unwrap();
        assert_eq!(result.files.len(), 1);
        assert_eq!(
            result.files[0],
            dir.join(corrupt_file_name(
                "trust_pins.json",
                result.ts_ms,
                result.seq
            ))
        );
        assert_eq!(fs::read(&result.files[0]).unwrap(), b"{broken");
        assert!(!dir.join("trust_pins.json").exists());
        // 文件不存在：无事可做
        let result = quarantine_single(&dir, "trust_pins.json").unwrap();
        assert!(result.files.is_empty());
    }
}
