// SPDX-License-Identifier: MIT OR Apache-2.0
//! Linux 平台原语层（`03` §7.1）：`renameat2(RENAME_NOREPLACE)` 与耐久边界。
//!
//! 仅在 `target_os = "linux"` 下由 `lib.rs` 经 `#[path]` 引入；其余平台各有一份同签名的实现
//! （`macos.rs` / `windows.rs` / `unsupported.rs`），接口即本文件的 `pub(crate)` 项。
//!
//! errno → 结果的映射表（`03` §7.1，Linux 行）：
//!
//! | 改名原语返回 | 处置 |
//! | :--- | :--- |
//! | `EEXIST` / `ENOTEMPTY` | `Collision` → 由调用方按 `name (n)` 避让 |
//! | `EINVAL (22)` | **唯一**允许回退 `hard_link + unlink` 的分支 |
//! | `ENOSYS` / `EPERM` / `EXDEV` / `EOPNOTSUPP` / `ErrorKind::Unsupported` | 不降级，`DiskPublishUnsupportedFs` |
//! | 其余 | `Io` |
//!
//! 硬链回退自身失败：`EEXIST` → `Collision`；`EPERM` / `EXDEV` / `EINVAL` / `ENOSYS` / `EOPNOTSUPP`
//! 或 `ErrorKind::Unsupported` → `DiskPublishUnsupportedFs`；其余 → `Io`。

use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// 本平台受支持（否则 [`crate::publish_once`] 一律返回 `UnsupportedPlatform`）。
pub(crate) const SUPPORTED: bool = true;

/// 写入 [`crate::Trace`] 的首选原语名（固定字面量）。
pub(crate) const RENAME_PRIMITIVE: &str = "renameat2(RENAME_NOREPLACE)";

/// 把路径转成以 NUL 结尾的 C 字符串；含内嵌 NUL 即 `InvalidInput`。
fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains an interior NUL byte",
        )
    })
}

/// 内核无覆盖改名：`renameat2(AT_FDCWD, src, AT_FDCWD, dst, RENAME_NOREPLACE)`。
///
/// 失败时原样返回 `errno`（经 glibc 的 `syscall` 包装置位）；不做任何降级，映射交给
/// [`crate::publish_once`]。
pub(crate) fn rename_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    let src = c_path(source)?;
    let dst = c_path(destination)?;
    #[cfg(any(test, feature = "audit-guard"))]
    {
        if let Some(err) =
            crate::fault_injection::next_failure(crate::fault_injection::Primitive::Rename)
        {
            return Err(err);
        }
    }
    // SAFETY: 两个 `CString` 在调用期间存活且以 NUL 结尾，内核只读取其中的路径字节、不写 Rust 内存；
    // 系统调用号、`AT_FDCWD` 与 `RENAME_NOREPLACE` 全部取自 `libc`（未手抄常量）；变参实参类型与
    // 内核 ABI（int、指针、unsigned int）一致；调用不持有任何 Rust 锁，也不转移指针所有权。
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            src.as_ptr(),
            libc::AT_FDCWD,
            dst.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// 仅 `EINVAL (22)`：首选原语不被该文件系统接受，允许回退 `hard_link + unlink`。
pub(crate) fn rename_error_allows_fallback(err: &io::Error) -> bool {
    err.raw_os_error() == Some(libc::EINVAL)
}

/// `ENOSYS` / `EPERM` / `EXDEV` / `EOPNOTSUPP` 或 `ErrorKind::Unsupported`：不降级。
pub(crate) fn rename_error_is_unsupported(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::Unsupported
        || matches!(
            err.raw_os_error(),
            Some(libc::ENOSYS | libc::EPERM | libc::EXDEV | libc::EOPNOTSUPP)
        )
}

/// 硬链失败且属于 `EPERM` / `EXDEV` / `EINVAL` / `ENOSYS` / `EOPNOTSUPP` 或 `ErrorKind::Unsupported`。
pub(crate) fn link_error_is_unsupported(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::Unsupported
        || matches!(
            err.raw_os_error(),
            Some(libc::EPERM | libc::EXDEV | libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP)
        )
}

/// 发布前：对即将成为目标的文件 `fsync`（此时尚无任何副作用）。
pub(crate) fn sync_file_before_publish(source: &Path) -> io::Result<()> {
    File::open(source)?.sync_all()
}

/// 发布后：对目录 `fsync` 使目录项变更落盘。
///
/// 目录句柄打不开（如无读权限的投递目录）或文件系统不支持目录 `fsync`（`EINVAL`）时视为尽力而为：
/// 这些不是磁盘错误，不应把内核已成功裁决的发布判为失败；其余错误原样传播。
pub(crate) fn sync_directory(dir: &Path) -> io::Result<()> {
    let directory = match File::open(dir) {
        Ok(open) => open,
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied => return Ok(()),
        Err(err) => return Err(err),
    };
    match directory.sync_all() {
        Ok(()) => Ok(()),
        Err(err) if err.raw_os_error() == Some(libc::EINVAL) => Ok(()),
        Err(err) => Err(err),
    }
}
