// SPDX-License-Identifier: MIT OR Apache-2.0
//! §6-8 信任库四态（`03` §5；`02` §2.2、§3.2）：仅 `TrustedMatch` 放行；错配先置内存锁定再落盘，
//! 落盘失败时内存锁定保持、其他已信任对端一并禁放行；损坏形态一律 fail-closed、绝不覆盖，只有显式
//! 「备份并修复」可以退出。全程使用真实的 `trust_pins.json`。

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
use std::path::Path;

use common::*;
use gridyard_storage::{
    HistoryStatus, MAX_TRUST_PINS_BYTES, PinFileSchema, Storage, TrustBackendState, TrustEntry,
    TrustError, TrustRequiredDetail, TrustState, TrustStatus, TrustVisualState,
};

const PINS: &str = "trust_pins.json";
const EMPTY_FILE: &[u8] = b"{\n  \"version\": 1,\n  \"pins\": {}\n}\n";

fn read_pins(dir: &Path) -> PinFileSchema {
    serde_json::from_slice(&fs::read(dir.join(PINS)).unwrap()).unwrap()
}

async fn trust(storage: &Storage, peer: &str, key: &str) {
    storage
        .trust()
        .set_pin(owned(peer), owned(key), TrustState::Pending)
        .await
        .unwrap();
    storage
        .trust()
        .set_pin(owned(peer), owned(key), TrustState::Trusted)
        .await
        .unwrap();
}

#[tokio::test]
async fn four_backend_states_map_to_frozen_codes_and_let_nothing_through() {
    let dir = TempDir::new("trust-states");
    let (storage, report) = open(dir.path());
    assert_eq!(report.trust, TrustStatus::Healthy);
    let handle = storage.trust();

    // NotPaired：无记录
    assert_eq!(
        handle.authorize(owned(PEER_A), owned(KEY_A1)).await,
        Err(TrustError::Required {
            detail: TrustRequiredDetail::Untrusted
        })
    );
    assert!(handle.inspect().await.unwrap().is_empty());

    // Pending：比对一致也必须等用户确认；此阶段的错配不触发锁定
    handle
        .set_pin(owned(PEER_A), owned(KEY_A1), TrustState::Pending)
        .await
        .unwrap();
    assert_eq!(
        handle.authorize(owned(PEER_A), owned(KEY_A1)).await,
        Err(TrustError::Required {
            detail: TrustRequiredDetail::Pending
        })
    );
    assert_eq!(
        handle.authorize(owned(PEER_A), owned(KEY_A2)).await,
        Err(TrustError::Required {
            detail: TrustRequiredDetail::Pending
        })
    );
    assert!(!handle.inspect().await.unwrap()[0].mismatch_locked);
    // Pending 记录的公钥与确认时不一致：不得转 Trusted
    assert_eq!(
        handle
            .set_pin(owned(PEER_A), owned(KEY_A2), TrustState::Trusted)
            .await,
        Err(TrustError::Mismatch)
    );
    assert_eq!(
        handle.inspect().await.unwrap()[0].state,
        TrustState::Pending
    );

    // Pending → Trusted：匹配放行
    handle
        .set_pin(owned(PEER_A), owned(KEY_A1), TrustState::Trusted)
        .await
        .unwrap();
    handle
        .authorize(owned(PEER_A), owned(KEY_A1))
        .await
        .unwrap();
    let entry = TrustEntry {
        peer_id: PEER_A.to_owned(),
        spki_hex: KEY_A1.to_owned(),
        state: TrustState::Trusted,
        mismatch_locked: false,
    };
    assert_eq!(
        handle.inspect().await.unwrap(),
        std::slice::from_ref(&entry)
    );
    assert_eq!(entry.backend_state(), TrustBackendState::TrustedMatch);
    assert_eq!(entry.visual_state(), TrustVisualState::Trusted);
    // 已信任却经配对呈交不同公钥：拒绝且不改动任何状态
    assert_eq!(
        handle
            .set_pin(owned(PEER_A), owned(KEY_A2), TrustState::Pending)
            .await,
        Err(TrustError::Mismatch)
    );
    assert_eq!(
        handle.inspect().await.unwrap(),
        std::slice::from_ref(&entry)
    );

    // TrustedMatch 呈交公钥不符 → TrustedMismatch，且落盘
    assert_eq!(
        handle.authorize(owned(PEER_A), owned(KEY_A2)).await,
        Err(TrustError::Mismatch)
    );
    assert_eq!(
        handle
            .authorize(owned(PEER_A), owned(KEY_A2))
            .await
            .unwrap_err()
            .code(),
        "TrustMismatch"
    );
    let locked = TrustEntry {
        mismatch_locked: true,
        ..entry.clone()
    };
    assert_eq!(
        handle.inspect().await.unwrap(),
        std::slice::from_ref(&locked)
    );
    assert_eq!(locked.backend_state(), TrustBackendState::TrustedMismatch);
    assert_eq!(locked.visual_state(), TrustVisualState::MismatchLocked);
    assert!(read_pins(dir.path()).pins[PEER_A].mismatch_locked);
    // 锁定后：原正确公钥仍不放行；不得经 SetPin 直通或绕过
    assert_eq!(
        handle.authorize(owned(PEER_A), owned(KEY_A1)).await,
        Err(TrustError::Mismatch)
    );
    for state in [
        TrustState::Trusted,
        TrustState::Pending,
        TrustState::Untrusted,
    ] {
        assert_eq!(
            handle.set_pin(owned(PEER_A), owned(KEY_A1), state).await,
            Err(TrustError::Mismatch)
        );
    }

    // TrustedMismatch → 带外核验 + 二次确认 → Revoked（唯一出口）
    handle.revoke(owned(PEER_A)).await.unwrap();
    let revoked = TrustEntry {
        state: TrustState::Revoked,
        mismatch_locked: false,
        ..entry.clone()
    };
    assert_eq!(
        handle.inspect().await.unwrap(),
        std::slice::from_ref(&revoked)
    );
    assert_eq!(revoked.visual_state(), TrustVisualState::Revoked);
    assert_eq!(
        handle.authorize(owned(PEER_A), owned(KEY_A1)).await,
        Err(TrustError::Required {
            detail: TrustRequiredDetail::Revoked
        })
    );
    // 吊销记录保留：不得直接重新信任
    assert_eq!(
        handle
            .set_pin(owned(PEER_A), owned(KEY_A1), TrustState::Trusted)
            .await,
        Err(TrustError::Required {
            detail: TrustRequiredDetail::Revoked
        })
    );

    // Revoked → 重新发起配对 → Pending → Trusted
    handle
        .set_pin(owned(PEER_A), owned(KEY_A1), TrustState::Pending)
        .await
        .unwrap();
    assert_eq!(
        handle.authorize(owned(PEER_A), owned(KEY_A1)).await,
        Err(TrustError::Required {
            detail: TrustRequiredDetail::Pending
        })
    );
    handle
        .set_pin(owned(PEER_A), owned(KEY_A1), TrustState::Trusted)
        .await
        .unwrap();
    handle
        .authorize(owned(PEER_A), owned(KEY_A1))
        .await
        .unwrap();
    // 对端之间互不影响
    trust(&storage, PEER_B, KEY_B).await;
    handle.authorize(owned(PEER_B), owned(KEY_B)).await.unwrap();
    assert_eq!(
        handle
            .authorize(owned(PEER_C), owned(KEY_C))
            .await
            .unwrap_err()
            .code(),
        "TrustRequired"
    );

    // 输入校验：不合法的 peer_id / spki_hex 是 ProtocolViolation，不触达磁盘
    let before = fs::read(dir.path().join(PINS)).unwrap();
    assert_eq!(
        handle
            .set_pin(owned("short"), owned(KEY_A1), TrustState::Pending)
            .await,
        Err(TrustError::InvalidArgument)
    );
    assert_eq!(
        handle
            .set_pin(
                owned(PEER_A),
                owned(&KEY_A1.to_uppercase()),
                TrustState::Pending
            )
            .await,
        Err(TrustError::InvalidArgument)
    );
    assert_eq!(
        handle.revoke(owned("nothex")).await,
        Err(TrustError::InvalidArgument)
    );
    assert_eq!(
        handle.revoke(owned("nothex")).await.unwrap_err().code(),
        "ProtocolViolation"
    );
    assert_eq!(fs::read(dir.path().join(PINS)).unwrap(), before);

    let drain = storage.shutdown();
    assert_eq!(drain.trust_pins, Some(2));
    assert!(!drain.trust_corrupt && !drain.trust_persist_failed);
    drop(storage);

    // 重新打开：状态原样；库健康
    let (storage, report) = open(dir.path());
    assert_eq!(report.trust, TrustStatus::Healthy);
    let entries = storage.trust().inspect().await.unwrap();
    assert_eq!(entries.len(), 2);
    assert!(
        entries
            .iter()
            .all(|entry| entry.backend_state() == TrustBackendState::TrustedMatch)
    );
    storage
        .trust()
        .authorize(owned(PEER_B), owned(KEY_B))
        .await
        .unwrap();
    // 健康库上「修复」无事可做，也不产生任何隔离文件
    assert_eq!(storage.trust().repair_after_backup().await.unwrap(), None);
    assert!(corrupt_files(dir.path()).is_empty());
    storage.shutdown();
}

#[cfg(unix)]
#[tokio::test]
async fn mismatch_lock_that_cannot_be_persisted_still_blocks_in_memory_and_fails_closed() {
    if is_root() {
        // root 不受目录权限位约束，无法制造落盘失败
        eprintln!("skipped: running as root");
        return;
    }
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new("trust-persist");
    let (storage, _) = open(dir.path());
    trust(&storage, PEER_A, KEY_A1).await;
    trust(&storage, PEER_B, KEY_B).await;
    let handle = storage.trust();
    handle
        .set_pin(owned(PEER_C), owned(KEY_C), TrustState::Pending)
        .await
        .unwrap();

    let mut read_only = fs::metadata(dir.path()).unwrap().permissions();
    read_only.set_mode(0o555);
    fs::set_permissions(dir.path(), read_only).unwrap();

    // 呈交错配公钥：先置内存锁定，再落盘 —— 落盘失败
    let failed = handle
        .authorize(owned(PEER_A), owned(KEY_A2))
        .await
        .unwrap_err();
    assert_eq!(failed, TrustError::MismatchPersistFailed);
    assert_eq!(failed.code(), "TrustMismatchPersistFailed");
    // 内存保持锁定：原正确公钥仍是 TrustMismatch
    assert_eq!(
        handle.authorize(owned(PEER_A), owned(KEY_A1)).await,
        Err(TrustError::Mismatch)
    );
    // 落盘失败期间其他已信任对端一律禁放行；非信任条目如实拒绝
    assert_eq!(
        handle.authorize(owned(PEER_B), owned(KEY_B)).await,
        Err(TrustError::MismatchPersistFailed)
    );
    assert_eq!(
        handle.authorize(owned(PEER_C), owned(KEY_C)).await,
        Err(TrustError::Required {
            detail: TrustRequiredDetail::Pending
        })
    );
    // 磁盘未被改动：没有锁定、没有新条目、没有临时文件残留
    let on_disk = read_pins(dir.path());
    assert_eq!(on_disk.pins.len(), 3);
    assert!(!on_disk.pins[PEER_A].mismatch_locked);
    assert_eq!(on_disk.pins[PEER_A].state, TrustState::Trusted);
    assert!(trust_temp_leftovers(dir.path()).is_empty());
    // 普通写入同样失败并回滚
    assert_eq!(
        handle
            .set_pin(owned(PEER_C), owned(KEY_C), TrustState::Trusted)
            .await,
        Err(TrustError::Corrupted)
    );
    assert_eq!(
        handle.inspect().await.unwrap()[2].state,
        TrustState::Pending
    );
    assert_eq!(handle.inspect().await.unwrap().len(), 3);

    // 恢复可写：吊销（第 7 行）落盘成功，库回到健康
    let mut writable = fs::metadata(dir.path()).unwrap().permissions();
    writable.set_mode(0o755);
    fs::set_permissions(dir.path(), writable).unwrap();
    handle.revoke(owned(PEER_A)).await.unwrap();
    assert_eq!(
        handle.authorize(owned(PEER_A), owned(KEY_A1)).await,
        Err(TrustError::Required {
            detail: TrustRequiredDetail::Revoked
        })
    );
    handle.authorize(owned(PEER_B), owned(KEY_B)).await.unwrap();
    let drain = storage.shutdown();
    assert_eq!(drain.trust_pins, Some(3));
    assert!(!drain.trust_persist_failed);
    assert!(!drain.trust_corrupt);
    assert!(trust_temp_leftovers(dir.path()).is_empty());
}

#[tokio::test]
async fn corrupted_trust_store_fails_closed_is_never_overwritten_and_only_explicit_repair_exits() {
    let dir = TempDir::new("trust-corrupt");
    let path = dir.path().join(PINS);
    let valid = {
        let (storage, _) = open(dir.path());
        trust(&storage, PEER_A, KEY_A1).await;
        storage.shutdown();
        fs::read(&path).unwrap()
    };
    let forms: Vec<(&str, Vec<u8>)> = vec![
        ("truncated", valid[..valid.len() / 2].to_vec()),
        ("empty", Vec::new()),
        ("bad json", b"{broken".to_vec()),
        ("version 2", b"{\"version\":2,\"pins\":{}}".to_vec()),
        (
            "unknown field",
            b"{\"version\":1,\"pins\":{},\"extra\":1}".to_vec(),
        ),
        (
            "entry key mismatch",
            format!(
                "{{\"version\":1,\"pins\":{{\"{PEER_B}\":{{\"peer_id\":\"{PEER_A}\",\"spki_hex\":\"{KEY_A1}\",\"state\":\"Trusted\",\"mismatch_locked\":false}}}}}}"
            )
            .into_bytes(),
        ),
        (
            "uppercase key",
            format!(
                "{{\"version\":1,\"pins\":{{\"{PEER_A}\":{{\"peer_id\":\"{PEER_A}\",\"spki_hex\":\"{}\",\"state\":\"Trusted\",\"mismatch_locked\":false}}}}}}",
                KEY_A1.to_uppercase()
            )
            .into_bytes(),
        ),
        ("oversize", vec![b' '; MAX_TRUST_PINS_BYTES + 1]),
        ("wrong array", b"[]".to_vec()),
    ];

    for (name, bytes) in &forms {
        fs::write(&path, bytes).unwrap();

        // 打开成功但如实上报；历史库不受信任库影响
        let (storage, report) = open(dir.path());
        assert!(
            matches!(report.trust, TrustStatus::StoreCorruptOrUnreadable { .. }),
            "{name}: {:?}",
            report.trust
        );
        assert!(
            matches!(report.history, HistoryStatus::ReadWrite { created: false }),
            "{name}"
        );
        let handle = storage.trust();
        // 一切信任请求被阻断，零放行
        assert_eq!(
            handle.authorize(owned(PEER_A), owned(KEY_A1)).await,
            Err(TrustError::Corrupted),
            "{name}"
        );
        assert_eq!(
            handle
                .set_pin(owned(PEER_A), owned(KEY_A1), TrustState::Trusted)
                .await,
            Err(TrustError::Corrupted)
        );
        assert_eq!(
            handle.revoke(owned(PEER_A)).await,
            Err(TrustError::Corrupted)
        );
        assert_eq!(handle.inspect().await, Err(TrustError::Corrupted));
        assert_eq!(
            handle
                .authorize(owned(PEER_A), owned(KEY_A1))
                .await
                .unwrap_err()
                .code(),
            "TrustPinsCorrupted"
        );
        // 历史库照常读写
        storage
            .history()
            .insert_chat_message(chat(0))
            .await
            .unwrap();
        assert_eq!(storage.history().stats().await.unwrap().chat_messages, 1);
        // 损坏文件 100% 未被覆盖
        assert_eq!(&fs::read(&path).unwrap(), bytes, "{name}");

        // 停机收据如实反映；重新打开仍是损坏（绝不自动重建覆盖）
        let drain = storage.shutdown();
        assert!(drain.trust_corrupt);
        assert_eq!(drain.trust_pins, Some(0));
        drop(storage);
        assert_eq!(&fs::read(&path).unwrap(), bytes, "{name}");
        let (storage, report) = open(dir.path());
        assert!(
            matches!(report.trust, TrustStatus::StoreCorruptOrUnreadable { .. }),
            "{name}"
        );
        assert_eq!(&fs::read(&path).unwrap(), bytes, "{name}");
        let handle = storage.trust();

        // 显式「备份并修复」：隔离损坏文件 + 重建空表
        let quarantined = handle.repair_after_backup().await.unwrap().unwrap();
        assert!(
            quarantined.starts_with("trust_pins.json.corrupt."),
            "{name}: {quarantined}"
        );
        assert_eq!(fs::read(dir.path().join(&quarantined)).unwrap(), *bytes);
        assert_eq!(fs::read(&path).unwrap(), EMPTY_FILE);
        #[cfg(unix)]
        assert_eq!(mode_of(&path), 0o600);
        assert!(handle.inspect().await.unwrap().is_empty());
        assert_eq!(handle.repair_after_backup().await.unwrap(), None);
        // 修复后信任恢复可用
        handle
            .set_pin(owned(PEER_A), owned(KEY_A1), TrustState::Pending)
            .await
            .unwrap();
        handle
            .set_pin(owned(PEER_A), owned(KEY_A1), TrustState::Trusted)
            .await
            .unwrap();
        handle
            .authorize(owned(PEER_A), owned(KEY_A1))
            .await
            .unwrap();
        assert!(trust_temp_leftovers(dir.path()).is_empty());
        storage.shutdown();
        drop(storage);

        let (storage, report) = open(dir.path());
        assert_eq!(report.trust, TrustStatus::Healthy);
        assert_eq!(storage.trust().inspect().await.unwrap().len(), 1);
        storage.shutdown();
        drop(storage);
    }
    // 每次修复都保留一份隔离副本，彼此不覆盖
    assert_eq!(corrupt_files(dir.path()).len(), forms.len());
}

#[tokio::test]
async fn trust_store_path_occupied_by_a_directory_is_reported_and_repaired_without_data_loss() {
    let dir = TempDir::new("trust-dir");
    let path = dir.path().join(PINS);
    fs::create_dir_all(path.join("keep")).unwrap();
    fs::write(path.join("keep/note.txt"), b"user data").unwrap();

    let (storage, report) = open(dir.path());
    assert!(matches!(
        report.trust,
        TrustStatus::StoreCorruptOrUnreadable { .. }
    ));
    let handle = storage.trust();
    assert_eq!(handle.inspect().await, Err(TrustError::Corrupted));
    assert_eq!(
        handle
            .set_pin(owned(PEER_A), owned(KEY_A1), TrustState::Pending)
            .await,
        Err(TrustError::Corrupted)
    );
    assert_eq!(
        handle.revoke(owned(PEER_A)).await,
        Err(TrustError::Corrupted)
    );
    // 未显式修复前：占位的目录原封不动，不产生任何隔离或临时文件
    assert!(path.is_dir());
    assert!(path.join("keep/note.txt").is_file());
    assert!(corrupt_files(dir.path()).is_empty());
    assert!(trust_temp_leftovers(dir.path()).is_empty());

    // 显式「备份并修复」：占位目录整个挪到隔离名下（内容零丢失），再重建空表
    let quarantined = handle.repair_after_backup().await.unwrap().unwrap();
    assert!(
        quarantined.starts_with("trust_pins.json.corrupt."),
        "{quarantined}"
    );
    let moved = dir.path().join(&quarantined);
    assert!(moved.is_dir());
    assert_eq!(fs::read(moved.join("keep/note.txt")).unwrap(), b"user data");
    assert!(path.is_file());
    assert_eq!(fs::read(&path).unwrap(), EMPTY_FILE);
    assert!(handle.inspect().await.unwrap().is_empty());
    storage.shutdown();
}

#[cfg(unix)]
#[tokio::test]
async fn trust_store_tightens_permissive_0644_file_to_0600_on_load() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new("trust-0644");
    let path = dir.path().join(PINS);
    fs::write(&path, EMPTY_FILE).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(mode_of(&path), 0o644);

    let (storage, report) = open(dir.path());
    assert_eq!(report.trust, TrustStatus::Healthy);
    assert_eq!(
        mode_of(&path),
        0o600,
        "load must tighten overly permissive trust_pins.json to 0600"
    );
    assert!(storage.trust().inspect().await.unwrap().is_empty());
    storage.shutdown();
}

#[cfg(unix)]
#[tokio::test]
async fn trust_store_rejects_symlink_without_following_or_modifying_target() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let dir = TempDir::new("trust-symlink");
    let outside = TempDir::new("trust-symlink-target");
    let target = outside.path().join("target.json");
    fs::write(&target, EMPTY_FILE).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();

    let path = dir.path().join(PINS);
    symlink(&target, &path).unwrap();

    let (storage, report) = open(dir.path());
    assert!(
        matches!(report.trust, TrustStatus::StoreCorruptOrUnreadable { .. }),
        "symlink trust_pins.json must fail-closed, got {report:?}"
    );
    assert_eq!(storage.trust().inspect().await, Err(TrustError::Corrupted));
    #[cfg(unix)]
    assert_eq!(
        mode_of(&target),
        0o644,
        "symlink target permissions must never be modified"
    );
    assert_eq!(fs::read(&target).unwrap(), EMPTY_FILE);
    assert!(
        fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    storage.shutdown();
}
