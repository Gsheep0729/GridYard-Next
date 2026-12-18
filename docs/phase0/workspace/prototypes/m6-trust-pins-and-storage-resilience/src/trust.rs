// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! Strict four-state trust_pins.json store (fail-closed) isolated from history WAL.

use std::{
    collections::BTreeMap,
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, oneshot};

pub type DynErr = Box<dyn std::error::Error + Send + Sync>;
pub type Res<T> = std::result::Result<T, DynErr>;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
const MAX_TMP_CREATE_ATTEMPTS: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrustState {
    Untrusted,
    Pending,
    Trusted,
    Revoked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrustAuthError {
    Corrupted,
    TrustRequired(TrustState),
    Mismatch,
    /// In-memory `mismatch_locked` is already true, while persisting the lock failed.
    MismatchPersistFailed { reason: String },
}

impl TrustAuthError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Corrupted => "TrustPinsCorrupted",
            Self::TrustRequired(TrustState::Untrusted) => "TrustRequired:Untrusted",
            Self::TrustRequired(TrustState::Pending) => "TrustRequired:Pending",
            Self::TrustRequired(TrustState::Revoked) => "TrustRequired:Revoked",
            Self::TrustRequired(TrustState::Trusted) => "TrustRequired:Unknown",
            Self::Mismatch => "TrustMismatch",
            Self::MismatchPersistFailed { .. } => "TrustMismatchPersistFailed",
        }
    }
}

impl fmt::Display for TrustAuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MismatchPersistFailed { reason } => {
                write!(f, "TrustMismatchPersistFailed: {reason}")
            }
            other => f.write_str(other.code()),
        }
    }
}

impl std::error::Error for TrustAuthError {}

/// Zero-dependency constant-time byte slice comparison using XOR accumulation.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    let max_len = a.len().max(b.len());
    for i in 0..max_len {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(x ^ y);
    }
    std::hint::black_box(diff) == 0
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PinEntry {
    pub peer_id: String,
    pub spki_hex: String,
    pub state: TrustState,
    pub mismatch_locked: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PinFileSchema {
    version: u32,
    pins: BTreeMap<String, PinEntry>,
}

pub fn sha256_file_hex(path: &Path) -> Res<String> {
    let bytes = fs::read(path)?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest = hasher.finalize();
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn sync_dir(path: &Path) -> Res<()> {
    File::open(path)?.sync_all()?;
    Ok(())
}

fn random_hex_16() -> Res<String> {
    let mut file = File::open("/dev/urandom")?;
    let mut buf = [0u8; 16];
    file.read_exact(&mut buf)?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

fn create_unique_tmp_file(parent: &Path) -> Res<(PathBuf, File)> {
    for _ in 0..MAX_TMP_CREATE_ATTEMPTS {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nonce = random_hex_16()?;
        let tmp = parent.join(format!(".trust_pins.tmp.{}.{seq}.{nonce}", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
        {
            Ok(file) => return Ok((tmp, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err.into()),
        }
    }
    Err("failed to allocate unique trust_pins temp file".into())
}

/// Single-writer atomic replace for internal state file `trust_pins.json` (mode 0o600).
/// Callers must serialize writes through `spawn_trust_actor` (or exclusive `&mut TrustStore`).
/// Temp files use unpredictable per-write names, `create_new`, and creation-time `0o600` mode,
/// never deleting pre-existing paths.
fn write_pins_atomic(path: &Path, schema: &PinFileSchema) -> Res<()> {
    let parent = path.parent().ok_or("trust_pins missing parent")?;
    fs::create_dir_all(parent)?;
    let data = serde_json::to_vec_pretty(schema)?;
    let (tmp, mut file) = create_unique_tmp_file(parent)?;
    let result: Res<()> = (|| {
        file.write_all(&data)?;
        file.sync_all()?;
        drop(file);
        if !path.exists() {
            // Initial creation uses fs-atomic no-replace publish primitive.
            let mut trace = fs_atomic::Trace::default();
            fs_atomic::publish_once(&tmp, path, fs_atomic::Mode::Kernel, &mut trace)
                .map_err(|e| format!("initial trust_pins publish failed: {e}"))?;
        } else {
            fs::rename(&tmp, path)?;
        }
        sync_dir(parent)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Commands processed strictly sequentially by the single-writer trust store actor.
pub enum TrustCmd {
    SetPin {
        peer_id: String,
        spki_hex: String,
        state: TrustState,
        reply: oneshot::Sender<Res<()>>,
    },
    Authorize {
        peer_id: String,
        presented_spki_hex: String,
        reply: oneshot::Sender<std::result::Result<(), TrustAuthError>>,
    },
}

/// Spawns the exclusive single-writer actor owning `TrustStore` for FIFO mutation serialization.
pub fn spawn_trust_actor(
    path: PathBuf,
    mut rx: mpsc::Receiver<TrustCmd>,
) -> tokio::task::JoinHandle<Res<usize>> {
    tokio::spawn(async move {
        let mut store = TrustStore::load_strict(path)?;
        while let Some(cmd) = rx.recv().await {
            match cmd {
                TrustCmd::SetPin {
                    peer_id,
                    spki_hex,
                    state,
                    reply,
                } => {
                    let res = store.set_pin(&peer_id, &spki_hex, state);
                    let _ = reply.send(res);
                }
                TrustCmd::Authorize {
                    peer_id,
                    presented_spki_hex,
                    reply,
                } => {
                    let res = store.authorize(&peer_id, &presented_spki_hex);
                    let _ = reply.send(res);
                }
            }
        }
        Ok(store.pin_count())
    })
}

/// Single-writer trust store; all mutating methods require `&mut self` (or `spawn_trust_actor`).
pub struct TrustStore {
    path: PathBuf,
    schema: PinFileSchema,
    corrupted: bool,
}

impl TrustStore {
    pub fn load_or_init(path: PathBuf) -> Res<Self> {
        if !path.exists() {
            let schema = PinFileSchema {
                version: 1,
                pins: BTreeMap::new(),
            };
            write_pins_atomic(&path, &schema)?;
            return Ok(Self {
                path,
                schema,
                corrupted: false,
            });
        }
        Self::load_strict(path)
    }

    pub fn load_strict(path: PathBuf) -> Res<Self> {
        let raw = fs::read(&path)?;
        let parsed: PinFileSchema = serde_json::from_slice(&raw)
            .map_err(|e| format!("TrustPinsCorrupted: {e}"))?;
        if parsed.version != 1 {
            return Err("TrustPinsCorrupted: unsupported version".into());
        }
        Ok(Self {
            path,
            schema: parsed,
            corrupted: false,
        })
    }

    pub fn set_pin(&mut self, peer_id: &str, spki_hex: &str, state: TrustState) -> Res<()> {
        if self.corrupted {
            return Err("TrustPinsCorrupted".into());
        }
        self.schema.pins.insert(
            peer_id.to_string(),
            PinEntry {
                peer_id: peer_id.to_string(),
                spki_hex: spki_hex.to_string(),
                state,
                mismatch_locked: false,
            },
        );
        write_pins_atomic(&self.path, &self.schema)
    }

    pub fn authorize(
        &mut self,
        peer_id: &str,
        presented_spki_hex: &str,
    ) -> std::result::Result<(), TrustAuthError> {
        if self.corrupted {
            return Err(TrustAuthError::Corrupted);
        }
        let Some(entry) = self.schema.pins.get_mut(peer_id) else {
            return Err(TrustAuthError::TrustRequired(TrustState::Untrusted));
        };
        if entry.mismatch_locked {
            return Err(TrustAuthError::Mismatch);
        }
        match entry.state {
            TrustState::Untrusted => Err(TrustAuthError::TrustRequired(TrustState::Untrusted)),
            TrustState::Pending => Err(TrustAuthError::TrustRequired(TrustState::Pending)),
            TrustState::Revoked => Err(TrustAuthError::TrustRequired(TrustState::Revoked)),
            TrustState::Trusted => {
                if !constant_time_eq(entry.spki_hex.as_bytes(), presented_spki_hex.as_bytes()) {
                    entry.mismatch_locked = true;
                    if let Err(err) = write_pins_atomic(&self.path, &self.schema) {
                        return Err(TrustAuthError::MismatchPersistFailed {
                            reason: err.to_string(),
                        });
                    }
                    return Err(TrustAuthError::Mismatch);
                }
                Ok(())
            }
        }
    }

    pub fn pin_count(&self) -> usize {
        self.schema.pins.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn constant_time_compare_handles_match_diff_and_length() {
        assert!(constant_time_eq(b"abcdef0123", b"abcdef0123"));
        assert!(!constant_time_eq(b"Xbcdef0123", b"abcdef0123"));
        assert!(!constant_time_eq(b"abcdef012X", b"abcdef0123"));
        assert!(!constant_time_eq(b"abcdef0123", b"abcdef01234"));
        assert!(!constant_time_eq(b"", b"a"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn mismatch_propagates_persist_error_and_keeps_memory_lock() -> Res<()> {
        let nonce = random_hex_16()?;
        let dir = std::env::temp_dir().join(format!("gy-m6-ro-test-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let pins_path = dir.join("trust_pins.json");
        let mut store = TrustStore::load_or_init(pins_path)?;
        store.set_pin("peer-ro", "spki-real-0123", TrustState::Trusted)?;

        let mut perms = fs::metadata(&dir)?.permissions();
        perms.set_mode(0o555);
        fs::set_permissions(&dir, perms)?;

        let first = store.authorize("peer-ro", "spki-rogue-9999");
        let second = store.authorize("peer-ro", "spki-real-0123");

        let mut restore = fs::metadata(&dir)?.permissions();
        restore.set_mode(0o700);
        fs::set_permissions(&dir, restore)?;

        let temps: Vec<_> = fs::read_dir(&dir)?
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(".trust_pins.tmp."))
            .collect();
        let _ = fs::remove_dir_all(&dir);

        assert!(matches!(first, Err(TrustAuthError::MismatchPersistFailed { .. })));
        assert_eq!(second, Err(TrustAuthError::Mismatch));
        assert!(temps.is_empty());
        Ok(())
    }
}
