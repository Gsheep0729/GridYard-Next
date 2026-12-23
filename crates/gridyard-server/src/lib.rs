// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
#![warn(missing_docs)]
//! `gridyard-server`：独立无头校内协调与盲转发中继服务（`WP-07` MVP）。
//!
//! 架构不变量：
//! - 零 GUI 依赖、零 `MPL-2.0` 依赖、零公网地址硬编码、零公网控制面/STUN/DNS/遥测；
//! - 原始 TCP 监听在 `RelayReady` 后仅盲转发单层 E2E `TLS 1.3 RPK` 密文，
//!   **零落盘、零载荷日志、零内层 TLS 终止、零事后帧注入**；
//! - 可选 `WS` / `WSS` 监听仅终结外层传输（支持 DER 或 base64 PEM 证书私钥），
//!   内层 E2E 密文仍原样透传；
//! - 分区目录严格隔离并支持可选常量时间令牌鉴权与 TTL 驱逐。

pub mod config;
pub mod directory;
pub mod error;
pub mod relay;
pub mod tickets;
pub mod tls;
pub mod ws;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use gridyard_proto::control::RelayInvite;
use gridyard_proto::json_scalar::SessionId;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

pub use config::{ServerConfig, ServerStats};
pub use error::ServerError;

use relay::{ActorCmd, ServerCounters, spawn_server};

/// 无头校内协调与盲中继服务入口。
pub struct RelayServer;

impl RelayServer {
    /// 启动服务（绑定 TCP 监听、可选 WS/WSS 监听与单写者协调 Actor）。
    pub async fn start(config: ServerConfig) -> Result<ServerHandle, ServerError> {
        config.validate()?;
        let tls_acceptor = match (config.tls_cert_path.as_ref(), config.tls_key_path.as_ref()) {
            (Some(cert), Some(key)) => Some(tls::load_tls_acceptor(cert, key)?),
            (None, None) => None,
            _ => {
                return Err(ServerError::Config(
                    "tls_cert_path and tls_key_path must be set together".into(),
                ));
            }
        };
        let spawned = spawn_server(config, tls_acceptor).await?;
        Ok(ServerHandle {
            local_addr: spawned.local_addr,
            ws_local_addr: spawned.ws_local_addr,
            cmd_tx: spawned.cmd_tx,
            counters: spawned.counters,
            cancel: spawned.cancel,
            tracker: spawned.tracker,
            drain_timeout: spawned.drain_timeout,
        })
    }
}

/// 已启动服务的控制句柄；调用 [`ServerHandle::shutdown`] 执行有界排空。
pub struct ServerHandle {
    local_addr: SocketAddr,
    ws_local_addr: Option<SocketAddr>,
    cmd_tx: mpsc::Sender<ActorCmd>,
    counters: Arc<ServerCounters>,
    cancel: CancellationToken,
    tracker: TaskTracker,
    drain_timeout: Duration,
}

impl ServerHandle {
    /// 原始 TCP 监听实际绑定地址。
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// 可选 WS/WSS 监听实际绑定地址。
    pub fn ws_local_addr(&self) -> Option<SocketAddr> {
        self.ws_local_addr
    }

    /// 取消令牌（可用于联动外部任务优雅退出）。
    pub fn cancel_token(&self) -> CancellationToken {
        self.cancel.clone()
    }

    /// 读取脱敏运行统计快照（无锁原子读取）。
    pub fn stats(&self) -> ServerStats {
        self.counters.snapshot()
    }

    /// 为指定会话签发双角色一次性中继邀请对（默认使用 TCP `local_addr`）。
    pub async fn issue_pair_for_session(
        &self,
        session_id: SessionId,
    ) -> Result<(RelayInvite, RelayInvite), ServerError> {
        self.issue_pair_with_addr(session_id, &self.local_addr.to_string())
            .await
    }

    /// 为指定会话签发双角色一次性中继邀请对（显式指定通告地址）。
    pub async fn issue_pair_with_addr(
        &self,
        session_id: SessionId,
        relay_addr: &str,
    ) -> Result<(RelayInvite, RelayInvite), ServerError> {
        let (reply, rx) = oneshot::channel();
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => return Err(ServerError::Closed),
            res = self.cmd_tx.send(ActorCmd::IssuePair {
                session_id,
                relay_addr: relay_addr.to_owned(),
                reply,
            }) => res.map_err(|_| ServerError::Closed)?,
        }
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => Err(ServerError::Closed),
            res = rx => res.map_err(|_| ServerError::Closed)?,
        }
    }

    /// 执行有界优雅停机：撤销监听与活跃对 → 关闭任务集 → 在 `drain_timeout` 内汇合全部任务。
    pub async fn shutdown(self) -> Result<(), ServerError> {
        self.cancel.cancel();
        self.tracker.close();
        tokio::time::timeout(self.drain_timeout, self.tracker.wait())
            .await
            .map_err(|_| ServerError::Join("drain_timeout".into()))?;
        Ok(())
    }
}
