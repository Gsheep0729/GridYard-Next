// SPDX-License-Identifier: MIT OR Apache-2.0
//! 单元测试（仅 `cfg(test)`）：需要故障注入的负向矩阵、硬链回退、源保留、探测与源码 grep 自证。
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "测试代码"
)]

mod compat;
mod probe;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod retained;
mod self_check;
mod util;

#[cfg(target_os = "linux")]
mod faults;
