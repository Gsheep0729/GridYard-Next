// SPDX-License-Identifier: MIT OR Apache-2.0
//! 本项专用 RFC 7250 握手探针；不生成或接受 X.509 证书。
use std::{io, pin::Pin, sync::{Arc, OnceLock, atomic::{AtomicU64, Ordering}}, task::{Context, Poll}, time::Duration};
use ring::{rand::SystemRandom, signature::Ed25519KeyPair};
use rustls::{ClientConfig, ServerConfig, SignatureScheme, DigitallySignedStruct, DistinguishedName,
    client::{AlwaysResolvesClientRawPublicKeys, danger::{ServerCertVerifier, ServerCertVerified, HandshakeSignatureValid}},
    server::{AlwaysResolvesServerRawPublicKeys, danger::{ClientCertVerifier, ClientCertVerified}},
    pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer, UnixTime},
    sign::CertifiedKey};
use serde_json::{Value, json};
use tokio::{io::{AsyncRead, AsyncWrite, AsyncReadExt, AsyncWriteExt, ReadBuf}, net::{TcpListener, TcpStream}, time::timeout};
use tokio_rustls::{TlsAcceptor, TlsConnector};
use crate::{Error, Result, require};

#[derive(Default, Debug)]
struct Observations { pins: AtomicU64, signatures: AtomicU64, rejected: AtomicU64 }
impl Observations {
    fn json(&self) -> Value {
        json!({"pin_verified": self.pins.load(Ordering::Relaxed),
            "ed25519_signature_verified": self.signatures.load(Ordering::Relaxed),
            "pin_rejected": self.rejected.load(Ordering::Relaxed)})
    }
}

#[derive(Debug)]
struct Pinned { spki: Vec<u8>, seen: Arc<Observations> }
impl Pinned {
    fn check(&self, key: &CertificateDer<'_>, chain: &[CertificateDer<'_>]) -> std::result::Result<(), rustls::Error> {
        if !chain.is_empty() || key.as_ref() != self.spki || !ed25519_spki(key.as_ref()) {
            self.seen.rejected.fetch_add(1, Ordering::Relaxed);
            return Err(rustls::Error::General("RPK_PIN_MISMATCH".into()));
        }
        self.seen.pins.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    fn signature(&self, message: &[u8], key: &CertificateDer<'_>, sig: &DigitallySignedStruct)
        -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        if sig.scheme != SignatureScheme::ED25519 {
            return Err(rustls::Error::General("only Ed25519 permitted".into()));
        }
        let proof = rustls::crypto::verify_tls13_signature_with_raw_key(message,
            &SubjectPublicKeyInfoDer::from(key.as_ref()), sig,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms)?;
        self.seen.signatures.fetch_add(1, Ordering::Relaxed);
        Ok(proof)
    }
}
impl ServerCertVerifier for Pinned {
    fn verify_server_cert(&self, key: &CertificateDer<'_>, chain: &[CertificateDer<'_>],
        _: &ServerName<'_>, _: &[u8], _: UnixTime) -> std::result::Result<ServerCertVerified, rustls::Error> {
        self.check(key, chain)?;
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct)
        -> std::result::Result<HandshakeSignatureValid, rustls::Error> { Err(rustls::Error::General("TLS 1.2 disabled".into())) }
    fn verify_tls13_signature(&self, m: &[u8], k: &CertificateDer<'_>, s: &DigitallySignedStruct)
        -> std::result::Result<HandshakeSignatureValid, rustls::Error> { self.signature(m, k, s) }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> { vec![SignatureScheme::ED25519] }
    fn requires_raw_public_keys(&self) -> bool { true }
}
impl ClientCertVerifier for Pinned {
    fn client_auth_mandatory(&self) -> bool { true }
    fn root_hint_subjects(&self) -> &[DistinguishedName] { &[] }
    fn verify_client_cert(&self, key: &CertificateDer<'_>, chain: &[CertificateDer<'_>], _: UnixTime)
        -> std::result::Result<ClientCertVerified, rustls::Error> {
        self.check(key, chain)?;
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct)
        -> std::result::Result<HandshakeSignatureValid, rustls::Error> { Err(rustls::Error::General("TLS 1.2 disabled".into())) }
    fn verify_tls13_signature(&self, m: &[u8], k: &CertificateDer<'_>, s: &DigitallySignedStruct)
        -> std::result::Result<HandshakeSignatureValid, rustls::Error> { self.signature(m, k, s) }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> { vec![SignatureScheme::ED25519] }
    fn requires_raw_public_keys(&self) -> bool { true }
}
fn ed25519_spki(bytes: &[u8]) -> bool {
    bytes.len() == 44 && bytes.starts_with(&[0x30,0x2a,0x30,0x05,0x06,0x03,0x2b,0x65,0x70,0x03,0x21,0x00])
}
struct Identity { key: Arc<CertifiedKey>, spki: Vec<u8> }
fn identity() -> Result<Identity> {
    // 私钥只驻留内存；不把 PKCS#8、密钥日志或任何秘密写入收据。
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
        .map_err(|_| "OS Ed25519 key generation failed")?;
    let key = rustls::crypto::ring::sign::any_eddsa_type(&PrivatePkcs8KeyDer::from(pkcs8.as_ref()))?;
    let spki = key.public_key().ok_or("Ed25519 signing key lacks SPKI")?.as_ref().to_vec();
    require(ed25519_spki(&spki), "unexpected Ed25519 SPKI encoding")?;
    Ok(Identity { key: Arc::new(CertifiedKey::new(vec![CertificateDer::from(spki.clone())], key)), spki })
}
fn configs(server: &Identity, client: &Identity, server_pin: Vec<u8>, client_pin: Vec<u8>)
    -> Result<(Arc<ClientConfig>, Arc<ServerConfig>, Arc<Observations>, Arc<Observations>)> {
    let client_seen = Arc::new(Observations::default());
    let server_seen = Arc::new(Observations::default());
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    // dangerous 是 rustls 自定义 verifier 的 API 名；这里逐字固定 SPKI 并验证 CertificateVerify，绝非 skip verifier。
    let mut cc = ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?.dangerous()
        .with_custom_certificate_verifier(Arc::new(Pinned { spki: server_pin, seen: client_seen.clone() }))
        .with_client_cert_resolver(Arc::new(AlwaysResolvesClientRawPublicKeys::new(client.key.clone())));
    cc.resumption = rustls::client::Resumption::disabled();
    cc.enable_early_data = false;
    cc.alpn_protocols = vec![b"p0-m1-yamux".to_vec()];
    let mut sc = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(Arc::new(Pinned { spki: client_pin, seen: server_seen.clone() }))
        .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(server.key.clone())));
    sc.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
    sc.send_tls13_tickets = 0;
    sc.max_early_data_size = 0;
    sc.alpn_protocols = cc.alpn_protocols.clone();
    Ok((Arc::new(cc), Arc::new(sc), client_seen, server_seen))
}

/// 只捕获首个明文 TLS record 的 ClientHello；成功后热路径不再分配/加锁。不记录秘密。
pub struct HelloTap { tcp: TcpStream, first: Vec<u8>, pub hello: Arc<OnceLock<Vec<u8>>> }
impl AsyncRead for HelloTap {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let result = Pin::new(&mut self.tcp).poll_read(cx, buf);
        if self.hello.get().is_none() && matches!(result, Poll::Ready(Ok(()))) {
            let added = &buf.filled()[before..];
            let room = 16_389usize.saturating_sub(self.first.len());
            self.first.extend_from_slice(&added[..added.len().min(room)]);
            if self.first.len() >= 5 {
                let len = 5 + u16::from_be_bytes([self.first[3], self.first[4]]) as usize;
                if self.first.len() >= len || self.first.len() == 16_389 {
                    let mut record = std::mem::take(&mut self.first);
                    record.truncate(len);
                    let _ = self.hello.set(record);
                }
            }
        }
        result
    }
}
impl AsyncWrite for HelloTap {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, b: &[u8]) -> Poll<io::Result<usize>> { Pin::new(&mut self.tcp).poll_write(cx,b) }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> { Pin::new(&mut self.tcp).poll_flush(cx) }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> { Pin::new(&mut self.tcp).poll_shutdown(cx) }
}
pub type Client = tokio_rustls::client::TlsStream<TcpStream>;
pub type Server = tokio_rustls::server::TlsStream<HelloTap>;
async fn sockets() -> Result<(TcpStream, HelloTap, [crate::CloseSocket;2])> {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
    let addr = listener.local_addr()?;
    let (c,s) = tokio::join!(TcpStream::connect(addr), listener.accept());
    let c = c?;
    let (s, _) = s?;
    c.set_nodelay(true)?;
    s.set_nodelay(true)?;
    // safe 标准库句柄复制仅供确定性 shutdown；无 FFI/unsafe，不更改 nonblocking。
    let (c,s) = (c.into_std()?,s.into_std()?);
    let close = [crate::CloseSocket(Arc::new(c.try_clone()?)),crate::CloseSocket(Arc::new(s.try_clone()?))];
    Ok((TcpStream::from_std(c)?, HelloTap { tcp: TcpStream::from_std(s)?, first: Vec::new(), hello: Arc::new(OnceLock::new()) },close))
}

fn take<'a>(b: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let value = b.get(..n).ok_or("truncated ClientHello")?;
    *b = b.get(n..).ok_or("ClientHello cursor out of range")?;
    Ok(value)
}
fn number(b: &mut &[u8], n: usize) -> Result<usize> {
    Ok(take(b,n)?.iter().fold(0usize, |a,x| (a<<8) | usize::from(*x)))
}
fn certificate_types(record: &[u8]) -> Result<Value> {
    let mut b = record;
    require(number(&mut b,1)? == 22, "first TLS record is not handshake")?;
    take(&mut b,2)?;
    let n = number(&mut b,2)?;
    b = take(&mut b,n)?;
    require(number(&mut b,1)? == 1, "first handshake is not ClientHello")?;
    let n = number(&mut b,3)?;
    b = take(&mut b,n)?;
    take(&mut b,34)?;
    for width in [1,2,1] { let n = number(&mut b,width)?; take(&mut b,n)?; }
    let n = number(&mut b,2)?;
    b = take(&mut b,n)?;
    let (mut client,mut server) = (None,None);
    while !b.is_empty() {
        let typ = number(&mut b,2)?;
        let n = number(&mut b,2)?;
        let payload = take(&mut b,n)?;
        if typ == 19 { client = Some(payload.to_vec()); }
        if typ == 20 { server = Some(payload.to_vec()); }
    }
    require(client.as_deref() == Some(&[1,2][..]) && server.as_deref() == Some(&[1,2][..]),
        "ClientHello did not offer exclusively RFC7250 RawPublicKey in both directions")?;
    Ok(json!({"client_certificate_type_extension_19":client,"server_certificate_type_extension_20":server,
        "list_length":1,"offered_type":2,"offered_name":"RawPublicKey"}))
}

async fn negative(server: &Identity, client: &Identity, rogue: &Identity, wrong_server: bool) -> Result<Value> {
    let (cc,sc,cs,ss) = configs(server,client,
        if wrong_server { rogue.spki.clone() } else { server.spki.clone() },
        if wrong_server { client.spki.clone() } else { rogue.spki.clone() })?;
    let (c,s,close) = sockets().await?;
    // 两侧 join! 而非 try_join!：拒绝一端后也驱动另一端读到 alert 并回收它的 socket。
    let run = async {
        tokio::join!(async {
            match TlsConnector::from(cc).connect(ServerName::try_from("localhost")?,c).await {
                Err(e) => Ok::<Value,Error>(json!({"local_handshake":"rejected","error":e.to_string(),"attempted_application_bytes":0})),
                Ok(mut tls) => {
                    let marker = b"M1 forbidden application marker";
                    let outcome = tls.write_all(marker).await.and(tls.flush().await);
                    Ok(json!({"local_handshake":"complete","attempted_application_bytes":marker.len(),
                        "marker_write":format!("{outcome:?}")}))
                }
            }
        }, async {
            match TlsAcceptor::from(sc).accept(s).await {
                Err(e) => Ok::<Value,Error>(json!({"local_handshake":"rejected","error":e.to_string(),"application_bytes_received":0})),
                Ok(mut tls) => {
                    let mut marker = [0u8;64];
                    let n = timeout(Duration::from_millis(250),tls.read(&mut marker)).await??;
                    Ok(json!({"local_handshake":"complete","application_bytes_received":n}))
                }
            }
        })
    };
    // 持有 handshake future，超时先 shutdown 再销毁；本函数不 spawn，不复用半握手。
    tokio::pin!(run);
    let outcome = tokio::select! {
        result = &mut run => Ok::<_,Error>(result),
        _ = tokio::time::sleep(Duration::from_secs(5)) => Err("negative handshake exceeded 5s".into()),
    };
    for socket in &close { socket.shutdown()?; }
    let (c,s) = outcome?;
    let (c,s) = (c?,s?);
    let rejecting = if wrong_server { &cs } else { &ss };
    require(rejecting.rejected.load(Ordering::Relaxed) == 1 && s["application_bytes_received"] == 0,
        "wrong pin was not rejected before server application dispatch")?;
    let evidence = json!({"event":"negative_tls","case":if wrong_server {"wrong_server_pin"}else{"wrong_client_pin"},
        "client":c,"server":s,"client_verifier":cs.json(),"server_verifier":ss.json(),
        "tls_early_data_enabled":false,"resumption_enabled":false});
    println!("{evidence}");
    Ok(evidence)
}

pub async fn prepare() -> Result<(Client,Server,[crate::CloseSocket;2],Value)> {
    let server = identity()?;
    let client = identity()?;
    let rogue = identity()?;
    let n1 = negative(&server,&client,&rogue,true).await?;
    let n2 = negative(&server,&client,&rogue,false).await?;
    let (cc,sc,cs,ss) = configs(&server,&client,server.spki.clone(),client.spki.clone())?;
    let (c,s,close) = sockets().await?;
    let name = ServerName::try_from("localhost")?;
    let connector = TlsConnector::from(cc);
    let acceptor = TlsAcceptor::from(sc);
    let handshake = async { tokio::join!(connector.connect(name,c),acceptor.accept(s)) };
    tokio::pin!(handshake);
    let (c,s) = tokio::select! {
        result = &mut handshake => result,
        _ = tokio::time::sleep(Duration::from_secs(5)) => {
            for socket in &close { socket.shutdown()?; }
            return Err("positive handshake exceeded 5s".into());
        }
    };
    let (c,s) = match (c,s) {
        (Ok(c),Ok(s)) => (c,s),
        (Err(e),_) | (_,Err(e)) => {
            for socket in &close { socket.shutdown()?; }
            return Err(e.into());
        }
    };
    let (cr,sr) = (c.get_ref().1,s.get_ref().1);
    require(cr.protocol_version() == Some(rustls::ProtocolVersion::TLSv1_3)
        && sr.protocol_version() == Some(rustls::ProtocolVersion::TLSv1_3),"TLS1.3 required")?;
    for (actual,pin) in [(cr.peer_certificates(),&server.spki),(sr.peer_certificates(),&client.spki)] {
        let actual = actual.ok_or("mutual RPK missing")?;
        require(actual.len()==1 && actual[0].as_ref()==pin && ed25519_spki(actual[0].as_ref()),"peer is not pinned raw Ed25519 SPKI")?;
    }
    require(cs.signatures.load(Ordering::Relaxed)==1 && ss.signatures.load(Ordering::Relaxed)==1,
        "mutual CertificateVerify signatures missing")?;
    let hello = certificate_types(s.get_ref().0.hello.get().ok_or("no captured ClientHello")?)?;
    let report = json!({"event":"positive_tls","protocol":format!("{:?}",cr.protocol_version()),
        "cipher_suite":format!("{:?}",cr.negotiated_cipher_suite()),"alpn":"p0-m1-yamux",
        "client_hello_wire":hello,"resolvers_only_raw_public_keys":true,"verifiers_require_raw_public_keys":true,
        "server_peer_spki_hex":crate::hex(&client.spki),"client_peer_spki_hex":crate::hex(&server.spki),
        "peer_spki_bytes":44,"x509_used":false,"client_verifier":cs.json(),"server_verifier":ss.json(),
        "negative_connections":[n1,n2]});
    println!("{report}");
    Ok((c,s,close,report))
}
