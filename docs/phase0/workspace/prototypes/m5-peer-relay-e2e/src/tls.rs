// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! Mutual TLS 1.3 RFC 7250 Ed25519 RPK helpers (no X.509 certificates).

use std::{fs, path::Path, sync::Arc};

use ring::{rand::SystemRandom, signature::Ed25519KeyPair};
use rustls::{
    ClientConfig, DigitallySignedStruct, DistinguishedName, ServerConfig, SignatureScheme,
    client::{
        AlwaysResolvesClientRawPublicKeys,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer, UnixTime},
    server::{
        AlwaysResolvesServerRawPublicKeys,
        danger::{ClientCertVerified, ClientCertVerifier},
    },
    sign::CertifiedKey,
};

pub type DynErr = Box<dyn std::error::Error + Send + Sync>;
pub type Res<T> = std::result::Result<T, DynErr>;

fn is_ed25519_spki(bytes: &[u8]) -> bool {
    bytes.len() == 44
        && bytes.starts_with(&[
            0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
        ])
}

#[derive(Debug)]
struct PinnedRpk {
    expected_spki: Vec<u8>,
}

impl PinnedRpk {
    fn check(
        &self,
        key: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
    ) -> std::result::Result<(), rustls::Error> {
        if !chain.is_empty() || key.as_ref() != self.expected_spki || !is_ed25519_spki(key.as_ref())
        {
            return Err(rustls::Error::General("RPK_PIN_MISMATCH".into()));
        }
        Ok(())
    }

    fn verify_sig(
        &self,
        message: &[u8],
        key: &CertificateDer<'_>,
        sig: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        if sig.scheme != SignatureScheme::ED25519 {
            return Err(rustls::Error::General("only Ed25519 permitted".into()));
        }
        rustls::crypto::verify_tls13_signature_with_raw_key(
            message,
            &SubjectPublicKeyInfoDer::from(key.as_ref()),
            sig,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }
}

impl ServerCertVerifier for PinnedRpk {
    fn verify_server_cert(
        &self,
        key: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        self.check(key, chain)?;
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.2 disabled".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        key: &CertificateDer<'_>,
        sig: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        self.verify_sig(message, key, sig)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

impl ClientCertVerifier for PinnedRpk {
    fn client_auth_mandatory(&self) -> bool {
        true
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        key: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> std::result::Result<ClientCertVerified, rustls::Error> {
        self.check(key, chain)?;
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.2 disabled".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        key: &CertificateDer<'_>,
        sig: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        self.verify_sig(message, key, sig)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

pub fn generate_keypair_files(key_path: &Path, spki_path: &Path) -> Res<()> {
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
        .map_err(|_| "Ed25519 key generation failed")?;
    let key = rustls::crypto::ring::sign::any_eddsa_type(&PrivatePkcs8KeyDer::from(pkcs8.as_ref()))?;
    let spki = key
        .public_key()
        .ok_or("missing Ed25519 SPKI")?
        .as_ref()
        .to_vec();
    if !is_ed25519_spki(&spki) {
        return Err("unexpected Ed25519 SPKI length".into());
    }
    fs::write(key_path, pkcs8.as_ref())?;
    fs::write(spki_path, &spki)?;
    Ok(())
}

fn load_identity(key_path: &Path) -> Res<Arc<CertifiedKey>> {
    let pkcs8_bytes = fs::read(key_path)?;
    let key =
        rustls::crypto::ring::sign::any_eddsa_type(&PrivatePkcs8KeyDer::from(pkcs8_bytes))?;
    let spki = key
        .public_key()
        .ok_or("missing Ed25519 SPKI")?
        .as_ref()
        .to_vec();
    if !is_ed25519_spki(&spki) {
        return Err("unexpected Ed25519 SPKI length".into());
    }
    Ok(Arc::new(CertifiedKey::new(
        vec![CertificateDer::from(spki)],
        key,
    )))
}

fn load_pin(spki_path: &Path) -> Res<Vec<u8>> {
    let spki = fs::read(spki_path)?;
    if !is_ed25519_spki(&spki) {
        return Err("invalid peer Ed25519 SPKI pin".into());
    }
    Ok(spki)
}

pub fn build_client_config(key_path: &Path, peer_spki_path: &Path) -> Res<Arc<ClientConfig>> {
    let identity = load_identity(key_path)?;
    let pin = load_pin(peer_spki_path)?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedRpk { expected_spki: pin }))
        .with_client_cert_resolver(Arc::new(AlwaysResolvesClientRawPublicKeys::new(identity)));
    cfg.resumption = rustls::client::Resumption::disabled();
    cfg.enable_early_data = false;
    cfg.alpn_protocols = vec![b"gy-p0-m5-relay".to_vec()];
    Ok(Arc::new(cfg))
}

pub fn build_server_config(key_path: &Path, peer_spki_path: &Path) -> Res<Arc<ServerConfig>> {
    let identity = load_identity(key_path)?;
    let pin = load_pin(peer_spki_path)?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(Arc::new(PinnedRpk { expected_spki: pin }))
        .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(identity)));
    cfg.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
    cfg.send_tls13_tickets = 0;
    cfg.max_early_data_size = 0;
    cfg.alpn_protocols = vec![b"gy-p0-m5-relay".to_vec()];
    Ok(Arc::new(cfg))
}
