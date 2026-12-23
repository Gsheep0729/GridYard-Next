// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "部分失败保留回归测试以 panic 断言失败"
)]
//! 多文件部分失败保留（规格 `01` §10「部分失败保留（严禁整批回滚）」、§9 行 10 / 12 / 13、§11 终态行）。
//!
//! 10 个文件的目录，第 6 个（`file_index == 5`）的首块在传输中被 1-bit 篡改：
//!
//! - 前 5 个已完成发布的文件保持 `saved`：字节与源一致，整文件 `blake3_root` 与清单一致；
//! - 仅删除失败文件的 `.part` 与 `.part.meta`，接收目录里没有任何 `.part`；
//! - 会话终态 `Failed`，三段计数恰为 `{saved: 5, failed: 1, incomplete: 4}`（`P0-M4` 实测口径）；
//! - 后 4 个文件从未开始：发送端没有为它们发 `FileOffer` / 开数据流 / 发数据块，接收端零进度、零接受块；
//! - 发送端以错误收尾：不发 `TransferDone`、不报 `PeerSaved`，接收端不发 `TransferDoneAck`。
//!
//! 审计故障表与块记录是进程级全局（`src/audit.rs` 的 `static STATE`），同一二进制内不得并行多个用例：
//! 本文件只含一个用例。
//!
//! `.part` / `.part.meta` 的清理在本用例里按「双方报出终态之后必须已消失（有界等待）」断言；规格的
//! `≤ 500 ms` 数值不在本用例里断言（用例只保证清理确实发生，不保证计时不受调度影响）。

mod support;

use std::fs;

use TransferState::{Accepted, Failed, PeerSaved, Receiving, Syncing};
use gridyard_net::api::{TransferSource, TransferUpdate};
use gridyard_net::audit::{self, Fault};
use gridyard_proto::control::{ControlFrame, ControlMessage};
use gridyard_proto::data::DEFAULT_CHUNK_SIZE;
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::Hex64;
use gridyard_proto::msg_type::MsgType;
use gridyard_proto::state_machine::{EntryCounts, TransferState};
use gridyard_proto::stream_header::StreamKind;
use support::Dir;
use support::transfer::{
    Outcome, StagingDirs, Tail, assert_control_bound, control_frames, control_indices,
    control_types, counts_at, data_chunks, one_control, progress, sample_bytes, saved_items,
    states, stream_header_kinds, transfer_until, tree, trusted_pair, wire_summary, write,
};

/// 清单里的文件总数。
const FILES: usize = 10;
/// 被篡改的文件（清单按 `rel_path` 排序得条目序号，第 6 个即 `5`）。
const TAMPERED: u32 = 5;

/// 源目录名（即清单 `root_name`）。
const ROOT_NAME: &str = "batch";
/// 取线上快照之前发送端至少已有 `TransferReq` + 6 条 `FileOffer`（`FileEnd` 是否到齐看调度）与 7 块数据。
const TAIL: Tail = Tail {
    sender_control: 7,
    sender_chunks: 7,
};

/// 第 `index` 个文件的文件名（零填充两位，按字典序排序即得清单条目序号）。
fn file_name(index: u32) -> String {
    format!("f{index:02}.bin")
}

/// 第 `index` 个文件在清单里的相对路径（相对源目录的上一级）。
fn rel_path(index: u32) -> String {
    format!("{ROOT_NAME}/{}", file_name(index))
}

/// 规格 `01` §7 的整文件根哈希，按规格原文独立重算（不调用被测实现）：
/// `blake3_root = BLAKE3(h0 ‖ h1 ‖ … ‖ h(n−1))`，`hi` 为第 `i` 块 `BLAKE3` 的 `32 B` 原始字节。
fn root_hash(body: &[u8], chunk_size: usize) -> Hex64 {
    let mut input = Vec::new();
    for chunk in body.chunks(chunk_size) {
        input.extend_from_slice(blake3::hash(chunk).as_bytes());
    }
    Hex64::from_bytes(*blake3::hash(&input).as_bytes())
}

/// 排障上下文（只进断言消息）。
fn context(outcome: &Outcome) -> String {
    format!(
        "sender states: {:?}\nreceiver states: {:?}\nsender wire:   {}\nreceiver wire: {}",
        states(&outcome.a_updates),
        states(&outcome.b_updates),
        wire_summary(&outcome.frames),
        wire_summary(&outcome.b_frames)
    )
}

/// 双方报出终态之后暂存残留必须已经消失。
fn assert_staging_gone(outcome: &Outcome) {
    if let Err(leftovers) = &outcome.cleanup {
        panic!("staging leftovers after both ends reported the terminal state: {leftovers:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sixth_of_ten_files_fails_keeps_first_five_and_never_starts_the_rest() {
    audit::reset_all();
    assert!(audit::pending_faults().is_empty());

    let src = Dir::new();
    let dst = Dir::new();
    let root = src.0.join(ROOT_NAME);
    let mut bodies = Vec::new();
    for index in 0..FILES {
        // 被篡改的文件两块（首块被篡改后还有「后续块」）；其余各一块，长度互不相同。
        let len = if u32::try_from(index).unwrap() == TAMPERED {
            DEFAULT_CHUNK_SIZE as usize + 4096
        } else {
            64 * 1024 + index * 4096
        };
        let body = sample_bytes(len, 0xB47C ^ (index as u32).wrapping_mul(0x9E37_79B9));
        write(&root.join(file_name(u32::try_from(index).unwrap())), &body);
        bodies.push(body);
    }
    let (mut a, mut b, target) = trusted_pair(&dst.0).await;
    let staging = StagingDirs::of(&b, dst.0.clone());

    audit::inject(Fault::TamperChunk {
        file_index: TAMPERED,
        chunk_offset: 0,
    });
    let outcome = transfer_until(
        &mut a,
        &mut b,
        target,
        vec![TransferSource::Directory { path: root.clone() }],
        Failed,
        &staging,
        TAIL,
    )
    .await;
    a.shutdown().await;
    b.shutdown().await;

    let session_id = outcome.session_id;
    let context = context(&outcome);

    // ---- 终态与三段计数（双方）----
    //
    // 接收端：前 5 个文件各走 Receiving → Syncing → Accepted，第 6 个在 Receiving 被 FileFailed 终止
    // （FileEnd 被推迟到数据流 EOF，§9 行 10）。
    // 发送端：前 5 个同上；第 6 个的 FileEnd 在控制流任务里本地入状态机，对端 FileFailed 从线上到达，
    // 两者谁先被发送端的连接任务处理取决于调度——先 FileEnd 即 Syncing + FileFailed（行 13），否则
    // Receiving + FileFailed（行 10）。两种次序都由规格允许，终态与计数相同。
    let mut receiver_expected = vec![Accepted, Accepted];
    for _ in 0..TAMPERED {
        receiver_expected.extend([Receiving, Syncing, Accepted]);
    }
    receiver_expected.extend([Receiving, Failed]);
    let sender_via_syncing: Vec<TransferState> = receiver_expected
        .iter()
        .take(receiver_expected.len() - 1)
        .copied()
        .chain([Syncing, Failed])
        .collect();
    assert_eq!(states(&outcome.b_updates), receiver_expected, "{context}");
    let sender_states = states(&outcome.a_updates);
    assert!(
        sender_states == sender_via_syncing || sender_states == receiver_expected,
        "sender states: {context}"
    );
    let counts = EntryCounts {
        saved: 5,
        failed: 1,
        incomplete: 4,
    };
    assert_eq!(counts_at(&outcome.a_updates, Failed), counts, "{context}");
    assert_eq!(counts_at(&outcome.b_updates, Failed), counts, "{context}");
    // 第 6 个文件刚开始时：5 saved / 0 failed / 5 incomplete —— 失败只记在失败的那个条目上。
    let receiving: Vec<EntryCounts> = outcome
        .b_updates
        .iter()
        .filter_map(|update| match update {
            TransferUpdate::StateChanged {
                state: TransferState::Receiving,
                counts,
                ..
            } => Some(*counts),
            _ => None,
        })
        .collect();
    assert_eq!(
        receiving,
        vec![
            EntryCounts {
                saved: 0,
                failed: 0,
                incomplete: 10
            },
            EntryCounts {
                saved: 1,
                failed: 0,
                incomplete: 9
            },
            EntryCounts {
                saved: 2,
                failed: 0,
                incomplete: 8
            },
            EntryCounts {
                saved: 3,
                failed: 0,
                incomplete: 7
            },
            EntryCounts {
                saved: 4,
                failed: 0,
                incomplete: 6
            },
            EntryCounts {
                saved: 5,
                failed: 0,
                incomplete: 5
            },
        ],
        "counts when each file starts receiving: {context}"
    );
    for updates in [&outcome.a_updates, &outcome.b_updates] {
        assert_eq!(states(updates).last(), Some(&Failed), "{context}");
        assert!(!states(updates).contains(&PeerSaved), "{context}");
    }

    // ---- 接收端线上：受理回执、5 条 FileVerifyAck(verified=true)、恰好一条 FileFailed(5, DigestMismatch)，
    // 此后再无任何传输会话级帧（没有 TransferDoneAck）----
    let mut receiver_wire = vec![MsgType::TransferRsp];
    receiver_wire.extend(std::iter::repeat_n(
        MsgType::FileVerifyAck,
        TAMPERED as usize,
    ));
    receiver_wire.push(MsgType::FileFailed);
    assert_eq!(
        control_types(&outcome.b_frames),
        receiver_wire,
        "receiver wire: {context}"
    );
    for (index, frame) in control_frames(&outcome.b_frames, MsgType::FileVerifyAck)
        .iter()
        .enumerate()
    {
        let ControlFrame::FileVerifyAck(ack) = frame else {
            panic!("FileVerifyAck expected; {context}");
        };
        assert_eq!(
            (ack.file_index, ack.verified),
            (u32::try_from(index).unwrap(), true),
            "{context}"
        );
    }
    let ControlFrame::FileFailed(failed) = one_control(&outcome.b_frames, MsgType::FileFailed)
    else {
        panic!("FileFailed expected; {context}");
    };
    assert_eq!(
        failed.transfer_binding(),
        Some((session_id, 1)),
        "{context}"
    );
    assert_eq!(failed.file_index, TAMPERED, "{context}");
    assert_eq!(failed.error_code, ErrorCode::DigestMismatch, "{context}");
    let reason = failed.reason.clone().unwrap_or_default();
    assert!(
        !reason.is_empty() && reason.len() <= 1024,
        "FileFailed.reason: {reason}"
    );
    let dst_text = dst.0.to_string_lossy();
    assert!(
        !reason.contains(dst_text.as_ref()),
        "FileFailed.reason 不得带本地路径: {reason}"
    );
    assert_control_bound(&outcome.b_frames, &session_id);

    // ---- 发送端以错误收尾：只为前 6 个文件发 FileOffer（后 4 个从未开始），没有 TransferDone / 空目录
    // 条目，且是在夹具的有界等待（15 s）内到达终态的（远小于发送端等回执的 ACK_TIMEOUT = 120 s）。
    // 发送端收到的致命错误目前不经 StateChanged.error 对外暴露（error 恒为 None），「以错误收尾」在这里
    // 只能断言到这一层。----
    assert_eq!(
        control_indices(&outcome.frames, MsgType::FileOffer),
        (0..=TAMPERED).collect::<Vec<u32>>(),
        "{context}"
    );
    // 第 6 个文件的 FileEnd 是否上线取决于发送端先处理本地 FileEnd 还是对端 FileFailed（见上）。
    let ends = control_indices(&outcome.frames, MsgType::FileEnd);
    assert!(
        ends == (0..TAMPERED).collect::<Vec<u32>>() || ends == (0..=TAMPERED).collect::<Vec<u32>>(),
        "sender FileEnd indices {ends:?}: {context}"
    );
    let sender_wire = control_types(&outcome.frames);
    assert!(!sender_wire.contains(&MsgType::TransferDone), "{context}");
    assert!(!sender_wire.contains(&MsgType::EmptyDirOffer), "{context}");
    assert_control_bound(&outcome.frames, &session_id);
    for (index, frame) in control_frames(&outcome.frames, MsgType::FileOffer)
        .iter()
        .enumerate()
    {
        let ControlFrame::FileOffer(offer) = frame else {
            panic!("FileOffer expected; {context}");
        };
        let index = u32::try_from(index).unwrap();
        assert_eq!(
            (offer.file_index, offer.rel_path.as_str()),
            (index, rel_path(index).as_str()),
            "{context}"
        );
    }

    // ---- 清单：10 个文件、按 rel_path 排序得条目序号、根哈希与独立重算一致 ----
    let ControlFrame::TransferReq(request) = one_control(&outcome.frames, MsgType::TransferReq)
    else {
        panic!("TransferReq expected; {context}");
    };
    assert_eq!(
        (request.session_id, request.transfer_generation),
        (session_id, 1)
    );
    assert!(request.is_directory, "{context}");
    assert_eq!(request.root_name, ROOT_NAME, "{context}");
    assert_eq!(
        request.total_files,
        u32::try_from(FILES).unwrap(),
        "{context}"
    );
    assert_eq!(
        request.total_bytes,
        u64::try_from(bodies.iter().map(Vec::len).sum::<usize>()).unwrap(),
        "{context}"
    );
    request.validate_manifest().unwrap();
    assert_eq!(request.files.len(), FILES, "{context}");
    for (index, (file, body)) in request.files.iter().zip(&bodies).enumerate() {
        let index = u32::try_from(index).unwrap();
        assert_eq!(file.index, index, "{context}");
        assert_eq!(file.rel_path, rel_path(index), "{context}");
        assert_eq!(file.size, u64::try_from(body.len()).unwrap(), "{context}");
        assert_eq!(file.chunk_size, DEFAULT_CHUNK_SIZE, "{context}");
        assert_eq!(
            file.blake3_root,
            root_hash(body, DEFAULT_CHUNK_SIZE as usize),
            "manifest blake3_root of file {index}"
        );
    }

    // ---- 前 5 个已发布且哈希正确；已发布条目保留，失败不回滚 ----
    let mut expected_tree = vec![ROOT_NAME.to_owned()];
    let mut expected_saved = Vec::new();
    for index in 0..TAMPERED {
        let published = fs::read(dst.0.join(rel_path(index))).unwrap();
        assert_eq!(published, bodies[index as usize]);
        assert_eq!(
            root_hash(&published, DEFAULT_CHUNK_SIZE as usize),
            request.files[index as usize].blake3_root,
            "published blake3_root of file {index}"
        );
        expected_tree.push(rel_path(index));
        // `ItemSaved.final_name` 只含最终文件名，不含目录。
        expected_saved.push((index, file_name(index)));
    }
    assert_eq!(tree(&dst.0), expected_tree, "receiver dir: {context}");
    assert_eq!(saved_items(&outcome.b_updates), expected_saved, "{context}");
    assert!(saved_items(&outcome.a_updates).is_empty(), "{context}");

    // ---- 目录内无 `.part`；失败文件的 `.part.meta` 也已删除 ----
    assert_staging_gone(&outcome);
    assert!(
        tree(&dst.0).iter().all(|rel| !rel.contains(".part.")),
        "{context}"
    );

    // ---- 后 4 个从未开始：没有数据流、没有数据块、零进度、零接受块 ----
    // 每个已发 FileOffer 的非空文件各开一条 FileData 流；数据块只属于前 6 个文件
    // （前 5 个各 1 块 + 第 6 个 2 块），第 7–10 个文件零块。
    let offered = TAMPERED as usize + 1;
    assert_eq!(
        stream_header_kinds(&outcome.frames),
        vec![StreamKind::FileData.to_u8(); offered],
        "one FileData stream per offered non-empty file: {context}"
    );
    let mut expected_chunks = Vec::new();
    for (index, body) in bodies.iter().enumerate().take(offered) {
        let mut offset = 0u64;
        for len in body.chunks(DEFAULT_CHUNK_SIZE as usize) {
            expected_chunks.push((index as u32, offset, u32::try_from(len.len()).unwrap()));
            offset += u64::from(DEFAULT_CHUNK_SIZE);
        }
    }
    assert_eq!(data_chunks(&outcome.frames), expected_chunks, "{context}");
    for index in 0..u32::try_from(FILES).unwrap() {
        // 被篡改文件的首块被拒 → 零接受块、零进度；其后的文件从未开始 → 同样为零。
        let (accepted, seen): (Vec<u64>, Vec<u64>) = if index < TAMPERED {
            (
                vec![0],
                vec![u64::try_from(bodies[index as usize].len()).unwrap()],
            )
        } else {
            (Vec::new(), Vec::new())
        };
        assert_eq!(
            audit::chunk_offsets(&session_id, index),
            accepted,
            "accepted chunk offsets of file {index}"
        );
        assert_eq!(
            progress(&outcome.b_updates, index),
            seen,
            "receiver progress of file {index}: {context}"
        );
    }

    // ---- 审计账本收尾：连接计数 `business_delivered` 与块记录同一口径（5 个被接受的块，全在接收端连接上）；
    // 故障是一次性的，已消费 ----
    assert_eq!(
        outcome.accepted_on_receiver,
        u64::from(TAMPERED),
        "{context}"
    );
    assert_eq!(outcome.accepted_on_sender, 0, "{context}");
    assert!(
        audit::pending_faults().is_empty(),
        "TamperChunk 是一次性故障"
    );
}
