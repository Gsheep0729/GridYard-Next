// SPDX-License-Identifier: MIT OR Apache-2.0
//! `DEC-019` 6 位 SAS 派生（规格 02 §3.3）。
//!
//! `exporter = TLS 1.3 Exporter(label = "EXPORTER-GridYard-SAS", context = 空, length = 32)`（由 `rustls`
//! 侧导出，本 crate 只接收导出结果）；
//! `input = exporter ‖ min(pk_local, pk_peer) ‖ max(pk_local, pk_peer)`（两把 `32 B` Ed25519 公钥按
//! 字节字典序排序，保证双方派生结果一致）；`h = BLAKE3(input)`；
//! `SAS = u64::from_be_bytes(h[0..8]) % 1_000_000`（64 位取模偏差可忽略）。

use crate::json_scalar::Hex64;

/// Exporter 标签。
pub const SAS_EXPORTER_LABEL: &str = "EXPORTER-GridYard-SAS";
/// Exporter 输出长度（字节）。
pub const SAS_EXPORTER_LEN: usize = 32;
/// SAS 取模基数（十进制 6 位）。
pub const SAS_MODULUS: u64 = 1_000_000;
/// 连续错 3 次进入冷却的阈值。
pub const PAIRING_MAX_FAILURES: u32 = 3;
/// 冷却时长（毫秒，单调时钟）。
pub const PAIRING_COOLDOWN_MS: u64 = 60_000;

/// SAS 派生的中间量与结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SasDerivation {
    /// `h = BLAKE3(input)`。
    pub hash: Hex64,
    /// `u64::from_be_bytes(h[0..8])`。
    pub u64_prefix: u64,
    /// `u64_prefix % 1_000_000`。
    pub sas: u32,
}

impl SasDerivation {
    /// 6 位十进制文本（前导补零）。
    pub fn sas_text(&self) -> String {
        format!("{:06}", self.sas)
    }
}

/// 由 exporter 与双方公钥派生 SAS。`pk_local`/`pk_peer` 传入顺序不影响结果。
pub fn derive_sas(exporter: &[u8; 32], pk_local: &[u8; 32], pk_peer: &[u8; 32]) -> SasDerivation {
    let (lo, hi) = if pk_local <= pk_peer {
        (pk_local, pk_peer)
    } else {
        (pk_peer, pk_local)
    };
    let mut hasher = blake3::Hasher::new();
    hasher.update(exporter);
    hasher.update(lo);
    hasher.update(hi);
    let hash = hasher.finalize();
    let mut prefix = [0u8; 8];
    prefix.copy_from_slice(&hash.as_bytes()[..8]);
    let u64_prefix = u64::from_be_bytes(prefix);
    let sas = u32::try_from(u64_prefix % SAS_MODULUS).unwrap_or(0);
    SasDerivation {
        hash: Hex64::from_bytes(*hash.as_bytes()),
        u64_prefix,
        sas,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_vector() {
        // 规格 02 §3.3：exporter = 32×0x11、pk_a = 32×0x01、pk_b = 32×0x02。
        let d = derive_sas(&[0x11; 32], &[0x01; 32], &[0x02; 32]);
        assert_eq!(
            d.hash.to_hex_string(),
            "b873acdf8360333559d2585c60d216891d2c38cf5fc87c34ec854a8766405c6f"
        );
        assert_eq!(d.u64_prefix, 13_291_157_001_282_270_005);
        assert_eq!(d.sas, 270_005);
        assert_eq!(d.sas_text(), "270005");
        // 参数顺序无关；相同公钥亦可派生。
        assert_eq!(derive_sas(&[0x11; 32], &[0x02; 32], &[0x01; 32]), d);
        let same = derive_sas(&[0x11; 32], &[0x05; 32], &[0x05; 32]);
        assert!(same.sas < 1_000_000);
    }
}
