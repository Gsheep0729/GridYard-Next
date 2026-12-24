// SPDX-License-Identifier: MIT OR Apache-2.0
//! 兼容发布意图日志的边界回归：撕裂尾行、非阻塞异常对象与清除失败。

use std::fs::{self, OpenOptions};
use std::io::Write;

use crate::fault_injection::{FaultPlan, Injected, with_fault_plan};
use crate::{CompatIntent, CompatJournal, PublishError, publish_compat_journaled};

use super::util::TempDir;

fn intent(id: &str, root: &std::path::Path) -> CompatIntent {
    CompatIntent {
        id: id.to_owned(),
        target: root.join("target.bin"),
        part: root.join("target.part"),
        len: 1,
    }
}

#[test]
fn record_separates_a_torn_tail_from_the_next_complete_intent() {
    let root = TempDir::new();
    let journal = CompatJournal::open(root.path()).unwrap();
    let record = intent("0123456789abcdef0123456789abcdef", root.path());
    fs::write(&record.target, b"half").unwrap();
    fs::write(&record.part, b"part").unwrap();

    let mut file = OpenOptions::new().append(true).open(&journal.path).unwrap();
    file.write_all(br#"{"id":"torn"#).unwrap();
    drop(file);

    journal.record(&record).unwrap();
    let interrupted = journal.scan_interrupted().unwrap();
    assert_eq!(interrupted.len(), 1);
    assert_eq!(interrupted[0].intent, record);
    let text = fs::read_to_string(&journal.path).unwrap();
    assert!(text.contains("\n{\"id\":\"0123456789abcdef0123456789abcdef\""));
}

#[test]
fn compat_publish_propagates_intent_clear_failure_after_target_publish() {
    let root = TempDir::new();
    let app = root.path().join("app");
    let dest = root.path().join("dest");
    fs::create_dir(&app).unwrap();
    fs::create_dir(&dest).unwrap();
    let journal = CompatJournal::open(&app).unwrap();
    let part = dest.join("source.part");
    fs::write(&part, b"complete").unwrap();

    let plan = FaultPlan {
        owned_state_replace: Some(Injected::Unsupported),
        ..FaultPlan::none()
    };
    let result = with_fault_plan(plan, || {
        publish_compat_journaled(&journal, &part, &dest, "report.bin")
    });
    match result {
        Err(PublishError::Io(error)) => assert_eq!(error.kind(), std::io::ErrorKind::Unsupported),
        other => panic!("expected clear failure, got {other:?}"),
    }
    assert_eq!(fs::read(dest.join("report.bin")).unwrap(), b"complete");
    assert!(!part.exists());
    assert!(
        fs::read_to_string(journal.path)
            .unwrap()
            .contains("report.bin")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn fifo_journal_is_rejected_without_blocking() {
    let root = TempDir::new();
    let path = root.path().join(crate::compat_journal::JOURNAL_FILE_NAME);
    let status = std::process::Command::new("mkfifo")
        .arg(&path)
        .status()
        .unwrap();
    assert!(status.success());

    let started = std::time::Instant::now();
    let result = CompatJournal::open(root.path());
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    assert!(matches!(result, Err(PublishError::Io(_))));
}
