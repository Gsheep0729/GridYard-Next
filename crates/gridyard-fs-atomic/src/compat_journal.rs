// SPDX-License-Identifier: MIT OR Apache-2.0
//! 兼容发布意图日志（`DEC-020` ③，`03` §7.3）。
//!
//! `<app_data_dir>/compat-publish.journal`：每行一条 JSON 意图记录。复制**开始前**落盘意图，
//! 成功后移除；启动时扫描可发现「复制中途崩溃」遗留的半成品（目标名存在且 `.part` 仍在）。
//! 本模块**绝不删除**任何用户侧文件名，只如实上报中断。
//!
//! 读写口径：
//! - `record` 以 `O_APPEND` 追加一行并 `sync_all`，写入前检查大小上限 [`MAX_JOURNAL_BYTES`]；
//! - `clear` 读取全文、去掉指定记录后经 [`crate::replace_owned_state_file`] 原子替换并 `sync_dir`
//!   （`DEC-022` ④；同一进程内的 `record` / `clear` 经进程级互斥量串行化，避免并发变更丢失）；
//! - 读取是**容错**的：空行与无法解析的行（崩溃时撕裂的半行）一律跳过——这是崩溃恢复日志，
//!   恰恰需要在写入方崩溃之后仍能被读出；`clear` 只移除指定记录，其余行原样保留。

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::PublishError;

/// 日志文件名（位于 `app_data_dir` 下）。
pub const JOURNAL_FILE_NAME: &str = "compat-publish.journal";
/// 日志读取上限（防止损坏或失控的日志撑爆内存；超出即报 `Io`）。
const MAX_JOURNAL_BYTES: usize = 1_048_576;
/// 实际读取上限：比 [`MAX_JOURNAL_BYTES`] 多 1 字节，足以判定超限而不必读完整个文件。
const MAX_JOURNAL_READ_BYTES: u64 = MAX_JOURNAL_BYTES as u64 + 1;

/// 串行化本进程内的日志变更：`clear` 的「截断 + 重写」不得与另一线程的 `record` 追加交错。
static MUTATION_GUARD: Mutex<()> = Mutex::new(());

/// 一条兼容发布意图。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompatIntent {
    /// 意图 ID（32 位小写 hex 随机）。
    pub id: String,
    /// 最终目标候选路径（用户接收目录内）。
    pub target: PathBuf,
    /// 暂存 `.part` 路径。
    pub part: PathBuf,
    /// 复制开始时的 `.part` 字节长度。
    pub len: u64,
}

/// 启动扫描发现的中断兼容发布。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompatInterrupted {
    /// 对应的意图记录。
    pub intent: CompatIntent,
}

/// 兼容发布意图日志句柄。
#[derive(Debug)]
pub struct CompatJournal {
    /// 日志文件路径（`<app_data_dir>/compat-publish.journal`）。
    pub path: PathBuf,
}

fn guard_poisoned() -> PublishError {
    PublishError::Io(io::Error::other("compat journal mutex poisoned"))
}

fn lock_mutation_guard() -> Result<std::sync::MutexGuard<'static, ()>, PublishError> {
    MUTATION_GUARD.lock().map_err(|_| guard_poisoned())
}

fn invalid_data(err: serde_json::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, err)
}

fn non_regular_journal() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "compat publish journal must be a regular file",
    )
}

fn existing_regular_journal(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => Ok(true),
        Ok(_) => Err(non_regular_journal()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

fn read_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    options
}

/// 读取全部非空行；文件不存在视作空日志。
///
/// 先限读再判超限：超限的日志最多读入 `MAX_JOURNAL_READ_BYTES` 字节，内存占用不随文件大小增长。
fn read_lines(path: &Path) -> io::Result<Vec<Vec<u8>>> {
    let mut bytes = Vec::new();
    match read_options().open(path) {
        Ok(file) => {
            if !file.metadata()?.file_type().is_file() {
                return Err(non_regular_journal());
            }
            file.take(MAX_JOURNAL_READ_BYTES).read_to_end(&mut bytes)?;
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    }
    if bytes.len() > MAX_JOURNAL_BYTES {
        return Err(io::Error::other(
            "compat publish journal exceeds the size limit",
        ));
    }
    Ok(bytes
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(<[u8]>::to_vec)
        .collect())
}

/// 打开（必要时创建）日志文件：追加写；新建时权限 `0600`（日志含用户接收目录内的路径，不依赖
/// 进程 umask）。
fn journal_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    options
}

/// 把已存在的日志收紧为 `0600`（Unix）：此前以放宽权限创建的旧日志。跳过符号链接，尽力而为。
fn restrict_to_owner(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_file()) {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// 该行是否为指定 ID 的意图记录；无法解析的行视为不匹配。
fn is_intent_line(line: &[u8], intent_id: &str) -> bool {
    serde_json::from_slice::<CompatIntent>(line)
        .map(|intent| intent.id == intent_id)
        .unwrap_or(false)
}

/// 路径所指的名字当前是否存在（不跟随符号链接）。
fn name_exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

impl CompatJournal {
    /// 打开（必要时创建）`app_data_dir` 下的意图日志。
    ///
    /// `app_data_dir` 必须已存在；本方法不创建目录。首次创建日志文件后对目录做一次 `fsync`。
    pub fn open(app_data_dir: &Path) -> Result<Self, PublishError> {
        let path = app_data_dir.join(JOURNAL_FILE_NAME);
        let existed = existing_regular_journal(&path).map_err(PublishError::Io)?;
        journal_options().open(&path).map_err(PublishError::Io)?;
        if !existed {
            let _ = crate::platform::sync_directory(app_data_dir);
        } else {
            restrict_to_owner(&path);
        }
        Ok(Self { path })
    }

    /// 步骤 (1)：写入前校验 [`MAX_JOURNAL_BYTES`] 上限，再追加一条意图并 `sync_all`。
    pub fn record(&self, intent: &CompatIntent) -> Result<(), PublishError> {
        if self.path.file_name() != Some(JOURNAL_FILE_NAME.as_ref()) {
            return Err(PublishError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "compat publish journal path must end with compat-publish.journal",
            )));
        }
        let mut line = serde_json::to_vec(intent).map_err(invalid_data)?;
        line.push(b'\n');
        let line_len = u64::try_from(line.len()).unwrap_or(u64::MAX);
        let _guard = lock_mutation_guard()?;
        let mut file = journal_options().open(&self.path)?;
        if !file.metadata()?.file_type().is_file() {
            return Err(PublishError::Io(non_regular_journal()));
        }
        let current_len = file.metadata()?.len();
        let needs_separator = if current_len > 0 {
            file.seek(SeekFrom::End(-1))?;
            let mut last = [0_u8; 1];
            file.read_exact(&mut last)?;
            last[0] != b'\n'
        } else {
            false
        };
        let separator_len = u64::from(needs_separator);
        if current_len
            .saturating_add(separator_len)
            .saturating_add(line_len)
            > MAX_JOURNAL_BYTES as u64
        {
            return Err(PublishError::Io(io::Error::other(
                "compat publish journal exceeds the size limit",
            )));
        }
        if needs_separator {
            // 崩溃可能在写入换行前留下撕裂尾行。补充分隔边界后，后续完整意图
            // 保持为独立记录，扫描器仍可跳过损坏尾行并恢复新记录。
            file.seek(SeekFrom::End(0))?;
            file.write_all(b"\n")?;
        }
        file.write_all(&line)?;
        file.sync_all()?;
        Ok(())
    }

    /// 步骤 (5)：原子移除指定意图记录并 `sync_dir`（`DEC-022` ④）。
    ///
    /// 只移除 ID 相符的那一条；其余行（含无法解析的行）原样保留。日志不存在时无事可做，返回 `Ok`。
    pub fn clear(&self, intent_id: &str) -> Result<(), PublishError> {
        if self.path.file_name() != Some(JOURNAL_FILE_NAME.as_ref()) {
            return Err(PublishError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "compat publish journal path must end with compat-publish.journal",
            )));
        }
        let _guard = lock_mutation_guard()?;
        let lines = read_lines(&self.path)?;
        // 日志不存在（或已为空）：无事可做，更不去凭空创建文件。
        if lines.is_empty() {
            return Ok(());
        }
        let mut buffer = Vec::new();
        for line in lines {
            if !is_intent_line(&line, intent_id) {
                buffer.extend_from_slice(&line);
                buffer.push(b'\n');
            }
        }
        let Some(app_data_dir) = self.path.parent() else {
            return Err(PublishError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "compat publish journal has no parent directory",
            )));
        };
        #[allow(
            clippy::disallowed_methods,
            reason = "DEC-022：compat-publish.journal 原子 clear()，仅作用于 app_data_dir 自有状态文件"
        )]
        crate::replace_owned_state_file(app_data_dir, Path::new(JOURNAL_FILE_NAME), &buffer)
            .map_err(|err| match err {
                crate::StateFileError::OwnedStatePathRejected => PublishError::Io(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "owned state path rejected for compat publish journal",
                )),
                crate::StateFileError::Io(io_err) => PublishError::Io(io_err),
            })?;
        Ok(())
    }

    /// 启动扫描：返回「目标名存在且 `.part` 仍在」的全部意图（即复制中断的半成品）。
    ///
    /// 只读取与上报，**不删除**任何文件。无法解析的行被跳过而不致整次扫描失败。
    pub fn scan_interrupted(&self) -> Result<Vec<CompatInterrupted>, PublishError> {
        let _guard = lock_mutation_guard()?;
        let mut interrupted = Vec::new();
        for line in read_lines(&self.path)? {
            let Ok(intent) = serde_json::from_slice::<CompatIntent>(&line) else {
                continue;
            };
            if name_exists(&intent.target) && name_exists(&intent.part) {
                interrupted.push(CompatInterrupted { intent });
            }
        }
        Ok(interrupted)
    }
}
