// SPDX-License-Identifier: MIT OR Apache-2.0
//! 全仓统一错误码（`docs/specs/02-error-codes-and-trust-states.md` §2）。
//!
//! 线上 `error_code` 为稳定 ASCII `PascalCase` 字符串，不分配数字 wire code。单一穷尽枚举 [`ErrorCode`]
//! 含 [`ErrorCode::Unknown`] 兜底：`code()` 与 `parse()` 互为逆运算（`Unknown` 除外）。
//!
//! 测试专用的审计护栏码按 §2.5 **不进**生产源码与本枚举：它只存在于测试夹具的 `testOnlyCodes` 与审计护栏域。

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use crate::error::ProtoError;

/// 错误码字节上限（§2.1：长度 `1..=64 B`）。
pub const MAX_CODE_BYTES: usize = 64;

/// 规范错误码个数（§2.2：53 个）。
pub const CANONICAL_CODE_COUNT: usize = 53;

/// `ErrorCode` 所属层级（与 `error_catalog.ts` 的 `ErrorCategory` 同值，§2.1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ErrorLayer {
    /// 协议层：帧头、码位、代次、状态机。
    #[serde(rename = "protocol")]
    Protocol,
    /// 传输层：中继票据、续传、校验、路径与断连。
    #[serde(rename = "transport")]
    Transport,
    /// 存储与发布层：无覆盖原子发布、磁盘与历史库。
    #[serde(rename = "storage-publish")]
    StoragePublish,
    /// 信任与配对层：`trust_pins.json`、SAS。
    #[serde(rename = "trust-pairing")]
    TrustPairing,
    /// Web 门户鉴权层。
    #[serde(rename = "portal-auth")]
    PortalAuth,
    /// 连通性层：R3 诊断与可达路径。
    #[serde(rename = "connectivity")]
    Connectivity,
}

impl ErrorLayer {
    /// 全部六个层级（顺序同 §2.1）。
    pub const ALL: [ErrorLayer; 6] = [
        ErrorLayer::Protocol,
        ErrorLayer::Transport,
        ErrorLayer::StoragePublish,
        ErrorLayer::TrustPairing,
        ErrorLayer::PortalAuth,
        ErrorLayer::Connectivity,
    ];

    /// 与线上及 `error_catalog.ts` 相同的层级标识。
    pub const fn as_str(self) -> &'static str {
        match self {
            ErrorLayer::Protocol => "protocol",
            ErrorLayer::Transport => "transport",
            ErrorLayer::StoragePublish => "storage-publish",
            ErrorLayer::TrustPairing => "trust-pairing",
            ErrorLayer::PortalAuth => "portal-auth",
            ErrorLayer::Connectivity => "connectivity",
        }
    }
}

/// 全仓统一错误码（§2.2 的 53 个规范码 + `Unknown` 兜底）。
///
/// 变体名由 `FROZEN` 规格逐字钉死，因此豁免 `clippy::enum_variant_names`
/// （`Ticket*`、`Trust*` 等共享前缀是线协议契约，不可改名）。
#[allow(
    clippy::enum_variant_names,
    reason = "变体名由 FROZEN 规格 02 §2.2 逐字钉死"
)]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ErrorCode {
    /// 流头魔数/长度/结构非法或头部截断。
    BadFrameHeader,
    /// 帧头/流头 `Ver` 或 `Hello` 主版本不兼容。
    UnsupportedVersion,
    /// `MsgType` 码位未分配或 `StreamKind` 未知。
    InvalidMsgType,
    /// 字段级违约（保留位、`chunk_size`、`offset`、解压、结构非法、帧类型与流类型不符等）。
    ProtocolViolation,
    /// `Len` 超过该帧类型上限。
    PayloadTooLarge,
    /// 打开代次为 0 或不大于已见最高代次。
    NonMonotonicGeneration,
    /// 迟到或零代次的帧与流头（静默丢弃）。
    StaleGeneration,
    /// 终态会话收到迟到帧或流头（静默丢弃）。
    TerminalSession,
    /// 非法状态转移。
    InvalidTransition,
    /// 中继路径出现聊天（`DEC-016`）。
    ChatRelayForbidden,
    /// 底层读写失败。
    IoError,
    /// 控制帧 JSON 解析或序列化失败（非 `Hello`）。
    CodecError,
    /// 中继票据结构非法。
    TicketMalformed,
    /// 票据 HMAC 校验失败。
    TicketInvalid,
    /// 票据角色与声明不符或非 `sender`/`receiver`。
    TicketRoleMismatch,
    /// 中继泛拒（帧类型、角色、模式或票据非法，重放）。
    TicketRejected,
    /// 票据已过期。
    TicketExpired,
    /// `ticket_id` 重放。
    TicketReplayed,
    /// 源文件变更或 `.part.meta` 绑定五元组与清单不一致。
    ManifestMismatch,
    /// `.part.meta` 损坏或无法解析。
    CorruptedMeta,
    /// 续传缓存超过 `86400 s` TTL。
    ResumeExpired,
    /// 续传偏移或前缀摘要与 `.part` 实际内容不一致。
    InvalidPrefix,
    /// 块或整文件 `blake3` 校验不一致。
    DigestMismatch,
    /// `rel_path` 不安全（`..`、绝对路径、保留名或归一化后逃逸根目录）。
    UnsafePath,
    /// 对端连接中断。
    PeerDisconnected,
    /// `name (n)` 避让 64 次后仍冲突。
    Collision,
    /// 目标文件系统不支持无覆盖原子发布（fail-closed）。
    DiskPublishUnsupportedFs,
    /// 非 Linux/Windows/macOS 目标。
    UnsupportedPlatform,
    /// 硬链已发布但源 `unlink` 失败。
    PublishedButSourceRetained,
    /// 接收磁盘空间不足。
    DiskFull,
    /// 接收目录无写入权限。
    PermissionDenied,
    /// 兼容发布模式复制中途崩溃遗留半成品。
    CompatPublishIncomplete,
    /// `replace_owned_state_file()` 目标越界（内部不变量）。
    OwnedStatePathRejected,
    /// OS 级进程单实例锁已被占用。
    AnotherInstanceRunning,
    /// SQLite 历史库损坏、不可读或迁移失败。
    HistoryStoreCorrupt,
    /// `trust_pins.json` 损坏（致命 fail-closed）。
    TrustPinsCorrupted,
    /// 对端未处于 `TrustedMatch`。
    TrustRequired,
    /// 呈交公钥与钉扎不符。
    TrustMismatch,
    /// 错配锁定落盘失败（内存保持锁定）。
    TrustMismatchPersistFailed,
    /// 6 位 SAS 比对失败。
    SasMismatch,
    /// 连续 3 次 SAS 失败进入冷却。
    PairingCooldownLocked,
    /// 任一路由携带 `Transfer-Encoding`（HTTP 400）。
    BadRequestTeHeader,
    /// PIN 格式非法（400）或 PIN 错误（401）。
    PinInvalidOrWrong,
    /// 连续 5 次错 PIN 锁定 60 s（423）。
    PinLocked60s,
    /// `Host`/`Origin`/`Sec-Fetch-Site`/令牌校验失败（403）。
    HostOriginForbidden403,
    /// 非流式请求体 3 s 内未读完（408）。
    BodyTimeout408,
    /// 非上传请求体超过 1024 B（413）。
    BodyTooLarge413,
    /// `/upload` 的 `Content-Length` 缺失或越界（411）。
    LengthRequired411,
    /// `/compat` 非 `application/json`（415）。
    UnsupportedMedia415,
    /// 上传并发槽已满（429）。
    UploadBusy429,
    /// 门户会话过期、达绝对上限或被吊销（401）。
    PortalSessionExpired,
    /// 门户证书指纹核验不一致。
    CertificateFingerprintMismatch,
    /// 授权探测范围内全部路径均未建连（Tier 4）。
    NoReachablePath,
    /// 未知字符串兜底：`1..=64 B` 纯 ASCII，序列化原样回写。
    Unknown(String),
}

impl ErrorCode {
    /// 全部 53 个规范码（§2.2 表序；不含 `Unknown`）。
    pub const ALL: [ErrorCode; CANONICAL_CODE_COUNT] = [
        ErrorCode::BadFrameHeader,
        ErrorCode::UnsupportedVersion,
        ErrorCode::InvalidMsgType,
        ErrorCode::ProtocolViolation,
        ErrorCode::PayloadTooLarge,
        ErrorCode::NonMonotonicGeneration,
        ErrorCode::StaleGeneration,
        ErrorCode::TerminalSession,
        ErrorCode::InvalidTransition,
        ErrorCode::ChatRelayForbidden,
        ErrorCode::IoError,
        ErrorCode::CodecError,
        ErrorCode::TicketMalformed,
        ErrorCode::TicketInvalid,
        ErrorCode::TicketRoleMismatch,
        ErrorCode::TicketRejected,
        ErrorCode::TicketExpired,
        ErrorCode::TicketReplayed,
        ErrorCode::ManifestMismatch,
        ErrorCode::CorruptedMeta,
        ErrorCode::ResumeExpired,
        ErrorCode::InvalidPrefix,
        ErrorCode::DigestMismatch,
        ErrorCode::UnsafePath,
        ErrorCode::PeerDisconnected,
        ErrorCode::Collision,
        ErrorCode::DiskPublishUnsupportedFs,
        ErrorCode::UnsupportedPlatform,
        ErrorCode::PublishedButSourceRetained,
        ErrorCode::DiskFull,
        ErrorCode::PermissionDenied,
        ErrorCode::CompatPublishIncomplete,
        ErrorCode::OwnedStatePathRejected,
        ErrorCode::AnotherInstanceRunning,
        ErrorCode::HistoryStoreCorrupt,
        ErrorCode::TrustPinsCorrupted,
        ErrorCode::TrustRequired,
        ErrorCode::TrustMismatch,
        ErrorCode::TrustMismatchPersistFailed,
        ErrorCode::SasMismatch,
        ErrorCode::PairingCooldownLocked,
        ErrorCode::BadRequestTeHeader,
        ErrorCode::PinInvalidOrWrong,
        ErrorCode::PinLocked60s,
        ErrorCode::HostOriginForbidden403,
        ErrorCode::BodyTimeout408,
        ErrorCode::BodyTooLarge413,
        ErrorCode::LengthRequired411,
        ErrorCode::UnsupportedMedia415,
        ErrorCode::UploadBusy429,
        ErrorCode::PortalSessionExpired,
        ErrorCode::CertificateFingerprintMismatch,
        ErrorCode::NoReachablePath,
    ];

    /// 规范码字符串；`Unknown` 原样返回其字符串。
    pub fn code(&self) -> &str {
        match self {
            ErrorCode::BadFrameHeader => "BadFrameHeader",
            ErrorCode::UnsupportedVersion => "UnsupportedVersion",
            ErrorCode::InvalidMsgType => "InvalidMsgType",
            ErrorCode::ProtocolViolation => "ProtocolViolation",
            ErrorCode::PayloadTooLarge => "PayloadTooLarge",
            ErrorCode::NonMonotonicGeneration => "NonMonotonicGeneration",
            ErrorCode::StaleGeneration => "StaleGeneration",
            ErrorCode::TerminalSession => "TerminalSession",
            ErrorCode::InvalidTransition => "InvalidTransition",
            ErrorCode::ChatRelayForbidden => "ChatRelayForbidden",
            ErrorCode::IoError => "IoError",
            ErrorCode::CodecError => "CodecError",
            ErrorCode::TicketMalformed => "TicketMalformed",
            ErrorCode::TicketInvalid => "TicketInvalid",
            ErrorCode::TicketRoleMismatch => "TicketRoleMismatch",
            ErrorCode::TicketRejected => "TicketRejected",
            ErrorCode::TicketExpired => "TicketExpired",
            ErrorCode::TicketReplayed => "TicketReplayed",
            ErrorCode::ManifestMismatch => "ManifestMismatch",
            ErrorCode::CorruptedMeta => "CorruptedMeta",
            ErrorCode::ResumeExpired => "ResumeExpired",
            ErrorCode::InvalidPrefix => "InvalidPrefix",
            ErrorCode::DigestMismatch => "DigestMismatch",
            ErrorCode::UnsafePath => "UnsafePath",
            ErrorCode::PeerDisconnected => "PeerDisconnected",
            ErrorCode::Collision => "Collision",
            ErrorCode::DiskPublishUnsupportedFs => "DiskPublishUnsupportedFs",
            ErrorCode::UnsupportedPlatform => "UnsupportedPlatform",
            ErrorCode::PublishedButSourceRetained => "PublishedButSourceRetained",
            ErrorCode::DiskFull => "DiskFull",
            ErrorCode::PermissionDenied => "PermissionDenied",
            ErrorCode::CompatPublishIncomplete => "CompatPublishIncomplete",
            ErrorCode::OwnedStatePathRejected => "OwnedStatePathRejected",
            ErrorCode::AnotherInstanceRunning => "AnotherInstanceRunning",
            ErrorCode::HistoryStoreCorrupt => "HistoryStoreCorrupt",
            ErrorCode::TrustPinsCorrupted => "TrustPinsCorrupted",
            ErrorCode::TrustRequired => "TrustRequired",
            ErrorCode::TrustMismatch => "TrustMismatch",
            ErrorCode::TrustMismatchPersistFailed => "TrustMismatchPersistFailed",
            ErrorCode::SasMismatch => "SasMismatch",
            ErrorCode::PairingCooldownLocked => "PairingCooldownLocked",
            ErrorCode::BadRequestTeHeader => "BadRequestTeHeader",
            ErrorCode::PinInvalidOrWrong => "PinInvalidOrWrong",
            ErrorCode::PinLocked60s => "PinLocked60s",
            ErrorCode::HostOriginForbidden403 => "HostOriginForbidden403",
            ErrorCode::BodyTimeout408 => "BodyTimeout408",
            ErrorCode::BodyTooLarge413 => "BodyTooLarge413",
            ErrorCode::LengthRequired411 => "LengthRequired411",
            ErrorCode::UnsupportedMedia415 => "UnsupportedMedia415",
            ErrorCode::UploadBusy429 => "UploadBusy429",
            ErrorCode::PortalSessionExpired => "PortalSessionExpired",
            ErrorCode::CertificateFingerprintMismatch => "CertificateFingerprintMismatch",
            ErrorCode::NoReachablePath => "NoReachablePath",
            ErrorCode::Unknown(s) => s.as_str(),
        }
    }

    /// 解析线上字符串：规范码 → 对应变体；其余 → `Unknown(s)`。
    ///
    /// `Unknown` 输入须 `1..=64 B` 且纯 ASCII，否则按 `ProtocolViolation` 丢弃（§2.1）。
    pub fn parse(s: &str) -> Result<Self, ProtoError> {
        match s {
            "BadFrameHeader" => Ok(ErrorCode::BadFrameHeader),
            "UnsupportedVersion" => Ok(ErrorCode::UnsupportedVersion),
            "InvalidMsgType" => Ok(ErrorCode::InvalidMsgType),
            "ProtocolViolation" => Ok(ErrorCode::ProtocolViolation),
            "PayloadTooLarge" => Ok(ErrorCode::PayloadTooLarge),
            "NonMonotonicGeneration" => Ok(ErrorCode::NonMonotonicGeneration),
            "StaleGeneration" => Ok(ErrorCode::StaleGeneration),
            "TerminalSession" => Ok(ErrorCode::TerminalSession),
            "InvalidTransition" => Ok(ErrorCode::InvalidTransition),
            "ChatRelayForbidden" => Ok(ErrorCode::ChatRelayForbidden),
            "IoError" => Ok(ErrorCode::IoError),
            "CodecError" => Ok(ErrorCode::CodecError),
            "TicketMalformed" => Ok(ErrorCode::TicketMalformed),
            "TicketInvalid" => Ok(ErrorCode::TicketInvalid),
            "TicketRoleMismatch" => Ok(ErrorCode::TicketRoleMismatch),
            "TicketRejected" => Ok(ErrorCode::TicketRejected),
            "TicketExpired" => Ok(ErrorCode::TicketExpired),
            "TicketReplayed" => Ok(ErrorCode::TicketReplayed),
            "ManifestMismatch" => Ok(ErrorCode::ManifestMismatch),
            "CorruptedMeta" => Ok(ErrorCode::CorruptedMeta),
            "ResumeExpired" => Ok(ErrorCode::ResumeExpired),
            "InvalidPrefix" => Ok(ErrorCode::InvalidPrefix),
            "DigestMismatch" => Ok(ErrorCode::DigestMismatch),
            "UnsafePath" => Ok(ErrorCode::UnsafePath),
            "PeerDisconnected" => Ok(ErrorCode::PeerDisconnected),
            "Collision" => Ok(ErrorCode::Collision),
            "DiskPublishUnsupportedFs" => Ok(ErrorCode::DiskPublishUnsupportedFs),
            "UnsupportedPlatform" => Ok(ErrorCode::UnsupportedPlatform),
            "PublishedButSourceRetained" => Ok(ErrorCode::PublishedButSourceRetained),
            "DiskFull" => Ok(ErrorCode::DiskFull),
            "PermissionDenied" => Ok(ErrorCode::PermissionDenied),
            "CompatPublishIncomplete" => Ok(ErrorCode::CompatPublishIncomplete),
            "OwnedStatePathRejected" => Ok(ErrorCode::OwnedStatePathRejected),
            "AnotherInstanceRunning" => Ok(ErrorCode::AnotherInstanceRunning),
            "HistoryStoreCorrupt" => Ok(ErrorCode::HistoryStoreCorrupt),
            "TrustPinsCorrupted" => Ok(ErrorCode::TrustPinsCorrupted),
            "TrustRequired" => Ok(ErrorCode::TrustRequired),
            "TrustMismatch" => Ok(ErrorCode::TrustMismatch),
            "TrustMismatchPersistFailed" => Ok(ErrorCode::TrustMismatchPersistFailed),
            "SasMismatch" => Ok(ErrorCode::SasMismatch),
            "PairingCooldownLocked" => Ok(ErrorCode::PairingCooldownLocked),
            "BadRequestTeHeader" => Ok(ErrorCode::BadRequestTeHeader),
            "PinInvalidOrWrong" => Ok(ErrorCode::PinInvalidOrWrong),
            "PinLocked60s" => Ok(ErrorCode::PinLocked60s),
            "HostOriginForbidden403" => Ok(ErrorCode::HostOriginForbidden403),
            "BodyTimeout408" => Ok(ErrorCode::BodyTimeout408),
            "BodyTooLarge413" => Ok(ErrorCode::BodyTooLarge413),
            "LengthRequired411" => Ok(ErrorCode::LengthRequired411),
            "UnsupportedMedia415" => Ok(ErrorCode::UnsupportedMedia415),
            "UploadBusy429" => Ok(ErrorCode::UploadBusy429),
            "PortalSessionExpired" => Ok(ErrorCode::PortalSessionExpired),
            "CertificateFingerprintMismatch" => Ok(ErrorCode::CertificateFingerprintMismatch),
            "NoReachablePath" => Ok(ErrorCode::NoReachablePath),
            other => Self::new_unknown(other),
        }
    }

    /// 构造 `Unknown` 兜底：须 `1..=64 B` 且纯 ASCII，否则 `ProtocolViolation`。
    fn new_unknown(s: &str) -> Result<Self, ProtoError> {
        if matches!(s.len(), 1..=MAX_CODE_BYTES) && s.is_ascii() {
            Ok(ErrorCode::Unknown(s.to_owned()))
        } else {
            Err(ProtoError::ProtocolViolation {
                reason: "error_code",
            })
        }
    }

    /// 所属层级；`Unknown` 为 `None`。
    pub const fn layer(&self) -> Option<ErrorLayer> {
        match self {
            ErrorCode::BadFrameHeader
            | ErrorCode::UnsupportedVersion
            | ErrorCode::InvalidMsgType
            | ErrorCode::ProtocolViolation
            | ErrorCode::PayloadTooLarge
            | ErrorCode::NonMonotonicGeneration
            | ErrorCode::StaleGeneration
            | ErrorCode::TerminalSession
            | ErrorCode::InvalidTransition
            | ErrorCode::ChatRelayForbidden
            | ErrorCode::IoError
            | ErrorCode::CodecError => Some(ErrorLayer::Protocol),
            ErrorCode::TicketMalformed
            | ErrorCode::TicketInvalid
            | ErrorCode::TicketRoleMismatch
            | ErrorCode::TicketRejected
            | ErrorCode::TicketExpired
            | ErrorCode::TicketReplayed
            | ErrorCode::ManifestMismatch
            | ErrorCode::CorruptedMeta
            | ErrorCode::ResumeExpired
            | ErrorCode::InvalidPrefix
            | ErrorCode::DigestMismatch
            | ErrorCode::UnsafePath
            | ErrorCode::PeerDisconnected => Some(ErrorLayer::Transport),
            ErrorCode::Collision
            | ErrorCode::DiskPublishUnsupportedFs
            | ErrorCode::UnsupportedPlatform
            | ErrorCode::PublishedButSourceRetained
            | ErrorCode::DiskFull
            | ErrorCode::PermissionDenied
            | ErrorCode::CompatPublishIncomplete
            | ErrorCode::OwnedStatePathRejected
            | ErrorCode::AnotherInstanceRunning
            | ErrorCode::HistoryStoreCorrupt => Some(ErrorLayer::StoragePublish),
            ErrorCode::TrustPinsCorrupted
            | ErrorCode::TrustRequired
            | ErrorCode::TrustMismatch
            | ErrorCode::TrustMismatchPersistFailed
            | ErrorCode::SasMismatch
            | ErrorCode::PairingCooldownLocked => Some(ErrorLayer::TrustPairing),
            ErrorCode::BadRequestTeHeader
            | ErrorCode::PinInvalidOrWrong
            | ErrorCode::PinLocked60s
            | ErrorCode::HostOriginForbidden403
            | ErrorCode::BodyTimeout408
            | ErrorCode::BodyTooLarge413
            | ErrorCode::LengthRequired411
            | ErrorCode::UnsupportedMedia415
            | ErrorCode::UploadBusy429
            | ErrorCode::PortalSessionExpired
            | ErrorCode::CertificateFingerprintMismatch => Some(ErrorLayer::PortalAuth),
            ErrorCode::NoReachablePath => Some(ErrorLayer::Connectivity),
            ErrorCode::Unknown(_) => None,
        }
    }

    /// 是否对最终用户可见（§2.2「用户可见」列）；`Unknown` 为 `None`。
    pub const fn is_user_visible(&self) -> Option<bool> {
        match self {
            ErrorCode::StaleGeneration
            | ErrorCode::TerminalSession
            | ErrorCode::OwnedStatePathRejected => Some(false),
            ErrorCode::Unknown(_) => None,
            _ => Some(true),
        }
    }

    /// 是否为规范码（即非 `Unknown`）。
    pub const fn is_canonical(&self) -> bool {
        !matches!(self, ErrorCode::Unknown(_))
    }
}

impl core::fmt::Display for ErrorCode {
    /// 只输出规范码（`Unknown` 原样输出其字符串）。
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// 一个别名拼写到其规范码的映射（仅用于展示/目录解析，**不**参与 wire 解析）。
///
/// 别名取自 §2.3、§2.4 与 `error_catalog.ts` 现行别名表；与规范码不同名，且各自只指向一个规范码。
pub const ALIASES: [(&str, ErrorCode); 15] = [
    ("BadMagic", ErrorCode::BadFrameHeader),
    ("UnknownFrameKind", ErrorCode::InvalidMsgType),
    ("FrameTooLarge", ErrorCode::PayloadTooLarge),
    ("ChatRelayDisallowed", ErrorCode::ChatRelayForbidden),
    ("manifest_mismatch", ErrorCode::ManifestMismatch),
    ("SourceChanged", ErrorCode::ManifestMismatch),
    ("same_mtime_content", ErrorCode::ManifestMismatch),
    ("corrupted_meta", ErrorCode::CorruptedMeta),
    ("expired", ErrorCode::ResumeExpired),
    ("HashMismatch", ErrorCode::DigestMismatch),
    ("invalid_prefix", ErrorCode::InvalidPrefix),
    ("StoreCorruptOrUnreadable", ErrorCode::TrustPinsCorrupted),
    ("MismatchLocked", ErrorCode::TrustMismatch),
    ("TrustedMismatch", ErrorCode::TrustMismatch),
    (
        "MismatchPersistFailed",
        ErrorCode::TrustMismatchPersistFailed,
    ),
];

/// 解析别名到规范码；规范码本身或未知拼写返回 `None`。
pub fn resolve_alias(alias: &str) -> Option<ErrorCode> {
    ALIASES
        .iter()
        .find(|(name, _)| *name == alias)
        .map(|(_, code)| code.clone())
}

impl Serialize for ErrorCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.code())
    }
}

impl<'de> Deserialize<'de> for ErrorCode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct CodeVisitor;

        impl de::Visitor<'_> for CodeVisitor {
            type Value = ErrorCode;

            fn expecting(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str("an error code string")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<ErrorCode, E> {
                ErrorCode::parse(v).map_err(|_| {
                    E::custom(format!(
                        "{}error_code must be 1..=64 ASCII bytes",
                        crate::json_scalar::FIELD_VIOLATION_MARKER
                    ))
                })
            }
        }

        deserializer.deserialize_str(CodeVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_codes_round_trip_and_match_pattern() {
        assert_eq!(ErrorCode::ALL.len(), CANONICAL_CODE_COUNT);
        for code in ErrorCode::ALL {
            let s = code.code();
            assert_eq!(ErrorCode::parse(s).as_ref(), Ok(&code));
            assert!((1..=MAX_CODE_BYTES).contains(&s.len()));
            assert!(
                s.as_bytes()[0].is_ascii_uppercase()
                    && s.bytes().all(|b| b.is_ascii_alphanumeric())
            );
            assert!(code.layer().is_some());
            assert!(code.is_user_visible().is_some());
        }
    }

    #[test]
    fn unknown_is_bounded() {
        assert_eq!(
            ErrorCode::parse("SomethingNew"),
            Ok(ErrorCode::Unknown("SomethingNew".into()))
        );
        assert_eq!(
            ErrorCode::parse(""),
            Err(ProtoError::ProtocolViolation {
                reason: "error_code"
            })
        );
        assert_eq!(
            ErrorCode::parse(&"A".repeat(65)),
            Err(ProtoError::ProtocolViolation {
                reason: "error_code"
            })
        );
        assert_eq!(
            ErrorCode::parse("含非ASCII"),
            Err(ProtoError::ProtocolViolation {
                reason: "error_code"
            })
        );
    }

    #[test]
    fn aliases_are_disjoint_from_canonical_and_unique() {
        let mut seen = std::collections::HashSet::new();
        for (alias, code) in ALIASES {
            assert_ne!(alias, code.code());
            assert!(ErrorCode::parse(alias).as_ref() == Ok(&ErrorCode::Unknown(alias.to_owned())));
            assert!(seen.insert(alias));
            assert_eq!(resolve_alias(alias), Some(code));
        }
        assert!(resolve_alias("ProtocolViolation").is_none());
    }

    #[test]
    fn unknown_codes_round_trip_and_out_of_range_is_rejected() {
        // 测试专用的审计护栏码不进生产源码（§7 自检要求 `grep` 无输出），其「不在枚举内」的断言
        // 由集成测试 `fixtures_error_codes` 读取夹具 `testOnlyCodes` 完成；此处只验证兜底通则。
        for name in ["SomethingNew", "BrandNewCode", &"X".repeat(64)] {
            let code = ErrorCode::parse(name).unwrap();
            assert_eq!(code, ErrorCode::Unknown(name.to_owned()));
            assert!(!code.is_canonical());
            assert_eq!(code.to_string(), name);
        }
    }
}
