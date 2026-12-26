// SPDX-License-Identifier: MIT OR Apache-2.0
//! §6-9 兼容发布意图日志接线（`DEC-020` ③，`03` §7.3、§8）：启动时只扫描、只上报，绝不删除任何
//! 用户侧文件；日志无法扫描时如实标记，不得据此断言「无中断」；句柄可用于记录与清除意图。

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "集成测试代码"
)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::*;
use gridyard_fs_atomic::{CompatIntent, CompatInterrupted};
use gridyard_storage::{HistoryStatus, StorageError, TrustStatus};

const JOURNAL: &str = "compat-publish.journal";

fn intent(index: u8, tag: &str, receive: &Path) -> CompatIntent {
    CompatIntent {
        id: format!("{index:02x}").repeat(16),
        target: receive.join(tag),
        part: receive.join(format!(".{tag}.part")),
        len: 4096,
    }
}

#[test]
fn startup_scan_reports_interrupted_compat_publishes_and_never_deletes_user_files() {
    let dir = TempDir::new("compat-scan");
    let (storage, report) = open(dir.path());
    assert!(report.interrupted_compat_publishes.is_empty());
    assert!(!report.compat_journal_scan_failed);
    assert!(dir.path().join(JOURNAL).is_file());

    // 「用户接收目录」放在临时目录内
    let receive = dir.path().join("receive");
    fs::create_dir_all(&receive).unwrap();
    let interrupted = intent(1, "report.pdf", &receive);
    let completed = intent(2, "done.pdf", &receive);
    let pending = intent(3, "pending.pdf", &receive);
    let journal = storage.compat_journal().unwrap();
    assert_eq!(
        journal.path,
        dir.path().canonicalize().unwrap().join(JOURNAL)
    );
    for record in [&interrupted, &completed, &pending] {
        journal.record(record).unwrap();
    }
    // 复制中途崩溃：目标名下已有半成品、`.part` 仍在；已完成：目标在、`.part` 已删；
    // 尚未开始：只有 `.part`
    fs::write(&interrupted.target, b"half of the file").unwrap();
    fs::write(&interrupted.part, b"half of the file").unwrap();
    fs::write(&completed.target, b"complete file").unwrap();
    fs::write(&pending.part, b"staged only").unwrap();
    // 再追加一行崩溃时撕裂的半行：必须被跳过而不是让整次扫描失败
    {
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(dir.path().join(JOURNAL))
            .unwrap();
        file.write_all(b"{\"id\":\"ff").unwrap();
    }

    // 上层完成一次发布后清除对应意图
    journal.clear(&completed.id).unwrap();
    assert_eq!(
        journal.scan_interrupted().unwrap(),
        [CompatInterrupted {
            intent: interrupted.clone()
        }]
    );

    // 重新打开：打开报告如实列出中断项
    storage.shutdown();
    drop(storage);
    let (storage, report) = open(dir.path());
    assert_eq!(
        report.interrupted_compat_publishes,
        [CompatInterrupted {
            intent: interrupted.clone()
        }]
    );
    assert!(!report.compat_journal_scan_failed);
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: false }
    ));
    assert_eq!(report.trust, TrustStatus::Healthy);
    // 扫描没有删除任何用户侧文件，也没有改动日志
    assert_eq!(fs::read(&interrupted.target).unwrap(), b"half of the file");
    assert_eq!(fs::read(&interrupted.part).unwrap(), b"half of the file");
    assert_eq!(fs::read(&completed.target).unwrap(), b"complete file");
    assert_eq!(fs::read(&pending.part).unwrap(), b"staged only");
    assert!(!pending.target.exists());
    assert!(dir.path().join(JOURNAL).is_file());

    // 上层据报告处置后清除意图：再次打开即无中断项
    storage
        .compat_journal()
        .unwrap()
        .clear(&interrupted.id)
        .unwrap();
    storage.shutdown();
    drop(storage);
    let (storage, report) = open(dir.path());
    assert!(report.interrupted_compat_publishes.is_empty());
    assert!(!report.compat_journal_scan_failed);
    // 系统始终不代替用户删除用户侧文件
    assert_eq!(fs::read(&interrupted.target).unwrap(), b"half of the file");
    assert_eq!(fs::read(&interrupted.part).unwrap(), b"half of the file");
    storage.shutdown();
}

#[test]
fn journal_that_cannot_be_scanned_is_reported_instead_of_being_assumed_empty() {
    let dir = TempDir::new("compat-failed");
    {
        let (storage, _) = open(dir.path());
        storage.shutdown();
    }
    // 日志位置被目录占住：无法打开、无法扫描
    fs::remove_file(dir.path().join(JOURNAL)).unwrap();
    fs::create_dir(dir.path().join(JOURNAL)).unwrap();

    let (storage, report) = open(dir.path());
    assert!(report.compat_journal_scan_failed);
    assert!(report.interrupted_compat_publishes.is_empty());
    // 历史库与信任库不受影响
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: false }
    ));
    assert_eq!(report.trust, TrustStatus::Healthy);
    // 句柄访问同样返回错误（而不是静默成功）
    let error = storage.compat_journal().err().unwrap();
    assert_eq!(error.code(), "IoError");
    assert!(matches!(error, StorageError::Io(_)));
    storage.shutdown();
}

#[test]
fn record_and_clear_round_trip_through_the_storage_handle() {
    let dir = TempDir::new("compat-handle");
    let (storage, _) = open(dir.path());
    let receive = PathBuf::from("/nonexistent/gridyard-test-receive");
    let first = intent(11, "a.bin", &receive);
    let second = intent(12, "b.bin", &receive);
    {
        let journal = storage.compat_journal().unwrap();
        journal.record(&first).unwrap();
        journal.record(&second).unwrap();
        assert_eq!(
            journal.scan_interrupted().unwrap(),
            Vec::<CompatInterrupted>::new(),
            "targets do not exist on disk, so nothing is reported as interrupted"
        );
        // 日志内容：两行严格 JSON
        let text = fs::read_to_string(dir.path().join(JOURNAL)).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.contains(&format!("\"id\":\"{}\"", first.id)));
        assert!(text.contains(&format!("\"len\":{}", first.len)));
        journal.clear(&first.id).unwrap();
        let text = fs::read_to_string(dir.path().join(JOURNAL)).unwrap();
        assert_eq!(text.lines().count(), 1);
        assert!(!text.contains(&first.id));
        assert!(text.contains(&second.id));
        // 清除不存在的意图：无事可做
        journal.clear(&first.id).unwrap();
        // 每次调用都是指向同一文件的独立句柄
        assert_eq!(storage.compat_journal().unwrap().path, journal.path);
    }
    storage.shutdown();
}
