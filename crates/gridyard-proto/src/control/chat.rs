// SPDX-License-Identifier: MIT OR Apache-2.0
//! 聊天与发现帧（规格 01 §6：`ChatMsg` / `ChatAck` / `DiscoPing` / `DiscoPong`）。
//!
//! 聊天属连接级 `Chat` 流，不入传输状态机；`DEC-016` 守卫见 [`crate::chat_guard`]。

use serde::{Deserialize, Serialize};

use super::ControlMessage;
use crate::error::ProtoError;
use crate::json_scalar::u64_decimal;
use crate::msg_type::MsgType;

/// `ChatMsg.content_type`：`v1.0` 恒为 `text/plain`。
pub const CONTENT_TYPE_TEXT_PLAIN: &str = "text/plain";
/// 带 UUID（`msg_id`/`reply_to`）的字符数。
pub const UUID_LEN: usize = 36;
/// `ChatMsg.body` 最大 UTF-8 字节数（64 KiB）。
pub const MAX_CHAT_BODY_BYTES: usize = 65_536;

/// `ChatAck.status`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ChatAckStatus {
    /// 已送达并落库（绝不表已读）。
    #[serde(rename = "Delivered")]
    Delivered,
    /// `msg_id` 重复。
    #[serde(rename = "Duplicate")]
    Duplicate,
}

/// `ChatMsg`（双向，仅 `Chat` 流）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatMsg {
    /// 小写带连字符 UUID；幂等去重键。
    pub msg_id: String,
    /// UTC 毫秒时间戳（十进制字符串）。
    #[serde(with = "u64_decimal")]
    pub utc_ms: u64,
    /// 内容类型（`v1.0` 恒 `text/plain`）。
    pub content_type: String,
    /// 消息体。
    pub body: String,
    /// 被回复消息的 UUID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
}

/// `ChatAck`（接收方 → 发送方，仅 `Chat` 流）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatAck {
    /// 对应的 `msg_id`。
    pub msg_id: String,
    /// 送达状态。
    pub status: ChatAckStatus,
}

/// 校验小写带连字符 UUID：`8-4-4-4-12` 位小写 hex。
pub fn is_lowercase_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != UUID_LEN {
        return false;
    }
    b.iter().enumerate().all(|(i, &c)| match i {
        8 | 13 | 18 | 23 => c == b'-',
        _ => c.is_ascii_digit() || (b'a'..=b'f').contains(&c),
    })
}

impl ControlMessage for ChatMsg {
    const MSG_TYPE: MsgType = MsgType::ChatMsg;

    fn validate(&self) -> Result<(), ProtoError> {
        if self.content_type != CONTENT_TYPE_TEXT_PLAIN {
            return Err(ProtoError::violation("chat_content_type"));
        }
        if !is_lowercase_uuid(&self.msg_id) {
            return Err(ProtoError::violation("chat_msg_id"));
        }
        if let Some(reply) = &self.reply_to
            && !is_lowercase_uuid(reply)
        {
            return Err(ProtoError::violation("chat_reply_to"));
        }
        if self.body.len() > MAX_CHAT_BODY_BYTES || self.body.contains('\0') {
            return Err(ProtoError::violation("chat_body"));
        }
        Ok(())
    }
}

impl ControlMessage for ChatAck {
    const MSG_TYPE: MsgType = MsgType::ChatAck;

    fn validate(&self) -> Result<(), ProtoError> {
        if !is_lowercase_uuid(&self.msg_id) {
            return Err(ProtoError::violation("chat_msg_id"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "0f2e7d3a-1b4c-4e5f-8a9b-0c1d2e3f4a5b";

    #[test]
    fn uuid_format() {
        assert!(is_lowercase_uuid(UUID));
        for bad in [
            "0F2E7D3A-1b4c-4e5f-8a9b-0c1d2e3f4a5b",
            "0f2e7d3a1b4c4e5f8a9b0c1d2e3f4a5b",
            "0f2e7d3a-1b4c-4e5f-8a9b-0c1d2e3f4a5g",
            "",
        ] {
            assert!(!is_lowercase_uuid(bad));
        }
    }

    #[test]
    fn chat_round_trip() {
        use crate::error_code::ErrorCode;
        let rp = [0u8; 32];
        let json = format!(
            r#"{{"msg_id":"{UUID}","utc_ms":"18446744073709551615","content_type":"text/plain","body":"hi"}}"#
        );
        let m = ChatMsg::from_payload(json.as_bytes(), &rp).unwrap();
        assert_eq!(m.utc_ms, u64::MAX);
        assert_eq!(m.to_payload().unwrap(), json.as_bytes());
        let bad = json.replace("text/plain", "text/html");
        assert_eq!(
            ChatMsg::from_payload(bad.as_bytes(), &rp)
                .unwrap_err()
                .code(),
            ErrorCode::ProtocolViolation
        );
        let bad = json.replace(UUID, "nope");
        assert_eq!(
            ChatMsg::from_payload(bad.as_bytes(), &rp)
                .unwrap_err()
                .code(),
            ErrorCode::ProtocolViolation
        );
        let ack = format!(r#"{{"msg_id":"{UUID}","status":"Delivered"}}"#);
        assert!(ChatAck::from_payload(ack.as_bytes(), &rp).is_ok());
        let bad = ack.replace("Delivered", "Read");
        assert_eq!(
            ChatAck::from_payload(bad.as_bytes(), &rp)
                .unwrap_err()
                .code(),
            ErrorCode::CodecError
        );
    }

    #[test]
    fn chat_body_limits_and_content_rules() {
        use crate::error_code::ErrorCode;
        let msg = |body: String| ChatMsg {
            msg_id: UUID.to_owned(),
            utc_ms: 1,
            content_type: CONTENT_TYPE_TEXT_PLAIN.to_owned(),
            body,
            reply_to: None,
        };
        assert!(msg(String::new()).validate().is_ok());
        assert!(msg("line1\nline2\r\nline3".to_owned()).validate().is_ok());
        assert!(msg("a".repeat(MAX_CHAT_BODY_BYTES)).validate().is_ok());
        let utf8_exact = format!("{}a", "中".repeat(21_845));
        assert_eq!(utf8_exact.len(), MAX_CHAT_BODY_BYTES);
        assert!(msg(utf8_exact).validate().is_ok());
        assert_eq!(
            msg("a".repeat(MAX_CHAT_BODY_BYTES + 1))
                .validate()
                .unwrap_err()
                .code(),
            ErrorCode::ProtocolViolation
        );
        assert_eq!(
            msg("hello\0world".to_owned())
                .validate()
                .unwrap_err()
                .code(),
            ErrorCode::ProtocolViolation
        );
    }
}
