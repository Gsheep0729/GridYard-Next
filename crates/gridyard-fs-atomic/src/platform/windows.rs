// SPDX-License-Identifier: MIT OR Apache-2.0
//! Windows 平台原语层（`03` §7.1）：`MoveFileExW(src, dst, 0)`、耐久边界、CSPRNG 与具名互斥量。
//!
//! 仅在 `windows` 目标下由 `lib.rs` 经 `#[path]` 引入（compile-guarded，归 GA）；接口与
//! `linux.rs` / `macos.rs` / `unsupported.rs` 完全一致。本文件是 Windows 目标上唯一引用
//! `windows-sys` 的位置，所需 feature：`Win32_Foundation`、`Win32_Security`、
//! `Win32_Security_Cryptography`、`Win32_Storage_FileSystem`、`Win32_System_Threading`。
//!
//! 错误码 → 结果的映射表（`03` §7.1，Windows 行）：
//!
//! | `MoveFileExW` 返回 | 处置 |
//! | :--- | :--- |
//! | `ERROR_FILE_EXISTS (80)` / `ERROR_ALREADY_EXISTS (183)` | `Collision` → 由调用方按 `name (n)` 避让 |
//! | `ERROR_SHARING_VIOLATION (32)` | 初次调用之外至多再重试 `MAX_SHARING_RETRIES` 次（`4 ms << attempt`），耗尽后 `Io` |
//! | `ERROR_INVALID_FUNCTION (1)` / `ERROR_NOT_SAME_DEVICE (17)` / `ERROR_NOT_SUPPORTED (50)` / `ERROR_INVALID_PARAMETER (87)` | 不降级，`DiskPublishUnsupportedFs` |
//! | 其余 | `Io` |
//!
//! Windows **没有**硬链回退：`rename_error_allows_fallback` 恒为 `false`。

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER,
    ERROR_NOT_SAME_DEVICE, ERROR_NOT_SUPPORTED, ERROR_SHARING_VIOLATION, GetLastError, HANDLE,
    TRUE, WIN32_ERROR,
};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
};
use windows_sys::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex};

use crate::process_lock::{LockError, LockInner, SingleInstanceLock};

/// 本平台受支持（否则 [`crate::publish_once`] 一律返回 `UnsupportedPlatform`）。
pub(crate) const SUPPORTED: bool = true;

/// 写入 [`crate::Trace`] 的首选原语名（固定字面量）。
pub(crate) const RENAME_PRIMITIVE: &str = "MoveFileExW(0)";

/// 单实例互斥量名（会话本地命名空间 `Local\`）。
pub(crate) const MUTEX_NAME: &str = "Local\\GridYard-Next.SingleInstance";

/// `dwFlags = 0`：**不传** `MOVEFILE_REPLACE_EXISTING`（覆写既有文件）与 `MOVEFILE_COPY_ALLOWED`
/// （跨卷时退化为「复制 + 删除」的非原子路径）。
const NO_REPLACE_FLAGS: MOVE_FILE_FLAGS = 0;

/// DOS 设备保留名（不区分大小写，带扩展名同样保留）。
const RESERVED_DEVICE_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// 把路径转成以 NUL 结尾的 UTF-16 串；含内嵌 NUL 即 `InvalidInput`。
fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let mut units: Vec<u16> = path.as_os_str().encode_wide().collect();
    if units.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains an interior NUL",
        ));
    }
    units.push(0);
    Ok(units)
}

/// 取出 `WIN32_ERROR`（`io::Error::last_os_error` 携带的就是它）。
fn raw_code(err: &io::Error) -> Option<WIN32_ERROR> {
    err.raw_os_error().and_then(|code| u32::try_from(code).ok())
}

/// 是否只有杀毒软件等造成的短暂 `ERROR_SHARING_VIOLATION` 需要有界重试。
fn is_sharing_violation(err: &io::Error) -> bool {
    raw_code(err) == Some(ERROR_SHARING_VIOLATION)
}

/// `4 ms << attempt` 退避。
fn sharing_backoff(attempt: u32) -> Duration {
    Duration::from_millis(crate::SHARING_RETRY_BACKOFF_MS << attempt)
}

/// 内核无覆盖改名：`MoveFileExW(src, dst, 0)`——目标已存在即失败，绝不覆写。
///
/// 仅 `ERROR_SHARING_VIOLATION` 有界重试；失败时原样返回 `WIN32_ERROR`，映射交给
/// [`crate::publish_once`]。
pub(crate) fn rename_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    let src = wide(source)?;
    let dst = wide(destination)?;
    #[cfg(any(test, feature = "audit-guard"))]
    {
        if let Some(err) =
            crate::fault_injection::next_failure(crate::fault_injection::Primitive::Rename)
        {
            return Err(err);
        }
    }
    let mut attempt: u32 = 0;
    loop {
        // SAFETY: `src` / `dst` 是存活到调用结束、以 NUL 结尾的 UTF-16 缓冲，`MoveFileExW` 只读取
        // 其中的路径；`NO_REPLACE_FLAGS` 为 0，不含覆写与跨卷复制标志；函数不写 Rust 内存，
        // 不转移指针所有权，失败原因通过 `GetLastError` 读取（随后立即由 `last_os_error` 取出）。
        if unsafe { MoveFileExW(src.as_ptr(), dst.as_ptr(), NO_REPLACE_FLAGS) } != 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if !is_sharing_violation(&err) || attempt >= crate::MAX_SHARING_RETRIES {
            return Err(err);
        }
        thread::sleep(sharing_backoff(attempt));
        attempt += 1;
    }
}

/// Windows 无硬链回退。
pub(crate) fn rename_error_allows_fallback(_err: &io::Error) -> bool {
    false
}

/// `ERROR_INVALID_FUNCTION` / `ERROR_NOT_SAME_DEVICE` / `ERROR_NOT_SUPPORTED` /
/// `ERROR_INVALID_PARAMETER`：不降级。
pub(crate) fn rename_error_is_unsupported(err: &io::Error) -> bool {
    is_unsupported_move_error(err)
}

/// 与改名原语同一组错误码（Windows 上硬链回退不可达，仅为保持平台层接口一致）。
pub(crate) fn link_error_is_unsupported(err: &io::Error) -> bool {
    is_unsupported_move_error(err)
}

fn is_unsupported_move_error(err: &io::Error) -> bool {
    matches!(
        raw_code(err),
        Some(
            ERROR_INVALID_FUNCTION
                | ERROR_NOT_SAME_DEVICE
                | ERROR_NOT_SUPPORTED
                | ERROR_INVALID_PARAMETER
        )
    )
}

/// Windows 保留设备名、NTFS 数据流分隔符与尾随 `.`/空格：拒绝，防止发布到设备或别名路径。
pub(crate) fn reserved_file_name_reason(name: &str) -> Option<&'static str> {
    if name.ends_with('.') || name.ends_with(' ') {
        return Some("file name ends with a dot or space");
    }
    if name.contains(':') {
        return Some("file name contains ':' (alternate data stream separator)");
    }
    let stem = name.split('.').next().unwrap_or_default();
    let reserved = RESERVED_DEVICE_NAMES
        .iter()
        .any(|device| device.eq_ignore_ascii_case(stem))
        || stem.eq_ignore_ascii_case("CONIN$")
        || stem.eq_ignore_ascii_case("CONOUT$");
    if reserved {
        return Some("file name is a reserved device name");
    }
    None
}

/// 发布前：对即将成为目标的文件 `FlushFileBuffers`（`sync_all`）。
///
/// `FlushFileBuffers` 要求句柄具有写访问权，故以读写方式打开；杀毒软件短暂占用导致的
/// `ERROR_SHARING_VIOLATION` 按同一有界退避重试，其余错误原样返回（此时尚无副作用）。
pub(crate) fn sync_file_before_publish(source: &Path) -> io::Result<()> {
    let file = open_for_flush_with_retry(source)?;
    file.sync_all()
}

fn open_for_flush_with_retry(source: &Path) -> io::Result<File> {
    let mut attempt: u32 = 0;
    loop {
        let err = match OpenOptions::new().read(true).write(true).open(source) {
            Ok(file) => return Ok(file),
            Err(err) => err,
        };
        if !is_sharing_violation(&err) || attempt >= crate::MAX_SHARING_RETRIES {
            return Err(err);
        }
        thread::sleep(sharing_backoff(attempt));
        attempt += 1;
    }
}

/// 发布后的目录落盘：Windows 目录句柄不支持 `FlushFileBuffers`，元数据由文件系统日志保证，
/// 此处为有记录的空操作。
pub(crate) fn sync_directory(_dir: &Path) -> io::Result<()> {
    Ok(())
}

/// CSPRNG：`BCryptGenRandom(NULL, buf, len, BCRYPT_USE_SYSTEM_PREFERRED_RNG)`。
pub(crate) fn fill_random(buffer: &mut [u8]) -> io::Result<()> {
    let len =
        u32::try_from(buffer.len()).map_err(|_| io::Error::other("random buffer is too large"))?;
    // SAFETY: `buffer` 在调用期间存活，`len` 是它以字节计的精确长度，函数只向该缓冲写入；
    // `BCRYPT_USE_SYSTEM_PREFERRED_RNG` 允许算法句柄为空（由系统选择提供程序）。
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buffer.as_mut_ptr(),
            len,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "BCryptGenRandom failed with NTSTATUS 0x{status:08X}"
        )))
    }
}

/// 具名互斥量句柄（进程生命周期内持有）。
///
/// 内部是 `Option`：`release` 取走句柄并执行 `ReleaseMutex` + `CloseHandle`，因此显式释放与
/// `Drop` 可以安全共存（幂等，绝不会重复关闭同一句柄）。
#[derive(Debug)]
pub(crate) struct OwnedMutex(Option<HANDLE>);

// SAFETY: 句柄是本进程独占引用的内核对象，可跨线程移动；互斥量自身的同步由内核保证。
unsafe impl Send for OwnedMutex {}
// SAFETY: 同上——仅通过内核 API 访问句柄，不涉及共享可变内存。
unsafe impl Sync for OwnedMutex {}

impl OwnedMutex {
    /// 释放所有权并关闭句柄；已释放时无事可做。
    pub(crate) fn release(&mut self) {
        let Some(handle) = self.0.take() else {
            return;
        };
        // SAFETY: 句柄来自成功的 `CreateMutexW`；`take` 保证它只在这里被释放与关闭这一次。
        unsafe { ReleaseMutex(handle) };
        // SAFETY: 同上；关闭之后不再使用该句柄。
        unsafe { CloseHandle(handle) };
    }
}

impl Drop for OwnedMutex {
    fn drop(&mut self) {
        self.release();
    }
}

/// `CreateMutexW(NULL, TRUE, "Local\GridYard-Next.SingleInstance")`；`ERROR_ALREADY_EXISTS`
/// 即另一个实例在运行（关闭刚取得的重复句柄并返回 `AnotherInstanceRunning`）。
pub(crate) fn acquire_lock(app_data_dir: &Path) -> Result<SingleInstanceLock, LockError> {
    let meta = std::fs::metadata(app_data_dir).map_err(LockError::Io)?;
    if !meta.is_dir() {
        return Err(LockError::Io(io::Error::other(
            "app_data_dir is not a directory",
        )));
    }
    let name = wide(Path::new(MUTEX_NAME)).map_err(LockError::Io)?;
    // SAFETY: `name` 是存活到调用结束、以 NUL 结尾的 UTF-16 缓冲；安全属性传空表示默认描述符且
    // 不可继承；`bInitialOwner = TRUE` 让调用线程取得所有权；函数只返回句柄，不写 Rust 内存。
    let handle = unsafe { CreateMutexW(std::ptr::null(), TRUE, name.as_ptr()) };
    if handle.is_null() {
        return Err(LockError::Io(io::Error::last_os_error()));
    }
    // SAFETY: `GetLastError` 无参数、无前置条件，只读取调用线程的「上次错误」槽；必须紧跟在
    // `CreateMutexW` 之后调用，中间不得夹入其他系统调用。
    let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let mutex = OwnedMutex(Some(handle));
    if already_exists {
        drop(mutex);
        return Err(LockError::AnotherInstanceRunning);
    }
    Ok(SingleInstanceLock {
        lock_path: PathBuf::from(MUTEX_NAME),
        inner: LockInner::NamedMutex(mutex),
    })
}
