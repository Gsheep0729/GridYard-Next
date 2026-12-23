// SPDX-License-Identifier: MIT OR Apache-2.0
//! 校内协调与盲中继服务错误类型。

use gridyard_proto::error_code::ErrorCode;
use thiserror::Error;

/// `gridyard-server` 对外统一错误枚举。
#[derive(Debug, Error)]
pub enum ServerError {
    /// 配置非法或 CLI 参数错误。
    #[error("invalid server configuration: {0}")]
    Config(String),
    /// 底层网络或文件 I/O 错误。
    #[error("server i/o error: {0}")]
    Io(#[from] std::io::Error),
    /// 外层 TLS / 证书 / 私钥加载错误。
    #[error("server tls error: {0}")]
    Tls(String),
    /// 协议、票据或目录鉴权拒绝。
    #[error("{code:?}: {detail}")]
    Protocol {
        /// 统一规范错误码。
        code: ErrorCode,
        /// 脱敏说明（严禁包含秘密、Token 或用户载荷）。
        detail: String,
    },
    /// 服务已关闭或正在排空。
    #[error("server is closed")]
    Closed,
    /// 任务汇合或排空超时。
    #[error("server task join failed: {0}")]
    Join(String),
}

impl ServerError {
    /// 构造协议/票据/目录错误。
    pub fn protocol(code: ErrorCode, detail: impl Into<String>) -> Self {
        Self::Protocol {
            code,
            detail: detail.into(),
        }
    }

    /// 映射至规范错误码（非协议错误归为 `IoError` 或 `ProtocolViolation`）。
    pub fn error_code(&self) -> ErrorCode {
        match self {
            Self::Protocol { code, .. } => code.clone(),
            Self::Config(_) => ErrorCode::ProtocolViolation,
            Self::Tls(_) => ErrorCode::CertificateFingerprintMismatch,
            Self::Io(_) | Self::Closed | Self::Join(_) => ErrorCode::IoError,
        }
    }
}
