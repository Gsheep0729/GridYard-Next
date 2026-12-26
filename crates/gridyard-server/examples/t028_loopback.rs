// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! Test-only process boundary for gridyard-core/tests/t028_t3_server_relay.rs.
//! Runs the production server in an empty working directory. Use a pipe for
//! the short-lived test credential, never CLI arguments or a config file.
use gridyard_server::{RelayServer, ServerConfig};
use std::{
    collections::BTreeMap,
    io::{self, BufRead, Write},
    time::Duration,
};

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut lines = io::stdin().lock().lines();
    let token = lines.next().ok_or("missing input")??;
    let server = RelayServer::start(ServerConfig {
        partition_tokens: BTreeMap::from([("lab".to_owned(), token)]),
        require_directory_pop: true,
        ..ServerConfig::default()
    })
    .await?;
    writeln!(io::stdout(), "{}", server.local_addr())?;
    io::stdout().flush()?;
    let _ = lines.next();
    for _ in 0..50 {
        let stats = server.stats();
        if stats.registered_peers == 0
            && stats.active_pairs == 0
            && stats.pending_pairs == 0
            && stats.live_connections == 0
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let stats = server.stats();
    server.shutdown().await?;
    writeln!(io::stdout(), "{}", serde_json::to_string(&stats)?)?;
    Ok(())
}
