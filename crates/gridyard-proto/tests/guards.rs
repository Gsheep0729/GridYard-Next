// SPDX-License-Identifier: MIT OR Apache-2.0
//! `DEC-016` 端点侧守卫的三处断言（规格 01 §12）、R4 流类型 × 帧类型白名单全矩阵（§3）、
//! α/β 能力位纪律（§5），以及 `DEC-019` SAS 派生金标准（规格 02 §3.3，向量存于 `error_codes.v1.json`）。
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
use gridyard_proto::chat_guard::RelayChatGuard;
use gridyard_proto::control::hello::{
    CAPS_CHUNK_ZSTD, CAPS_DEFINED_MASK, CAPS_PHASE1_ALPHA, CAPS_QUIC, CAPS_RELAY_CHAT, CAPS_RESUME,
    CAPS_SPAKE2,
};
use gridyard_proto::control::{
    ChatAck, ChatAckStatus, ChatMsg, ChatRelayPolicy, ControlFrame, PathClass,
};
use gridyard_proto::error::ProtoError;
use gridyard_proto::frame::{Frame, FrameHeader};
use gridyard_proto::gate::FrameGate;
use gridyard_proto::generation::SessionRegistry;
use gridyard_proto::msg_type::MsgType;
use gridyard_proto::sas::{PAIRING_COOLDOWN_MS, SAS_EXPORTER_LABEL, SAS_MODULUS, derive_sas};
use gridyard_proto::state_machine::{TransferEvent, TransferState, TransferStateMachine};
use gridyard_proto::stream_header::{RawStreamHeader, StreamContext, StreamHeader, StreamKind};
use gridyard_proto::{Hex64, SessionId};
use serde_json::Value;

const CODES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/error_codes.v1.json"
);
const UUID: &str = "0f2e7d3a-1b4c-4e5f-8a9b-0c1d2e3f4a5b";

fn code_of(e: &ProtoError) -> String {
    e.code().to_string()
}

fn chat_msg() -> ControlFrame {
    ControlFrame::ChatMsg(ChatMsg {
        msg_id: UUID.to_owned(),
        utc_ms: 1,
        content_type: "text/plain".to_owned(),
        body: "hi".to_owned(),
        reply_to: None,
    })
}

fn chat_ack() -> ControlFrame {
    ControlFrame::ChatAck(ChatAck {
        msg_id: UUID.to_owned(),
        status: ChatAckStatus::Delivered,
    })
}

#[test]
fn guard_1_sender_refuses_to_open_chat_stream_on_relay_path() {
    // 本地判定为中继路径且生效策略 Forbid：拒开 Chat 流（保留草稿、禁自动重试）。
    let guard = RelayChatGuard::new(ChatRelayPolicy::Forbid, PathClass::Relay);
    assert_eq!(
        guard.check_open_chat_stream().unwrap_err(),
        ProtoError::ChatRelayForbidden
    );
    // 直连恒放行；中继 + 双方 Allow 放行。
    assert!(
        RelayChatGuard::new(ChatRelayPolicy::Forbid, PathClass::Direct)
            .check_open_chat_stream()
            .is_ok()
    );
    assert!(
        RelayChatGuard::new(ChatRelayPolicy::Allow, PathClass::Relay)
            .check_open_chat_stream()
            .is_ok()
    );
    // 路径分类：本端判定与对端声明任一为中继即中继。
    assert!(PathClass::combine(PathClass::Direct, PathClass::Relay).is_relay());
    assert!(PathClass::combine(PathClass::Relay, PathClass::Direct).is_relay());
    assert!(!PathClass::combine(PathClass::Direct, PathClass::Direct).is_relay());
}

#[test]
fn guard_2_receiver_rejects_chat_stream_header_on_relay_path() {
    let mut reg = SessionRegistry::new();
    let mut guard = RelayChatGuard::new(ChatRelayPolicy::Forbid, PathClass::Relay);
    let mut validate = |kind: StreamKind, guard: &mut RelayChatGuard| {
        let raw = RawStreamHeader {
            ver: 0x0200,
            kind: kind.to_u8(),
            session_id: SessionId::default(),
            generation: 7,
        };
        let mut ctx = StreamContext {
            negotiated_ver: 0x0200,
            negotiation_complete: true,
            conn_gen: Some(7),
            chat_guard: guard,
            sessions: &mut reg,
        };
        StreamHeader::validate(&raw, &mut ctx)
    };
    assert_eq!(
        code_of(&validate(StreamKind::Chat, &mut guard).unwrap_err()),
        "ChatRelayForbidden"
    );
    assert_eq!(guard.rejected_relay_chat(), 1);
    // 同一中继连接上的其他流类型不受影响。
    for kind in [StreamKind::Control, StreamKind::Probe] {
        assert!(validate(kind, &mut guard).is_ok());
    }
    assert_eq!(guard.rejected_relay_chat(), 1);
    // 直连上的 Chat 流头放行；中继 + 生效 Allow 放行。
    let mut direct = RelayChatGuard::new(ChatRelayPolicy::Forbid, PathClass::Direct);
    assert!(validate(StreamKind::Chat, &mut direct).is_ok());
    let mut allowed = RelayChatGuard::new(ChatRelayPolicy::Allow, PathClass::Relay);
    assert!(validate(StreamKind::Chat, &mut allowed).is_ok());
    assert_eq!(allowed.rejected_relay_chat(), 0);
}

#[test]
fn effective_policy_is_allow_only_when_both_sides_allow() {
    use ChatRelayPolicy::{Allow, Forbid};
    assert_eq!(ChatRelayPolicy::default(), Forbid);
    for (local, peer, want) in [
        (Forbid, Forbid, Forbid),
        (Forbid, Allow, Forbid),
        (Allow, Forbid, Forbid),
        (Allow, Allow, Allow),
    ] {
        assert_eq!(
            ChatRelayPolicy::effective(local, peer),
            want,
            "{local:?} × {peer:?}"
        );
        assert_eq!(RelayChatGuard::effective_policy(local, peer), want);
    }
    // α/β 恒发 Forbid：即使对端发 Allow，生效策略仍为 Forbid。
    assert_eq!(
        ChatRelayPolicy::effective(ChatRelayPolicy::default(), Allow),
        Forbid
    );
}

#[test]
fn guard_3_frame_level_drops_chat_and_counts() {
    let mut reg = SessionRegistry::new();
    let mut guard = RelayChatGuard::new(ChatRelayPolicy::Forbid, PathClass::Relay);
    let chat_stream = StreamHeader::connection(0x0200, StreamKind::Chat, 7);
    let binding = gridyard_proto::stream_header::StreamBinding {
        header: chat_stream,
        transfer: None,
        conn_gen: Some(7),
    };
    let payload_of = |frame: &ControlFrame| frame.to_payload().unwrap();
    let make = |msg_type: MsgType, payload: &[u8]| Frame {
        header: FrameHeader::new(0x0200, msg_type, 0, u32::try_from(payload.len()).unwrap())
            .unwrap(),
        payload: payload.to_vec(),
    };
    let msg = make(MsgType::ChatMsg, &payload_of(&chat_msg()));
    let ack = make(MsgType::ChatAck, &payload_of(&chat_ack()));
    let ping = make(MsgType::DiscoPing, b"{}");
    {
        let mut gate = FrameGate::new(0x0200, &mut guard, &mut reg);
        // 中继路径上出现任何 ChatMsg / ChatAck → 丢弃并计 rejected_relay_chat。
        for frame in [&msg, &ack, &msg] {
            assert_eq!(
                gate.check_frame(&binding, frame).unwrap_err(),
                ProtoError::ChatRelayForbidden
            );
        }
        // 非聊天帧照常按 R4 处理：DiscoPing 不属 Chat 流 → ProtocolViolation（不计入 rejected_relay_chat）。
        assert_eq!(
            code_of(&gate.check_frame(&binding, &ping).unwrap_err()),
            "ProtocolViolation"
        );
    }
    assert_eq!(guard.rejected_relay_chat(), 3);
    // delivered_chat_bytes 恒为 0。
    assert_eq!(guard.delivered_chat_bytes(), 0);
    assert_eq!(guard.delivered_chat_count(), 0);
    // 放行路径：直连，或中继 + 双方 Allow。
    let mut allowed = RelayChatGuard::new(ChatRelayPolicy::Allow, PathClass::Relay);
    {
        let mut gate = FrameGate::new(0x0200, &mut allowed, &mut reg);
        assert!(gate.check_frame(&binding, &msg).is_ok());
        assert!(gate.check_frame(&binding, &ack).is_ok());
    }
    assert_eq!(allowed.delivered_chat_count(), 2);
    assert_eq!(
        allowed.delivered_chat_bytes(),
        u64::try_from(msg.payload.len() + ack.payload.len()).unwrap()
    );
    assert_eq!(allowed.rejected_relay_chat(), 0);
}

#[test]
fn state_machine_chat_frames_go_through_guard_only() {
    // 聊天不入传输状态机：被拒时状态不变；放行时仅计送达，状态同样不变。
    let mut sm = TransferStateMachine::new(ChatRelayPolicy::Forbid, PathClass::Relay);
    assert_eq!(
        sm.apply_frame(&chat_msg()).unwrap_err(),
        ProtoError::ChatRelayForbidden
    );
    assert_eq!(sm.state(), TransferState::Idle);
    let m = serde_json::from_str(
        r#"{"is_directory":true,"root_name":"root","empty_dirs":[],"total_files":0,"total_bytes":"0","files":[]}"#,
    )
    .unwrap();
    sm.apply(TransferEvent::TransferReq { manifest: Some(&m) })
        .unwrap();
    assert_eq!(
        sm.apply_frame(&chat_ack()).unwrap_err(),
        ProtoError::ChatRelayForbidden
    );
    assert_eq!(sm.state(), TransferState::Accepted);
    assert_eq!(sm.chat_guard().rejected_relay_chat(), 2);
    assert_eq!(sm.chat_guard().delivered_chat_bytes(), 0);
    // 终态吸收先于聊天：终态后的聊天帧按 TerminalSession 丢弃。
    sm.apply(TransferEvent::Cancel).unwrap();
    assert_eq!(
        sm.apply_frame(&chat_msg()).unwrap_err(),
        ProtoError::TerminalSession
    );
    let mut open = TransferStateMachine::new(ChatRelayPolicy::Allow, PathClass::Relay);
    let before = open.state();
    let applied = open.apply_frame(&chat_msg()).unwrap();
    assert_eq!((applied.from, applied.to), (before, before));
    assert_eq!(open.chat_guard().delivered_chat_count(), 1);
}

#[test]
fn r4_stream_kind_x_msg_type_matrix() {
    for ty in MsgType::ALL {
        let places: Vec<StreamKind> = StreamKind::ALL
            .into_iter()
            .filter(|k| ty.allowed_on_stream(*k))
            .collect();
        // 每个码位恰好落在一种流类型上。
        assert_eq!(places.len(), 1, "{ty}");
        assert!(places[0].allows(ty), "{ty}");
    }
    let expect = |tys: &[MsgType], kind: StreamKind| {
        for ty in tys {
            assert!(ty.allowed_on_stream(kind), "{ty} on {kind:?}");
        }
    };
    expect(
        &[
            MsgType::Hello,
            MsgType::PairReq,
            MsgType::PairRsp,
            MsgType::TransferReq,
            MsgType::TransferRsp,
            MsgType::SessionOpen,
            MsgType::SessionAccept,
            MsgType::FileOffer,
            MsgType::EmptyDirOffer,
            MsgType::FileEnd,
            MsgType::FileVerifyAck,
            MsgType::TransferDone,
            MsgType::TransferDoneAck,
            MsgType::FileFailed,
            MsgType::Cancel,
            MsgType::Reject,
            MsgType::Error,
            MsgType::Coord,
            MsgType::Dcutr,
            MsgType::RelayInvite,
            MsgType::RelayJoin,
            MsgType::RelayReady,
        ],
        StreamKind::Control,
    );
    expect(&[MsgType::DataChunk], StreamKind::FileData);
    expect(&[MsgType::ChatMsg, MsgType::ChatAck], StreamKind::Chat);
    expect(&[MsgType::DiscoPing, MsgType::DiscoPong], StreamKind::Probe);
    // 未分配流类型一律 InvalidMsgType。
    for raw in [0x00u8, 0x05, 0x80, 0xFF] {
        assert_eq!(
            code_of(&StreamKind::from_u8(raw).unwrap_err()),
            "InvalidMsgType",
            "kind {raw:#04x}"
        );
    }
}

#[test]
fn alpha_build_never_advertises_relay_chat_caps() {
    assert_eq!(CAPS_CHUNK_ZSTD, 1 << 0);
    assert_eq!(CAPS_RESUME, 1 << 1);
    assert_eq!(CAPS_RELAY_CHAT, 1 << 2);
    assert_eq!(CAPS_QUIC, 1 << 3);
    assert_eq!(CAPS_SPAKE2, 1 << 4);
    assert_eq!(CAPS_DEFINED_MASK, 0x1F);
    // α/β 发送方能力集不含 CAPS_RELAY_CHAT / CAPS_QUIC / CAPS_SPAKE2。
    assert_eq!(CAPS_PHASE1_ALPHA & CAPS_RELAY_CHAT, 0);
    assert_eq!(CAPS_PHASE1_ALPHA & (CAPS_QUIC | CAPS_SPAKE2), 0);
    assert_eq!(CAPS_PHASE1_ALPHA, CAPS_CHUNK_ZSTD | CAPS_RESUME);
}

#[test]
fn sas_golden_vectors() {
    let doc = load(CODES);
    assert_eq!(SAS_EXPORTER_LABEL, "EXPORTER-GridYard-SAS");
    assert_eq!(SAS_MODULUS, 1_000_000);
    assert_eq!(PAIRING_COOLDOWN_MS, 60_000);
    let sas_vectors = doc["sasVectors"].as_array().unwrap();
    assert!(sas_vectors.iter().any(|v| v["golden"] == Value::Bool(true)));
    for v in sas_vectors {
        let name = v["name"].as_str().unwrap();
        let to32 = |s: &str| -> [u8; 32] { hex_bytes(s).try_into().unwrap() };
        let input = &v["input"];
        let d = derive_sas(
            &to32(input["exporter"].as_str().unwrap()),
            &to32(input["pk_local"].as_str().unwrap()),
            &to32(input["pk_peer"].as_str().unwrap()),
        );
        assert_eq!(
            d.hash,
            Hex64::from_hex(v["expect"]["hash"].as_str().unwrap()).unwrap(),
            "{name}: h"
        );
        assert_eq!(
            d.u64_prefix.to_string(),
            v["expect"]["u64Prefix"].as_str().unwrap(),
            "{name}: prefix"
        );
        assert_eq!(
            d.sas_text(),
            v["expect"]["sas"].as_str().unwrap(),
            "{name}: SAS"
        );
        // SAS 恒为 6 位十进制（含前导零）。
        assert_eq!(d.sas_text().len(), 6);
        assert!(d.sas_text().bytes().all(|b| b.is_ascii_digit()));
    }
}

#[test]
fn non_hello_frames_reject_deeply_nested_payload_without_panicking() {
    // `Coord`/`Dcutr` 的 op 载荷以 `serde_json::Value` 承载：超过 serde_json 递归上限的嵌套 → CodecError。
    use gridyard_proto::control::{ControlMessage, Coord, Dcutr, TransferReq};
    let rp = [0u8; 32];
    let nested = |depth: usize| {
        let mut s = String::from(r#"{"op":"x","nested":"#);
        for _ in 0..depth {
            s.push('[');
        }
        s.push('1');
        for _ in 0..depth {
            s.push(']');
        }
        s.push('}');
        s
    };
    // 上限以内（对象 1 层 + 数组 126 层 = 127 层）可解析，且嵌套值原样保留在 payload 中。
    for depth in [1usize, 64, 126] {
        let coord = Coord::from_payload(nested(depth).as_bytes(), &rp)
            .unwrap_or_else(|e| panic!("Coord depth {depth}: {e}"));
        assert_eq!(coord.op, "x");
        assert!(coord.payload.contains_key("nested"), "depth {depth}");
        Dcutr::from_payload(nested(depth).as_bytes(), &rp)
            .unwrap_or_else(|e| panic!("Dcutr depth {depth}: {e}"));
    }
    // 第 128 层起即超限：CodecError（serde_json `recursion limit exceeded`），既不是 ProtocolViolation 也不 panic / 栈溢出。
    for depth in [127usize, 128, 200, 2_000] {
        let err = Coord::from_payload(nested(depth).as_bytes(), &rp).expect_err("too deep");
        assert_eq!(code_of(&err), "CodecError", "Coord depth {depth}");
        let err = Dcutr::from_payload(nested(depth).as_bytes(), &rp).expect_err("too deep");
        assert_eq!(code_of(&err), "CodecError", "Dcutr depth {depth}");
    }
    // deny_unknown_fields 的帧：未知字段在字段名处即被拒，根本不会读入其值 → CodecError，无递归。
    let deep = nested(2_000);
    let deep_value = deep
        .split_once("\"nested\":")
        .unwrap()
        .1
        .strip_suffix('}')
        .unwrap();
    let unknown_nested =
        format!(r#"{{"session_id":"000102030405060708090a0b0c0d0e0f","unknown":{deep_value}}}"#);
    let err = TransferReq::from_payload(unknown_nested.as_bytes(), &rp).unwrap_err();
    assert_eq!(code_of(&err), "CodecError");
}
