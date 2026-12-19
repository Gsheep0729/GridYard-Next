// SPDX-License-Identifier: MIT OR Apache-2.0
//! 配对帧（规格 01 §6：`PairReq` / `PairRsp`）。
//!
//! 一期仅 `Sas6`/`Fingerprint`；`Spake2Pake` 归 `Phase 2`，收到一律 `accepted=false`（由 `gridyard-core`
//! 的配对流程判定，本 crate 只提供线模型）。`spake2_msg`/`key_confirm_mac` 为 `Phase 2` 不透明载荷。

use serde::{Deserialize, Serialize};

use super::ControlMessage;
use crate::error::ProtoError;
use crate::error_code::ErrorCode;
use crate::json_scalar::Hex64;
use crate::msg_type::MsgType;

/// `Phase 2` 不透明字符串字段的字符上限（实现取值，防止无界分配；载荷仍受帧上限约束）。
pub const MAX_OPAQUE_FIELD_CHARS: usize = 1_024;

/// 配对方法。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PairMethod {
    /// 6 位 SAS 比对。
    #[serde(rename = "Sas6")]
    Sas6,
    /// 完整 64-hex 指纹核验。
    #[serde(rename = "Fingerprint")]
    Fingerprint,
    /// SPAKE2 PAKE（`Phase 2`）。
    #[serde(rename = "Spake2Pake")]
    Spake2Pake,
}

/// `PairReq`（发起方 → 对端）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairReq {
    /// 配对方法。
    pub method: PairMethod,
    /// 发起方 `PeerId`。
    pub peer_id: Hex64,
    /// `Phase 2` 不透明载荷。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spake2_msg: Option<String>,
    /// `Phase 2` 不透明载荷。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_confirm_mac: Option<String>,
}

/// `PairRsp`（对端 → 发起方）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairRsp {
    /// 配对方法。
    pub method: PairMethod,
    /// 应答方 `PeerId`。
    pub peer_id: Hex64,
    /// 是否接受；SAS 单次失败即断会话（`SasMismatch`）。
    pub accepted: bool,
    /// 可选原因。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// 可选错误码（如 `SasMismatch`、`PairingCooldownLocked`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<ErrorCode>,
}

fn check_opaque(field: Option<&String>, reason: &'static str) -> Result<(), ProtoError> {
    match field {
        Some(s) if s.chars().count() > MAX_OPAQUE_FIELD_CHARS => Err(ProtoError::violation(reason)),
        _ => Ok(()),
    }
}

impl ControlMessage for PairReq {
    const MSG_TYPE: MsgType = MsgType::PairReq;

    fn validate(&self) -> Result<(), ProtoError> {
        check_opaque(self.spake2_msg.as_ref(), "pair_req_spake2_msg")?;
        check_opaque(self.key_confirm_mac.as_ref(), "pair_req_key_confirm_mac")
    }
}

impl ControlMessage for PairRsp {
    const MSG_TYPE: MsgType = MsgType::PairRsp;

    fn validate(&self) -> Result<(), ProtoError> {
        super::check_max_bytes(
            self.reason.as_deref(),
            super::MAX_REASON_BYTES,
            "pair_rsp_reason_too_long",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PID: &str = "0101010101010101010101010101010101010101010101010101010101010101";

    #[test]
    fn pair_round_trip() {
        let rp = [0u8; 32];
        let req = PairReq {
            method: PairMethod::Sas6,
            peer_id: Hex64::from_hex(PID).unwrap(),
            spake2_msg: None,
            key_confirm_mac: None,
        };
        let payload = req.to_payload().unwrap();
        assert_eq!(
            &payload,
            format!("{{\"method\":\"Sas6\",\"peer_id\":\"{PID}\"}}").as_bytes()
        );
        assert_eq!(PairReq::from_payload(&payload, &rp).unwrap(), req);
        let rsp = PairRsp {
            method: PairMethod::Sas6,
            peer_id: Hex64::from_hex(PID).unwrap(),
            accepted: false,
            reason: None,
            error_code: Some(ErrorCode::SasMismatch),
        };
        let payload = rsp.to_payload().unwrap();
        assert_eq!(PairRsp::from_payload(&payload, &rp).unwrap(), rsp);
        assert!(
            String::from_utf8(payload)
                .unwrap()
                .contains("\"error_code\":\"SasMismatch\"")
        );
        // 未知错误码 → Unknown 兜底；越界错误码 → ProtocolViolation。
        let unknown = br#"{"method":"Fingerprint","peer_id":"0101010101010101010101010101010101010101010101010101010101010101","accepted":false,"error_code":"SomethingNew"}"#;
        let m = PairRsp::from_payload(unknown, &rp).unwrap();
        assert_eq!(
            m.error_code,
            Some(ErrorCode::Unknown("SomethingNew".into()))
        );
        let bad = String::from_utf8(unknown.to_vec())
            .unwrap()
            .replace("SomethingNew", "X".repeat(65).as_str());
        assert_eq!(
            PairRsp::from_payload(bad.as_bytes(), &rp)
                .unwrap_err()
                .code(),
            ErrorCode::ProtocolViolation
        );
    }
}
