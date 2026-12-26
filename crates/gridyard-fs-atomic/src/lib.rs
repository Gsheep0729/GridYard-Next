// SPDX-License-Identifier: MIT OR Apache-2.0
//! `gridyard-fs-atomic` — 跨平台无覆盖原子发布。
//!
//! 宪章定位（`AGENTS.md` §2.2，`DEC-007` / `DEC-020`，冻结规格
//! `docs/specs/03-storage-sqlite-and-backup.md` §7–§8）：
//!
//! - 本 crate 是**全仓唯一**允许受审 `unsafe` / OS FFI 的 crate；其余业务 crate 一律
//!   `#![forbid(unsafe_code)]`。每个 `unsafe` 块必须带 `// SAFETY:` 注释（`undocumented_unsafe_blocks`）。
//! - 依赖统一为 `libc`（Linux/macOS）+ `windows-sys`（Windows，钉死与 `tokio` 相同的单一版本）；
//!   **严禁**手抄 syscall 常量或裸 extern 声明。
//! - 默认严格 fail-closed：目标文件系统既不支持无覆盖原子改名也不支持硬链时返回
//!   [`PublishError::DiskPublishUnsupportedFs`]，提示更换本地目录。
//! - **绝不**以覆写型改名发布用户文件，**绝不**退化为进程内协作式应用锁；
//!   覆写型改名只允许出现在 [`replace_owned_state_file`] 内部（全仓唯一位置，CI grep 门禁）。
//! - 「兼容发布模式」（[`publish_compat_journaled`]）默认关闭，须用户显式开启；它不保证原子可见。
//!   原未经日志的 `publish_compat` 已按 `DEC-022` 移除，仅公开 `publish_compat_journaled`。
//! - 故障注入入口仅供 `cfg(test)` 与 `audit-guard` feature，不进生产构建。
//!
//! 公开 API 签名由冻结规格 `03` §7 定死。签名若需变更须先走 `DECISION-REGISTER`，严禁擅改。
//! 冻结签名之外仅新增两个纯函数 [`avoided_file_name`] / [`avoided_dir_name`]（`name (n)` 命名规则，
//! 供调用方为空目录等场景复用同一口径）。

#![deny(unsafe_op_in_unsafe_fn)]
#![warn(missing_docs)]

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

#[cfg(any(test, feature = "audit-guard"))]
pub mod fault_injection;
#[cfg(target_os = "linux")]
#[path = "platform/linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "platform/macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "platform/windows.rs"]
mod platform;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
#[path = "platform/unsupported.rs"]
mod platform;
mod random;
mod sha256;

pub mod compat_journal;
pub mod process_lock;

pub use compat_journal::{CompatIntent, CompatInterrupted, CompatJournal};
pub use process_lock::{LockError, SingleInstanceLock, acquire_single_instance_lock};

/// `name (n)` 同名避让的尝试上限（`03` §7.1）。
pub const MAX_NAME_AVOID_ATTEMPTS: u32 = 64;
/// Windows `ERROR_SHARING_VIOLATION` 的有界重试次数（`03` §7.1）。
pub const MAX_SHARING_RETRIES: u32 = 5;
/// Windows 共享冲突重试的退避步长（`4 ms << attempt`）。
pub const SHARING_RETRY_BACKOFF_MS: u64 = 4;
/// 兼容发布模式的分块复制块长（`03` §7.3）。
pub const COMPAT_COPY_CHUNK_BYTES: usize = 1_048_576;

/// 硬链回退中的 `link` 调用在 [`Trace`] 中记录的原语名。
const HARD_LINK_PRIMITIVE: &str = "hard_link";
/// 硬链回退中的暂存源 `unlink` 调用在 [`Trace`] 中记录的原语名。
const UNLINK_PRIMITIVE: &str = "unlink(staging)";
/// 随机名独占创建（暂存文件、自有状态临时文件）的最大尝试次数。
const MAX_EXCLUSIVE_CREATE_ATTEMPTS: u32 = 8;
/// 应用数据目录下允许原子替换的精确文件名（`DEC-020` ② / `DEC-022` ④）。
const OWNED_STATE_FILE_NAMES: [&str; 3] =
    ["trust_pins.json", "secrets.json", "compat-publish.journal"];
/// 应用数据目录下允许原子替换的后缀（续传元数据 `<rand>.part.meta`）。
const OWNED_STATE_SUFFIX: &str = ".part.meta";
/// 视为整体保留的二级后缀（ASCII 不区分大小写）：`archive.tar.gz` → `archive (1).tar.gz`。
const COMPOUND_EXTENSIONS: [&str; 10] = [
    "gz", "bz2", "xz", "zst", "lz", "lzma", "lzo", "sz", "br", "lz4",
];
/// 探测用临时文件的内容（两份内容必须不同，才能发现「原语竟然覆写」）。
const PROBE_SOURCE_BYTES: &[u8] = b"gridyard-no-overwrite-probe:source";
/// 探测用「既有哨兵」的内容。
const PROBE_OCCUPIED_BYTES: &[u8] = b"gridyard-no-overwrite-probe:occupied";

/// 目标目录是否支持无覆盖原子发布（设置页徽章探测结果）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    /// 内核无覆盖原语或硬链回退可用。
    Supported,
    /// 两者均不可用：只能由用户显式开启兼容发布模式，否则 fail-closed。
    Unsupported,
}

/// 单次候选名尝试的追踪记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    /// 本次尝试的目标候选路径。
    pub candidate: PathBuf,
    /// 使用的内核原语名（固定字面量，如 `"renameat2(RENAME_NOREPLACE)"`）。
    pub primitive: &'static str,
    /// 失败时的原始 OS 错误码（`errno` / `WIN32_ERROR`）；成功为 `None`。
    pub os_error: Option<i32>,
}

/// 发布过程追踪（审计用，仅含候选路径、原语名与 OS 错误码，不含秘密）。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Trace {
    /// 逐次候选名尝试记录。
    pub attempts: Vec<Attempt>,
    /// 是否走过硬链回退。
    pub used_hard_link_fallback: bool,
}

impl Trace {
    /// 追加一条尝试记录。
    pub fn record(&mut self, candidate: PathBuf, primitive: &'static str, os_error: Option<i32>) {
        self.attempts.push(Attempt {
            candidate,
            primitive,
            os_error,
        });
    }
}

/// 发布原语错误。变体与 `03` §7 一致；`code()` 给出 `02` §2.2 规范错误码。
#[derive(Debug)]
pub enum PublishError {
    /// 目标已存在（或 `name (n)` 避让 64 次后仍冲突）。
    Collision,
    /// 无覆盖改名与硬链均不被目标文件系统支持：fail-closed。
    DiskPublishUnsupportedFs,
    /// 非 Linux / Windows / macOS 平台。
    UnsupportedPlatform,
    /// 底层 OS 错误。
    Io(io::Error),
    /// 硬链已发布，但暂存源 `unlink` 失败（保留目标，严禁回滚删除）。
    PublishedButSourceRetained(io::Error),
}

impl std::fmt::Display for PublishError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Collision => write!(f, "destination already exists"),
            Self::DiskPublishUnsupportedFs => {
                write!(
                    f,
                    "filesystem supports neither no-replace rename nor hard links"
                )
            }
            Self::UnsupportedPlatform => write!(f, "unsupported platform"),
            Self::Io(err) => write!(f, "os error: {err}"),
            Self::PublishedButSourceRetained(err) => {
                write!(
                    f,
                    "published, but the staging source was not removed: {err}"
                )
            }
        }
    }
}

impl std::error::Error for PublishError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) | Self::PublishedButSourceRetained(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for PublishError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

impl PublishError {
    /// 对应的 `02` §2.2 规范错误码。
    pub fn code(&self) -> &'static str {
        match self {
            Self::Collision => "Collision",
            Self::DiskPublishUnsupportedFs => "DiskPublishUnsupportedFs",
            Self::UnsupportedPlatform => "UnsupportedPlatform",
            Self::Io(_) => "IoError",
            Self::PublishedButSourceRetained(_) => "PublishedButSourceRetained",
        }
    }
}

/// 应用自有状态文件替换错误（`03` §7.4）。
#[derive(Debug)]
pub enum StateFileError {
    /// 目标不在 `app_data_dir` 之内、含 `..`/绝对路径/符号链接逃逸，或文件名不在白名单。
    OwnedStatePathRejected,
    /// 底层 OS 错误（失败时本次临时文件已被清理）。
    Io(io::Error),
}

impl std::fmt::Display for StateFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OwnedStatePathRejected => write!(f, "owned state file path rejected"),
            Self::Io(err) => write!(f, "os error: {err}"),
        }
    }
}

impl std::error::Error for StateFileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for StateFileError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

impl StateFileError {
    /// 对应的 `02` §2.2 规范错误码。
    pub fn code(&self) -> &'static str {
        match self {
            Self::OwnedStatePathRejected => "OwnedStatePathRejected",
            Self::Io(_) => "IoError",
        }
    }
}

/// 内核无覆盖原子发布（`03` §7.1）：把已完整写入的 `source` 发布为 `destination`。
///
/// 不做 exists-then-rename，不加锁：Linux
/// `libc::syscall(libc::SYS_renameat2, AT_FDCWD, src, AT_FDCWD, dst, RENAME_NOREPLACE)`，**仅** `EINVAL`
/// 时回退 `hard_link + unlink`（`ENOSYS`/权限错不降级）；macOS `libc::renamex_np(src, dst, RENAME_EXCL)`
/// 并 `F_FULLFSYNC`；Windows `MoveFileExW(src, dst, 0)`，仅 `ERROR_SHARING_VIOLATION` 有界重试。
/// 发布前对目标文件 `sync_all`，发布后 `sync_dir(parent)`。
///
/// 追踪口径：每次 OS 原语调用都追加一条 [`Attempt`]（候选路径、原语名、OS 错误码，成功为 `None`）。
/// 某个候选的首条记录 `os_error == None` 即表示内核无覆盖原语已成功——此时若整体仍返回
/// [`PublishError::Io`]，只可能是其后的目录 `fsync` 失败：目标文件**已经可见且完整**，调用方不得
/// 据此删除目标或重试出同名副本。`source` 与 `destination` 相同、路径含内嵌 NUL 等非法输入返回
/// `Io(InvalidInput)`，此时尚无任何副作用。
pub fn publish_once(
    source: &Path,
    destination: &Path,
    trace: &mut Trace,
) -> Result<(), PublishError> {
    if !platform::SUPPORTED {
        return Err(PublishError::UnsupportedPlatform);
    }
    if source == destination {
        return Err(PublishError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "source and destination must differ",
        )));
    }
    // 耐久边界（发布前）：对即将成为目标的文件 sync_all。此时尚无副作用，失败原样返回。
    platform::sync_file_before_publish(source).map_err(PublishError::Io)?;

    match platform::rename_no_replace(source, destination) {
        Ok(()) => {
            trace.record(destination.to_path_buf(), platform::RENAME_PRIMITIVE, None);
            // 耐久边界（发布后）：sync_dir(parent)。
            sync_directories_after_publish(source, destination)?;
            Ok(())
        }
        Err(err) => {
            let code = err.raw_os_error();
            trace.record(destination.to_path_buf(), platform::RENAME_PRIMITIVE, code);
            if err.kind() == io::ErrorKind::AlreadyExists {
                // EEXIST / ENOTEMPTY（Linux、macOS）、ERROR_FILE_EXISTS / ERROR_ALREADY_EXISTS（Windows）。
                Err(PublishError::Collision)
            } else if platform::rename_error_is_unsupported(&err) {
                Err(PublishError::DiskPublishUnsupportedFs)
            } else if platform::rename_error_allows_fallback(&err) {
                publish_via_hard_link(source, destination, trace)
            } else {
                Err(PublishError::Io(err))
            }
        }
    }
}

/// 硬链回退（仅在平台层判定 errno 属于规格允许的分支时进入；Windows 永不进入）。
///
/// `link` 自身绝不覆写既有目录项，因此回退路径同样保持无覆盖语义。硬链一旦出现在目标名下，
/// 之后的任何失败都不得回滚删除目标。
fn publish_via_hard_link(
    source: &Path,
    destination: &Path,
    trace: &mut Trace,
) -> Result<(), PublishError> {
    trace.used_hard_link_fallback = true;
    #[cfg(any(test, feature = "audit-guard"))]
    {
        if let Some(err) =
            crate::fault_injection::next_failure(crate::fault_injection::Primitive::HardLink)
        {
            return Err(classify_link_error(err, destination, trace));
        }
    }
    if let Err(err) = fs::hard_link(source, destination) {
        return Err(classify_link_error(err, destination, trace));
    }
    trace.record(destination.to_path_buf(), HARD_LINK_PRIMITIVE, None);

    #[cfg(any(test, feature = "audit-guard"))]
    {
        if let Some(err) =
            crate::fault_injection::next_failure(crate::fault_injection::Primitive::Unlink)
        {
            return finish_hard_link(source, destination, Err(err), trace);
        }
    }
    finish_hard_link(source, destination, fs::remove_file(source), trace)
}

/// 硬链已建立后的收尾：删除暂存源；失败即 [`PublishError::PublishedButSourceRetained`]（目标保留）。
fn finish_hard_link(
    source: &Path,
    destination: &Path,
    unlink: io::Result<()>,
    trace: &mut Trace,
) -> Result<(), PublishError> {
    match unlink {
        Ok(()) => {
            trace.record(destination.to_path_buf(), UNLINK_PRIMITIVE, None);
            sync_directories_after_publish(source, destination)
        }
        Err(err) => {
            trace.record(
                destination.to_path_buf(),
                UNLINK_PRIMITIVE,
                err.raw_os_error(),
            );
            // 目标已发布：目录项尽力落盘，但不覆盖「源未被清理」这一主错误。
            let _ = sync_directories_after_publish(source, destination);
            Err(PublishError::PublishedButSourceRetained(err))
        }
    }
}

/// 硬链失败归类：`EEXIST` → `Collision`；平台层判定的不支持 errno → `DiskPublishUnsupportedFs`；其余 `Io`。
fn classify_link_error(err: io::Error, destination: &Path, trace: &mut Trace) -> PublishError {
    trace.record(
        destination.to_path_buf(),
        HARD_LINK_PRIMITIVE,
        err.raw_os_error(),
    );
    if err.kind() == io::ErrorKind::AlreadyExists {
        PublishError::Collision
    } else if platform::link_error_is_unsupported(&err) {
        PublishError::DiskPublishUnsupportedFs
    } else {
        PublishError::Io(err)
    }
}

/// 发布成功后的目录落盘：目标所在目录必做；暂存源所在目录不同时一并做。
fn sync_directories_after_publish(source: &Path, destination: &Path) -> Result<(), PublishError> {
    let destination_parent = parent_directory(destination);
    let source_parent = parent_directory(source);
    let destination_sync = platform::sync_directory(destination_parent);
    let source_sync = if source_parent == destination_parent {
        Ok(())
    } else {
        platform::sync_directory(source_parent)
    };
    destination_sync.map_err(PublishError::Io)?;
    source_sync.map_err(PublishError::Io)
}

/// 路径的父目录；裸文件名（父为空）视为当前目录。
fn parent_directory(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

/// 把 `desired_name` 拆成词干与扩展名；返回 `(stem, extension)`，无扩展名时 `extension` 为空串。
///
/// - 最后一个 `.` 不在开头也不在结尾才算扩展名：`.gitignore` 整体是词干；
/// - 二级后缀（`tar.gz` 等）与它的前一级视为整体：`archive.tar.gz` → `("archive", ".tar.gz")`。
fn split_file_name(desired_name: &str) -> (&str, &str) {
    let Some(last_dot) = desired_name.rfind('.') else {
        return (desired_name, "");
    };
    if last_dot == 0 || last_dot + 1 == desired_name.len() {
        return (desired_name, "");
    }
    let outer_extension = &desired_name[last_dot + 1..];
    let is_compound = COMPOUND_EXTENSIONS
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(outer_extension));
    let inner_dot = desired_name[..last_dot].rfind('.').filter(|&dot| dot > 0);
    match (is_compound, inner_dot) {
        (true, Some(inner_dot)) => (&desired_name[..inner_dot], &desired_name[inner_dot..]),
        _ => (&desired_name[..last_dot], &desired_name[last_dot..]),
    }
}

/// `name (n)` 避让命名（文件，保留扩展名）：`attempt == 0` 即原名；`attempt == 1` 时
/// `report.pdf` → `report (1).pdf`、`archive.tar.gz` → `archive (1).tar.gz`、`.gitignore` → `.gitignore (1)`。
///
/// 纯函数，[`publish_with_avoidance`] 与 [`publish_compat_journaled`] 均用它生成候选名；调用方需要与发布结果
/// 一致的展示名时可复用。
#[must_use]
pub fn avoided_file_name(desired_name: &str, attempt: u32) -> String {
    if attempt == 0 {
        return desired_name.to_owned();
    }
    let (stem, extension) = split_file_name(desired_name);
    format!("{stem} ({attempt}){extension}")
}

/// `name (n)` 避让命名（空目录，不做扩展名拆分，`03` §7.2）：`my.dir` → `my.dir (1)`；
/// `attempt == 0` 即原名。
#[must_use]
pub fn avoided_dir_name(desired_name: &str, attempt: u32) -> String {
    if attempt == 0 {
        return desired_name.to_owned();
    }
    format!("{desired_name} ({attempt})")
}

/// 文件名不安全的原因（空、路径分隔符、`.`/`..`、内嵌 NUL，以及 Windows 保留名）。
fn unsafe_file_name_reason(desired_name: &str) -> Option<&'static str> {
    if desired_name.is_empty() {
        return Some("file name is empty");
    }
    if desired_name == "." || desired_name == ".." {
        return Some("file name is a relative path component");
    }
    if desired_name.contains(['/', '\\']) {
        return Some("file name contains a path separator");
    }
    if desired_name.contains('\0') {
        return Some("file name contains NUL");
    }
    #[cfg(windows)]
    {
        if let Some(reason) = platform::reserved_file_name_reason(desired_name) {
            return Some(reason);
        }
    }
    None
}

fn reject_unsafe_file_name(desired_name: &str) -> Result<(), PublishError> {
    match unsafe_file_name_reason(desired_name) {
        Some(reason) => Err(PublishError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            reason,
        ))),
        None => Ok(()),
    }
}

/// 带 `name (n)` 避让的无覆盖原子发布：把 `source` 发布进 `dest_dir`，返回最终路径。
///
/// 文件保留扩展名（`report (1).pdf`），至多 [`MAX_NAME_AVOID_ATTEMPTS`] 次；超限上报
/// [`PublishError::Collision`]。口径：第 0 次尝试原名 `name`，随后依次尝试 `name (1)` …
/// `name (MAX_NAME_AVOID_ATTEMPTS)`（共 64 次避让）；仅 [`PublishError::Collision`] 会触发下一次
/// 尝试，其余错误立即返回。全程不做 exists-then-rename，以内核原语返回为准。
///
/// `desired_name` 必须是单段文件名：空、`.`、`..`、含 `/`、`\` 或 NUL（Windows 另含保留设备名与
/// 尾随 `.`/空格）一律返回 `Io(InvalidInput)`，绝不拼接到 `dest_dir` 之外。
pub fn publish_with_avoidance(
    source: &Path,
    dest_dir: &Path,
    desired_name: &str,
    trace: &mut Trace,
) -> Result<PathBuf, PublishError> {
    reject_unsafe_file_name(desired_name)?;
    if !platform::SUPPORTED {
        return Err(PublishError::UnsupportedPlatform);
    }
    for attempt in 0..=MAX_NAME_AVOID_ATTEMPTS {
        let candidate = dest_dir.join(avoided_file_name(desired_name, attempt));
        match publish_once(source, &candidate, trace) {
            Ok(()) => return Ok(candidate),
            Err(PublishError::Collision) => continue,
            Err(other) => return Err(other),
        }
    }
    Err(PublishError::Collision)
}

/// 独占创建暂存文件 `<目标名>.part.<rand>`（`rand` 为 16 B CSPRNG 的 32 位小写 hex），
/// 返回其已打开的句柄（`create_new(true)`，绝不复用已有路径）。
///
/// 随机后缀撞上既有文件名（概率可忽略）时换新后缀重试，至多 8 次；读不到随机源即返回错误，
/// 绝不退化为时间戳或伪随机。`desired_name` 的安全校验同 [`publish_with_avoidance`]。
pub fn create_staging(dest_dir: &Path, desired_name: &str) -> io::Result<(PathBuf, File)> {
    if let Some(reason) = unsafe_file_name_reason(desired_name) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, reason));
    }
    for _ in 0..MAX_EXCLUSIVE_CREATE_ATTEMPTS {
        let path = dest_dir.join(format!("{desired_name}.part.{}", random::random_hex32()?));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not find a free staging name",
    ))
}

/// 兼容发布运行期失败的两种形态。
enum CompatCopyOutcome {
    /// 复制与 `sync_all` 均已完成，进入可门控提交阶段。
    Ready,
    /// 复制期间收到取消信号，目标名下未提交任何内容。
    Cancelled,
}

/// 删除本次新建的半成品文件；返回目标名下是否**不再存在**该半成品。
fn remove_half_product(candidate: &Path) -> bool {
    match fs::remove_file(candidate) {
        Ok(()) => true,
        Err(remove_err) => remove_err.kind() == io::ErrorKind::NotFound,
    }
}

/// 带意图日志的兼容发布（`03` §7.3 步骤 (1)–(5) 的安全封装）：先记意图，再复制发布，成功后
/// 移除意图记录。复制中途崩溃后由 [`CompatJournal::scan_interrupted`] 发现，**绝不自动删除用户侧
/// 文件名**。原未经日志的 `publish_compat` 已按 `DEC-022` 移除，杜绝绕过崩溃恢复日志。
///
/// 避让发生在内部（最终用哪个候选名要到 `create_new` 才知道），因此意图记录按**候选名**逐一
/// 落盘：每个候选名在创建其最终文件之前先 `record`，到达终态后 `clear`。已存在的名字经预检
/// 直接跳过，不产生日志写入。唯一保留意图记录的情形是「半成品删除失败」——这样启动扫描才能
/// 发现它。
///
/// `record` 失败发生在任何副作用之前，原样返回；终态之后的 `clear` 仍是发布完成的必要步骤，
/// 失败会向上层返回错误并保留意图记录，避免把未完成的第五步报告为成功。
pub fn publish_compat_journaled(
    journal: &CompatJournal,
    source: &Path,
    dest_dir: &Path,
    desired_name: &str,
) -> Result<PathBuf, PublishError> {
    match publish_compat_journaled_cancellable(
        journal,
        source,
        dest_dir,
        desired_name,
        || false,
        |commit| Some(commit()),
    )? {
        Some(path) => Ok(path),
        None => Err(PublishError::Io(io::Error::new(
            io::ErrorKind::Interrupted,
            "compat publish canceled",
        ))),
    }
}

/// 可取消的带意图日志兼容发布：把长文件复制放在调用方短闸门之外，仅在最终提交期经
/// `with_commit_gate` 持锁执行 `(4)` 删除 `.part`、`(5)` `sync_dir` 与清除意图记录。
///
/// - `should_cancel`：在候选 `record`/`create_new` 前、每 [`COMPAT_COPY_CHUNK_BYTES`] 复制块前后及
///   `output.sync_all()` 前调用；返回 `true` 时删除本次新建的半成品（删除失败则保留意图记录供
///   启动告警）、保留 `.part` 不动，并返回 `Ok(None)`。
/// - `with_commit_gate`：在 `output.sync_all()` 并关闭句柄**之后**调用。调用方在取得短闸门并复核
///   代次/停机后调用 `commit()`，或直接返回 `None` 放弃提交；若未调用 `commit()` 且返回 `None`，
///   本函数删除本次新建的半成品（删除失败则保留意图记录）、保留 `.part`，并返回 `Ok(None)`。
pub fn publish_compat_journaled_cancellable<F, G>(
    journal: &CompatJournal,
    source: &Path,
    dest_dir: &Path,
    desired_name: &str,
    mut should_cancel: F,
    with_commit_gate: G,
) -> Result<Option<PathBuf>, PublishError>
where
    F: FnMut() -> bool,
    G: FnOnce(&mut dyn FnMut() -> Result<(), PublishError>) -> Option<Result<(), PublishError>>,
{
    reject_unsafe_file_name(desired_name)?;
    if should_cancel() {
        return Ok(None);
    }
    let source_meta = fs::symlink_metadata(source).map_err(PublishError::Io)?;
    if source_meta.file_type().is_symlink() {
        return Err(PublishError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "compat publish source must not be a symlink",
        )));
    }
    let part_len = source_meta.len();
    for attempt in 0..=MAX_NAME_AVOID_ATTEMPTS {
        if should_cancel() {
            return Ok(None);
        }
        let candidate = dest_dir.join(avoided_file_name(desired_name, attempt));
        // 快路径预检：已被占用的名字直接试下一个，不产生日志写入；真正的独占裁决仍以 create_new 为准。
        if fs::symlink_metadata(&candidate).is_ok() {
            continue;
        }

        // (1) 复制开始前落盘意图（目标名、.part 路径、长度）。
        let intent = CompatIntent {
            id: random::random_hex32()?,
            target: candidate.clone(),
            part: source.to_path_buf(),
            len: part_len,
        };
        journal.record(&intent)?;
        let clear_intent = || journal.clear(&intent.id);

        // (2) create_new(true) 独占创建最终文件名。
        let output = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => file,
            Err(err) => {
                let collision = err.kind() == io::ErrorKind::AlreadyExists;
                clear_intent()?;
                if collision {
                    continue;
                }
                return Err(PublishError::Io(err));
            }
        };

        // (3) 分块复制（可取消）→ sync_all → 关闭句柄。
        match copy_and_sync(source, output, &mut should_cancel) {
            Ok(CompatCopyOutcome::Ready) => {}
            Ok(CompatCopyOutcome::Cancelled) => {
                if remove_half_product(&candidate) {
                    clear_intent()?;
                }
                return Ok(None);
            }
            Err(err) => {
                if remove_half_product(&candidate) {
                    clear_intent()?;
                }
                return Err(PublishError::Io(err));
            }
        }

        // (4)–(5) 删除 .part → sync_dir → 清除意图记录（由调用方短闸门包裹）。
        let mut commit_called = false;
        let mut commit = || -> Result<(), PublishError> {
            commit_called = true;
            if let Err(err) = fs::remove_file(source) {
                let _ = platform::sync_directory(parent_directory(&candidate));
                clear_intent()?;
                return Err(PublishError::PublishedButSourceRetained(err));
            }
            if let Err(err) = platform::sync_directory(parent_directory(&candidate)) {
                clear_intent()?;
                return Err(PublishError::Io(err));
            }
            clear_intent()
        };
        return match with_commit_gate(&mut commit) {
            Some(Ok(())) => Ok(Some(candidate)),
            Some(Err(err)) => Err(err),
            None => {
                if !commit_called && remove_half_product(&candidate) {
                    clear_intent()?;
                }
                Ok(None)
            }
        };
    }
    Err(PublishError::Collision)
}

/// 兼容发布的 (3)：句柄在复制期间始终由本进程持有，返回前必定已关闭。
fn copy_and_sync(
    source: &Path,
    mut output: File,
    should_cancel: &mut dyn FnMut() -> bool,
) -> io::Result<CompatCopyOutcome> {
    let copied = copy_chunks_cancellable(source, &mut output, should_cancel).and_then(|outcome| {
        if matches!(outcome, CompatCopyOutcome::Ready) {
            output.sync_all()?;
        }
        Ok(outcome)
    });
    drop(output);
    copied
}

/// 按 [`COMPAT_COPY_CHUNK_BYTES`] 分块把 `source` 复制到 `output`（块缓冲置于堆上，不占线程栈）。
fn copy_chunks_cancellable(
    source: &Path,
    output: &mut File,
    should_cancel: &mut dyn FnMut() -> bool,
) -> io::Result<CompatCopyOutcome> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut input = options.open(source)?;
    let mut buffer = Box::new([0_u8; COMPAT_COPY_CHUNK_BYTES]);
    loop {
        if should_cancel() {
            return Ok(CompatCopyOutcome::Cancelled);
        }
        let read = input.read(buffer.as_mut_slice())?;
        if read == 0 {
            return Ok(CompatCopyOutcome::Ready);
        }
        output.write_all(&buffer[..read])?;
    }
}

/// 校验通过的待替换自有状态文件位置（`DEC-020` ②）。
struct OwnedStateTarget {
    /// 目标文件所在目录（位于 `app_data_dir` 之内）。
    parent: PathBuf,
    /// 白名单文件名（UTF-8）。
    file_name: String,
    /// 目标文件完整路径。
    path: PathBuf,
    /// 校验时发现上级目录尚不存在（校验通过后才会创建）。
    parent_missing: bool,
}

/// `DEC-020` ② 例外 API（`03` §7.4）：原子替换**应用数据目录**下的自有状态文件。
///
/// `path` 为 `app_data_dir` 内的相对路径。流程：同目录临时文件（`create_new(true)` + `0600`）→
/// `write_all` → `sync_all` → 原子替换 → `sync_dir(parent)`；任一步失败即清理本次临时文件。
///
/// 路径校验（违者返回 [`StateFileError::OwnedStatePathRejected`]，绝不写入）：全部校验先于任何副作用
/// ——越界请求零写入、零临时文件、零目录创建。
/// - `app_data_dir` 必须是已存在的目录（是文件或不存在即拒绝；可以是指向目录的符号链接——调用方
///   应传入已 `canonicalize` 的路径，`gridyard-storage` 即如此）。校验与改名之间存在理论上的
///   检查—使用间隔：能在数据目录内替换中间目录的攻击者本就能直接改写这些文件，不构成额外越权面；
/// - `path` 非空且为纯相对路径，每个组件都是普通名字（拒绝 `..`、绝对路径、盘符前缀；`.` 与重复
///   分隔符由标准库 `components()` 规范化，`a/./x`、`a//x` 等价于 `a/x`）；
/// - 逐组件校验：任一已存在的前缀都必须是真实目录而非符号链接（防符号链接逃逸）；目标本身若已
///   存在，必须是普通文件（不得是符号链接或目录）；
/// - 文件名必须恰为 `trust_pins.json`、`secrets.json`、`compat-publish.journal`，或以 `.part.meta`
///   结尾且前缀非空。
///
/// 校验通过后，缺失的上级目录才会在 `app_data_dir` 内创建（Unix 权限 `0700`）。调用点受 workspace
/// 级 `clippy::disallowed_methods` 约束：仅 `gridyard-storage` 与 `gridyard-fs-atomic::compat_journal` 可调用。
pub fn replace_owned_state_file(
    app_data_dir: &Path,
    path: &Path,
    bytes: &[u8],
) -> Result<(), StateFileError> {
    let target = validate_owned_state_target(app_data_dir, path)?;
    if target.parent_missing {
        create_owned_state_parent(&target.parent)?;
    }
    #[cfg(any(test, feature = "audit-guard"))]
    if let Some(err) =
        crate::fault_injection::next_failure(crate::fault_injection::Primitive::OwnedStateReplace)
    {
        return Err(StateFileError::Io(err));
    }
    let (temporary, mut file) = create_owned_state_temporary(&target)?;

    let mut outcome = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if outcome.is_ok() {
        // DEC-020 ②：全仓唯一允许的覆写型改名位置——仅用于应用数据目录内校验通过的自有状态文件。
        outcome = fs::rename(&temporary, &target.path)
            .and_then(|()| platform::sync_directory(&target.parent));
    }
    if let Err(err) = outcome {
        // 清理本次临时文件；改名已成功时它已不存在，删除失败可忽略。
        let _ = fs::remove_file(&temporary);
        return Err(StateFileError::Io(err));
    }
    Ok(())
}

/// 先全部校验、后返回目标位置；任何一项不通过即 [`StateFileError::OwnedStatePathRejected`]，零副作用。
fn validate_owned_state_target(
    app_data_dir: &Path,
    path: &Path,
) -> Result<OwnedStateTarget, StateFileError> {
    // (1) app_data_dir 必须是已存在的目录（是文件、不存在均拒绝）。
    if !fs::metadata(app_data_dir)
        .map(|metadata| metadata.is_dir())
        .unwrap_or(false)
    {
        return Err(StateFileError::OwnedStatePathRejected);
    }

    // (2) 非空、纯相对、逐组件均为普通名字。
    let mut directories: Vec<OsString> = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(name) => directories.push(name.to_os_string()),
            _ => return Err(StateFileError::OwnedStatePathRejected),
        }
    }
    let Some(file_name) = directories.pop() else {
        return Err(StateFileError::OwnedStatePathRejected);
    };
    let file_name = match file_name.to_str() {
        Some(name) => name,
        None => return Err(StateFileError::OwnedStatePathRejected),
    };

    // (3) 文件名白名单。
    let name_allowed = OWNED_STATE_FILE_NAMES.contains(&file_name)
        || (file_name.len() > OWNED_STATE_SUFFIX.len() && file_name.ends_with(OWNED_STATE_SUFFIX));
    if !name_allowed {
        return Err(StateFileError::OwnedStatePathRejected);
    }

    // (4) 逐组件符号链接校验：任一已存在的前缀都必须是真实目录。
    let mut parent = app_data_dir.to_path_buf();
    let mut parent_missing = false;
    for directory in &directories {
        parent.push(directory);
        match fs::symlink_metadata(&parent) {
            Ok(metadata) if !metadata.file_type().is_symlink() && metadata.is_dir() => {}
            Ok(_) => return Err(StateFileError::OwnedStatePathRejected),
            Err(err) if err.kind() == io::ErrorKind::NotFound => parent_missing = true,
            Err(err) => return Err(StateFileError::Io(err)),
        }
    }

    // 末级：已存在则必须是普通文件（rename 会替换目录项本身，但符号链接或其他类型一律拒绝）。
    let path = parent.join(file_name);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if !metadata.file_type().is_symlink() && metadata.is_file() => {}
        Ok(_) => return Err(StateFileError::OwnedStatePathRejected),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(StateFileError::Io(err)),
    }

    Ok(OwnedStateTarget {
        parent,
        file_name: file_name.to_owned(),
        path,
        parent_missing,
    })
}

/// 在 `app_data_dir` 内创建缺失的上级目录（仅在全部校验通过之后调用）。
fn create_owned_state_parent(parent: &Path) -> Result<(), StateFileError> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(parent).map_err(StateFileError::Io)
}

/// 在目标同目录独占创建临时文件 `.<文件名>.tmp.<32hex>`（Unix 权限 `0600`）。
fn create_owned_state_temporary(
    target: &OwnedStateTarget,
) -> Result<(PathBuf, File), StateFileError> {
    for _ in 0..MAX_EXCLUSIVE_CREATE_ATTEMPTS {
        let path = target.parent.join(format!(
            ".{}.tmp.{}",
            target.file_name,
            random::random_hex32()?
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(StateFileError::Io(err)),
        }
    }
    Err(StateFileError::Io(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not find a free temporary name",
    )))
}

/// 设置页徽章探测（`03` §7）：在 `dir` 内用随机临时名实测内核无覆盖原语与硬链回退，
/// 探测后清理全部临时文件，**绝不触碰既有文件名**。
///
/// 两步实测，任一步不符即 [`Support::Unsupported`]（包括目录不可写、无法取得随机名等情形）：
/// 1. 冲突实测——把临时源发布到一个已存在的临时名上，必须得到 `Collision`，且两个临时文件原样保留；
/// 2. 正向实测——把临时源发布到一个空闲临时名上，必须成功且内容完整。
pub fn probe_no_overwrite_support(dir: &Path) -> Support {
    match probe_support(dir) {
        Ok(support) => support,
        Err(_) => Support::Unsupported,
    }
}

fn probe_support(dir: &Path) -> Result<Support, io::Error> {
    let token = random::random_hex32()?;
    let source = dir.join(format!(".gridyard-probe-{token}.source"));
    let occupied = dir.join(format!(".gridyard-probe-{token}.occupied"));
    let fresh = dir.join(format!(".gridyard-probe-{token}.fresh"));
    let outcome = probe_with_temporaries(&source, &occupied, &fresh);
    for leftover in [&source, &occupied, &fresh] {
        let _ = fs::remove_file(leftover);
    }
    outcome
}

fn probe_with_temporaries(
    source: &Path,
    occupied: &Path,
    fresh: &Path,
) -> Result<Support, io::Error> {
    let mut trace = Trace::default();
    for (path, bytes) in [
        (source, PROBE_SOURCE_BYTES),
        (occupied, PROBE_OCCUPIED_BYTES),
    ] {
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
    }

    // ① 冲突实测：原语必须拒绝覆盖。
    if !matches!(
        publish_once(source, occupied, &mut trace),
        Err(PublishError::Collision)
    ) {
        return Ok(Support::Unsupported);
    }
    if fs::read(source)?.as_slice() != PROBE_SOURCE_BYTES
        || fs::read(occupied)?.as_slice() != PROBE_OCCUPIED_BYTES
    {
        return Ok(Support::Unsupported);
    }

    // ② 正向实测：原语必须能把源发布到空闲名，且内容完整。
    match publish_once(source, fresh, &mut trace) {
        Ok(()) if fs::read(fresh)?.as_slice() == PROBE_SOURCE_BYTES => Ok(Support::Supported),
        _ => Ok(Support::Unsupported),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod cancellable_compat_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Result<Self, io::Error> {
            static SEQ: AtomicUsize = AtomicUsize::new(0);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "gy-fs-atomic-{label}-{}-{nanos}-{id}",
                std::process::id()
            ));
            fs::create_dir_all(&path)?;
            Ok(Self(path))
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn cancellable_compat_removes_half_product_and_clears_intent_mid_copy() -> TestResult {
        let root = TempDir::new("cancel-mid")?;
        let app = root.0.join("app");
        let dest = root.0.join("dest");
        fs::create_dir(&app)?;
        fs::create_dir(&dest)?;
        let journal = CompatJournal::open(&app)?;
        let part = dest.join("large.part");
        fs::write(&part, vec![0xAB_u8; COMPAT_COPY_CHUNK_BYTES * 2 + 128])?;

        let mut checks = 0_usize;
        let outcome = publish_compat_journaled_cancellable(
            &journal,
            &part,
            &dest,
            "large.bin",
            || {
                checks += 1;
                // 前两次放行（pre-check + 首块前），第二块开始前取消。
                checks >= 4
            },
            |commit| Some(commit()),
        )?;

        assert!(outcome.is_none());
        assert!(!dest.join("large.bin").exists());
        assert!(part.exists(), ".part must be left for caller cleanup");
        assert!(journal.scan_interrupted()?.is_empty());
        assert!(fs::read_to_string(&journal.path)?.trim().is_empty());
        Ok(())
    }

    #[test]
    fn cancellable_compat_commit_gate_abort_cleans_candidate_and_preserves_part() -> TestResult {
        let root = TempDir::new("cancel-gate")?;
        let app = root.0.join("app");
        let dest = root.0.join("dest");
        fs::create_dir(&app)?;
        fs::create_dir(&dest)?;
        let journal = CompatJournal::open(&app)?;
        let part = dest.join("ready.part");
        fs::write(&part, b"complete-bytes")?;

        let mut gate_called = false;
        let outcome = publish_compat_journaled_cancellable(
            &journal,
            &part,
            &dest,
            "ready.bin",
            || false,
            |_commit| {
                gate_called = true;
                None
            },
        )?;

        assert!(gate_called);
        assert!(outcome.is_none());
        assert!(!dest.join("ready.bin").exists());
        assert!(part.exists());
        assert!(fs::read_to_string(&journal.path)?.trim().is_empty());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn cancellable_compat_keeps_intent_when_half_product_removal_fails() -> TestResult {
        use std::os::unix::fs::PermissionsExt;

        struct DirModeGuard {
            path: PathBuf,
            restore_mode: u32,
        }

        impl Drop for DirModeGuard {
            fn drop(&mut self) {
                let _ =
                    fs::set_permissions(&self.path, fs::Permissions::from_mode(self.restore_mode));
            }
        }

        let root = TempDir::new("cancel-keep-intent")?;
        let app = root.0.join("app");
        let dest = root.0.join("dest");
        fs::create_dir(&app)?;
        fs::create_dir(&dest)?;
        let original_mode = fs::metadata(&dest)?.permissions().mode();
        let journal = CompatJournal::open(&app)?;
        let part = dest.join("stuck.part");
        fs::write(&part, vec![0xCD_u8; COMPAT_COPY_CHUNK_BYTES + 64])?;
        let _guard = DirModeGuard {
            path: dest.clone(),
            restore_mode: original_mode,
        };

        let mut checks = 0_usize;
        let mut locked = false;
        let mut chmod_err: Option<io::Error> = None;
        let outcome = publish_compat_journaled_cancellable(
            &journal,
            &part,
            &dest,
            "stuck.bin",
            || {
                checks += 1;
                if checks == 4 && dest.join("stuck.bin").exists() {
                    if let Err(err) = fs::set_permissions(&dest, fs::Permissions::from_mode(0o555))
                    {
                        chmod_err = Some(err);
                    } else {
                        locked = true;
                    }
                    return true;
                }
                false
            },
            |commit| Some(commit()),
        )?;
        if let Some(err) = chmod_err {
            return Err(Box::new(err));
        }

        assert!(locked);
        assert!(outcome.is_none());
        assert!(dest.join("stuck.bin").exists());
        assert!(part.exists());
        let interrupted = journal.scan_interrupted()?;
        assert_eq!(interrupted.len(), 1);
        assert_eq!(interrupted[0].intent.target, dest.join("stuck.bin"));
        Ok(())
    }
}
