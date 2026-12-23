// SPDX-License-Identifier: MIT OR Apache-2.0
//! 外层 WSS 传输层 TLS 1.3 加载器（仅用已缓存的 `rustls` + `tokio-rustls` + `base64`，无 `rustls-pemfile`）。
//!
//! 明确边界：本模块仅用于可选 `WSS` 外层传输终结；内层端到端 `TLS 1.3 RFC 7250 RPK`
//! 密文始终原样盲转发，服务端从不持有端点身份私钥、从不终止内层 TLS。

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio_rustls::TlsAcceptor;

use crate::error::ServerError;

/// 证书文件读取上限（`256 KiB`）。
const MAX_CERT_FILE_BYTES: u64 = 256 * 1024;
/// 私钥文件读取上限（`64 KiB`）。
const MAX_KEY_FILE_BYTES: u64 = 64 * 1024;
/// `PEM` 证书起止标签。
const CERT_PEM_BEGIN: &str = "-----BEGIN CERTIFICATE-----";
const CERT_PEM_END: &str = "-----END CERTIFICATE-----";
/// `PEM` PKCS#8 私钥起止标签。
const KEY_PEM_BEGIN: &str = "-----BEGIN PRIVATE KEY-----";
const KEY_PEM_END: &str = "-----END PRIVATE KEY-----";

/// 从 DER 或 PEM 文件加载外层 `WSS` 所需的 `TlsAcceptor`（显式 `ring` provider + `TLS 1.3`）。
pub fn load_tls_acceptor(cert_path: &Path, key_path: &Path) -> Result<TlsAcceptor, ServerError> {
    let cert_bytes = read_bounded(cert_path, MAX_CERT_FILE_BYTES, "tls cert")?;
    let key_bytes = read_bounded(key_path, MAX_KEY_FILE_BYTES, "tls key")?;

    let certs_der = parse_certs(&cert_bytes)?;
    let key_der = parse_pkcs8_key(&key_bytes)?;
    build_tls_acceptor_from_der(certs_der, key_der)
}

/// 从原始 `DER` 字节构建外层 `WSS` `TlsAcceptor`（显式 `ring` provider + 仅 `TLS 1.3`）。
///
/// 绝不调用 `CryptoProvider::install_default()`，避免污染宿主进程全局状态。
pub fn build_tls_acceptor_from_der(
    certs_der: Vec<Vec<u8>>,
    pkcs8_key_der: Vec<u8>,
) -> Result<TlsAcceptor, ServerError> {
    if certs_der.is_empty() {
        return Err(ServerError::Tls("certificate chain is empty".into()));
    }
    let cert_chain: Vec<CertificateDer<'static>> =
        certs_der.into_iter().map(CertificateDer::from).collect();
    let private_key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8_key_der));
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let server_cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| ServerError::Tls("rustls rejected TLS 1.3 version".into()))?
        .with_no_client_auth()
        .with_single_cert(cert_chain, private_key)
        .map_err(|_| ServerError::Tls("certificate and private key mismatch or invalid".into()))?;
    Ok(TlsAcceptor::from(Arc::new(server_cfg)))
}

fn read_bounded(path: &Path, max_bytes: u64, label: &str) -> Result<Vec<u8>, ServerError> {
    let file = File::open(path)?;
    let mut bytes = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut bytes)?;
    if bytes.is_empty() {
        return Err(ServerError::Tls(format!("{label} file is empty")));
    }
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(ServerError::Tls(format!("{label} file exceeds size limit")));
    }
    Ok(bytes)
}

fn parse_certs(raw: &[u8]) -> Result<Vec<Vec<u8>>, ServerError> {
    if raw.starts_with(b"-----BEGIN ") {
        let text = std::str::from_utf8(raw)
            .map_err(|_| ServerError::Tls("cert pem is not valid utf-8".into()))?;
        decode_pem_blocks(text, CERT_PEM_BEGIN, CERT_PEM_END, true)
    } else {
        Ok(vec![raw.to_vec()])
    }
}

fn parse_pkcs8_key(raw: &[u8]) -> Result<Vec<u8>, ServerError> {
    if raw.starts_with(b"-----BEGIN ") {
        let text = std::str::from_utf8(raw)
            .map_err(|_| ServerError::Tls("key pem is not valid utf-8".into()))?;
        let mut blocks = decode_pem_blocks(text, KEY_PEM_BEGIN, KEY_PEM_END, false)?;
        blocks
            .pop()
            .ok_or_else(|| ServerError::Tls("missing PKCS#8 PRIVATE KEY PEM block".into()))
    } else {
        Ok(raw.to_vec())
    }
}

fn decode_pem_blocks(
    text: &str,
    begin: &str,
    end: &str,
    allow_multiple: bool,
) -> Result<Vec<Vec<u8>>, ServerError> {
    let mut blocks = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed != begin {
            return Err(ServerError::Tls("unexpected PEM header label".into()));
        }
        if !allow_multiple && !blocks.is_empty() {
            return Err(ServerError::Tls(
                "multiple PEM private keys are not allowed".into(),
            ));
        }
        let mut body = String::new();
        let mut saw_end = false;
        for inner in lines.by_ref() {
            let inner = inner.trim();
            if inner == end {
                saw_end = true;
                break;
            }
            if inner.is_empty()
                || !inner
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
            {
                return Err(ServerError::Tls(
                    "malformed base64 line in PEM block".into(),
                ));
            }
            body.push_str(inner);
        }
        if !saw_end || body.is_empty() {
            return Err(ServerError::Tls("unterminated or empty PEM block".into()));
        }
        let der = BASE64
            .decode(body.as_bytes())
            .map_err(|_| ServerError::Tls("invalid base64 payload in PEM block".into()))?;
        blocks.push(der);
    }
    if blocks.is_empty() {
        return Err(ServerError::Tls("no PEM blocks found".into()));
    }
    Ok(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pem_and_der_decoding_reject_bad_inputs() {
        let der = vec![1u8, 2, 3, 4, 5];
        let b64 = BASE64.encode(&der);
        let pem = format!("{KEY_PEM_BEGIN}\r\n{b64}\r\n{KEY_PEM_END}\r\n");
        assert_eq!(parse_pkcs8_key(pem.as_bytes()).unwrap(), der);
        assert_eq!(parse_pkcs8_key(&der).unwrap(), der);

        let bad_label =
            format!("-----BEGIN RSA PRIVATE KEY-----\n{b64}\n-----END RSA PRIVATE KEY-----\n");
        assert!(parse_pkcs8_key(bad_label.as_bytes()).is_err());

        let trailing = format!("{KEY_PEM_BEGIN}\n{b64}\n{KEY_PEM_END}\njunk\n");
        assert!(parse_pkcs8_key(trailing.as_bytes()).is_err());

        let multi_cert = format!(
            "{CERT_PEM_BEGIN}\n{b64}\n{CERT_PEM_END}\n{CERT_PEM_BEGIN}\n{b64}\n{CERT_PEM_END}\n"
        );
        assert_eq!(parse_certs(multi_cert.as_bytes()).unwrap().len(), 2);
    }
}
