// SPDX-License-Identifier: MIT OR Apache-2.0
//! JSON 标量规则（规格 01 §1.4）：`u64` 一律十进制数字符串；`u16`/`u32`/`bool`/枚举用 JSON 原生类型；
//! 字节串一律小写 hex。
//!
//! hex newtype 在 serde 反序列化阶段即校验长度与小写；违约的 serde 错误文本以
//! [`FIELD_VIOLATION_MARKER`] 开头，供控制帧解码层把「字段格式违约」（`ProtocolViolation`）
//! 与「JSON 结构解析失败」（`CodecError`）区分开。

use core::fmt;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

/// 字段级违约在 serde 错误文本中的前缀标记。
pub const FIELD_VIOLATION_MARKER: &str = "GY_FIELD_VIOLATION:";

/// `u64` ↔ 十进制数字符串的 serde 模块（与 `DEC-021` 的 IPC 口径统一，规避 2^53 精度丢失）。
///
/// 用法：`#[serde(with = "gridyard_proto::json_scalar::u64_decimal")] field: u64`。
pub mod u64_decimal {
    use super::*;

    /// 序列化为十进制字符串。
    pub fn serialize<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(value)
    }

    /// 从十进制字符串解析（非字符串类型交由 serde 报类型错误）。
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        struct U64StrVisitor;

        impl de::Visitor<'_> for U64StrVisitor {
            type Value = u64;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a decimal string holding a u64")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<u64, E> {
                v.parse::<u64>().map_err(|_| {
                    E::custom(format!(
                        "{FIELD_VIOLATION_MARKER}not a u64 decimal string: len={}",
                        v.len()
                    ))
                })
            }
        }

        deserializer.deserialize_str(U64StrVisitor)
    }
}

/// `Option<u64>` ↔ 可选十进制数字符串的 serde 模块（缺失或 `null` 均为 `None`）。
///
/// 用法：`#[serde(default, with = "gridyard_proto::json_scalar::u64_decimal_opt",
///           skip_serializing_if = "Option::is_none")] field: Option<u64>`。
pub mod u64_decimal_opt {
    use super::*;

    /// `Some` 序列化为十进制字符串，`None` 序列化为 `null`。
    pub fn serialize<S: Serializer>(value: &Option<u64>, serializer: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(v) => u64_decimal::serialize(v, serializer),
            None => serializer.serialize_none(),
        }
    }

    /// 从可选十进制字符串解析（`null`、缺失或十进制字符串）。
    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<u64>, D::Error> {
        struct OptU64StrVisitor;

        impl<'de> de::Visitor<'de> for OptU64StrVisitor {
            type Value = Option<u64>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("null or a decimal string holding a u64")
            }

            fn visit_none<E: de::Error>(self) -> Result<Option<u64>, E> {
                Ok(None)
            }

            fn visit_unit<E: de::Error>(self) -> Result<Option<u64>, E> {
                Ok(None)
            }

            fn visit_some<D: Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<Option<u64>, D::Error> {
                u64_decimal::deserialize(deserializer).map(Some)
            }
        }

        deserializer.deserialize_option(OptU64StrVisitor)
    }
}

/// 单个小写 hex 字符的数值；仅接受 `0-9a-f`。
const fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

/// 把 `N` 字节编码为 `2N` 个小写 hex 字符追加到 `out`。
pub fn encode_hex_into(bytes: &[u8], out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for &b in bytes {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 0x0f)]));
    }
}

/// 严格解析 `2 * N` 位小写 hex 为 `N` 字节。
pub fn decode_hex<const N: usize>(s: &str) -> Option<[u8; N]> {
    let bytes = s.as_bytes();
    if bytes.len() != N * 2 {
        return None;
    }
    let mut out = [0u8; N];
    for (i, slot) in out.iter_mut().enumerate() {
        let hi = hex_val(bytes[i * 2])?;
        let lo = hex_val(bytes[i * 2 + 1])?;
        *slot = (hi << 4) | lo;
    }
    Some(out)
}

/// 定长字节串 newtype：线上为 `2 * N` 位**小写** hex（`hex32` = [`SessionId`]，`hex64` = [`Hex64`]）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FixedHex<const N: usize>([u8; N]);

impl<const N: usize> Default for FixedHex<N> {
    fn default() -> Self {
        Self([0u8; N])
    }
}

/// 16 B 字节串（`session_id`，32 位小写 hex）。
pub type SessionId = FixedHex<16>;

/// 32 B 字节串（哈希、公钥、`PeerId`、MAC，64 位小写 hex）。
pub type Hex64 = FixedHex<32>;

impl<const N: usize> FixedHex<N> {
    /// 由原始字节构造。
    pub const fn from_bytes(bytes: [u8; N]) -> Self {
        Self(bytes)
    }

    /// 借用原始字节。
    pub const fn as_bytes(&self) -> &[u8; N] {
        &self.0
    }

    /// 取出原始字节。
    pub const fn to_bytes(self) -> [u8; N] {
        self.0
    }

    /// 由小写 hex 字符串解析；长度或大小写不符返回 `None`。
    pub fn from_hex(s: &str) -> Option<Self> {
        decode_hex::<N>(s).map(Self)
    }

    /// 是否全零。
    pub fn is_zero(&self) -> bool {
        self.0.iter().all(|&b| b == 0)
    }

    /// 小写 hex 字符串。
    pub fn to_hex_string(&self) -> String {
        let mut s = String::with_capacity(N * 2);
        encode_hex_into(&self.0, &mut s);
        s
    }
}

impl<const N: usize> fmt::Debug for FixedHex<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex_string())
    }
}

impl<const N: usize> fmt::Display for FixedHex<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex_string())
    }
}

impl<const N: usize> Serialize for FixedHex<N> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de, const N: usize> Deserialize<'de> for FixedHex<N> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct HexVisitor<const M: usize>;

        impl<const M: usize> de::Visitor<'_> for HexVisitor<M> {
            type Value = FixedHex<M>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "a {M}-byte lowercase hex string")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<FixedHex<M>, E> {
                FixedHex::<M>::from_hex(v).ok_or_else(|| {
                    E::custom(format!(
                        "{FIELD_VIOLATION_MARKER}not {M} lowercase hex bytes: len={}",
                        v.len()
                    ))
                })
            }
        }

        deserializer.deserialize_str(HexVisitor::<N>)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip_is_strict() {
        let sid = SessionId::from_hex("000102030405060708090a0b0c0d0e0f").unwrap();
        assert_eq!(sid.to_hex_string(), "000102030405060708090a0b0c0d0e0f");
        assert!(SessionId::from_hex("000102030405060708090A0B0C0D0E0F").is_none());
        assert!(SessionId::from_hex("000102030405060708090a0b0c0d0e").is_none());
        assert!(SessionId::from_hex("000102030405060708090a0b0c0d0egg").is_none());
        assert!(SessionId::default().is_zero());
        let json = serde_json::to_string(&sid).unwrap();
        assert_eq!(json, "\"000102030405060708090a0b0c0d0e0f\"");
        let err = serde_json::from_str::<SessionId>("\"zz\"").unwrap_err();
        assert!(err.to_string().starts_with(FIELD_VIOLATION_MARKER));
    }

    #[test]
    fn u64_decimal_round_trip() {
        #[derive(Serialize, Deserialize, PartialEq, Debug)]
        struct S {
            #[serde(with = "u64_decimal")]
            n: u64,
            #[serde(
                default,
                with = "u64_decimal_opt",
                skip_serializing_if = "Option::is_none"
            )]
            m: Option<u64>,
        }
        let s = S {
            n: u64::MAX,
            m: None,
        };
        assert_eq!(
            serde_json::to_string(&s).unwrap(),
            "{\"n\":\"18446744073709551615\"}"
        );
        let back: S = serde_json::from_str("{\"n\":\"18446744073709551615\",\"m\":null}").unwrap();
        assert_eq!(back, s);
        let big: S = serde_json::from_str("{\"n\":\"8\",\"m\":\"9007199254740993\"}").unwrap();
        assert_eq!(big.m, Some(9_007_199_254_740_993));
        let err = serde_json::from_str::<S>("{\"n\":8}").unwrap_err();
        assert!(!err.to_string().starts_with(FIELD_VIOLATION_MARKER));
        let err = serde_json::from_str::<S>("{\"n\":\"8x\"}").unwrap_err();
        assert!(err.to_string().starts_with(FIELD_VIOLATION_MARKER));
    }
}
