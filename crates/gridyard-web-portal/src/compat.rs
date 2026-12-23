// SPDX-License-Identifier: MIT OR Apache-2.0
//! `HTTP` 兼容档监听器（规格 `04` §1.5，`WEB-HTTP-01`；默认关闭）。
//!
//! - 出厂**绝不**监听明文 `HTTP`；只有在 `HTTPS` 路由 `POST /compat` 通过回环对端 + `Bearer` +
//!   `application/json` + 精确确认串校验后，Actor 才调用 [`start_compat`]。
//! - 复用同一套路由与边界矩阵（`Sec-Fetch-Site` / `Host` / `Origin` / `Transfer-Encoding` 规则对
//!   兼容档同样适用），但**不挂载 `/compat`**，且使用独立的 `PIN` / 令牌域与 `http://` 边界。
//! - 关闭（到期 / 手动 / 停机）经 [`CompatServer::stop`]：发出信号后在 `COMPAT_HTTP_STOP_BUDGET_MS`
//!   内显式汇合；超时 `abort` 后仍显式 `await`。开启状态从不落盘。

use std::net::SocketAddr;
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::config::COMPAT_HTTP_STOP_BUDGET_MS;
use crate::error::PortalError;
use crate::node::{Boundary, Services, TierState};
use crate::routes::build_router;

/// 运行中的明文监听器。
pub(crate) struct CompatServer {
    /// 实际监听端口。
    pub port: u16,
    token: CancellationToken,
    task: JoinHandle<std::io::Result<()>>,
}

/// 绑定并启动明文监听。`hosts` 以**实际端口**（`0` 时由系统分配）推导 `Host` 白名单。
pub(crate) async fn start_compat(
    services: Services,
    bind: SocketAddr,
    hosts: impl FnOnce(u16) -> Vec<String>,
    https_urls: Vec<String>,
) -> Result<CompatServer, PortalError> {
    let tcp = TcpListener::bind(bind)
        .await
        .map_err(|_| PortalError::io("compat http listener bind failed"))?;
    let port = tcp
        .local_addr()
        .map_err(|_| PortalError::io("compat http listener address unavailable"))?
        .port();
    let boundary = Boundary::new("http", hosts(port), https_urls);
    let token = CancellationToken::new();
    let tier = TierState {
        services,
        domain: crate::auth::SessionDomain::Compat,
        boundary: tokio::sync::watch::channel(std::sync::Arc::new(boundary)).0,
        listener_stop: token.clone(),
    };
    let router = build_router(tier.clone());
    let stop = token.clone();
    let task = tier.services.tracker.spawn(async move {
        axum::serve(
            tcp,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(stop.cancelled_owned())
        .await
    });
    tier.services.aborts.register(&task);
    tracing::info!(event = "portal.compat.listening", port);
    Ok(CompatServer { port, token, task })
}

impl CompatServer {
    /// 先取消 accept，再由调用方作废域凭据并唤醒活动连接，最后显式 stop 汇合。
    pub(crate) fn stop_accepting(&self) {
        self.token.cancel();
    }

    /// 有界停监听（`≤ COMPAT_HTTP_STOP_BUDGET_MS`）：超时 `abort` 后仍显式 `await`。
    pub(crate) async fn stop(self) -> Result<(), PortalError> {
        self.token.cancel();
        let mut task = self.task;
        let joined =
            tokio::time::timeout(Duration::from_millis(COMPAT_HTTP_STOP_BUDGET_MS), &mut task)
                .await;
        match joined {
            Ok(Ok(Ok(()))) => Ok(()),
            Ok(Ok(Err(_))) | Ok(Err(_)) => {
                Err(PortalError::io("compat http listener ended with an error"))
            }
            Err(_) => {
                task.abort();
                let _ = task.await;
                tracing::warn!(event = "portal.compat.stop_timeout_aborted");
                Err(PortalError::io(
                    "compat http listener did not stop within budget",
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compat_stop_budget_is_two_seconds() {
        assert_eq!(COMPAT_HTTP_STOP_BUDGET_MS, 2_000);
    }
}
