// SPDX-License-Identifier: MIT OR Apache-2.0
//! 协议层错误类型 [`ProtoError`]：每个错误精确映射到 `02` §2.2 的一个规范错误码。
//!
//! `Display` **只输出规范码**与脱敏的数值上下文（规格 02 §1：禁止向 UI 输出 Rust `Debug`
//! 字符串或底层错误文本）；`IoError`/`CodecError` 携带的底层错误仅作为 `source` 保留给脱敏日志。

use thiserror::Error;

use crate::error_code::ErrorCode;
use crate::state_machine::TransferState;

/// 协议层错误。
#[derive(Debug, Error)]
pub enum ProtoError {
    /// 流头魔数/长度/结构非法或头部截断。
    #[error("BadFrameHeader")]
    BadFrameHeader,
    /// 帧头或流头 `Ver` 不符：`Hello` 只校验主版本，其余须等于协商值。
    #[error("UnsupportedVersion: expected {expected:#06x}, found {found:#06x}")]
    UnsupportedVersion {
        /// 期望的版本值（协商值或主版本）。
        expected: u16,
        /// 实际读到的版本值。
        found: u16,
    },
    /// `MsgType` 码位未分配或 `StreamKind` 未知。
    #[error("InvalidMsgType: {raw:#06x}")]
    InvalidMsgType {
        /// 原始码位（`StreamKind` 以 `u16` 承载）。
        raw: u16,
    },
    /// 字段级违约；`reason` 为静态标识符（绝不含对端载荷）。
    #[error("ProtocolViolation: {reason}")]
    ProtocolViolation {
        /// 静态原因标识符。
        reason: &'static str,
    },
    /// `Len` 超过该帧类型上限。
    #[error("PayloadTooLarge: {len} > {limit}")]
    PayloadTooLarge {
        /// 声明的载荷长度。
        len: u64,
        /// 该类型的上限。
        limit: u64,
    },
    /// 打开代次为 0 或不大于已见最高代次。
    #[error("NonMonotonicGeneration: attempted {attempted}, highest {highest}")]
    NonMonotonicGeneration {
        /// 被拒绝的代次。
        attempted: u64,
        /// 已见最高代次。
        highest: u64,
    },
    /// 迟到或零代次的帧与流头（静默丢弃）。
    #[error("StaleGeneration: got {frame_generation}, active {active_generation}")]
    StaleGeneration {
        /// 帧或流头携带的代次。
        frame_generation: u64,
        /// 当前活跃代次。
        active_generation: u64,
    },
    /// 终态会话收到迟到帧或流头（静默丢弃）。
    #[error("TerminalSession")]
    TerminalSession,
    /// 非法状态转移；状态保持不变。
    #[error("InvalidTransition: {from} + {event}")]
    InvalidTransition {
        /// 当前状态。
        from: TransferState,
        /// 触发事件的静态名称。
        event: &'static str,
    },
    /// 中继路径出现聊天（`DEC-016`）。
    #[error("ChatRelayForbidden")]
    ChatRelayForbidden,
    /// 块或整文件 `blake3` 校验不一致。
    #[error("DigestMismatch")]
    DigestMismatch,
    /// `rel_path` 不安全；`reason` 为静态标识符。
    #[error("UnsafePath: {reason}")]
    UnsafePath {
        /// 静态原因标识符。
        reason: &'static str,
    },
    /// 控制帧 JSON 解析或序列化失败（非 `Hello`）；底层文本仅进脱敏日志。
    #[error("CodecError")]
    Codec(#[source] serde_json::Error),
    /// 底层读写失败或流失同步；底层文本仅进脱敏日志。
    #[error("IoError")]
    Io(#[source] std::io::Error),
    /// 解码器已流失同步（半帧或拒收后），拒绝在失同步流上续读。
    #[error("IoError: stream desynced")]
    StreamDesync,
}

impl ProtoError {
    /// 对应的规范错误码。
    pub fn code(&self) -> ErrorCode {
        match self {
            ProtoError::BadFrameHeader => ErrorCode::BadFrameHeader,
            ProtoError::UnsupportedVersion { .. } => ErrorCode::UnsupportedVersion,
            ProtoError::InvalidMsgType { .. } => ErrorCode::InvalidMsgType,
            ProtoError::ProtocolViolation { .. } => ErrorCode::ProtocolViolation,
            ProtoError::PayloadTooLarge { .. } => ErrorCode::PayloadTooLarge,
            ProtoError::NonMonotonicGeneration { .. } => ErrorCode::NonMonotonicGeneration,
            ProtoError::StaleGeneration { .. } => ErrorCode::StaleGeneration,
            ProtoError::TerminalSession => ErrorCode::TerminalSession,
            ProtoError::InvalidTransition { .. } => ErrorCode::InvalidTransition,
            ProtoError::ChatRelayForbidden => ErrorCode::ChatRelayForbidden,
            ProtoError::DigestMismatch => ErrorCode::DigestMismatch,
            ProtoError::UnsafePath { .. } => ErrorCode::UnsafePath,
            ProtoError::Codec(_) => ErrorCode::CodecError,
            ProtoError::Io(_) | ProtoError::StreamDesync => ErrorCode::IoError,
        }
    }

    /// 便捷构造：字段级违约。
    pub fn violation(reason: &'static str) -> Self {
        ProtoError::ProtocolViolation { reason }
    }
}

impl From<std::io::Error> for ProtoError {
    fn from(e: std::io::Error) -> Self {
        ProtoError::Io(e)
    }
}

impl From<serde_json::Error> for ProtoError {
    fn from(e: serde_json::Error) -> Self {
        ProtoError::Codec(e)
    }
}

/// 相等性：同变体且可比字段相等；`Io`/`Codec` 的底层错误文本不参与比较。
impl PartialEq for ProtoError {
    fn eq(&self, other: &Self) -> bool {
        use ProtoError::*;
        match (self, other) {
            (BadFrameHeader, BadFrameHeader)
            | (TerminalSession, TerminalSession)
            | (ChatRelayForbidden, ChatRelayForbidden)
            | (DigestMismatch, DigestMismatch)
            | (StreamDesync, StreamDesync)
            | (Codec(_), Codec(_))
            | (Io(_), Io(_)) => true,
            (
                UnsupportedVersion {
                    expected: a,
                    found: b,
                },
                UnsupportedVersion {
                    expected: c,
                    found: d,
                },
            ) => a == c && b == d,
            (PayloadTooLarge { len: a, limit: b }, PayloadTooLarge { len: c, limit: d })
            | (
                NonMonotonicGeneration {
                    attempted: a,
                    highest: b,
                },
                NonMonotonicGeneration {
                    attempted: c,
                    highest: d,
                },
            )
            | (
                StaleGeneration {
                    frame_generation: a,
                    active_generation: b,
                },
                StaleGeneration {
                    frame_generation: c,
                    active_generation: d,
                },
            ) => a == c && b == d,
            (InvalidMsgType { raw: a }, InvalidMsgType { raw: b }) => a == b,
            (ProtocolViolation { reason: a }, ProtocolViolation { reason: b })
            | (UnsafePath { reason: a }, UnsafePath { reason: b }) => a == b,
            (InvalidTransition { from: a, event: b }, InvalidTransition { from: c, event: d }) => {
                a == c && b == d
            }
            _ => false,
        }
    }
}

impl Eq for ProtoError {}

/// 校验载荷长度不超过该类型上限；`usize` 无法无损转换为 `u64` 时同样按 `PayloadTooLarge` 处理。
pub(crate) fn check_payload_len(len: usize, limit: u32) -> Result<(), ProtoError> {
    let len_u64 = u64::try_from(len);
    if !matches!(len_u64, Ok(l) if l <= u64::from(limit)) {
        return Err(ProtoError::PayloadTooLarge {
            len: len_u64.unwrap_or(u64::MAX),
            limit: u64::from(limit),
        });
    }
    Ok(())
}
