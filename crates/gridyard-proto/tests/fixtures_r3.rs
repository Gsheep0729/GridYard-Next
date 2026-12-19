// SPDX-License-Identifier: MIT OR Apache-2.0
//! 规格共享夹具 `r3_diagnostic.v1.json` 的双向校验断言（规格 02 §5、§6）：`valid` 全部解析成功且再
//! 序列化等价；`invalid` 全部被拒。
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]
#![forbid(unsafe_code)]

mod common;

use common::*;
use gridyard_proto::error::ProtoError;
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::r3::R3DiagnosticReport;
use serde_json::Value;

const R3: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/r3_diagnostic.v1.json"
);

fn report_json(item: &Value) -> Vec<u8> {
    match item.get("report") {
        Some(Value::Object(_)) => serde_json::to_vec(&item["report"]).unwrap(),
        _ => item["reportJson"].as_str().unwrap().as_bytes().to_vec(),
    }
}

#[test]
fn valid_reports_parse_and_reserialize_equivalently() {
    let doc = load(R3);
    let valid = doc["valid"].as_array().unwrap();
    assert!(!valid.is_empty());
    for item in valid {
        let name = item["name"].as_str().unwrap();
        let json = report_json(item);
        let report = R3DiagnosticReport::from_json(&json).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(report.validate().is_ok(), "{name}");
        let again: Value = serde_json::from_slice(&report.to_json().unwrap()).unwrap();
        let original: Value = serde_json::from_slice(&json).unwrap();
        // 再序列化等价（按 JSON 值比较，键序无关）。
        assert_eq!(again, original, "{name}");
        // 固化不变量：claimedRootCause 恒 null、guessesAllowed 恒 false、redacted 恒 true。
        assert!(again["claimedRootCause"].is_null(), "{name}");
        assert_eq!(again["guessesAllowed"], Value::Bool(false), "{name}");
        assert_eq!(again["redacted"], Value::Bool(true), "{name}");
        assert_eq!(again["schemaVersion"], 1, "{name}");
        // 历史键 unknowns 不得出现。
        assert!(again.get("unknowns").is_none(), "{name}");
    }
}

#[test]
fn invalid_reports_are_all_rejected() {
    let doc = load(R3);
    let invalid = doc["invalid"].as_array().unwrap();
    assert!(invalid.len() >= 5);
    // 规格 §6 必测的 5 项必须齐备。
    let names: Vec<&str> = invalid
        .iter()
        .map(|i| i["name"].as_str().unwrap())
        .collect();
    for required in [
        "unknowns_key",
        "claimed_root_cause_not_null",
        "retention_status_campus",
        "extra_top_level_key",
        "guesses_allowed_true",
    ] {
        assert!(
            names.contains(&required),
            "missing required invalid case {required}"
        );
    }
    let mut codes = std::collections::BTreeMap::new();
    for item in invalid {
        let name = item["name"].as_str().unwrap();
        let json = report_json(item);
        let err = R3DiagnosticReport::from_json(&json)
            .err()
            .unwrap_or_else(|| panic!("{name}: invalid report was accepted"));
        let want = ErrorCode::parse(item["error"].as_str().unwrap()).unwrap();
        assert_eq!(err.code(), want, "{name}");
        assert!(
            matches!(want, ErrorCode::CodecError | ErrorCode::ProtocolViolation),
            "{name}"
        );
        *codes.entry(want.to_string()).or_insert(0usize) += 1;
    }
    // 10 条为 JSON 结构不符（CodecError），10 条为常量/枚举/脱敏约束违约（ProtocolViolation）。
    assert_eq!(
        codes,
        [
            ("CodecError".to_owned(), 10),
            ("ProtocolViolation".to_owned(), 10)
        ]
        .into_iter()
        .collect()
    );
    assert_eq!(invalid.len(), 20);
}

#[test]
fn invalid_report_keeps_redaction_constraints() {
    // 构造侧：任何把根因写进报告的尝试都无法通过 validate。
    let base = r#"{"schemaVersion":1,"sampledAtUtc":"2026-12-19T10:00:00Z","selectedTier":"Tier4Unreachable","connectionEstablished":false,"retentionStatus":"unknown","claimedRootCause":null,"guessesAllowed":false,"redacted":true,"observedFacts":[],"unknownItems":[],"guidance":[]}"#;
    let ok: R3DiagnosticReport = serde_json::from_str(base).unwrap();
    assert!(ok.validate().is_ok());
    let mut fact = gridyard_proto::r3::ObservedFact {
        tier: "Tier0Direct".into(),
        target: "192.168.1.20:35100".into(),
        protocol: "tcp".into(),
        outcome: "timeout".into(),
        elapsed_ms: serde_json::Number::from(3_000),
        detail: String::new(),
    };
    let mut leaked = ok.clone();
    leaked.observed_facts = vec![fact.clone()];
    assert_eq!(
        leaked.validate().unwrap_err(),
        ProtoError::violation("r3_target_not_redacted")
    );
    fact.target = "peer:95150490".into();
    let mut redacted = ok.clone();
    redacted.observed_facts = vec![fact];
    assert!(redacted.validate().is_ok());
    // 过大的输入在解析前即被拒（不按载荷大小分配）。
    let huge = vec![b' '; 1_048_577];
    assert_eq!(
        R3DiagnosticReport::from_json(&huge).unwrap_err().code(),
        ErrorCode::PayloadTooLarge
    );
}
