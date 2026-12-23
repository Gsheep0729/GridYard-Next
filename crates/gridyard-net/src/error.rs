// SPDX-License-Identifier: MIT OR Apache-2.0
//! 传输层错误：一律携带 `02` §2.2 的规范错误码与**脱敏**说明。

use std::fmt;
use std::io;

use gridyard_proto::ProtoError;
use gridyard_proto::error_code::ErrorCode;

/// 说明文本的 UTF-8 字节上限（与控制帧 `reason` / `Error.detail` 的 `1024 B` 口径一致）。
pub const MAX_NET_ERROR_DETAIL_BYTES: usize = 1_024;

/// 协议错误脱敏摘要的最大字符数。
const PROTO_SUMMARY_CHARS: usize = 96;

/// 传输层错误：规范错误码 + 脱敏说明。
///
/// `detail` 不得含秘密、Token、私钥、公钥原始字节或用户主目录绝对路径；跨连接发送前会被截断到
/// [`MAX_NET_ERROR_DETAIL_BYTES`]。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetError {
    /// 规范错误码（`02` §2.2）。
    pub code: ErrorCode,
    /// 脱敏说明（≤ `1024 B`）。
    pub detail: String,
}

impl NetError {
    /// 以规范码与脱敏说明构造；`detail` 超限时按字符边界截断到 `1024 B`。
    #[must_use]
    pub fn new(code: ErrorCode, detail: impl Into<String>) -> Self {
        let mut detail: String = detail.into();
        if detail.len() > MAX_NET_ERROR_DETAIL_BYTES {
            let mut cut = MAX_NET_ERROR_DETAIL_BYTES;
            while !detail.is_char_boundary(cut) {
                cut -= 1;
            }
            detail.truncate(cut);
        }
        Self { code, detail }
    }

    /// `ProtocolViolation` 便捷构造。
    #[must_use]
    pub fn violation(reason: &str) -> Self {
        Self::new(ErrorCode::ProtocolViolation, reason)
    }

    /// 由协议层错误转换（沿用其规范码；仅取错误类别文本，不携带 I/O 原始错误）。
    #[must_use]
    pub fn from_proto(error: &ProtoError) -> Self {
        Self::new(error.code(), proto_summary(error))
    }

    /// 底层读写失败统一映射为 `IoError`（原始 `io::Error` 只进脱敏日志）。
    #[must_use]
    pub fn io(context: &str) -> Self {
        Self::new(ErrorCode::IoError, context)
    }
}

/// 协议错误的脱敏摘要：规范码 + 最多 `96` 个字符的类别文本。
fn proto_summary(error: &ProtoError) -> String {
    let text = error.to_string();
    let mut cut = text.len().min(PROTO_SUMMARY_CHARS);
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}: {}", error.code().code(), &text[..cut])
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.code(), self.detail)
    }
}

impl std::error::Error for NetError {}

impl From<ProtoError> for NetError {
    fn from(error: ProtoError) -> Self {
        Self::new(error.code(), proto_summary(&error))
    }
}

impl From<io::Error> for NetError {
    fn from(error: io::Error) -> Self {
        Self::new(
            ErrorCode::IoError,
            format!("io error kind: {:?}", error.kind()),
        )
    }
}
