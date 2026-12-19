// SPDX-License-Identifier: MIT OR Apache-2.0
//! 流头（规格 01 §3）：定长 `31 B` 大端 `GYS2|Ver(2)|Kind(1)|session_id(16)|generation(8)`，
//! 流类型 `StreamKind`、R1–R5 校验与两级 `generation` 的精确映射。
//!
//! 每个 `yamux` 新流必须以且仅以一个流头开始；`FileData` 流头绑定不可变的
//! `(session_id, transfer_generation)`，`Control`/`Chat`/`Probe` 流头绑定连接级 `conn_gen`。

use core::convert::TryFrom;

use serde::{Deserialize, Serialize};

use crate::chat_guard::RelayChatGuard;
use crate::error::ProtoError;
use crate::generation::SessionRegistry;
use crate::json_scalar::SessionId;
use crate::msg_type::MsgType;

/// 流头字节数。
pub const STREAM_HEADER_LEN: usize = 31;
/// 流头魔数（帧头不含魔数）。
pub const STREAM_MAGIC: [u8; 4] = *b"GYS2";

/// 流类型（`Kind`，1 B）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(u8)]
pub enum StreamKind {
    /// 控制流：承载全部控制帧（`DataChunk`/`ChatMsg`/`ChatAck`/`DiscoPing`/`DiscoPong` 除外）。
    #[serde(rename = "Control")]
    Control = 0x01,
    /// 数据流：仅 `DataChunk`。
    #[serde(rename = "FileData")]
    FileData = 0x02,
    /// 聊天流：仅 `ChatMsg`/`ChatAck`。
    #[serde(rename = "Chat")]
    Chat = 0x03,
    /// 探测流：仅 `DiscoPing`/`DiscoPong`。
    #[serde(rename = "Probe")]
    Probe = 0x04,
}

impl StreamKind {
    /// 全部四个已分配取值。
    pub const ALL: [StreamKind; 4] = [
        StreamKind::Control,
        StreamKind::FileData,
        StreamKind::Chat,
        StreamKind::Probe,
    ];

    /// 线上取值。
    pub const fn to_u8(self) -> u8 {
        self as u8
    }

    /// 由 `u8` 解析；未分配 → `InvalidMsgType`。
    pub fn from_u8(raw: u8) -> Result<Self, ProtoError> {
        match raw {
            0x01 => Ok(StreamKind::Control),
            0x02 => Ok(StreamKind::FileData),
            0x03 => Ok(StreamKind::Chat),
            0x04 => Ok(StreamKind::Probe),
            other => Err(ProtoError::InvalidMsgType {
                raw: u16::from(other),
            }),
        }
    }

    /// R4 便捷判断：给定帧类型是否允许出现在该流类型的流上。
    pub const fn allows(self, msg_type: MsgType) -> bool {
        msg_type.allowed_on_stream(self)
    }
}

impl TryFrom<u8> for StreamKind {
    type Error = ProtoError;

    fn try_from(raw: u8) -> Result<Self, <Self as TryFrom<u8>>::Error> {
        StreamKind::from_u8(raw)
    }
}

/// 未校验的原始流头字段（仅完成结构解析：长度与魔数）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawStreamHeader {
    /// 原始 `Ver`（未对照协商值）。
    pub ver: u16,
    /// 原始 `Kind`（未确认已分配）。
    pub kind: u8,
    /// 原始 `session_id`。
    pub session_id: SessionId,
    /// 原始 `generation`。
    pub generation: u64,
}

impl RawStreamHeader {
    /// R1 结构解析：不足 [`STREAM_HEADER_LEN`] 或魔数不符 → `BadFrameHeader`。
    pub fn decode(bytes: &[u8]) -> Result<Self, ProtoError> {
        let raw: [u8; STREAM_HEADER_LEN] = bytes
            .get(..STREAM_HEADER_LEN)
            .and_then(|s| <[u8; STREAM_HEADER_LEN]>::try_from(s).ok())
            .ok_or(ProtoError::BadFrameHeader)?;
        if raw[..4] != STREAM_MAGIC {
            return Err(ProtoError::BadFrameHeader);
        }
        let mut ver = [0u8; 2];
        ver.copy_from_slice(&raw[4..6]);
        let mut sid = [0u8; 16];
        sid.copy_from_slice(&raw[7..23]);
        let mut generation_bytes = [0u8; 8];
        generation_bytes.copy_from_slice(&raw[23..31]);
        Ok(Self {
            ver: u16::from_be_bytes(ver),
            kind: raw[6],
            session_id: SessionId::from_bytes(sid),
            generation: u64::from_be_bytes(generation_bytes),
        })
    }

    /// 大端 `31 B` 编码。
    pub fn encode(&self) -> [u8; STREAM_HEADER_LEN] {
        let mut out = [0u8; STREAM_HEADER_LEN];
        out[..4].copy_from_slice(&STREAM_MAGIC);
        out[4..6].copy_from_slice(&self.ver.to_be_bytes());
        out[6] = self.kind;
        out[7..23].copy_from_slice(self.session_id.as_bytes());
        out[23..31].copy_from_slice(&self.generation.to_be_bytes());
        out
    }

    /// 从 `Read` 增量读满 `31 B`；不足（对端中断）→ `BadFrameHeader`。
    pub fn read_from<R: std::io::Read>(reader: &mut R) -> Result<Self, ProtoError> {
        let mut raw = [0u8; STREAM_HEADER_LEN];
        // `read_exact` 内部已对 `Interrupted` 重试。
        reader.read_exact(&mut raw).map_err(|e| {
            if e.kind() == std::io::ErrorKind::UnexpectedEof {
                ProtoError::BadFrameHeader
            } else {
                ProtoError::Io(e)
            }
        })?;
        Self::decode(&raw)
    }
}

/// 已校验的流头（R1–R5 全部通过后由 [`StreamHeader::validate`] 产出）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamHeader {
    /// 等于协商值的 `Ver`。
    pub ver: u16,
    /// 已分配的流类型。
    pub kind: StreamKind,
    /// `FileData`：非零传输会话标识；其余流类型恒为零。
    pub session_id: SessionId,
    /// `FileData`：`transfer_generation`；其余流类型：`conn_gen`。
    pub generation: u64,
}

/// 流的代次绑定结果：`FileData` 绑定 `(session_id, transfer_generation)`，其余绑定 `conn_gen`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamBinding {
    /// 通过校验的流头。
    pub header: StreamHeader,
    /// `FileData` 流绑定的传输会话与活跃代次。
    pub transfer: Option<(SessionId, u64)>,
    /// `Control`/`Chat`/`Probe` 流绑定的连接级代次。
    pub conn_gen: Option<u64>,
}

/// 校验流头所需的会话上下文（R1–R5）。
#[derive(Debug)]
pub struct StreamContext<'a> {
    /// 协商后的 `Ver`（协商完成前仅用于主版本检查）。
    pub negotiated_ver: u16,
    /// `Hello` 协商是否完成：未完成时只接受首条 `Control` 流头且仅校验主版本。
    pub negotiation_complete: bool,
    /// 本连接 `SessionAccept` 生效的 `conn_gen`；尚未建立为 `None`（此时仅要求 `generation ≥ 1`）。
    pub conn_gen: Option<u64>,
    /// 连接级 `DEC-016` 守卫（R5 计数）。
    pub chat_guard: &'a mut RelayChatGuard,
    /// 传输会话登记表（R2：终态与代次查询、丢弃计数）。
    pub sessions: &'a mut SessionRegistry,
}

impl StreamHeader {
    /// 构造流头（发送端使用；调用方负责 `ver` 等于协商值）。
    pub const fn new(ver: u16, kind: StreamKind, session_id: SessionId, generation: u64) -> Self {
        Self {
            ver,
            kind,
            session_id,
            generation,
        }
    }

    /// `Control` / `Chat` / `Probe` 流头（`session_id` 全零，`generation = conn_gen`）。
    pub const fn connection(ver: u16, kind: StreamKind, conn_gen: u64) -> Self {
        Self::new(ver, kind, SessionId::from_bytes([0u8; 16]), conn_gen)
    }

    /// `FileData` 流头（绑定不可变 `(session_id, transfer_generation)`）。
    pub const fn file_data(ver: u16, session_id: SessionId, transfer_generation: u64) -> Self {
        Self::new(ver, StreamKind::FileData, session_id, transfer_generation)
    }

    /// 大端 `31 B` 编码。
    pub fn encode(&self) -> [u8; STREAM_HEADER_LEN] {
        RawStreamHeader {
            ver: self.ver,
            kind: self.kind.to_u8(),
            session_id: self.session_id,
            generation: self.generation,
        }
        .encode()
    }

    /// R1–R5 逐条校验原始流头；任一步失败即停止并返回对应错误码。
    pub fn validate(
        raw: &RawStreamHeader,
        ctx: &mut StreamContext<'_>,
    ) -> Result<StreamBinding, ProtoError> {
        // R1：Ver 与 Kind。
        let ver_ok = if ctx.negotiation_complete {
            raw.ver == ctx.negotiated_ver
        } else {
            raw.ver >> 8 == u16::from(crate::frame::PROTO_MAJOR)
        };
        if !ver_ok {
            return Err(ProtoError::UnsupportedVersion {
                expected: if ctx.negotiation_complete {
                    ctx.negotiated_ver
                } else {
                    crate::frame::PROTO_VER_1_0
                },
                found: raw.ver,
            });
        }
        let kind = StreamKind::from_u8(raw.kind)?;
        if !ctx.negotiation_complete && kind != StreamKind::Control {
            // 协商完成前只允许首条 Control 流。
            return Err(ProtoError::violation("stream_before_hello"));
        }
        // R5：中继路径收到 Chat 流头。
        ctx.chat_guard.check_stream_header(kind)?;
        // R2 / R3：按流类型绑定代次。
        let mut binding = StreamBinding {
            header: Self::new(raw.ver, kind, raw.session_id, raw.generation),
            transfer: None,
            conn_gen: None,
        };
        match kind {
            StreamKind::FileData => {
                if raw.session_id.is_zero() {
                    return Err(ProtoError::StaleGeneration {
                        frame_generation: raw.generation,
                        active_generation: 0,
                    });
                }
                ctx.sessions.check(&raw.session_id, raw.generation)?;
                binding.transfer = Some((raw.session_id, raw.generation));
            }
            StreamKind::Control | StreamKind::Chat | StreamKind::Probe => {
                if !raw.session_id.is_zero() {
                    return Err(ProtoError::violation(
                        "nonzero_session_id_on_connection_stream",
                    ));
                }
                match ctx.conn_gen {
                    Some(active) if raw.generation < active || raw.generation == 0 => {
                        return Err(ProtoError::StaleGeneration {
                            frame_generation: raw.generation,
                            active_generation: active,
                        });
                    }
                    Some(active) if raw.generation > active => {
                        return Err(ProtoError::violation("conn_gen_ahead_of_accept"));
                    }
                    Some(active) => binding.conn_gen = Some(active),
                    None => {
                        if raw.generation == 0 {
                            return Err(ProtoError::StaleGeneration {
                                frame_generation: 0,
                                active_generation: 0,
                            });
                        }
                    }
                }
            }
        }
        Ok(binding)
    }
}
