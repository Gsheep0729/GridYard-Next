// SPDX-License-Identifier: MIT OR Apache-2.0
//! 单元测试共用工具：临时目录、场景搭设、目录列举。

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

// 以下四项仅由 `retained`（Linux/macOS）与 `faults`（Linux）消费，cfg 与 `tests.rs` 的模块门禁保持一致，
// 否则 Windows 下为死代码并被 `-D warnings` 拒绝。
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) const PART_BYTES: &[u8] =
    b"staging payload: the quick brown fox jumps over the lazy dog";
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) const SENTINEL_BYTES: &[u8] = b"SENTINEL: existing user file that must never change";

/// `std::env::temp_dir()/gridyard-fs-atomic-<pid>-<n>`，析构时清理。
pub(super) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub(super) fn new() -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        loop {
            let index = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("gridyard-fs-atomic-{}-{index}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self { path },
                Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
                Err(err) => panic!("cannot create temp dir {}: {err}", path.display()),
            }
        }
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// 「暂存目录 + 接收目录 + 既有哨兵」场景：`.part` 位于暂存目录，接收目录里已有同名哨兵。
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) struct Scene {
    pub(super) _dir: TempDir,
    pub(super) staging: PathBuf,
    pub(super) dest: PathBuf,
    pub(super) part: PathBuf,
    pub(super) name: &'static str,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn scene() -> Scene {
    let dir = TempDir::new();
    let staging = dir.path().join("staging");
    let dest = dir.path().join("dest");
    fs::create_dir(&staging).unwrap();
    fs::create_dir(&dest).unwrap();
    let name = "report.pdf";
    let part = staging.join(format!("{name}.part.0123456789abcdef0123456789abcdef"));
    fs::write(&part, PART_BYTES).unwrap();
    fs::write(dest.join(name), SENTINEL_BYTES).unwrap();
    Scene {
        _dir: dir,
        staging,
        dest,
        part,
        name,
    }
}

/// 目录内一级条目名（排序）。
pub(super) fn list(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let name = entry.unwrap().file_name();
            name.to_string_lossy().into_owned()
        })
        .collect();
    names.sort();
    names
}
