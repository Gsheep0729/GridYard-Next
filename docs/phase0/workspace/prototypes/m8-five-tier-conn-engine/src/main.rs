// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! Phase 0 M8 prototype: DEC-004 five-tier connection engine, DEC-016 chat direct-only, R3 diagnostics.

mod engine;
mod frame;
mod relay;
mod scenarios;

use std::{path::PathBuf, process::ExitCode};

use serde_json::json;

const ALL_SCENARIOS: &[&str] = &[
    "tier0_dual_stack_happy_eyeballs",
    "tier1_hole_punch_bounded_timeout",
    "tier2_peer_relay_and_dec016",
    "tier3_server_relay_framed_and_dec016",
    "tier4_honest_diagnostics_r3",
];

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut scenario: Option<String> = None;
    let mut work_dir: Option<PathBuf> = None;
    let mut budget_ms: u64 = 300;
    let mut hold_ms: u64 = 400;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--scenario" => {
                scenario = args.next();
            }
            "--work-dir" => {
                work_dir = args.next().map(PathBuf::from);
            }
            "--budget-ms" => {
                let Some(val) = args.next() else {
                    eprintln!("{}", json!({"state": "Fail", "error": "missing value for --budget-ms"}));
                    return ExitCode::from(2);
                };
                match val.parse::<u64>() {
                    Ok(v) if (50..=5000).contains(&v) => budget_ms = v,
                    _ => {
                        eprintln!("{}", json!({"state": "Fail", "error": format!("invalid --budget-ms: {val}")}));
                        return ExitCode::from(2);
                    }
                }
            }
            "--hold-ms" => {
                let Some(val) = args.next() else {
                    eprintln!("{}", json!({"state": "Fail", "error": "missing value for --hold-ms"}));
                    return ExitCode::from(2);
                };
                match val.parse::<u64>() {
                    Ok(v) if (100..=3000).contains(&v) => hold_ms = v,
                    _ => {
                        eprintln!("{}", json!({"state": "Fail", "error": format!("invalid --hold-ms: {val}")}));
                        return ExitCode::from(2);
                    }
                }
            }
            "--list-scenarios" => {
                println!("{}", json!({"scenarios": ALL_SCENARIOS}));
                return ExitCode::SUCCESS;
            }
            "--help" | "-h" => {
                println!(
                    "usage: p0-m8-five-tier-conn-engine --scenario <name|all> [--work-dir <dir>] [--budget-ms <50..5000>] [--hold-ms <100..3000>]"
                );
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("{}", json!({"state": "Fail", "error": format!("unknown arg: {other}")}));
                return ExitCode::from(2);
            }
        }
    }

    let Some(name) = scenario else {
        eprintln!("{}", json!({"state": "Fail", "error": "missing --scenario"}));
        return ExitCode::from(2);
    };
    let effective_work = work_dir.unwrap_or_else(|| PathBuf::from("."));

    let result = match name.as_str() {
        "tier0_dual_stack_happy_eyeballs" => scenarios::run_tier0_dual_stack_happy_eyeballs().await,
        "tier1_hole_punch_bounded_timeout" => {
            scenarios::run_tier1_hole_punch_bounded_timeout(budget_ms).await
        }
        "tier2_peer_relay_and_dec016" => scenarios::run_tier2_peer_relay_and_dec016().await,
        "tier3_server_relay_framed_and_dec016" => {
            scenarios::run_tier3_server_relay_framed_and_dec016(&effective_work).await
        }
        "tier4_honest_diagnostics_r3" => scenarios::run_tier4_honest_diagnostics_r3(budget_ms).await,
        "loopback_socket_probe" => scenarios::run_loopback_socket_probe(hold_ms).await,
        "all" => run_all(&effective_work, budget_ms).await,
        other => Err(format!("unknown scenario: {other}").into()),
    };

    match result {
        Ok(val) => {
            let passed = val.get("state").and_then(|v| v.as_str()) == Some("Pass");
            println!("{val}");
            if passed {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(20)
            }
        }
        Err(err) => {
            eprintln!("{}", json!({"scenario": name, "state": "Fail", "error": err.to_string()}));
            ExitCode::from(20)
        }
    }
}

async fn run_all(work_dir: &std::path::Path, budget_ms: u64) -> frame::Res<serde_json::Value> {
    let s0 = scenarios::run_tier0_dual_stack_happy_eyeballs().await?;
    let s1 = scenarios::run_tier1_hole_punch_bounded_timeout(budget_ms).await?;
    let s2 = scenarios::run_tier2_peer_relay_and_dec016().await?;
    let s3 = scenarios::run_tier3_server_relay_framed_and_dec016(work_dir).await?;
    let s4 = scenarios::run_tier4_honest_diagnostics_r3(budget_ms).await?;
    let all_pass = [&s0, &s1, &s2, &s3, &s4]
        .iter()
        .all(|v| v.get("state").and_then(|s| s.as_str()) == Some("Pass"));
    Ok(json!({
        "scenario": "all",
        "state": if all_pass { "Pass" } else { "Fail" },
        "scenarios": {
            "tier0_dual_stack_happy_eyeballs": s0,
            "tier1_hole_punch_bounded_timeout": s1,
            "tier2_peer_relay_and_dec016": s2,
            "tier3_server_relay_framed_and_dec016": s3,
            "tier4_honest_diagnostics_r3": s4,
        }
    }))
}
