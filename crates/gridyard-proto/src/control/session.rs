// SPDX-License-Identifier: MIT OR Apache-2.0
//! 连接级会话帧（规格 01 §6：`SessionOpen` / `SessionAccept`）与路径层级、聊天中继策略枚举。
//!
//! `generation ≥ 1` 的单调性校验（`NonMonotonicGeneration`）在 [`crate::generation::ConnGenRegistry`] 执行。

use serde::{Deserialize, Serialize};

use super::ControlMessage;
use crate::error::ProtoError;
use crate::json_scalar::{Hex64, u64_decimal};
use crate::msg_type::MsgType;

/// `SessionOpen.path_tier`：本端连通引擎给出的层级（四值）。
#[allow(clippy::enum_variant_names, reason = "取值由 FROZEN 规格逐字钉死")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LinkTier {
    /// 直连。
    #[serde(rename = "Tier0Direct")]
    Tier0Direct,
    /// 打洞直连。
    #[serde(rename = "Tier1HolePunch")]
    Tier1HolePunch,
    /// 对等中继。
    #[serde(rename = "Tier2PeerRelay")]
    Tier2PeerRelay,
    /// 校内服中继。
    #[serde(rename = "Tier3ServerRelay")]
    Tier3ServerRelay,
}

impl LinkTier {
    /// 全部四个取值。
    pub const ALL: [LinkTier; 4] = [
        LinkTier::Tier0Direct,
        LinkTier::Tier1HolePunch,
        LinkTier::Tier2PeerRelay,
        LinkTier::Tier3ServerRelay,
    ];

    /// 是否为中继路径（`DEC-016` 路径判定的「本端连通引擎」一半）。
    pub const fn is_relay(self) -> bool {
        matches!(self, LinkTier::Tier2PeerRelay | LinkTier::Tier3ServerRelay)
    }

    /// 线上取值。
    pub const fn as_str(self) -> &'static str {
        match self {
            LinkTier::Tier0Direct => "Tier0Direct",
            LinkTier::Tier1HolePunch => "Tier1HolePunch",
            LinkTier::Tier2PeerRelay => "Tier2PeerRelay",
            LinkTier::Tier3ServerRelay => "Tier3ServerRelay",
        }
    }
}

/// R3 诊断的 `selectedTier`（含不可达终点 `Tier4Unreachable`，规格 02 §5）。
#[allow(clippy::enum_variant_names, reason = "取值由 FROZEN 规格逐字钉死")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PathTier {
    /// 直连。
    #[serde(rename = "Tier0Direct")]
    Tier0Direct,
    /// 打洞直连。
    #[serde(rename = "Tier1HolePunch")]
    Tier1HolePunch,
    /// 对等中继。
    #[serde(rename = "Tier2PeerRelay")]
    Tier2PeerRelay,
    /// 校内服中继。
    #[serde(rename = "Tier3ServerRelay")]
    Tier3ServerRelay,
    /// 全部路径未建连。
    #[serde(rename = "Tier4Unreachable")]
    Tier4Unreachable,
}

impl From<LinkTier> for PathTier {
    fn from(tier: LinkTier) -> Self {
        match tier {
            LinkTier::Tier0Direct => PathTier::Tier0Direct,
            LinkTier::Tier1HolePunch => PathTier::Tier1HolePunch,
            LinkTier::Tier2PeerRelay => PathTier::Tier2PeerRelay,
            LinkTier::Tier3ServerRelay => PathTier::Tier3ServerRelay,
        }
    }
}

/// `DEC-016` 路径分类：本端连通引擎层级与 `SessionOpen.path_tier` 任一为中继即按中继处理。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PathClass {
    /// 直连（`T0`/`T1`）。
    Direct,
    /// 中继（`T2`/`T3`）。
    Relay,
}

impl PathClass {
    /// 由层级推导。
    pub const fn from_tier(tier: LinkTier) -> Self {
        if tier.is_relay() {
            PathClass::Relay
        } else {
            PathClass::Direct
        }
    }

    /// 合并本端判定与对端声明：任一为中继即中继。
    pub const fn combine(local: PathClass, peer: PathClass) -> Self {
        match (local, peer) {
            (PathClass::Relay, _) | (_, PathClass::Relay) => PathClass::Relay,
            (PathClass::Direct, PathClass::Direct) => PathClass::Direct,
        }
    }

    /// 是否为中继。
    pub const fn is_relay(self) -> bool {
        matches!(self, PathClass::Relay)
    }
}

/// 聊天中继策略开关（默认 `Forbid`）。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ChatRelayPolicy {
    /// 禁止经中继聊天（α/β 恒发）。
    #[default]
    #[serde(rename = "Forbid")]
    Forbid,
    /// 允许经中继聊天。
    #[serde(rename = "Allow")]
    Allow,
}

impl ChatRelayPolicy {
    /// 生效策略：仅双方均为 `Allow` 时为 `Allow`，否则 `Forbid`。
    ///
    /// α/β 构建恒发 `Forbid`，因此收到 `Allow` 也按 `Forbid` 处理。
    pub const fn effective(local: Self, peer: Self) -> Self {
        match (local, peer) {
            (ChatRelayPolicy::Allow, ChatRelayPolicy::Allow) => ChatRelayPolicy::Allow,
            _ => ChatRelayPolicy::Forbid,
        }
    }

    /// 线上取值。
    pub const fn as_str(self) -> &'static str {
        match self {
            ChatRelayPolicy::Forbid => "Forbid",
            ChatRelayPolicy::Allow => "Allow",
        }
    }
}

/// `SessionOpen`（发起方 → 应答方）：绑定 `conn_gen`，承载 `DEC-016` 策略开关。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionOpen {
    /// 发起方提议的连接级代次（`≥ 1`，十进制字符串）。
    #[serde(with = "u64_decimal")]
    pub generation: u64,
    /// 发起方 `PeerId`。
    pub peer_id: Hex64,
    /// 设备名（≤ 64 B）。
    pub device_name: String,
    /// 发起方连通层级。
    pub path_tier: LinkTier,
    /// 发起方聊天中继策略（α/β 恒发 `Forbid`）。
    pub chat_relay_policy: ChatRelayPolicy,
}

/// `SessionAccept`（应答方 → 发起方）：回显生效 `conn_gen`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionAccept {
    /// 生效的连接级代次（十进制字符串）。
    #[serde(with = "u64_decimal")]
    pub generation: u64,
    /// 应答方聊天中继策略。
    pub chat_relay_policy: ChatRelayPolicy,
}

impl ControlMessage for SessionOpen {
    const MSG_TYPE: MsgType = MsgType::SessionOpen;

    fn validate(&self) -> Result<(), ProtoError> {
        if self.device_name.len() > crate::control::hello::MAX_DEVICE_NAME_BYTES {
            return Err(ProtoError::violation("session_open_device_name"));
        }
        Ok(())
    }
}

impl ControlMessage for SessionAccept {
    const MSG_TYPE: MsgType = MsgType::SessionAccept;

    fn validate(&self) -> Result<(), ProtoError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_default_and_effective() {
        assert_eq!(ChatRelayPolicy::default(), ChatRelayPolicy::Forbid);
        assert_eq!(
            ChatRelayPolicy::effective(ChatRelayPolicy::Forbid, ChatRelayPolicy::Allow),
            ChatRelayPolicy::Forbid
        );
        assert_eq!(
            ChatRelayPolicy::effective(ChatRelayPolicy::Allow, ChatRelayPolicy::Allow),
            ChatRelayPolicy::Allow
        );
        assert!(
            serde_json::to_string(&ChatRelayPolicy::Forbid)
                .unwrap()
                .contains("Forbid")
        );
    }

    #[test]
    fn session_open_round_trip_and_u64_string() {
        let rp = [0u8; 32];
        let json = br#"{"generation":"18446744073709551615","peer_id":"0101010101010101010101010101010101010101010101010101010101010101","device_name":"PC","path_tier":"Tier2PeerRelay","chat_relay_policy":"Forbid"}"#;
        let m = SessionOpen::from_payload(json, &rp).unwrap();
        assert_eq!(m.generation, u64::MAX);
        assert_eq!(m.to_payload().unwrap(), json);
        let err = SessionOpen::from_payload(br#"{"generation":1}"#, &rp).unwrap_err();
        assert_eq!(err.code(), crate::error_code::ErrorCode::CodecError);
        // 截断的 JSON → 语法错误 → CodecError。
        let err = SessionOpen::from_payload(&json[..json.len() - 1], &rp).unwrap_err();
        assert_eq!(err.code(), crate::error_code::ErrorCode::CodecError);
        assert_eq!(
            PathClass::from_tier(LinkTier::Tier1HolePunch),
            PathClass::Direct
        );
        assert_eq!(
            PathClass::from_tier(LinkTier::Tier3ServerRelay),
            PathClass::Relay
        );
    }
}
