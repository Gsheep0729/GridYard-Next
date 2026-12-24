// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
#![warn(missing_docs)]
//! `gridyard-server` 无头可执行入口。
//!
//! 遵循全局 lint 纪律：不使用 `println!`、`eprintln!`、`std::process::exit`、`unwrap`、`expect`、`panic`。

use std::fmt::Write as _;
use std::io::Write as _;
use std::process::ExitCode;

use gridyard_server::{RelayServer, ServerConfig, ServerError};
use tracing::field::{Field, Visit};
use tracing::{Event, Metadata, Subscriber, span};

struct StderrSubscriber;

struct EventVisitor(String);

fn sensitive_field(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("token")
        || name.contains("secret")
        || name.contains("private")
        || name.contains("password")
        || name == "pin"
        || name.contains("mac")
        || name.contains("ticket")
        || name.contains("sig")
        || name.contains("auth")
}

impl Visit for EventVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if sensitive_field(field.name()) {
            let _ = write!(self.0, " {}=[REDACTED]", field.name());
        } else {
            let _ = write!(self.0, " {}={value:?}", field.name());
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if sensitive_field(field.name()) {
            let _ = write!(self.0, " {}=[REDACTED]", field.name());
        } else {
            let _ = write!(self.0, " {}={value}", field.name());
        }
    }
}

impl Subscriber for StderrSubscriber {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }

    fn record(&self, _span: &span::Id, _values: &span::Record<'_>) {}

    fn record_follows_from(&self, _span: &span::Id, _follows: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut visitor = EventVisitor(String::new());
        event.record(&mut visitor);
        let mut line = format!(
            "{}:{}{}\n",
            event.metadata().level(),
            event.metadata().target(),
            visitor.0
        );
        if line.len() > 2_048 {
            let mut cut = 2_047;
            while !line.is_char_boundary(cut) {
                cut -= 1;
            }
            line.truncate(cut);
            line.push('\n');
        }
        let _ = std::io::stderr().write_all(line.as_bytes());
    }

    fn enter(&self, _span: &span::Id) {}
    fn exit(&self, _span: &span::Id) {}
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> ExitCode {
    let _ = tracing::subscriber::set_global_default(StderrSubscriber);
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
            "usage: gridyard-server [--config <path>] [--bind <ip:port>] [--wss-bind <ip:port>] [--max-pairs <n>] [--max-connections <n>] [--ticket-ttl-ms <ms>] [--pending-idle-ms <ms>] [--sweep-period-ms <ms>] [--forward-buffer-bytes <n>] [--bytes-per-sec <n>] [--max-partitions <n>] [--max-peers-per-partition <n>] [--dir-ttl-ms <ms>] [--drain-timeout-ms <ms>] [--require-directory-pop] [--directory-pop-max-skew-ms <ms>] [--tls-cert-der <path>] [--tls-key-der <path>]"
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
