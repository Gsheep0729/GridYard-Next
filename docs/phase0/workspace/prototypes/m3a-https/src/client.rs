// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]

use p0_m3a_https::{CUT_BYTES, FULL_BYTES, Ready, Result, arguments, hex, invalid, payload, read_json, required};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned, pki_types::ServerName};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{io::{self, Read, Write}, net::TcpStream, path::Path, sync::Arc, time::Duration};

fn main() -> Result<()> {
    let args = arguments()?;
    let ready: Ready = read_json(Path::new(&required(&args, "--ready")?))?;
    let cut = match required(&args, "--mode")?.as_str() {
        "full" => false,
        "cut" => true,
        _ => return Err(invalid("expected full or cut")),
    };
    if !ready.address.ip().is_loopback() { return Err(invalid("loopback only")); }
    let der = std::fs::read(ready.certificate)?;
    let pin = required(&args, "--fingerprint")?;
    if hex(&Sha256::digest(&der)) != pin { return Err(invalid("DER mismatch")); }
    let mut roots = RootCertStore::empty();
    roots.add(der.into())?;
    let config = ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()?.with_root_certificates(roots).with_no_client_auth();
    let mut tls = ClientConnection::new(Arc::new(config), ServerName::IpAddress(ready.address.ip().into()))?;
    let timeout = Duration::from_secs(30);
    let mut tcp = TcpStream::connect_timeout(&ready.address, timeout)?;
    tcp.set_read_timeout(Some(timeout))?;
    tcp.set_write_timeout(Some(timeout))?;
    while tls.is_handshaking() { tls.complete_io(&mut tcp)?; }
    let leaf = tls.peer_certificates().and_then(|chain| chain.first()).ok_or_else(|| invalid("no leaf"))?;
    if hex(&Sha256::digest(leaf)) != pin { return Err(invalid("peer DER mismatch")); }
    let mut stream = StreamOwned::new(tls, tcp);
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let token = input.trim();
    if token.len() != 64 || !token.bytes().all(|v| v.is_ascii_hexdigit()) { return Err(invalid("invalid token")); }
    let host = ready.address;
    write!(stream, "POST /upload HTTP/1.1\r\nHost: {host}\r\nOrigin: https://{host}\r\nAuthorization: Bearer {token}\r\nContent-Length: {FULL_BYTES}\r\nConnection: close\r\n\r\n")?;
    let bytes = if cut { CUT_BYTES } else { FULL_BYTES };
    let mut remaining = bytes;
    let block = payload();
    let mut hash = Sha256::new();
    while remaining > 0 {
        let n = remaining.min(block.len() as u64) as usize;
        stream.write_all(&block[..n])?;
        hash.update(&block[..n]);
        remaining -= n as u64;
    }
    stream.flush()?;
    let sha256 = hex(&hash.finalize());
    if cut {
        // 检查器先观测到真实半文件和打开的 fd，再下令断开 TCP。
        println!("{}", json!({"bytes":bytes,"sha256":sha256}));
        io::stdout().flush()?;
        let mut command = String::new();
        io::stdin().read_line(&mut command)?;
        if command != "disconnect\n" { return Err(invalid("missing disconnect command")); }
        stream.sock.shutdown(std::net::Shutdown::Both)?;
    } else {
        let mut response = String::new();
        stream.take(8192).read_to_string(&mut response)?;
        let (head, body) = response.split_once("\r\n\r\n").ok_or_else(|| invalid("missing HTTP response"))?;
        if !head.starts_with("HTTP/1.1 200 ") { return Err(invalid("upload rejected")); }
        let receipt: serde_json::Value = serde_json::from_str(body)?;
        if receipt["sha256"] != sha256 || receipt["bytes"] != bytes { return Err(invalid("digest mismatch")); }
        println!("{}", json!({"bytes":bytes,"sha256":sha256,"server":receipt}));
    }
    Ok(())
}
