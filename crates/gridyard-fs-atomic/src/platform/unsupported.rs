// SPDX-License-Identifier: MIT OR Apache-2.0
//! 非 Linux / macOS / Windows 目标的占位实现：全部原语返回 `Unsupported`。
//!
//! 仅在上述三种平台之外由 `lib.rs` 经 `#[path]` 引入；接口与其他平台层一致。此目标上
//! [`crate::publish_once`] 一律返回 `UnsupportedPlatform`（fail-closed），兼容发布模式仍可用
//! （它只依赖标准库），因此 `sync_directory` 为空操作。

use std::io;
use std::path::Path;

/// 本平台不受支持。
pub(crate) const SUPPORTED: bool = false;

/// 写入 [`crate::Trace`] 的原语名（固定字面量）。
pub(crate) const RENAME_PRIMITIVE: &str = "none(unsupported-platform)";

fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "no-overwrite publish is unsupported on this platform",
    )
}

pub(crate) fn rename_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    let _ = (source, destination);
    Err(unsupported())
}

pub(crate) fn rename_error_allows_fallback(_err: &io::Error) -> bool {
    false
}

pub(crate) fn rename_error_is_unsupported(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::Unsupported
}

pub(crate) fn link_error_is_unsupported(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::Unsupported
}

pub(crate) fn sync_file_before_publish(source: &Path) -> io::Result<()> {
    let _ = source;
    Err(unsupported())
}

pub(crate) fn sync_directory(_dir: &Path) -> io::Result<()> {
    Ok(())
}
