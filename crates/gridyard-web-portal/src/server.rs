// SPDX-License-Identifier: MIT OR Apache-2.0
//! `HTTPS` 监听：手动 `TcpListener` → 握手限流（`Semaphore(16)` + 单次 `5 s` 超时）→ `rustls`
//! 终止 `TLS` → 已建立的 `TLS` 流喂给 `axum::serve`（规格 `04` §1.4「`TLS` 握手限流」）。
//!
//! # 队头阻塞防护
//!
//! - `accept` 循环只负责接纳 `TCP` 连接并占用一个握手槽；真正的握手在独立任务里并发进行，因此
//!   停滞的握手连接（未发 / 半发 `ClientHello`）不会拖住正常连接。
//! - 槽数 [`TLS_HANDSHAKE_CONCURRENCY`] 全部被占满时，新连接**立即**被拒（关闭 `TCP`），不会排队
//!   等到停滞连接超时；每个握手自身受 [`TLS_HANDSHAKE_TIMEOUT_MS`] 约束，到期即丢弃。
//! - 握手任务全部登记到 `TaskTracker`；停机信号同时取消 `accept` 循环与所有握手。
//!
//! `rustls` 一律显式 `ring` provider + `TLS 1.3 / 1.2`，绝不调用 `CryptoProvider::install_default()`。

use std::future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc};
use tokio::task::JoinHandle;
use tokio_rustls::{TlsAcceptor, server::TlsStream};
use tokio_util::sync::CancellationToken;

use crate::config::{HTTPS_STOP_BUDGET_MS, TLS_HANDSHAKE_CONCURRENCY, TLS_HANDSHAKE_TIMEOUT_MS};
use crate::error::PortalError;
use crate::node::{Services, TierState};

/// 已完成握手的连接。
type Accepted = (TlsStream<TcpStream>, SocketAddr);

/// 喂给 `axum::serve` 的自定义监听器：只消费握手完成的 `TLS` 流。
struct TlsListener {
    addr: SocketAddr,
    accepted: mpsc::Receiver<Accepted>,
    token: CancellationToken,
}

impl axum::serve::Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.accepted.recv().await {
            Some(item) => item,
            None => {
                // 握手通道已关闭：优雅停机信号已在途，挂起直到 serve 自行收尾。
                self.token.cancelled().await;
                future::pending().await
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        Ok(self.addr)
    }
}

/// 对端地址（`ConnectInfo`，`/compat` 的回环校验依据）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Peer(pub SocketAddr);

impl axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_, TlsListener>> for Peer {
    fn connect_info(stream: axum::serve::IncomingStream<'_, TlsListener>) -> Self {
        Self(*stream.remote_addr())
    }
}

/// 运行中的 `HTTPS` 监听器（`accept` 循环 + `serve` 两个已登记任务）。
pub(crate) struct HttpsListener {
    /// 实际监听端口。
    pub port: u16,
    token: CancellationToken,
    acceptor: JoinHandle<()>,
    serve: JoinHandle<std::io::Result<()>>,
}

/// 绑定并启动 `HTTPS` 监听（含握手限流）。绑定失败在启动任何任务之前返回。
pub(crate) async fn start_https(
    services: Services,
    mut tier: TierState,
    bind: SocketAddr,
) -> Result<HttpsListener, PortalError> {
    let tcp = TcpListener::bind(bind)
        .await
        .map_err(|_| PortalError::io("https listener bind failed"))?;
    let addr = tcp
        .local_addr()
        .map_err(|_| PortalError::io("https listener address unavailable"))?;
    let token = CancellationToken::new();
    tier.listener_stop = token.clone();
    let (tx, rx) = mpsc::channel::<Accepted>(TLS_HANDSHAKE_CONCURRENCY);
    let acceptor = services
        .tracker
        .spawn(accept_loop(tcp, services.clone(), tx, token.clone()));
    services.aborts.register(&acceptor);
    let listener = TlsListener {
        addr,
        accepted: rx,
        token: token.clone(),
    };
    let router = crate::routes::build_router(tier);
    let stop = token.clone();
    let serve = services.tracker.spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<Peer>(),
        )
        .with_graceful_shutdown(stop.cancelled_owned())
        .await
    });
    services.aborts.register(&serve);
    tracing::info!(event = "portal.https.listening", port = addr.port());
    Ok(HttpsListener {
        port: addr.port(),
        token,
        acceptor,
        serve,
    })
}

/// `accept` 循环：每条连接先占握手槽，再在独立任务里完成握手并转交 `serve`。
async fn accept_loop(
    tcp: TcpListener,
    services: Services,
    tx: mpsc::Sender<Accepted>,
    token: CancellationToken,
) {
    let slots = Arc::new(Semaphore::new(TLS_HANDSHAKE_CONCURRENCY));
    loop {
        let incoming = tokio::select! {
            biased;
            _ = token.cancelled() => break,
            _ = services.shutdown.cancelled() => break,
            result = tcp.accept() => result,
        };
        let (stream, peer) = match incoming {
            Ok(pair) => pair,
            Err(_) => {
                tracing::debug!(event = "portal.tls.accept_error");
                tokio::select! {
                    _ = token.cancelled() => break,
                    _ = services.shutdown.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_millis(50)) => continue,
                }
            }
        };
        let permit = match Arc::clone(&slots).try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                // 握手槽已满：立即拒绝，不排队、不等待停滞连接超时。
                tracing::debug!(event = "portal.tls.handshake_slots_saturated");
                continue;
            }
        };
        let config = Arc::clone(&services.tls_config.subscribe().borrow());
        let acceptor = TlsAcceptor::from(config);
        let sender = tx.clone();
        let handshake_services = services.clone();
        let handshake_token = token.clone();
        let handshake = services.tracker.spawn(async move {
            let _permit = permit;
            let handshake = tokio::select! {
                biased;
                _ = handshake_token.cancelled() => return,
                _ = handshake_services.shutdown.cancelled() => return,
                outcome = tokio::time::timeout(
                    Duration::from_millis(TLS_HANDSHAKE_TIMEOUT_MS),
                    acceptor.accept(stream),
                ) => outcome,
            };
            let tls = match handshake {
                Ok(Ok(tls)) => tls,
                _ => {
                    tracing::debug!(event = "portal.tls.handshake_rejected");
                    return;
                }
            };
            if sender.is_closed() {
                tracing::debug!(event = "portal.tls.stream_not_delivered");
                return;
            }
            let delivered = tokio::select! {
                _ = handshake_token.cancelled() => false,
                _ = handshake_services.shutdown.cancelled() => false,
                result = sender.send((tls, peer)) => result.is_ok(),
            };
            if !delivered {
                tracing::debug!(event = "portal.tls.stream_not_delivered");
            }
        });
        services.aborts.register(&handshake);
    }
}

impl HttpsListener {
    /// 有界停监听：发出停机信号 → 在 [`HTTPS_STOP_BUDGET_MS`] 内显式汇合 `accept` 循环与 `serve`；
    /// 超时则 `abort` 后仍显式 `await`（绝不以丢弃 `JoinHandle` 代替汇合）。
    pub(crate) async fn stop(self) -> Result<(), PortalError> {
        self.token.cancel();
        let mut acceptor = self.acceptor;
        let mut serve = self.serve;
        let mut acceptor_joined = false;
        let joined = tokio::time::timeout(Duration::from_millis(HTTPS_STOP_BUDGET_MS), async {
            let _ = (&mut acceptor).await;
            acceptor_joined = true;
            (&mut serve).await
        })
        .await;
        match joined {
            Ok(Ok(Ok(()))) => Ok(()),
            Ok(Ok(Err(_))) | Ok(Err(_)) => {
                Err(PortalError::io("https listener ended with an error"))
            }
            Err(_) => {
                acceptor.abort();
                serve.abort();
                // 已完成的 JoinHandle 不能再次 poll；未完成者 abort 后显式汇合。
                if !acceptor_joined {
                    let _ = acceptor.await;
                }
                let _ = serve.await;
                tracing::warn!(event = "portal.https.stop_timeout_aborted");
                Err(PortalError::io("https listener did not stop within budget"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_budget_constants_are_consistent() {
        assert_eq!(TLS_HANDSHAKE_CONCURRENCY, 16);
        assert_eq!(TLS_HANDSHAKE_TIMEOUT_MS, 5_000);
        const {
            assert!(HTTPS_STOP_BUDGET_MS <= 2_000);
        }
        let peer = Peer("127.0.0.1:8443".parse().expect("addr"));
        assert_eq!(peer.0.port(), 8443);
    }
}
