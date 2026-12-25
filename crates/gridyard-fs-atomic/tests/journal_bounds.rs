// SPDX-License-Identifier: MIT OR Apache-2.0
//! 意图日志的读取内存上界：超限日志只读入「上限 + 1」字节就判定超限，内存不随文件大小增长。
//!
//! 以 `/proc/self/status` 的 `VmHWM`（进程 RSS 高水位）作代理。高水位是进程级单调量，所以本文件
//! 只放一个测试、独占一个测试二进制，避免被同进程内其他用例的分配污染。仅 Linux 有 `/proc`。

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "集成测试代码"
)]

#[cfg(target_os = "linux")]
mod common;

#[cfg(target_os = "linux")]
use std::fs::{self, OpenOptions};
#[cfg(target_os = "linux")]
use std::io::Write;

#[cfg(target_os = "linux")]
use gridyard_fs_atomic::{CompatJournal, PublishError};

#[cfg(target_os = "linux")]
use common::TempDir;

/// 进程 RSS 高水位（KiB）。
#[cfg(target_os = "linux")]
fn peak_rss_kib() -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    status.lines().find_map(|line| {
        let rest = line.strip_prefix("VmHWM:")?;
        rest.trim().split(' ').next()?.parse().ok()
    })
}

#[cfg(target_os = "linux")]
#[test]
fn scanning_an_oversized_journal_does_not_allocate_proportionally_to_the_file() {
    let root = TempDir::new();
    let journal = CompatJournal::open(root.path()).unwrap();
    let size: usize = 32 * 1024 * 1024;
    let mut file = OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(&journal.path)
        .unwrap();
    let block = [b'{'; 65_536];
    for _ in 0..size / block.len() {
        file.write_all(&block).unwrap();
    }
    drop(file);

    let before = peak_rss_kib().expect("VmHWM must be readable on Linux");
    let scanned = journal.scan_interrupted();
    let after = peak_rss_kib().expect("VmHWM must be readable on Linux");
    assert!(matches!(scanned, Err(PublishError::Io(_))), "{scanned:?}");
    // 32 MiB 的日志：读取内存增量必须远小于文件大小（实现只读入 1 MiB + 1 字节）。
    // 修复前是「整文件读入内存后才判超限」，增量不低于 32 MiB。
    let grown_kib = after - before;
    assert!(
        grown_kib < 8192,
        "scanning a 32 MiB journal grew peak RSS by {grown_kib} KiB"
    );
}

#[cfg(not(target_os = "linux"))]
#[test]
fn scanning_an_oversized_journal_does_not_allocate_proportionally_to_the_file() {
    eprintln!("skipped: VmHWM is only available on Linux");
}
