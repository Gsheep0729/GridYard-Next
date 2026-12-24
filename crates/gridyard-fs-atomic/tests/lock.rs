// SPDX-License-Identifier: MIT OR Apache-2.0
//! OS 级进程单实例锁（`DEC-020` ④，`03` §8）：同进程再次获取、独立外部子进程获取均被拒绝；
//! `Drop` 后可重新获取；锁文件保留。

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "集成测试代码"
)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(unix)]
use gridyard_fs_atomic::process_lock::LOCK_FILE_NAME;
use gridyard_fs_atomic::process_lock::{LockError, acquire_single_instance_lock};

use common::{TempDir, list_sorted};

const ENV_DIR: &str = "GRIDYARD_FS_ATOMIC_LOCK_CHILD_DIR";
/// 子进程的预期：`held` = 应观察到锁被占用；`free` = 应能取得锁。
const ENV_EXPECT: &str = "GRIDYARD_FS_ATOMIC_LOCK_CHILD_EXPECT";
const CHILD_TEST: &str = "lock_child_probe";

fn app_dir() -> (TempDir, PathBuf) {
    let root = TempDir::new();
    let app = root.path().join("app");
    fs::create_dir(&app).unwrap();
    (root, app)
}

fn run_lock_child(app: &Path, expect: &str) {
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", CHILD_TEST, "--nocapture", "--test-threads=1"])
        .env(ENV_DIR, app)
        .env(ENV_EXPECT, expect)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "lock child (expect={expect}) failed with {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn same_process_second_acquire_is_rejected_and_drop_releases_the_lock() {
    let (_root, app) = app_dir();
    let first = acquire_single_instance_lock(&app).unwrap();
    #[cfg(unix)]
    assert_eq!(first.lock_path, app.join(LOCK_FILE_NAME));
    #[cfg(unix)]
    assert!(
        app.join(LOCK_FILE_NAME).exists(),
        "lock file is created on acquire"
    );

    // 同一进程内再次获取：内核同样拒绝（不是进程内协作式应用锁）。
    match acquire_single_instance_lock(&app) {
        Err(LockError::AnotherInstanceRunning) => {}
        other => panic!("expected AnotherInstanceRunning, got {other:?}"),
    }
    assert_eq!(
        LockError::AnotherInstanceRunning.code(),
        "AnotherInstanceRunning"
    );

    // 持锁期间，独立外部子进程也取不到。
    run_lock_child(&app, "held");

    drop(first);

    // Drop 之后可重新获取；锁文件从不删除。
    let again = acquire_single_instance_lock(&app).unwrap();
    drop(again);
    #[cfg(unix)]
    assert!(
        app.join(LOCK_FILE_NAME).exists(),
        "lock file must never be deleted"
    );
    #[cfg(unix)]
    assert_eq!(list_sorted(&app), vec![LOCK_FILE_NAME]);
}

#[test]
fn released_lock_is_acquirable_by_another_process() {
    let (_root, app) = app_dir();
    // 尚无人持锁：子进程应能取得。
    run_lock_child(&app, "free");
    // 父进程随后仍能取得（子进程已退出，锁随进程结束释放）。
    let held = acquire_single_instance_lock(&app).unwrap();
    drop(held);
    #[cfg(unix)]
    assert!(app.join(LOCK_FILE_NAME).exists());
}

#[test]
fn missing_or_invalid_app_data_dir_is_an_os_error_not_a_silent_lock() {
    let root = TempDir::new();
    let missing = root.path().join("missing");
    match acquire_single_instance_lock(&missing) {
        Err(LockError::Io(err)) => assert_eq!(err.kind(), std::io::ErrorKind::NotFound),
        other => panic!("expected Io(NotFound), got {other:?}"),
    }
    assert!(
        !missing.exists(),
        "the lock must not create the app data directory"
    );
    let file = root.path().join("not-a-dir");
    fs::write(&file, b"x").unwrap();
    assert!(matches!(
        acquire_single_instance_lock(&file),
        Err(LockError::Io(_))
    ));
    assert_eq!(list_sorted(root.path()), vec!["not-a-dir"]);
}

#[test]
#[cfg(unix)]
fn lock_file_is_created_with_owner_only_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let (_root, app) = app_dir();
    let held = acquire_single_instance_lock(&app).unwrap();
    let mode = fs::metadata(app.join(LOCK_FILE_NAME))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    drop(held);
    assert_eq!(mode, 0o600);
}

/// 独立外部 OS 子进程的锁探针：仅在携带 `GRIDYARD_FS_ATOMIC_LOCK_CHILD_DIR` 时工作。
#[test]
#[allow(clippy::exit, reason = "锁探针子进程以退出码向父进程回报观察结果")]
fn lock_child_probe() {
    let (Ok(dir), Ok(expect)) = (std::env::var(ENV_DIR), std::env::var(ENV_EXPECT)) else {
        return;
    };
    let observed_held = match acquire_single_instance_lock(Path::new(&dir)) {
        Err(LockError::AnotherInstanceRunning) => true,
        Err(other) => {
            eprintln!("GRIDYARD_LOCK_PROBE unexpected error: {other:?}");
            std::process::exit(2);
        }
        Ok(_held) => false,
    };
    let matches_expectation = match expect.as_str() {
        "held" => observed_held,
        "free" => !observed_held,
        other => {
            eprintln!("GRIDYARD_LOCK_PROBE unknown expectation: {other}");
            std::process::exit(3);
        }
    };
    std::process::exit(if matches_expectation { 0 } else { 1 });
}
