// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! Strict four-state trust_pins.json store (fail-closed) isolated from history WAL.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub type DynErr = Box<dyn std::error::Error + Send + Sync>;
pub type Res<T> = std::result::Result<T, DynErr>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrustState {
    Untrusted,
    Pending,
    Trusted,
    Revoked,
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

/// Single-writer atomic replace for internal state file `trust_pins.json` (mode 0o600).
/// User received files always use `fs-atomic::publish_once` (no-replace); metadata state
/// replaces via temp file + sync_all + rename + dir sync_all.
fn write_pins_atomic(path: &Path, schema: &PinFileSchema) -> Res<()> {
    let parent = path.parent().ok_or("trust_pins missing parent")?;
    fs::create_dir_all(parent)?;
    let data = serde_json::to_vec_pretty(schema)?;
    let tmp = parent.join(format!(".trust_pins.tmp.{}", std::process::id()));
    if tmp.exists() {
        let _ = fs::remove_file(&tmp);
    }
    let mut file = File::create_new(&tmp)?;
    let mut perms = file.metadata()?.permissions();
    perms.set_mode(0o600);
    file.set_permissions(perms)?;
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
}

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

    pub fn authorize(&mut self, peer_id: &str, presented_spki_hex: &str) -> std::result::Result<(), &'static str> {
        if self.corrupted {
            return Err("TrustPinsCorrupted");
        }
        let Some(entry) = self.schema.pins.get_mut(peer_id) else {
            return Err("TrustRequired:Untrusted");
        };
        if entry.mismatch_locked {
            return Err("TrustMismatch");
        }
        match entry.state {
            TrustState::Untrusted => Err("TrustRequired:Untrusted"),
            TrustState::Pending => Err("TrustRequired:Pending"),
            TrustState::Revoked => Err("TrustRequired:Revoked"),
            TrustState::Trusted => {
                if entry.spki_hex != presented_spki_hex {
                    entry.mismatch_locked = true;
                    let _ = write_pins_atomic(&self.path, &self.schema);
                    return Err("TrustMismatch");
                }
                Ok(())
            }
        }
    }

    pub fn pin_count(&self) -> usize {
        self.schema.pins.len()
    }
}
