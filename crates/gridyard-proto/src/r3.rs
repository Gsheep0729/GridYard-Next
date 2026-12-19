// SPDX-License-Identifier: MIT OR Apache-2.0
//! R3 网络诊断结构化 JSON Schema（规格 02 §5，事实与未知双分，`B2-D13`）。
//!
//! 超时**不能**唯一归因于 AP 隔离；可见路由无公网跳**不能**证明物理留域。因此
//! `claimedRootCause` 恒为 `null`、`guessesAllowed` 恒为 `false`、`redacted` 恒为 `true`；
//! `retentionStatus` 仅 `lan` / `unknown` 两值，未证实即 `unknown`；根因一律进入 `unknownItems`。
//!
//! 严格 serde 模型：`deny_unknown_fields`，常量与枚举逐项校验；`m8` 原型的 `unknowns` 键被拒。
//! 脱敏约束：`target` 只允许形如 `peer:<前 8 位 hex>` 的前缀分类。

use serde::{Deserialize, Serialize};

use crate::control::PathTier;
use crate::error::ProtoError;

/// `schemaVersion` 常量。
pub const R3_SCHEMA_VERSION: u32 = 1;
/// `rateBudget.maxPktPerSec` 常量（包速率上限 `32 pkt/s`）。
pub const R3_MAX_PKT_PER_SEC: u32 = 32;
/// `rateBudget.perAttemptTimeoutMs` 上限（单次超时 `≤ 3 s`）。
pub const R3_PER_ATTEMPT_TIMEOUT_MAX_MS: u32 = 3_000;

/// 续传暂存留域状态：未证实即 `unknown`，不设第三值。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RetentionStatus {
    /// 已证实留在局域网。
    #[serde(rename = "lan")]
    Lan,
    /// 未证实。
    #[serde(rename = "unknown")]
    Unknown,
}

/// 可选对象字段的 serde 模块：键可整体省略，但显式 `null` 不合法（schema 要求 `type: object`）。
mod optional_object {
    use core::fmt;
    use core::marker::PhantomData;

    use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

    /// `Some` 正常序列化；`None` 由 `skip_serializing_if` 省略。
    pub fn serialize<T: Serialize, S: Serializer>(
        value: &Option<T>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(v) => v.serialize(serializer),
            None => serializer.serialize_none(),
        }
    }

    /// 省略的键经 `#[serde(default)]` 得 `None`；键存在时必须是一个对象。
    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<T>, D::Error> {
        struct ObjectOnly<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> de::Visitor<'de> for ObjectOnly<T> {
            type Value = Option<T>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }

            fn visit_none<E: de::Error>(self) -> Result<Option<T>, E> {
                Err(E::custom("null is not allowed: omit the key instead"))
            }

            fn visit_unit<E: de::Error>(self) -> Result<Option<T>, E> {
                Err(E::custom("null is not allowed: omit the key instead"))
            }

            fn visit_some<D: Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<Option<T>, D::Error> {
                T::deserialize(deserializer).map(Some)
            }
        }

        deserializer.deserialize_option(ObjectOnly(PhantomData))
    }
}

/// 可选的探测速率预算。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RateBudget {
    /// 每秒包数上限（常量 `32`）。
    #[serde(rename = "maxPktPerSec")]
    pub max_pkt_per_sec: u32,
    /// 单次探测超时（毫秒，`0..=3000`）。
    #[serde(rename = "perAttemptTimeoutMs")]
    pub per_attempt_timeout_ms: u32,
}

/// 一条观测事实。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservedFact {
    /// 层级标签。
    pub tier: String,
    /// 目标前缀分类：`peer:<前 8 位 hex>`。
    pub target: String,
    /// 协议。
    pub protocol: String,
    /// 结果。
    pub outcome: String,
    /// 耗时（毫秒，`≥ 0`）。以 [`serde_json::Number`] 承载以保持整数/小数原形（再序列化等价）。
    #[serde(rename = "elapsedMs")]
    pub elapsed_ms: serde_json::Number,
    /// 事实描述。
    pub detail: String,
}

/// R3 诊断报告（`GridYardR3DiagnosticReport`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct R3DiagnosticReport {
    /// 恒为 `1`。
    #[serde(rename = "schemaVersion")]
    pub schema_version: u32,
    /// 采样时刻（RFC 3339 `date-time`）。
    #[serde(rename = "sampledAtUtc")]
    pub sampled_at_utc: String,
    /// 本次选定的层级。
    #[serde(rename = "selectedTier")]
    pub selected_tier: PathTier,
    /// 是否已建连。
    #[serde(rename = "connectionEstablished")]
    pub connection_established: bool,
    /// 可选速率预算。
    #[serde(
        rename = "rateBudget",
        default,
        with = "optional_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub rate_budget: Option<RateBudget>,
    /// 留域状态。
    #[serde(rename = "retentionStatus")]
    pub retention_status: RetentionStatus,
    /// 恒为 `null`。
    #[serde(rename = "claimedRootCause")]
    pub claimed_root_cause: serde_json::Value,
    /// 恒为 `false`。
    #[serde(rename = "guessesAllowed")]
    pub guesses_allowed: bool,
    /// 恒为 `true`。
    #[serde(rename = "redacted")]
    pub redacted: bool,
    /// 观测事实。
    #[serde(rename = "observedFacts")]
    pub observed_facts: Vec<ObservedFact>,
    /// 未知项（根因一律在此）。
    #[serde(rename = "unknownItems")]
    pub unknown_items: Vec<String>,
    /// 指引。
    #[serde(rename = "guidance")]
    pub guidance: Vec<String>,
}

impl ObservedFact {
    /// `elapsedMs` 的数值（非有限值或负数为 `None`）。
    pub fn elapsed_ms_value(&self) -> Option<f64> {
        match self.elapsed_ms.as_f64() {
            Some(v) if v.is_finite() && v >= 0.0 => Some(v),
            _ => None,
        }
    }
}

/// `target` 是否为合规的脱敏前缀分类：恰好 `peer:` + 8 位小写 hex。
pub fn is_redacted_target(target: &str) -> bool {
    let rest = target.strip_prefix("peer:");
    rest.is_some_and(|h| {
        h.len() == 8
            && h.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn two_digits(b: &[u8], at: usize) -> Option<u32> {
    let hi = b.get(at).and_then(|c| char::from(*c).to_digit(10))?;
    let lo = b.get(at + 1).and_then(|c| char::from(*c).to_digit(10))?;
    Some(hi * 10 + lo)
}

/// RFC 3339 `date-time` 的结构校验（`YYYY-MM-DDTHH:MM:SS[.fff](Z|±HH:MM)`，含取值范围检查）。
pub fn is_rfc3339_datetime(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 20
        || b[4] != b'-'
        || b[7] != b'-'
        || !matches!(b[10], b'T' | b't')
        || b[13] != b':'
        || b[16] != b':'
    {
        return false;
    }
    let all_digits = |r: std::ops::Range<usize>| b[r].iter().all(|c| c.is_ascii_digit());
    if !(all_digits(0..4)
        && all_digits(5..7)
        && all_digits(8..10)
        && all_digits(11..13)
        && all_digits(14..16)
        && all_digits(17..19))
    {
        return false;
    }
    let (Some(year), Some(month), Some(day), Some(hour), Some(minute), Some(second)) = (
        s.get(0..4).and_then(|y| y.parse::<u32>().ok()),
        two_digits(b, 5),
        two_digits(b, 8),
        two_digits(b, 11),
        two_digits(b, 14),
        two_digits(b, 17),
    ) else {
        return false;
    };
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    if !(1..=12).contains(&month)
        || !(1..=max_day).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return false;
    }
    let mut i = 19;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let start = i;
        while b.get(i).is_some_and(|c| c.is_ascii_digit()) {
            i += 1;
        }
        if i == start {
            return false;
        }
    }
    match b.get(i) {
        Some(b'Z') | Some(b'z') => i + 1 == b.len(),
        Some(b'+') | Some(b'-') => {
            b.len() == i + 6
                && all_digits(i + 1..i + 3)
                && b[i + 3] == b':'
                && all_digits(i + 4..i + 6)
                && two_digits(b, i + 1).is_some_and(|h| h <= 23)
                && two_digits(b, i + 4).is_some_and(|m| m <= 59)
        }
        _ => false,
    }
}

impl R3DiagnosticReport {
    /// 由 JSON 解析（未知字段 → `CodecError`），再做常量/枚举/脱敏校验（违约 → `ProtocolViolation`）。
    pub fn from_json(json: &[u8]) -> Result<Self, ProtoError> {
        crate::error::check_payload_len(json.len(), crate::msg_type::MAX_CONTROL_PAYLOAD)?;
        let report: Self =
            serde_json::from_slice(json).map_err(crate::control::classify_json_error)?;
        report.validate()?;
        Ok(report)
    }

    /// 紧凑 JSON 序列化。
    pub fn to_json(&self) -> Result<Vec<u8>, ProtoError> {
        serde_json::to_vec(self).map_err(ProtoError::Codec)
    }

    /// Schema 常量与脱敏约束校验。
    pub fn validate(&self) -> Result<(), ProtoError> {
        let v = ProtoError::violation;
        if self.schema_version != R3_SCHEMA_VERSION {
            return Err(v("r3_schema_version"));
        }
        if !is_rfc3339_datetime(&self.sampled_at_utc) {
            return Err(v("r3_sampled_at_utc"));
        }
        if let Some(budget) = &self.rate_budget
            && (budget.max_pkt_per_sec != R3_MAX_PKT_PER_SEC
                || budget.per_attempt_timeout_ms > R3_PER_ATTEMPT_TIMEOUT_MAX_MS)
        {
            return Err(v("r3_rate_budget"));
        }
        if !self.claimed_root_cause.is_null() {
            return Err(v("r3_claimed_root_cause"));
        }
        if self.guesses_allowed {
            return Err(v("r3_guesses_allowed"));
        }
        if !self.redacted {
            return Err(v("r3_redacted"));
        }
        for fact in &self.observed_facts {
            if !is_redacted_target(&fact.target) {
                return Err(v("r3_target_not_redacted"));
            }
            if fact.elapsed_ms_value().is_none() {
                return Err(v("r3_elapsed_ms"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = r#"{"schemaVersion":1,"sampledAtUtc":"2026-12-19T10:00:00Z","selectedTier":"Tier4Unreachable","connectionEstablished":false,"retentionStatus":"unknown","claimedRootCause":null,"guessesAllowed":false,"redacted":true,"rateBudget":{"maxPktPerSec":32,"perAttemptTimeoutMs":3000},"observedFacts":[{"tier":"Tier0Direct","target":"peer:95150490","protocol":"tcp+tls","outcome":"timeout","elapsedMs":3000.5,"detail":"x"}],"unknownItems":["y"],"guidance":["z"]}"#;

    #[test]
    fn valid_report_round_trips() {
        let r = R3DiagnosticReport::from_json(VALID.as_bytes()).unwrap();
        let again: serde_json::Value = serde_json::from_slice(&r.to_json().unwrap()).unwrap();
        assert_eq!(
            again,
            serde_json::from_str::<serde_json::Value>(VALID).unwrap()
        );
        assert_eq!(r.selected_tier, PathTier::Tier4Unreachable);
    }

    #[test]
    fn invalid_reports_are_rejected() {
        use crate::error_code::ErrorCode;
        let base: serde_json::Value = serde_json::from_str(VALID).unwrap();
        let check = |name: &str, json: String, want: ErrorCode| {
            assert_eq!(
                R3DiagnosticReport::from_json(json.as_bytes())
                    .unwrap_err()
                    .code(),
                want,
                "{name}"
            );
        };
        for (name, key, value, want) in [
            (
                "unknowns",
                "unknowns",
                serde_json::json!(["y"]),
                ErrorCode::CodecError,
            ),
            (
                "claimed",
                "claimedRootCause",
                serde_json::json!("ap_isolation"),
                ErrorCode::ProtocolViolation,
            ),
            (
                "retention",
                "retentionStatus",
                serde_json::json!("campus"),
                ErrorCode::CodecError,
            ),
            (
                "guesses",
                "guessesAllowed",
                serde_json::json!(true),
                ErrorCode::ProtocolViolation,
            ),
            (
                "redacted",
                "redacted",
                serde_json::json!(false),
                ErrorCode::ProtocolViolation,
            ),
            (
                "schema",
                "schemaVersion",
                serde_json::json!(2),
                ErrorCode::ProtocolViolation,
            ),
            (
                "tier",
                "selectedTier",
                serde_json::json!("Tier9"),
                ErrorCode::CodecError,
            ),
        ] {
            let mut bad = base.clone();
            bad[key] = value;
            check(name, bad.to_string(), want);
        }
        let mut extra = base.clone();
        extra["extra"] = serde_json::json!(1);
        check(
            "extra_top_level_key",
            extra.to_string(),
            ErrorCode::CodecError,
        );
        let mut missing = base.clone();
        missing.as_object_mut().unwrap().remove("guidance");
        check(
            "missing_required",
            missing.to_string(),
            ErrorCode::CodecError,
        );
        let mut ip = base.clone();
        ip["observedFacts"][0]["target"] = serde_json::json!("192.168.1.20:35100");
        check(
            "unredacted_target",
            ip.to_string(),
            ErrorCode::ProtocolViolation,
        );
        let mut neg = base.clone();
        neg["observedFacts"][0]["elapsedMs"] = serde_json::json!(-1);
        check(
            "negative_elapsed",
            neg.to_string(),
            ErrorCode::ProtocolViolation,
        );
        let mut budget = base.clone();
        budget["rateBudget"]["maxPktPerSec"] = serde_json::json!(64);
        check(
            "rate_budget",
            budget.to_string(),
            ErrorCode::ProtocolViolation,
        );
    }

    #[test]
    fn datetime_and_target_helpers() {
        for good in [
            "2026-12-19T10:00:00Z",
            "2026-12-31t23:59:60.5+08:00",
            "2024-02-29T00:00:00-00:00",
        ] {
            assert!(is_rfc3339_datetime(good), "{good}");
        }
        for bad in [
            "",
            "2026-12-19",
            "2026-12-19 10:00:00Z",
            "2026-13-01T00:00:00Z",
            "2026-02-30T00:00:00Z",
            "2026-02-29T00:00:00Z",
            "2026-12-19T24:00:00Z",
            "2026-12-19T10:00Z",
            "2026-12-19T10:00:00.",
            "2026-12-19T10:00:00",
            "2026-12-19T10:00:00+08:0",
        ] {
            assert!(!is_rfc3339_datetime(bad), "{bad}");
        }
        assert!(is_redacted_target("peer:95150490"));
        for bad in [
            "peer:9515049",
            "peer:951504900",
            "peer:9515049G",
            "95150490",
            "peer:",
            "192.168.1.1",
        ] {
            assert!(!is_redacted_target(bad), "{bad}");
        }
    }
}
