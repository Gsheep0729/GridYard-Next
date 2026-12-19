// SPDX-License-Identifier: MIT OR Apache-2.0
//! 发现帧（规格 01 §6：`DiscoPing` / `DiscoPong`）。
//!
//! 在 UDP 上为无流头的独立数据报（`10 B` 帧头 + JSON，总长 ≤ `1034 B`，`Flags = 0`）；
//! 接收方一律视为**未认证宣告**，仅用于收集候选，不触发任何状态变更。

use serde::{Deserialize, Serialize};

use super::ControlMessage;
use crate::error::ProtoError;
use crate::json_scalar::{FixedHex, u64_decimal};
use crate::msg_type::MsgType;

/// `tx_id`：12 B（24 位小写 hex）。
pub type TxId = FixedHex<12>;

/// `DiscoPing`（UDP 宣告 / `Probe` 流）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscoPing {
    /// 事务标识。
    pub tx_id: TxId,
    /// 发送方单调时钟纳秒（十进制字符串）。
    #[serde(with = "u64_decimal")]
    pub sent_at_mono_ns: u64,
}

/// `DiscoPong`（UDP 单播应答 / `Probe` 流）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscoPong {
    /// 对应的事务标识。
    pub tx_id: TxId,
    /// 应答方单调时钟纳秒（十进制字符串）。
    #[serde(with = "u64_decimal")]
    pub sent_at_mono_ns: u64,
    /// 观察到的发起方地址。
    pub observed_addr: String,
}

impl ControlMessage for DiscoPing {
    const MSG_TYPE: MsgType = MsgType::DiscoPing;

    fn validate(&self) -> Result<(), ProtoError> {
        Ok(())
    }
}

impl ControlMessage for DiscoPong {
    const MSG_TYPE: MsgType = MsgType::DiscoPong;

    fn validate(&self) -> Result<(), ProtoError> {
        super::check_max_bytes(
            Some(self.observed_addr.as_str()),
            super::MAX_OBSERVED_ADDR_BYTES,
            "disco_pong_observed_addr_too_long",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disco_round_trip() {
        let rp = [0u8; 32];
        let ping = DiscoPing {
            tx_id: TxId::from_hex("000102030405060708090a0b").unwrap(),
            sent_at_mono_ns: 42,
        };
        let json = ping.to_payload().unwrap();
        assert_eq!(
            &json,
            b"{\"tx_id\":\"000102030405060708090a0b\",\"sent_at_mono_ns\":\"42\"}"
        );
        assert_eq!(DiscoPing::from_payload(&json, &rp).unwrap(), ping);
        let pong = DiscoPong {
            tx_id: ping.tx_id,
            sent_at_mono_ns: 43,
            observed_addr: "[fe80::1]:35100".into(),
        };
        let json = pong.to_payload().unwrap();
        assert_eq!(DiscoPong::from_payload(&json, &rp).unwrap(), pong);
        // UDP 数据报上限：10 B 帧头 + 1024 B 载荷 = 1034 B。
        assert_eq!(
            crate::frame::FRAME_HEADER_LEN + crate::msg_type::MAX_PROBE_PAYLOAD as usize,
            1_034
        );
    }
}
