// SPDX-License-Identifier: MIT OR Apache-2.0
//! `TransportStream`：已完成 `TLS 1.3` `RFC 7250` 双向 `RPK` 认证的连接抽象。
//!
//! 无论底层是 `T0` 直连的 `TCP`，还是经 `Tier 2` Peer Relay 盲转发的中继腿，`yamux` 与帧层都只面向
//! 本 trait：拿到对端原始 `Ed25519` 公钥（`32 B`）、`TLS Exporter` 与路径层级。
//!
//! 实现要点（`P0-M1` 实测路径，`docs/phase0/workspace/prototypes/m1-rpk-yamux/src/tls.rs`）：
//! `rustls 0.23` 以 `AlwaysResolvesServerRawPublicKeys` / `AlwaysResolvesClientRawPublicKeys` 发送
//! `RawPublicKey`，自定义 verifier `requires_raw_public_keys() == true` 并逐字比对 `44 B SPKI`
//! （`302a300506032b6570032100` ‖ `32 B` 公钥）且只接受 `ED25519` 的 `CertificateVerify`；
//! 不生成、不接受 `X.509`，禁用 resumption 与 early data，协议版本钉死 `TLS 1.3`。

use gridyard_proto::control::LinkTier;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::error::NetError;

/// `Ed25519` 原始公钥字节数。
pub const PUBLIC_KEY_LEN: usize = 32;
/// `TLS Exporter` 长度（`02` §3.3：`length = 32`）。
pub const EXPORTER_LEN: usize = 32;
/// SAS 派生所用 Exporter 标签（与 [`gridyard_proto::sas::SAS_EXPORTER_LABEL`] 一致）。
pub const SAS_EXPORTER_LABEL: &str = gridyard_proto::sas::SAS_EXPORTER_LABEL;

/// 已完成双向 `RPK` 认证的传输连接。
///
/// 对象安全地向上层提供 `tokio` 异步读写；`export_keying_material` 取 `TLS 1.3 Exporter`
/// （`02` §3.3，供 6 位 `SAS` 派生）。Exporter 属于会话秘密：实现不得写入日志或 `Debug` 输出。
pub trait TransportStream: AsyncRead + AsyncWrite + Unpin + Send + 'static {
    /// 对端原始 `Ed25519` 公钥（`32 B`，已由 `CertificateVerify` 证明持有）。
    fn peer_pubkey(&self) -> [u8; PUBLIC_KEY_LEN];

    /// 本机呈交的原始 `Ed25519` 公钥（`32 B`）。
    fn local_pubkey(&self) -> [u8; PUBLIC_KEY_LEN];

    /// 本连接的路径层级（直连为 `Tier0Direct`，经 Peer Relay 为 `Tier2PeerRelay`）。
    fn path_tier(&self) -> LinkTier;

    /// 导出 `TLS 1.3` keying material（`label = EXPORTER-GridYard-SAS`，`context = 空`）。
    fn export_keying_material(&self, output: &mut [u8]) -> Result<(), NetError>;

    /// 对端套接字地址的脱敏展示（仅用于诊断卡片，`peer:<前 8 位 hex>` 形式由上层生成）。
    fn remote_port(&self) -> Option<u16>;
}

// ---------------------------------------------------------------------------
// 实现：RFC 7250 RawPublicKey 双向认证（rustls 0.23，ring 0.17 provider）。
// ---------------------------------------------------------------------------

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};

use gridyard_proto::error_code::ErrorCode;
use ring::rand::SystemRandom;
use ring::signature::Ed25519KeyPair;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{AlwaysResolvesClientRawPublicKeys, Resumption};
use rustls::pki_types::{CertificateDer, ServerName, SubjectPublicKeyInfoDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::server::{AlwaysResolvesServerRawPublicKeys, NoServerSessionStorage};
use rustls::{
    ClientConfig, DigitallySignedStruct, DistinguishedName, ServerConfig, SignatureScheme,
};
use tokio::io::ReadBuf;
use tokio_rustls::{TlsAcceptor, TlsConnector, TlsStream as TokioTlsStream};

use crate::identity::{ED25519_SPKI_PREFIX, ed25519_spki, is_ed25519_spki};

/// 客户端钉扎比对失败的内部标识（只进脱敏日志）。
const PIN_MISMATCH: &str = "rpk_pin_mismatch";
/// 对端呈交的不是 `Ed25519 RPK` 的内部标识。
const NOT_ED25519_RPK: &str = "rpk_not_ed25519";
/// 握手期间拒绝 `TLS 1.2` 签名验证的内部标识。
const TLS12_DISABLED: &str = "tls12_disabled";
/// `RPK` 签名验证算法表（`ring` provider；进程内只构造一次）。
static SIGNATURE_ALGORITHMS: std::sync::OnceLock<rustls::crypto::WebPkiSupportedAlgorithms> =
    std::sync::OnceLock::new();

fn signature_algorithms() -> &'static rustls::crypto::WebPkiSupportedAlgorithms {
    SIGNATURE_ALGORITHMS
        .get_or_init(|| rustls::crypto::ring::default_provider().signature_verification_algorithms)
}

/// 握手观测计数（供测试与审计断言；不含任何密钥材料）。
#[derive(Debug, Default)]
pub struct TlsObservations {
    /// 通过结构校验并完成钉扎比对的次数。
    pub rpk_checks: AtomicU64,
    /// 钉扎比对被拒的次数。
    pub pin_rejected: AtomicU64,
    /// 已验证的 `CertificateVerify(ED25519)` 次数。
    pub signatures_verified: AtomicU64,
    /// 钉扎比对通过（未配置钉扎时等于 [`Self::rpk_checks`]）。
    pub pins_matched: AtomicU64,
}

/// 使用钉死 `ring` 版本提供的常数时间比较，避免自写比较循环被误审为密码学原语。
#[allow(
    deprecated,
    reason = "DEC-022 固定使用 ring::constant_time::verify_slices_are_equal"
)]
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    ring::constant_time::verify_slices_are_equal(a, b).is_ok()
}

/// `RFC 7250` 校验器：只接受 `Ed25519` `RawPublicKey`，客户端可带钉扎公钥。
struct RpkVerifier {
    pin: Option<Vec<u8>>,
    seen: Arc<TlsObservations>,
}

impl std::fmt::Debug for RpkVerifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 不输出钉扎公钥字节，只输出是否配置了钉扎。
        f.debug_struct("RpkVerifier")
            .field("pinned", &self.pin.is_some())
            .finish()
    }
}

impl RpkVerifier {
    /// 静态错误（错误文本为固定字面量，绝不携带对端密钥字节）。
    fn reject(&self, reason: &'static str) -> rustls::Error {
        self.seen.pin_rejected.fetch_add(1, Ordering::Relaxed);
        rustls::Error::General(reason.to_owned())
    }

    fn check(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
    ) -> Result<(), rustls::Error> {
        if !intermediates.is_empty() {
            return Err(self.reject("rpk_chain_not_empty"));
        }
        let spki = end_entity.as_ref();
        if !is_ed25519_spki(spki) {
            return Err(self.reject(NOT_ED25519_RPK));
        }
        self.seen.rpk_checks.fetch_add(1, Ordering::Relaxed);
        if let Some(pin) = &self.pin
            && !constant_time_eq(spki, pin)
        {
            return Err(self.reject(PIN_MISMATCH));
        }
        self.seen.pins_matched.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn signature(
        &self,
        message: &[u8],
        key: &CertificateDer<'_>,
        sig: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        if sig.scheme != SignatureScheme::ED25519 {
            return Err(self.reject("only_ed25519_permitted"));
        }
        let proof = rustls::crypto::verify_tls13_signature_with_raw_key(
            message,
            &SubjectPublicKeyInfoDer::from(key.as_ref()),
            sig,
            signature_algorithms(),
        )?;
        self.seen
            .signatures_verified
            .fetch_add(1, Ordering::Relaxed);
        Ok(proof)
    }
}

impl ServerCertVerifier for RpkVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        self.check(end_entity, intermediates)?;
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General(TLS12_DISABLED.to_owned()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

impl ClientCertVerifier for RpkVerifier {
    fn client_auth_mandatory(&self) -> bool {
        true
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        self.check(end_entity, intermediates)?;
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General(TLS12_DISABLED.to_owned()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

/// 一次性测试身份（私钥只驻留内存；供无落盘场景的握手探针与集成测试对端使用）。
///
/// 返回 `(签名密钥, 原始公钥 32 B)`。
pub fn ephemeral_identity()
-> Result<(Arc<rustls::sign::CertifiedKey>, [u8; PUBLIC_KEY_LEN]), NetError> {
    let rng = SystemRandom::new();
    let document = Ed25519KeyPair::generate_pkcs8(&rng)
        .map_err(|_| NetError::io("ephemeral_key_generation_failed"))?;
    let key = rustls::crypto::ring::sign::any_eddsa_type(
        &rustls::pki_types::PrivatePkcs8KeyDer::from(document.as_ref()),
    )
    .map_err(|_| NetError::violation("ephemeral_key_not_ed25519"))?;
    let spki = key
        .public_key()
        .ok_or_else(|| NetError::violation("ephemeral_key_has_no_public_key"))?
        .as_ref()
        .to_vec();
    if !is_ed25519_spki(&spki) {
        return Err(NetError::violation("ephemeral_key_not_ed25519"));
    }
    let pubkey: [u8; PUBLIC_KEY_LEN] = spki[ED25519_SPKI_PREFIX.len()..]
        .try_into()
        .map_err(|_| NetError::violation("ephemeral_spki_length"))?;
    let certified = Arc::new(rustls::sign::CertifiedKey::new(
        vec![CertificateDer::from(spki)],
        key,
    ));
    Ok((certified, pubkey))
}

/// 客户端 `TLS` 配置：`TLS 1.3` + `ring` provider + `RFC 7250 RPK` 双向认证，禁 resumption 与 early data。
///
/// `pin` 为已知的对端钉扎公钥（`32 B`）：握手期逐字比对 `44 B SPKI`，不符即拒，零业务字节。
/// 返回 `(配置, 观测计数)`。本函数绝不调用 `CryptoProvider::install_default()`（进程级全局）。
pub fn client_config(
    signing: &Arc<rustls::sign::CertifiedKey>,
    pin: Option<&[u8; PUBLIC_KEY_LEN]>,
) -> Result<(Arc<ClientConfig>, Arc<TlsObservations>), NetError> {
    let seen = Arc::new(TlsObservations::default());
    // `dangerous` 是 rustls 自定义 verifier 的 API 名：这里逐字固定 Ed25519 RPK 并验证
    // CertificateVerify，绝非 skip verifier。
    let mut config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|_| NetError::io("tls_client_config_failed"))?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(RpkVerifier {
                pin: pin.map(ed25519_spki),
                seen: Arc::clone(&seen),
            }))
            .with_client_cert_resolver(Arc::new(AlwaysResolvesClientRawPublicKeys::new(
                Arc::clone(signing),
            )));
    config.resumption = Resumption::disabled();
    config.enable_early_data = false;
    Ok((Arc::new(config), seen))
}

/// 服务端 `TLS` 配置：强制客户端 `RPK` + `CertificateVerify(ED25519)`，禁 resumption、会话票据与 early data。
///
/// 返回 `(配置, 观测计数)`。本函数绝不调用 `CryptoProvider::install_default()`（进程级全局）。
pub fn server_config(
    signing: &Arc<rustls::sign::CertifiedKey>,
) -> Result<(Arc<ServerConfig>, Arc<TlsObservations>), NetError> {
    let seen = Arc::new(TlsObservations::default());
    let mut config =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|_| NetError::io("tls_server_config_failed"))?
            .with_client_cert_verifier(Arc::new(RpkVerifier {
                pin: None,
                seen: Arc::clone(&seen),
            }))
            .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(
                Arc::clone(signing),
            )));
    config.session_storage = Arc::new(NoServerSessionStorage {});
    config.send_tls13_tickets = 0;
    config.max_early_data_size = 0;
    Ok((Arc::new(config), seen))
}

/// 由 `rustls` 错误映射为脱敏 `NetError`（只保留类别字面量，不透出底层文本）。
fn tls_error(error: &rustls::Error) -> NetError {
    use rustls::Error as E;
    let (code, detail): (ErrorCode, &'static str) = match error {
        E::AlertReceived(alert) => match alert {
            rustls::AlertDescription::BadCertificate
            | rustls::AlertDescription::CertificateUnknown
            | rustls::AlertDescription::CertificateExpired
            | rustls::AlertDescription::CertificateRevoked
            | rustls::AlertDescription::UnknownCA
            | rustls::AlertDescription::BadCertificateStatusResponse
            | rustls::AlertDescription::UnsupportedCertificate => {
                (ErrorCode::TrustMismatch, "tls_peer_rejected_rpk")
            }
            rustls::AlertDescription::HandshakeFailure => {
                (ErrorCode::IoError, "tls_handshake_failure")
            }
            rustls::AlertDescription::ProtocolVersion => {
                (ErrorCode::UnsupportedVersion, "tls_version_rejected")
            }
            _ => (ErrorCode::IoError, "tls_alert"),
        },
        E::InvalidCertificate(_) => (ErrorCode::TrustMismatch, "tls_peer_certificate_invalid"),
        E::PeerMisbehaved(_) | E::PeerIncompatible(_) => {
            (ErrorCode::ProtocolViolation, "tls_peer_misbehaved")
        }
        E::General(message) if message == PIN_MISMATCH => {
            (ErrorCode::TrustMismatch, "tls_rpk_pin_mismatch")
        }
        E::General(message) if message == NOT_ED25519_RPK => {
            (ErrorCode::TrustMismatch, "tls_peer_not_ed25519_rpk")
        }
        E::General(_) => (ErrorCode::IoError, "tls_general"),
        _ => (ErrorCode::IoError, "tls_error"),
    };
    NetError::new(code, detail)
}

/// `tokio-rustls` 以 `io::Error` 包装 `rustls::Error`：还原内层类别后脱敏映射。
fn tls_io_error(error: &std::io::Error) -> NetError {
    match error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>())
    {
        Some(inner) => tls_error(inner),
        None => NetError::io(match error.kind() {
            std::io::ErrorKind::UnexpectedEof => "tls_handshake_eof",
            std::io::ErrorKind::TimedOut => "tls_handshake_timeout",
            _ => "tls_handshake_io",
        }),
    }
}

/// 已完成双向 `RPK` 认证的 `TLS 1.3` 连接（`T0` 直连或 `T2` 中继腿之上的 `TCP`）。
///
/// Exporter 在握手完成时一次性导出并驻留内存（会话秘密）：`Debug` 输出恒为 `[REDACTED]`。
pub struct RpkStream<S> {
    inner: TokioTlsStream<S>,
    peer_pubkey: [u8; PUBLIC_KEY_LEN],
    local_pubkey: [u8; PUBLIC_KEY_LEN],
    path_tier: LinkTier,
    exporter: [u8; EXPORTER_LEN],
    remote_port: Option<u16>,
}

impl RpkStream<tokio::net::TcpStream> {
    pub(crate) fn peer_addr(&self) -> Option<std::net::SocketAddr> {
        self.inner.get_ref().0.peer_addr().ok()
    }
}

impl<S> std::fmt::Debug for RpkStream<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RpkStream")
            .field("path_tier", &self.path_tier)
            .field("exporter", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

impl<S> RpkStream<S> {
    fn finish(
        inner: TokioTlsStream<S>,
        local_pubkey: [u8; PUBLIC_KEY_LEN],
        path_tier: LinkTier,
        remote_port: Option<u16>,
    ) -> Result<Self, NetError> {
        let (peer_certs, exported) = match &inner {
            TokioTlsStream::Client(stream) => {
                let conn = &stream.get_ref().1;
                (
                    conn.peer_certificates(),
                    conn.export_keying_material(
                        [0u8; EXPORTER_LEN],
                        SAS_EXPORTER_LABEL.as_bytes(),
                        None,
                    ),
                )
            }
            TokioTlsStream::Server(stream) => {
                let conn = &stream.get_ref().1;
                (
                    conn.peer_certificates(),
                    conn.export_keying_material(
                        [0u8; EXPORTER_LEN],
                        SAS_EXPORTER_LABEL.as_bytes(),
                        None,
                    ),
                )
            }
        };
        let peer_cert = peer_certs.ok_or_else(|| NetError::violation("tls_peer_rpk_missing"))?;
        let [cert] = peer_cert else {
            return Err(NetError::violation("tls_peer_rpk_not_unique"));
        };
        let spki = cert.as_ref();
        if !is_ed25519_spki(spki) {
            return Err(NetError::violation("tls_peer_not_ed25519_rpk"));
        }
        let peer_pubkey: [u8; PUBLIC_KEY_LEN] = spki[ED25519_SPKI_PREFIX.len()..]
            .try_into()
            .map_err(|_| NetError::violation("tls_peer_spki_length"))?;
        let exporter: [u8; EXPORTER_LEN] =
            exported.map_err(|_| NetError::violation("tls_exporter_failed"))?;
        Ok(Self {
            inner,
            peer_pubkey,
            local_pubkey,
            path_tier,
            exporter,
            remote_port,
        })
    }
}

/// 客户端握手：`pin` 为已知对端钉扎公钥（握手期逐字比对）。
///
/// `server_name` 仅填占位（`RPK` 模式下自定义 verifier 不使用主机名）。
pub async fn connect<S>(
    io: S,
    signing: &Arc<rustls::sign::CertifiedKey>,
    local_pubkey: [u8; PUBLIC_KEY_LEN],
    pin: Option<&[u8; PUBLIC_KEY_LEN]>,
    path_tier: LinkTier,
    remote_port: Option<u16>,
) -> Result<RpkStream<S>, NetError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (config, _seen) = client_config(signing, pin)?;
    let name = ServerName::try_from("gridyard")
        .map_err(|_| NetError::violation("tls_server_name_invalid"))?;
    let stream = TlsConnector::from(config)
        .connect(name, io)
        .await
        .map_err(|e| tls_io_error(&e))?;
    RpkStream::finish(stream.into(), local_pubkey, path_tier, remote_port)
}

/// 服务端握手：强制客户端呈交 `Ed25519 RPK` 并以 `ED25519` 完成 `CertificateVerify`。
pub async fn accept<S>(
    io: S,
    signing: &Arc<rustls::sign::CertifiedKey>,
    local_pubkey: [u8; PUBLIC_KEY_LEN],
    path_tier: LinkTier,
    remote_port: Option<u16>,
) -> Result<RpkStream<S>, NetError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (config, _seen) = server_config(signing)?;
    let stream = TlsAcceptor::from(config)
        .accept(io)
        .await
        .map_err(|e| tls_io_error(&e))?;
    RpkStream::finish(stream.into(), local_pubkey, path_tier, remote_port)
}

impl<S> AsyncRead for RpkStream<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<S> AsyncWrite for RpkStream<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

impl<S> TransportStream for RpkStream<S>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    fn peer_pubkey(&self) -> [u8; PUBLIC_KEY_LEN] {
        self.peer_pubkey
    }

    fn local_pubkey(&self) -> [u8; PUBLIC_KEY_LEN] {
        self.local_pubkey
    }

    fn path_tier(&self) -> LinkTier {
        self.path_tier
    }

    fn export_keying_material(&self, output: &mut [u8]) -> Result<(), NetError> {
        if output.len() != EXPORTER_LEN {
            return Err(NetError::violation("exporter_length_must_be_32"));
        }
        output.copy_from_slice(&self.exporter);
        Ok(())
    }

    fn remote_port(&self) -> Option<u16> {
        self.remote_port
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    #[tokio::test]
    async fn wrong_rpk_pin_fails_during_tls_before_application_stream() {
        let (server_signing, server_pubkey) = ephemeral_identity().unwrap();
        let (client_signing, client_pubkey) = ephemeral_identity().unwrap();
        let (client_io, server_io) = duplex(16 * 1024);
        let server = accept(
            server_io,
            &server_signing,
            server_pubkey,
            LinkTier::Tier0Direct,
            None,
        );
        let wrong_pin = [0xA5; PUBLIC_KEY_LEN];
        let client = connect(
            client_io,
            &client_signing,
            client_pubkey,
            Some(&wrong_pin),
            LinkTier::Tier0Direct,
            None,
        );
        let (client_result, server_result) = tokio::join!(client, server);
        assert_eq!(
            client_result.unwrap_err().code,
            ErrorCode::TrustMismatch,
            "the wrong RPK pin must be rejected before yamux/application bytes"
        );
        assert!(server_result.is_err());
    }

    #[tokio::test]
    async fn rpk_exporter_is_32_bytes_and_equal_on_both_tls_ends() {
        let (server_signing, server_pubkey) = ephemeral_identity().unwrap();
        let (client_signing, client_pubkey) = ephemeral_identity().unwrap();
        let (client_io, server_io) = duplex(16 * 1024);
        let server = accept(
            server_io,
            &server_signing,
            server_pubkey,
            LinkTier::Tier0Direct,
            None,
        );
        let client = connect(
            client_io,
            &client_signing,
            client_pubkey,
            Some(&server_pubkey),
            LinkTier::Tier0Direct,
            None,
        );
        let (client, server) = tokio::join!(client, server);
        let client = client.unwrap();
        let server = server.unwrap();
        let mut client_exporter = [0u8; EXPORTER_LEN];
        let mut server_exporter = [0u8; EXPORTER_LEN];
        client.export_keying_material(&mut client_exporter).unwrap();
        server.export_keying_material(&mut server_exporter).unwrap();
        assert_eq!(client_exporter, server_exporter);
        assert_eq!(client_exporter.len(), 32);
        assert_eq!(client.peer_pubkey(), server_pubkey);
        assert_eq!(server.peer_pubkey(), client_pubkey);
    }
}
