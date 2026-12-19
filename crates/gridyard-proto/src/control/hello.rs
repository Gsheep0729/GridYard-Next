// SPDX-License-Identifier: MIT OR Apache-2.0
//! `Hello` 宽松解析与协商（规格 01 §5，`B2-D06` 前向兼容）。
//!
//! `Hello` 是唯一忽略未知字段的控制帧（未知字段不得改变任何语义）；已定义字段的类型、长度与格式
//! 必须合法，且 `pubkey` 必须等于 TLS 握手所得 RPK 公钥，否则 `ProtocolViolation` 并断连；
//! `proto_ver` 主版本非 `0x02` → `UnsupportedVersion`。

use serde::{Deserialize, Serialize};

use super::ControlMessage;
use crate::error::ProtoError;
use crate::json_scalar::Hex64;
use crate::msg_type::MsgType;

/// `caps_bitmask.bit0`：支持 `Flags.bit0` 压缩块。
pub const CAPS_CHUNK_ZSTD: u32 = 1 << 0;
/// `caps_bitmask.bit1`：支持 `resume_offsets`。
pub const CAPS_RESUME: u32 = 1 << 1;
/// `caps_bitmask.bit2`：支持每会话中继聊天开关（α/β 必须发 `0`）。
pub const CAPS_RELAY_CHAT: u32 = 1 << 2;
/// `caps_bitmask.bit3`：支持 QUIC（`Phase 2`，发 `0`）。
pub const CAPS_QUIC: u32 = 1 << 3;
/// `caps_bitmask.bit4`：支持 SPAKE2（`Phase 2`，发 `0`）。
pub const CAPS_SPAKE2: u32 = 1 << 4;
/// 已定义的能力位；未定义位发送 `0`，接收时按 `0` 处理。
pub const CAPS_DEFINED_MASK: u32 =
    CAPS_CHUNK_ZSTD | CAPS_RESUME | CAPS_RELAY_CHAT | CAPS_QUIC | CAPS_SPAKE2;
/// α/β 构建的发送方能力集（`CAPS_RELAY_CHAT` 必须发 `0`）。
pub const CAPS_PHASE1_ALPHA: u32 = CAPS_CHUNK_ZSTD | CAPS_RESUME;

/// `device_name` 字节上限。
pub const MAX_DEVICE_NAME_BYTES: usize = 64;
/// `ipv6_addrs` 条目上限。
pub const MAX_IPV6_ADDRS: usize = 8;

/// `Hello`（连接首帧；唯一宽松解析点）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// 发送方自身版本：高字节主版本，低字节次版本。
    pub proto_ver: u16,
    /// `PeerId = BLAKE3(Ed25519 公钥 32 B)`。
    pub peer_id: Hex64,
    /// Ed25519 公钥；必须等于 TLS 握手所得 RPK。
    pub pubkey: Hex64,
    /// 设备名（≤ 64 B）。
    pub device_name: String,
    /// TCP 监听端口。
    pub tcp_port: u16,
    /// IPv6 地址字面量（≤ 8 条）。
    pub ipv6_addrs: Vec<String>,
    /// 是否为应答方回复。
    pub is_reply: bool,
    /// 能力位。
    pub caps_bitmask: u32,
    /// QUIC 端口（`Phase 2` 前不发；新字段一律 `Option` 且默认不序列化）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quic_port: Option<u16>,
}

impl ControlMessage for Hello {
    const MSG_TYPE: MsgType = MsgType::Hello;

    /// 宽松解析：未知字段忽略；任何已定义字段违约 → `ProtocolViolation`；主版本不符 → `UnsupportedVersion`。
    fn from_payload(payload: &[u8], tls_rpk: &[u8; 32]) -> Result<Self, ProtoError> {
        crate::error::check_payload_len(payload.len(), Self::MSG_TYPE.max_payload())?;
        let msg: Self =
            serde_json::from_slice(payload).map_err(|_| ProtoError::violation("hello_json"))?;
        msg.validate()?;
        if msg.proto_ver >> 8 != u16::from(crate::frame::PROTO_MAJOR) {
            return Err(ProtoError::UnsupportedVersion {
                expected: crate::frame::PROTO_VER_1_0,
                found: msg.proto_ver,
            });
        }
        if msg.pubkey.as_bytes() != tls_rpk {
            return Err(ProtoError::violation("hello_pubkey_mismatch"));
        }
        Ok(msg)
    }

    fn validate(&self) -> Result<(), ProtoError> {
        if self.device_name.len() > MAX_DEVICE_NAME_BYTES {
            return Err(ProtoError::violation("hello_device_name"));
        }
        if self.ipv6_addrs.len() > MAX_IPV6_ADDRS {
            return Err(ProtoError::violation("hello_ipv6_addrs"));
        }
        for addr in &self.ipv6_addrs {
            if !is_ipv6_literal(addr) {
                return Err(ProtoError::violation("hello_ipv6_addr_format"));
            }
        }
        Ok(())
    }
}

/// `ipv6_addrs` 条目的合法格式：IPv6 字面量，可带 zone id（如 `fe80::1%eth0`，zone 为 1..=16 个
/// `[A-Za-z0-9._-]`）。IPv4 字面量、主机名与其余拼写一律拒绝。
fn is_ipv6_literal(s: &str) -> bool {
    let (addr, zone) = match s.split_once('%') {
        Some((a, z)) => (a, Some(z)),
        None => (s, None),
    };
    addr.parse::<std::net::Ipv6Addr>().is_ok()
        && zone.is_none_or(|z| {
            !z.is_empty()
                && z.len() <= 16
                && z.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
}

/// `Hello` 协商结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelloNegotiation {
    /// `(0x02 << 8) | negotiated_minor`：协商后所有帧头与流头的 `Ver`。
    pub negotiated_ver: u16,
    /// `local_caps_bitmask & peer_caps_bitmask`（未定义位按 `0` 处理）。
    pub effective_caps: u32,
}

impl HelloNegotiation {
    /// 协商：`major != 0x02 → UnsupportedVersion`；`minor = min(双方)`；`caps = local & peer`。
    pub fn between(local: &Hello, peer: &Hello) -> Result<Self, ProtoError> {
        let major = u16::from(crate::frame::PROTO_MAJOR);
        if peer.proto_ver >> 8 != major || local.proto_ver >> 8 != major {
            return Err(ProtoError::UnsupportedVersion {
                expected: crate::frame::PROTO_VER_1_0,
                found: peer.proto_ver,
            });
        }
        let minor = (local.proto_ver & 0x00FF).min(peer.proto_ver & 0x00FF);
        Ok(Self {
            negotiated_ver: (major << 8) | minor,
            effective_caps: local.caps_bitmask & peer.caps_bitmask & CAPS_DEFINED_MASK,
        })
    }
}

/// 由 Ed25519 公钥派生 `PeerId = BLAKE3(公钥 32 B)`。
pub fn peer_id_from_pubkey(pubkey: &[u8; 32]) -> Hex64 {
    Hex64::from_bytes(*blake3::hash(pubkey).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOLDEN: &str = r#"{"proto_ver":512,"peer_id":"9515049071ed913149a80d3bb7891fcd4c6c1e3d14ad878939a80f9b9a91e08c","pubkey":"0101010101010101010101010101010101010101010101010101010101010101","device_name":"LAB-PC-04","tcp_port":35100,"ipv6_addrs":[],"is_reply":false,"caps_bitmask":3}"#;
    const RPK: [u8; 32] = [0x01; 32];

    fn local() -> Hello {
        Hello {
            proto_ver: 0x0200,
            peer_id: peer_id_from_pubkey(&[0x02; 32]),
            pubkey: Hex64::from_bytes([0x02; 32]),
            device_name: "LOCAL".into(),
            tcp_port: 1,
            ipv6_addrs: vec![],
            is_reply: false,
            caps_bitmask: 3,
            quic_port: None,
        }
    }

    #[test]
    fn golden_peer_id_is_blake3_of_pubkey() {
        assert_eq!(
            peer_id_from_pubkey(&RPK).to_hex_string(),
            "9515049071ed913149a80d3bb7891fcd4c6c1e3d14ad878939a80f9b9a91e08c"
        );
    }

    #[test]
    fn golden_negotiation() {
        let hello = Hello::from_payload(GOLDEN.as_bytes(), &RPK).unwrap();
        let n = HelloNegotiation::between(&local(), &hello).unwrap();
        assert_eq!(n.negotiated_ver, 0x0200);
        assert_eq!(n.effective_caps, 3);
        // 未知字段不改变语义。
        let with_future = GOLDEN.replace(
            "\"is_reply\"",
            "\"future_field\":{\"a\":[1,2]},\"is_reply\"",
        );
        let hello2 = Hello::from_payload(with_future.as_bytes(), &RPK).unwrap();
        assert_eq!(hello2, hello);
        assert_eq!(HelloNegotiation::between(&local(), &hello2).unwrap(), n);
    }

    #[test]
    fn ipv6_literal_format() {
        for good in [
            "::1",
            "fe80::1",
            "2001:db8::1",
            "fe80::1%eth0",
            "fd00::a%12",
            "::ffff:1.2.3.4",
        ] {
            assert!(is_ipv6_literal(good), "{good}");
        }
        for bad in [
            "",
            "not-an-address",
            "192.168.1.1",
            "pc.local",
            "fe80::1%",
            "fe80::1%a b",
            "fe80::1%%x",
            "fe80::1%eth0:35100",
            "[fe80::1]",
            "fe80::1%eth0extraeth0extra",
        ] {
            assert!(!is_ipv6_literal(bad), "{bad}");
        }
    }

    #[test]
    fn violations() {
        use crate::error_code::ErrorCode;
        let bad_version = GOLDEN.replace("\"proto_ver\":512", "\"proto_ver\":768");
        assert_eq!(
            Hello::from_payload(bad_version.as_bytes(), &RPK)
                .unwrap_err()
                .code(),
            ErrorCode::UnsupportedVersion
        );
        let bad_hex = GOLDEN.replace("95150490", "ZZ150490");
        assert_eq!(
            Hello::from_payload(bad_hex.as_bytes(), &RPK)
                .unwrap_err()
                .code(),
            ErrorCode::ProtocolViolation
        );
        assert_eq!(
            Hello::from_payload(GOLDEN.as_bytes(), &[0x09; 32])
                .unwrap_err()
                .code(),
            ErrorCode::ProtocolViolation
        );
        for raw in [
            &GOLDEN.as_bytes()[..40],
            b"{\"proto_ver\":512}",
            b"\xff\xfe",
            b"[]",
            b"null",
            b"{\"proto_ver\":\"512\"",
        ] {
            assert_eq!(
                Hello::from_payload(raw, &RPK).unwrap_err().code(),
                ErrorCode::ProtocolViolation,
                "{raw:?}"
            );
        }
    }
}
