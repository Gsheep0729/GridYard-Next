// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! Phase 0 M5 prototype: 3-process Peer Relay E2E with mutual TLS 1.3 RFC 7250 RPK.

mod relay;
mod tls;

use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Write},
    net::Shutdown,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
    time::{Duration, Instant},
};

use ring::rand::{SecureRandom, SystemRandom};

use rustls::pki_types::ServerName;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
};
use tokio_rustls::{TlsAcceptor, TlsConnector};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::tls::Res;

const FRAME_DATA: u8 = 1;
const FRAME_CHAT: u8 = 2;
const FRAME_DONE: u8 = 3;
const FRAME_ERROR: u8 = 4;
const CHUNK: usize = 64 * 1024;
const SENTINEL: &[u8] = b"GRIDYARD_E2E_SECRET_SENTINEL_20261219";

async fn relay_handshake(relay_addr: &str, ticket_json: &str, claimed_role: &str) -> Res<TcpStream> {
    let mut tcp = TcpStream::connect(relay_addr).await?;
    tcp.set_nodelay(true)?;
    let ticket: Value = serde_json::from_str(ticket_json)?;
    let hello = json!({"ticket": ticket, "claimed_role": claimed_role});
    let mut line = serde_json::to_vec(&hello)?;
    line.push(b'\n');
    tcp.write_all(&line).await?;
    tcp.flush().await?;

    let mut reader = BufReader::new(&mut tcp);
    let mut resp_line = String::new();
    let n = tokio::time::timeout(Duration::from_secs(10), reader.read_line(&mut resp_line)).await??;
    if n == 0 {
        return Err("relay closed before RelayReady".into());
    }
    let resp: Value = serde_json::from_str(resp_line.trim())?;
    if resp.get("status").and_then(Value::as_str) != Some("RelayReady") {
        let code = resp
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("RelayRejected");
        return Err(code.to_string().into());
    }
    Ok(tcp)
}

async fn write_frame<W: AsyncWriteExt + Unpin>(writer: &mut W, kind: u8, payload: &[u8]) -> Res<()> {
    let mut hdr = [0u8; 5];
    hdr[0] = kind;
    let len = u32::try_from(payload.len()).map_err(|_| "frame too large")?;
    hdr[1..5].copy_from_slice(&len.to_be_bytes());
    writer.write_all(&hdr).await?;
    if !payload.is_empty() {
        writer.write_all(payload).await?;
    }
    writer.flush().await?;
    Ok(())
}

async fn read_frame<R: AsyncReadExt + Unpin>(reader: &mut R) -> Res<(u8, Vec<u8>)> {
    let mut hdr = [0u8; 5];
    reader.read_exact(&mut hdr).await?;
    let mut len_bytes = [0u8; 4];
    len_bytes.copy_from_slice(&hdr[1..5]);
    let len = u32::from_be_bytes(len_bytes) as usize;
    if len > 4 * 1024 * 1024 {
        return Err("app frame too large".into());
    }
    let mut buf = vec![0u8; len];
    if len > 0 {
        reader.read_exact(&mut buf).await?;
    }
    Ok((hdr[0], buf))
}

struct SenderArgs {
    relay_addr: String,
    ticket: String,
    key: PathBuf,
    peer_spki: PathBuf,
    total_bytes: u64,
    inject_sentinel: bool,
    send_chat: bool,
    pace_ms: u64,
}

async fn run_sender(args: SenderArgs) -> Res<Value> {
    let cancel = CancellationToken::new();
    let tracker = TaskTracker::new();
    let tcp = relay_handshake(&args.relay_addr, &args.ticket, "sender").await?;
    let std_sock = tcp.into_std()?;
    let close_sock = Arc::new(std_sock.try_clone()?);
    let tcp = TcpStream::from_std(std_sock)?;
    let cfg = tls::build_client_config(&args.key, &args.peer_spki)?;
    let mut tls = TlsConnector::from(cfg)
        .connect(ServerName::try_from("localhost")?, tcp)
        .await?;

    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let cancel_task = cancel.clone();
    let total_bytes = args.total_bytes;
    let inject_sentinel = args.inject_sentinel;
    let send_chat = args.send_chat;
    let pace_ms = args.pace_ms;
    let work_sock = close_sock.clone();

    let handle = tracker.spawn(async move {
        let work = async {
            if send_chat {
                write_frame(&mut tls, FRAME_CHAT, b"dec016-forbidden-relay-chat").await?;
                let (kind, body) = read_frame(&mut tls).await?;
                let text = String::from_utf8_lossy(&body).to_string();
                return Ok::<Value, tls::DynErr>(json!({
                    "event": "chat_result",
                    "role": "sender",
                    "replyKind": kind,
                    "errorCode": text,
                }));
            }
            let mut hasher = blake3::Hasher::new();
            let mut sent = 0u64;
            let mut chunk = vec![0u8; CHUNK];
            let mut seq = 0u64;
            let mut emitted_progress = false;
            let started = Instant::now();
            while sent < total_bytes {
                let n = (total_bytes - sent).min(CHUNK as u64) as usize;
                for (i, b) in chunk[..n].iter_mut().enumerate() {
                    *b = ((seq.wrapping_mul(31).wrapping_add(i as u64)) & 0xFF) as u8;
                }
                if inject_sentinel && n >= SENTINEL.len() && seq % 4 == 0 {
                    chunk[..SENTINEL.len()].copy_from_slice(SENTINEL);
                }
                hasher.update(&chunk[..n]);
                write_frame(&mut tls, FRAME_DATA, &chunk[..n]).await?;
                sent += n as u64;
                seq += 1;
                if !emitted_progress && sent >= 8 * 1024 * 1024 {
                    emitted_progress = true;
                    println!("{}", json!({"event": "progress", "role": "sender", "sentBytes": sent, "pid": std::process::id()}));
                }
                if pace_ms > 0 && seq % 8 == 0 {
                    tokio::time::sleep(Duration::from_millis(pace_ms)).await;
                }
            }
            let digest = hasher.finalize().to_hex().to_string();
            write_frame(&mut tls, FRAME_DONE, digest.as_bytes()).await?;
            let (kind, body) = read_frame(&mut tls).await?;
            if kind != FRAME_DONE {
                return Err(format!("receiver returned error frame: {}", String::from_utf8_lossy(&body)).into());
            }
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            Ok(json!({
                "event": "complete",
                "role": "sender",
                "bytesSent": sent,
                "blake3": digest,
                "elapsedMs": elapsed_ms,
                "mibPerSec": (sent as f64 / (1024.0 * 1024.0)) / (elapsed_ms / 1000.0).max(0.0001),
            }))
        };
        tokio::select! {
            biased;
            _ = cancel_task.cancelled() => {
                let _ = work_sock.shutdown(Shutdown::Both);
                Ok(json!({"event": "cancelled", "role": "sender"}))
            }
            res = work => res,
        }
    });

    let mut cancelled = false;
    let outcome = tokio::select! {
        biased;
        _ = sigterm.recv() => {
            cancelled = true;
            cancel.cancel();
            let _ = close_sock.shutdown(Shutdown::Both);
            None
        }
        res = handle => Some(res),
    };
    let drain_t0 = Instant::now();
    tracker.close();
    let within_500ms = tokio::time::timeout(Duration::from_millis(500), tracker.wait())
        .await
        .is_ok();
    let drain_ms = drain_t0.elapsed().as_secs_f64() * 1000.0;
    if cancelled {
        return Ok(json!({
            "event": "shutdown",
            "role": "sender",
            "pid": std::process::id(),
            "drainMs": drain_ms,
            "within500ms": within_500ms,
            "orphanTasks": tracker.len(),
        }));
    }
    match outcome {
        Some(Ok(Ok(val))) => Ok(val),
        Some(Ok(Err(e))) => Err(e),
        Some(Err(e)) => Err(e.into()),
        None => Err("unexpected sender state".into()),
    }
}

struct ReceiverArgs {
    relay_addr: String,
    ticket: String,
    key: PathBuf,
    peer_spki: PathBuf,
    out_file: PathBuf,
}

fn sync_dir(path: &Path) -> Res<()> {
    File::open(path)?.sync_all()?;
    Ok(())
}

fn random_hex_16() -> Res<String> {
    let mut bytes = [0u8; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "rng failed for staging path")?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

#[derive(Clone)]
struct StagingPaths {
    parent: PathBuf,
    dir: PathBuf,
    file: PathBuf,
}

impl StagingPaths {
    fn new(out_file: &Path) -> Res<Self> {
        let parent = out_file
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let dir_nonce = random_hex_16()?;
        let file_nonce = random_hex_16()?;
        let dir = parent.join(format!(".gy-stage-{}-{dir_nonce}", std::process::id()));
        let file = dir.join(format!("{file_nonce}.part"));
        Ok(Self { parent, dir, file })
    }

    fn create_temp_file(&self) -> Res<File> {
        fs::create_dir_all(&self.parent)?;
        DirBuilder::new().mode(0o700).create(&self.dir)?;
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&self.file)?;
        Ok(file)
    }

    fn publish_staged(&self, file: File, out_file: &Path) -> Res<()> {
        file.sync_all()?;
        drop(file);
        sync_dir(&self.dir)?;
        let mut trace = fs_atomic::Trace::default();
        fs_atomic::publish_once(&self.file, out_file, fs_atomic::Mode::Kernel, &mut trace)
            .map_err(|e| format!("fs-atomic publish_once failed: {e}"))?;
        sync_dir(&self.parent)?;
        self.cleanup();
        Ok(())
    }

    fn cleanup(&self) {
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_dir(&self.dir);
    }
}

fn ignore_not_found(err: io::Error) -> io::Result<()> {
    if err.kind() == io::ErrorKind::NotFound {
        Ok(())
    } else {
        Err(err)
    }
}

async fn run_receiver(args: ReceiverArgs) -> Res<Value> {
    let cancel = CancellationToken::new();
    let tracker = TaskTracker::new();
    let tcp = relay_handshake(&args.relay_addr, &args.ticket, "receiver").await?;
    let std_sock = tcp.into_std()?;
    let close_sock = Arc::new(std_sock.try_clone()?);
    let tcp = TcpStream::from_std(std_sock)?;
    let cfg = tls::build_server_config(&args.key, &args.peer_spki)?;
    let mut tls = TlsAcceptor::from(cfg).accept(tcp).await?;

    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let cancel_task = cancel.clone();
    let out_file = args.out_file;
    let staging_cleanup = StagingPaths::new(&out_file)?;
    let staging = staging_cleanup.clone();
    let work_sock = close_sock.clone();

    let handle = tracker.spawn(async move {
        let work = async {
            let mut hasher = blake3::Hasher::new();
            let mut file: Option<File> = None;
            let mut received = 0u64;
            let mut emitted_progress = false;
            let result: Res<Value> = async {
                loop {
                    let (kind, body) = read_frame(&mut tls).await?;
                    match kind {
                        FRAME_CHAT => {
                            let _ = write_frame(&mut tls, FRAME_ERROR, b"ChatRelayForbidden").await;
                            return Ok(json!({
                                "event": "chat_rejected",
                                "role": "receiver",
                                "errorCode": "ChatRelayForbidden",
                                "deliveredChatCount": 0,
                                "deliveredChatBytes": 0,
                                "appBytesCommitted": 0,
                            }));
                        }
                        FRAME_DATA => {
                            if file.is_none() {
                                file = Some(staging.create_temp_file()?);
                            }
                            if let Some(f) = file.as_mut() {
                                f.write_all(&body)?;
                            }
                            hasher.update(&body);
                            received += body.len() as u64;
                            if !emitted_progress && received >= 4 * 1024 * 1024 {
                                emitted_progress = true;
                                println!("{}", json!({"event": "progress", "role": "receiver", "receivedBytes": received, "pid": std::process::id()}));
                            }
                        }
                        FRAME_DONE => {
                            let expected = String::from_utf8(body)?;
                            let got = hasher.finalize().to_hex().to_string();
                            if got != expected {
                                return Err("blake3 mismatch".into());
                            }
                            if let Some(f) = file.take() {
                                staging.publish_staged(f, &out_file)?;
                            }
                            write_frame(&mut tls, FRAME_DONE, b"ok").await?;
                            return Ok(json!({
                                "event": "complete",
                                "role": "receiver",
                                "bytesReceived": received,
                                "blake3": got,
                                "appBytesCommitted": received,
                                "deliveredChatCount": 0,
                            }));
                        }
                        _ => return Err("unexpected frame kind".into()),
                    }
                }
            }
            .await;
            if result.is_err() {
                drop(file);
                staging.cleanup();
            }
            result
        };
        tokio::select! {
            biased;
            _ = cancel_task.cancelled() => {
                let _ = work_sock.shutdown(Shutdown::Both);
                staging.cleanup();
                Ok(json!({"event": "cancelled", "role": "receiver"}))
            }
            res = work => res,
        }
    });

    let mut cancelled = false;
    let outcome = tokio::select! {
        biased;
        _ = sigterm.recv() => {
            cancelled = true;
            cancel.cancel();
            let _ = close_sock.shutdown(Shutdown::Both);
            None
        }
        res = handle => Some(res),
    };
    let drain_t0 = Instant::now();
    tracker.close();
    let within_500ms = tokio::time::timeout(Duration::from_millis(500), tracker.wait())
        .await
        .is_ok();
    let drain_ms = drain_t0.elapsed().as_secs_f64() * 1000.0;
    if cancelled {
        let _ = fs::remove_file(&staging_cleanup.file).or_else(ignore_not_found);
        let _ = fs::remove_dir(&staging_cleanup.dir).or_else(ignore_not_found);
        return Ok(json!({
            "event": "shutdown",
            "role": "receiver",
            "pid": std::process::id(),
            "drainMs": drain_ms,
            "within500ms": within_500ms,
            "orphanTasks": tracker.len(),
        }));
    }
    match outcome {
        Some(Ok(Ok(val))) => Ok(val),
        Some(Ok(Err(e))) => Err(e),
        Some(Err(e)) => Err(e.into()),
        None => Err("unexpected receiver state".into()),
    }
}

fn next_val(args: &mut std::iter::Skip<std::env::Args>, flag: &str) -> Res<String> {
    args.next()
        .ok_or_else(|| format!("missing value for {flag}").into())
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut role = String::new();
    let mut relay_addr = String::new();
    let mut ticket = String::new();
    let mut key = PathBuf::new();
    let mut peer_spki = PathBuf::new();
    let mut out_file = PathBuf::new();
    let mut spki_out = PathBuf::new();
    let mut total_bytes = 0u64;
    let mut inject_sentinel = false;
    let mut send_chat = false;
    let mut pace_ms = 0u64;

    while let Some(arg) = args.next() {
        let parse: Res<()> = (|| match arg.as_str() {
            "--role" => {
                role = next_val(&mut args, "--role")?;
                Ok(())
            }
            "--relay-addr" => {
                relay_addr = next_val(&mut args, "--relay-addr")?;
                Ok(())
            }
            "--ticket" => {
                ticket = next_val(&mut args, "--ticket")?;
                Ok(())
            }
            "--key" => {
                key = PathBuf::from(next_val(&mut args, "--key")?);
                Ok(())
            }
            "--peer-spki" => {
                peer_spki = PathBuf::from(next_val(&mut args, "--peer-spki")?);
                Ok(())
            }
            "--out-file" => {
                out_file = PathBuf::from(next_val(&mut args, "--out-file")?);
                Ok(())
            }
            "--spki-out" => {
                spki_out = PathBuf::from(next_val(&mut args, "--spki-out")?);
                Ok(())
            }
            "--bytes" => {
                total_bytes = next_val(&mut args, "--bytes")?.parse()?;
                Ok(())
            }
            "--pace-ms" => {
                pace_ms = next_val(&mut args, "--pace-ms")?.parse()?;
                Ok(())
            }
            "--inject-sentinel" => {
                inject_sentinel = true;
                Ok(())
            }
            "--send-chat" => {
                send_chat = true;
                Ok(())
            }
            other => Err(format!("unknown arg: {other}").into()),
        })();
        if let Err(e) = parse {
            eprintln!("{}", json!({"state": "Fail", "error": e.to_string()}));
            return ExitCode::from(2);
        }
    }

    let res = match role.as_str() {
        "keygen" => tls::generate_keypair_files(&key, &spki_out)
            .map(|()| json!({"event": "keygen", "state": "Pass"})),
        "relay" => relay::run_relay().await,
        "sender" => {
            run_sender(SenderArgs {
                relay_addr,
                ticket,
                key,
                peer_spki,
                total_bytes,
                inject_sentinel,
                send_chat,
                pace_ms,
            })
            .await
        }
        "receiver" => {
            run_receiver(ReceiverArgs {
                relay_addr,
                ticket,
                key,
                peer_spki,
                out_file,
            })
            .await
        }
        other => Err(format!("unknown role: {other}").into()),
    };

    match res {
        Ok(val) => {
            println!("{val}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!(
                "{}",
                json!({"role": role, "state": "Fail", "error": err.to_string(), "appBytesCommitted": 0})
            );
            ExitCode::from(20)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn staging_uses_private_random_paths_and_refuses_overwrite() -> Res<()> {
        let nonce = random_hex_16()?;
        let base = std::env::temp_dir().join(format!("gy-m5-stage-test-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&base)?;
        let dst = base.join("payload.bin");

        let s1 = StagingPaths::new(&dst)?;
        let s2 = StagingPaths::new(&dst)?;
        assert_ne!(s1.dir, s2.dir);
        assert_ne!(s1.file, s2.file);

        let mut f1 = s1.create_temp_file()?;
        let dir_mode = fs::metadata(&s1.dir)?.permissions().mode() & 0o777;
        let file_mode = fs::metadata(&s1.file)?.permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(file_mode, 0o600);
        f1.write_all(b"first-content")?;
        s1.publish_staged(f1, &dst)?;
        assert!(!s1.dir.exists());
        assert_eq!(fs::read(&dst)?, b"first-content");

        let mut f2 = s2.create_temp_file()?;
        f2.write_all(b"must-not-overwrite")?;
        let collision = s2.publish_staged(f2, &dst);
        s2.cleanup();
        assert!(collision.is_err());
        assert!(collision.err().is_some_and(|e| e.to_string().contains("Collision")));
        assert!(!s2.dir.exists());
        assert_eq!(fs::read(&dst)?, b"first-content");

        let _ = fs::remove_dir_all(&base);
        Ok(())
    }
}
