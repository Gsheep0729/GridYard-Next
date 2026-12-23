// SPDX-License-Identifier: MIT OR Apache-2.0
//! 门户配置与对外信息。
//!
//! 安全参数（`PIN` 重试、锁定时长、会话时限、兼容档时长等）是 `FROZEN` 常量，**不是**配置项；
//! 仅测试可经 `#[cfg(test)]` / 仅测试可用的时钟注入覆盖，严禁为凑绿修改生产常量。

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

use gridyard_proto::ErrorCode;

use crate::error::PortalError;

/// 连续错 `PIN` 上限：达到即锁定。
pub const PIN_MAX_FAILURES: u32 = 5;
/// `PIN` 锁定时长（`60 s`）。
pub const PIN_LOCK_DURATION_MS: u64 = 60_000;
/// 会话滑动闲置超时（`15 min`，逐会话）。
pub const SESSION_IDLE_TIMEOUT_MS: u64 = 900_000;
/// 会话绝对上限（`12 h`）。
pub const SESSION_ABSOLUTE_TIMEOUT_MS: u64 = 43_200_000;
/// 吊销 / `generation` 变更后关闭全部 `WS` 的宽限上限（`100 ms`）。
pub const WS_CLOSE_GRACE_MS: u64 = 100;
/// 单条 `WS` 连接 Close 握手的等待上限（须严格小于 [`WS_CLOSE_GRACE_MS`]；超时直接断开）。
pub const WS_CLOSE_HANDSHAKE_MS: u64 = 40;
/// `HTTP` 兼容档单次开启最长时长（`10 min`）。
pub const COMPAT_HTTP_MAX_MS: u64 = 600_000;
/// 兼容档关闭时的有界停监听时长（`2 s`）。
pub const COMPAT_HTTP_STOP_BUDGET_MS: u64 = 2_000;
/// `HTTPS` 监听器换端口 / 停机时的有界停监听时长（`2 s`）。
pub const HTTPS_STOP_BUDGET_MS: u64 = 2_000;
/// `TLS` 握手并发上限（防队头阻塞）。
pub const TLS_HANDSHAKE_CONCURRENCY: usize = 16;
/// 单次 `TLS` 握手超时（`5 s`）。
pub const TLS_HANDSHAKE_TIMEOUT_MS: u64 = 5_000;
/// 非上传请求体上限（`1024 B`）。
pub const MAX_SMALL_BODY_BYTES: usize = 1024;
/// 非上传请求体读取超时（`3 s`）。
pub const SMALL_BODY_TIMEOUT_MS: u64 = 3_000;
/// `/upload` 的 `Content-Length` 合法区间上限（`4_000_000_000 B`）。
pub const MAX_UPLOAD_BYTES: u64 = 4_000_000_000;
/// 并发上传槽数。
pub const UPLOAD_SLOTS: usize = 1;
/// `WS` 单帧消息上限（`4096 B`）。
pub const WS_MAX_MESSAGE_BYTES: usize = 4096;
/// 半成品清理时限（`≤ 500 ms`）。
pub const PART_CLEANUP_MS: u64 = 500;
/// `HTTP` 兼容档开启的精确确认串。
pub const COMPAT_CONFIRMATION_STRING: &str = "I_ACKNOWLEDGE_NO_ENCRYPTION_AND_NO_SECURE_CONTEXT";
/// 服务端回选的 `WS` 子协议。
pub const WS_SUBPROTOCOL: &str = "gridyard-portal.v1";
/// 承载令牌的 `WS` 子协议前缀（完整形式 `gridyard-portal-token.v1.<token>`）。
pub const WS_TOKEN_SUBPROTOCOL_PREFIX: &str = "gridyard-portal-token.v1.";
/// 默认监听端口（与 `app_preferences.web_portal_port` 默认值一致）。
pub const DEFAULT_PORT: u16 = 8443;
/// 监听端口合法区间下界（特权端口之外）。
pub const MIN_LISTEN_PORT: u16 = 1024;
/// 监听端口合法区间上界。
pub const MAX_LISTEN_PORT: u16 = 65_535;
/// `HTTP` 兼容档明文端口的建议固定值（`compat_listen_port = 0` 时由系统自动分配，仅建议测试 / 无头使用）。
pub const DEFAULT_COMPAT_PORT: u16 = 8080;
/// `/upload` 承载文件名的请求头（值为百分号编码的 `UTF-8` 文件名；`WP-08` 前端对接点）。
pub const UPLOAD_FILE_NAME_HEADER: &str = "x-gridyard-file-name";
/// 文件名 `UTF-8` 字节上限（常见文件系统 `NAME_MAX = 255`）。
pub const MAX_UPLOAD_FILE_NAME_BYTES: usize = 255;
/// `<host>.local` 的字节上限（`DNS` 名 `253`）。
pub const MAX_HOST_LOCAL_NAME_BYTES: usize = 253;
/// `Host` 值的字节上限。
pub const MAX_HOST_HEADER_BYTES: usize = 255;
/// 桌面事件广播通道容量（慢消费者滞后时按 `Lagged` 丢弃旧事件，不阻塞 Actor）。
pub const EVENT_CHANNEL_CAPACITY: usize = 256;
/// `WS` 客户端事件广播通道容量。
pub const WS_EVENT_CHANNEL_CAPACITY: usize = 256;
/// 上传进度事件的最小字节间隔（避免每个网络分块一条事件）。
pub const UPLOAD_PROGRESS_INTERVAL_BYTES: u64 = 4 * 1024 * 1024;

/// 门户启动配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortalConfig {
    /// 应用数据目录（`secrets.json` 与 `web-portal/tls-key.pem` 的根；必须已存在且为真实目录）。
    pub app_data_dir: PathBuf,
    /// `HTTPS` 监听端口（`1024..=65535`）；仅 `test-util` + 回环地址允许 `0` 临时端口。
    pub listen_port: u16,
    /// 监听的本机 `IP`（通常 `0.0.0.0` / `::` 监听全部接口；无头与测试传回环地址）。
    pub bind_ip: IpAddr,
    /// 上传落盘的接收目录（由后端校验；上传最终文件经无覆盖原子发布到此；必须已存在且为真实目录）。
    pub receive_dir: PathBuf,
    /// 放行的 `Host` 精确值（单值精确匹配，通常为各 `LAN IP:端口` 与 `<host>.local:端口`）。
    /// 端口部分在 `ChangePort` 时自动改写；此外门户总是额外放行由 `lan_addrs` / `host_local_name`
    /// 与当前端口推导出的 `Host`。
    pub allowed_hosts: Vec<String>,
    /// 写入证书 `SAN` 的本机全部 `LAN IP`（`IPv4` / `IPv6`）。
    pub lan_addrs: Vec<IpAddr>,
    /// `<host>.local`（写入 `SAN`；`None` 表示不添加）。
    pub host_local_name: Option<String>,
    /// `HTTP` 兼容档明文端口（`1024..=65535` 且 ≠ `listen_port`；`0` = 由系统自动分配，仅建议
    /// 测试 / 无头使用；出厂默认不监听，该端口仅在 `POST /compat` 精确确认后才开始监听）。
    pub compat_listen_port: u16,
}

impl PortalConfig {
    /// 校验配置：端口区间、地址、名称长度与字符。返回的 `detail` 不含路径。
    pub fn validate(&self) -> Result<(), PortalError> {
        let invalid = |what: &str| {
            PortalError::new(
                ErrorCode::ProtocolViolation,
                format!("invalid portal configuration: {what}"),
            )
        };
        #[cfg(feature = "test-util")]
        let ephemeral_test_listener = self.listen_port == 0 && self.bind_ip.is_loopback();
        #[cfg(not(feature = "test-util"))]
        let ephemeral_test_listener = false;
        if !ephemeral_test_listener
            && !(MIN_LISTEN_PORT..=MAX_LISTEN_PORT).contains(&self.listen_port)
        {
            return Err(invalid("listen_port"));
        }
        if self.compat_listen_port != 0
            && (!(MIN_LISTEN_PORT..=MAX_LISTEN_PORT).contains(&self.compat_listen_port)
                || self.compat_listen_port == self.listen_port)
        {
            return Err(invalid("compat_listen_port"));
        }
        if self.bind_ip.is_multicast() {
            return Err(invalid("bind_ip"));
        }
        if self.lan_addrs.is_empty() && self.host_local_name.is_none() {
            return Err(invalid("lan_addrs and host_local_name are both empty"));
        }
        if self
            .lan_addrs
            .iter()
            .any(|ip| ip.is_multicast() || ip.is_unspecified())
        {
            return Err(invalid("lan_addrs"));
        }
        if let Some(name) = &self.host_local_name
            && (name.is_empty()
                || name.len() > MAX_HOST_LOCAL_NAME_BYTES
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
                || name.starts_with('.')
                || name.ends_with('.')
                || name.contains(".."))
        {
            return Err(invalid("host_local_name"));
        }
        if self.allowed_hosts.iter().any(|host| {
            host.is_empty()
                || host.len() > MAX_HOST_HEADER_BYTES
                || !host.bytes().all(|b| b.is_ascii_graphic())
        }) {
            return Err(invalid("allowed_hosts"));
        }
        Ok(())
    }

    /// 由 `LAN IP` / `<host>.local` 与端口推导出的 `Host` 精确值（含调用方给的 `allowed_hosts`，
    /// 端口已改写为 `port`；排序去重）。
    #[must_use]
    pub fn effective_allowed_hosts(
        &self,
        lan_addrs: &[IpAddr],
        host_local_name: Option<&str>,
        port: u16,
    ) -> Vec<String> {
        let mut hosts: Vec<String> = allowed_hosts_for(lan_addrs, host_local_name, port);
        for extra in &self.allowed_hosts {
            hosts.push(replace_host_port(extra, port));
        }
        hosts.sort();
        hosts.dedup();
        hosts
    }
}

/// 统一裸主机名与已带 `.local` 的名称，保证证书 SAN、桌面信息和 Host 白名单使用同一名称。
pub(crate) fn canonical_local_name(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    if name.ends_with(".local") {
        name
    } else {
        format!("{name}.local")
    }
}

/// 由 `LAN IP` / `<host>.local` 与端口推导出的 `Host` 精确值（`IPv6` 字面量按 `[addr]:port`）。
#[must_use]
pub fn allowed_hosts_for(
    lan_addrs: &[IpAddr],
    host_local_name: Option<&str>,
    port: u16,
) -> Vec<String> {
    let mut hosts: Vec<String> = lan_addrs
        .iter()
        .map(|ip| host_with_port(ip, port))
        .collect();
    if let Some(name) = host_local_name {
        hosts.push(format!("{}:{port}", canonical_local_name(name)));
    }
    hosts
}

/// `Host` 头形式：`IPv4` → `ip:port`，`IPv6` → `[ip]:port`。
#[must_use]
pub fn host_with_port(ip: &IpAddr, port: u16) -> String {
    SocketAddr::new(*ip, port).to_string()
}

/// 把调用方给的 `Host` 值的端口改写为 `port`（无端口的原样追加）。
#[must_use]
pub fn replace_host_port(host: &str, port: u16) -> String {
    if let Some((head, _)) = host.rsplit_once(':')
        && (!head.contains(':') || (head.starts_with('[') && head.ends_with(']')))
    {
        return format!("{head}:{port}");
    }
    format!("{host}:{port}")
}

/// 门户对外信息（供桌面端展示）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortalInfo {
    /// 门户访问地址（`https://<ip>:<port>`，每个 `LAN IP` 一条）。
    pub urls: Vec<String>,
    /// 证书 `DER` 的 `SHA-256`，64 位小写 hex（桌面端与门户页按 `4×4×4` 完整展示，零截断）。
    pub fingerprint_hex: String,
    /// `HTTPS` 监听端口。
    pub port: u16,
    /// 「本地桌面端即本次 Web 互传终点」声明所对应的展示主机名。
    pub display_host: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn base() -> PortalConfig {
        PortalConfig {
            app_data_dir: PathBuf::from("/nonexistent"),
            listen_port: 8443,
            bind_ip: IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            receive_dir: PathBuf::from("/nonexistent"),
            allowed_hosts: vec![],
            lan_addrs: vec![IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 20))],
            host_local_name: Some("desk".to_owned()),
            compat_listen_port: 8080,
        }
    }

    #[test]
    fn validation_rejects_bad_values() {
        assert!(base().validate().is_ok());
        let mut config = base();
        config.listen_port = 80;
        assert!(config.validate().is_err());
        let mut config = base();
        config.compat_listen_port = 8443;
        assert!(config.validate().is_err());
        let mut config = base();
        config.compat_listen_port = 0;
        assert!(config.validate().is_ok());
        let mut config = base();
        config.host_local_name = Some("bad..name".to_owned());
        assert!(config.validate().is_err());
        let mut config = base();
        config.lan_addrs.clear();
        config.host_local_name = None;
        assert!(config.validate().is_err());
        let mut config = base();
        config.allowed_hosts = vec!["has space:1".to_owned()];
        assert!(config.validate().is_err());
    }

    #[test]
    fn host_derivation_and_port_rewrite() {
        let ip4 = IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 20));
        let ip6 = IpAddr::V6(std::net::Ipv6Addr::LOCALHOST);
        assert_eq!(host_with_port(&ip4, 8443), "192.168.1.20:8443");
        assert_eq!(host_with_port(&ip6, 8443), "[::1]:8443");
        assert_eq!(
            allowed_hosts_for(&[ip4], Some("desk"), 8443),
            vec!["192.168.1.20:8443", "desk.local:8443"]
        );
        assert_eq!(
            replace_host_port("example.lan:9000", 8443),
            "example.lan:8443"
        );
        assert_eq!(replace_host_port("[::1]:9000", 8443), "[::1]:8443");
        assert_eq!(replace_host_port("bare", 8443), "bare:8443");
        let config = base();
        let hosts = config.effective_allowed_hosts(&[ip4, ip6], Some("desk"), 9000);
        assert_eq!(
            hosts,
            vec!["192.168.1.20:9000", "[::1]:9000", "desk.local:9000"]
        );
    }
}
