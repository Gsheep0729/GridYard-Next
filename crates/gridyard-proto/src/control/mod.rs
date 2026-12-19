// SPDX-License-Identifier: MIT OR Apache-2.0
//! 控制帧 serde 模型（规格 01 §5–§6）。
//!
//! 全部控制帧 `deny_unknown_fields`，**唯独 `Hello` 宽松**（未知字段忽略、已定义字段严格）。
//! JSON 标量规则见 [`crate::json_scalar`]。解码顺序：先校验载荷长度 ≤ 该类型上限，再 serde 解析，
//! 最后做字段级 [`ControlMessage::validate`]。
//!
//! 错误码口径：
//! - 非 `Hello` 帧：JSON 结构解析失败（类型错误、缺字段、未知字段、语法错误）→ `CodecError`；
//!   已定义字段的格式违约（hex 长度/大小写、`u64` 字符串、错误码越界）与字段级约束 → `ProtocolViolation`。
//! - `Hello` 帧：任何已定义字段违约 → `ProtocolViolation`；主版本不符 → `UnsupportedVersion`。

use serde::{Serialize, de::DeserializeOwned};

use crate::error::ProtoError;
use crate::json_scalar::{FIELD_VIOLATION_MARKER, SessionId};
use crate::msg_type::MsgType;

pub mod chat;
pub mod disco;
pub mod hello;
pub mod pair;
pub mod relay;
pub mod session;
pub mod transfer;

pub use chat::{ChatAck, ChatAckStatus, ChatMsg};
pub use disco::{DiscoPing, DiscoPong};
pub use hello::{Hello, HelloNegotiation};
pub use pair::{PairMethod, PairReq, PairRsp};
pub use relay::{Coord, Dcutr, RelayInvite, RelayJoin, RelayReady, RelayRole, RelayTicket};
pub use session::{ChatRelayPolicy, LinkTier, PathClass, PathTier, SessionAccept, SessionOpen};
pub use transfer::{
    Cancel, EmptyDirOffer, ErrorFrame, FileEnd, FileFailed, FileOffer, FileVerifyAck, Reject,
    ResumeOffset, TransferDone, TransferDoneAck, TransferReq, TransferRsp,
};

/// 控制帧 `reason` 字段的 UTF-8 字节上限（`DEC-022` / `m7`）。
pub const MAX_REASON_BYTES: usize = 1_024;
/// 控制帧 `Error.detail` 字段的 UTF-8 字节上限（`DEC-022` / `m7`）。
pub const MAX_DETAIL_BYTES: usize = 1_024;
/// `DiscoPong.observed_addr` 字段的 UTF-8 字节上限（`DEC-022` / `m7`）。
pub const MAX_OBSERVED_ADDR_BYTES: usize = 256;

/// 校验可选自由文本字段的 UTF-8 字节长度（超限 → `ProtocolViolation`）。
pub(crate) fn check_max_bytes(
    field: Option<&str>,
    max_bytes: usize,
    reason: &'static str,
) -> Result<(), ProtoError> {
    match field {
        Some(text) if text.len() > max_bytes => Err(ProtoError::violation(reason)),
        _ => Ok(()),
    }
}

/// 控制帧统一契约：线类型码、载荷解码与编码、字段级校验。
pub trait ControlMessage: Sized + Serialize + DeserializeOwned {
    /// 对应的 `MsgType`。
    const MSG_TYPE: MsgType;

    /// 从载荷解码：长度检查 → serde → 字段级校验。
    ///
    /// `tls_rpk` 为 TLS 握手所得 RPK 公钥（仅 `Hello` 用于核对 `pubkey`）。
    fn from_payload(payload: &[u8], tls_rpk: &[u8; 32]) -> Result<Self, ProtoError> {
        let _ = tls_rpk;
        crate::error::check_payload_len(payload.len(), Self::MSG_TYPE.max_payload())?;
        let msg: Self = serde_json::from_slice(payload).map_err(classify_json_error)?;
        msg.validate()?;
        Ok(msg)
    }

    /// 字段级校验（serde 之后的语义约束）。
    fn validate(&self) -> Result<(), ProtoError>;

    /// 传输会话级帧的 `(session_id, transfer_generation)` 绑定；连接级帧默认 `None`。
    fn transfer_binding(&self) -> Option<(SessionId, u64)> {
        None
    }

    /// 编码为载荷（紧凑 JSON，长度 ≤ 该类型上限）；序列化前先做字段级校验，发送端不会发出
    /// 自己的接收端会拒收的帧。
    fn to_payload(&self) -> Result<Vec<u8>, ProtoError> {
        self.validate()?;
        let payload = serde_json::to_vec(self).map_err(ProtoError::Codec)?;
        crate::error::check_payload_len(payload.len(), Self::MSG_TYPE.max_payload())?;
        Ok(payload)
    }
}

/// 把 serde 错误归类：字段格式违约（错误文本以 [`FIELD_VIOLATION_MARKER`] 开头）→
/// `ProtocolViolation`；其余 JSON 结构解析失败 → `CodecError`。
pub fn classify_json_error(e: serde_json::Error) -> ProtoError {
    if e.to_string().starts_with(FIELD_VIOLATION_MARKER) {
        ProtoError::violation("field_format")
    } else {
        ProtoError::Codec(e)
    }
}

/// 生成 [`ControlFrame`] 的解码/编码实现（变体与线类型一一对应）。
macro_rules! control_messages {
    ($($variant:ident($ty:ident)),* $(,)?) => {
        /// 全部控制帧（`DataChunk` 为二进制数据帧，不在此列）。
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum ControlFrame {
            $(
                #[doc = concat!("`", stringify!($variant), "` 帧，见 [`", stringify!($ty), "`]。")]
                $variant($ty),
            )*
        }

        impl ControlFrame {
            /// 线类型码。
            pub const fn msg_type(&self) -> MsgType {
                match self { $(ControlFrame::$variant(_) => MsgType::$variant,)* }
            }

            /// 按线类型解码载荷（长度检查 → serde → 字段级校验）。
            pub fn decode(msg_type: MsgType, payload: &[u8], tls_rpk: &[u8; 32]) -> Result<Self, ProtoError> {
                match msg_type {
                    $(
                        MsgType::$variant => {
                            Ok(ControlFrame::$variant($ty::from_payload(payload, tls_rpk)?))
                        }
                    )*
                    MsgType::DataChunk => Err(ProtoError::violation("data_chunk_is_not_a_control_frame")),
                }
            }

            /// 编码为载荷。
            pub fn to_payload(&self) -> Result<Vec<u8>, ProtoError> {
                match self { $(ControlFrame::$variant(m) => m.to_payload(),)* }
            }

            /// 传输会话级帧的 `(session_id, transfer_generation)` 绑定；连接级帧为 `None`。
            pub fn transfer_binding(&self) -> Option<(SessionId, u64)> {
                match self {
                    $(ControlFrame::$variant(m) => m.transfer_binding(),)*
                }
            }
        }
    };
}

control_messages! {
    Hello(Hello),
    DiscoPing(DiscoPing),
    DiscoPong(DiscoPong),
    PairReq(PairReq),
    PairRsp(PairRsp),
    TransferReq(TransferReq),
    TransferRsp(TransferRsp),
    SessionOpen(SessionOpen),
    SessionAccept(SessionAccept),
    FileOffer(FileOffer),
    EmptyDirOffer(EmptyDirOffer),
    FileEnd(FileEnd),
    FileVerifyAck(FileVerifyAck),
    TransferDone(TransferDone),
    TransferDoneAck(TransferDoneAck),
    FileFailed(FileFailed),
    Cancel(Cancel),
    Reject(Reject),
    Error(ErrorFrame),
    ChatMsg(ChatMsg),
    ChatAck(ChatAck),
    Coord(Coord),
    Dcutr(Dcutr),
    RelayInvite(RelayInvite),
    RelayJoin(RelayJoin),
    RelayReady(RelayReady),
}

/// 由 [`Frame::header`] 与载荷解码控制帧。
///
/// [`Frame::header`]: crate::frame::Frame
impl ControlFrame {
    /// 解析 `Frame` 的载荷；`DataChunk` 帧返回 `ProtocolViolation`。
    pub fn from_frame(frame: &crate::frame::Frame, tls_rpk: &[u8; 32]) -> Result<Self, ProtoError> {
        Self::decode(frame.header.msg_type, &frame.payload, tls_rpk)
    }

    /// 该帧是否为打开帧（`TransferReq`：允许携带高于活跃代次的新代次）。
    pub const fn is_transfer_open(&self) -> bool {
        matches!(self, ControlFrame::TransferReq(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_control_type_round_trips_through_decode() {
        // 逐类型确认 decode 对未知 JSON 直接报 CodecError（deny_unknown_fields）。
        let rp = [7u8; 32];
        for ty in MsgType::ALL {
            if ty == MsgType::DataChunk || ty == MsgType::Hello {
                continue;
            }
            let err = ControlFrame::decode(ty, b"{\"zzz_unknown\":1}", &rp).unwrap_err();
            assert_eq!(err.code(), crate::error_code::ErrorCode::CodecError, "{ty}");
        }
    }

    #[test]
    fn payload_cap_precedes_json_parse() {
        let rp = [7u8; 32];
        let big = vec![b' '; 1_025];
        let err = Hello::from_payload(&big, &rp).unwrap_err();
        assert_eq!(err.code(), crate::error_code::ErrorCode::PayloadTooLarge);
        let big = vec![b' '; 4_097];
        let err = RelayReady::from_payload(&big, &rp).unwrap_err();
        assert_eq!(err.code(), crate::error_code::ErrorCode::PayloadTooLarge);
        let big = vec![b' '; 1_048_577];
        let err = Cancel::from_payload(&big, &rp).unwrap_err();
        assert_eq!(err.code(), crate::error_code::ErrorCode::PayloadTooLarge);
    }

    #[test]
    fn data_chunk_is_not_a_control_frame() {
        let err = ControlFrame::decode(MsgType::DataChunk, b"", &[0u8; 32]).unwrap_err();
        assert_eq!(err.code(), crate::error_code::ErrorCode::ProtocolViolation);
    }

    #[test]
    fn free_text_field_bounds_enforced() {
        let rp = [0u8; 32];
        let sid = "000102030405060708090a0b0c0d0e0f";
        let ok_reason = "a".repeat(MAX_REASON_BYTES);
        let ok_json =
            format!(r#"{{"session_id":"{sid}","transfer_generation":"1","reason":"{ok_reason}"}}"#);
        assert!(Cancel::from_payload(ok_json.as_bytes(), &rp).is_ok());
        let bad_reason = "a".repeat(MAX_REASON_BYTES + 1);
        let bad_json = format!(
            r#"{{"session_id":"{sid}","transfer_generation":"1","reason":"{bad_reason}"}}"#
        );
        assert_eq!(
            Cancel::from_payload(bad_json.as_bytes(), &rp)
                .unwrap_err()
                .code(),
            crate::error_code::ErrorCode::ProtocolViolation
        );
        let bad_detail = "d".repeat(MAX_DETAIL_BYTES + 1);
        let bad_err = format!(r#"{{"error_code":"IoError","detail":"{bad_detail}"}}"#);
        assert_eq!(
            ErrorFrame::from_payload(bad_err.as_bytes(), &rp)
                .unwrap_err()
                .code(),
            crate::error_code::ErrorCode::ProtocolViolation
        );
        let bad_addr = "1".repeat(MAX_OBSERVED_ADDR_BYTES + 1);
        let bad_pong = format!(
            r#"{{"tx_id":"000102030405060708090a0b","sent_at_mono_ns":"1","observed_addr":"{bad_addr}"}}"#
        );
        assert_eq!(
            DiscoPong::from_payload(bad_pong.as_bytes(), &rp)
                .unwrap_err()
                .code(),
            crate::error_code::ErrorCode::ProtocolViolation
        );
    }
}
