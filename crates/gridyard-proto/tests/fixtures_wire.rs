// SPDX-License-Identifier: MIT OR Apache-2.0
//! 规格共享夹具 `wire_frame_header.v1.json` 与 `wire_stream_header.v1.json` 的逐向量断言
//! （规格 01 §2、§3、§13）。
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
use gridyard_proto::SessionId;
use gridyard_proto::chat_guard::RelayChatGuard;
use gridyard_proto::control::{ChatRelayPolicy, PathClass};
use gridyard_proto::error::ProtoError;
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::frame::{FRAME_HEADER_LEN, FrameHeader, RawFrameHeader};
use gridyard_proto::generation::SessionRegistry;
use gridyard_proto::manifest::ManifestCore;
use gridyard_proto::msg_type::MsgType;
use gridyard_proto::state_machine::TransferEvent;
use gridyard_proto::stream_header::{
    RawStreamHeader, STREAM_HEADER_LEN, StreamContext, StreamHeader, StreamKind,
};
use serde_json::Value;

const FRAME: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/wire_frame_header.v1.json"
);
const STREAM: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/wire_stream_header.v1.json"
);

fn code_of(e: &ProtoError) -> String {
    e.code().to_string()
}

fn raw_header(input: &Value) -> Result<RawFrameHeader, ProtoError> {
    if let Some(h) = input.get("hex") {
        return RawFrameHeader::decode(&hex_bytes(h.as_str().unwrap()));
    }
    Ok(RawFrameHeader {
        ver: num_hex16(input["ver"].as_str().unwrap()),
        msg_type: num_hex16(input["type"].as_str().unwrap()),
        flags: num_hex16(input["flags"].as_str().unwrap()),
        len: num32(&input["len"]),
    })
}

#[test]
fn frame_header_vectors() {
    let doc = load(FRAME);
    let negotiated = num_hex16(doc["negotiatedVer"].as_str().unwrap());
    let (mut golden, mut positive, mut negative) = (0usize, 0usize, 0usize);
    for v in vectors(&doc) {
        let name = v["name"].as_str().unwrap();
        let input = &v["input"];
        let expect = &v["expect"];
        let raw = raw_header(input);
        if let Some(want) = expect.get("error") {
            let err = match raw {
                Ok(r) => FrameHeader::validate(&r, negotiated).unwrap_err(),
                Err(e) => e,
            };
            assert_eq!(code_of(&err), want.as_str().unwrap(), "{name}");
            negative += 1;
        } else {
            let raw = raw.unwrap();
            let header = FrameHeader::validate(&raw, negotiated)
                .unwrap_or_else(|e| panic!("{name}: valid header rejected: {e}"));
            let hex = expect["hex"].as_str().unwrap();
            assert_eq!(hex_str(&header.encode()), hex, "{name}: encode");
            assert_eq!(
                hex.len(),
                FRAME_HEADER_LEN * 2,
                "{name}: header must be 10 B"
            );
            assert_eq!(
                RawFrameHeader::decode(&hex_bytes(hex)).unwrap(),
                raw,
                "{name}: decode"
            );
            assert_eq!(
                FrameHeader::new(
                    raw.ver,
                    MsgType::try_from(raw.msg_type).unwrap(),
                    raw.flags,
                    raw.len
                ),
                Ok(header),
                "{name}: sender-side constructor"
            );
            positive += 1;
        }
        if v["golden"] == Value::Bool(true) {
            golden += 1;
        }
    }
    // 截断头向量（input.hex 形态）已被覆盖；合计 13 金标准 / 11 正向 / 43 负向。
    assert!(
        vectors(&doc)
            .iter()
            .any(|v| v["input"].get("hex").is_some()),
        "truncated header vector missing"
    );
    assert_eq!((golden, positive, negative), (13, 11, 43));
}

#[test]
fn frame_header_truncation_and_decode_exact() {
    // 不足 10 B 即流失同步：0..9 字节均 → BadFrameHeader。
    for n in 0..FRAME_HEADER_LEN {
        let err = RawFrameHeader::decode(&[0u8; FRAME_HEADER_LEN][..n]).unwrap_err();
        assert_eq!(code_of(&err), "BadFrameHeader", "len {n}");
    }
    let bytes: [u8; FRAME_HEADER_LEN] = hex_bytes("0200010100000000002a").try_into().unwrap();
    let exact = RawFrameHeader::decode_exact(bytes);
    assert_eq!(
        (exact.ver, exact.msg_type, exact.flags, exact.len),
        (0x0200, 0x0101, 0, 42)
    );
    assert_eq!(hex_str(&exact.encode()), "0200010100000000002a");
}

/// 流头夹具的会话上下文。
struct Env {
    ver: u16,
    complete: bool,
    conn_gen: Option<u64>,
    guard: RelayChatGuard,
    sessions: SessionRegistry,
}

fn empty_manifest() -> ManifestCore {
    ManifestCore {
        is_directory: true,
        root_name: "root".into(),
        empty_dirs: vec![],
        total_files: 0,
        total_bytes: 0,
        files: vec![],
    }
}

fn build_env(ctx: &Value) -> Env {
    let ver = num_hex16(ctx["negotiatedVer"].as_str().unwrap_or("0x0200"));
    let complete = ctx["negotiationComplete"].as_bool().unwrap_or(true);
    let conn_gen = (!ctx["connGen"].is_null()).then(|| num(&ctx["connGen"]));
    let policy = match ctx["chatRelayPolicy"].as_str().unwrap_or("Forbid") {
        "Allow" => ChatRelayPolicy::Allow,
        _ => ChatRelayPolicy::Forbid,
    };
    let path = if ctx["relayPath"].as_bool().unwrap_or(false) {
        PathClass::Relay
    } else {
        PathClass::Direct
    };
    let manifest = empty_manifest();
    let mut sessions = SessionRegistry::new();
    let entries = |list: &str| -> Vec<(SessionId, u64)> {
        ctx[list]
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| {
                (
                    SessionId::from_hex(t["sessionId"].as_str().unwrap()).unwrap(),
                    num(&t["generation"]),
                )
            })
            .collect()
    };
    for (sid, generation) in entries("openTransfers")
        .into_iter()
        .chain(entries("terminalTransfers"))
    {
        sessions
            .open_transfer(&sid, generation, Some(&manifest))
            .unwrap_or_else(|e| panic!("open transfer: {e}"));
    }
    for (sid, generation) in entries("terminalTransfers") {
        sessions
            .ingest(&sid, generation, TransferEvent::Cancel)
            .unwrap();
    }
    Env {
        ver,
        complete,
        conn_gen,
        guard: RelayChatGuard::new(policy, path),
        sessions,
    }
}

#[test]
fn stream_header_vectors() {
    let doc = load(STREAM);
    let (mut golden, mut positive, mut negative, mut relay_rejections) = (0usize, 0, 0, 0);
    for v in vectors(&doc) {
        let name = v["name"].as_str().unwrap();
        let input = &v["input"];
        let expect = &v["expect"];
        let ctx_json = input.get("context").cloned().unwrap_or(Value::Null);
        let mut env = build_env(&ctx_json);
        let parsed = if let Some(h) = input.get("hex") {
            RawStreamHeader::decode(&hex_bytes(h.as_str().unwrap()))
        } else {
            Ok(RawStreamHeader {
                ver: num_hex16(input["ver"].as_str().unwrap()),
                kind: u8::try_from(num_hex(input["kind"].as_str().unwrap())).unwrap(),
                session_id: SessionId::from_hex(input["session_id"].as_str().unwrap()).unwrap(),
                generation: num(&input["generation"]),
            })
        };
        let mut ctx = StreamContext {
            negotiated_ver: env.ver,
            negotiation_complete: env.complete,
            conn_gen: env.conn_gen,
            chat_guard: &mut env.guard,
            sessions: &mut env.sessions,
        };
        let result = parsed.and_then(|raw| StreamHeader::validate(&raw, &mut ctx));
        let want_error = expect.get("error").and_then(Value::as_str);
        if let Some(want) = want_error {
            let err = result.unwrap_err();
            assert_eq!(code_of(&err), want, "{name}");
            negative += 1;
        } else {
            let binding =
                result.unwrap_or_else(|e| panic!("{name}: valid stream header rejected: {e}"));
            let hex = expect["hex"].as_str().unwrap();
            assert_eq!(hex_str(&binding.header.encode()), hex, "{name}: encode");
            assert_eq!(
                hex.len(),
                STREAM_HEADER_LEN * 2,
                "{name}: stream header must be 31 B"
            );
            let b = &expect["binding"];
            match b.get("sessionId") {
                Some(sid) => {
                    assert_eq!(
                        binding.transfer,
                        Some((
                            SessionId::from_hex(sid.as_str().unwrap()).unwrap(),
                            num(&b["transferGeneration"])
                        )),
                        "{name}: transfer binding"
                    );
                    assert_eq!(binding.conn_gen, None, "{name}");
                }
                None => {
                    let want_gen = (!b["connGen"].is_null()).then(|| num(&b["connGen"]));
                    assert_eq!(binding.conn_gen, want_gen, "{name}: conn_gen binding");
                    assert_eq!(binding.transfer, None, "{name}");
                }
            }
            positive += 1;
        }
        if v["golden"] == Value::Bool(true) {
            golden += 1;
        }
        if want_error == Some(ErrorCode::ChatRelayForbidden.code()) {
            relay_rejections += 1;
            assert_eq!(
                env.guard.rejected_relay_chat(),
                1,
                "{name}: rejected_relay_chat must count"
            );
        } else {
            assert_eq!(
                env.guard.rejected_relay_chat(),
                0,
                "{name}: no relay-chat rejection expected"
            );
        }
        // 每个向量结束后：登记表的复活计数恒为 0。
        assert_eq!(env.sessions.revived_sessions(), 0, "{name}");
    }
    // 合计 10 金标准 / 9 正向 / 32 负向，其中 1 条命中 DEC-016 R5。
    assert_eq!(
        (golden, positive, negative, relay_rejections),
        (10, 9, 32, 1)
    );
}

#[test]
fn stream_header_truncation_and_constructors() {
    // 不足 31 B 即 BadFrameHeader。
    for n in 0..STREAM_HEADER_LEN {
        let err = RawStreamHeader::decode(&[0u8; STREAM_HEADER_LEN][..n]).unwrap_err();
        assert_eq!(code_of(&err), "BadFrameHeader", "len {n}");
    }
    assert!(StreamKind::from_u8(0x05).is_err());
    let sid = SessionId::from_hex("000102030405060708090a0b0c0d0e0f").unwrap();
    // 发送端构造器产出与金标准完全一致的 31 B。
    assert_eq!(
        hex_str(&StreamHeader::connection(0x0200, StreamKind::Control, 1).encode()),
        "47595332020001000000000000000000000000000000000000000000000001"
    );
    assert_eq!(
        hex_str(&StreamHeader::file_data(0x0200, sid, 2).encode()),
        "47595332020002000102030405060708090a0b0c0d0e0f0000000000000002"
    );
    assert_eq!(
        hex_str(&StreamHeader::connection(0x0200, StreamKind::Chat, 7).encode()),
        "47595332020003000000000000000000000000000000000000000000000007"
    );
    assert_eq!(
        hex_str(&StreamHeader::connection(0x0200, StreamKind::Probe, 7).encode()),
        "47595332020004000000000000000000000000000000000000000000000007"
    );
    // 从 Read 增量读满 31 B；不足 → BadFrameHeader。
    let bytes = StreamHeader::connection(0x0200, StreamKind::Control, 1).encode();
    assert!(RawStreamHeader::read_from(&mut &bytes[..]).is_ok());
    let err = RawStreamHeader::read_from(&mut &bytes[..STREAM_HEADER_LEN - 1]).unwrap_err();
    assert_eq!(code_of(&err), "BadFrameHeader");
}
