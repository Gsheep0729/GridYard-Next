// SPDX-License-Identifier: MIT OR Apache-2.0
//! 自签 `HTTPS` 证书与持久化私钥（规格 `04` §1.2；`03` §2 的 `web-portal/tls-key.pem`）。
//!
//! # 设计（与冻结规格的对应）
//!
//! - **私钥永不替换**：`<app_data_dir>/web-portal/tls-key.pem`（PKCS#8 `PEM` 外壳由本模块以
//!   `base64` 自行编解码，`rcgen` 的 `pem` feature 依赖未缓存的 `pem-rfc7468`）。不存在则以
//!   `create_new(true)` + `0600` + `sync_all` + 目录 `fsync` 独占创建；存在则加载。文件名不在
//!   `replace_owned_state_file()` 白名单内（`Oracle S5(c)` 要求拒绝），故本模块**绝不**调用该 API，
//!   也绝不 `rename`。既存文件权限宽于 `0600` 时收紧（只改权限位，不动内容）。
//! - **指纹 = 证书 DER 的 SHA-256**（64 位小写 hex）。
//! - **重启后指纹不变**：`ECDSA` 签名与序列号均随机，重签必然改变指纹；因此证书本身（公开信息，
//!   `base64` DER）连同其 `SAN` 清单与有效期一并记入 `secrets.json` 的 `certificate` 段，由该文件
//!   经 `replace_owned_state_file()` 原子替换。启动时若已存证书的 `SAN` 集合与当前一致、有效期仍
//!   覆盖（剩余 ≥ [`RESIGN_MARGIN_DAYS`] 天）且与私钥匹配，则原样复用。
//! - **地址变化重签**：`SAN` 集合变化时用**同一私钥**重签（新序列号、新签名），指纹变化，由
//!   Actor 广播 `PortalEvent::CertificateReSigned`，用户须重新核对指纹。
//! - **有效期**：`not_before = 今日 − 1 天`、`not_after = 今日 + 397 天`（≤ `398` 天，满足主流
//!   平台对人工信任证书的期限要求），均取 `UTC` 零点；剩余不足 [`RESIGN_MARGIN_DAYS`] 天时在下次
//!   启动或重签时换新。进程连续运行跨过有效期的情形不自动重签（见交接说明）。
//! - 签名算法固定 `ECDSA P-256 + SHA-256`；`rustls` 一律显式 `ring` provider，绝不调用
//!   `CryptoProvider::install_default()`。

#[cfg(unix)]
use std::fs::File;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use rcgen::{
    CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose,
    PKCS_ECDSA_P256_SHA256, SanType, SerialNumber,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::PortalError;
use crate::random::random_bytes;

/// 门户自有数据目录名（位于 `app_data_dir` 之下）。
pub const WEB_PORTAL_DIR: &str = "web-portal";
/// 持久化私钥文件名。
pub const TLS_KEY_FILE: &str = "tls-key.pem";
/// 私钥文件权限。
#[cfg(unix)]
pub(crate) const KEY_FILE_MODE: u32 = 0o600;
/// 门户目录权限。
#[cfg(unix)]
pub(crate) const WEB_PORTAL_DIR_MODE: u32 = 0o700;
/// 证书 `not_before` 回溯天数（容忍设备时钟偏差）。
pub const VALIDITY_BACK_DAYS: i32 = 1;
/// 证书 `not_after` 前瞻天数（`397`，满足 ≤ `398` 天的期限约束）。
pub const VALIDITY_FORWARD_DAYS: i32 = 397;
/// 剩余有效期少于该天数时在启动 / 重签环节换发新证书。
pub const RESIGN_MARGIN_DAYS: i32 = 30;
/// 证书主题通用名（仅展示用途）。
pub const CERT_COMMON_NAME: &str = "GridYard Local Portal";
/// 证书主题组织名。
pub const CERT_ORGANIZATION: &str = "GridYard";
/// `PEM` 每行 `base64` 字符数。
const PEM_LINE_CHARS: usize = 64;
const PEM_BEGIN: &str = "-----BEGIN PRIVATE KEY-----";
const PEM_END: &str = "-----END PRIVATE KEY-----";

/// 门户 `TLS` 身份：私钥 `PKCS#8 DER` + 证书 `DER` + 指纹。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TlsIdentity {
    /// 私钥 `PKCS#8 DER`（永不落日志）。
    pub key_pkcs8_der: Vec<u8>,
    /// 证书 `DER`。
    pub cert_der: Vec<u8>,
    /// 证书 `DER` 的 `SHA-256`，64 位小写 hex。
    pub fingerprint_hex: String,
}

impl TlsIdentity {
    /// 指纹前 16 位 hex（分级核验输入之一）。
    #[must_use]
    pub fn first16(&self) -> &str {
        self.fingerprint_hex
            .get(..16)
            .unwrap_or(&self.fingerprint_hex)
    }

    /// 指纹后 16 位 hex（分级核验输入之二）。
    #[must_use]
    pub fn last16(&self) -> &str {
        let split = self.fingerprint_hex.len().saturating_sub(16);
        self.fingerprint_hex
            .get(split..)
            .unwrap_or(&self.fingerprint_hex)
    }

    /// 以本身份构造 `rustls` 服务端配置（显式 `ring` provider；`TLS 1.3` + `TLS 1.2`；仅 `http/1.1`）。
    pub(crate) fn server_config(&self) -> Result<Arc<rustls::ServerConfig>, PortalError> {
        server_config(&self.cert_der, &self.key_pkcs8_der)
    }
}

/// 记入 `secrets.json` 的证书描述（公开信息，非秘密）：用于重启后复用同一证书以保持指纹不变。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CertificateRecord {
    /// 证书 `DER` 的 `base64`。
    pub cert_der_base64: String,
    /// 证书 `DER` 的 `SHA-256`（64 位小写 hex）。
    pub fingerprint_hex: String,
    /// 签发时的 `SAN` 规范清单（排序后）。
    pub sans: Vec<String>,
    /// `not_before`（自 `1970-01-01` 起的天数，`UTC`）。
    pub not_before_day: i32,
    /// `not_after`（自 `1970-01-01` 起的天数，`UTC`）。
    pub not_after_day: i32,
}

impl CertificateRecord {
    /// 由 `DER` 与 `SAN` 清单计算指纹并构造记录。
    fn from_der(
        cert_der: &[u8],
        sans: Vec<String>,
        not_before_day: i32,
        not_after_day: i32,
    ) -> Self {
        Self {
            cert_der_base64: BASE64.encode(cert_der),
            fingerprint_hex: certificate_fingerprint_hex(cert_der),
            sans,
            not_before_day,
            not_after_day,
        }
    }

    /// 证书 `DER`（`base64` 损坏时返回 `None`）。
    #[must_use]
    pub(crate) fn cert_der(&self) -> Option<Vec<u8>> {
        BASE64.decode(self.cert_der_base64.as_bytes()).ok()
    }
}

/// 启动 / 重签产物：私钥 `DER` 与证书记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TlsMaterial {
    /// 私钥 `PKCS#8 DER`。
    pub key_pkcs8_der: Vec<u8>,
    /// 证书记录。
    pub record: CertificateRecord,
    /// 是否复用了既有证书（`true` 表示指纹与上次一致）。
    pub reused: bool,
}

impl TlsMaterial {
    /// 组装 [`TlsIdentity`]（`base64` 损坏视为内部不变量破坏）。
    pub(crate) fn identity(&self) -> Result<TlsIdentity, PortalError> {
        let cert_der = self
            .record
            .cert_der()
            .ok_or_else(|| PortalError::io("stored certificate is not valid base64"))?;
        Ok(TlsIdentity {
            key_pkcs8_der: self.key_pkcs8_der.clone(),
            cert_der,
            fingerprint_hex: self.record.fingerprint_hex.clone(),
        })
    }
}

/// 证书 `DER` 的 `SHA-256`（64 位小写 hex）。
#[must_use]
pub fn certificate_fingerprint_hex(cert_der: &[u8]) -> String {
    crate::random::hex_encode(&Sha256::digest(cert_der))
}

/// 规范 `SAN` 清单（排序）：全部 `LAN IP`（`IPv4` / `IPv6`）与 `<host>.local`（小写）。
#[must_use]
pub fn canonical_san_list(lan_addrs: &[IpAddr], host_local_name: Option<&str>) -> Vec<String> {
    let mut sans: Vec<String> = lan_addrs.iter().map(ToString::to_string).collect();
    if let Some(name) = host_local_name {
        sans.push(crate::config::canonical_local_name(name));
    }
    sans.sort();
    sans.dedup();
    sans
}

/// 确保 `app_data_dir` 为已存在目录并准备好 `web-portal` 子目录（`0700`），返回子目录路径。
///
/// `app_data_dir` 不存在或是文件、`web-portal` 是符号链接 / 非目录 → 拒绝（`fail-closed`）。
/// 已存在的 `web-portal` 目录权限宽于 `0700` 时收紧。
pub(crate) fn ensure_web_portal_dir(app_data_dir: &Path) -> Result<PathBuf, PortalError> {
    let root = fs::metadata(app_data_dir)
        .map_err(|_| PortalError::io("app data directory is not accessible"))?;
    if !root.is_dir() {
        return Err(PortalError::io("app data directory is not a directory"));
    }
    let dir = app_data_dir.join(WEB_PORTAL_DIR);
    match fs::symlink_metadata(&dir) {
        Ok(meta) => {
            if !meta.is_dir() || meta.file_type().is_symlink() {
                return Err(PortalError::io(
                    "web-portal path is not a regular directory",
                ));
            }
            tighten_dir_mode(&dir)?;
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let mut builder = fs::DirBuilder::new();
            // Never recreate the validated parent if it disappears before create().
            builder.recursive(false);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(WEB_PORTAL_DIR_MODE);
            }
            builder
                .create(&dir)
                .map_err(|_| PortalError::io("cannot create web-portal directory"))?;
            sync_dir(app_data_dir)?;
        }
        Err(_) => return Err(PortalError::io("web-portal directory is not accessible")),
    }
    Ok(dir)
}

/// 既有证书记录是否必须重签：`SAN` 清单变化、有效期未覆盖今日、剩余不足 [`RESIGN_MARGIN_DAYS`] 天，
/// 或无记录。
#[must_use]
pub fn should_resign(record: Option<&CertificateRecord>, desired_sans: &[String]) -> bool {
    let Some(record) = record else {
        return true;
    };
    let today = today_day();
    record.sans != desired_sans
        || record.not_before_day > today
        || today.saturating_add(RESIGN_MARGIN_DAYS) >= record.not_after_day
}

/// 加载或首次创建门户 `TLS` 身份。
///
/// `stored` 为上次运行记入 `secrets.json` 的证书描述。可复用条件：`SAN` 清单与当前一致、有效期覆盖
/// 今日且剩余 ≥ [`RESIGN_MARGIN_DAYS`] 天、`DER` 指纹与记录一致、与持久私钥匹配。
/// 任一不满足即用同一私钥重签（`reused == false`）。
pub(crate) fn load_or_create_identity(
    app_data_dir: &Path,
    stored: Option<&CertificateRecord>,
    lan_addrs: &[IpAddr],
    host_local_name: Option<&str>,
) -> Result<TlsMaterial, PortalError> {
    let dir = ensure_web_portal_dir(app_data_dir)?;
    let key_pkcs8_der = load_or_create_key(&dir)?;
    let sans = canonical_san_list(lan_addrs, host_local_name);
    if let Some(record) = stored
        && !should_resign(Some(record), &sans)
        && let Some(cert_der) = record.cert_der()
        && certificate_fingerprint_hex(&cert_der) == record.fingerprint_hex
        && server_config(&cert_der, &key_pkcs8_der).is_ok()
    {
        return Ok(TlsMaterial {
            key_pkcs8_der,
            record: record.clone(),
            reused: true,
        });
    }
    let record = sign_certificate(&key_pkcs8_der, lan_addrs, host_local_name)?;
    Ok(TlsMaterial {
        key_pkcs8_der,
        record,
        reused: false,
    })
}

/// 用既有私钥重签（地址变化 / `ChangePort` 之外的手动重签入口）。
pub(crate) fn resign(
    key_pkcs8_der: &[u8],
    lan_addrs: &[IpAddr],
    host_local_name: Option<&str>,
) -> Result<CertificateRecord, PortalError> {
    sign_certificate(key_pkcs8_der, lan_addrs, host_local_name)
}

/// 以 `ring` provider 构造服务端配置（`TLS 1.3` + `TLS 1.2`；证书与私钥不匹配即报错）。
pub(crate) fn server_config(
    cert_der: &[u8],
    key_pkcs8_der: &[u8],
) -> Result<Arc<rustls::ServerConfig>, PortalError> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
        .map_err(|_| PortalError::io("rustls rejected protocol versions"))?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(cert_der.to_vec())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_pkcs8_der.to_vec())),
        )
        .map_err(|_| PortalError::io("certificate and private key do not match"))?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

/// 自签证书：`SAN` = 全部 `LAN IP` + `<host>.local`，`KeyUsage = digitalSignature`、
/// `EKU = serverAuth`，有效期 `[今日 − 1 天, 今日 + 397 天]`，随机正序列号。
fn sign_certificate(
    key_pkcs8_der: &[u8],
    lan_addrs: &[IpAddr],
    host_local_name: Option<&str>,
) -> Result<CertificateRecord, PortalError> {
    let key_pair = load_key_pair(key_pkcs8_der)?;
    let mut subject_alt_names: Vec<SanType> =
        lan_addrs.iter().copied().map(SanType::IpAddress).collect();
    if let Some(name) = host_local_name {
        let dns = crate::config::canonical_local_name(name)
            .try_into()
            .map_err(|_| PortalError::io("host local name is not a valid DNS name"))?;
        subject_alt_names.push(SanType::DnsName(dns));
    }
    let today = today_day();
    let not_before_day = today.saturating_sub(VALIDITY_BACK_DAYS);
    let not_after_day = today.saturating_add(VALIDITY_FORWARD_DAYS);
    let (before_y, before_m, before_d) = civil_from_days(not_before_day);
    let (after_y, after_m, after_d) = civil_from_days(not_after_day);
    let invalid_date = || PortalError::io("certificate date is out of range");
    let before_m = u8::try_from(before_m).map_err(|_| invalid_date())?;
    let before_d = u8::try_from(before_d).map_err(|_| invalid_date())?;
    let after_m = u8::try_from(after_m).map_err(|_| invalid_date())?;
    let after_d = u8::try_from(after_d).map_err(|_| invalid_date())?;

    let mut params = CertificateParams::default();
    params.subject_alt_names = subject_alt_names;
    params.is_ca = IsCa::NoCa;
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params.not_before = rcgen::date_time_ymd(before_y, before_m, before_d);
    params.not_after = rcgen::date_time_ymd(after_y, after_m, after_d);
    params.serial_number = Some(SerialNumber::from_slice(&random_serial()?));
    params
        .distinguished_name
        .push(DnType::OrganizationName, CERT_ORGANIZATION);
    params
        .distinguished_name
        .push(DnType::CommonName, CERT_COMMON_NAME);

    let certificate = params
        .self_signed(&key_pair)
        .map_err(|_| PortalError::io("certificate signing failed"))?;
    let cert_der = certificate.der().to_vec();
    Ok(CertificateRecord::from_der(
        &cert_der,
        canonical_san_list(lan_addrs, host_local_name),
        not_before_day,
        not_after_day,
    ))
}

/// 读取持久私钥；不存在则生成（`ECDSA P-256`）并以 `create_new(true)` + `0600` + `fsync` 独占创建。
/// 既存文件解析失败即报错，**绝不替换**。
fn load_or_create_key(web_dir: &Path) -> Result<Vec<u8>, PortalError> {
    let path = web_dir.join(TLS_KEY_FILE);
    match fs::symlink_metadata(&path) {
        Ok(meta) => {
            if meta.is_file() && !meta.file_type().is_symlink() {
                tighten_key_mode(&path)?;
                let text = fs::read_to_string(&path)
                    .map_err(|_| PortalError::io("tls key is not readable"))?;
                let der = decode_pkcs8_pem(&text)?;
                load_key_pair(&der)?;
                return Ok(der);
            }
            return Err(PortalError::io("tls key path is not a regular file"));
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(PortalError::io("tls key is not accessible")),
    }

    let key_pair = KeyPair::generate().map_err(|_| PortalError::io("tls key generation failed"))?;
    let der = key_pair.serialize_der();
    // 若独占创建时被另一写入者抢先，fail-closed：不绕过前述普通文件/链接/权限检查去加载它。
    // 组合根先持单实例锁；异常竞争可由调用方重新启动，绝不覆盖或替换已出现的文件。
    create_key_file_exclusively(web_dir, &path, &der)?;
    Ok(der)
}

/// 独占创建私钥文件：`0600` → 写入 → `sync_all` → 目录 `fsync`；任一步失败删除本次半成品。
fn create_key_file_exclusively(web_dir: &Path, path: &Path, der: &[u8]) -> Result<(), PortalError> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(KEY_FILE_MODE);
    }
    let mut file = match options.open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(PortalError::io("tls key already exists"));
        }
        Err(_) => return Err(PortalError::io("cannot create tls key file")),
    };
    let written = file
        .write_all(encode_pkcs8_pem(der).as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    if written.is_err() {
        let _ = fs::remove_file(path);
        return Err(PortalError::io("cannot persist tls key"));
    }
    if let Err(err) = sync_dir(web_dir) {
        let _ = fs::remove_file(path);
        return Err(err);
    }
    Ok(())
}

fn load_key_pair(key_pkcs8_der: &[u8]) -> Result<KeyPair, PortalError> {
    let key = PrivatePkcs8KeyDer::from(key_pkcs8_der.to_vec());
    KeyPair::from_pkcs8_der_and_sign_algo(&key, &PKCS_ECDSA_P256_SHA256)
        .map_err(|_| PortalError::io("tls key is not a valid P-256 PKCS#8 key"))
}

#[cfg(unix)]
fn tighten_key_mode(path: &Path) -> Result<(), PortalError> {
    use std::os::unix::fs::PermissionsExt;
    let meta = fs::metadata(path).map_err(|_| PortalError::io("tls key is not readable"))?;
    if meta.permissions().mode() & 0o777 != KEY_FILE_MODE {
        let mut permissions = meta.permissions();
        permissions.set_mode(KEY_FILE_MODE);
        fs::set_permissions(path, permissions)
            .map_err(|_| PortalError::io("cannot tighten tls key mode"))?;
    }
    Ok(())
}

#[cfg(unix)]
fn tighten_dir_mode(dir: &Path) -> Result<(), PortalError> {
    use std::os::unix::fs::PermissionsExt;
    let meta =
        fs::metadata(dir).map_err(|_| PortalError::io("web-portal directory is not readable"))?;
    let mode = meta.permissions().mode() & 0o777;
    if mode != WEB_PORTAL_DIR_MODE {
        let mut permissions = meta.permissions();
        permissions.set_mode(WEB_PORTAL_DIR_MODE);
        fs::set_permissions(dir, permissions)
            .map_err(|_| PortalError::io("cannot tighten web-portal directory mode"))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn tighten_key_mode(_path: &Path) -> Result<(), PortalError> {
    Ok(())
}

#[cfg(not(unix))]
fn tighten_dir_mode(_dir: &Path) -> Result<(), PortalError> {
    Ok(())
}

/// 目录 `fsync`：Unix 打开目录并同步；Windows 保持与 fs-atomic 平台层一致的明确空操作。
#[cfg(unix)]
pub(crate) fn sync_dir(dir: &Path) -> Result<(), PortalError> {
    File::open(dir)
        .and_then(|dir| dir.sync_all())
        .map_err(|_| PortalError::io("directory fsync failed"))
}

#[cfg(not(unix))]
pub(crate) fn sync_dir(_dir: &Path) -> Result<(), PortalError> {
    Ok(())
}

/// `PKCS#8 DER → PEM`（`-----BEGIN PRIVATE KEY-----`，`base64` 每行 64 字符）。
#[must_use]
pub fn encode_pkcs8_pem(der: &[u8]) -> String {
    let encoded = BASE64.encode(der);
    let mut out = String::with_capacity(encoded.len() + encoded.len() / PEM_LINE_CHARS * 2 + 64);
    out.push_str(PEM_BEGIN);
    out.push('\n');
    for line in encoded.as_bytes().chunks(PEM_LINE_CHARS) {
        out.push_str(std::str::from_utf8(line).unwrap_or_default());
        out.push('\n');
    }
    out.push_str(PEM_END);
    out.push('\n');
    out
}

/// 严格解析本模块写出的 `PKCS#8 PEM` 外壳（不接受其他标签、额外头部或非法 `base64`）。
pub(crate) fn decode_pkcs8_pem(text: &str) -> Result<Vec<u8>, PortalError> {
    let malformed = || PortalError::io("tls key pem is malformed");
    let mut lines = text.lines();
    if lines.next() != Some(PEM_BEGIN) {
        return Err(malformed());
    }
    let mut body = String::new();
    let mut saw_end = false;
    for line in lines.by_ref() {
        if line == PEM_END {
            saw_end = true;
            break;
        }
        if line.len() > PEM_LINE_CHARS
            || line.is_empty()
            || !line
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=')
        {
            return Err(malformed());
        }
        body.push_str(line);
    }
    if !saw_end || lines.next().is_some() {
        return Err(malformed());
    }
    BASE64.decode(body.as_bytes()).map_err(|_| malformed())
}

fn random_serial() -> Result<[u8; 16], PortalError> {
    let mut serial = random_bytes::<16>()?;
    serial[0] &= 0x7f;
    if serial[0] == 0 {
        serial[0] = 1;
    }
    Ok(serial)
}

/// 今日（`UTC`）自 `1970-01-01` 起的天数。
fn today_day() -> i32 {
    i32::try_from(crate::clock::system_unix_ms() / 86_400_000).unwrap_or(i32::MAX)
}

/// 公历日期 → 自 `1970-01-01` 起的天数（Howard Hinnant `days_from_civil`）。
#[cfg(test)]
#[must_use]
pub fn days_from_civil(year: i32, month: i32, day: i32) -> i32 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// 自 `1970-01-01` 起的天数 → 公历日期（Howard Hinnant `civil_from_days`）。
#[must_use]
pub fn civil_from_days(days: i32) -> (i32, i32, i32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    fn ips() -> Vec<IpAddr> {
        vec![
            IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 20)),
            IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
        ]
    }

    #[test]
    fn first_run_creates_key_then_restart_reuses_certificate() {
        let dir = TempDir::new("tls-restart");
        let first = load_or_create_identity(dir.path(), None, &ips(), Some("Desk"))
            .expect("first identity");
        assert!(!first.reused);
        let key_path = dir.path().join(WEB_PORTAL_DIR).join(TLS_KEY_FILE);
        // On non-Unix platforms the helper reports no POSIX bits, not an ACL.
        #[cfg(not(unix))]
        assert_eq!(crate::testutil::mode_of(&key_path), 0);
        #[cfg(unix)]
        {
            assert_eq!(crate::testutil::mode_of(&key_path), KEY_FILE_MODE);
            assert_eq!(
                crate::testutil::mode_of(&dir.path().join(WEB_PORTAL_DIR)),
                WEB_PORTAL_DIR_MODE
            );
        }

        let second = load_or_create_identity(dir.path(), Some(&first.record), &ips(), Some("Desk"))
            .expect("second identity");
        assert!(second.reused);
        assert_eq!(second.record.fingerprint_hex, first.record.fingerprint_hex);
        assert_eq!(second.key_pkcs8_der, first.key_pkcs8_der);
        assert_eq!(
            fs::read(&key_path).expect("key file"),
            encode_pkcs8_pem(&first.key_pkcs8_der).as_bytes()
        );
    }

    #[test]
    fn address_change_resigns_with_same_private_key() {
        let dir = TempDir::new("tls-resign");
        let first =
            load_or_create_identity(dir.path(), None, &ips(), Some("Desk")).expect("identity");
        let changed: Vec<IpAddr> = vec![IpAddr::V4(std::net::Ipv4Addr::new(10, 0, 0, 5))];
        let second =
            load_or_create_identity(dir.path(), Some(&first.record), &changed, Some("Desk"))
                .expect("resigned");
        assert!(!second.reused);
        assert_eq!(second.key_pkcs8_der, first.key_pkcs8_der);
        assert_ne!(second.record.fingerprint_hex, first.record.fingerprint_hex);
        // 04 §1.2：必须包含 <host>.local，而非仅裸主机名。
        assert_eq!(
            second.record.sans,
            vec!["10.0.0.5".to_owned(), "desk.local".to_owned()]
        );
    }

    #[test]
    fn resign_command_keeps_key_and_changes_fingerprint() {
        let dir = TempDir::new("tls-resign-cmd");
        let first = load_or_create_identity(dir.path(), None, &ips(), None).expect("identity");
        let record = resign(&first.key_pkcs8_der, &ips(), Some("desk")).expect("resign");
        assert_ne!(record.fingerprint_hex, first.record.fingerprint_hex);
        let again = load_or_create_identity(dir.path(), Some(&record), &ips(), Some("desk"))
            .expect("reload");
        assert!(again.reused);
        assert_eq!(again.record.fingerprint_hex, record.fingerprint_hex);
    }

    #[test]
    fn sans_cover_all_lan_ips_and_host_local_name() {
        let dir = TempDir::new("tls-san");
        let material =
            load_or_create_identity(dir.path(), None, &ips(), Some("Desk")).expect("identity");
        // 清单按字符串排序、名称为 <host>.local（04 §1.2）；线上 SAN 另由真实 TLS 客户端验证。
        assert_eq!(
            material.record.sans,
            vec![
                "192.168.1.20".to_owned(),
                "::1".to_owned(),
                "desk.local".to_owned()
            ]
        );
        let config = material
            .identity()
            .expect("identity")
            .server_config()
            .expect("config");
        assert_eq!(config.alpn_protocols, vec![b"http/1.1".to_vec()]);
        let identity = material.identity().expect("identity");
        assert_eq!(identity.fingerprint_hex.len(), 64);
        assert_eq!(identity.first16().len(), 16);
        assert_eq!(identity.last16().len(), 16);
        assert_eq!(
            format!("{}{}", identity.first16(), identity.last16()).len(),
            32
        );
        assert_eq!(
            material.record.not_after_day - material.record.not_before_day,
            VALIDITY_FORWARD_DAYS + VALIDITY_BACK_DAYS
        );
    }

    #[test]
    fn mismatched_key_or_tampered_record_forces_resign() {
        let dir = TempDir::new("tls-mismatch");
        let first = load_or_create_identity(dir.path(), None, &ips(), None).expect("identity");
        // 篡改指纹：记录与 DER 不一致 → 不复用。
        let mut tampered = first.record.clone();
        tampered.fingerprint_hex.replace_range(
            0..1,
            if tampered.fingerprint_hex.starts_with('0') {
                "1"
            } else {
                "0"
            },
        );
        let second =
            load_or_create_identity(dir.path(), Some(&tampered), &ips(), None).expect("identity");
        assert!(!second.reused);
        assert_eq!(second.key_pkcs8_der, first.key_pkcs8_der);
        // 证书与另一把私钥不匹配 → server_config 拒绝。
        let other = load_or_create_identity(TempDir::new("tls-other").path(), None, &ips(), None)
            .expect("identity");
        let first_identity = first.identity().expect("identity");
        assert!(server_config(&first_identity.cert_der, &other.key_pkcs8_der).is_err());
    }

    #[test]
    fn existing_key_is_never_replaced_and_mode_is_tightened() {
        let dir = TempDir::new("tls-key-keep");
        let first = load_or_create_identity(dir.path(), None, &ips(), None).expect("identity");
        let key_path = dir.path().join(WEB_PORTAL_DIR).join(TLS_KEY_FILE);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut wide = fs::metadata(&key_path).expect("meta").permissions();
            wide.set_mode(0o644);
            fs::set_permissions(&key_path, wide).expect("chmod");
        }
        let second = load_or_create_identity(dir.path(), Some(&first.record), &ips(), None)
            .expect("identity");
        assert_eq!(second.key_pkcs8_der, first.key_pkcs8_der);
        #[cfg(unix)]
        assert_eq!(crate::testutil::mode_of(&key_path), KEY_FILE_MODE);
        // 损坏的私钥文件 → 报错且不被替换。
        fs::write(&key_path, b"not a pem").expect("corrupt");
        let error = load_or_create_identity(dir.path(), Some(&first.record), &ips(), None)
            .expect_err("corrupt key must fail");
        assert_eq!(error.code, gridyard_proto::ErrorCode::IoError);
        assert_eq!(fs::read(&key_path).expect("key"), b"not a pem");
    }

    #[test]
    fn pem_round_trip_is_strict() {
        let der = random_bytes::<96>().expect("random");
        let pem = encode_pkcs8_pem(&der);
        assert!(pem.starts_with(PEM_BEGIN));
        assert!(pem.ends_with(&format!("{PEM_END}\n")));
        assert!(pem.lines().count() >= 3);
        assert_eq!(decode_pkcs8_pem(&pem).expect("decode"), der);
        assert!(
            decode_pkcs8_pem("-----BEGIN RSA PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n")
                .is_err()
        );
        assert!(decode_pkcs8_pem(&format!("{PEM_BEGIN}\n****\n{PEM_END}\n")).is_err());
        assert!(decode_pkcs8_pem(&format!("{PEM_BEGIN}\nAAAA\n")).is_err());
        assert!(decode_pkcs8_pem(&format!("{PEM_BEGIN}\nAAAA\n{PEM_END}\ntrailing\n")).is_err());
    }

    #[test]
    fn civil_day_conversion_round_trips() {
        for days in [-20_000_i32, -1, 0, 1, 19_000, 20_000] {
            let (year, month, day) = civil_from_days(days);
            assert_eq!(days_from_civil(year, month, day), days);
        }
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(
            days_from_civil(2026, 12, 20) - days_from_civil(2026, 12, 20),
            0
        );
    }
}
