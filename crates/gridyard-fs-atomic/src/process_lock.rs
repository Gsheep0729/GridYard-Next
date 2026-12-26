// SPDX-License-Identifier: MIT OR Apache-2.0
//! OS 级进程单实例锁（`DEC-020` ④，`03` §8）。
//!
//! FFI 仅存在于本模块与平台层（全仓唯一受审 unsafe crate）。Linux/macOS：对 `<app_data_dir>/gridyard.lock`
//! 加 `flock(LOCK_EX | LOCK_NB)`，`EWOULDBLOCK` 即判定已有实例；Windows：具名互斥量
//! `Local\GridYard-Next.SingleInstance.<hash16>`（`CreateMutexW`，`ERROR_ALREADY_EXISTS` 即已有实例）。
//! 锁文件从不删除（避免删除与加锁之间的竞态）。锁随 [`SingleInstanceLock`] 的 `Drop` 释放。
//!
//! 这是由内核裁决的 OS 级互斥，不是进程内协作式应用锁：同一进程再次获取、另一个进程获取都会
//! 被内核拒绝。`app_data_dir` 必须已存在（本模块不创建目录，缺失即返回 `Io`）。

use std::io;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::fs::{File, OpenOptions};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

/// 锁文件名（Linux/macOS 的 flock 载体，位于 `app_data_dir` 下，从不删除）。
pub const LOCK_FILE_NAME: &str = "gridyard.lock";

/// 已规范化 Windows 目录的名称后缀。盘符路径和 UNC 路径的 verbatim 写法
/// 与普通写法指向同一目录。只处理已有规范路径，不自行折叠相对分量。
pub fn windows_directory_hash(canonical_dir: &str) -> String {
    let path = canonical_dir.replace('/', r"\").to_lowercase();
    let path = path.trim_end_matches('\\');
    let normalized = if let Some(unc) = path.strip_prefix(r"\\?\unc\") {
        format!(r"\\{unc}")
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(path).to_owned()
    };
    let digest = crate::sha256::sha256(normalized.as_bytes());
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// 互斥量与激活管道共用同一目录解析和哈希，路径不可解析时禁止回退。
pub fn windows_instance_hash(app_data_dir: &Path) -> io::Result<String> {
    let canonical = app_data_dir.canonicalize()?;
    if !canonical.metadata()?.is_dir() {
        return Err(io::Error::other("app_data_dir is not a directory"));
    }
    let path = canonical
        .to_str()
        .ok_or_else(|| io::Error::other("invalid app_data_dir encoding"))?;
    Ok(windows_directory_hash(path))
}

/// Windows 进程锁对象名（会话本地命名空间）。
pub fn windows_mutex_name(app_data_dir: &Path) -> io::Result<String> {
    Ok(format!(
        r"Local\GridYard-Next.SingleInstance.{}",
        windows_instance_hash(app_data_dir)?
    ))
}

/// 进程单实例锁错误。
#[derive(Debug)]
pub enum LockError {
    /// 另一个进程已持有单实例锁（对应 `02` §2.2 的 `AnotherInstanceRunning`）。
    AnotherInstanceRunning,
    /// 底层 OS 错误。
    Io(io::Error),
}

impl std::fmt::Display for LockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AnotherInstanceRunning => {
                write!(f, "another process already holds the single-instance lock")
            }
            Self::Io(err) => write!(f, "os error: {err}"),
        }
    }
}

impl std::error::Error for LockError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for LockError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

impl LockError {
    /// 对应的 `02` §2.2 规范错误码。
    pub fn code(&self) -> &'static str {
        match self {
            Self::AnotherInstanceRunning => "AnotherInstanceRunning",
            Self::Io(_) => "IoError",
        }
    }
}

/// 锁的内核载体。
#[derive(Debug)]
pub(crate) enum LockInner {
    /// Linux/macOS：持有 `flock` 的锁文件句柄；关闭即释放。
    #[cfg(unix)]
    FlockedFile(File),
    /// Windows：具名互斥量句柄；其 `Drop` 负责 `CloseHandle`。
    #[cfg(windows)]
    NamedMutex(crate::platform::OwnedMutex),
}

/// 已持有的进程单实例锁守卫；进程生命周期内持有，`Drop` 时释放。
#[derive(Debug)]
pub struct SingleInstanceLock {
    /// 锁载体（Linux/macOS 为锁文件路径；Windows 为互斥量名）。
    pub lock_path: PathBuf,
    /// 平台相关的内核载体。
    #[cfg_attr(
        not(any(unix, windows)),
        allow(
            dead_code,
            reason = "非 Linux/macOS/Windows 目标上永远取不到锁，本字段不会被读取"
        )
    )]
    pub(crate) inner: LockInner,
}

impl SingleInstanceLock {
    /// 获取 `app_data_dir` 对应的单实例锁（`03` §8）；已被其他进程持有时返回
    /// [`LockError::AnotherInstanceRunning`]（绝不阻塞等待）。
    ///
    /// 锁文件不存在时以 `0600` 创建，但**从不删除**。`app_data_dir` 不存在或不是目录时返回 `Io`。
    pub fn acquire(app_data_dir: &Path) -> Result<Self, LockError> {
        #[cfg(unix)]
        let result = acquire_flock(app_data_dir);
        #[cfg(windows)]
        let result = crate::platform::acquire_lock(app_data_dir);
        #[cfg(not(any(unix, windows)))]
        let result = {
            let _ = app_data_dir;
            Err(LockError::Io(io::Error::new(
                io::ErrorKind::Unsupported,
                "single-instance lock is unsupported on this platform",
            )))
        };
        result
    }
}

#[cfg(any(unix, windows))]
impl Drop for SingleInstanceLock {
    fn drop(&mut self) {
        match &mut self.inner {
            #[cfg(unix)]
            LockInner::FlockedFile(file) => {
                let _ = unlock_file(file);
                // `file` 随守卫一起析构并关闭；锁文件保留。
            }
            // Windows：显式释放互斥量并关闭句柄（幂等；随后 `OwnedMutex` 的 `Drop` 无事可做）。
            #[cfg(windows)]
            LockInner::NamedMutex(mutex) => mutex.release(),
        }
    }
}

/// 获取 OS 级进程单实例锁（冻结规格 `03` §7 API 表条目，等价于
/// [`SingleInstanceLock::acquire`]）。
pub fn acquire_single_instance_lock(app_data_dir: &Path) -> Result<SingleInstanceLock, LockError> {
    SingleInstanceLock::acquire(app_data_dir)
}

/// Linux/macOS：打开（必要时创建）锁文件并施加非阻塞独占 `flock`。
#[cfg(unix)]
fn acquire_flock(app_data_dir: &Path) -> Result<SingleInstanceLock, LockError> {
    let lock_path = app_data_dir.join(LOCK_FILE_NAME);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&lock_path)?;
    match flock_nonblocking(&file) {
        Ok(()) => Ok(SingleInstanceLock {
            lock_path,
            inner: LockInner::FlockedFile(file),
        }),
        Err(err) if is_would_block(&err) => Err(LockError::AnotherInstanceRunning),
        Err(err) => Err(LockError::Io(err)),
    }
}

/// `flock(fd, LOCK_EX | LOCK_NB)`：成功返回 0，锁被占用时置 `errno = EWOULDBLOCK`。
#[cfg(unix)]
fn flock_nonblocking(file: &File) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;
    // SAFETY: `file` 在调用期间存活，其原始描述符有效；`flock` 只读取描述符与整数操作标志，
    // 不读写任何 Rust 内存；`LOCK_EX` / `LOCK_NB` 取自 `libc`（未手抄常量）。
    let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// `flock(fd, LOCK_UN)`：显式解锁；随后的 `close` 同样会释放锁。
#[cfg(unix)]
fn unlock_file(file: &File) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;
    // SAFETY: 同 `flock_nonblocking`——描述符有效，`LOCK_UN` 为 `libc` 提供的整数标志。
    let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// `flock(LOCK_NB)` 的「锁已被占用」判定。
#[cfg(unix)]
fn is_would_block(err: &io::Error) -> bool {
    err.raw_os_error() == Some(libc::EWOULDBLOCK)
}
