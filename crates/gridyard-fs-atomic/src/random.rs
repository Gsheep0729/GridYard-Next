// SPDX-License-Identifier: MIT OR Apache-2.0
//! CSPRNG 随机后缀（`03` §2）：16 B 随机数编码为 32 位小写 hex。
//!
//! 不引入任何随机数 crate：Unix 读 `/dev/urandom`，Windows 用 `BCryptGenRandom`（见平台层）。
//! 读不到随机源即返回错误，**绝不**退化为时间戳或伪随机。

#[cfg(unix)]
use std::fs::File;
use std::io;
#[cfg(unix)]
use std::io::Read;

/// 随机后缀字节数（16 B → 32 个 hex 字符）。
const RANDOM_SUFFIX_BYTES: usize = 16;
/// Unix 的 CSPRNG 源。
#[cfg(unix)]
const URANDOM: &str = "/dev/urandom";

/// 生成 32 位小写 hex 随机后缀。
pub(crate) fn random_hex32() -> io::Result<String> {
    let mut bytes = [0_u8; RANDOM_SUFFIX_BYTES];
    fill_random(&mut bytes)?;
    if bytes == [0_u8; RANDOM_SUFFIX_BYTES] {
        return Err(io::Error::other("random source yielded an all-zero buffer"));
    }
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(RANDOM_SUFFIX_BYTES * 2);
    for byte in bytes {
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    Ok(encoded)
}

#[cfg(unix)]
fn fill_random(buffer: &mut [u8]) -> io::Result<()> {
    File::open(URANDOM)?.read_exact(buffer)
}

#[cfg(windows)]
fn fill_random(buffer: &mut [u8]) -> io::Result<()> {
    crate::platform::fill_random(buffer)
}

#[cfg(not(any(unix, windows)))]
fn fill_random(buffer: &mut [u8]) -> io::Result<()> {
    let _ = buffer;
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "no random source on this platform",
    ))
}
