// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::io::{self, Write};

// 仅供独立复核确认工具链能生成并运行本地程序，不代表专项门通过。
fn main() -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{{\"probe\":\"p0-smoke\",\"scope\":\"toolchain-only\"}}")
}
