// SPDX-License-Identifier: MIT OR Apache-2.0
//! P0-M2 唯一允许 OS FFI 的隔离 crate；不承担产品路径/会话逻辑。
#![deny(unsafe_op_in_unsafe_fn)]

use std::{fmt, fs, io, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Kernel,
    /// 手册 M2c 明确许可的故障注入，不用于 M2a/b。
    InjectEinvalAndDenyHardLinks,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Trace {
    pub rename_attempts: u64,
    pub kernel_rename_calls: u64,
    pub einval: u64,
    pub fallback_attempts: u64,
    pub kernel_hard_link_calls: u64,
    pub unlink_calls: u64,
    pub injected_einval: u64,
    pub injected_hard_link_denials: u64,
}

impl Trace {
    pub fn add(&mut self, other: Self) {
        self.rename_attempts += other.rename_attempts;
        self.kernel_rename_calls += other.kernel_rename_calls;
        self.einval += other.einval;
        self.fallback_attempts += other.fallback_attempts;
        self.kernel_hard_link_calls += other.kernel_hard_link_calls;
        self.unlink_calls += other.unlink_calls;
        self.injected_einval += other.injected_einval;
        self.injected_hard_link_denials += other.injected_hard_link_denials;
    }
}

#[derive(Debug)]
pub enum PublishError {
    Collision,
    DiskPublishUnsupportedFs,
    UnsupportedPlatform,
    Io(io::Error),
    /// 链接已发布但源 unlink 失败：保留两份，不回滚/删除目标。
    PublishedButSourceRetained(io::Error),
}

impl fmt::Display for PublishError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Collision => f.write_str("Collision"),
            Self::DiskPublishUnsupportedFs => f.write_str("DiskPublishUnsupportedFs"),
            Self::UnsupportedPlatform => f.write_str("UnsupportedPlatform (Linux-only prototype)"),
            Self::Io(error) => write!(f, "publish I/O: {error}"),
            Self::PublishedButSourceRetained(error) => {
                write!(f, "published, but source retained: {error}")
            }
        }
    }
}

impl std::error::Error for PublishError {}

/// 不做 exists-then-rename、不加锁；只有内核无覆盖原语裁决目标归属。
pub fn publish_once(
    source: &Path,
    destination: &Path,
    mode: Mode,
    trace: &mut Trace,
) -> Result<(), PublishError> {
    if source == destination {
        return Err(PublishError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "source and destination must differ",
        )));
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (source, destination, mode, trace);
        Err(PublishError::UnsupportedPlatform)
    }
    #[cfg(target_os = "linux")]
    {
        trace.rename_attempts += 1;
        let renamed = match mode {
            Mode::Kernel => {
                trace.kernel_rename_calls += 1;
                linux::rename_noreplace(source, destination)
            }
            Mode::InjectEinvalAndDenyHardLinks => {
                trace.injected_einval += 1;
                Err(io::Error::from_raw_os_error(22)) // Linux EINVAL
            }
        };
        match renamed {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                return Err(PublishError::Collision);
            }
            // 仅明确 EINVAL 才走硬链；ENOSYS/权限等其它错误不偷偷降级。
            Err(error) if error.raw_os_error() == Some(22) => trace.einval += 1,
            Err(error) => return Err(PublishError::Io(error)),
        }
        trace.fallback_attempts += 1;
        let linked = match mode {
            Mode::Kernel => {
                trace.kernel_hard_link_calls += 1;
                fs::hard_link(source, destination)
            }
            Mode::InjectEinvalAndDenyHardLinks => {
                trace.injected_hard_link_denials += 1;
                Err(io::Error::from_raw_os_error(95)) // Linux EOPNOTSUPP
            }
        };
        match linked {
            Ok(()) => {
                trace.unlink_calls += 1;
                fs::remove_file(source).map_err(PublishError::PublishedButSourceRetained)
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                Err(PublishError::Collision)
            }
            Err(error)
                if error.kind() == io::ErrorKind::Unsupported
                    || matches!(error.raw_os_error(), Some(1 | 18 | 22 | 38 | 95)) =>
            {
                Err(PublishError::DiskPublishUnsupportedFs)
            }
            Err(error) => Err(PublishError::Io(error)),
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        ffi::CString,
        io,
        os::{raw::{c_char, c_int, c_uint}, unix::ffi::OsStrExt},
        path::Path,
    };

    // Linux UAPI: AT_FDCWD=-100, RENAME_NOREPLACE=1。由 glibc 直接封装真实 syscall。
    unsafe extern "C" {
        fn renameat2(
            olddirfd: c_int,
            oldpath: *const c_char,
            newdirfd: c_int,
            newpath: *const c_char,
            flags: c_uint,
        ) -> c_int;
    }

    pub(super) fn rename_noreplace(source: &Path, destination: &Path) -> io::Result<()> {
        let source = CString::new(source.as_os_str().as_bytes())
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        let destination = CString::new(destination.as_os_str().as_bytes())
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        // SAFETY: 两个 CString 在调用期间存活、以 NUL 结尾；仅传 Linux 固定整数，
        // 内核读取路径而不写 Rust 内存；没有暴露原始指针，也没有继承路径锁。
        let result = unsafe {
            renameat2(-100, source.as_ptr(), -100, destination.as_ptr(), 1)
        };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}
