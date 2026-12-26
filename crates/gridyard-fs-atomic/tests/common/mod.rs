// SPDX-License-Identifier: MIT OR Apache-2.0
//! 集成测试共用工具：临时目录、确定性负载、SHA-256、目录快照。
//!
//! 每个集成测试二进制各自 `mod common;` 引入本文件，未用到的辅助函数按二进制不同而不同，
//! 因此整体放行 `dead_code`。

#![allow(dead_code)]

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// 每个竞争者写入的负载字节数（4–8 KiB 量级，保证 100 轮在数十秒内完成）。
pub const PAYLOAD_BYTES: usize = 6 * 1024;

/// `std::env::temp_dir()/gridyard-fs-atomic-<pid>-<n>`，析构时递归清理。
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new() -> Self {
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

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// 由种子确定性生成的负载（父进程与外部子进程共用同一函数，保证逐字节可比）。
pub fn payload(seed: u32) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9E37_79B9).wrapping_add(0x7F4A_7C15) | 1;
    let mut out = Vec::with_capacity(PAYLOAD_BYTES);
    while out.len() < PAYLOAD_BYTES {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        out.extend_from_slice(&state.to_le_bytes());
    }
    out.truncate(PAYLOAD_BYTES);
    out
}

#[path = "../../src/sha256.rs"]
mod directory_digest;
pub(crate) use directory_digest::sha256;

pub fn sha256_hex(data: &[u8]) -> String {
    sha256(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// 目录内一级条目名（排序）。
pub fn list_sorted(dir: &Path) -> Vec<String> {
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

/// 目录的递归快照：`(相对路径, 类型, 内容 SHA-256)`，用于「零副作用」前后比对。
pub fn snapshot(dir: &Path) -> Vec<(String, &'static str, String)> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, &'static str, String)>) {
        let mut entries: Vec<PathBuf> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        entries.sort();
        for path in entries {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let relative = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let metadata = fs::symlink_metadata(&path).unwrap();
            let (kind, digest) = if metadata.file_type().is_symlink() {
                ("symlink", String::new())
            } else if metadata.is_dir() {
                ("dir", String::new())
            } else {
                ("file", sha256_hex(&fs::read(&path).unwrap()))
            };
            out.push((relative.clone(), kind, digest));
            if metadata.is_dir() {
                walk(&path, &relative, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, "", &mut out);
    out
}
