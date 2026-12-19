// SPDX-License-Identifier: MIT OR Apache-2.0
//! 规格共享夹具 `hello_negotiation.v1.json` 的逐向量断言，以及对金标准 `Hello` 字节的类 fuzz
//! （固定种子 PRNG，≥ 10 000 次变异：永不 panic，结果 ∈ {协商成功, 明确错误码}）。规格 01 §5、§13。
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]
#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

use common::*;
use gridyard_proto::control::{ControlMessage, Hello, HelloNegotiation};
use gridyard_proto::error::ProtoError;
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::frame::FLAG_RESERVED_MASK;
use gridyard_proto::json_scalar::Hex64;
use serde_json::Value;

const HELLO: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/hello_negotiation.v1.json"
);
/// 样例公钥 32×0x01（夹具缺省 RPK）。
const DEFAULT_RPK: &str = "0101010101010101010101010101010101010101010101010101010101010101";
/// 变异次数。
const FUZZ_ITERATIONS: usize = 10_000;
/// 固定种子（非零）。
const FUZZ_SEED: u64 = 0x5EED_CAFE_F00D_2026;

fn local(v: &Value) -> Hello {
    Hello {
        proto_ver: num_hex16(v["proto_ver"].to_string().as_str()),
        peer_id: Hex64::from_bytes([0x02; 32]),
        pubkey: Hex64::from_bytes([0x02; 32]),
        device_name: "LOCAL".into(),
        tcp_port: 35100,
        ipv6_addrs: vec![],
        is_reply: false,
        caps_bitmask: num32(&v["caps_bitmask"]),
        quic_port: None,
    }
}

fn run(input: &Value) -> Result<HelloNegotiation, ProtoError> {
    let rpk: [u8; 32] = hex_bytes(input["tls_rpk"].as_str().unwrap_or(DEFAULT_RPK))
        .try_into()
        .unwrap();
    let peer: Vec<u8> = match input.get("peer_hex") {
        Some(h) => hex_bytes(h.as_str().unwrap()),
        None => input["peer"].as_str().unwrap().as_bytes().to_vec(),
    };
    let hello = Hello::from_payload(&peer, &rpk)?;
    HelloNegotiation::between(&local(&input["local"]), &hello)
}

#[test]
fn hello_negotiation_vectors() {
    let doc = load(HELLO);
    let (mut golden, mut positive, mut negative) = (0usize, 0usize, 0usize);
    let mut codes = BTreeMap::new();
    for v in vectors(&doc) {
        let name = v["name"].as_str().unwrap();
        let expect = &v["expect"];
        let result = run(&v["input"]);
        if let Some(want) = expect.get("error") {
            let err = match result {
                Ok(n) => panic!("{name}: invalid Hello was accepted: {n:?}"),
                Err(e) => e,
            };
            assert_eq!(err.code().to_string(), want.as_str().unwrap(), "{name}");
            *codes
                .entry(want.as_str().unwrap().to_owned())
                .or_insert(0usize) += 1;
            negative += 1;
        } else {
            let n = result.unwrap_or_else(|e| panic!("{name}: valid Hello rejected: {e}"));
            assert_eq!(
                u64::from(n.negotiated_ver & 0x00FF),
                num(&expect["minor"]),
                "{name}: minor"
            );
            assert_eq!(
                u64::from(n.effective_caps),
                num(&expect["caps"]),
                "{name}: caps"
            );
            positive += 1;
        }
        if v["golden"] == Value::Bool(true) {
            golden += 1;
        }
    }
    // 合计 5 金标准 / 27 正向 / 51 负向；负向只落在 ProtocolViolation / UnsupportedVersion / PayloadTooLarge。
    assert_eq!((golden, positive, negative), (5, 27, 51));
    assert_eq!(vectors(&doc).len(), 78);
    assert_eq!(
        codes.keys().collect::<Vec<_>>(),
        ["PayloadTooLarge", "ProtocolViolation", "UnsupportedVersion"]
    );
}

/// 对 `base` 施加一次随机变异：翻转位 / 替换字节 / 插入 / 删除 / 截断 / 复制片段 / 交换 / 大段追加。
fn mutate(rng: &mut XorShift64Star, base: &[u8]) -> Vec<u8> {
    let mut m = base.to_vec();
    let len = |m: &[u8]| u64::try_from(m.len()).unwrap();
    match rng.below(8) {
        0 => {
            let i = rng.below(len(&m));
            let bit = rng.below(8);
            m[usize::try_from(i).unwrap()] ^= u8::try_from(1u64 << bit).unwrap();
        }
        1 => {
            let i = usize::try_from(rng.below(len(&m))).unwrap();
            m[i] = rng.byte();
        }
        2 => {
            let i = usize::try_from(rng.below(len(&m) + 1)).unwrap();
            m.insert(i, rng.byte());
        }
        3 => {
            let i = usize::try_from(rng.below(len(&m))).unwrap();
            m.remove(i);
        }
        4 => {
            let n = usize::try_from(rng.below(len(&m) + 1)).unwrap();
            m.truncate(n);
        }
        5 => {
            let start = usize::try_from(rng.below(len(&m))).unwrap();
            let max_len = m.len() - start;
            let l =
                usize::try_from(rng.below(u64::try_from(max_len.min(32)).unwrap() + 1)).unwrap();
            let slice = m[start..start + l].to_vec();
            let pos = usize::try_from(rng.below(len(&m) + 1)).unwrap();
            let tail = m.split_off(pos);
            m.extend_from_slice(&slice);
            m.extend_from_slice(&tail);
        }
        6 => {
            let a = usize::try_from(rng.below(len(&m))).unwrap();
            let b = usize::try_from(rng.below(len(&m))).unwrap();
            m.swap(a, b);
        }
        _ => {
            // 大段追加：使载荷越过 1024 B 上限，令 PayloadTooLarge 可达。
            let n = usize::try_from(rng.below(800) + 1).unwrap();
            m.extend(rng.bytes(n));
        }
    }
    m
}

#[test]
fn hello_fuzz_10k_mutations_never_panic() {
    // 金标准 Hello 字节：直接取自夹具的 golden.sample（规格 §13 样例），避免二次誊写。
    let doc = load(HELLO);
    let golden = vectors(&doc)
        .iter()
        .find(|v| v["name"] == "golden.sample")
        .unwrap();
    let base = golden["input"]["peer"].as_str().unwrap().as_bytes();
    assert_eq!(golden["golden"], Value::Bool(true));
    let rpk: [u8; 32] = hex_bytes(DEFAULT_RPK).try_into().unwrap();
    let local_hello = local(&serde_json::json!({ "proto_ver": 512, "caps_bitmask": 3 }));
    // 明确错误码的全集：Hello 的任何失败都只能落在这三个码之一。
    let allowed = [
        ErrorCode::ProtocolViolation.to_string(),
        ErrorCode::UnsupportedVersion.to_string(),
        ErrorCode::PayloadTooLarge.to_string(),
    ];
    let mut rng = XorShift64Star::new(FUZZ_SEED);
    let mut outcomes: BTreeMap<String, u64> = BTreeMap::new();
    let mut max_len = 0usize;
    let started = Instant::now();
    for i in 0..FUZZ_ITERATIONS {
        let mutant = mutate(&mut rng, base);
        max_len = max_len.max(mutant.len());
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            Hello::from_payload(&mutant, &rpk)
                .and_then(|h| HelloNegotiation::between(&local_hello, &h))
                .map(|n| (n.negotiated_ver, n.effective_caps))
        }));
        match outcome {
            Ok(Ok((ver, caps))) => {
                // 协商成功：版本主字节恒为 0x02，能力位只含已定义位。
                assert_eq!(ver >> 8, 0x02, "mutant #{i}");
                assert_eq!(caps & !0x1F, 0, "mutant #{i}");
                *outcomes.entry("ok".to_owned()).or_default() += 1;
            }
            Ok(Err(e)) => {
                let code = e.code().to_string();
                assert!(allowed.contains(&code), "mutant #{i}: vague error {code}");
                *outcomes.entry(code).or_default() += 1;
            }
            Err(_) => panic!("panic on mutant #{i}: {}", String::from_utf8_lossy(&mutant)),
        }
    }
    let elapsed = started.elapsed();
    println!(
        "hello fuzz: {FUZZ_ITERATIONS} mutations of a {} B golden Hello in {elapsed:?} (max mutant {max_len} B); outcomes: {outcomes:?}",
        base.len()
    );
    assert_eq!(
        outcomes.values().sum::<u64>(),
        u64::try_from(FUZZ_ITERATIONS).unwrap()
    );
    // 变异确有区分度：既有协商成功，也有每一类明确错误。
    assert!(
        outcomes.get("ok").copied().unwrap_or(0) >= 100,
        "{outcomes:?}"
    );
    for code in allowed {
        assert!(
            outcomes.get(&code).copied().unwrap_or(0) >= 10,
            "no {code} in {outcomes:?}"
        );
    }
    // 总耗时应远低于上限（防回归：解码器不得按载荷做超线性工作）。
    assert!(elapsed.as_secs() < 60, "fuzz took {elapsed:?}");
    // 未用到的保留位常量仍为 0xFFFC（防误改）。
    assert_eq!(FLAG_RESERVED_MASK, 0xFFFC);
}
