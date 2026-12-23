// SPDX-License-Identifier: MIT OR Apache-2.0
//! 仅 `#[cfg(test)]`：单元测试共用的临时目录与权限位读取（集成测试另见 `tests/common/mod.rs`）。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// `std::env::temp_dir()/gridyard-web-portal-<pid>-<n>-<tag>`，析构时递归清理。
pub(crate) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    /// 新建空临时目录。
    pub(crate) fn new(tag: &str) -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        loop {
            let index = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "gridyard-web-portal-{}-{}-{tag}",
                std::process::id(),
                index
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self { path },
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => panic!("cannot create temp dir: {}", err.kind()),
            }
        }
    }

    /// 临时目录路径。
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Unix 权限位的低 9 位；非 Unix 返回 `0`。
pub(crate) fn mode_of(path: &Path) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path)
            .map(|meta| meta.permissions().mode() & 0o777)
            .unwrap_or(u32::MAX)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        0
    }
}
