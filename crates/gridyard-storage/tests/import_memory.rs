// SPDX-License-Identifier: MIT OR Apache-2.0
//! 备份导入的内存上界：特制的「小对象数组」文档在被拒前不得把内存放大数十倍；超限文件不读入。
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
use std::fs;

#[cfg(target_os = "linux")]
use common::TempDir;
#[cfg(target_os = "linux")]
use gridyard_storage::{BackupDocument, MAX_BACKUP_IMPORT_BYTES, StorageError, read_backup_file};

/// Linux 进程 RSS 高水位（KiB）。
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
fn adversarial_backup_is_rejected_without_memory_amplification() {
    const DOC_BYTES: usize = 16 * 1024 * 1024;
    const DOC_KIB: u64 = 16 * 1024;
    let mut doc = Vec::with_capacity(DOC_BYTES);
    doc.extend_from_slice(
        b"{\"schema_version\":1,\"exported_at_ms\":\"1\",\"transfer_sessions\":[],\"transfer_items\":[],\"chat_messages\":[",
    );
    while doc.len() + 64 < DOC_BYTES {
        doc.extend_from_slice(b"{\"a\":0},");
    }
    doc.extend_from_slice(b"],\"app_preferences\":{}}");

    let before = peak_rss_kib().expect("VmHWM must be readable on Linux");
    let parsed = BackupDocument::parse(&doc);
    let after = peak_rss_kib().expect("VmHWM must be readable on Linux");
    assert!(matches!(parsed, Err(StorageError::Json(_))), "{parsed:?}");
    // 修复前：通用 `Value` 首遍把这份文档物化成约 240 万个对象节点，峰值 RSS 增量约为文档的 72 倍。
    let grown_kib = after - before;
    assert!(
        grown_kib < DOC_KIB,
        "parsing a 16 MiB adversarial backup grew peak RSS by {grown_kib} KiB"
    );

    // 超限文件：先按长度判定，一个字节都不读
    let dir = TempDir::new("import-memory");
    let path = dir.path().join("huge.json");
    let file = fs::File::create(&path).unwrap();
    file.set_len(MAX_BACKUP_IMPORT_BYTES as u64 + 1).unwrap();
    drop(file);
    let before = peak_rss_kib().unwrap();
    let read = read_backup_file(&path);
    let after = peak_rss_kib().unwrap();
    assert!(
        matches!(read, Err(StorageError::BackupTooLarge)),
        "{read:?}"
    );
    let grown_kib = after - before;
    assert!(
        grown_kib < 4096,
        "checking an oversized file grew peak RSS by {grown_kib} KiB"
    );
}

#[cfg(not(target_os = "linux"))]
#[test]
fn adversarial_backup_is_rejected_without_memory_amplification() {
    eprintln!("skipped: VmHWM is only available on Linux");
}
