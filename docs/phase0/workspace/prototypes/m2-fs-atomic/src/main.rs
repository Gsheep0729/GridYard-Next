// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]

mod digest;
mod harness;

use std::process::ExitCode;

fn main() -> ExitCode {
    let result =
        digest::known_answers().and_then(|()| harness::entry(std::env::args().skip(1).collect()));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("P0-M2 Fail: {error}");
            ExitCode::from(20)
        }
    }
}
