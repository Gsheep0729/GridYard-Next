// SPDX-License-Identifier: MIT OR Apache-2.0
//! 密码学随机源与 hex 工具（规格 `04` §1.3：`SystemRandom` 拒绝采样）。
//!
//! CSPRNG 统一走 `ring::rand::SystemRandom`；读不到随机源即返回错误，绝不退化为时间戳或伪随机。

use ring::rand::{SecureRandom, SystemRandom};

use crate::error::PortalError;

/// PIN 采样上限：`1_000_000 × 4294`，使 `% 1_000_000` 无模偏差。
const PIN_SAMPLE_LIMIT: u32 = 4_294_000_000;
/// 一次性 `PIN` 的位数。
const PIN_DIGITS: usize = 6;
/// `PIN` 的取值个数（`10^6`）。
const PIN_SPACE: u32 = 1_000_000;
/// 采样尝试次数上限（每次成功概率约 `99.96%`，连续失败 `64` 次的概率可忽略）。
const MAX_PIN_ATTEMPTS: u32 = 64;

/// hex 小写字母表。
const HEX: &[u8; 16] = b"0123456789abcdef";

/// 从系统 CSPRNG 读取 `N` 字节。
pub(crate) fn random_bytes<const N: usize>() -> Result<[u8; N], PortalError> {
    let mut out = [0_u8; N];
    SystemRandom::new().fill(&mut out).map_err(|_| {
        PortalError::new(
            gridyard_proto::ErrorCode::IoError,
            "system random source unavailable",
        )
    })?;
    Ok(out)
}

/// 生成一次性 6 位十进制 `PIN`（拒绝采样，`% 1_000_000` 无模偏差，`%06d`）。
pub(crate) fn generate_pin() -> Result<String, PortalError> {
    let rng = SystemRandom::new();
    for _ in 0..MAX_PIN_ATTEMPTS {
        let mut raw = [0_u8; 4];
        rng.fill(&mut raw).map_err(|_| {
            PortalError::new(
                gridyard_proto::ErrorCode::IoError,
                "system random source unavailable",
            )
        })?;
        let sample = u32::from_ne_bytes(raw);
        if let Some(pin) = pin_from_sample(sample) {
            return Ok(format!("{pin:0width$}", width = PIN_DIGITS));
        }
    }
    Err(PortalError::new(
        gridyard_proto::ErrorCode::IoError,
        "pin sampling exhausted",
    ))
}

// 冻结拒绝采样阈值的纯边界；只在采样获准后取模，避免 modulo bias。
fn pin_from_sample(sample: u32) -> Option<u32> {
    (sample < PIN_SAMPLE_LIMIT).then_some(sample % PIN_SPACE)
}

/// 从未被排除的 6 位 PIN 中拒绝采样，保证跨域也不复用现有 PIN。
pub(crate) fn generate_pin_excluding(excluded: &[&str]) -> Result<String, PortalError> {
    for _ in 0..MAX_PIN_ATTEMPTS {
        let candidate = generate_pin()?;
        if !excluded.contains(&candidate.as_str()) {
            return Ok(candidate);
        }
    }
    Err(PortalError::io("pin rotation exhausted"))
}

/// 生成与 `current` 不同的新 `PIN`（至多重试 [`MAX_PIN_ATTEMPTS`] 次）。
#[cfg(test)]
pub(crate) fn generate_pin_different_from(current: &str) -> Result<String, PortalError> {
    generate_pin_excluding(&[current])
}

/// 生成 `256-bit` 逐会话令牌（`32 B`）。
pub(crate) fn generate_token() -> Result<[u8; 32], PortalError> {
    random_bytes::<32>()
}

/// 小写 hex 编码。
pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

/// 解析 64 位小写/大写 hex 为 `32 B`；长度或字符不合法返回 `None`。
pub(crate) fn parse_hex32(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 {
        return None;
    }
    let mut out = [0_u8; 32];
    for (index, slot) in out.iter_mut().enumerate() {
        let hi = hex_nibble(text.as_bytes()[index * 2])?;
        let lo = hex_nibble(text.as_bytes()[index * 2 + 1])?;
        *slot = (hi << 4) | lo;
    }
    Some(out)
}

/// 常量时间比较（`ring::constant_time`，`DEC-022` 钉死的 `ring = "=0.17.14"` 保留项）。
#[allow(
    deprecated,
    reason = "DEC-022：保留钉死版本 ring =0.17.14 的常量时间比较，禁止以普通相等比较替代"
)]
pub(crate) fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    ring::constant_time::verify_slices_are_equal(left, right).is_ok()
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejection_sampling_uses_the_frozen_unbiased_boundary() {
        assert_eq!(super::pin_from_sample(0), Some(0));
        assert_eq!(super::pin_from_sample(999_999), Some(999_999));
        assert_eq!(super::pin_from_sample(1_000_000), Some(0));
        assert_eq!(super::pin_from_sample(4_293_999_999), Some(999_999));
        for rejected in [4_294_000_000, 4_294_000_001, u32::MAX] {
            assert_eq!(super::pin_from_sample(rejected), None);
        }
    }
    use super::*;
    use gridyard_proto::ErrorCode;

    #[test]
    fn pin_is_six_ascii_digits() {
        for _ in 0..64 {
            let pin = generate_pin().expect("pin");
            assert_eq!(pin.len(), PIN_DIGITS);
            assert!(pin.bytes().all(|byte| byte.is_ascii_digit()));
        }
    }

    #[test]
    fn rotated_pin_differs() {
        let first = generate_pin().expect("pin");
        let second = generate_pin_different_from(&first).expect("pin");
        assert_ne!(first, second);
    }

    #[test]
    fn tokens_are_256_bit_and_unique() {
        let a = generate_token().expect("token");
        let b = generate_token().expect("token");
        assert_ne!(a, b);
        assert_eq!(hex_encode(&a).len(), 64);
    }

    #[test]
    fn hex_round_trip_and_rejections() {
        let bytes = [0_u8; 32];
        assert_eq!(hex_encode(&bytes).len(), 64);
        let mixed = "0123456789aF".to_owned() + &"0".repeat(52);
        // 固定 hex 向量独立列出期望字节，不把非零前缀误判为全零。
        let mut decoded = [0_u8; 32];
        decoded[..6].copy_from_slice(&[0x01, 0x23, 0x45, 0x67, 0x89, 0xaf]);
        assert_eq!(parse_hex32(&mixed), Some(decoded));
        assert!(parse_hex32("00").is_none());
        assert!(parse_hex32(&"g".repeat(64)).is_none());
        let value: [u8; 32] = random_bytes().expect("random");
        assert_eq!(parse_hex32(&hex_encode(&value)), Some(value));
    }

    #[test]
    fn error_code_is_io_error() {
        let error = generate_pin().expect("pin always generated here");
        assert_eq!(error.len(), 6);
        assert_eq!(
            PortalError::new(ErrorCode::IoError, "x").code,
            ErrorCode::IoError
        );
    }
}
