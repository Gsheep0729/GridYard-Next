// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! Phase 0 M4 prototype: protocol v2 framing, state machine, ack stages, fanout isolation, DEC-016.

mod proto;
mod scenarios;

use std::{path::PathBuf, process::ExitCode};

use serde_json::json;

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut work_dir: Option<PathBuf> = None;
    let mut scenario: Option<String> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--work-dir" => {
                work_dir = args.next().map(PathBuf::from);
            }
            "--scenario" => {
                scenario = args.next();
            }
            other => {
                eprintln!("{}", json!({"state": "Fail", "error": format!("unknown arg: {other}")}));
                return ExitCode::from(2);
            }
        }
    }
    let Some(work_dir) = work_dir else {
        eprintln!("{}", json!({"state": "Fail", "error": "missing --work-dir"}));
        return ExitCode::from(2);
    };
    let Some(scenario) = scenario else {
        eprintln!("{}", json!({"state": "Fail", "error": "missing --scenario"}));
        return ExitCode::from(2);
    };
    let result = match scenario.as_str() {
        "generation_monotonic" => scenarios::run_generation_monotonic().await,
        "ack_4_stages_and_empty_dir" => scenarios::run_ack_4_stages_and_empty_dir(&work_dir).await,
        "partial_failure_preserve" => scenarios::run_partial_failure_preserve(&work_dir).await,
        "fanout_isolation_12_choose_10" => {
            scenarios::run_fanout_isolation_12_choose_10(&work_dir).await
        }
        "dec016_chat_direct_only" => scenarios::run_dec016_chat_direct_only().await,
        other => Err(format!("unknown scenario: {other}").into()),
    };
    match result {
        Ok(val) => {
            println!("{val}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{}", json!({"scenario": scenario, "state": "Fail", "error": err.to_string()}));
            ExitCode::from(20)
        }
    }
}
