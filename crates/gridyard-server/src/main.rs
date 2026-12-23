// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
#![warn(missing_docs)]
//! `gridyard-server` 无头可执行入口。
//!
//! 遵循全局 lint 纪律：不使用 `println!`、`eprintln!`、`std::process::exit`、`unwrap`、`expect`、`panic`。

use std::process::ExitCode;

use gridyard_server::{RelayServer, ServerConfig, ServerError};

#[tokio::main(flavor = "multi_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!(target: "gridyard_server", error = %err, "server terminated with error");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), ServerError> {
    let Some(config) = ServerConfig::parse_cli_args(std::env::args().skip(1))? else {
        tracing::info!(
            target: "gridyard_server",
            "usage: gridyard-server [--config <path>] [--bind <ip:port>] [--wss-bind <ip:port>] [--max-pairs <n>] [--max-connections <n>] [--ticket-ttl-ms <ms>] [--pending-idle-ms <ms>] [--sweep-period-ms <ms>] [--forward-buffer-bytes <n>] [--bytes-per-sec <n>] [--max-partitions <n>] [--max-peers-per-partition <n>] [--dir-ttl-ms <ms>] [--drain-timeout-ms <ms>] [--tls-cert-der <path>] [--tls-key-der <path>]"
        );
        return Ok(());
    };
    let handle = RelayServer::start(config).await?;
    tracing::info!(
        target: "gridyard_server",
        tcp_addr = %handle.local_addr(),
        wss_addr = ?handle.ws_local_addr(),
        "gridyard-server listening"
    );
    wait_for_shutdown_signal().await;
    tracing::info!(target: "gridyard_server", "shutdown signal received, draining");
    handle.shutdown().await?;
    tracing::info!(target: "gridyard_server", "shutdown complete");
    Ok(())
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        let mut sigterm =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        match sigterm.as_mut() {
            Some(term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            None => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
