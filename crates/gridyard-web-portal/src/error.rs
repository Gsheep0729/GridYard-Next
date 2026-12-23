// SPDX-License-Identifier: MIT OR Apache-2.0
//! 门户错误：一律携带 `02` §2.2 的规范错误码（`portal-auth` 层）与**脱敏**说明。

use std::fmt;

use axum::http::StatusCode;
use gridyard_proto::error_code::ErrorCode;

/// 说明文本的 UTF-8 字节上限。
pub const MAX_PORTAL_ERROR_DETAIL_BYTES: usize = 1_024;

/// 门户错误：规范错误码 + 脱敏说明。
///
/// `detail` 只进脱敏日志与桌面事件，绝不下发到 HTTP 响应体；响应体只含规范码与固定文案。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortalError {
    /// 规范错误码（`02` §2.2）。
    pub code: ErrorCode,
    /// 脱敏说明（≤ `1024 B`，不含路径、`PIN`、令牌或私钥）。
    pub detail: String,
}

impl PortalError {
    /// 以规范码与脱敏说明构造；`detail` 超限时按字符边界截断到 `1024 B`。
    #[must_use]
    pub fn new(code: ErrorCode, detail: impl Into<String>) -> Self {
        let mut detail: String = detail.into();
        if detail.len() > MAX_PORTAL_ERROR_DETAIL_BYTES {
            let mut cut = MAX_PORTAL_ERROR_DETAIL_BYTES;
            while !detail.is_char_boundary(cut) {
                cut -= 1;
            }
            detail.truncate(cut);
        }
        Self { code, detail }
    }

    /// 门户 Actor / 监听器已停止或不可达（句柄请求无法送达）。
    #[must_use]
    pub fn stopped() -> Self {
        Self::new(ErrorCode::IoError, "portal is not running")
    }

    /// 底层 `I/O` 失败（`io::Error` 的 `Display` 不含路径；调用方不得自行拼接路径）。
    #[must_use]
    pub fn io(detail: impl AsRef<str>) -> Self {
        Self::new(ErrorCode::IoError, detail.as_ref())
    }

    /// 该错误作为 `HTTP` 响应时的状态码；仅桌面侧错误（无 `HTTP` 语义）返回 `None`。
    #[must_use]
    pub const fn http_status(&self) -> Option<StatusCode> {
        match self.code {
            ErrorCode::BadRequestTeHeader => Some(StatusCode::BAD_REQUEST),
            ErrorCode::HostOriginForbidden403 => Some(StatusCode::FORBIDDEN),
            ErrorCode::BodyTimeout408 => Some(StatusCode::REQUEST_TIMEOUT),
            ErrorCode::BodyTooLarge413 => Some(StatusCode::PAYLOAD_TOO_LARGE),
            ErrorCode::LengthRequired411 => Some(StatusCode::LENGTH_REQUIRED),
            ErrorCode::UnsupportedMedia415 => Some(StatusCode::UNSUPPORTED_MEDIA_TYPE),
            ErrorCode::UploadBusy429 => Some(StatusCode::TOO_MANY_REQUESTS),
            ErrorCode::PortalSessionExpired => Some(StatusCode::UNAUTHORIZED),
            ErrorCode::CertificateFingerprintMismatch => Some(StatusCode::FORBIDDEN),
            ErrorCode::PinInvalidOrWrong | ErrorCode::PinLocked60s => None,
            _ => None,
        }
    }
}

impl fmt::Display for PortalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.code(), self.detail)
    }
}

impl std::error::Error for PortalError {}

impl From<std::io::Error> for PortalError {
    /// `std::io::Error` 的 `Display` 只含错误种类与 `os error`，不含路径，可安全进入脱敏日志。
    fn from(value: std::io::Error) -> Self {
        Self::new(ErrorCode::IoError, value.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detail_is_truncated_on_char_boundary() {
        let long = "错".repeat(400);
        let error = PortalError::new(ErrorCode::IoError, long);
        assert!(error.detail.len() <= MAX_PORTAL_ERROR_DETAIL_BYTES);
        assert_eq!(error.detail.len() % 3, 0);
    }

    #[test]
    fn http_status_mapping_matches_spec_02() {
        let status = |code| PortalError::new(code, "x").http_status();
        assert_eq!(
            status(ErrorCode::BadRequestTeHeader),
            Some(StatusCode::BAD_REQUEST)
        );
        assert_eq!(
            status(ErrorCode::HostOriginForbidden403),
            Some(StatusCode::FORBIDDEN)
        );
        assert_eq!(
            status(ErrorCode::CertificateFingerprintMismatch),
            Some(StatusCode::FORBIDDEN)
        );
        assert_eq!(
            status(ErrorCode::BodyTimeout408),
            Some(StatusCode::REQUEST_TIMEOUT)
        );
        assert_eq!(
            status(ErrorCode::BodyTooLarge413),
            Some(StatusCode::PAYLOAD_TOO_LARGE)
        );
        assert_eq!(
            status(ErrorCode::LengthRequired411),
            Some(StatusCode::LENGTH_REQUIRED)
        );
        assert_eq!(
            status(ErrorCode::UnsupportedMedia415),
            Some(StatusCode::UNSUPPORTED_MEDIA_TYPE)
        );
        assert_eq!(
            status(ErrorCode::UploadBusy429),
            Some(StatusCode::TOO_MANY_REQUESTS)
        );
        assert_eq!(
            status(ErrorCode::PortalSessionExpired),
            Some(StatusCode::UNAUTHORIZED)
        );
        assert_eq!(status(ErrorCode::PinInvalidOrWrong), None);
        assert_eq!(status(ErrorCode::PinLocked60s), None);
        assert_eq!(status(ErrorCode::IoError), None);
    }

    #[test]
    fn display_uses_canonical_code() {
        assert_eq!(
            PortalError::new(ErrorCode::PinLocked60s, "locked").to_string(),
            "PinLocked60s: locked"
        );
    }
}
