// SPDX-License-Identifier: MIT OR Apache-2.0
//! macOS 平台原语层（`03` §7.1）：`renamex_np(RENAME_EXCL)` + `fcntl(F_FULLFSYNC)`。
//!
//! 仅在 `target_os = "macos"` 下由 `lib.rs` 经 `#[path]` 引入（compile-guarded，归 `1.x`）；
//! 接口与 `linux.rs` / `windows.rs` / `unsupported.rs` 完全一致。
//!
//! errno → 结果的映射表（`03` §7.1，macOS 行）：
//!
//! | 改名原语返回 | 处置 |
//! | :--- | :--- |
//! | `EEXIST` / `ENOTEMPTY` | `Collision` → 由调用方按 `name (n)` 避让 |
//! | `EINVAL (22)` / `ENOTSUP (45)` / `EOPNOTSUPP (102)` | 允许回退 `hard_link + unlink` |
//! | `ENOSYS` / `EPERM` / `EXDEV` / `ErrorKind::Unsupported` | 不降级，`DiskPublishUnsupportedFs` |
//! | 其余 | `Io` |
//!
//! 硬链回退自身失败：`EEXIST` → `Collision`；`EPERM` / `EXDEV` / `EINVAL` / `ENOSYS` / `EOPNOTSUPP`
//! / `ENOTSUP` 或 `ErrorKind::Unsupported` → `DiskPublishUnsupportedFs`；其余 → `Io`。

use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::AsRawFd;
use std::path::Path;

/// 本平台受支持（否则 [`crate::publish_once`] 一律返回 `UnsupportedPlatform`）。
pub(crate) const SUPPORTED: bool = true;

/// 写入 [`crate::Trace`] 的首选原语名（固定字面量）。
pub(crate) const RENAME_PRIMITIVE: &str = "renamex_np(RENAME_EXCL)";

/// 把路径转成以 NUL 结尾的 C 字符串；含内嵌 NUL 即 `InvalidInput`。
fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains an interior NUL byte",
        )
    })
}

/// 内核无覆盖改名：`renamex_np(src, dst, RENAME_EXCL)`。
///
/// 失败时原样返回 `errno`；不做任何降级，映射交给 [`crate::publish_once`]。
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
    // SAFETY: 两个 `CString` 在调用期间存活且以 NUL 结尾，`renamex_np` 只读取其中的路径字节、
    // 不写 Rust 内存；`RENAME_EXCL` 取自 `libc`（未手抄常量），类型 `c_uint` 与形参一致；
    // 调用不持有任何 Rust 锁，也不转移指针所有权。
    let result = unsafe { libc::renamex_np(src.as_ptr(), dst.as_ptr(), libc::RENAME_EXCL) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// 仅 `EINVAL` / `ENOTSUP` / `EOPNOTSUPP`：允许回退 `hard_link + unlink`。
pub(crate) fn rename_error_allows_fallback(err: &io::Error) -> bool {
    matches!(
        err.raw_os_error(),
        Some(libc::EINVAL | libc::ENOTSUP | libc::EOPNOTSUPP)
    )
}

/// `ENOSYS` / `EPERM` / `EXDEV` 或非回退类的 `ErrorKind::Unsupported`：不降级。
/// 先排除 [`rename_error_allows_fallback`]，避免 macOS 把 `ENOTSUP`/`EOPNOTSUPP` 归类为
/// `ErrorKind::Unsupported` 时抢先截断硬链回退（闭合 `BASE-005`）。
pub(crate) fn rename_error_is_unsupported(err: &io::Error) -> bool {
    !rename_error_allows_fallback(err)
        && (err.kind() == io::ErrorKind::Unsupported
            || matches!(
                err.raw_os_error(),
                Some(libc::ENOSYS | libc::EPERM | libc::EXDEV)
            ))
}

/// 硬链失败且属于 `EPERM` / `EXDEV` / `EINVAL` / `ENOSYS` / `EOPNOTSUPP` / `ENOTSUP` 或
/// `ErrorKind::Unsupported`。
pub(crate) fn link_error_is_unsupported(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::Unsupported
        || matches!(
            err.raw_os_error(),
            Some(
                libc::EPERM
                    | libc::EXDEV
                    | libc::EINVAL
                    | libc::ENOSYS
                    | libc::EOPNOTSUPP
                    | libc::ENOTSUP
            )
        )
}

/// 发布前：对即将成为目标的文件先 `fsync`，再做 macOS 特有的 `F_FULLFSYNC`（落盘到永久介质）。
///
/// `fsync` 失败原样传播（此时尚无副作用）；卷不支持 `F_FULLFSYNC` 时视为尽力而为。
pub(crate) fn sync_file_before_publish(source: &Path) -> io::Result<()> {
    let file = File::open(source)?;
    file.sync_all()?;
    full_fsync(&file)
}

/// 发布后：对目录 `fsync` + `F_FULLFSYNC`，使目录项变更落盘。
///
/// 目录句柄打不开（如无读权限的投递目录）或卷不支持 `F_FULLFSYNC`（`ENOTSUP` / `EOPNOTSUPP` /
/// `EINVAL`，常见于网络盘与 exFAT）时视为尽力而为；其余错误原样传播。
pub(crate) fn sync_directory(dir: &Path) -> io::Result<()> {
    let directory = match File::open(dir) {
        Ok(open) => open,
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied => return Ok(()),
        Err(err) => return Err(err),
    };
    directory.sync_all()?;
    full_fsync(&directory)
}

/// `fcntl(fd, F_FULLFSYNC, 0)`：要求驱动把数据与必要的元数据刷入永久介质。
///
/// 卷不支持该操作（`ENOTSUP` / `EOPNOTSUPP` / `EINVAL`）时返回 `Ok`：调用方此前已完成普通 `fsync`，
/// 这不是磁盘错误，不应把已成功的发布判为失败。
fn full_fsync(file: &File) -> io::Result<()> {
    // SAFETY: `file` 在调用期间存活，其原始描述符有效；`F_FULLFSYNC` 取自 `libc`，第三个变参
    // 为整数 0，调用不读写任何 Rust 内存。
    let result = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_FULLFSYNC, 0) };
    if result == 0 {
        return Ok(());
    }
    let err = io::Error::last_os_error();
    match err.raw_os_error() {
        Some(libc::ENOTSUP | libc::EOPNOTSUPP | libc::EINVAL) => Ok(()),
        _ => Err(err),
    }
}
