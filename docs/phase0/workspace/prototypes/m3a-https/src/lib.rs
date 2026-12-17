// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]

use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs::OpenOptions, io, io::Write, net::SocketAddr, path::{Path, PathBuf}};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;
pub const FULL_BYTES: u64 = 3_000_000_000;
pub const CUT_BYTES: u64 = 1_500_000_000;
pub const ACK: &str = "I_ACKNOWLEDGE_NO_ENCRYPTION_AND_NO_SECURE_CONTEXT";

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ready {
    pub pid: u32,
    pub address: SocketAddr,
    pub origin: String,
    pub host: String,
    pub fingerprint_sha256_der: String,
    pub certificate: PathBuf,
    pub uploads: PathBuf,
    pub secrets: PathBuf,
    pub http_enabled: bool,
    pub http_address: Option<SocketAddr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tasks: Option<usize>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Secrets {
    pub pin: String,
    pub token: String,
    pub generation: u64,
}

pub fn invalid(message: &str) -> Error {
    io::Error::other(message).into()
}

pub fn arguments() -> Result<BTreeMap<String, String>> {
    let mut args = std::env::args().skip(1);
    let mut parsed = BTreeMap::new();
    while let Some(key) = args.next() {
        if !key.starts_with("--") { return Err(invalid("expected --key value")); }
        let value = args.next().ok_or_else(|| invalid("missing argument value"))?;
        if parsed.insert(key, value).is_some() { return Err(invalid("duplicate argument")); }
    }
    Ok(parsed)
}

pub fn required(args: &BTreeMap<String, String>, key: &str) -> Result<String> {
    args.get(key).cloned().ok_or_else(|| invalid("required argument missing"))
}

// 只接受隔离树中的全新目录；绝不清理或复用其他轮次。
pub fn private_new_dir(path: &Path) -> Result<()> {
    // 原型从仓库根目录启动，不依赖构建机或编译时路径。
    let root = std::env::current_dir()?.join("target/phase0").canonicalize()?;
    if !path.is_absolute() { return Err(invalid("work directory must be absolute")); }
    let parent = path.parent().ok_or_else(|| invalid("missing parent"))?.canonicalize()?;
    if !parent.starts_with(&root) { return Err(invalid("work directory outside target/phase0")); }
    std::fs::create_dir(path)?;
    #[cfg(unix)]
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if !meta.is_file() || meta.file_type().is_symlink() { return Err(invalid("private file is not regular")); }
    }
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(path)?;
    #[cfg(unix)]
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

pub fn json_private<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    write_private(path, &serde_json::to_vec(value)?)
}

pub fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    if std::fs::metadata(path)?.len() > 65_536 { return Err(invalid("control file too large")); }
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    out
}

pub fn random_hex() -> Result<String> {
    let mut bytes = [0u8; 32];
    SystemRandom::new().fill(&mut bytes).map_err(|_| invalid("OS entropy unavailable"))?;
    Ok(hex(&bytes))
}

pub fn new_secrets(generation: u64) -> Result<Secrets> {
    let random = SystemRandom::new();
    // 拒绝采样避免六位十进制 PIN 的模偏差。
    let value = loop {
        let mut bytes = [0u8; 4];
        random.fill(&mut bytes).map_err(|_| invalid("OS entropy unavailable"))?;
        let value = u32::from_le_bytes(bytes);
        if value < 4_294_000_000 { break value % 1_000_000; }
    };
    Ok(Secrets { pin: format!("{value:06}"), token: random_hex()?, generation })
}

pub fn constant_eq(a: &str, b: &str) -> bool {
    let mut diff = a.len() ^ b.len();
    for (left, right) in a.bytes().zip(b.bytes()) { diff |= usize::from(left ^ right); }
    diff == 0
}

// 固定 64KiB 重复模式；客户端逐块生成并增量摘要，不创建源载荷副本。
pub fn payload() -> Vec<u8> {
    (0..65_536u32).map(|i| ((i.wrapping_mul(31) ^ (i >> 7)) & 255) as u8).collect()
}
