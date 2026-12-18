// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! Append-only BLAKE3-framed WAL history storage with FIFO single-writer Tokio Actor & corrupt recovery.

use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::trust::{Res, sync_dir};

const WAL_MAGIC: [u8; 4] = *b"GYW1";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryRecord {
    pub seq: u64,
    pub peer_id: String,
    pub kind: String,
    pub summary: String,
    pub bytes: u64,
}

pub enum StorageCmd {
    Append(HistoryRecord),
}

pub struct HistoryWal {
    path: PathBuf,
    records: Vec<HistoryRecord>,
    recovered_backup: Option<PathBuf>,
}

fn read_all_records(path: &Path) -> Res<Vec<HistoryRecord>> {
    let mut file = File::open(path)?;
    let mut raw = Vec::new();
    file.read_to_end(&mut raw)?;
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < raw.len() {
        if pos + 40 > raw.len() {
            return Err("truncated WAL frame header".into());
        }
        if raw[pos..pos + 4] != WAL_MAGIC {
            return Err("bad WAL magic".into());
        }
        let mut len_bytes = [0u8; 4];
        len_bytes.copy_from_slice(&raw[pos + 4..pos + 8]);
        let len = u32::from_be_bytes(len_bytes) as usize;
        let expected_hash = &raw[pos + 8..pos + 40];
        let payload_start = pos + 40;
        let payload_end = payload_start
            .checked_add(len)
            .ok_or("WAL length overflow")?;
        if payload_end > raw.len() {
            return Err("truncated WAL frame payload".into());
        }
        let payload = &raw[payload_start..payload_end];
        let actual_hash = blake3::hash(payload);
        if actual_hash.as_bytes() != expected_hash {
            return Err("WAL frame checksum mismatch".into());
        }
        let rec: HistoryRecord = serde_json::from_slice(payload)?;
        out.push(rec);
        pos = payload_end;
    }
    Ok(out)
}

fn append_record_raw(file: &mut File, rec: &HistoryRecord) -> Res<()> {
    let payload = serde_json::to_vec(rec)?;
    let len = u32::try_from(payload.len()).map_err(|_| "WAL record too large")?;
    let hash = blake3::hash(&payload);
    file.write_all(&WAL_MAGIC)?;
    file.write_all(&len.to_be_bytes())?;
    file.write_all(hash.as_bytes())?;
    file.write_all(&payload)?;
    Ok(())
}

impl HistoryWal {
    pub fn open_or_recover(path: PathBuf) -> Res<Self> {
        let parent = path.parent().ok_or("WAL missing parent")?;
        fs::create_dir_all(parent)?;
        if !path.exists() {
            let f = File::create_new(&path)?;
            f.sync_all()?;
            sync_dir(parent)?;
            return Ok(Self {
                path,
                records: Vec::new(),
                recovered_backup: None,
            });
        }
        match read_all_records(&path) {
            Ok(records) => Ok(Self {
                path,
                records,
                recovered_backup: None,
            }),
            Err(_) => {
                let ts = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let base_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("history.wal");
                let backup = parent.join(format!("{base_name}.corrupt.{ts}"));
                let mut trace = fs_atomic::Trace::default();
                fs_atomic::publish_once(&path, &backup, fs_atomic::Mode::Kernel, &mut trace)
                    .map_err(|e| format!("corrupt WAL backup failed: {e}"))?;
                let fresh = File::create_new(&path)?;
                fresh.sync_all()?;
                sync_dir(parent)?;
                Ok(Self {
                    path,
                    records: Vec::new(),
                    recovered_backup: Some(backup),
                })
            }
        }
    }

    pub fn append_sync(&mut self, rec: &HistoryRecord) -> Res<()> {
        let mut file = File::options().append(true).open(&self.path)?;
        append_record_raw(&mut file, rec)?;
        file.sync_all()?;
        self.records.push(rec.clone());
        Ok(())
    }

    pub fn records(&self) -> &[HistoryRecord] {
        &self.records
    }

    pub fn recovered_backup(&self) -> Option<&Path> {
        self.recovered_backup.as_deref()
    }
}

pub fn read_wal_records(path: &Path) -> Res<Vec<HistoryRecord>> {
    read_all_records(path)
}

pub fn spawn_fifo_actor(
    path: PathBuf,
    mut rx: mpsc::Receiver<StorageCmd>,
    per_record_delay: Duration,
    committed_counter: std::sync::Arc<std::sync::atomic::AtomicU64>,
) -> tokio::task::JoinHandle<Res<u64>> {
    tokio::spawn(async move {
        let mut file = File::options().create(true).append(true).open(&path)?;
        let mut count = 0u64;
        while let Some(cmd) = rx.recv().await {
            match cmd {
                StorageCmd::Append(rec) => {
                    append_record_raw(&mut file, &rec)?;
                    count += 1;
                    committed_counter.store(count, std::sync::atomic::Ordering::Release);
                    if count.is_multiple_of(32) {
                        file.flush()?;
                    }
                    if !per_record_delay.is_zero() {
                        tokio::time::sleep(per_record_delay).await;
                    }
                }
            }
        }
        file.flush()?;
        file.sync_all()?;
        if let Some(parent) = path.parent() {
            sync_dir(parent)?;
        }
        Ok(count)
    })
}
