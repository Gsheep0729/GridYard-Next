// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]

mod digest;
#[cfg(target_os = "linux")]
mod harness;

use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(not(target_os = "linux"))]
    {
        eprintln!("P0-M2 Blocked: this prototype implements Linux only; Windows/macOS need authorized real devices, not cross-compilation");
        ExitCode::from(10)
    }
    #[cfg(target_os = "linux")]
    {
        let result = digest::known_answers().and_then(|()| harness::entry(std::env::args().skip(1).collect()));
        match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("P0-M2 Fail: {error}");
                ExitCode::from(20)
            }
        }
    }
}
