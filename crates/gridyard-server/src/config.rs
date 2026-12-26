// SPDX-License-Identifier: MIT OR Apache-2.0
//! 服务配置、CLI 解析与运行时指标快照（`OPEN-03` 全参数可配置，零公网地址硬编码）。

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::ServerError;

/// JSON 配置文件字节上限（`256 KiB`）。
const MAX_CONFIG_FILE_BYTES: u64 = 256 * 1024;
/// 转发缓冲最小值（`1 KiB`）。
pub const MIN_FORWARD_BUFFER_BYTES: usize = 1024;
/// 转发缓冲最大值（`4 MiB`）。
pub const MAX_FORWARD_BUFFER_BYTES: usize = 4 * 1024 * 1024;
/// 分区名最大长度。
pub const MAX_PARTITION_NAME_BYTES: usize = 64;
/// 分区准入令牌最大长度。
pub const MAX_PARTITION_TOKEN_BYTES: usize = 256;

/// 默认最小值与建议值（`OPEN-03` 全部可在运行期通过 JSON 或 CLI 覆写）。
pub const DEFAULT_MAX_PAIRS: usize = 64;
/// 默认并发连接上限。
pub const DEFAULT_MAX_CONNECTIONS: usize = 256;
/// 默认票据表容量上限。
pub const DEFAULT_MAX_ISSUED_TICKETS: usize = 8_192;
/// 默认票据有效期（毫秒）。
pub const DEFAULT_TICKET_TTL_MS: u64 = 60_000;
/// 默认待配对空闲超时（毫秒）。
pub const DEFAULT_PENDING_IDLE_MS: u64 = 30_000;
/// 默认清扫周期（毫秒）。
pub const DEFAULT_SWEEP_PERIOD_MS: u64 = 200;
/// 默认 preface 读取超时（毫秒）。
pub const DEFAULT_PREFACE_TIMEOUT_MS: u64 = 5_000;
/// 默认单方向转发缓冲字节数。
pub const DEFAULT_FORWARD_BUFFER_BYTES: usize = 64 * 1024;
/// 默认单方向转发速率上限（字节/秒）。
pub const DEFAULT_FORWARD_BYTES_PER_SEC: u64 = 32 * 1024 * 1024;
/// 默认优雅停机排空上限（毫秒）。
pub const DEFAULT_DRAIN_TIMEOUT_MS: u64 = 5_000;
/// 默认最大分区数。
pub const DEFAULT_MAX_PARTITIONS: usize = 64;
/// 默认每分区最大节点数。
pub const DEFAULT_MAX_PEERS_PER_PARTITION: usize = 256;
/// 默认目录注册有效期（毫秒）。
pub const DEFAULT_DIRECTORY_TTL_MS: u64 = 120_000;
/// 默认每节点/分区协调请求突发令牌数。
pub const DEFAULT_COORD_RATE_BURST: u32 = 16;
/// 默认每节点/分区协调请求每秒补充令牌数。
pub const DEFAULT_COORD_RATE_PER_SEC: u32 = 8;

/// `gridyard-server` 运行配置。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfig {
    /// 原始 TCP 协调与盲中继监听地址（默认仅回环随机端口；生产通过配置设为内网地址或 `0.0.0.0:443`）。
    pub bind_addr: SocketAddr,
    /// 可选 `WS` / `WSS`（配置 `tls_cert_path` 与 `tls_key_path` 时启用外层 TLS 1.3）监听地址。
    pub wss_bind_addr: Option<SocketAddr>,
    /// 可选外层 WSS 证书路径（支持 DER 或 `CERTIFICATE` PEM；不影响内层 E2E RPK TLS）。
    pub tls_cert_path: Option<PathBuf>,
    /// 可选外层 WSS 私钥路径（支持 PKCS#8 DER 或 `PRIVATE KEY` PEM）。
    pub tls_key_path: Option<PathBuf>,
    /// 同时允许的待配对与活跃中继对上限。
    pub max_pairs: usize,
    /// 同时允许的接入连接上限（含 TCP 与 WS/WSS）。
    pub max_connections: usize,
    /// 内存中保留的未过期票据与墓碑上限。
    pub max_issued_tickets: usize,
    /// 一次性票据有效期（毫秒）。
    pub ticket_ttl_ms: u64,
    /// 首条腿到达后等待对端配对的空闲上限（毫秒）；超时即作废整对并保留墓碑至 TTL。
    pub pending_idle_ms: u64,
    /// 过期票据、待配对超时与目录 TTL 的清扫周期（毫秒）。
    pub sweep_period_ms: u64,
    /// `Coord` / `RelayJoin` 首帧读取（及可选 WS 握手）超时（毫秒）。
    pub preface_timeout_ms: u64,
    /// 单方向盲转发缓冲大小（字节）。
    pub forward_buffer_bytes: usize,
    /// 单方向盲转发速率上限（字节/秒）。
    pub forward_bytes_per_sec: u64,
    /// 停机时排空活跃任务的超时上限（毫秒）。
    pub drain_timeout_ms: u64,
    /// 最大目录分区数。
    pub max_partitions: usize,
    /// 每分区最大在线节点数。
    pub max_peers_per_partition: usize,
    /// 目录节点注册有效期（毫秒）。
    pub directory_ttl_ms: u64,
    /// 协调请求令牌桶突发容量。
    pub coord_rate_burst: u32,
    /// 协调请求令牌桶每秒补充速率。
    pub coord_rate_per_sec: u32,
    /// 可选分区准入令牌映射（键为分区名，值为共享准入密钥；使用常量时间比对）。
    pub partition_tokens: BTreeMap<String, String>,
    /// 是否仅接受回环 / 私网 / 链路本地 / ULA 的来源地址与候选地址（默认 `true`）。
    pub require_lan_or_loopback: bool,
    /// 是否要求目录请求附带节点公钥持有证明（默认 `false`，兼容局域网 MVP）。
    pub require_directory_pop: bool,
    /// 目录 PoP 时间戳允许的绝对偏差（毫秒）。
    pub directory_pop_max_skew_ms: u64,
}

impl std::fmt::Debug for ServerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerConfig")
            .field("bind_addr", &self.bind_addr)
            .field("require_directory_pop", &self.require_directory_pop)
            .finish_non_exhaustive()
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            wss_bind_addr: None,
            tls_cert_path: None,
            tls_key_path: None,
            max_pairs: DEFAULT_MAX_PAIRS,
            max_connections: DEFAULT_MAX_CONNECTIONS,
            max_issued_tickets: DEFAULT_MAX_ISSUED_TICKETS,
            ticket_ttl_ms: DEFAULT_TICKET_TTL_MS,
            pending_idle_ms: DEFAULT_PENDING_IDLE_MS,
            sweep_period_ms: DEFAULT_SWEEP_PERIOD_MS,
            preface_timeout_ms: DEFAULT_PREFACE_TIMEOUT_MS,
            forward_buffer_bytes: DEFAULT_FORWARD_BUFFER_BYTES,
            forward_bytes_per_sec: DEFAULT_FORWARD_BYTES_PER_SEC,
            drain_timeout_ms: DEFAULT_DRAIN_TIMEOUT_MS,
            max_partitions: DEFAULT_MAX_PARTITIONS,
            max_peers_per_partition: DEFAULT_MAX_PEERS_PER_PARTITION,
            directory_ttl_ms: DEFAULT_DIRECTORY_TTL_MS,
            coord_rate_burst: DEFAULT_COORD_RATE_BURST,
            coord_rate_per_sec: DEFAULT_COORD_RATE_PER_SEC,
            partition_tokens: BTreeMap::new(),
            require_lan_or_loopback: true,
            require_directory_pop: false,
            directory_pop_max_skew_ms: 30_000,
        }
    }
}

impl ServerConfig {
    /// 从有界 JSON 配置文件加载配置并校验。
    pub fn from_json_file(path: &Path) -> Result<Self, ServerError> {
        let file = File::open(path)?;
        let mut raw = Vec::new();
        file.take(MAX_CONFIG_FILE_BYTES + 1).read_to_end(&mut raw)?;
        if u64::try_from(raw.len()).unwrap_or(u64::MAX) > MAX_CONFIG_FILE_BYTES {
            return Err(ServerError::Config("config file exceeds 256 KiB".into()));
        }
        let cfg: Self =
            serde_json::from_slice(&raw).map_err(|e| ServerError::Config(format!("json: {e}")))?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// 校验所有配置项合法性。
    pub fn validate(&self) -> Result<(), ServerError> {
        if self.max_pairs == 0 {
            return Err(ServerError::Config("max_pairs must be > 0".into()));
        }
        if self.max_connections < 2 {
            return Err(ServerError::Config("max_connections must be >= 2".into()));
        }
        if self.max_issued_tickets < 2 {
            return Err(ServerError::Config(
                "max_issued_tickets must be >= 2".into(),
            ));
        }
        if self.ticket_ttl_ms == 0 {
            return Err(ServerError::Config("ticket_ttl_ms must be > 0".into()));
        }
        if self.pending_idle_ms == 0 {
            return Err(ServerError::Config("pending_idle_ms must be > 0".into()));
        }
        if self.sweep_period_ms == 0 {
            return Err(ServerError::Config("sweep_period_ms must be > 0".into()));
        }
        if self.preface_timeout_ms == 0 {
            return Err(ServerError::Config("preface_timeout_ms must be > 0".into()));
        }
        if !(MIN_FORWARD_BUFFER_BYTES..=MAX_FORWARD_BUFFER_BYTES)
            .contains(&self.forward_buffer_bytes)
        {
            return Err(ServerError::Config(format!(
                "forward_buffer_bytes must be within {MIN_FORWARD_BUFFER_BYTES}..={MAX_FORWARD_BUFFER_BYTES}"
            )));
        }
        if self.forward_bytes_per_sec == 0 {
            return Err(ServerError::Config(
                "forward_bytes_per_sec must be > 0".into(),
            ));
        }
        if self.drain_timeout_ms == 0 {
            return Err(ServerError::Config("drain_timeout_ms must be > 0".into()));
        }
        if self.max_partitions == 0 {
            return Err(ServerError::Config("max_partitions must be > 0".into()));
        }
        if self.max_peers_per_partition == 0 {
            return Err(ServerError::Config(
                "max_peers_per_partition must be > 0".into(),
            ));
        }
        if self.directory_ttl_ms == 0 {
            return Err(ServerError::Config("directory_ttl_ms must be > 0".into()));
        }
        if self.coord_rate_burst == 0 || self.coord_rate_per_sec == 0 {
            return Err(ServerError::Config(
                "coord_rate_burst and coord_rate_per_sec must be > 0".into(),
            ));
        }
        if self.require_directory_pop && self.directory_pop_max_skew_ms == 0 {
            return Err(ServerError::Config(
                "directory_pop_max_skew_ms must be > 0 when require_directory_pop is enabled"
                    .into(),
            ));
        }
        if self.tls_cert_path.is_some() != self.tls_key_path.is_some() {
            return Err(ServerError::Config(
                "tls_cert_path and tls_key_path must be set together".into(),
            ));
        }
        if self.tls_cert_path.is_some() && self.wss_bind_addr.is_none() {
            return Err(ServerError::Config(
                "tls_cert_path/tls_key_path require wss_bind_addr (raw TCP relay never terminates TLS)"
                    .into(),
            ));
        }
        if let Some(wss_addr) = self.wss_bind_addr
            && self.bind_addr.port() != 0
            && wss_addr.port() != 0
            && self.bind_addr == wss_addr
        {
            return Err(ServerError::Config(
                "bind_addr and wss_bind_addr must differ".into(),
            ));
        }
        for (partition, token) in &self.partition_tokens {
            if !is_valid_partition_name(partition) {
                return Err(ServerError::Config(
                    "invalid partition name in partition_tokens".into(),
                ));
            }
            if token.is_empty() || token.len() > MAX_PARTITION_TOKEN_BYTES {
                return Err(ServerError::Config(
                    "partition token length must be within 1..=256 bytes".into(),
                ));
            }
        }
        Ok(())
    }

    /// 解析 CLI 参数（先读取 `--config`，再按命令行显式参数覆写）。
    ///
    /// 若传入 `--help` / `-h`，返回 `Ok(None)`，由调用方以日志方式输出用法。
    pub fn parse_cli_args<I, S>(args: I) -> Result<Option<Self>, ServerError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let items: Vec<String> = args.into_iter().map(|s| s.as_ref().to_owned()).collect();
        if items.iter().any(|arg| arg == "--help" || arg == "-h") {
            return Ok(None);
        }

        // 先扫一遍 --config，确保后续 CLI flag 可以覆写 JSON 文件字段。
        let mut cfg = Self::default();
        let mut idx = 0usize;
        while idx < items.len() {
            if items[idx] == "--config" {
                let path = next_value(&items, &mut idx, "--config")?;
                cfg = Self::from_json_file(Path::new(&path))?;
            }
            idx += 1;
        }

        idx = 0;
        while idx < items.len() {
            let flag = items[idx].as_str();
            match flag {
                "--config" => {
                    let _ = next_value(&items, &mut idx, "--config")?;
                }
                "--bind" => {
                    let val = next_value(&items, &mut idx, "--bind")?;
                    cfg.bind_addr = parse_val(&val, "--bind")?;
                }
                "--wss-bind" => {
                    let val = next_value(&items, &mut idx, "--wss-bind")?;
                    cfg.wss_bind_addr = Some(parse_val(&val, "--wss-bind")?);
                }
                "--max-pairs" => {
                    let val = next_value(&items, &mut idx, "--max-pairs")?;
                    cfg.max_pairs = parse_val(&val, "--max-pairs")?;
                }
                "--max-connections" => {
                    let val = next_value(&items, &mut idx, "--max-connections")?;
                    cfg.max_connections = parse_val(&val, "--max-connections")?;
                }
                "--ticket-ttl-ms" => {
                    let val = next_value(&items, &mut idx, "--ticket-ttl-ms")?;
                    cfg.ticket_ttl_ms = parse_val(&val, "--ticket-ttl-ms")?;
                }
                "--pending-idle-ms" => {
                    let val = next_value(&items, &mut idx, "--pending-idle-ms")?;
                    cfg.pending_idle_ms = parse_val(&val, "--pending-idle-ms")?;
                }
                "--sweep-period-ms" => {
                    let val = next_value(&items, &mut idx, "--sweep-period-ms")?;
                    cfg.sweep_period_ms = parse_val(&val, "--sweep-period-ms")?;
                }
                "--forward-buffer-bytes" => {
                    let val = next_value(&items, &mut idx, "--forward-buffer-bytes")?;
                    cfg.forward_buffer_bytes = parse_val(&val, "--forward-buffer-bytes")?;
                }
                "--bytes-per-sec" => {
                    let val = next_value(&items, &mut idx, "--bytes-per-sec")?;
                    cfg.forward_bytes_per_sec = parse_val(&val, "--bytes-per-sec")?;
                }
                "--max-partitions" => {
                    let val = next_value(&items, &mut idx, "--max-partitions")?;
                    cfg.max_partitions = parse_val(&val, "--max-partitions")?;
                }
                "--max-peers-per-partition" => {
                    let val = next_value(&items, &mut idx, "--max-peers-per-partition")?;
                    cfg.max_peers_per_partition = parse_val(&val, "--max-peers-per-partition")?;
                }
                "--dir-ttl-ms" => {
                    let val = next_value(&items, &mut idx, "--dir-ttl-ms")?;
                    cfg.directory_ttl_ms = parse_val(&val, "--dir-ttl-ms")?;
                }
                "--drain-timeout-ms" => {
                    let val = next_value(&items, &mut idx, "--drain-timeout-ms")?;
                    cfg.drain_timeout_ms = parse_val(&val, "--drain-timeout-ms")?;
                }
                "--require-directory-pop" => {
                    cfg.require_directory_pop = true;
                }
                "--directory-pop-max-skew-ms" => {
                    let val = next_value(&items, &mut idx, "--directory-pop-max-skew-ms")?;
                    cfg.directory_pop_max_skew_ms = parse_val(&val, "--directory-pop-max-skew-ms")?;
                }
                "--tls-cert-der" => {
                    let val = next_value(&items, &mut idx, "--tls-cert-der")?;
                    cfg.tls_cert_path = Some(PathBuf::from(val));
                }
                "--tls-key-der" => {
                    let val = next_value(&items, &mut idx, "--tls-key-der")?;
                    cfg.tls_key_path = Some(PathBuf::from(val));
                }
                other => {
                    return Err(ServerError::Config(format!("unknown flag: {other}")));
                }
            }
            idx += 1;
        }
        cfg.validate()?;
        Ok(Some(cfg))
    }
}

fn next_value(items: &[String], idx: &mut usize, flag: &str) -> Result<String, ServerError> {
    *idx += 1;
    items
        .get(*idx)
        .cloned()
        .ok_or_else(|| ServerError::Config(format!("missing value for {flag}")))
}

fn parse_val<T: std::str::FromStr>(raw: &str, flag: &str) -> Result<T, ServerError> {
    raw.parse::<T>()
        .map_err(|_| ServerError::Config(format!("invalid value for {flag}")))
}

/// 校验分区名（1..=64 字节 ASCII `[A-Za-z0-9._-]`）。
pub fn is_valid_partition_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_PARTITION_NAME_BYTES
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// 地址是否属于留域范围（回环 / RFC 1918 私网 / 链路本地 / IPv6 ULA），与 `gridyard-net` 口径一致。
#[must_use]
pub fn is_lan_or_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                return true;
            }
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return mapped.is_loopback() || mapped.is_private() || mapped.is_link_local();
            }
            v6.is_unique_local() || (v6.segments()[0] & 0xffc0 == 0xfe80)
        }
    }
}

/// 运行时统计快照（全部为脱敏计数，不含任何载荷或票据内容）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerStats {
    /// 当前活跃双向中继对数。
    pub active_pairs: usize,
    /// 当前等待另一条腿配对的会话数。
    pub pending_pairs: usize,
    /// 当前存活连接数（含等待首帧、待配对与转发中）。
    pub live_connections: usize,
    /// 当前内存中未过期票据（含墓碑）数。
    pub issued_tickets: usize,
    /// 当前目录注册节点总数。
    pub registered_peers: usize,
    /// 当前非空目录分区数。
    pub active_partitions: usize,
    /// 累计成功配对并下发 `RelayReady` 的中继对数。
    pub pairs_matched: u64,
    /// 累计盲转发密文字节数。
    pub bytes_relayed: u64,
    /// 累计 `TicketMalformed` 拒收数。
    pub rejected_malformed: u64,
    /// 累计 `TicketInvalid` 拒收数。
    pub rejected_invalid: u64,
    /// 累计 `TicketRoleMismatch` 拒收数。
    pub rejected_role_mismatch: u64,
    /// 累计 `TicketExpired` 拒收数。
    pub rejected_expired: u64,
    /// 累计 `TicketReplayed` 拒收数。
    pub rejected_replayed: u64,
    /// 累计配额/容量拒收数。
    pub rejected_capacity: u64,
    /// 累计 `Coord` 请求数。
    pub coord_requests: u64,
    /// 累计 `Coord` 拒收数。
    pub coord_rejected: u64,
    /// 累计接入的 WS/WSS 连接数。
    pub ws_connections: u64,
}
