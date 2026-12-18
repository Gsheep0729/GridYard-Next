// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! Protocol v2 wire framing, immutable stream headers, and IO-free state machine.

use std::fmt;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const WIRE_MAGIC: [u8; 4] = *b"GYP2";
pub const PROTO_VERSION: u8 = 2;
pub const MAX_FRAME_PAYLOAD: usize = 4 * 1024 * 1024;
pub const STREAM_HEADER_MAGIC: [u8; 4] = *b"GYS2";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum MsgType {
    SessionOpen = 1,
    SessionAccept = 2,
    FileOffer = 3,
    FileChunk = 4,
    FileEnd = 5,
    EmptyDirOffer = 6,
    TransferDoneAck = 7,
    Cancel = 8,
    Reject = 9,
    Error = 10,
    ChatText = 11,
    ChatAck = 12,
    FileFailed = 13,
}

impl MsgType {
    pub fn from_u8(raw: u8) -> std::result::Result<Self, ProtoError> {
        match raw {
            1 => Ok(Self::SessionOpen),
            2 => Ok(Self::SessionAccept),
            3 => Ok(Self::FileOffer),
            4 => Ok(Self::FileChunk),
            5 => Ok(Self::FileEnd),
            6 => Ok(Self::EmptyDirOffer),
            7 => Ok(Self::TransferDoneAck),
            8 => Ok(Self::Cancel),
            9 => Ok(Self::Reject),
            10 => Ok(Self::Error),
            11 => Ok(Self::ChatText),
            12 => Ok(Self::ChatAck),
            13 => Ok(Self::FileFailed),
            _ => Err(ProtoError::InvalidMsgType(raw)),
        }
    }

    pub fn is_chat(self) -> bool {
        matches!(self, Self::ChatText | Self::ChatAck)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransportMode {
    Direct,
    Relay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionState {
    Idle,
    Accepted,
    Receiving,
    Syncing,
    PeerSaved,
    Cancelled,
    Rejected,
    Failed,
}

impl SessionState {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::PeerSaved | Self::Cancelled | Self::Rejected | Self::Failed)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Accepted => "Accepted",
            Self::Receiving => "Receiving",
            Self::Syncing => "Syncing",
            Self::PeerSaved => "PeerSaved",
            Self::Cancelled => "Cancelled",
            Self::Rejected => "Rejected",
            Self::Failed => "Failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProtoError {
    BadMagic,
    UnsupportedVersion(u8),
    InvalidMsgType(u8),
    PayloadTooLarge(usize),
    NonMonotonicGeneration { attempted: u64, highest_seen: u64 },
    StaleGeneration { frame_gen: u64, active_gen: u64 },
    TerminalSession { state: SessionState, frame_gen: u64 },
    ChatRelayForbidden,
    InvalidTransition { from: SessionState, msg: MsgType },
    Io(String),
    Codec(String),
}

impl ProtoError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::BadMagic => "BadMagic",
            Self::UnsupportedVersion(_) => "UnsupportedVersion",
            Self::InvalidMsgType(_) => "InvalidMsgType",
            Self::PayloadTooLarge(_) => "PayloadTooLarge",
            Self::NonMonotonicGeneration { .. } => "NonMonotonicGeneration",
            Self::StaleGeneration { .. } => "StaleGeneration",
            Self::TerminalSession { .. } => "TerminalSession",
            Self::ChatRelayForbidden => "ChatRelayForbidden",
            Self::InvalidTransition { .. } => "InvalidTransition",
            Self::Io(_) => "IoError",
            Self::Codec(_) => "CodecError",
        }
    }
}

impl fmt::Display for ProtoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.code())
    }
}

impl std::error::Error for ProtoError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireFrame {
    pub version: u8,
    pub generation: u64,
    pub msg_type: MsgType,
    pub payload: Vec<u8>,
}

impl WireFrame {
    pub fn new(generation: u64, msg_type: MsgType, payload: Vec<u8>) -> Self {
        Self {
            version: PROTO_VERSION,
            generation,
            msg_type,
            payload,
        }
    }

    pub fn json<T: Serialize>(
        generation: u64,
        msg_type: MsgType,
        value: &T,
    ) -> std::result::Result<Self, ProtoError> {
        let payload = serde_json::to_vec(value).map_err(|e| ProtoError::Codec(e.to_string()))?;
        if payload.len() > MAX_FRAME_PAYLOAD {
            return Err(ProtoError::PayloadTooLarge(payload.len()));
        }
        Ok(Self::new(generation, msg_type, payload))
    }

    pub async fn write_to<W: AsyncWrite + Unpin>(
        &self,
        writer: &mut W,
    ) -> std::result::Result<(), ProtoError> {
        if self.payload.len() > MAX_FRAME_PAYLOAD {
            return Err(ProtoError::PayloadTooLarge(self.payload.len()));
        }
        let mut header = [0u8; 18];
        header[0..4].copy_from_slice(&WIRE_MAGIC);
        header[4] = self.version;
        header[5] = self.msg_type as u8;
        header[6..14].copy_from_slice(&self.generation.to_be_bytes());
        let len_u32 = u32::try_from(self.payload.len())
            .map_err(|_| ProtoError::PayloadTooLarge(self.payload.len()))?;
        header[14..18].copy_from_slice(&len_u32.to_be_bytes());
        writer
            .write_all(&header)
            .await
            .map_err(|e| ProtoError::Io(e.to_string()))?;
        if !self.payload.is_empty() {
            writer
                .write_all(&self.payload)
                .await
                .map_err(|e| ProtoError::Io(e.to_string()))?;
        }
        writer
            .flush()
            .await
            .map_err(|e| ProtoError::Io(e.to_string()))?;
        Ok(())
    }

    pub async fn read_from<R: AsyncRead + Unpin>(
        reader: &mut R,
    ) -> std::result::Result<Self, ProtoError> {
        let mut header = [0u8; 18];
        reader
            .read_exact(&mut header)
            .await
            .map_err(|e| ProtoError::Io(e.to_string()))?;
        if header[0..4] != WIRE_MAGIC {
            return Err(ProtoError::BadMagic);
        }
        let version = header[4];
        if version != PROTO_VERSION {
            return Err(ProtoError::UnsupportedVersion(version));
        }
        let msg_type = MsgType::from_u8(header[5])?;
        let mut gen_bytes = [0u8; 8];
        gen_bytes.copy_from_slice(&header[6..14]);
        let generation = u64::from_be_bytes(gen_bytes);
        let mut len_bytes = [0u8; 4];
        len_bytes.copy_from_slice(&header[14..18]);
        let len = u32::from_be_bytes(len_bytes) as usize;
        if len > MAX_FRAME_PAYLOAD {
            return Err(ProtoError::PayloadTooLarge(len));
        }
        let mut payload = vec![0u8; len];
        if len > 0 {
            reader
                .read_exact(&mut payload)
                .await
                .map_err(|e| ProtoError::Io(e.to_string()))?;
        }
        Ok(Self {
            version,
            generation,
            msg_type,
            payload,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum StreamKind {
    Control = 1,
    Data = 2,
    Chat = 3,
}

impl StreamKind {
    fn from_u8(raw: u8) -> std::result::Result<Self, ProtoError> {
        match raw {
            1 => Ok(Self::Control),
            2 => Ok(Self::Data),
            3 => Ok(Self::Chat),
            _ => Err(ProtoError::InvalidMsgType(raw)),
        }
    }
}

/// Immutable stream header binding each yamux stream to a single session generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamHeader {
    pub version: u8,
    pub generation: u64,
    pub kind: StreamKind,
}

impl StreamHeader {
    pub fn new(generation: u64, kind: StreamKind) -> Self {
        Self {
            version: PROTO_VERSION,
            generation,
            kind,
        }
    }

    pub async fn write_to<W: AsyncWrite + Unpin>(
        &self,
        writer: &mut W,
    ) -> std::result::Result<(), ProtoError> {
        let mut raw = [0u8; 14];
        raw[0..4].copy_from_slice(&STREAM_HEADER_MAGIC);
        raw[4] = self.version;
        raw[5] = self.kind as u8;
        raw[6..14].copy_from_slice(&self.generation.to_be_bytes());
        writer
            .write_all(&raw)
            .await
            .map_err(|e| ProtoError::Io(e.to_string()))?;
        writer
            .flush()
            .await
            .map_err(|e| ProtoError::Io(e.to_string()))?;
        Ok(())
    }

    pub async fn read_from<R: AsyncRead + Unpin>(
        reader: &mut R,
    ) -> std::result::Result<Self, ProtoError> {
        let mut raw = [0u8; 14];
        reader
            .read_exact(&mut raw)
            .await
            .map_err(|e| ProtoError::Io(e.to_string()))?;
        if raw[0..4] != STREAM_HEADER_MAGIC {
            return Err(ProtoError::BadMagic);
        }
        if raw[4] != PROTO_VERSION {
            return Err(ProtoError::UnsupportedVersion(raw[4]));
        }
        let kind = StreamKind::from_u8(raw[5])?;
        let mut gen_bytes = [0u8; 8];
        gen_bytes.copy_from_slice(&raw[6..14]);
        Ok(Self {
            version: raw[4],
            generation: u64::from_be_bytes(gen_bytes),
            kind,
        })
    }
}

/// IO-free protocol v2 session state machine enforcing monotonic generation & DEC-016.
#[derive(Debug)]
pub struct SessionStateMachine {
    mode: TransportMode,
    active_generation: u64,
    highest_generation: u64,
    state: SessionState,
    dropped_stale_frames: u64,
    dropped_terminal_frames: u64,
    rejected_relay_chat: u64,
    accepted_data_bytes: u64,
    delivered_chat_count: u64,
    delivered_chat_bytes: u64,
}

impl SessionStateMachine {
    pub fn new(mode: TransportMode) -> Self {
        Self {
            mode,
            active_generation: 0,
            highest_generation: 0,
            state: SessionState::Idle,
            dropped_stale_frames: 0,
            dropped_terminal_frames: 0,
            rejected_relay_chat: 0,
            accepted_data_bytes: 0,
            delivered_chat_count: 0,
            delivered_chat_bytes: 0,
        }
    }

    pub fn mode(&self) -> TransportMode {
        self.mode
    }

    pub fn state(&self) -> SessionState {
        self.state
    }

    pub fn active_generation(&self) -> u64 {
        self.active_generation
    }

    pub fn dropped_stale_frames(&self) -> u64 {
        self.dropped_stale_frames
    }

    pub fn dropped_terminal_frames(&self) -> u64 {
        self.dropped_terminal_frames
    }

    pub fn rejected_relay_chat(&self) -> u64 {
        self.rejected_relay_chat
    }

    pub fn accepted_data_bytes(&self) -> u64 {
        self.accepted_data_bytes
    }

    pub fn delivered_chat_count(&self) -> u64 {
        self.delivered_chat_count
    }

    pub fn delivered_chat_bytes(&self) -> u64 {
        self.delivered_chat_bytes
    }

    pub fn open_session(&mut self, next_generation: u64) -> std::result::Result<(), ProtoError> {
        if next_generation <= self.highest_generation {
            self.dropped_stale_frames += 1;
            return Err(ProtoError::NonMonotonicGeneration {
                attempted: next_generation,
                highest_seen: self.highest_generation,
            });
        }
        self.active_generation = next_generation;
        self.highest_generation = next_generation;
        self.state = SessionState::Accepted;
        Ok(())
    }

    pub fn validate_stream_header(&mut self, header: &StreamHeader) -> std::result::Result<(), ProtoError> {
        if header.version != PROTO_VERSION {
            return Err(ProtoError::UnsupportedVersion(header.version));
        }
        if self.mode == TransportMode::Relay && header.kind == StreamKind::Chat {
            self.rejected_relay_chat += 1;
            return Err(ProtoError::ChatRelayForbidden);
        }
        if header.generation != self.active_generation || header.generation == 0 {
            self.dropped_stale_frames += 1;
            return Err(ProtoError::StaleGeneration {
                frame_gen: header.generation,
                active_gen: self.active_generation,
            });
        }
        if self.state.is_terminal() {
            self.dropped_terminal_frames += 1;
            return Err(ProtoError::TerminalSession {
                state: self.state,
                frame_gen: header.generation,
            });
        }
        Ok(())
    }

    pub fn apply_frame(&mut self, frame: &WireFrame) -> std::result::Result<SessionState, ProtoError> {
        if frame.version != PROTO_VERSION {
            return Err(ProtoError::UnsupportedVersion(frame.version));
        }
        if frame.msg_type.is_chat() && self.mode == TransportMode::Relay {
            self.rejected_relay_chat += 1;
            return Err(ProtoError::ChatRelayForbidden);
        }
        if frame.generation < self.active_generation || frame.generation == 0 {
            self.dropped_stale_frames += 1;
            return Err(ProtoError::StaleGeneration {
                frame_gen: frame.generation,
                active_gen: self.active_generation,
            });
        }
        if frame.generation > self.active_generation {
            if frame.msg_type == MsgType::SessionOpen {
                self.open_session(frame.generation)?;
                return Ok(self.state);
            }
            self.dropped_stale_frames += 1;
            return Err(ProtoError::StaleGeneration {
                frame_gen: frame.generation,
                active_gen: self.active_generation,
            });
        }
        if self.state.is_terminal() {
            self.dropped_terminal_frames += 1;
            return Err(ProtoError::TerminalSession {
                state: self.state,
                frame_gen: frame.generation,
            });
        }

        match (self.state, frame.msg_type) {
            (SessionState::Idle, MsgType::SessionOpen) => {
                self.state = SessionState::Accepted;
            }
            (SessionState::Accepted, MsgType::SessionAccept) => {
                self.state = SessionState::Accepted;
            }
            (SessionState::Accepted, MsgType::FileOffer) => {
                self.state = SessionState::Receiving;
            }
            (SessionState::Accepted, MsgType::EmptyDirOffer) => {
                // Empty directories transfer zero chunks and enter Syncing directly before PeerSaved.
                self.state = SessionState::Syncing;
            }
            (SessionState::Receiving, MsgType::FileChunk) => {
                self.accepted_data_bytes += frame.payload.len() as u64;
            }
            (SessionState::Receiving, MsgType::FileEnd) => {
                self.state = SessionState::Syncing;
            }
            (SessionState::Syncing, MsgType::TransferDoneAck) => {
                self.state = SessionState::PeerSaved;
            }
            (SessionState::Accepted | SessionState::Receiving | SessionState::Syncing, MsgType::Cancel) => {
                self.state = SessionState::Cancelled;
            }
            (SessionState::Accepted | SessionState::Receiving | SessionState::Syncing, MsgType::Reject) => {
                self.state = SessionState::Rejected;
            }
            (SessionState::Accepted | SessionState::Receiving | SessionState::Syncing, MsgType::Error | MsgType::FileFailed) => {
                self.state = SessionState::Failed;
            }
            (SessionState::Accepted | SessionState::Receiving, MsgType::ChatText) => {
                self.delivered_chat_count += 1;
                self.delivered_chat_bytes += frame.payload.len() as u64;
            }
            (SessionState::Accepted | SessionState::Receiving, MsgType::ChatAck) => {}
            (from, msg) => return Err(ProtoError::InvalidTransition { from, msg }),
        }
        Ok(self.state)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileOfferPayload {
    pub target_id: String,
    pub rel_path: String,
    pub file_size: u64,
    pub blake3_hex: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmptyDirPayload {
    pub target_id: String,
    pub rel_path: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TransferDoneAckPayload {
    pub status: String,
    pub bytes: u64,
    pub entry_count: u64,
    pub blake3_hex: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ErrorPayload {
    pub code: String,
    pub file: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatPayload {
    pub message_id: String,
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receiving_rejects_direct_transfer_done_ack() {
        let mut sm = SessionStateMachine::new(TransportMode::Direct);
        assert!(sm.open_session(1).is_ok());
        assert_eq!(
            sm.apply_frame(&WireFrame::new(1, MsgType::FileOffer, Vec::new())),
            Ok(SessionState::Receiving)
        );
        assert_eq!(
            sm.apply_frame(&WireFrame::new(1, MsgType::TransferDoneAck, Vec::new())),
            Err(ProtoError::InvalidTransition {
                from: SessionState::Receiving,
                msg: MsgType::TransferDoneAck,
            })
        );
        assert_eq!(sm.state(), SessionState::Receiving);
        assert_eq!(
            sm.apply_frame(&WireFrame::new(1, MsgType::FileEnd, Vec::new())),
            Ok(SessionState::Syncing)
        );
        assert_eq!(
            sm.apply_frame(&WireFrame::new(1, MsgType::TransferDoneAck, Vec::new())),
            Ok(SessionState::PeerSaved)
        );
    }

    #[test]
    fn empty_dir_offer_transitions_through_syncing() {
        let mut sm = SessionStateMachine::new(TransportMode::Direct);
        assert!(sm.open_session(2).is_ok());
        assert_eq!(
            sm.apply_frame(&WireFrame::new(2, MsgType::EmptyDirOffer, Vec::new())),
            Ok(SessionState::Syncing)
        );
        assert_eq!(
            sm.apply_frame(&WireFrame::new(2, MsgType::TransferDoneAck, Vec::new())),
            Ok(SessionState::PeerSaved)
        );
    }
}
