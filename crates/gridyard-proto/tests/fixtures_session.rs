// SPDX-License-Identifier: MIT OR Apache-2.0
//! 规格共享夹具 `session_state_machine.v1.json` 的逐向量断言（规格 01 §9 的 18 行转移表 + 完整流程 +
//! 部分失败保留），以及 §8 代次登记与防复活的不变量测试。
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
use gridyard_proto::compress::decompress_chunk;
use gridyard_proto::control::{ChatRelayPolicy, PathClass};
use gridyard_proto::data::{DataChunkHeader, RawDataChunk};
use gridyard_proto::error::ProtoError;
use gridyard_proto::frame::{Frame, FrameHeader};
use gridyard_proto::gate::FrameGate;
use gridyard_proto::generation::{ConnGenRegistry, SessionRegistry};
use gridyard_proto::manifest::{ManifestCore, ManifestFile};
use gridyard_proto::msg_type::MsgType;
use gridyard_proto::state_machine::{
    Applied, EntryCounts, TransferEvent, TransferState, TransferStateMachine,
};
use gridyard_proto::stream_header::{
    RawStreamHeader, StreamBinding, StreamContext, StreamHeader, StreamKind,
};
use gridyard_proto::{Hex64, SessionId};
use serde_json::Value;

const SESSION: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/session_state_machine.v1.json"
);
const ZERO_ROOT: &str = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";
/// 无字段的 `TransferReq` 帧使用的缺省清单。
const DEFAULT_MANIFEST: &str = "single_file";

fn code_of(e: &ProtoError) -> String {
    e.code().to_string()
}

fn manifest(doc: &Value, name: &str) -> ManifestCore {
    let core: ManifestCore = serde_json::from_value(doc["manifests"][name].clone()).unwrap();
    core
}

fn state(s: &str) -> TransferState {
    s.parse()
        .unwrap_or_else(|e: ProtoError| panic!("bad state {s}: {e}"))
}

#[test]
fn session_state_machine_vectors_cover_all_18_rows() {
    let doc = load(SESSION);
    let mut rows = std::collections::BTreeMap::new();
    let mut vectors_run = 0usize;
    for v in vectors(&doc) {
        let name = v["name"].as_str().unwrap();
        let frames = v["input"]["frames"].as_array().unwrap();
        let expect = &v["expect"];
        let want_states: Vec<TransferState> = expect["states"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| state(s.as_str().unwrap()))
            .collect();
        let error = expect.get("error").and_then(Value::as_str);
        let absorbed = expect
            .get("absorbed")
            .map(|a| usize::try_from(num(a)).unwrap())
            .unwrap_or(0);
        // 出错帧数：普通负向 1 帧；行 18 为 absorbed 帧。
        let error_frames = if absorbed > 0 {
            absorbed
        } else {
            usize::from(error.is_some())
        };
        assert_eq!(
            frames.len(),
            want_states.len() + error_frames,
            "{name}: frames vs expected states"
        );

        let mut sm = TransferStateMachine::new(ChatRelayPolicy::Forbid, PathClass::Direct);
        let mut prev = TransferState::Idle;
        for (i, frame) in frames.iter().enumerate() {
            let outcome = apply_fixture_frame(&mut sm, frame, &doc);
            if i < want_states.len() {
                let applied = outcome.unwrap_or_else(|e| panic!("{name}: frame {i} rejected: {e}"));
                assert_eq!(applied.from, prev, "{name}: frame {i} from-state");
                assert_eq!(applied.to, want_states[i], "{name}: frame {i}");
                assert_eq!(
                    applied.chunk_plaintext.is_some(),
                    is_data_chunk(frame),
                    "{name}: frame {i}"
                );
                prev = applied.to;
            } else {
                let e = outcome.unwrap_err();
                assert_eq!(
                    code_of(&e),
                    error.unwrap_or_else(|| panic!("{name}: unexpected error frame {i}")),
                    "{name}: frame {i}"
                );
                assert_eq!(
                    sm.state(),
                    prev,
                    "{name}: error frame {i} must leave state unchanged"
                );
            }
        }
        // 终态后到达的新流头同样被吸收（行 18）。
        if prev.is_terminal() {
            assert_eq!(
                code_of(&sm.on_stream_header().unwrap_err()),
                "TerminalSession",
                "{name}"
            );
        }
        if !expect["doneSeen"].is_null() {
            assert_eq!(
                sm.done_seen(),
                expect["doneSeen"].as_bool().unwrap(),
                "{name}: done_seen"
            );
        }
        if let Some(c) = expect.get("counts") {
            let want = EntryCounts {
                saved: num(&c["saved"]),
                failed: num(&c["failed"]),
                incomplete: num(&c["incomplete"]),
            };
            assert_eq!(sm.counts(), want, "{name}: saved/failed/incomplete");
        }
        if let Some(row) = v.get("row").and_then(Value::as_u64) {
            *rows.entry(usize::try_from(row).unwrap()).or_insert(0usize) += 1;
        }
        vectors_run += 1;
    }
    assert_eq!(vectors_run, 80);
    // 20 行逐行均有向量（v1.1 新增行 19/20）。
    assert_eq!(
        rows.into_keys().collect::<Vec<_>>(),
        (1..=20).collect::<Vec<_>>()
    );
    // 夹具中的正向清单本身必须合法（否则行 1 的预期不会是 Accepted）。
    for name in [
        DEFAULT_MANIFEST,
        "two_files_and_dir",
        "two_dirs",
        "dir_only",
        "empty",
        "ten_zero_files",
    ] {
        manifest(&doc, name)
            .validate()
            .unwrap_or_else(|e| panic!("fixture manifest {name}: {e}"));
    }
}

fn is_data_chunk(frame: &Value) -> bool {
    frame.get("DataChunk").is_some()
}

fn apply_fixture_frame<'a>(
    sm: &mut TransferStateMachine,
    frame: &'a Value,
    doc: &'a Value,
) -> Result<Applied, ProtoError> {
    if let Value::String(s) = frame {
        let default = manifest(doc, DEFAULT_MANIFEST);
        return sm.apply(simple_event(s, &default));
    }
    let map = frame.as_object().unwrap();
    let (kind, fields) = map.iter().next().unwrap();
    let index = || num32(&fields["file_index"]);
    let event = match kind.as_str() {
        "TransferReq" => TransferEvent::TransferReq {
            manifest: Some(&manifest(doc, fields.as_str().unwrap())),
        },
        "TransferRsp" => TransferEvent::TransferRsp {
            accepted: fields["accepted"].as_bool().unwrap(),
        },
        "FileOffer" => TransferEvent::FileOffer {
            file_index: index(),
        },
        "EmptyDirOffer" => TransferEvent::EmptyDirOffer {
            file_index: index(),
        },
        "FileEnd" => TransferEvent::FileEnd {
            file_index: index(),
            chunk_count: num32(&fields["chunk_count"]),
        },
        "FileVerifyAck" => TransferEvent::FileVerifyAck {
            file_index: index(),
            verified: fields["verified"].as_bool().unwrap(),
        },
        "FileFailed" => TransferEvent::FileFailed {
            file_index: index(),
        },
        "TransferDoneAck" => TransferEvent::TransferDoneAck {
            ok: fields["ok"].as_bool().unwrap(),
        },
        "DataChunk" => {
            let (header, body, compressed, last_chunk) = data_chunk(fields);
            let raw = RawDataChunk {
                header: &header,
                compressed,
                last_chunk,
                body: &body,
            };
            return sm.apply(TransferEvent::DataChunk(&raw));
        }
        other => panic!("unknown fixture frame kind {other}"),
    };
    sm.apply(event)
}

fn simple_event<'a>(name: &str, default: &'a ManifestCore) -> TransferEvent<'a> {
    match name {
        "TransferReq" => TransferEvent::TransferReq {
            manifest: Some(default),
        },
        "TransferDone" => TransferEvent::TransferDone,
        "Cancel" => TransferEvent::Cancel,
        "Reject" => TransferEvent::Reject,
        "Error" => TransferEvent::Error,
        "Interrupt" => TransferEvent::Interrupt,
        other => panic!("unknown simple frame {other}"),
    }
}

fn data_chunk(fields: &Value) -> (DataChunkHeader, Vec<u8>, bool, bool) {
    let body = hex_bytes(fields["body"].as_str().unwrap());
    let compressed = fields["compressed"].as_bool().unwrap();
    let last_chunk = fields["last_chunk"].as_bool().unwrap();
    let len = num32(&fields["uncompressed_len"]);
    let hash = fields
        .get("chunk_blake3")
        .map(|h| Hex64::from_hex(h.as_str().unwrap()).unwrap())
        .unwrap_or_else(|| {
            let plaintext: Vec<u8> = if compressed {
                decompress_chunk(&body, len).unwrap_or_else(|_| body.clone())
            } else {
                body.clone()
            };
            DataChunkHeader::hash_of(&plaintext)
        });
    (
        DataChunkHeader {
            file_index: num32(&fields["file_index"]),
            uncompressed_offset: num(&fields["offset"]),
            uncompressed_len: len,
            chunk_blake3: hash,
        },
        body,
        compressed,
        last_chunk,
    )
}

fn sid(n: u8) -> SessionId {
    let mut b = [0u8; 16];
    b[15] = n;
    SessionId::from_bytes(b)
}

fn zero_manifest(n: u32) -> ManifestCore {
    ManifestCore {
        is_directory: true,
        root_name: "root".into(),
        empty_dirs: vec![],
        total_files: n,
        total_bytes: 0,
        files: (0..n)
            .map(|i| ManifestFile {
                index: i,
                rel_path: format!("f{i}"),
                size: 0,
                blake3_root: Hex64::from_hex(ZERO_ROOT).unwrap(),
                chunk_size: 65_536,
            })
            .collect(),
    }
}

#[test]
fn registry_drops_stale_and_terminal_frames_without_revival() {
    let mut reg = SessionRegistry::new();
    let m = zero_manifest(1);
    let s = sid(1);
    assert_eq!(
        reg.open_transfer(&s, 5, Some(&m)).unwrap().to,
        TransferState::Accepted
    );
    let active = reg.state(&s);
    // 旧代次 / 零代次 / 超前代次：静默丢弃，状态不变。
    for stale in [4u64, 0, 6] {
        assert_eq!(
            code_of(&reg.ingest(&s, stale, TransferEvent::Cancel).unwrap_err()),
            "StaleGeneration",
            "gen {stale}"
        );
        assert_eq!(reg.state(&s), active);
    }
    assert_eq!(reg.dropped_stale_frames(), 3);
    // 非单调重开：被拒代次永不重试；活跃代次与状态不变。
    for bad in [5u64, 5, 0] {
        assert_eq!(
            code_of(&reg.open_transfer(&s, bad, Some(&m)).unwrap_err()),
            "NonMonotonicGeneration",
            "gen {bad}"
        );
    }
    assert_eq!(reg.active_generation(&s), Some(5));
    assert_eq!(reg.state(&s), active);
    assert_eq!(reg.rejected_non_monotonic_opens(), 3);
    // 在途会话不允许以更高代次重建：必须先进入 Interrupted，保留原状态与进度。
    assert_eq!(
        code_of(&reg.open_transfer(&s, 6, Some(&m)).unwrap_err()),
        "InvalidTransition"
    );
    assert_eq!(reg.highest_generation(&s), Some(5));
    assert_eq!(reg.active_generation(&s), Some(5));
    assert_eq!(reg.interrupt(&s, 5).unwrap().to, TransferState::Interrupted);
    // 只有 Interrupted 才可用严格更高代次续传。
    assert_eq!(
        reg.open_transfer(&s, 6, Some(&m)).unwrap().to,
        TransferState::Accepted
    );
    assert_eq!(reg.highest_generation(&s), Some(6));
    // 进入终态后：任意代次的迟到帧与新流头一律丢弃；更高代次重开也拒绝（复活必须换新 session_id）。
    reg.ingest(&s, 6, TransferEvent::Cancel).unwrap();
    assert_eq!(reg.state(&s), Some(TransferState::Cancelled));
    let stale_before = reg.dropped_stale_frames();
    let terminal_before = reg.dropped_terminal_frames();
    for late in [6u64, 5, 0, 99] {
        assert_eq!(
            code_of(
                &reg.ingest(&s, late, TransferEvent::FileOffer { file_index: 0 })
                    .unwrap_err()
            ),
            "TerminalSession",
            "late gen {late}"
        );
    }
    for err in [
        reg.open_transfer(&s, 7, Some(&m)).unwrap_err(),
        reg.check(&s, 7).unwrap_err(),
    ] {
        assert_eq!(code_of(&err), "TerminalSession");
    }
    assert_eq!(
        reg.dropped_stale_frames(),
        stale_before,
        "terminal drops are counted separately"
    );
    assert_eq!(reg.dropped_terminal_frames(), terminal_before + 6);
    assert_eq!(reg.state(&s), Some(TransferState::Cancelled));
    assert_eq!(reg.highest_generation(&s), Some(6));
    assert_eq!(reg.active_generation(&s), None);
    // 复活计数恒为 0。
    assert_eq!(reg.revived_sessions(), 0);
    // 新 session_id 才是合法的复活路径。
    assert_eq!(
        reg.open_transfer(&sid(2), 1, Some(&m)).unwrap().to,
        TransferState::Accepted
    );
    assert_eq!(reg.len(), 2);
}

fn validate_stream(
    generation: u64,
    reg: &mut SessionRegistry,
    guard: &mut RelayChatGuard,
) -> Result<StreamBinding, ProtoError> {
    let raw = RawStreamHeader {
        ver: 0x0200,
        kind: StreamKind::FileData.to_u8(),
        session_id: sid(3),
        generation,
    };
    let mut ctx = StreamContext {
        negotiated_ver: 0x0200,
        negotiation_complete: true,
        conn_gen: Some(1),
        chat_guard: guard,
        sessions: reg,
    };
    StreamHeader::validate(&raw, &mut ctx)
}

#[test]
fn filedata_stream_header_generation_rules() {
    // 旧代次的 FileData 流头 → StaleGeneration；终态后的新流头（任意代次）→ TerminalSession。
    let mut reg = SessionRegistry::new();
    let s = sid(3);
    reg.open_transfer(&s, 2, Some(&zero_manifest(1))).unwrap();
    let mut guard = RelayChatGuard::new(ChatRelayPolicy::Forbid, PathClass::Direct);
    assert!(validate_stream(2, &mut reg, &mut guard).is_ok());
    for stale in [1u64, 0, 3] {
        assert_eq!(
            code_of(&validate_stream(stale, &mut reg, &mut guard).unwrap_err()),
            "StaleGeneration",
            "gen {stale}"
        );
    }
    assert_eq!(reg.state(&s), Some(TransferState::Accepted));
    reg.ingest(&s, 2, TransferEvent::Reject).unwrap();
    for late in [2u64, 9, 0] {
        assert_eq!(
            code_of(&validate_stream(late, &mut reg, &mut guard).unwrap_err()),
            "TerminalSession",
            "late gen {late}"
        );
    }
    assert_eq!(reg.state(&s), Some(TransferState::Rejected));
    assert_eq!(reg.revived_sessions(), 0);
}

#[test]
fn conn_gen_is_monotonic_per_peer() {
    let mut reg = ConnGenRegistry::new();
    assert_eq!(reg.next_proposal(), 1);
    assert_eq!(
        code_of(&reg.observe_open(0).unwrap_err()),
        "NonMonotonicGeneration"
    );
    reg.observe_open(1).unwrap();
    assert_eq!(
        code_of(&reg.observe_open(1).unwrap_err()),
        "NonMonotonicGeneration"
    );
    // 发起方以 detail + 1 重试一次。
    let retry = ConnGenRegistry::proposal_after(1);
    reg.observe_open(retry).unwrap();
    assert_eq!(reg.highest_seen(), 2);
    assert_eq!(reg.next_proposal(), 3);
}

fn frame(ty: MsgType, flags: u16, payload: &[u8]) -> Frame {
    let len = u32::try_from(payload.len()).unwrap();
    Frame {
        header: FrameHeader::new(0x0200, ty, flags, len).unwrap(),
        payload: payload.to_vec(),
    }
}

#[test]
fn frame_gate_applies_r4_dec016_and_generation() {
    let s = sid(4);
    let mut reg = SessionRegistry::new();
    reg.open_transfer(&s, 3, Some(&zero_manifest(1))).unwrap();
    let mut guard = RelayChatGuard::new(ChatRelayPolicy::Forbid, PathClass::Direct);
    let control = StreamBinding {
        header: StreamHeader::connection(0x0200, StreamKind::Control, 1),
        transfer: None,
        conn_gen: Some(1),
    };
    let probe = StreamBinding {
        header: StreamHeader::connection(0x0200, StreamKind::Probe, 1),
        transfer: None,
        conn_gen: Some(1),
    };
    let chat = StreamBinding {
        header: StreamHeader::connection(0x0200, StreamKind::Chat, 1),
        transfer: None,
        conn_gen: Some(1),
    };
    let filedata = StreamBinding {
        header: StreamHeader::file_data(0x0200, s, 3),
        transfer: Some((s, 3)),
        conn_gen: None,
    };
    let stale_filedata = StreamBinding {
        header: StreamHeader::file_data(0x0200, s, 2),
        transfer: Some((s, 2)),
        conn_gen: None,
    };
    let chunk = frame(MsgType::DataChunk, 0, &[0u8; 48]);
    let chat_msg = frame(MsgType::ChatMsg, 0, b"{}");
    let ping = frame(MsgType::DiscoPing, 0, b"{}");
    let hello = frame(MsgType::Hello, 0, b"{}");

    // R4：流类型 × 帧类型白名单。
    {
        let mut gate = FrameGate::new(0x0200, &mut guard, &mut reg);
        for (binding, frame, what) in [
            (&control, &chunk, "DataChunk on Control stream"),
            (
                &control,
                &chat_msg,
                "ChatMsg on Control stream (direct path)",
            ),
            (&control, &ping, "DiscoPing on Control stream"),
            (&probe, &hello, "Hello on Probe stream"),
            (&chat, &hello, "Hello on Chat stream"),
        ] {
            assert_eq!(
                code_of(&gate.check_frame(binding, frame).unwrap_err()),
                "ProtocolViolation",
                "{what}"
            );
        }
        assert!(gate.check_frame(&probe, &ping).is_ok());
        assert!(gate.check_frame(&chat, &chat_msg).is_ok());
    }
    assert_eq!(guard.delivered_chat_count(), 1);
    // §8：FileData 流头绑定的代次对每一帧再次核对。
    {
        let mut gate = FrameGate::new(0x0200, &mut guard, &mut reg);
        assert!(gate.check_frame(&filedata, &chunk).is_ok());
        assert_eq!(
            code_of(&gate.check_frame(&stale_filedata, &chunk).unwrap_err()),
            "StaleGeneration"
        );
    }
    // 终态后：该会话 FileData 流上的任何帧 → TerminalSession。
    reg.ingest(&s, 3, TransferEvent::Cancel).unwrap();
    {
        let mut gate = FrameGate::new(0x0200, &mut guard, &mut reg);
        assert_eq!(
            code_of(&gate.check_frame(&filedata, &chunk).unwrap_err()),
            "TerminalSession"
        );
    }
    assert_eq!(reg.revived_sessions(), 0);
}

#[test]
fn interrupted_session_resumes_on_higher_gen_while_failed_stays_terminal() {
    let mut reg = SessionRegistry::new();
    let m = zero_manifest(2);
    let s = sid(10);
    assert_eq!(
        reg.open_transfer(&s, 1, Some(&m)).unwrap().to,
        TransferState::Accepted
    );
    reg.ingest(&s, 1, TransferEvent::FileOffer { file_index: 0 })
        .unwrap();
    reg.ingest(
        &s,
        1,
        TransferEvent::FileEnd {
            file_index: 0,
            chunk_count: 0,
        },
    )
    .unwrap();
    reg.ingest(
        &s,
        1,
        TransferEvent::FileVerifyAck {
            file_index: 0,
            verified: true,
        },
    )
    .unwrap();
    reg.ingest(&s, 1, TransferEvent::FileOffer { file_index: 1 })
        .unwrap();
    assert_eq!(reg.interrupt(&s, 1).unwrap().to, TransferState::Interrupted);
    assert!(!reg.is_terminal(&s));
    assert_eq!(reg.active_generation(&s), None);
    // 断线前的旧代次帧被 StaleGeneration 丢弃。
    assert_eq!(code_of(&reg.check(&s, 1).unwrap_err()), "StaleGeneration");
    // 非单调重开被拒绝。
    assert_eq!(
        code_of(&reg.open_transfer(&s, 1, Some(&m)).unwrap_err()),
        "NonMonotonicGeneration"
    );
    // 同一 session_id + 更高代次重开成功，且保留已保存条目。
    assert_eq!(
        reg.open_transfer(&s, 2, Some(&m)).unwrap().to,
        TransferState::Accepted
    );
    assert_eq!(
        reg.machine(&s).unwrap().counts(),
        EntryCounts {
            saved: 1,
            failed: 0,
            incomplete: 1,
        }
    );
    // 硬终态 Failed 不得重开（即使代次更高）。
    reg.ingest(&s, 2, TransferEvent::Error).unwrap();
    assert!(reg.is_terminal(&s));
    assert_eq!(
        code_of(&reg.open_transfer(&s, 3, Some(&m)).unwrap_err()),
        "TerminalSession"
    );
}

#[test]
fn interrupted_resume_rejects_any_manifest_metadata_tampering() {
    let base = ManifestCore {
        is_directory: true,
        root_name: "root".into(),
        empty_dirs: vec![gridyard_proto::manifest::ManifestDir {
            index: 1,
            rel_path: "empty".into(),
        }],
        total_files: 1,
        total_bytes: 0,
        files: vec![ManifestFile {
            index: 0,
            rel_path: "dir/a.txt".into(),
            size: 0,
            blake3_root: Hex64::from_hex(ZERO_ROOT).unwrap(),
            chunk_size: 65_536,
        }],
    };
    let mut tampered_root = base.clone();
    tampered_root.root_name = "evil".into();
    let mut tampered_is_dir = base.clone();
    tampered_is_dir.is_directory = false;
    let mut tampered_file_path = base.clone();
    tampered_file_path.files[0].rel_path = "dir/b.txt".into();
    let mut tampered_dir_path = base.clone();
    tampered_dir_path.empty_dirs[0].rel_path = "empty2".into();

    for (idx, tampered) in [
        tampered_root,
        tampered_is_dir,
        tampered_file_path,
        tampered_dir_path,
    ]
    .into_iter()
    .enumerate()
    {
        let mut reg = SessionRegistry::new();
        let s = sid(20 + u8::try_from(idx).unwrap());
        reg.open_transfer(&s, 1, Some(&base)).unwrap();
        reg.interrupt(&s, 1).unwrap();
        let applied = reg.open_transfer(&s, 2, Some(&tampered)).unwrap();
        assert_eq!(applied.to, TransferState::Rejected);
        assert!(reg.is_terminal(&s));
        assert_eq!(reg.active_generation(&s), None);
    }

    // Idle → Rejected 时同样清空内部 active_generation。
    let mut reg = SessionRegistry::new();
    let s = sid(30);
    assert_eq!(
        reg.open_transfer(&s, 1, None).unwrap().to,
        TransferState::Rejected
    );
    assert_eq!(reg.active_generation(&s), None);
}
