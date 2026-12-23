// SPDX-License-Identifier: MIT OR Apache-2.0
//! 组合根启动配置。

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use gridyard_net::config::{EngineParams, ListenConfig};
use gridyard_net::tap::OutboundTap;

/// Web 门户设置（`None` 表示不启动门户，与 `app_preferences.web_portal_enabled` 默认 `false` 一致）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebPortalSettings {
    /// `HTTPS` 监听端口（`app_preferences.web_portal_port`，默认 `8443`）。
    pub port: u16,
    /// `<host>.local`（写入证书 `SAN` 与放行 `Host`）。
    pub host_local_name: Option<String>,
}

/// 组合根启动配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreConfig {
    /// 应用数据目录（由宿主注入；无头与测试环境显式指定）。
    pub app_data_dir: PathBuf,
    /// 本机设备名（≤ `64 B` UTF-8）。
    pub device_name: String,
    /// 原生传输监听策略。
    pub listen: ListenConfig,
    /// 发现（`UDP`）监听地址；`None` 表示不监听发现报文。
    pub disco_bind: Option<SocketAddr>,
    /// 本机对外宣告的地址（回环或 `LAN` / 链路本地 / `ULA`）。
    pub announced_addrs: Vec<IpAddr>,
    /// 是否允许本机作为临时 Peer Relay 宿主（显式授权）。
    pub relay_host_enabled: bool,
    /// 连通引擎参数（生产取 `OPEN-03` 初值）。
    pub params: EngineParams,
    /// 接收目录（未设置时一切传入传输一律拒收）。
    pub receive_dir: Option<PathBuf>,
    /// 是否自动接受传入传输（**默认关闭**；仅测试可开启）。
    pub auto_accept_incoming: bool,
    /// Web 门户设置。
    pub web_portal: Option<WebPortalSettings>,
    /// 可选的 Net 出站帧观测器；默认不启用，仅供受控端到端审计注入。
    pub outbound_tap: Option<Arc<OutboundTap>>,
}
