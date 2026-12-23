// SPDX-License-Identifier: MIT OR Apache-2.0
//! 组合根错误：一律携带 `02` §2.2 的规范错误码与**脱敏**说明。

use std::fmt;

use gridyard_proto::error_code::ErrorCode;

/// 说明文本的 UTF-8 字节上限。
pub const MAX_CORE_ERROR_DETAIL_BYTES: usize = 1_024;

/// 组合根错误：规范错误码 + 脱敏说明。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreError {
    /// 规范错误码（`02` §2.2）。
    pub code: ErrorCode,
    /// 脱敏说明（≤ `1024 B`；不含路径、`PIN`、令牌、私钥或 `Rust Debug` 字符串）。
    pub detail: String,
}

impl CoreError {
    /// 以规范码与脱敏说明构造；`detail` 超限时按字符边界截断到 `1024 B`。
    #[must_use]
    pub fn new(code: ErrorCode, detail: impl Into<String>) -> Self {
        let mut detail: String = detail.into();
        if detail.len() > MAX_CORE_ERROR_DETAIL_BYTES {
            let mut cut = MAX_CORE_ERROR_DETAIL_BYTES;
            while !detail.is_char_boundary(cut) {
                cut -= 1;
            }
            detail.truncate(cut);
        }
        Self { code, detail }
    }
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.code(), self.detail)
    }
}

impl std::error::Error for CoreError {}
