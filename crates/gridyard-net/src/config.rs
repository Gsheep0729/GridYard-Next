// SPDX-License-Identifier: MIT OR Apache-2.0
//! 节点配置与 `OPEN-03` 连通引擎参数。
//!
//! 参数 schema 与合法边界已冻结（规格 `01` §12）；默认值为 `OPEN-03` 初值，`GA` 以 `P0-A` 校园实网
//! 校准后锁定，执行代理不得擅改默认数值。

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// 单候选连接超时（`OPEN-03` 初值 `3 s`）。
pub const CANDIDATE_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// Happy Eyeballs 交替间隔（`OPEN-03` 初值 `250 ms`）。
pub const HAPPY_EYEBALLS_INTERVAL: Duration = Duration::from_millis(250);
/// `T0` 直连总预算（`OPEN-03` 初值 `8 s`）。
pub const T0_TOTAL_BUDGET: Duration = Duration::from_secs(8);
/// `T2` 中继建链预算（`OPEN-03` 初值 `10 s`）。
pub const T2_SETUP_BUDGET: Duration = Duration::from_secs(10);
/// 探测包速率上限（`32 pkt/s`，规格 `01` §12 留域底线）。
pub const PROBE_MAX_PKT_PER_SEC: u32 = 32;
/// 单次探测超时上限（`≤ 3 s`）。
pub const PROBE_PER_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(3);
/// 中继配额：待配对空闲超时（`P0-M5` / `P0-M8` 实测语义）。
pub const RELAY_PENDING_IDLE: Duration = Duration::from_secs(30);
/// 中继配额：清扫周期。
pub const RELAY_SWEEP_PERIOD: Duration = Duration::from_millis(200);
/// 中继配额：每条腿的转发缓冲上限。
pub const RELAY_FORWARD_BUFFER_BYTES: usize = 64 * 1024;
/// 中继票据默认有效期。
pub const RELAY_TICKET_TTL: Duration = Duration::from_secs(60);
/// 中继同时转发的连接对上限。
pub const RELAY_MAX_PAIRS: usize = 8;
/// 固定端口之后的回退端口数量（「固定端口 + 小范围回退」）。
pub const LISTEN_FALLBACK_PORTS: u16 = 8;
/// 默认 UDP 发现监听端口（`DEC-024` Wave 1 / `OPEN-03` 初值）。
pub const DEFAULT_DISCO_PORT: u16 = 35100;

/// `OPEN-03` 连通引擎参数（全部字段均可在测试中覆盖；生产取 [`EngineParams::default`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineParams {
    /// 单候选连接超时。
    pub candidate_connect_timeout: Duration,
    /// Happy Eyeballs（IPv6 / IPv4 交替）间隔。
    pub happy_eyeballs_interval: Duration,
    /// `T0` 直连总预算。
    pub t0_total_budget: Duration,
    /// `T2` 中继建链预算。
    pub t2_setup_budget: Duration,
    /// 探测包速率上限（`pkt/s`）。
    pub probe_max_pkt_per_sec: u32,
    /// 单次探测超时。
    pub probe_per_attempt_timeout: Duration,
    /// 中继：待配对空闲超时。
    pub relay_pending_idle: Duration,
    /// 中继：清扫周期。
    pub relay_sweep_period: Duration,
    /// 中继：每条腿的转发缓冲上限（字节）。
    pub relay_forward_buffer_bytes: usize,
    /// 中继票据有效期。
    pub relay_ticket_ttl: Duration,
    /// 中继同时转发的连接对上限。
    pub relay_max_pairs: usize,
}

impl Default for EngineParams {
    fn default() -> Self {
        Self {
            candidate_connect_timeout: CANDIDATE_CONNECT_TIMEOUT,
            happy_eyeballs_interval: HAPPY_EYEBALLS_INTERVAL,
            t0_total_budget: T0_TOTAL_BUDGET,
            t2_setup_budget: T2_SETUP_BUDGET,
            probe_max_pkt_per_sec: PROBE_MAX_PKT_PER_SEC,
            probe_per_attempt_timeout: PROBE_PER_ATTEMPT_TIMEOUT,
            relay_pending_idle: RELAY_PENDING_IDLE,
            relay_sweep_period: RELAY_SWEEP_PERIOD,
            relay_forward_buffer_bytes: RELAY_FORWARD_BUFFER_BYTES,
            relay_ticket_ttl: RELAY_TICKET_TTL,
            relay_max_pairs: RELAY_MAX_PAIRS,
        }
    }
}

impl EngineParams {
    /// 探测礼貌校验（规格 `01` §12 留域底线）：包速率 `≤ 32 pkt/s` 且单次超时 `≤ 3 s`。
    #[must_use]
    pub const fn is_within_probe_politeness(&self) -> bool {
        self.probe_max_pkt_per_sec <= PROBE_MAX_PKT_PER_SEC
            && self.probe_per_attempt_timeout.as_millis() <= PROBE_PER_ATTEMPT_TIMEOUT.as_millis()
    }
}

/// 监听端口策略：固定端口 + 小范围回退（`port ..= port + LISTEN_FALLBACK_PORTS`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListenConfig {
    /// 首选固定端口。
    pub preferred_port: u16,
}

impl ListenConfig {
    /// 候选端口序列（固定端口在前，其后 [`LISTEN_FALLBACK_PORTS`] 个连续端口，不越过 `65535`）。
    pub fn candidate_ports(&self) -> impl Iterator<Item = u16> {
        let start = u32::from(self.preferred_port);
        (start..=start + u32::from(LISTEN_FALLBACK_PORTS))
            .take_while(|port| *port <= u32::from(u16::MAX))
            .map(|port| u16::try_from(port).unwrap_or(u16::MAX))
    }
}

/// 节点启动配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetConfig {
    /// 应用数据目录（私钥 `identity.ed25519.key` 与续传元数据 `staging/part-meta/` 的根）。
    pub app_data_dir: PathBuf,
    /// 本机设备名（≤ `64 B` UTF-8）。
    pub device_name: String,
    /// TCP 监听策略。
    pub listen: ListenConfig,
    /// 发现（UDP 双脉冲）监听地址；`None` 表示不监听发现报文。
    pub disco_bind: Option<SocketAddr>,
    /// 本机对外宣告的地址（全部必须是回环或 LAN / 链路本地 / ULA 地址）。
    pub announced_addrs: Vec<IpAddr>,
    /// 是否允许本机作为临时 Peer Relay 宿主（须使用者显式授权开启）。
    pub relay_host_enabled: bool,
    /// 连通引擎参数。
    pub params: EngineParams,
    /// 可选出站明文帧记录器；默认不记录。仅用于组合根授权的隔离审计与测试。
    /// 记录包含控制载荷（明文），调用方应仅在受控审计期间启用并妥善保管。
    pub outbound_tap: Option<Arc<crate::tap::OutboundTap>>,
}
