// SPDX-License-Identifier: MIT OR Apache-2.0
//! 中继票据与协调帧（规格 01 §6：`RelayInvite` / `RelayJoin` / `RelayReady` / `Coord` / `Dcutr`）。
//!
//! 双角色一次性 HMAC 票据（`RelayTicket`）的 MAC 规范串与密钥分发属 `T-011`；`Coord` 归 `Phase 1.5`、
//! `Dcutr` 归 `Phase 2`，其 `op` 载荷细则未冻结，本 crate 只保证信封：`op` 为字符串，
//! 其余顶层键原样收进 `payload`（**不**做 per-op schema 校验，也不启用 `deny_unknown_fields`）。

use serde::{Deserialize, Serialize};

use super::ControlMessage;
use crate::error::ProtoError;
use crate::json_scalar::{Hex64, SessionId, u64_decimal};
use crate::msg_type::MsgType;

/// 票据角色。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RelayRole {
    /// 发送端。
    #[serde(rename = "sender")]
    Sender,
    /// 接收端。
    #[serde(rename = "receiver")]
    Receiver,
}

/// `RelayTicket`：HMAC-SHA256、一次性。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayTicket {
    /// 绑定的传输会话标识。
    pub session_id: SessionId,
    /// 票据标识（重放检测键）。
    pub ticket_id: String,
    /// 允许的角色。
    pub role: RelayRole,
    /// 过期时刻（Unix 毫秒，十进制字符串）。
    #[serde(with = "u64_decimal")]
    pub expires_at_ms: u64,
    /// HMAC-SHA256（32 B 小写 hex）。
    pub mac_hex: Hex64,
}

/// `RelayInvite`（中继宿主 → 受邀端点）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayInvite {
    /// 中继地址。
    pub relay_addr: String,
    /// 一次性票据。
    pub ticket: RelayTicket,
}

/// `RelayJoin`（端点 → 中继宿主）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayJoin {
    /// 提交的票据。
    pub ticket: RelayTicket,
    /// 声明的角色。
    pub claimed_role: RelayRole,
}

/// `RelayReady`（中继宿主 → 端点）：此后仅盲转发单层 E2E TLS 密文。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayReady {
    /// 已接受的票据标识。
    pub ticket_id: String,
    /// 已确认的角色。
    pub role: RelayRole,
}

/// `Coord`（端点 ↔ 校内服，`Phase 1.5`）信封。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Coord {
    /// 操作名。
    pub op: String,
    /// 随 `op` 的载荷（未冻结，原样透传）。
    #[serde(flatten)]
    pub payload: serde_json::Map<String, serde_json::Value>,
}

/// `Dcutr`（端点 ↔ 端点/辅助节点，`Phase 2`）信封。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dcutr {
    /// 操作名。
    pub op: String,
    /// 随 `op` 的载荷（未冻结，原样透传）。
    #[serde(flatten)]
    pub payload: serde_json::Map<String, serde_json::Value>,
}

impl ControlMessage for RelayInvite {
    const MSG_TYPE: MsgType = MsgType::RelayInvite;

    fn validate(&self) -> Result<(), ProtoError> {
        Ok(())
    }
}

impl ControlMessage for RelayJoin {
    const MSG_TYPE: MsgType = MsgType::RelayJoin;

    fn validate(&self) -> Result<(), ProtoError> {
        Ok(())
    }
}

impl ControlMessage for RelayReady {
    const MSG_TYPE: MsgType = MsgType::RelayReady;

    fn validate(&self) -> Result<(), ProtoError> {
        Ok(())
    }
}

impl ControlMessage for Coord {
    const MSG_TYPE: MsgType = MsgType::Coord;

    fn validate(&self) -> Result<(), ProtoError> {
        Ok(())
    }
}

impl ControlMessage for Dcutr {
    const MSG_TYPE: MsgType = MsgType::Dcutr;

    fn validate(&self) -> Result<(), ProtoError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_round_trip() {
        let rp = [0u8; 32];
        let ticket = RelayTicket {
            session_id: SessionId::from_hex("000102030405060708090a0b0c0d0e0f").unwrap(),
            ticket_id: "t-1".into(),
            role: RelayRole::Sender,
            expires_at_ms: 1_700_000_000_000,
            mac_hex: Hex64::from_bytes([9u8; 32]),
        };
        let invite = RelayInvite {
            relay_addr: "peer-relay.example:35100".into(),
            ticket,
        };
        let json = invite.to_payload().unwrap();
        assert_eq!(RelayInvite::from_payload(&json, &rp).unwrap(), invite);
        let text = String::from_utf8(json).unwrap();
        assert!(text.contains("\"expires_at_ms\":\"1700000000000\""));
        assert!(text.contains("\"role\":\"sender\""));
    }

    #[test]
    fn coord_envelope_keeps_op_payload() {
        let rp = [0u8; 32];
        let coord =
            Coord::from_payload(br#"{"op":"x","a":1,"nested":{"b":[true,null]}}"#, &rp).unwrap();
        assert_eq!(coord.op, "x");
        assert_eq!(coord.payload["a"], 1);
        let json: serde_json::Value = serde_json::from_slice(&coord.to_payload().unwrap()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"op":"x","a":1,"nested":{"b":[true,null]}})
        );
        // op 缺失或非字符串 → CodecError。
        for bad in [&br#"{"a":1}"#[..], &br#"{"op":1}"#[..], &b"[]"[..]] {
            assert_eq!(
                Coord::from_payload(bad, &rp).unwrap_err().code(),
                crate::error_code::ErrorCode::CodecError
            );
        }
    }
}
