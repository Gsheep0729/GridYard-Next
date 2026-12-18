// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! Framed wire protocol v2 subset, DEC-016 policy guard, loopback-only audit, and R3 facts.

use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
};

use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub const MAGIC: &[u8; 4] = b"GYM8";
pub const PROTO_VERSION: u8 = 2;
pub const MAX_FRAME_BYTES: usize = 256 * 1024;
pub const CHUNK_BYTES: usize = 64 * 1024;

pub const ERR_CHAT_RELAY_FORBIDDEN: &str = "ChatRelayForbidden";
pub const ERR_NON_LOOPBACK_FORBIDDEN: &str = "NonLoopbackForbidden";
pub const ERR_FRAME_TOO_LARGE: &str = "FrameTooLarge";
pub const ERR_BAD_FRAME_HEADER: &str = "BadFrameHeader";
pub const ERR_TICKET_REJECTED: &str = "TicketRejected";
pub const ERR_UNKNOWN_FRAME_KIND: &str = "UnknownFrameKind";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransportTier {
    Tier0Direct,
    Tier1HolePunch,
    Tier2PeerRelay,
    Tier3ServerRelay,
    Tier4Unreachable,
}

impl TransportTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tier0Direct => "Tier0Direct",
            Self::Tier1HolePunch => "Tier1HolePunch",
            Self::Tier2PeerRelay => "Tier2PeerRelay",
            Self::Tier3ServerRelay => "Tier3ServerRelay",
            Self::Tier4Unreachable => "Tier4Unreachable",
        }
    }

    pub fn is_relayed(self) -> bool {
        matches!(self, Self::Tier2PeerRelay | Self::Tier3ServerRelay)
    }
}

/// DEC-016: online chat is strictly direct-only; relayed tiers fail closed.
pub fn enforce_chat_path_policy(tier: TransportTier) -> Result<(), &'static str> {
    if tier.is_relayed() {
        Err(ERR_CHAT_RELAY_FORBIDDEN)
    } else if matches!(tier, TransportTier::Tier4Unreachable) {
        Err("NoReachablePath")
    } else {
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FrameKind {
    Hello = 1,
    Ready = 2,
    FileData = 3,
    FileDone = 4,
    Chat = 5,
    ChatAck = 6,
    Error = 7,
}

impl FrameKind {
    fn from_byte(b: u8) -> Res<Self> {
        match b {
            1 => Ok(Self::Hello),
            2 => Ok(Self::Ready),
            3 => Ok(Self::FileData),
            4 => Ok(Self::FileDone),
            5 => Ok(Self::Chat),
            6 => Ok(Self::ChatAck),
            7 => Ok(Self::Error),
            _ => Err(ERR_UNKNOWN_FRAME_KIND.into()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Frame {
    pub kind: FrameKind,
    pub generation: u64,
    pub payload: Vec<u8>,
}

pub async fn write_frame<W: AsyncWrite + Unpin>(writer: &mut W, frame: &Frame) -> Res<()> {
    if frame.payload.len() > MAX_FRAME_BYTES {
        return Err(ERR_FRAME_TOO_LARGE.into());
    }
    let len_u32 = u32::try_from(frame.payload.len())?;
    let mut header = [0u8; 18];
    header[0..4].copy_from_slice(MAGIC);
    header[4] = PROTO_VERSION;
    header[5] = frame.kind as u8;
    header[6..14].copy_from_slice(&frame.generation.to_be_bytes());
    header[14..18].copy_from_slice(&len_u32.to_be_bytes());
    writer.write_all(&header).await?;
    if !frame.payload.is_empty() {
        writer.write_all(&frame.payload).await?;
    }
    writer.flush().await?;
    Ok(())
}

pub async fn read_frame<R: AsyncRead + Unpin>(reader: &mut R) -> Res<Option<Frame>> {
    let mut header = [0u8; 18];
    match reader.read_exact(&mut header).await {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(err) => return Err(err.into()),
    }
    if &header[0..4] != MAGIC || header[4] != PROTO_VERSION {
        return Err(ERR_BAD_FRAME_HEADER.into());
    }
    let kind = FrameKind::from_byte(header[5])?;
    let mut gen_bytes = [0u8; 8];
    gen_bytes.copy_from_slice(&header[6..14]);
    let generation = u64::from_be_bytes(gen_bytes);
    let mut len_bytes = [0u8; 4];
    len_bytes.copy_from_slice(&header[14..18]);
    let len = usize::try_from(u32::from_be_bytes(len_bytes))?;
    if len > MAX_FRAME_BYTES {
        return Err(ERR_FRAME_TOO_LARGE.into());
    }
    let mut payload = vec![0u8; len];
    if len > 0 {
        reader.read_exact(&mut payload).await?;
    }
    Ok(Some(Frame {
        kind,
        generation,
        payload,
    }))
}

pub fn json_frame(kind: FrameKind, generation: u64, value: &Value) -> Res<Frame> {
    Ok(Frame {
        kind,
        generation,
        payload: serde_json::to_vec(value)?,
    })
}

pub fn parse_json_payload(frame: &Frame) -> Res<Value> {
    Ok(serde_json::from_slice(&frame.payload)?)
}

pub fn new_session_id() -> Res<[u8; 16]> {
    let rng = SystemRandom::new();
    let mut buf = [0u8; 16];
    rng.fill(&mut buf)
        .map_err(|_| "SystemRandom failed to generate session id")?;
    Ok(buf)
}

pub fn hex_encode(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(char::from(LUT[usize::from(b >> 4)]));
        out.push(char::from(LUT[usize::from(b & 0x0f)]));
    }
    out
}

pub fn deterministic_payload(seed: u8, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| {
            let v = i.wrapping_mul(31) ^ (i >> 8).wrapping_mul(17) ^ usize::from(seed);
            (v & 0xff) as u8
        })
        .collect()
}

pub fn assert_loopback_addr(addr: SocketAddr) -> Res<()> {
    if !addr.ip().is_loopback() {
        return Err(format!("{ERR_NON_LOOPBACK_FORBIDDEN}: {addr}").into());
    }
    Ok(())
}

#[derive(Default)]
struct SocketAuditInner {
    bound: Vec<String>,
    connected: Vec<String>,
    non_loopback_count: usize,
}

#[derive(Clone, Default)]
pub struct SocketAudit {
    inner: Arc<Mutex<SocketAuditInner>>,
}

impl SocketAudit {
    pub fn check_and_record_bound(&self, addr: SocketAddr) -> Res<()> {
        if !addr.ip().is_loopback() {
            if let Ok(mut g) = self.inner.lock() {
                g.non_loopback_count += 1;
            }
            return Err(format!("{ERR_NON_LOOPBACK_FORBIDDEN}: bound {addr}").into());
        }
        if let Ok(mut g) = self.inner.lock() {
            g.bound.push(addr.to_string());
        }
        Ok(())
    }

    pub fn check_and_record_connected(&self, addr: SocketAddr) -> Res<()> {
        if !addr.ip().is_loopback() {
            if let Ok(mut g) = self.inner.lock() {
                g.non_loopback_count += 1;
            }
            return Err(format!("{ERR_NON_LOOPBACK_FORBIDDEN}: connect {addr}").into());
        }
        if let Ok(mut g) = self.inner.lock() {
            g.connected.push(addr.to_string());
        }
        Ok(())
    }

    pub fn snapshot(&self) -> Value {
        match self.inner.lock() {
            Ok(g) => json!({
                "bound": g.bound.clone(),
                "connected": g.connected.clone(),
                "nonLoopbackCount": g.non_loopback_count,
            }),
            Err(_) => json!({
                "bound": [],
                "connected": [],
                "nonLoopbackCount": 1,
                "auditLockPoisoned": true,
            }),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObservedFact {
    pub tier: String,
    pub target: String,
    pub protocol: String,
    pub outcome: String,
    pub elapsed_ms: f64,
    pub detail: String,
}

pub fn round_ms(ms: f64) -> f64 {
    (ms * 1000.0).round() / 1000.0
}
