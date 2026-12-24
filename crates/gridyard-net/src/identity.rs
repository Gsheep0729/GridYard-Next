// SPDX-License-Identifier: MIT OR Apache-2.0
//! 本机 `Ed25519` 身份（规格 `03` §10，一期私钥存储）。
//!
//! 私钥以 `PKCS#8 DER` 存于 `<app_data_dir>/identity.ed25519.key`（Unix `0600`）：不存在则由
//! `ring::rand::SystemRandom` 生成并以 `create_new(true)` **一次创建、永不替换**（它不在
//! `replace_owned_state_file` 白名单内，本 crate 亦不得调用该 API）；已存在则只读加载。
//! 读取失败一律报错，绝不静默重新生成（重新生成即意味着本机身份被替换）。
//!
//! `Debug` 输出不含任何密钥字节。

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;

use gridyard_proto::control::hello::peer_id_from_pubkey;
use ring::rand::SystemRandom;
use ring::signature::Ed25519KeyPair;
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::sign::CertifiedKey;

use crate::api::PeerId;
use crate::error::NetError;

/// 私钥文件名。
pub const IDENTITY_KEY_FILE: &str = "identity.ed25519.key";
/// `Ed25519` 公钥的 `SubjectPublicKeyInfo` 前缀（`12 B`），其后接 `32 B` 原始公钥。
pub const ED25519_SPKI_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];
/// `Ed25519 SPKI` 总长（`12 + 32`）。
pub const ED25519_SPKI_LEN: usize = 44;
/// 私钥文件可接受的最大字节数（`PKCS#8 v2 Ed25519` 为 `48 B`；留少量余量，防无界读取）。
const MAX_KEY_FILE_BYTES: u64 = 256;
/// Unix 私钥文件权限位。
#[cfg(unix)]
const KEY_FILE_MODE: u32 = 0o600;

/// 本机身份：`Ed25519` 签名密钥（供 `TLS RFC 7250 RPK` 使用）与原始公钥。
pub struct Identity {
    signing: Arc<CertifiedKey>,
    pubkey: [u8; 32],
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 只输出公钥指纹：密钥字节绝不进入 Debug / 日志。
        write!(f, "Identity(peer_id={})", peer_id_from_pubkey(&self.pubkey))
    }
}

impl Identity {
    /// 由 `PKCS#8 DER` 私钥构造；非 `Ed25519` 或 `SPKI` 编码异常一律拒绝。
    pub fn from_pkcs8(der: &[u8]) -> Result<Self, NetError> {
        let key = rustls::crypto::ring::sign::any_eddsa_type(&PrivatePkcs8KeyDer::from(der))
            .map_err(|_| NetError::violation("identity_key_not_ed25519"))?;
        let spki = key
            .public_key()
            .ok_or_else(|| NetError::violation("identity_key_has_no_public_key"))?
            .as_ref()
            .to_vec();
        if !is_ed25519_spki(&spki) {
            return Err(NetError::violation("identity_key_not_ed25519"));
        }
        let pubkey: [u8; 32] = spki[ED25519_SPKI_PREFIX.len()..]
            .try_into()
            .map_err(|_| NetError::violation("identity_spki_length"))?;
        let cert = CertificateDer::from(spki.clone());
        Ok(Self {
            signing: Arc::new(CertifiedKey::new(vec![cert], key)),
            pubkey,
        })
    }

    /// 加载 `<app_data_dir>/identity.ed25519.key`；不存在则生成并一次创建。
    ///
    /// 阻塞 I/O：调用方须在 `spawn_blocking` 中执行。返回的 `bool` 为「本次是否新建」。
    pub fn load_or_create(app_data_dir: &Path) -> Result<(Self, bool), NetError> {
        fs::create_dir_all(app_data_dir).map_err(|_| NetError::io("identity_dir_create_failed"))?;
        let path = app_data_dir.join(IDENTITY_KEY_FILE);
        match Self::load_from_path(&path) {
            Ok(identity) => Ok((identity, false)),
            Err(LoadOutcome::NotFound) => {
                let document = generate_pkcs8()?;
                if create_key_file_exclusively(app_data_dir, &path, document.as_ref())? {
                    let identity = Self::from_pkcs8(document.as_ref())?;
                    Ok((identity, true))
                } else {
                    // 另一进程已抢先创建：改为加载磁盘上的既有身份，绝不覆盖。
                    match Self::load_from_path(&path) {
                        Ok(identity) => Ok((identity, false)),
                        Err(LoadOutcome::NotFound) => Err(NetError::io("identity_key_stat_failed")),
                        Err(LoadOutcome::Error(err)) => Err(err),
                    }
                }
            }
            Err(LoadOutcome::Error(err)) => Err(err),
        }
    }

    fn load_from_path(path: &Path) -> Result<Self, LoadOutcome> {
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        if let Some(flags) = unix_open_flags() {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(flags);
        }
        let file = match options.open(path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Err(LoadOutcome::NotFound),
            #[cfg(unix)]
            Err(err) if is_eloop(&err) => {
                return Err(LoadOutcome::Error(NetError::violation(
                    "identity_key_symlink_rejected",
                )));
            }
            Err(_) => {
                return Err(LoadOutcome::Error(NetError::io("identity_key_open_failed")));
            }
        };
        Self::load_from_file(file).map_err(LoadOutcome::Error)
    }

    fn load_from_file(file: File) -> Result<Self, NetError> {
        use std::io::Read;
        let meta = file
            .metadata()
            .map_err(|_| NetError::io("identity_key_stat_failed"))?;
        if !meta.file_type().is_file() || meta.len() > MAX_KEY_FILE_BYTES {
            return Err(NetError::violation("identity_key_file_invalid"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o777 != KEY_FILE_MODE {
                return Err(NetError::violation("identity_key_permissions_invalid"));
            }
        }
        let mut der = Vec::with_capacity(MAX_KEY_FILE_BYTES as usize);
        file.take(MAX_KEY_FILE_BYTES + 1)
            .read_to_end(&mut der)
            .map_err(|_| NetError::io("identity_key_read_failed"))?;
        if der.len() as u64 > MAX_KEY_FILE_BYTES {
            return Err(NetError::violation("identity_key_file_invalid"));
        }
        Self::from_pkcs8(&der)
    }

    /// 原始 `Ed25519` 公钥（`32 B`）。
    #[must_use]
    pub const fn pubkey(&self) -> [u8; 32] {
        self.pubkey
    }

    /// `PeerId = BLAKE3(公钥 32 B)`。
    #[must_use]
    pub fn peer_id(&self) -> PeerId {
        peer_id_from_pubkey(&self.pubkey)
    }

    /// `TLS` 签名密钥（供 `AlwaysResolves{Server,Client}RawPublicKeys` 使用）。
    #[must_use]
    pub fn signing_key(&self) -> &Arc<CertifiedKey> {
        &self.signing
    }
}

fn generate_pkcs8() -> Result<Vec<u8>, NetError> {
    let rng = SystemRandom::new();
    Ed25519KeyPair::generate_pkcs8(&rng)
        .map(|document| document.as_ref().to_vec())
        .map_err(|_| NetError::io("identity_key_generation_failed"))
}

/// 是否为 `Ed25519` 的 `44 B SPKI`。
#[must_use]
pub fn is_ed25519_spki(bytes: &[u8]) -> bool {
    bytes.len() == ED25519_SPKI_LEN && bytes.starts_with(&ED25519_SPKI_PREFIX)
}

/// 由 `32 B` 原始公钥拼出 `44 B SPKI`。
#[must_use]
pub fn ed25519_spki(pubkey: &[u8; 32]) -> Vec<u8> {
    let mut spki = Vec::with_capacity(ED25519_SPKI_LEN);
    spki.extend_from_slice(&ED25519_SPKI_PREFIX);
    spki.extend_from_slice(pubkey);
    spki
}

/// 一次创建私钥文件：`create_new(true)` + `0600` + `sync_all` + 目录 `fsync`。
///
/// 返回 `false` 表示已有同名文件（并发首启时另一进程抢先创建），此时未写入任何字节。
fn create_key_file_exclusively(
    app_data_dir: &Path,
    path: &Path,
    der: &[u8],
) -> Result<bool, NetError> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(KEY_FILE_MODE);
    }
    let mut file = match options.open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
        Err(_) => return Err(NetError::io("identity_key_create_failed")),
    };
    let write_result = file.write_all(der).and_then(|()| file.sync_all());
    if write_result.is_err() {
        // 半写的私钥文件不可用：尽力删除本次新建的残留（它只可能是本次 create_new 的产物）。
        let _ = fs::remove_file(path);
        return Err(NetError::io("identity_key_write_failed"));
    }
    sync_dir(app_data_dir).map_err(|_| NetError::io("identity_dir_fsync_failed"))?;
    Ok(true)
}

enum LoadOutcome {
    NotFound,
    Error(NetError),
}

/// Unix 下拒绝跟随符号链接并防 FIFO 阻塞的 `O_NOFOLLOW | O_NONBLOCK` 标志（纯常量，避免引入 `libc` 依赖）。
#[cfg(unix)]
const fn unix_open_flags() -> Option<i32> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        #[cfg(any(target_arch = "aarch64", target_arch = "arm"))]
        {
            Some(0o100_000 | 0o4_000)
        }
        #[cfg(any(
            target_arch = "x86_64",
            target_arch = "x86",
            target_arch = "riscv64",
            target_arch = "loongarch64",
            target_arch = "s390x",
        ))]
        {
            Some(0o400_000 | 0o4_000)
        }
        #[cfg(not(any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "x86_64",
            target_arch = "x86",
            target_arch = "riscv64",
            target_arch = "loongarch64",
            target_arch = "s390x",
        )))]
        {
            None
        }
    }
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly",
    ))]
    {
        Some(0x0100 | 0x0004)
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly",
    )))]
    {
        None
    }
}

#[cfg(unix)]
fn is_eloop(err: &io::Error) -> bool {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    const ELOOP: i32 = 40;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    const ELOOP: i32 = 62;
    err.raw_os_error() == Some(ELOOP)
}

/// 目录耐久化同步：Unix 刷新目录句柄，Windows 遵循 `fs-atomic` 的有记录平台边界。
pub(crate) fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        let _ = dir;
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        let handle = File::open(dir)?;
        handle.sync_all()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let index = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "gridyard-net-unit-identity-{}-{tag}-{index}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn generate_then_load_keeps_the_same_identity() {
        let dir = temp_dir("roundtrip");
        let (first, created) = Identity::load_or_create(&dir).unwrap();
        assert!(created, "first start must create the key file");
        let (second, created_again) = Identity::load_or_create(&dir).unwrap();
        assert!(!created_again, "second start must load, never replace");
        assert_eq!(first.peer_id(), second.peer_id());
        assert_eq!(first.pubkey(), second.pubkey());
        let first_spki = ed25519_spki(&first.pubkey());
        let second_spki = ed25519_spki(&second.pubkey());
        assert_eq!(first_spki, second_spki);
        assert!(is_ed25519_spki(&first_spki));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn key_file_is_private_and_debug_hides_key_bytes() {
        let dir = temp_dir("mode");
        let (identity, _) = Identity::load_or_create(&dir).unwrap();
        let path = dir.join(IDENTITY_KEY_FILE);
        let mut bytes = Vec::new();
        fs::File::open(&path)
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        assert!(bytes.len() <= MAX_KEY_FILE_BYTES as usize);
        let debug = format!("{identity:?}");
        assert!(debug.starts_with("Identity(peer_id="));
        let mut hexish = String::new();
        for byte in &bytes {
            hexish.push_str(&format!("{byte:02x}"));
        }
        assert!(
            !debug.contains(&hexish[..16]),
            "Debug must not contain key bytes"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn existing_key_must_be_private_not_a_symlink_and_not_a_fifo() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("existing-security");
        let (_, _) = Identity::load_or_create(&dir).unwrap();
        let path = dir.join(IDENTITY_KEY_FILE);
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o644);
        fs::set_permissions(&path, permissions).unwrap();
        assert_eq!(
            Identity::load_or_create(&dir).unwrap_err().detail,
            "identity_key_permissions_invalid"
        );
        let target = dir.join("target.key");
        fs::rename(&path, &target).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        assert_eq!(
            Identity::load_or_create(&dir).unwrap_err().detail,
            "identity_key_symlink_rejected"
        );
        fs::remove_file(&path).unwrap();
        let status = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success(), "mkfifo must succeed in temp dir");
        assert_eq!(
            Identity::load_or_create(&dir).unwrap_err().detail,
            "identity_key_file_invalid"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_key_file_is_an_error_not_a_silent_replacement() {
        let dir = temp_dir("corrupt");
        let (_, _) = Identity::load_or_create(&dir).unwrap();
        let path = dir.join(IDENTITY_KEY_FILE);
        fs::write(&path, b"not a pkcs8 key at all").unwrap();
        assert!(Identity::load_or_create(&dir).is_err());
        // 破坏文件仍在：没有被静默重新生成。
        assert_eq!(fs::read(&path).unwrap(), b"not a pkcs8 key at all");
        let _ = fs::remove_dir_all(&dir);
    }
}
