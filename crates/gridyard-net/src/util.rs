// SPDX-License-Identifier: MIT OR Apache-2.0
//! 内部小工具：时钟、脱敏标识与地址分类。

use std::net::IpAddr;
use std::time::{SystemTime, UNIX_EPOCH};

use gridyard_proto::json_scalar::encode_hex_into;

use crate::api::PeerId;

/// Unix 纪元毫秒（时钟早于纪元按 `0`）。
pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// 脱敏对端标识：`peer:<前 8 位 hex>`（规格 `02` §5 的唯一允许形态）。
pub(crate) fn peer_prefix(peer_id: &PeerId) -> String {
    let mut out = String::with_capacity(14);
    out.push_str("peer:");
    let bytes = peer_id.as_bytes();
    encode_hex_into(&bytes[..4], &mut out);
    out
}

/// 地址是否属于「留域」范围：回环 / 私网 / 链路本地 / ULA。
#[must_use]
pub fn is_lan_or_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                return true;
            }
            if let Some(mapped) = v6.to_ipv4() {
                return mapped.is_loopback() || mapped.is_private() || mapped.is_link_local();
            }
            v6.is_loopback() || v6.is_unique_local() || (v6.segments()[0] & 0xffc0 == 0xfe80)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    #[test]
    fn peer_prefix_is_first_8_hex() {
        let id = PeerId::from_bytes([0xab; 32]);
        assert_eq!(peer_prefix(&id), "peer:abababab");
    }

    #[test]
    fn lan_classification() {
        for lan in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.1.9",
            "169.254.3.4",
            "::1",
            "fd00::1",
            "fe80::1",
            "[::ffff:127.0.0.1]:1",
        ] {
            let addr: SocketAddr = if lan.contains('[') {
                lan.parse().unwrap()
            } else {
                SocketAddr::new(lan.parse::<IpAddr>().unwrap(), 1)
            };
            assert!(is_lan_or_loopback(addr.ip()), "{lan}");
        }
        for public in [
            "8.8.8.8",
            "2001:4860:4860::8888",
            "1.1.1.1",
            "192.0.2.9",
            "0.0.0.0",
        ] {
            let addr = SocketAddr::new(public.parse::<IpAddr>().unwrap(), 1);
            assert!(!is_lan_or_loopback(addr.ip()), "{public}");
        }
    }
}
