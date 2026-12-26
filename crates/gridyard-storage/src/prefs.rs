// SPDX-License-Identifier: MIT OR Apache-2.0
//! `app_preferences` 封闭键集（`03` §3.4，`B2-D18`）。
//!
//! 写入仅接受 17 个键与各自的严格类型（serde 模型）；库中 `value_json` 只存该键的 JSON 值本身。
//! 未知键由其他版本或人工写入时**保留不删、不导出**：本模块的类型根本无法寻址它们。
//! HTTP 兼容档开启状态不落库（`04` §1.5），因此键集中没有它。

use std::path::Path;

use serde::de::Error as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{StorageError, invalid_argument};
use crate::string_enum::string_enum;
use crate::util::parse_decimal_u64;

/// `resume_quota_bytes` 默认值：10 GiB。
pub const DEFAULT_RESUME_QUOTA_BYTES: u64 = 10_737_418_240;
/// `resume_ttl_hours` 默认值。
pub const DEFAULT_RESUME_TTL_HOURS: u32 = 24;
/// `resume_ttl_hours` 允许上限（1 小时 … 1 年，超出即视为异常输入）。
pub const MAX_RESUME_TTL_HOURS: u32 = 8760;
/// `web_portal_port` 默认值。
pub const DEFAULT_WEB_PORTAL_PORT: u16 = 8443;
/// `web_portal_port` 下界（特权端口禁用）。
pub const MIN_WEB_PORTAL_PORT: u16 = 1024;
/// `listen_port` 下界（特权端口禁用）。
pub const MIN_LISTEN_PORT: u16 = 1024;
/// `device_name` 字节上限。
pub const MAX_DEVICE_NAME_BYTES: usize = 64;
/// `receive_dir` 字节上限。
pub const MAX_RECEIVE_DIR_BYTES: usize = 4096;

string_enum! {
    /// 界面材质（`material_mode`；Linux 强制 `Solid` 由上层处理）。
    pub enum MaterialMode {
        /// 跟随系统。
        Auto = "auto",
        /// 玻璃。
        Glass = "glass",
        /// 纯色。
        Solid = "solid",
    }
}

string_enum! {
    /// 外观（`appearance`）。
    pub enum Appearance {
        /// 跟随系统。
        System = "system",
        /// 浅色。
        Light = "light",
        /// 深色。
        Dark = "dark",
    }
}

string_enum! {
    /// 动效（`motion`）。
    pub enum Motion {
        /// 跟随系统。
        Auto = "auto",
        /// 减弱。
        Reduced = "reduced",
    }
}

string_enum! {
    /// 未知保留路径策略（`unknown_retention_path_policy`，默认 `Block`）。
    pub enum RetentionPathPolicy {
        /// 阻断。
        Block = "block",
        /// 询问。
        Ask = "ask",
        /// 放行。
        Allow = "allow",
    }
}

string_enum! {
    /// 通知隐私（`notification_privacy`，默认隐藏内容）。
    pub enum NotificationPrivacy {
        /// 隐藏内容。
        HideContent = "hide_content",
        /// 显示发送者与条数。
        ShowSenderAndCount = "show_sender_and_count",
    }
}

/// `app_preferences` 的 17 个封闭键。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreferenceKey {
    /// 接收目录：绝对路径字符串；无默认，首次运行由用户选择；不导出。
    ReceiveDir,
    /// 续传配额：`u64` 十进制字符串；导出。
    ResumeQuotaBytes,
    /// 续传保留小时数：整数；导出。
    ResumeTtlHours,
    /// 兼容发布模式：布尔，默认关闭（`DEC-020`）；不导出。
    CompatPublishMode,
    /// 界面材质：枚举；导出。
    MaterialMode,
    /// 外观：枚举；导出。
    Appearance,
    /// 动效：枚举；导出。
    Motion,
    /// 未知保留路径策略：枚举；不导出。
    UnknownRetentionPathPolicy,
    /// 通知隐私：枚举；导出。
    NotificationPrivacy,
    /// 设备名：≤ 64 B 字符串；不导出。
    DeviceName,
    /// Web 门户开关：布尔，默认关闭；不导出。
    WebPortalEnabled,
    /// Web 门户端口：`1024..=65535` 整数；不导出。
    WebPortalPort,
    /// 稳定监听端口：`1024..=65535` 整数；无默认（首启 OS 分配后写回）；不导出。
    ListenPort,
    /// 在线存在性自动刷新：布尔，默认开启（`DEC-024` B14）；不导出。
    PresenceAutoRefresh,
    /// 校内协调服开关，默认关闭。
    CoordServerEnabled,
    /// 目标 IP 字面量与端口。
    CoordServerAddr,
    /// 校内目录隔离分区。
    CoordPartition,
}

const KEY_NAMES: [&str; 17] = [
    "receive_dir",
    "resume_quota_bytes",
    "resume_ttl_hours",
    "compat_publish_mode",
    "material_mode",
    "appearance",
    "motion",
    "unknown_retention_path_policy",
    "notification_privacy",
    "device_name",
    "web_portal_enabled",
    "web_portal_port",
    "listen_port",
    "presence_auto_refresh",
    "coord_server_enabled",
    "coord_server_addr",
    "coord_partition",
];

impl PreferenceKey {
    /// 全部 17 个键（`03` §3.4 表序）。
    pub const ALL: [Self; 17] = [
        Self::ReceiveDir,
        Self::ResumeQuotaBytes,
        Self::ResumeTtlHours,
        Self::CompatPublishMode,
        Self::MaterialMode,
        Self::Appearance,
        Self::Motion,
        Self::UnknownRetentionPathPolicy,
        Self::NotificationPrivacy,
        Self::DeviceName,
        Self::WebPortalEnabled,
        Self::WebPortalPort,
        Self::ListenPort,
        Self::PresenceAutoRefresh,
        Self::CoordServerEnabled,
        Self::CoordServerAddr,
        Self::CoordPartition,
    ];

    /// 键名（即数据库主键与 JSON 键）。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        KEY_NAMES[self as usize]
    }

    /// 由键名解析；未知键返回 `None`。
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|key| key.as_str() == text)
    }

    /// 是否属于业务备份导出白名单（6 键）。
    #[must_use]
    pub const fn is_exported(self) -> bool {
        matches!(
            self,
            Self::ResumeQuotaBytes
                | Self::ResumeTtlHours
                | Self::MaterialMode
                | Self::Appearance
                | Self::Motion
                | Self::NotificationPrivacy
        )
    }

    /// 规格默认值；`receive_dir`（首次运行由用户选择）与 `device_name`（取主机名，由上层决定）
    /// 没有常量默认值，返回 `None`。
    #[must_use]
    pub fn default_value(self) -> Option<PreferenceValue> {
        match self {
            Self::ReceiveDir | Self::DeviceName | Self::ListenPort => None,
            Self::ResumeQuotaBytes => Some(PreferenceValue::ResumeQuotaBytes(
                DEFAULT_RESUME_QUOTA_BYTES,
            )),
            Self::ResumeTtlHours => Some(PreferenceValue::ResumeTtlHours(DEFAULT_RESUME_TTL_HOURS)),
            Self::CompatPublishMode => Some(PreferenceValue::CompatPublishMode(false)),
            Self::MaterialMode => Some(PreferenceValue::MaterialMode(MaterialMode::Auto)),
            Self::Appearance => Some(PreferenceValue::Appearance(Appearance::System)),
            Self::Motion => Some(PreferenceValue::Motion(Motion::Auto)),
            Self::UnknownRetentionPathPolicy => Some(PreferenceValue::UnknownRetentionPathPolicy(
                RetentionPathPolicy::Block,
            )),
            Self::NotificationPrivacy => Some(PreferenceValue::NotificationPrivacy(
                NotificationPrivacy::HideContent,
            )),
            Self::WebPortalEnabled => Some(PreferenceValue::WebPortalEnabled(false)),
            Self::WebPortalPort => Some(PreferenceValue::WebPortalPort(DEFAULT_WEB_PORTAL_PORT)),
            Self::CoordServerEnabled => Some(PreferenceValue::CoordServerEnabled(false)),
            Self::CoordServerAddr => Some(PreferenceValue::CoordServerAddr(String::new())),
            Self::CoordPartition => Some(PreferenceValue::CoordPartition(String::new())),
            Self::PresenceAutoRefresh => Some(PreferenceValue::PresenceAutoRefresh(true)),
        }
    }
}

/// 与某个 [`PreferenceKey`] 配对的强类型偏好值。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreferenceValue {
    /// 绝对路径字符串。
    ReceiveDir(String),
    /// `u64`，JSON 为十进制字符串。
    ResumeQuotaBytes(u64),
    /// 小时数。
    ResumeTtlHours(u32),
    /// 布尔。
    CompatPublishMode(bool),
    /// 材质。
    MaterialMode(MaterialMode),
    /// 外观。
    Appearance(Appearance),
    /// 动效。
    Motion(Motion),
    /// 未知保留路径策略。
    UnknownRetentionPathPolicy(RetentionPathPolicy),
    /// 通知隐私。
    NotificationPrivacy(NotificationPrivacy),
    /// 设备名（≤ 64 B）。
    DeviceName(String),
    /// 布尔。
    WebPortalEnabled(bool),
    /// 端口。
    WebPortalPort(u16),
    /// 稳定监听端口（`1024..=65535`）。
    ListenPort(u16),
    /// 在线存在性自动刷新（布尔）。
    PresenceAutoRefresh(bool),
    /// 协调服开关。
    CoordServerEnabled(bool),
    /// 目标地址或空串。
    CoordServerAddr(String),
    /// 分区名或空串。
    CoordPartition(String),
}

impl PreferenceValue {
    /// 本值所属的键。
    #[must_use]
    pub const fn key(&self) -> PreferenceKey {
        match self {
            Self::ReceiveDir(_) => PreferenceKey::ReceiveDir,
            Self::ResumeQuotaBytes(_) => PreferenceKey::ResumeQuotaBytes,
            Self::ResumeTtlHours(_) => PreferenceKey::ResumeTtlHours,
            Self::CompatPublishMode(_) => PreferenceKey::CompatPublishMode,
            Self::MaterialMode(_) => PreferenceKey::MaterialMode,
            Self::Appearance(_) => PreferenceKey::Appearance,
            Self::Motion(_) => PreferenceKey::Motion,
            Self::UnknownRetentionPathPolicy(_) => PreferenceKey::UnknownRetentionPathPolicy,
            Self::NotificationPrivacy(_) => PreferenceKey::NotificationPrivacy,
            Self::DeviceName(_) => PreferenceKey::DeviceName,
            Self::WebPortalEnabled(_) => PreferenceKey::WebPortalEnabled,
            Self::WebPortalPort(_) => PreferenceKey::WebPortalPort,
            Self::ListenPort(_) => PreferenceKey::ListenPort,
            Self::CoordServerEnabled(_) => PreferenceKey::CoordServerEnabled,
            Self::CoordServerAddr(_) => PreferenceKey::CoordServerAddr,
            Self::CoordPartition(_) => PreferenceKey::CoordPartition,
            Self::PresenceAutoRefresh(_) => PreferenceKey::PresenceAutoRefresh,
        }
    }

    /// 本值的 JSON 表示（即 `value_json` 与备份中的写法）。
    #[must_use]
    pub fn to_json(&self) -> Value {
        match self {
            Self::CoordServerAddr(path)
            | Self::CoordPartition(path)
            | Self::ReceiveDir(path)
            | Self::DeviceName(path) => Value::String(path.clone()),
            Self::ResumeQuotaBytes(bytes) => Value::String(bytes.to_string()),
            Self::ResumeTtlHours(hours) => Value::from(*hours),
            Self::CoordServerEnabled(flag)
            | Self::CompatPublishMode(flag)
            | Self::WebPortalEnabled(flag)
            | Self::PresenceAutoRefresh(flag) => Value::Bool(*flag),
            Self::MaterialMode(mode) => Value::String(mode.as_str().to_owned()),
            Self::Appearance(mode) => Value::String(mode.as_str().to_owned()),
            Self::Motion(mode) => Value::String(mode.as_str().to_owned()),
            Self::UnknownRetentionPathPolicy(policy) => Value::String(policy.as_str().to_owned()),
            Self::NotificationPrivacy(privacy) => Value::String(privacy.as_str().to_owned()),
            Self::WebPortalPort(port) | Self::ListenPort(port) => Value::from(*port),
        }
    }

    /// 严格解析：键与类型必须严格对应（字符串不接受数字、数字不接受字符串、枚举只认封闭值）。
    pub fn parse(key: PreferenceKey, json: &Value) -> Result<Self, StorageError> {
        let value = match (key, json) {
            (PreferenceKey::ReceiveDir, _) => {
                Self::ReceiveDir(String::deserialize(json).map_err(StorageError::from)?)
            }
            (PreferenceKey::ResumeQuotaBytes, Value::String(text)) => {
                Self::ResumeQuotaBytes(parse_decimal_u64(text).ok_or_else(|| {
                    StorageError::from(serde_json::Error::custom("invalid decimal u64 string"))
                })?)
            }
            (PreferenceKey::ResumeTtlHours, _) => {
                Self::ResumeTtlHours(u32::deserialize(json).map_err(StorageError::from)?)
            }
            (PreferenceKey::CompatPublishMode, _) => {
                Self::CompatPublishMode(bool::deserialize(json).map_err(StorageError::from)?)
            }
            (PreferenceKey::MaterialMode, _) => {
                Self::MaterialMode(MaterialMode::deserialize(json).map_err(StorageError::from)?)
            }
            (PreferenceKey::Appearance, _) => {
                Self::Appearance(Appearance::deserialize(json).map_err(StorageError::from)?)
            }
            (PreferenceKey::Motion, _) => {
                Self::Motion(Motion::deserialize(json).map_err(StorageError::from)?)
            }
            (PreferenceKey::UnknownRetentionPathPolicy, _) => Self::UnknownRetentionPathPolicy(
                RetentionPathPolicy::deserialize(json).map_err(StorageError::from)?,
            ),
            (PreferenceKey::NotificationPrivacy, _) => Self::NotificationPrivacy(
                NotificationPrivacy::deserialize(json).map_err(StorageError::from)?,
            ),
            (PreferenceKey::DeviceName, _) => {
                Self::DeviceName(String::deserialize(json).map_err(StorageError::from)?)
            }
            (PreferenceKey::WebPortalEnabled, _) => {
                Self::WebPortalEnabled(bool::deserialize(json).map_err(StorageError::from)?)
            }
            (PreferenceKey::WebPortalPort, _) => {
                Self::WebPortalPort(u16::deserialize(json).map_err(StorageError::from)?)
            }
            (PreferenceKey::ListenPort, _) => {
                Self::ListenPort(u16::deserialize(json).map_err(StorageError::from)?)
            }
            (PreferenceKey::CoordServerEnabled, _) => {
                Self::CoordServerEnabled(bool::deserialize(json)?)
            }
            (PreferenceKey::CoordServerAddr, _) => {
                Self::CoordServerAddr(String::deserialize(json)?)
            }
            (PreferenceKey::CoordPartition, _) => Self::CoordPartition(String::deserialize(json)?),
            (PreferenceKey::PresenceAutoRefresh, _) => {
                Self::PresenceAutoRefresh(bool::deserialize(json).map_err(StorageError::from)?)
            }
            (PreferenceKey::ResumeQuotaBytes, _) => {
                return Err(StorageError::from(serde_json::Error::custom(
                    "resume_quota_bytes must be a decimal u64 string",
                )));
            }
        };
        value.validate()?;
        Ok(value)
    }

    /// 取值范围校验（绝对路径、端口区间、名称长度等）。
    pub fn validate(&self) -> Result<(), StorageError> {
        match self {
            Self::ReceiveDir(path) => {
                if !Path::new(path).is_absolute()
                    || path.len() > MAX_RECEIVE_DIR_BYTES
                    || path.contains('\0')
                {
                    return Err(invalid_argument("receive_dir"));
                }
            }
            Self::ResumeTtlHours(hours) => {
                if *hours == 0 || *hours > MAX_RESUME_TTL_HOURS {
                    return Err(invalid_argument("resume_ttl_hours"));
                }
            }
            Self::DeviceName(name) => {
                if name.is_empty()
                    || name.len() > MAX_DEVICE_NAME_BYTES
                    || name.chars().any(char::is_control)
                {
                    return Err(invalid_argument("device_name"));
                }
            }
            Self::WebPortalPort(port) if *port < MIN_WEB_PORTAL_PORT => {
                return Err(invalid_argument("web_portal_port"));
            }
            Self::CoordServerAddr(addr) if !addr.is_empty() && !valid_coord_addr(addr) => {
                return Err(invalid_argument("coord_server_addr"));
            }
            Self::CoordPartition(partition)
                if partition.len() > 64
                    || !partition
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')) =>
            {
                return Err(invalid_argument("coord_partition"));
            }
            Self::ListenPort(port) if *port < MIN_LISTEN_PORT => {
                return Err(invalid_argument("listen_port"));
            }
            _ => {}
        }
        Ok(())
    }
}

fn valid_coord_addr(addr: &str) -> bool {
    use std::net::{IpAddr, SocketAddr};
    let Ok(socket) = addr.parse::<SocketAddr>() else {
        return false;
    };
    if socket.port() == 0
        || addr.contains('%')
        || addr
            .rsplit_once(':')
            .is_some_and(|(_, port)| port.starts_with('0'))
    {
        return false;
    }
    match socket.ip().to_canonical() {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_unique_local() || ip.is_loopback() || ip.is_unicast_link_local(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordination_preferences_never_export_and_fail_closed() {
        use PreferenceKey::*;
        for key in [CoordServerEnabled, CoordServerAddr, CoordPartition] {
            assert!(!key.is_exported());
        }
        assert_eq!(PreferenceKey::parse("auth_token"), None);
        for addr in [
            "example.invalid:9999",
            "192.0.2.1:99",
            "[2001:db8::1]:80",
            "127.0.0.1:0",
            "127.0.0.1:0001",
            "[::ffff:192.0.2.1]:80",
            "0.0.0.0:5",
            "[::1%1]:123",
        ] {
            assert!(
                PreferenceValue::CoordServerAddr(addr.to_owned())
                    .validate()
                    .is_err()
            );
        }
        for part in ["x".repeat(65), "中文".into(), "a/b".into()] {
            assert!(PreferenceValue::CoordPartition(part).validate().is_err());
        }
    }

    fn sample(key: PreferenceKey) -> PreferenceValue {
        match key {
            PreferenceKey::ReceiveDir => PreferenceValue::ReceiveDir(
                std::env::temp_dir()
                    .join("接收")
                    .to_string_lossy()
                    .into_owned(),
            ),
            PreferenceKey::ResumeQuotaBytes => PreferenceValue::ResumeQuotaBytes(u64::MAX),
            PreferenceKey::ResumeTtlHours => PreferenceValue::ResumeTtlHours(24),
            PreferenceKey::CompatPublishMode => PreferenceValue::CompatPublishMode(false),
            PreferenceKey::MaterialMode => PreferenceValue::MaterialMode(MaterialMode::Solid),
            PreferenceKey::Appearance => PreferenceValue::Appearance(Appearance::Dark),
            PreferenceKey::Motion => PreferenceValue::Motion(Motion::Reduced),
            PreferenceKey::UnknownRetentionPathPolicy => {
                PreferenceValue::UnknownRetentionPathPolicy(RetentionPathPolicy::Ask)
            }
            PreferenceKey::NotificationPrivacy => {
                PreferenceValue::NotificationPrivacy(NotificationPrivacy::ShowSenderAndCount)
            }
            PreferenceKey::DeviceName => PreferenceValue::DeviceName("hostname".to_owned()),
            PreferenceKey::WebPortalEnabled => PreferenceValue::WebPortalEnabled(true),
            PreferenceKey::WebPortalPort => PreferenceValue::WebPortalPort(8443),
            PreferenceKey::ListenPort => PreferenceValue::ListenPort(35200),
            PreferenceKey::PresenceAutoRefresh => PreferenceValue::PresenceAutoRefresh(true),
            PreferenceKey::CoordServerEnabled => PreferenceValue::CoordServerEnabled(true),
            PreferenceKey::CoordServerAddr => {
                PreferenceValue::CoordServerAddr("[::1]:9000".to_owned())
            }
            PreferenceKey::CoordPartition => PreferenceValue::CoordPartition("test-lab".to_owned()),
        }
    }

    #[test]
    fn closed_set_has_17_keys_with_exact_names() {
        assert_eq!(PreferenceKey::ALL.len(), 17);
        let names: Vec<&str> = PreferenceKey::ALL.iter().map(|key| key.as_str()).collect();
        assert_eq!(
            names,
            [
                "receive_dir",
                "resume_quota_bytes",
                "resume_ttl_hours",
                "compat_publish_mode",
                "material_mode",
                "appearance",
                "motion",
                "unknown_retention_path_policy",
                "notification_privacy",
                "device_name",
                "web_portal_enabled",
                "web_portal_port",
                "listen_port",
                "presence_auto_refresh",
                "coord_server_enabled",
                "coord_server_addr",
                "coord_partition",
            ]
        );
        for key in PreferenceKey::ALL {
            assert_eq!(PreferenceKey::parse(key.as_str()), Some(key));
            assert_eq!(serde_json::to_value(key).unwrap(), key.as_str());
        }
        assert!(PreferenceKey::parse("http_compat_enabled").is_none());
        assert!(PreferenceKey::parse("Receive_Dir").is_none());
        let exported: Vec<PreferenceKey> = PreferenceKey::ALL
            .into_iter()
            .filter(|key| key.is_exported())
            .collect();
        assert_eq!(exported.len(), 6);
    }

    #[test]
    fn every_key_round_trips_through_json() {
        for key in PreferenceKey::ALL {
            let value = sample(key);
            assert_eq!(value.key(), key);
            let parsed = PreferenceValue::parse(key, &value.to_json()).unwrap();
            assert_eq!(parsed, value);
        }
        assert_eq!(
            PreferenceValue::ResumeQuotaBytes(10_737_418_240).to_json(),
            serde_json::json!("10737418240")
        );
    }

    #[test]
    fn parsing_is_strict_on_type_and_range() {
        let err = |key: PreferenceKey, json: Value| PreferenceValue::parse(key, &json).unwrap_err();
        assert_eq!(
            err(PreferenceKey::ResumeQuotaBytes, serde_json::json!(24)).code(),
            "CodecError"
        );
        assert!(
            PreferenceValue::parse(PreferenceKey::ResumeQuotaBytes, &serde_json::json!("-1"))
                .is_err()
        );
        assert!(
            PreferenceValue::parse(PreferenceKey::ResumeQuotaBytes, &serde_json::json!("0x10"))
                .is_err()
        );
        assert!(
            PreferenceValue::parse(PreferenceKey::ResumeTtlHours, &serde_json::json!("24"))
                .is_err()
        );
        assert!(
            PreferenceValue::parse(PreferenceKey::ResumeTtlHours, &serde_json::json!(24.0))
                .is_err()
        );
        assert!(
            PreferenceValue::parse(PreferenceKey::ResumeTtlHours, &serde_json::json!(0)).is_err()
        );
        assert!(
            PreferenceValue::parse(PreferenceKey::ResumeTtlHours, &serde_json::json!(8761))
                .is_err()
        );
        assert!(
            PreferenceValue::parse(PreferenceKey::ResumeTtlHours, &serde_json::json!(-1)).is_err()
        );
        assert!(
            PreferenceValue::parse(
                PreferenceKey::CompatPublishMode,
                &serde_json::json!("false")
            )
            .is_err()
        );
        assert!(
            PreferenceValue::parse(PreferenceKey::MaterialMode, &serde_json::json!("neon"))
                .is_err()
        );
        assert!(
            PreferenceValue::parse(PreferenceKey::MaterialMode, &serde_json::json!("Auto"))
                .is_err()
        );
        assert!(
            PreferenceValue::parse(
                PreferenceKey::NotificationPrivacy,
                &serde_json::json!("show_everything")
            )
            .is_err()
        );
        assert!(
            PreferenceValue::parse(
                PreferenceKey::UnknownRetentionPathPolicy,
                &serde_json::json!("ALLOW")
            )
            .is_err()
        );
        assert!(
            PreferenceValue::parse(
                PreferenceKey::ReceiveDir,
                &serde_json::json!("relative/dir")
            )
            .is_err()
        );
        assert!(PreferenceValue::parse(PreferenceKey::ReceiveDir, &serde_json::json!(42)).is_err());
        assert!(PreferenceValue::parse(PreferenceKey::DeviceName, &serde_json::json!("")).is_err());
        assert!(
            PreferenceValue::parse(
                PreferenceKey::DeviceName,
                &serde_json::json!("a".repeat(65))
            )
            .is_err()
        );
        assert!(
            PreferenceValue::parse(PreferenceKey::DeviceName, &serde_json::json!("a\u{1f}b"))
                .is_err()
        );
        assert_eq!(
            PreferenceValue::parse(
                PreferenceKey::DeviceName,
                &serde_json::json!("a".repeat(64))
            )
            .unwrap(),
            PreferenceValue::DeviceName("a".repeat(64))
        );
        assert!(
            PreferenceValue::parse(PreferenceKey::WebPortalPort, &serde_json::json!(1023)).is_err()
        );
        assert!(
            PreferenceValue::parse(PreferenceKey::WebPortalPort, &serde_json::json!(65536))
                .is_err()
        );
        assert!(
            PreferenceValue::parse(PreferenceKey::WebPortalPort, &serde_json::json!("8443"))
                .is_err()
        );
        assert!(PreferenceValue::parse(PreferenceKey::ListenPort, &serde_json::json!(0)).is_err());
        assert!(PreferenceValue::parse(PreferenceKey::ListenPort, &serde_json::json!(80)).is_err());
        assert!(
            PreferenceValue::parse(PreferenceKey::ListenPort, &serde_json::json!(1023)).is_err()
        );
        assert!(
            PreferenceValue::parse(PreferenceKey::ListenPort, &serde_json::json!(65536)).is_err()
        );
        assert!(
            PreferenceValue::parse(PreferenceKey::ListenPort, &serde_json::json!("35200")).is_err()
        );
        assert_eq!(
            PreferenceValue::parse(PreferenceKey::ListenPort, &serde_json::json!(1024)).unwrap(),
            PreferenceValue::ListenPort(1024)
        );
        assert_eq!(
            PreferenceValue::parse(PreferenceKey::ListenPort, &serde_json::json!(65535)).unwrap(),
            PreferenceValue::ListenPort(65535)
        );
    }

    #[test]
    fn spec_defaults() {
        assert_eq!(
            PreferenceKey::ResumeQuotaBytes.default_value(),
            Some(PreferenceValue::ResumeQuotaBytes(10_737_418_240))
        );
        assert_eq!(
            PreferenceKey::ResumeTtlHours.default_value().unwrap(),
            PreferenceValue::ResumeTtlHours(24)
        );
        assert_eq!(PreferenceKey::ReceiveDir.default_value(), None);
        assert_eq!(PreferenceKey::DeviceName.default_value(), None);
        assert_eq!(PreferenceKey::ListenPort.default_value(), None);
        assert!(!PreferenceKey::ListenPort.is_exported());
        assert_eq!(
            PreferenceKey::WebPortalPort.default_value(),
            Some(PreferenceValue::WebPortalPort(8443))
        );
        assert_eq!(
            PreferenceKey::UnknownRetentionPathPolicy.default_value(),
            Some(PreferenceValue::UnknownRetentionPathPolicy(
                RetentionPathPolicy::Block
            ))
        );
        for key in PreferenceKey::ALL {
            if let Some(value) = key.default_value() {
                assert_eq!(value.key(), key);
                assert!(value.validate().is_ok());
            }
        }
    }
}
