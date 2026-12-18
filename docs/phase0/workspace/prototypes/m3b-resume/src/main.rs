// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]

use futures::{AsyncReadExt, AsyncWriteExt, future::poll_fn};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{fs::{self, File}, io::{self, Read, Seek, Write}, path::Path, time::UNIX_EPOCH};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::compat::TokioAsyncReadCompatExt;
use yamux::{Connection, Mode, Stream};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const CHUNK: usize = 1_000_000;
const QUOTA: u64 = 10 << 30;
const TTL: u64 = 86400;

struct RateLimiter {
    bytes_per_sec: f64,
    next_send: tokio::time::Instant,
}

impl RateLimiter {
    fn new(mbps: u64) -> Self {
        Self {
            bytes_per_sec: (mbps as f64) * 1_000_000.0 / 8.0,
            next_send: tokio::time::Instant::now(),
        }
    }

    async fn acquire(&mut self, bytes: usize) {
        let step = std::time::Duration::from_secs_f64((bytes as f64) / self.bytes_per_sec);
        let due = self.next_send + step;
        let now = tokio::time::Instant::now();
        if due > now {
            tokio::time::sleep_until(due).await;
            self.next_send = due;
        } else {
            self.next_send = now;
        }
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Manifest {
    file_index: u32,
    file_size: u64,
    mtime_ns: u128,
    chunk_size: usize,
    blake3_root: String,
    manifest_id: String,
}

#[derive(Serialize, Deserialize)]
struct Checkpoint {
    manifest: Manifest,
    offset: u64,
    prefix: String,
}

fn digest(path: &Path) -> Result<String> {
    let mut hash = blake3::Hasher::new();
    hash.update_reader(File::open(path)?)?;
    Ok(hash.finalize().to_hex().to_string())
}

fn manifest(source: &Path) -> Result<Manifest> {
    let meta = source.metadata()?;
    let file_size = meta.len();
    let mtime_ns = meta.modified()?.duration_since(UNIX_EPOCH)?.as_nanos();
    let blake3_root = digest(source)?;
    let identity = format!("0:{file_size}:{mtime_ns}:{CHUNK}:{blake3_root}");
    let manifest_id = blake3::hash(identity.as_bytes()).to_hex().to_string();
    Ok(Manifest { file_index: 0, file_size, mtime_ns, chunk_size: CHUNK, blake3_root, manifest_id })
}

async fn number(stream: &mut Stream) -> Result<u64> {
    let mut bytes = [0; 8];
    stream.read_exact(&mut bytes).await?;
    Ok(u64::from_be_bytes(bytes))
}

async fn send(mut stream: Stream, source: &Path, info: &Manifest, rate_limit_mbps: Option<u64>) -> Result<()> {
    let header = serde_json::to_vec(info)?;
    stream.write_all(&(header.len() as u64).to_be_bytes()).await?;
    stream.write_all(&header).await?;
    let mut offset = number(&mut stream).await?;
    if offset > info.file_size || offset % CHUNK as u64 != 0 { return Err("bad offset".into()); }
    let mut input = File::open(source)?;
    input.seek(io::SeekFrom::Start(offset))?;
    let mut block = vec![0; CHUNK];
    let mut compressor = zstd::bulk::Compressor::new(1)?;
    let mut limiter = rate_limit_mbps.map(RateLimiter::new);
    while offset < info.file_size {
        let len = (info.file_size - offset).min(CHUNK as u64) as usize;
        input.read_exact(&mut block[..len])?;
        if let Some(rl) = limiter.as_mut() {
            rl.acquire(len).await;
        }
        let compressed = compressor.compress(&block[..len])?;
        stream.write_all(&(compressed.len() as u64).to_be_bytes()).await?;
        stream.write_all(blake3::hash(&block[..len]).as_bytes()).await?;
        stream.write_all(&compressed).await?;
        offset += len as u64;
    }
    stream.close().await?;
    Ok(())
}

async fn receive(mut stream: Stream, dir: &Path, interrupt: bool) -> Result<()> {
    let len = number(&mut stream).await?;
    if len > 4096 { return Err("manifest length".into()); }
    let mut header = vec![0; len as usize];
    stream.read_exact(&mut header).await?;
    let info: Manifest = serde_json::from_slice(&header)?;
    if info.file_size > QUOTA || info.chunk_size != CHUNK { return Err("quota or chunk size".into()); }
    let part = dir.join("data.part");
    let meta = dir.join("data.part.meta");
    let mut offset = 0;
    let mut reason = "new";
    if meta.try_exists()? && part.try_exists()? {
        reason = match serde_json::from_slice::<Checkpoint>(&fs::read(&meta)?) {
            Err(_) => "corrupted_meta",
            Ok(prior) if prior.manifest != info => "manifest_mismatch",
            Ok(_) if meta.metadata()?.modified()?.elapsed()?.as_secs() >= TTL => "expired",
            Ok(prior) if prior.offset > info.file_size || prior.offset % CHUNK as u64 != 0
                || prior.offset != part.metadata()?.len() || digest(&part)? != prior.prefix => "invalid_prefix",
            Ok(prior) => {
                offset = prior.offset;
                "resume"
            }
        };
    }
    if offset == 0 {
        for path in [&meta, &part] {
            if path.try_exists()? { fs::remove_file(path)?; }
        }
    }
    let mut output = if offset == 0 { File::create_new(&part)? }
        else { File::options().append(true).open(&part)? };
    let start = offset;
    stream.write_all(&offset.to_be_bytes()).await?;
    let mut wire = 0;
    let mut blocks = 0;
    let half = (info.file_size / 2 / CHUNK as u64) * CHUNK as u64;
    while offset < info.file_size {
        let size = number(&mut stream).await?;
        if size > 2 * CHUNK as u64 { return Err("frame size".into()); }
        let mut expected = [0; 32];
        stream.read_exact(&mut expected).await?;
        let mut frame = vec![0; size as usize];
        stream.read_exact(&mut frame).await?;
        let raw = zstd::bulk::decompress(&frame, CHUNK)?;
        if raw.len() as u64 != (info.file_size - offset).min(CHUNK as u64)
            || blake3::hash(&raw).as_bytes() != &expected { return Err("chunk integrity".into()); }
        output.write_all(&raw)?;
        offset += raw.len() as u64;
        wire += size;
        blocks += 1;
        if interrupt && half > 0 && offset == half {
            output.sync_all()?;
            let checkpoint = Checkpoint { manifest: info, offset, prefix: digest(&part)? };
            let mut file = File::create_new(&meta)?;
            file.write_all(&serde_json::to_vec(&checkpoint)?)?;
            file.sync_all()?;
            println!("{}", json!({"event":"checkpoint","offset":offset,"blocks":blocks,"compressed":wire}));
            io::stdout().flush()?;
            // 由外部检查器 SIGKILL，进程不会执行正常清理。
            return std::future::pending().await;
        }
    }
    output.sync_all()?;
    drop(output);
    let root = digest(&part)?;
    if root != info.blake3_root { return Err("file integrity".into()); }
    fs::hard_link(&part, dir.join("data.bin"))?;
    fs::remove_file(part)?;
    if meta.try_exists()? { fs::remove_file(meta)?; }
    println!("{}", json!({"event":"complete","reason":reason,"start":start,"manifest":info,
                         "bytes":offset,"blocks":blocks,"compressed":wire,"diskRoot":root}));
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let dir = fs::canonicalize(args.next().ok_or("missing work directory")?)?;
    let root = fs::canonicalize("target/phase0")?;
    if dir.parent() != Some(root.as_path()) || !dir.file_name().is_some_and(|s| s.to_string_lossy().starts_with("m3b-case-")) {
        return Err("invalid work directory".into());
    }
    let interrupt = match args.next().as_deref().and_then(|s| s.to_str()) {
        Some("interrupt") => true,
        Some("recover") => false,
        _ => return Err("invalid mode".into()),
    };
    let mut rate_limit_mbps: Option<u64> = None;
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--rate-limit-mbps") => {
                let raw = args.next().ok_or("missing --rate-limit-mbps value")?;
                let val: u64 = raw.to_str().ok_or("invalid rate limit")?.parse()?;
                if val == 0 {
                    return Err("--rate-limit-mbps must be positive".into());
                }
                rate_limit_mbps = Some(val);
            }
            _ => return Err("unexpected argument".into()),
        }
    }
    let source = dir.join("source.bin");
    let info = manifest(&source)?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let tx = TcpStream::connect(listener.local_addr()?).await?;
    let (rx, peer) = listener.accept().await?;
    if peer != tx.local_addr()? { return Err("unexpected peer".into()); }
    tx.set_nodelay(true)?;
    rx.set_nodelay(true)?;
    let mut client = Connection::new(tx.compat(), Default::default(), Mode::Client);
    let mut server = Connection::new(rx.compat(), Default::default(), Mode::Server);
    let outbound = poll_fn(|cx| client.poll_new_outbound(cx)).await?;
    // 单连接微原型，两端驱动与数据交换同生命周期，任一错误直接拆除整条连接。
    let exchange = async {
        let inbound = poll_fn(|cx| server.poll_next_inbound(cx)).await.ok_or("no stream")??;
        tokio::select! {
            result = receive(inbound, &dir, interrupt) => result,
            _ = poll_fn(|cx| server.poll_next_inbound(cx)) => Err("unexpected inbound".into()),
        }
    };
    tokio::select! {
        result = async { futures::try_join!(send(outbound, &source, &info, rate_limit_mbps), exchange)?; Ok(()) } => result,
        _ = poll_fn(|cx| client.poll_next_inbound(cx)) => Err("unexpected client stream".into()),
    }
}
