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
            Self::UnsupportedPlatform => f.write_str("UnsupportedPlatform"),
            Self::Io(error) => write!(f, "publish I/O: {error}"),
            Self::PublishedButSourceRetained(error) => {
                write!(f, "published, but source retained: {error}")
            }
        }
    }
}

impl std::error::Error for PublishError {}

/// 读取原型产物的硬链接数。查询失败时不推定产物独立。
pub fn hard_link_count(path: &Path) -> io::Result<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        u32::try_from(fs::metadata(path)?.nlink())
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }
    #[cfg(windows)]
    {
        windows::hard_link_count(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// 返回当前原生线程的可审计身份。Linux 的 harness 仍保留 `/proc/thread-self`
/// 读取语义；Windows/macOS 使用本 crate 内的最小 OS 身份 FFI。
pub fn native_thread_id() -> io::Result<u64> {
    #[cfg(target_os = "linux")]
    {
        let link = fs::read_link("/proc/thread-self")?;
        let value = link
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no Linux task id"))?;
        value
            .parse::<u64>()
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }
    #[cfg(windows)]
    {
        windows::native_thread_id()
    }
    #[cfg(target_os = "macos")]
    {
        macos::native_thread_id()
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "native thread identity is unsupported on this target",
        ))
    }
}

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
    #[cfg(target_os = "linux")]
    {
        linux::publish(source, destination, mode, trace)
    }
    #[cfg(windows)]
    {
        windows::publish(source, destination, mode, trace)
    }
    #[cfg(target_os = "macos")]
    {
        macos::publish(source, destination, mode, trace)
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let _ = (source, destination, mode, trace);
        Err(PublishError::UnsupportedPlatform)
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{Mode, PublishError, Trace};
    use std::{
        ffi::CString,
        fs, io,
        os::{
            raw::{c_char, c_int, c_uint},
            unix::ffi::OsStrExt,
        },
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

    pub(super) fn publish(
        source: &Path,
        destination: &Path,
        mode: Mode,
        trace: &mut Trace,
    ) -> Result<(), PublishError> {
        trace.rename_attempts += 1;
        let renamed = match mode {
            Mode::Kernel => {
                trace.kernel_rename_calls += 1;
                rename_noreplace(source, destination)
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

    fn rename_noreplace(source: &Path, destination: &Path) -> io::Result<()> {
        let source = CString::new(source.as_os_str().as_bytes())
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        let destination = CString::new(destination.as_os_str().as_bytes())
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        // SAFETY: 两个 CString 在调用期间存活、以 NUL 结尾；仅传 Linux 固定整数，
        // 内核读取路径而不写 Rust 内存；没有暴露原始指针，也没有继承路径锁。
        let result = unsafe { renameat2(-100, source.as_ptr(), -100, destination.as_ptr(), 1) };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::{Mode, PublishError, Trace};
    use std::{
        fs, io,
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, RawHandle},
        },
        path::Path,
        thread,
        time::Duration,
    };

    const ERROR_FILE_EXISTS: i32 = 80;
    const ERROR_ALREADY_EXISTS: i32 = 183;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_INVALID_FUNCTION: i32 = 1;
    const ERROR_NOT_SAME_DEVICE: i32 = 17;
    const ERROR_NOT_SUPPORTED: i32 = 50;
    const ERROR_INVALID_PARAMETER: i32 = 87;
    const MAX_SHARING_RETRIES: u32 = 5;

    // Win32 BY_HANDLE_FILE_INFORMATION. Each FILETIME is two DWORDs, aligned to 4.
    #[repr(C)]
    #[derive(Default)]
    struct ByHandleFileInformation {
        file_attributes: u32,
        creation_time: [u32; 2],
        last_access_time: [u32; 2],
        last_write_time: [u32; 2],
        volume_serial_number: u32,
        file_size_high: u32,
        file_size_low: u32,
        number_of_links: u32,
        file_index_high: u32,
        file_index_low: u32,
    }
    const _: () = assert!(size_of::<ByHandleFileInformation>() == 52);
    const _: () = assert!(std::mem::offset_of!(ByHandleFileInformation, number_of_links) == 40);

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(file: RawHandle, info: *mut ByHandleFileInformation) -> i32;
        fn MoveFileExW(
            existing_file_name: *const u16,
            new_file_name: *const u16,
            flags: u32,
        ) -> i32;
        fn GetCurrentThreadId() -> u32;
    }

    pub(super) fn hard_link_count(path: &Path) -> io::Result<u32> {
        let file = fs::File::open(path)?;
        let mut info = ByHandleFileInformation::default();
        // SAFETY: File owns the live handle for this call. The output is writable,
        // correctly aligned C storage; the API retains neither pointer nor handle.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(info.number_of_links)
    }

    pub(super) fn native_thread_id() -> io::Result<u64> {
        // SAFETY: GetCurrentThreadId has no pointer arguments and returns the calling
        // thread's stable Windows thread identifier.
        Ok(u64::from(unsafe { GetCurrentThreadId() }))
    }

    pub(super) fn publish(
        source: &Path,
        destination: &Path,
        mode: Mode,
        trace: &mut Trace,
    ) -> Result<(), PublishError> {
        trace.rename_attempts += 1;
        let renamed = match mode {
            Mode::Kernel => {
                let (result, calls) = move_no_replace(source, destination);
                trace.kernel_rename_calls += calls;
                result
            }
            Mode::InjectEinvalAndDenyHardLinks => {
                trace.injected_einval += 1;
                Err(io::Error::from_raw_os_error(22))
            }
        };
        match renamed {
            Ok(()) => return Ok(()),
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(ERROR_FILE_EXISTS | ERROR_ALREADY_EXISTS)
                ) =>
            {
                return Err(PublishError::Collision);
            }
            Err(error)
                if mode == Mode::InjectEinvalAndDenyHardLinks
                    && error.raw_os_error() == Some(22) =>
            {
                trace.einval += 1;
            }
            Err(error) if mode == Mode::InjectEinvalAndDenyHardLinks => {
                return Err(PublishError::Io(error));
            }
            Err(error) if unsupported(error.raw_os_error(), error.kind()) => {
                return Err(PublishError::DiskPublishUnsupportedFs);
            }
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
                Err(io::Error::from_raw_os_error(95))
            }
        };
        match linked {
            Ok(()) => {
                trace.unlink_calls += 1;
                fs::remove_file(source).map_err(PublishError::PublishedButSourceRetained)
            }
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(ERROR_FILE_EXISTS | ERROR_ALREADY_EXISTS)
                ) =>
            {
                Err(PublishError::Collision)
            }
            Err(error) if unsupported(error.raw_os_error(), error.kind()) => {
                Err(PublishError::DiskPublishUnsupportedFs)
            }
            Err(error) => Err(PublishError::Io(error)),
        }
    }

    fn unsupported(raw: Option<i32>, kind: io::ErrorKind) -> bool {
        kind == io::ErrorKind::Unsupported
            || matches!(
                raw,
                Some(
                    ERROR_INVALID_FUNCTION
                        | ERROR_NOT_SAME_DEVICE
                        | ERROR_NOT_SUPPORTED
                        | ERROR_INVALID_PARAMETER
                        | 18
                        | 22
                        | 38
                        | 95
                )
            )
    }

    fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let mut value: Vec<u16> = path.as_os_str().encode_wide().collect();
        if value.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path contains NUL",
            ));
        }
        value.push(0);
        Ok(value)
    }

    fn move_no_replace(source: &Path, destination: &Path) -> (io::Result<()>, u64) {
        let source = match wide(source) {
            Ok(value) => value,
            Err(error) => return (Err(error), 0),
        };
        let destination = match wide(destination) {
            Ok(value) => value,
            Err(error) => return (Err(error), 0),
        };
        let mut calls = 0_u64;
        for attempt in 0..=MAX_SHARING_RETRIES {
            calls += 1;
            // SAFETY: both UTF-16 vectors are NUL terminated and live for this call;
            // flags=0 deliberately excludes MOVEFILE_REPLACE_EXISTING and COPY_ALLOWED.
            let result = unsafe { MoveFileExW(source.as_ptr(), destination.as_ptr(), 0) };
            if result != 0 {
                return (Ok(()), calls);
            }
            let error = io::Error::last_os_error();
            let sharing = error.raw_os_error() == Some(ERROR_SHARING_VIOLATION);
            if !sharing || attempt == MAX_SHARING_RETRIES {
                return (Err(error), calls);
            }
            thread::sleep(Duration::from_millis(4_u64 << attempt));
        }
        (
            Err(io::Error::other("bounded Windows retry exhausted")),
            calls,
        )
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::{Mode, PublishError, Trace};
    use std::{
        ffi::CString,
        fs, io,
        os::{
            raw::{c_char, c_int, c_uint},
            unix::{ffi::OsStrExt, io::AsRawFd},
        },
        path::Path,
    };

    const EPERM: i32 = 1;
    const EXDEV: i32 = 18;
    const EINVAL: i32 = 22;
    const ENOTSUP: i32 = 45;
    const ENOSYS: i32 = 78;
    const EOPNOTSUPP: i32 = 102;
    const RENAME_EXCL: c_uint = 0x0004;
    const F_FULLFSYNC: c_int = 51;

    unsafe extern "C" {
        fn renamex_np(old: *const c_char, new: *const c_char, flags: c_uint) -> c_int;
        fn fcntl(fd: c_int, command: c_int, argument: c_int) -> c_int;
        fn pthread_threadid_np(thread: usize, thread_id: *mut u64) -> c_int;
        fn pthread_self() -> usize;
    }

    pub(super) fn native_thread_id() -> io::Result<u64> {
        let mut id = 0_u64;
        // SAFETY: pthread_self identifies the calling thread; pthread_threadid_np writes
        // exactly one u64 into the valid local output pointer.
        let result = unsafe { pthread_threadid_np(pthread_self(), &mut id) };
        if result == 0 {
            Ok(id)
        } else {
            Err(io::Error::from_raw_os_error(result))
        }
    }

    pub(super) fn publish(
        source: &Path,
        destination: &Path,
        mode: Mode,
        trace: &mut Trace,
    ) -> Result<(), PublishError> {
        trace.rename_attempts += 1;
        let renamed = match mode {
            Mode::Kernel => {
                trace.kernel_rename_calls += 1;
                fullfsync(source).map_err(PublishError::Io)?;
                rename_noreplace(source, destination)
            }
            Mode::InjectEinvalAndDenyHardLinks => {
                trace.injected_einval += 1;
                Err(io::Error::from_raw_os_error(EINVAL))
            }
        };
        match renamed {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                return Err(PublishError::Collision);
            }
            Err(error) if matches!(error.raw_os_error(), Some(EINVAL | ENOTSUP | EOPNOTSUPP)) => {
                trace.einval += 1;
            }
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
                Err(io::Error::from_raw_os_error(EOPNOTSUPP))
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
                    || matches!(
                        error.raw_os_error(),
                        Some(EPERM | EXDEV | EINVAL | ENOTSUP | ENOSYS | EOPNOTSUPP)
                    ) =>
            {
                Err(PublishError::DiskPublishUnsupportedFs)
            }
            Err(error) => Err(PublishError::Io(error)),
        }
    }

    fn c_path(path: &Path) -> io::Result<CString> {
        CString::new(path.as_os_str().as_bytes())
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))
    }

    fn rename_noreplace(source: &Path, destination: &Path) -> io::Result<()> {
        let source = c_path(source)?;
        let destination = c_path(destination)?;
        // SAFETY: both CString values live through the call and contain NUL terminated
        // paths; renamex_np writes no Rust memory.
        let result = unsafe { renamex_np(source.as_ptr(), destination.as_ptr(), RENAME_EXCL) };
        if result == 0 {
            Ok(())
        } else {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(17) {
                Err(io::Error::from(io::ErrorKind::AlreadyExists))
            } else {
                Err(error)
            }
        }
    }

    fn fullfsync(path: &Path) -> io::Result<()> {
        let file = fs::OpenOptions::new().read(true).open(path)?;
        // SAFETY: the descriptor belongs to the still-live File and F_FULLFSYNC takes
        // a scalar argument; it does not access Rust memory.
        let result = unsafe { fcntl(file.as_raw_fd(), F_FULLFSYNC, 0) };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}
