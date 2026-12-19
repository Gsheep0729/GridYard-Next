// SPDX-License-Identifier: MIT OR Apache-2.0
//! 规格共享夹具 `error_codes.v1.json` 的双向校验断言（规格 02 §2、§6）：53 个规范码、编码规则、别名、
//! 与只读的 `error_catalog.ts` 现行主码对照、`Unknown` 兜底、生产构建不含 `NonLoopbackForbidden`。
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]
#![forbid(unsafe_code)]

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::*;
use gridyard_proto::error::ProtoError;
use gridyard_proto::error_code::{
    ALIASES, CANONICAL_CODE_COUNT, ErrorCode, ErrorLayer, resolve_alias,
};
use serde_json::Value;

const CODES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/error_codes.v1.json"
);
/// 只读参照：Phase 0 的 UI 错误目录（规格 02 §6 断言 4 的对照源，**绝不修改**）。
const CATALOG_TS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../docs/phase0/workspace/prototypes/ui-design-system-lab/src/components/error_catalog.ts"
);
const TEST_ONLY_GUARD_CODE: &str = "NonLoopbackForbidden";

fn fixture_codes(doc: &Value) -> &Vec<Value> {
    doc["codes"].as_array().unwrap()
}

/// 手写实现 `^[A-Z][A-Za-z0-9]*$`（不引入正则依赖）。
fn matches_code_pattern(s: &str) -> bool {
    let b = s.as_bytes();
    match b.first() {
        Some(first) if first.is_ascii_uppercase() => {}
        _ => return false,
    }
    b[1..].iter().all(|c| c.is_ascii_alphanumeric())
}

/// 从只读的 `error_catalog.ts` 中抽取 `code: "…"` 字面量（保持文件内顺序）。
fn extract_catalog_codes(src: &str) -> Vec<String> {
    const NEEDLE: &[u8] = b"code: \"";
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(pos) = bytes[from..]
        .windows(NEEDLE.len())
        .position(|w| w == NEEDLE)
    {
        let start = from + pos + NEEDLE.len();
        let end = bytes[start..]
            .iter()
            .position(|&c| c == b'"')
            .map(|e| start + e)
            .unwrap_or_else(|| panic!("unterminated code literal at byte {start}"));
        out.push(String::from_utf8(bytes[start..end].to_vec()).unwrap());
        from = end;
    }
    out
}

#[test]
fn assertion_1_rust_codes_equal_fixture_codes() {
    let doc = load(CODES);
    let codes = fixture_codes(&doc);
    assert_eq!(codes.len(), CANONICAL_CODE_COUNT);
    let rust: Vec<&str> = ErrorCode::ALL.iter().map(ErrorCode::code).collect();
    let fixture: Vec<&str> = codes.iter().map(|c| c["code"].as_str().unwrap()).collect();
    // 集合相等，且顺序与规格 §2.2 表序一致。
    assert_eq!(rust, fixture);
    assert_eq!(
        rust.iter().collect::<BTreeSet<_>>().len(),
        CANONICAL_CODE_COUNT
    );
}

#[test]
fn assertion_2_every_code_matches_pattern_and_fits() {
    let doc = load(CODES);
    assert_eq!(
        doc["codePattern"], "^[A-Z][A-Za-z0-9]*$",
        "pattern changed: update the hand-written matcher"
    );
    let max = usize::try_from(num(&doc["maxCodeBytes"])).unwrap();
    assert_eq!(max, 64);
    for code in ErrorCode::ALL.iter().map(ErrorCode::code) {
        assert!(matches_code_pattern(code), "{code}");
        assert!((1..=max).contains(&code.len()), "{code}");
    }
    // code() 与 parse() 互为逆运算；Display 只输出规范码。
    for code in ErrorCode::ALL {
        assert_eq!(ErrorCode::parse(code.code()), Ok(code.clone()));
        assert_eq!(code.to_string(), code.code());
    }
}

#[test]
fn assertion_3_aliases_resolve_to_exactly_one_canonical_code() {
    let doc = load(CODES);
    let canonical: BTreeSet<&str> = ErrorCode::ALL.iter().map(ErrorCode::code).collect();
    let mut owners: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in fixture_codes(&doc) {
        let owner = entry["code"].as_str().unwrap();
        for alias in entry["aliases"].as_array().unwrap() {
            let alias = alias.as_str().unwrap();
            assert_ne!(alias, owner, "alias equals its own code");
            assert!(
                !canonical.contains(alias),
                "alias {alias} collides with a canonical code"
            );
            assert_eq!(
                resolve_alias(alias).as_ref().map(ErrorCode::code),
                Some(owner),
                "alias {alias}"
            );
            // 别名不是 wire 码：parse 得到 Unknown，而非规范码。
            assert_eq!(
                ErrorCode::parse(alias),
                Ok(ErrorCode::Unknown(alias.to_owned()))
            );
            *owners.entry(alias).or_default() += 1;
        }
    }
    // 每个别名在夹具中只出现一次（恰好解析到一个规范码）。
    assert!(owners.values().all(|n| *n == 1));
    // Rust 侧 ALIASES 与夹具逐项一致。
    let rust_aliases: BTreeMap<&str, &str> = ALIASES
        .iter()
        .map(|(alias, code)| (*alias, code.code()))
        .collect();
    let fixture_aliases: BTreeMap<&str, &str> = fixture_codes(&doc)
        .iter()
        .flat_map(|entry| {
            let owner = entry["code"].as_str().unwrap();
            entry["aliases"]
                .as_array()
                .unwrap()
                .iter()
                .map(move |alias| (alias.as_str().unwrap(), owner))
        })
        .collect();
    assert_eq!(rust_aliases, fixture_aliases);
    assert_eq!(rust_aliases.len(), 15);
}

#[test]
fn assertion_4_error_catalog_ts_main_codes_are_covered() {
    let doc = load(CODES);
    let ts = std::fs::read_to_string(CATALOG_TS)
        .unwrap_or_else(|e| panic!("read-only catalog {CATALOG_TS}: {e}"));
    let ts_codes = extract_catalog_codes(&ts);
    assert_eq!(
        ts_codes.len(),
        51,
        "error_catalog.ts must hold 51 main codes"
    );
    let mut unique = ts_codes.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 51);
    let test_only: Vec<&str> = doc["testOnlyCodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["code"].as_str().unwrap())
        .collect();
    assert_eq!(test_only, [TEST_ONLY_GUARD_CODE]);
    let qualifiers: Vec<&str> = doc["displayQualifiers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["spelling"].as_str().unwrap())
        .collect();
    let (mut direct, mut alias, mut qualifier, mut guard) = (0usize, 0, 0, 0);
    for code in &ts_codes {
        if ErrorCode::parse(code).is_ok_and_canonical() {
            direct += 1;
        } else if resolve_alias(code).is_some() {
            alias += 1;
        } else if qualifiers.contains(&code.as_str()) {
            // 带冒号拼写仅为展示限定符，不是 wire 码（§2.3）。
            qualifier += 1;
        } else if test_only.contains(&code.as_str()) {
            guard += 1;
        } else {
            panic!(
                "error_catalog.ts main code {code} is neither canonical, alias, qualifier nor test-only"
            );
        }
    }
    // 51 个现主码：39 个原名保留为规范码、7 个降为别名、4 个为 TrustRequired:<detail> 展示限定符、
    // 1 个（NonLoopbackForbidden）移出生产目录。前 46 个 ⊆ 规范码 ∪ 别名。
    assert_eq!((direct, alias, qualifier, guard), (39, 7, 4, 1));
}

trait CanonicalCheck {
    fn is_ok_and_canonical(&self) -> bool;
}

impl CanonicalCheck for Result<ErrorCode, ProtoError> {
    fn is_ok_and_canonical(&self) -> bool {
        matches!(self, Ok(code) if code.is_canonical())
    }
}

#[test]
fn assertion_5_unknown_is_not_a_code() {
    let doc = load(CODES);
    let fixture: BTreeSet<&str> = fixture_codes(&doc)
        .iter()
        .map(|c| c["code"].as_str().unwrap())
        .collect();
    // Unknown(String) 不在 codes 内：每个 codes[].code 都解析为规范变体而非 Unknown。
    for code in &fixture {
        assert!(
            matches!(ErrorCode::parse(code), Ok(c) if c.is_canonical()),
            "{code}"
        );
    }
    assert!(ErrorCode::ALL.iter().all(ErrorCode::is_canonical));
    assert!(!fixture.contains("Unknown"));
    // 兜底行为：未知字符串 → Unknown(s)，序列化原样回写。
    let unknown = ErrorCode::parse("BrandNewCode").unwrap();
    assert_eq!(unknown, ErrorCode::Unknown("BrandNewCode".to_owned()));
    assert_eq!(serde_json::to_string(&unknown).unwrap(), "\"BrandNewCode\"");
    assert_eq!(unknown.layer(), None);
    assert_eq!(unknown.is_user_visible(), None);
    // 越界输入直接按 ProtocolViolation 丢弃。
    for bad in ["", "含非ASCII", &"X".repeat(65)] {
        assert_eq!(
            ErrorCode::parse(bad).unwrap_err(),
            ProtoError::violation("error_code")
        );
    }
    // 恰好 64 B 可接受。
    assert_eq!(
        ErrorCode::parse(&"X".repeat(64)).unwrap(),
        ErrorCode::Unknown("X".repeat(64))
    );
}

#[test]
fn assertion_6_test_only_guard_code_is_not_in_production() {
    let doc = load(CODES);
    assert_eq!(doc["testOnlyCodes"][0]["domain"], "test-audit-guard");
    // 生产枚举中不存在该码：parse 只能得到 Unknown，序列化任何规范码与别名都不会得到它。
    assert_eq!(
        ErrorCode::parse(TEST_ONLY_GUARD_CODE),
        Ok(ErrorCode::Unknown(TEST_ONLY_GUARD_CODE.to_owned()))
    );
    for code in ErrorCode::ALL {
        assert_ne!(
            serde_json::to_string(&code).unwrap(),
            format!("\"{TEST_ONLY_GUARD_CODE}\"")
        );
        assert_ne!(code.code(), TEST_ONLY_GUARD_CODE);
    }
    for (alias, _) in ALIASES {
        assert_ne!(alias, TEST_ONLY_GUARD_CODE);
    }
}

#[test]
fn layers_and_visibility_match_fixture() {
    let doc = load(CODES);
    let layers: Vec<&str> = doc["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l.as_str().unwrap())
        .collect();
    assert_eq!(
        layers,
        ErrorLayer::ALL
            .iter()
            .map(|l| l.as_str())
            .collect::<Vec<_>>()
    );
    let mut per_layer: BTreeMap<String, usize> = BTreeMap::new();
    for entry in fixture_codes(&doc) {
        let code = ErrorCode::parse(entry["code"].as_str().unwrap()).unwrap();
        assert_eq!(
            code.layer().map(|l| l.as_str()),
            Some(entry["layer"].as_str().unwrap())
        );
        assert_eq!(
            code.is_user_visible(),
            Some(entry["userVisible"].as_bool().unwrap())
        );
        assert_eq!(entry["wire"], Value::Bool(true));
        assert!(
            doc["safeActions"]
                .as_array()
                .unwrap()
                .contains(&entry["safeAction"])
        );
        assert!(
            doc["retryabilities"]
                .as_array()
                .unwrap()
                .contains(&entry["retryability"])
        );
        assert!(
            doc["handlings"]
                .as_array()
                .unwrap()
                .contains(&entry["handling"])
        );
        *per_layer
            .entry(entry["layer"].as_str().unwrap().to_owned())
            .or_default() += 1;
    }
    assert_eq!(
        per_layer,
        [
            ("connectivity", 1),
            ("portal-auth", 11),
            ("protocol", 12),
            ("storage-publish", 10),
            ("transport", 13),
            ("trust-pairing", 6),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect()
    );
    assert_eq!(doc["stateNames"].as_array().unwrap().len(), 4);
    assert_eq!(doc["uiVisualStates"].as_array().unwrap().len(), 5);
    assert_eq!(doc["safeActions"].as_array().unwrap().len(), 14);
}

#[test]
fn error_code_travels_through_wire_frames() {
    // 线上往返：Error / FileFailed / TransferDoneAck 携带 error_code，解析后序列化等价。
    use gridyard_proto::control::ControlMessage as _;
    use gridyard_proto::control::{Cancel, ControlFrame, ErrorFrame};
    let rp = [0u8; 32];
    for code in ErrorCode::ALL.iter() {
        let frame = ErrorFrame {
            session_id: None,
            transfer_generation: None,
            error_code: code.clone(),
            detail: None,
        };
        let payload = frame.to_payload().unwrap();
        let back = ErrorFrame::from_payload(&payload, &rp).unwrap();
        assert_eq!(back.error_code, *code);
        assert_eq!(
            payload,
            serde_json::json!({ "error_code": code })
                .to_string()
                .as_bytes()
        );
    }
    // 未知错误码经非 Hello 帧：合法 Unknown 被接受；越界错误码 → ProtocolViolation。
    let cancel_json = br#"{"session_id":"000102030405060708090a0b0c0d0e0f","transfer_generation":"3","reason":"x"}"#;
    assert!(Cancel::from_payload(cancel_json, &rp).is_ok());
    let too_long = format!(r#"{{"error_code":"{}"}}"#, "X".repeat(65));
    let bad = ControlFrame::decode(
        gridyard_proto::msg_type::MsgType::Error,
        too_long.as_bytes(),
        &rp,
    )
    .unwrap_err();
    assert_eq!(bad.code(), ErrorCode::ProtocolViolation);
    let unknown_frame = ControlFrame::decode(
        gridyard_proto::msg_type::MsgType::Error,
        br#"{"error_code":"SomethingNew"}"#,
        &rp,
    )
    .unwrap();
    assert_eq!(
        ControlFrame::Error(ErrorFrame {
            session_id: None,
            transfer_generation: None,
            error_code: ErrorCode::Unknown("SomethingNew".to_owned()),
            detail: None
        }),
        unknown_frame
    );
}
