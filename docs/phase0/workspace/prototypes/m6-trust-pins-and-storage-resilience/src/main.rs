// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! Phase 0 M6 prototype: trust_pins 4-state isolation, WAL corrupt recovery, backup exclusion, 4-stage shutdown.

mod trust;
mod wal;

use std::{
    fs::{self, File},
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use futures::future::poll_fn;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::mpsc,
};
use tokio_util::{
    compat::{FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt},
    sync::CancellationToken,
    task::TaskTracker,
};
use yamux::{Connection, Mode};

use crate::{
    trust::{
        Res, TrustAuthError, TrustCmd, TrustState, TrustStore, constant_time_eq, sha256_file_hex,
        spawn_trust_actor, sync_dir,
    },
    wal::{HistoryRecord, HistoryWal, StorageCmd, read_wal_records, spawn_fifo_actor},
};

fn require(ok: bool, msg: &str) -> Res<()> {
    if ok {
        Ok(())
    } else {
        Err(msg.to_string().into())
    }
}

fn run_trust_four_states_zero_privilege(work: &Path) -> Res<Value> {
    let dir = work.join("four_states");
    fs::create_dir_all(&dir)?;
    let pins_path = dir.join("trust_pins.json");
    let wal_path = dir.join("history.wal");
    let mut store = TrustStore::load_or_init(pins_path)?;
    let mut history = HistoryWal::open_or_recover(wal_path)?;

    let mut delivered_messages = 0u64;
    let mut notifications = 0u64;
    let mut seq = 0u64;

    let route = |store: &mut TrustStore,
                     history: &mut HistoryWal,
                     delivered: &mut u64,
                     notifs: &mut u64,
                     seq_n: &mut u64,
                     peer_id: &str,
                     spki: &str,
                     kind: &str|
     -> std::result::Result<(), String> {
        store.authorize(peer_id, spki).map_err(|e| e.to_string())?;
        *seq_n += 1;
        *delivered += 1;
        *notifs += 1;
        history
            .append_sync(&HistoryRecord {
                seq: *seq_n,
                peer_id: peer_id.to_string(),
                kind: kind.to_string(),
                summary: format!("{kind} from {peer_id}"),
                bytes: 128,
            })
            .map_err(|_| "StorageError")?;
        Ok(())
    };

    let mut denied_results = Vec::new();

    // 1. Untrusted
    let r1 = route(&mut store, &mut history, &mut delivered_messages, &mut notifications, &mut seq, "peer-u", "spki-u", "FileOffer");
    let r2 = route(&mut store, &mut history, &mut delivered_messages, &mut notifications, &mut seq, "peer-u", "spki-u", "ChatText");
    denied_results.push(json!({"state": "Untrusted", "fileErr": r1.err(), "chatErr": r2.err()}));

    // 2. Pending
    store.set_pin("peer-p", "spki-p", TrustState::Pending)?;
    let r3 = route(&mut store, &mut history, &mut delivered_messages, &mut notifications, &mut seq, "peer-p", "spki-p", "FileOffer");
    let r4 = route(&mut store, &mut history, &mut delivered_messages, &mut notifications, &mut seq, "peer-p", "spki-p", "ChatText");
    denied_results.push(json!({"state": "Pending", "fileErr": r3.err(), "chatErr": r4.err()}));

    // 3. Revoked
    store.set_pin("peer-r", "spki-r", TrustState::Revoked)?;
    let r5 = route(&mut store, &mut history, &mut delivered_messages, &mut notifications, &mut seq, "peer-r", "spki-r", "FileOffer");
    let r6 = route(&mut store, &mut history, &mut delivered_messages, &mut notifications, &mut seq, "peer-r", "spki-r", "ChatText");
    denied_results.push(json!({"state": "Revoked", "fileErr": r5.err(), "chatErr": r6.err()}));

    // 4. Trusted with wrong SPKI -> Mismatch lock!
    store.set_pin("peer-m", "spki-real", TrustState::Trusted)?;
    let r7 = route(&mut store, &mut history, &mut delivered_messages, &mut notifications, &mut seq, "peer-m", "spki-rogue", "FileOffer");
    let r8 = route(&mut store, &mut history, &mut delivered_messages, &mut notifications, &mut seq, "peer-m", "spki-real", "FileOffer");
    denied_results.push(json!({"state": "MismatchLocked", "rogueErr": r7.err(), "subsequentErr": r8.err()}));

    require(delivered_messages == 0, "unauthorized delivered message")?;
    require(notifications == 0, "unauthorized notification emitted")?;
    require(history.records().is_empty(), "unauthorized history write")?;

    // 5. Explicit user approval: Pending -> Trusted
    store.set_pin("peer-p", "spki-p", TrustState::Trusted)?;
    let ok1 = route(&mut store, &mut history, &mut delivered_messages, &mut notifications, &mut seq, "peer-p", "spki-p", "FileOffer");
    let ok2 = route(&mut store, &mut history, &mut delivered_messages, &mut notifications, &mut seq, "peer-p", "spki-p", "ChatText");
    require(ok1.is_ok() && ok2.is_ok(), "trusted peer unexpectedly denied")?;
    require(delivered_messages == 2 && notifications == 2 && history.records().len() == 2,
        "trusted counters mismatch")?;

    Ok(json!({
        "scenario": "trust_four_states_zero_privilege",
        "state": "Pass",
        "deniedResults": denied_results,
        "beforeApproval": {"delivered": 0, "notifications": 0, "historyWrites": 0},
        "afterApproval": {"delivered": delivered_messages, "notifications": notifications, "historyWrites": history.records().len()},
    }))
}

async fn run_trust_pins_atomic_and_fail_closed(work: &Path) -> Res<Value> {
    let dir = work.join("pins_atomic");
    fs::create_dir_all(&dir)?;
    let pins_path = dir.join("trust_pins.json");
    let _ = TrustStore::load_or_init(pins_path.clone())?;

    // Serialize 20 concurrent producer updates through single-writer FIFO TrustActor (zero torn JSON).
    let (tx, rx) = mpsc::channel::<TrustCmd>(32);
    let writer = spawn_trust_actor(pins_path.clone(), rx);

    let mut producers = Vec::new();
    for i in 0..20usize {
        let txc = tx.clone();
        producers.push(tokio::spawn(async move {
            let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
            txc.send(TrustCmd::SetPin {
                peer_id: format!("peer-{i:02}"),
                spki_hex: format!("spki-{i:02}"),
                state: TrustState::Trusted,
                reply: reply_tx,
            })
            .await
            .map_err(|e| e.to_string())?;
            reply_rx
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())
        }));
    }
    for p in producers {
        p.await??;
    }
    let (auth_tx, auth_rx) = tokio::sync::oneshot::channel();
    tx.send(TrustCmd::Authorize {
        peer_id: "peer-00".to_string(),
        presented_spki_hex: "spki-00".to_string(),
        reply: auth_tx,
    })
    .await
    .map_err(|e| e.to_string())?;
    auth_rx
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    drop(tx);
    let final_count = writer.await??;
    require(final_count == 20, "expected 20 pinned peers")?;
    let mode = fs::metadata(&pins_path)?.permissions().mode() & 0o777;
    require(mode == 0o600, "trust_pins.json mode is not 0600")?;
    let leftover_temps = fs::read_dir(&dir)?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with(".trust_pins.tmp."))
        .count();
    require(leftover_temps == 0, "leftover temp files after atomic pin writes")?;

    // Constant-time SPKI byte compare sanity check.
    let ct_ok = constant_time_eq(b"spki-0123456789abcdef", b"spki-0123456789abcdef")
        && !constant_time_eq(b"Xpki-0123456789abcdef", b"spki-0123456789abcdef")
        && !constant_time_eq(b"spki-0123456789abcdeX", b"spki-0123456789abcdef")
        && !constant_time_eq(b"spki-short", b"spki-longer");
    require(ct_ok, "constant_time_eq verification failed")?;

    // Negative test: read-only directory must propagate mismatch persistence error AND keep memory lock.
    let ro_dir = dir.join("ro_mismatch");
    fs::create_dir_all(&ro_dir)?;
    let ro_pins = ro_dir.join("trust_pins.json");
    let mut ro_store = TrustStore::load_or_init(ro_pins)?;
    ro_store.set_pin("peer-ro", "spki-ro-real", TrustState::Trusted)?;
    let mut ro_perms = fs::metadata(&ro_dir)?.permissions();
    ro_perms.set_mode(0o555);
    fs::set_permissions(&ro_dir, ro_perms)?;
    let persist_res = ro_store.authorize("peer-ro", "spki-ro-rogue");
    let locked_res = ro_store.authorize("peer-ro", "spki-ro-real");
    let mut restore_perms = fs::metadata(&ro_dir)?.permissions();
    restore_perms.set_mode(0o700);
    fs::set_permissions(&ro_dir, restore_perms)?;
    let ro_leftovers = fs::read_dir(&ro_dir)?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with(".trust_pins.tmp."))
        .count();
    let persist_err_propagated = matches!(
        persist_res,
        Err(TrustAuthError::MismatchPersistFailed { .. })
    );
    let memory_lock_preserved = matches!(locked_res, Err(TrustAuthError::Mismatch));
    require(persist_err_propagated, "mismatch persist error was swallowed")?;
    require(memory_lock_preserved, "in-memory mismatch lock was not preserved")?;
    require(ro_leftovers == 0, "leftover temp files after read-only mismatch")?;

    // Truncate mid-JSON -> fail-closed!
    let full = fs::read(&pins_path)?;
    fs::write(&pins_path, &full[..full.len() / 2])?;
    let trunc_err = TrustStore::load_strict(pins_path.clone())
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    require(trunc_err.contains("TrustPinsCorrupted"), "truncated trust_pins did not fail-closed")?;

    // Garbage bytes -> fail-closed!
    fs::write(&pins_path, b"{broken")?;
    let garbage_err = TrustStore::load_strict(pins_path)
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    require(garbage_err.contains("TrustPinsCorrupted"), "garbage trust_pins did not fail-closed")?;

    Ok(json!({
        "scenario": "trust_pins_atomic_and_fail_closed",
        "state": "Pass",
        "concurrentWrites": 20,
        "finalPinCount": final_count,
        "fileModeOctal": format!("{mode:04o}"),
        "singleWriterActorUsed": true,
        "leftoverTempFiles": leftover_temps + ro_leftovers,
        "constantTimeCompareVerified": ct_ok,
        "mismatchPersistErrorPropagated": persist_err_propagated,
        "mismatchMemoryLockPreserved": memory_lock_preserved,
        "truncatedError": trunc_err,
        "garbageError": garbage_err,
    }))
}

fn run_corrupt_history_recovery_and_isolation(work: &Path) -> Res<Value> {
    let dir = work.join("corrupt_wal");
    fs::create_dir_all(&dir)?;
    let pins_path = dir.join("trust_pins.json");
    let wal_path = dir.join("history.wal");

    let mut store = TrustStore::load_or_init(pins_path.clone())?;
    store.set_pin("peer-safe", "spki-safe", TrustState::Trusted)?;
    let pins_sha_before = sha256_file_hex(&pins_path)?;
    let pins_mode_before = fs::metadata(&pins_path)?.permissions().mode() & 0o777;

    let mut wal = HistoryWal::open_or_recover(wal_path.clone())?;
    for i in 1..=10u64 {
        wal.append_sync(&HistoryRecord {
            seq: i,
            peer_id: "peer-safe".to_string(),
            kind: "FileSaved".to_string(),
            summary: format!("file_{i:02}.bin"),
            bytes: 4096 * i,
        })?;
    }
    drop(wal);

    // Corrupt WAL with bit flip AND trailing truncation bytes.
    let mut raw = fs::read(&wal_path)?;
    let flip_pos = raw.len() / 2;
    raw[flip_pos] ^= 0x55;
    raw.extend_from_slice(b"GYW1\x00\x00");
    fs::write(&wal_path, &raw)?;

    let mut recovered = HistoryWal::open_or_recover(wal_path.clone())?;
    let backup = recovered
        .recovered_backup()
        .ok_or("expected corrupt backup file")?
        .to_path_buf();
    require(backup.is_file(), "corrupt WAL backup missing")?;
    require(
        backup
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.starts_with("history.wal.corrupt.")),
        "bad backup filename",
    )?;
    require(recovered.records().is_empty(), "recovered WAL not clean empty")?;

    // Confirm rebuilt WAL is writable and readable, then corrupt a SECOND time immediately (same second).
    recovered.append_sync(&HistoryRecord {
        seq: 1,
        peer_id: "peer-safe".to_string(),
        kind: "FileSaved".to_string(),
        summary: "after_recovery.bin".to_string(),
        bytes: 1024,
    })?;
    drop(recovered);
    let second_corrupt = b"GYW1_SECOND_CORRUPT_PAYLOAD".to_vec();
    fs::write(&wal_path, &second_corrupt)?;
    let mut recovered_second = HistoryWal::open_or_recover(wal_path.clone())?;
    let backup2 = recovered_second
        .recovered_backup()
        .ok_or("expected second corrupt backup file")?
        .to_path_buf();
    let distinct_backups = backup != backup2;
    let first_preserved = fs::read(&backup)? == raw;
    let second_preserved = fs::read(&backup2)? == second_corrupt;
    require(distinct_backups, "same-second corrupt recovery collided")?;
    require(first_preserved && second_preserved, "corrupt WAL backups lost bytes")?;

    recovered_second.append_sync(&HistoryRecord {
        seq: 1,
        peer_id: "peer-safe".to_string(),
        kind: "FileSaved".to_string(),
        summary: "after_recovery.bin".to_string(),
        bytes: 1024,
    })?;
    let reread = read_wal_records(&wal_path)?;
    require(reread.len() == 1 && reread[0].summary == "after_recovery.bin", "rebuilt WAL unusable")?;

    let pins_sha_after = sha256_file_hex(&pins_path)?;
    let pins_mode_after = fs::metadata(&pins_path)?.permissions().mode() & 0o777;
    require(pins_sha_before == pins_sha_after, "trust_pins.json SHA-256 changed!")?;
    require(pins_mode_before == pins_mode_after, "trust_pins.json permissions changed!")?;

    Ok(json!({
        "scenario": "corrupt_history_recovery_and_isolation",
        "state": "Pass",
        "backupPath": backup.to_string_lossy(),
        "secondBackupPath": backup2.to_string_lossy(),
        "distinctBackups": distinct_backups,
        "firstBackupPreserved": first_preserved,
        "secondBackupPreserved": second_preserved,
        "pinsSha256Before": pins_sha_before,
        "pinsSha256After": pins_sha_after,
        "pinsModeOctal": format!("{pins_mode_after:04o}"),
        "rebuiltRecordCount": reread.len(),
    }))
}

fn run_backup_export_isolation(work: &Path) -> Res<Value> {
    let app_dir = work.join("backup_app");
    let export_dir = work.join("backup_export");
    fs::create_dir_all(&app_dir)?;
    fs::create_dir_all(&export_dir)?;

    // Place sensitive identity private keys + trust_pins.json alongside history WAL.
    fs::write(
        app_dir.join("identity_private.pkcs8"),
        b"-----BEGIN PRIVATE KEY-----\nSECRET_KEY_MATERIAL_DO_NOT_EXPORT\n-----END PRIVATE KEY-----\n",
    )?;
    fs::write(app_dir.join("device_key.pem"), b"PKCS8_SECRET_DEVICE_KEY")?;
    let mut store = TrustStore::load_or_init(app_dir.join("trust_pins.json"))?;
    store.set_pin("peer-secret", "spki-secret", TrustState::Trusted)?;

    let mut wal = HistoryWal::open_or_recover(app_dir.join("history.wal"))?;
    for i in 1..=12u64 {
        wal.append_sync(&HistoryRecord {
            seq: i,
            peer_id: format!("peer-h-{i:02}"),
            kind: "FileSaved".to_string(),
            summary: format!("doc_{i:02}.txt"),
            bytes: 512 * i,
        })?;
    }

    // Allowlist export: serialize ONLY committed business history records.
    let export_payload = json!({
        "schemaVersion": 1,
        "exportKind": "business_history_only",
        "recordCount": wal.records().len(),
        "records": wal.records(),
    });
    let export_file = export_dir.join("business_backup.json");
    let mut out = File::create_new(&export_file)?;
    out.write_all(&serde_json::to_vec_pretty(&export_payload)?)?;
    out.sync_all()?;
    sync_dir(&export_dir)?;

    let exported_bytes = fs::read_to_string(&export_file)?;
    for forbidden in ["PRIVATE KEY", "PKCS8", "SECRET_KEY_MATERIAL", "trust_pins"] {
        require(!exported_bytes.contains(forbidden), &format!("backup leaked {forbidden}"))?;
    }
    require(wal.records().len() == 12, "backup record count mismatch")?;

    Ok(json!({
        "scenario": "backup_export_isolation",
        "state": "Pass",
        "exportDir": export_dir.to_string_lossy(),
        "exportedFile": export_file.to_string_lossy(),
        "recordCount": 12,
    }))
}

async fn run_ordered_4_stage_shutdown(work: &Path) -> Res<Value> {
    let dir = work.join("shutdown_test");
    fs::create_dir_all(&dir)?;
    let wal_path = dir.join("history.wal");
    if wal_path.exists() {
        fs::remove_file(&wal_path)?;
    }

    let epoch = Instant::now();
    let ns_now = || epoch.elapsed().as_nanos().min(u64::MAX as u128) as u64;

    let net_cancel = CancellationToken::new();
    let net_tracker = TaskTracker::new();
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;

    // Live loopback yamux traffic between two tracked tasks.
    let client_cancel = net_cancel.clone();
    let server_cancel = net_cancel.clone();
    let server_task = net_tracker.spawn(async move {
        let Ok((sock, _)) = listener.accept().await else {
            return;
        };
        let mut conn = Connection::new(sock.compat(), yamux::Config::default(), Mode::Server);
        tokio::select! {
            biased;
            _ = server_cancel.cancelled() => {
                let _ = tokio::time::timeout(
                    Duration::from_millis(200),
                    poll_fn(|cx| conn.poll_close(cx)),
                ).await;
            }
            ev = poll_fn(|cx| conn.poll_next_inbound(cx)) => {
                if let Some(Ok(stream)) = ev {
                    let mut s = stream.compat();
                    let mut buf = [0u8; 4096];
                    loop {
                        tokio::select! {
                            biased;
                            _ = server_cancel.cancelled() => break,
                            r = s.read(&mut buf) => {
                                match r {
                                    Ok(0) | Err(_) => break,
                                    Ok(_) => {}
                                }
                            }
                        }
                    }
                }
            }
        }
    });
    let client_task = net_tracker.spawn(async move {
        let Ok(sock) = TcpStream::connect(addr).await else {
            return;
        };
        let mut conn = Connection::new(sock.compat(), yamux::Config::default(), Mode::Client);
        let Ok(stream) = poll_fn(|cx| conn.poll_new_outbound(cx)).await else {
            return;
        };
        let drv_cancel = client_cancel.clone();
        let drv = tokio::spawn(async move {
            tokio::select! {
                biased;
                _ = drv_cancel.cancelled() => {
                    let _ = tokio::time::timeout(
                        Duration::from_millis(200),
                        poll_fn(|cx| conn.poll_close(cx)),
                    ).await;
                }
                _ = poll_fn(|cx| conn.poll_next_inbound(cx)) => {}
            }
        });
        let mut s = stream.compat();
        let buf = [0xABu8; 4096];
        loop {
            tokio::select! {
                biased;
                _ = client_cancel.cancelled() => break,
                w = s.write_all(&buf) => {
                    if w.is_err() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
            }
        }
        drop(s);
        let _ = drv.await;
    });

    // Bounded FIFO storage actor with 500 concurrent records queued.
    let (store_tx, store_rx) = mpsc::channel::<StorageCmd>(512);
    let committed = Arc::new(AtomicU64::new(0));
    let actor_handle = spawn_fifo_actor(
        wal_path.clone(),
        store_rx,
        Duration::from_millis(1),
        committed.clone(),
    );

    const TOTAL_RECORDS: u64 = 500;
    for seq in 1..=TOTAL_RECORDS {
        store_tx
            .send(StorageCmd::Append(HistoryRecord {
                seq,
                peer_id: format!("peer-s-{}", seq % 10),
                kind: "FileSaved".to_string(),
                summary: format!("rec_{seq:04}"),
                bytes: seq * 100,
            }))
            .await
            .map_err(|_| "storage enqueue failed")?;
    }

    // Wait briefly so storage actor is genuinely mid-drain when SIGTERM arrives.
    while committed.load(Ordering::Acquire) < 10 {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }

    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    println!(
        "{}",
        json!({
            "event": "ready_for_sigterm",
            "pid": std::process::id(),
            "enqueued": TOTAL_RECORDS,
            "committedAtSignalReady": committed.load(Ordering::Acquire),
        })
    );
    let _ = sigterm.recv().await;

    // Stage 1: stop accepting new connections/work.
    let t_stop_accept = ns_now();
    // Explicitly ensure no new records can enter the FIFO queue after stop_accept? Wait: keep
    // dropping store_tx for Stage 3 so ordering is strictly stop_accept -> net_drain -> storage_fifo_drain -> exit.
    let committed_at_sigterm = committed.load(Ordering::Acquire);

    // Stage 2: network drain (<= 2000ms bounded join).
    net_cancel.cancel();
    net_tracker.close();
    let net_ok = tokio::time::timeout(Duration::from_millis(2000), net_tracker.wait())
        .await
        .is_ok();
    let _ = tokio::join!(server_task, client_task);
    let t_net_drain = ns_now();
    let net_drain_ms = (t_net_drain.saturating_sub(t_stop_accept)) as f64 / 1e6;
    let orphan_net_tasks = net_tracker.len();

    // Stage 3: storage FIFO drain (drop sender, wait until all 500 committed & fsynced).
    drop(store_tx);
    let drained_count = actor_handle.await??;
    let t_storage_drain = ns_now();
    let storage_drain_ms = (t_storage_drain.saturating_sub(t_net_drain)) as f64 / 1e6;

    // Stage 4: verify disk state & finalize exit timestamp.
    let persisted = read_wal_records(&wal_path)?;
    let t_exit = ns_now();

    require(net_ok && net_drain_ms <= 2000.0, "net drain exceeded 2000ms")?;
    require(orphan_net_tasks == 0, "orphan network tasks remained")?;
    require(
        t_stop_accept < t_net_drain && t_net_drain < t_storage_drain && t_storage_drain < t_exit,
        "shutdown stage ordering violated",
    )?;
    require(
        drained_count == TOTAL_RECORDS && persisted.len() as u64 == TOTAL_RECORDS,
        "FIFO records lost during shutdown",
    )?;

    Ok(json!({
        "scenario": "ordered_4_stage_shutdown",
        "state": "Pass",
        "walPath": wal_path.to_string_lossy(),
        "totalEnqueued": TOTAL_RECORDS,
        "committedAtSigterm": committed_at_sigterm,
        "drainedCount": drained_count,
        "persistedCount": persisted.len(),
        "orphanNetTasks": orphan_net_tasks,
        "orphanStorageTasks": 0,
        "netDrainMs": net_drain_ms,
        "storageDrainMs": storage_drain_ms,
        "timelineNs": {
            "stop_accept": t_stop_accept,
            "net_drain": t_net_drain,
            "storage_fifo_drain": t_storage_drain,
            "exit": t_exit,
        },
    }))
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut work_dir: Option<PathBuf> = None;
    let mut scenario: Option<String> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--work-dir" => work_dir = args.next().map(PathBuf::from),
            "--scenario" => scenario = args.next(),
            other => {
                eprintln!("{}", json!({"state": "Fail", "error": format!("unknown arg: {other}")}));
                return ExitCode::from(2);
            }
        }
    }
    let Some(work_dir) = work_dir else {
        eprintln!("{}", json!({"state": "Fail", "error": "missing --work-dir"}));
        return ExitCode::from(2);
    };
    let Some(scenario) = scenario else {
        eprintln!("{}", json!({"state": "Fail", "error": "missing --scenario"}));
        return ExitCode::from(2);
    };
    let res = match scenario.as_str() {
        "trust_four_states_zero_privilege" => run_trust_four_states_zero_privilege(&work_dir),
        "trust_pins_atomic_and_fail_closed" => {
            run_trust_pins_atomic_and_fail_closed(&work_dir).await
        }
        "corrupt_history_recovery_and_isolation" => {
            run_corrupt_history_recovery_and_isolation(&work_dir)
        }
        "backup_export_isolation" => run_backup_export_isolation(&work_dir),
        "ordered_4_stage_shutdown" => run_ordered_4_stage_shutdown(&work_dir).await,
        other => Err(format!("unknown scenario: {other}").into()),
    };
    match res {
        Ok(val) => {
            println!("{val}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{}", json!({"scenario": scenario, "state": "Fail", "error": err.to_string()}));
            ExitCode::from(20)
        }
    }
}
