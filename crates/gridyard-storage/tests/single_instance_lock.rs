// SPDX-License-Identifier: MIT OR Apache-2.0
//! §6-1 双实例锁拒绝（`03` §8，`DEC-020` ④）：同一 `app_data_dir` 的第二次打开必须得到
//! `AnotherInstanceRunning`，且此时尚未打开、未改动任何库文件；释放后可重新打开。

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

use common::*;
use gridyard_storage::{HistoryStatus, Storage, StorageError, TrustState, TrustStatus};

#[tokio::test]
async fn second_instance_is_rejected_before_any_store_file_is_opened_or_modified()
-> std::io::Result<()> {
    let dir = TempDir::new("lock");
    let (storage, report) = open(dir.path());
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: true }
    ));
    assert_eq!(report.trust, TrustStatus::Healthy);

    // 先让历史库与信任库都真实落盘
    let trust = storage.trust();
    trust
        .set_pin(owned(PEER_A), owned(KEY_A1), TrustState::Pending)
        .await
        .unwrap();
    trust
        .set_pin(owned(PEER_A), owned(KEY_A1), TrustState::Trusted)
        .await
        .unwrap();
    storage
        .history()
        .insert_chat_message(chat(0))
        .await
        .unwrap();
    let before = snapshot(dir.path());
    let names_before = list_sorted(dir.path());
    assert!(before.iter().any(|(name, _)| name == "gridyard.db"));
    assert!(before.iter().any(|(name, _)| name == "trust_pins.json"));
    #[cfg(unix)]
    {
        assert!(names_before.contains(&"gridyard.lock".to_owned()));
        assert_eq!(
            storage.lock_path(),
            dir.path().canonicalize().unwrap().join("gridyard.lock")
        );
        assert_eq!(mode_of(storage.lock_path()), 0o600);
    }
    #[cfg(windows)]
    {
        assert!(!names_before.contains(&"gridyard.lock".to_owned()));
        assert_eq!(
            storage.lock_path(),
            std::path::Path::new(&gridyard_fs_atomic::process_lock::windows_mutex_name(
                storage.app_data_dir()
            )?)
        );
    }

    // 同一 app_data_dir 的第二次打开：被 OS 级锁拒绝
    let error = Storage::open(dir.path())
        .err()
        .expect("a second instance must be rejected");
    assert!(matches!(error, StorageError::AnotherInstanceRunning));
    assert_eq!(error.code(), "AnotherInstanceRunning");
    assert_eq!(error.to_string(), "AnotherInstanceRunning");

    // 未打开、未改动任何库文件（内容哈希与目录项逐一相同）
    assert_eq!(snapshot(dir.path()), before);
    assert_eq!(list_sorted(dir.path()), names_before);

    // 停机（`03` §8：锁在实例生命周期内持有；Unix 锁文件从不删除）
    let drain = storage.shutdown();
    assert_eq!(drain.accepted, drain.committed);
    assert_eq!(drain.failed, 0);
    assert!(storage.is_shut_down());
    #[cfg(unix)]
    assert!(dir.path().join("gridyard.lock").is_file());
    // 有序停机把 WAL 检查点回收进主库
    assert_eq!(drain.wal_checkpoint_completed, Some(true));
    assert!(!dir.path().join("gridyard.db-wal").exists());
    assert!(!dir.path().join("gridyard.db-shm").exists());
    // 已停机的旧句柄不再受理任何请求（零放行）
    assert!(matches!(
        storage.history().stats().await,
        Err(StorageError::HistoryActorClosed)
    ));
    assert_eq!(
        storage.history().stats().await.unwrap_err().code(),
        "IoError"
    );
    assert_eq!(
        storage
            .trust()
            .authorize(owned(PEER_A), owned(KEY_A1))
            .await
            .unwrap_err()
            .code(),
        "TrustPinsCorrupted"
    );
    // 停机幂等：再次调用返回同一份收据
    assert_eq!(storage.shutdown(), drain);
    assert_eq!(storage.drain_report(), Some(&drain));

    // 实例对象仍存活期间锁不释放：重新打开依旧被拒绝
    assert!(matches!(
        Storage::open(dir.path()),
        Err(StorageError::AnotherInstanceRunning)
    ));
    // 实例释放后锁随之释放：可重新打开，数据完整
    drop(storage);
    let (storage_again, report_again) = open(dir.path());
    assert!(matches!(
        report_again.history,
        HistoryStatus::ReadWrite { created: false }
    ));
    assert_eq!(report_again.trust, TrustStatus::Healthy);
    storage_again
        .trust()
        .authorize(owned(PEER_A), owned(KEY_A1))
        .await
        .unwrap();
    assert_eq!(
        storage_again.history().stats().await.unwrap().chat_messages,
        1
    );

    // 未显式停机直接析构：同样走有序停机（Drop 兜底），之后可再次打开
    drop(storage_again);
    let (storage_last, _) = open(dir.path());
    assert_eq!(
        storage_last.history().stats().await.unwrap().chat_messages,
        1
    );
    assert_eq!(storage_last.trust().inspect().await.unwrap().len(), 1);
    storage_last.shutdown();
    // Unix 目录只余四个固定文件；Windows 互斥量不在目录中落盘。
    #[cfg(unix)]
    assert_eq!(
        list_sorted(dir.path()),
        [
            "compat-publish.journal",
            "gridyard.db",
            "gridyard.lock",
            "trust_pins.json"
        ]
    );
    #[cfg(windows)]
    assert_eq!(
        list_sorted(dir.path()),
        ["compat-publish.journal", "gridyard.db", "trust_pins.json"]
    );
    Ok(())
}

#[tokio::test]
async fn missing_directory_is_created_owner_only_and_lock_is_per_directory() -> std::io::Result<()>
{
    let root = TempDir::new("lock-dirs");
    let first = root.path().join("nested/first");
    let second = root.path().join("nested/second");

    let (storage, _) = open(&first);
    #[cfg(unix)]
    {
        assert_eq!(mode_of(&first), 0o700);
        assert_eq!(mode_of(&root.path().join("nested")), 0o700);
        // 本进程新建的数据库类文件仅属主可读写
        assert_eq!(mode_of(&first.join("gridyard.db")), 0o600);
        assert_eq!(mode_of(&first.join("trust_pins.json")), 0o600);
    }
    assert_eq!(storage.app_data_dir(), first.canonicalize().unwrap());
    #[cfg(unix)]
    assert_eq!(
        storage.lock_path(),
        first.canonicalize().unwrap().join("gridyard.lock")
    );
    #[cfg(windows)]
    assert_eq!(
        storage.lock_path(),
        std::path::Path::new(&gridyard_fs_atomic::process_lock::windows_mutex_name(
            storage.app_data_dir()
        )?)
    );

    // 所有平台均按目录隔离，别名仍然互斥。
    assert!(matches!(
        Storage::open(&first.join(".")),
        Err(StorageError::AnotherInstanceRunning)
    ));
    {
        let (other, _) = open(&second);
        assert_ne!(storage.lock_path(), other.lock_path());
        other
            .trust()
            .set_pin(owned(PEER_B), owned(KEY_B), TrustState::Pending)
            .await
            .unwrap();
        other.shutdown();
    }
    storage.shutdown();
    drop(storage);

    // 目录路径被文件占用：返回 I/O 类错误而非 panic
    let occupied = root.path().join("occupied");
    fs::write(&occupied, b"not a directory").unwrap();
    let error = Storage::open(&occupied).err().unwrap();
    assert_eq!(error.code(), "IoError");
    assert_eq!(fs::read(&occupied).unwrap(), b"not a directory");
    Ok(())
}

/// 子进程取得锁后在 stdout 打印的就绪标记。
const CHILD_READY: &str = "GY_STORAGE_LOCK_CHILD_READY";
/// 告知子进程要打开哪个目录的环境变量；未设置时子进程入口函数不做任何事。
const CHILD_DIR_ENV: &str = "GRIDYARD_STORAGE_LOCK_CHILD_DIR";

/// 子进程入口：打开指定目录并一直持有单实例锁，直到 stdin 收到一行。
/// 仅由 [`a_second_os_process_is_rejected_until_the_first_one_exits`] 以环境变量驱动。
#[test]
fn child_holds_the_single_instance_lock() {
    let Ok(dir) = std::env::var(CHILD_DIR_ENV) else {
        return;
    };
    let (storage, _) = open(std::path::Path::new(&dir));
    println!("{CHILD_READY}");
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    storage.shutdown();
}

/// 真正的双进程：另一个 OS 进程持有 `flock` 时本进程被拒绝，对方退出后才可打开。
#[test]
fn a_second_os_process_is_rejected_until_the_first_one_exits() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::{Command, Stdio};

    let dir = TempDir::new("lock-process");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "child_holds_the_single_instance_lock",
            "--nocapture",
        ])
        .env(CHILD_DIR_ENV, dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    loop {
        line.clear();
        assert!(
            reader.read_line(&mut line).unwrap() > 0,
            "the child exited before acquiring the lock"
        );
        if line.contains(CHILD_READY) {
            break;
        }
    }

    // 另一个进程持有锁：本进程被拒绝，且对方创建的库文件原样在位
    assert!(dir.path().join("gridyard.db").is_file());
    let error = Storage::open(dir.path())
        .err()
        .expect("a second process must be rejected");
    assert!(matches!(error, StorageError::AnotherInstanceRunning));
    assert_eq!(error.code(), "AnotherInstanceRunning");

    // 对方退出并释放锁后，本进程才能打开
    child.stdin.take().unwrap().write_all(b"quit\n").unwrap();
    // 读完子进程的剩余输出，避免它向已关闭的管道写 stdout
    let mut rest = String::new();
    reader.read_to_string(&mut rest).unwrap();
    let status = child.wait().unwrap();
    assert!(status.success(), "{rest}");
    assert!(rest.contains("test result: ok"), "{rest}");
    // 锁文件从不删除
    #[cfg(unix)]
    assert!(dir.path().join("gridyard.lock").is_file());

    let (storage, report) = open(dir.path());
    assert!(matches!(
        report.history,
        HistoryStatus::ReadWrite { created: false }
    ));
    assert_eq!(report.trust, TrustStatus::Healthy);
    storage.shutdown();
}

#[test]
fn windows_hash_scopes_mutex_and_pipe_to_the_same_profile() -> std::io::Result<()> {
    use gridyard_storage::{windows_directory_hash, windows_instance_hash};
    for (canonical, alias) in [
        (r"c:\users\alice\配置", r"\\?\C:\Users\ALICE\配置\"),
        (r"\\host\share\工作", r"\\?\UNC\Host\SHARE\工作\\"),
        (r"c:\profile", "C:/PROFILE///"),
    ] {
        let hash = windows_directory_hash(canonical);
        assert_eq!(hash, &sha256_hex(canonical.as_bytes())[..16]);
        assert_eq!(hash, windows_directory_hash(alias));
        assert_ne!(hash, windows_directory_hash(&format!("{canonical}-other")));
    }
    let root = TempDir::new("mutex-path");
    let mutex = gridyard_fs_atomic::process_lock::windows_mutex_name(root.path())?;
    let hash = windows_instance_hash(&root.path().join("."))?;
    assert_eq!(mutex, format!(r"Local\GridYard-Next.SingleInstance.{hash}"));
    assert!(windows_instance_hash(&root.path().join("absent")).is_err());
    Ok(())
}
