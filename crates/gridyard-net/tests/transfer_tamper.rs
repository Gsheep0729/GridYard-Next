// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "篡改拒绝回归测试以 panic 断言失败"
)]
//! 1-bit 篡改拒绝（规格 `01` §7「两级哈希」、§9 行 10 / 行 13、§10、§11 终态行「校验失败」）。
//!
//! 发送端经审计故障 `TamperChunk` 在**线上**把某一块体翻 `1` 位（子头与块哈希保持诚实），接收端必须
//! 逐块核对 `chunk_blake3` 并拒收：回 `FileFailed(DigestMismatch)`、会话进硬终态 `Failed`、接收目录零
//! 最终文件、当前条目的 `.part` 与 `.part.meta` 全部消失、被篡改块及其后的块一律不计入「已接受块」；
//! 发送端以错误收尾（终态 `Failed`、不再发 `TransferDone`、不报 `PeerSaved`）。
//!
//! 审计故障表与块记录是进程级全局（`src/audit.rs` 的 `static STATE`），同一二进制内不得并行多个用例：
//! 本文件只含一个用例，三个阶段依次跑在同一对回环节点上。
//!
//! 1. 篡改首块（`chunk_offset = 0`）：零块被接受，`.part` 一个字节都没写入即被清理；
//! 2. 对照：不注入故障，同一文件重发 → 双方 `PeerSaved`、落盘字节一致、块记录为两块——证明上一阶段的
//!    失败确由注入造成、故障是一次性的，且「零接受」不是因为块记录本身不工作；
//! 3. 篡改末块（`chunk_offset = chunk_size`）：首块被接受并写入 `.part`，末块被拒 → 已非空的 `.part`
//!    与 `.part.meta` 仍须全部清理，块记录止于被篡改块之前，阶段 2 已发布的文件原样保留。
//!
//! `.part` / `.part.meta` 必须在双方终态后 `≤ 500 ms` 清理；用例实测并断言该时限。

mod support;

use std::fs;
use std::path::Path;

use TransferState::{Accepted, Failed, PeerSaved, Receiving, Syncing};
use gridyard_net::api::TransferSource;
use gridyard_net::audit::{self, Fault};
use gridyard_proto::control::{ControlFrame, ControlMessage};
use gridyard_proto::data::DEFAULT_CHUNK_SIZE;
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::msg_type::MsgType;
use gridyard_proto::state_machine::{EntryCounts, TransferState};
use gridyard_proto::stream_header::StreamKind;
use support::Dir;
use support::transfer::{
    CLEANUP_DEADLINE, Outcome, StagingDirs, Tail, assert_control_bound, control_types, counts_at,
    data_chunks, one_control, progress, sample_bytes, saved_items, states, stream_header_kinds,
    transfer_until, tree, trusted_pair, wire_summary, write,
};

/// 被篡改的阶段：取线上快照之前发送端至少已有 `TransferReq` / `FileOffer` 两条控制帧与两块数据
/// （`FileEnd` 来不来得看调度，由断言两种都接受）。
const REJECTED_TAIL: Tail = Tail {
    sender_control: 2,
    sender_chunks: 2,
};
/// 对照阶段：`TransferReq` / `FileOffer` / `FileEnd` / `TransferDone` 四条控制帧与两块数据，
/// 全部先于发送端的 `PeerSaved` 落笔。
const SAVED_TAIL: Tail = Tail {
    sender_control: 4,
    sender_chunks: 2,
};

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
    match &outcome.cleanup {
        Ok(elapsed) => assert!(
            *elapsed <= CLEANUP_DEADLINE,
            "staging cleanup exceeded 500 ms: {elapsed:?}"
        ),
        Err(leftovers) => {
            panic!("staging leftovers after both ends reported the terminal state: {leftovers:?}")
        }
    }
}

/// 一次被篡改传输的断言（阶段 1 / 3 共用）：`accepted_offsets` 是审计账本里条目 0 被接受的块偏移，
/// `expected_progress` 是接收端对条目 0 发出的进度字节（只有被接受的块才会产生进度）。
fn assert_rejected(
    outcome: &Outcome,
    accepted_offsets: &[u64],
    expected_progress: &[u64],
    dst: &Path,
) {
    let session_id = outcome.session_id;
    let context = context(outcome);

    // 接收端发 FileFailed：恰好一条，绑定 (session_id, 1)，点名条目 0，规范码 DigestMismatch。
    // 接收端的全部传输会话级出站帧只有「受理回执 + 这一条否定帧」：没有 FileVerifyAck、没有
    // TransferDoneAck。
    assert_eq!(
        control_types(&outcome.b_frames),
        vec![MsgType::TransferRsp, MsgType::FileFailed],
        "receiver wire: {context}"
    );
    let ControlFrame::FileFailed(failed) = one_control(&outcome.b_frames, MsgType::FileFailed)
    else {
        panic!("FileFailed expected; {context}");
    };
    assert_eq!(
        failed.transfer_binding(),
        Some((session_id, 1)),
        "{context}"
    );
    assert_eq!(failed.file_index, 0, "{context}");
    assert_eq!(failed.error_code, ErrorCode::DigestMismatch, "{context}");
    let reason = failed.reason.clone().unwrap_or_default();
    assert!(!reason.is_empty(), "FileFailed.reason: {context}");
    assert!(
        reason.len() <= 1024,
        "FileFailed.reason 上限 1024 B（§6）: {reason}"
    );
    let dst_text = dst.to_string_lossy();
    assert!(
        !reason.contains(dst_text.as_ref()),
        "FileFailed.reason 不得带本地路径: {reason}"
    );

    // 终态 Failed，三段计数 {saved: 0, failed: 1, incomplete: 0}（双方）。
    //
    // 接收端：FileEnd 被推迟到数据流读到 EOF，所以失败一定发生在 Receiving（§9 行 10）。
    // 发送端：FileEnd 在控制流任务里本地入状态机，对端 FileFailed 从线上到达，两者谁先被发送端的
    // 连接任务处理取决于调度——先 FileEnd 即 Syncing + FileFailed（行 13），否则 Receiving + FileFailed
    // （行 10）；两种次序都由规格允许，终态与计数相同。
    assert_eq!(
        states(&outcome.b_updates),
        vec![Accepted, Accepted, Receiving, Failed],
        "receiver states: {context}"
    );
    let sender_states = states(&outcome.a_updates);
    assert!(
        sender_states == vec![Accepted, Accepted, Receiving, Syncing, Failed]
            || sender_states == vec![Accepted, Accepted, Receiving, Failed],
        "sender states: {context}"
    );
    let counts = EntryCounts {
        saved: 0,
        failed: 1,
        incomplete: 0,
    };
    assert_eq!(counts_at(&outcome.a_updates, Failed), counts, "{context}");
    assert_eq!(counts_at(&outcome.b_updates, Failed), counts, "{context}");
    for updates in [&outcome.a_updates, &outcome.b_updates] {
        assert_eq!(states(updates).last(), Some(&Failed), "{context}");
        assert!(!states(updates).contains(&PeerSaved), "{context}");
        assert!(saved_items(updates).is_empty(), "{context}");
    }

    // 发送端以错误收尾：线上只有 TransferReq / FileOffer（/ FileEnd），没有 TransferDone，也没有后续
    // 条目；而且是在夹具的有界等待（15 s）内到达终态的——远小于发送端等回执的 ACK_TIMEOUT（120 s），
    // 所以它确实是收到 FileFailed 即停，而不是干等到超时。（若对端 FileFailed 先于本地 FileEnd 入状态机，
    // FileEnd 与发送任务随后的 Error 帧都按 §8 不变量 3 在本地被丢弃，不上线。）
    // 发送端收到的致命错误（码与原因）目前不经 StateChanged.error 对外暴露（error 恒为 None），所以
    // 「以错误收尾」在这里只能断言到这一层。
    let sender_wire = control_types(&outcome.frames);
    assert!(
        sender_wire == vec![MsgType::TransferReq, MsgType::FileOffer, MsgType::FileEnd]
            || sender_wire == vec![MsgType::TransferReq, MsgType::FileOffer],
        "sender wire: {context}"
    );
    assert_control_bound(&outcome.frames, &session_id);

    // 接收端对条目 0 的进度：只有被接受的块各产生一条。
    assert_eq!(
        progress(&outcome.b_updates, 0),
        expected_progress,
        "{context}"
    );

    // 审计账本：被篡改块及其后的块零接受；连接计数 `business_delivered` 与块记录同一口径；故障是
    // 一次性的，已消费。
    assert_eq!(
        audit::chunk_offsets(&session_id, 0),
        accepted_offsets,
        "accepted chunk offsets: {context}"
    );
    assert_eq!(
        outcome.accepted_on_receiver,
        u64::try_from(accepted_offsets.len()).unwrap(),
        "accepted chunks on the receiver link: {context}"
    );
    assert_eq!(outcome.accepted_on_sender, 0, "{context}");
    assert!(
        audit::pending_faults().is_empty(),
        "TamperChunk 是一次性故障"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_bit_tamper_is_rejected_with_file_failed_and_leaves_no_artifact() {
    audit::reset_all();
    assert!(audit::pending_faults().is_empty());

    let src = Dir::new();
    let dst = Dir::new();
    // `1 MiB + 4 KiB`：按默认块长 `1 MiB` 切成两块，首块 `offset = 0`，末块 `offset = chunk_size`。
    let chunk = u64::from(DEFAULT_CHUNK_SIZE);
    let tail = 4096usize;
    let body = sample_bytes(DEFAULT_CHUNK_SIZE as usize + tail, 0x7A3E);
    let source = src.0.join("report.bin");
    write(&source, &body);
    let (mut a, mut b, target) = trusted_pair(&dst.0).await;
    let staging = StagingDirs::of(&b, dst.0.clone());
    let sources = || {
        vec![TransferSource::File {
            path: source.clone(),
        }]
    };

    // ---- 阶段 1：篡改首块 ----
    audit::inject(Fault::TamperChunk {
        file_index: 0,
        chunk_offset: 0,
    });
    let first = transfer_until(
        &mut a,
        &mut b,
        target.clone(),
        sources(),
        Failed,
        &staging,
        REJECTED_TAIL,
    )
    .await;
    assert_rejected(&first, &[], &[], &dst.0);
    // 发送端线上确实发出了两块（篡改只翻块体 1 位，子头不变），且只有一条数据流。
    assert_eq!(
        data_chunks(&first.frames),
        vec![
            (0, 0, DEFAULT_CHUNK_SIZE),
            (0, chunk, u32::try_from(tail).unwrap())
        ]
    );
    assert_eq!(
        stream_header_kinds(&first.frames),
        vec![StreamKind::FileData.to_u8()]
    );
    // 接收目录零最终文件；`.part` 与 `.part.meta` 全部消失。
    assert_eq!(
        tree(&dst.0),
        Vec::<String>::new(),
        "receiver dir after the tampered transfer"
    );
    assert_staging_gone(&first);

    // ---- 阶段 2：对照（不注入）----
    let second = transfer_until(
        &mut a,
        &mut b,
        target.clone(),
        sources(),
        PeerSaved,
        &staging,
        SAVED_TAIL,
    )
    .await;
    let saved = vec![
        Accepted, Accepted, Receiving, Syncing, Accepted, Syncing, PeerSaved,
    ];
    assert_eq!(states(&second.a_updates), saved, "{}", context(&second));
    assert_eq!(states(&second.b_updates), saved, "{}", context(&second));
    assert_eq!(
        saved_items(&second.b_updates),
        vec![(0, "report.bin".to_owned())]
    );
    assert_eq!(fs::read(dst.0.join("report.bin")).unwrap(), body);
    assert_eq!(tree(&dst.0), vec!["report.bin".to_owned()]);
    // 已发布条目的 `.part.meta` 也已清理，暂存目录为空。
    assert_staging_gone(&second);
    // 块记录本身工作正常：两块都被接受并记账。
    assert_eq!(audit::chunk_offsets(&second.session_id, 0), vec![0, chunk]);
    assert_eq!(
        control_types(&second.b_frames),
        vec![
            MsgType::TransferRsp,
            MsgType::FileVerifyAck,
            MsgType::TransferDoneAck
        ]
    );

    // ---- 阶段 3：篡改末块 ----
    audit::inject(Fault::TamperChunk {
        file_index: 0,
        chunk_offset: chunk,
    });
    let third = transfer_until(
        &mut a,
        &mut b,
        target,
        sources(),
        Failed,
        &staging,
        REJECTED_TAIL,
    )
    .await;
    // 首块被接受并落进 `.part`（进度 1 MiB），末块被拒：块记录止于被篡改块之前。
    assert_rejected(&third, &[0], &[chunk], &dst.0);
    // 已非空的 `.part` 与 `.part.meta` 全部消失；阶段 2 已发布的文件原样保留（零覆盖、零回滚）。
    assert_staging_gone(&third);
    assert_eq!(tree(&dst.0), vec!["report.bin".to_owned()]);
    assert_eq!(fs::read(dst.0.join("report.bin")).unwrap(), body);

    a.shutdown().await;
    b.shutdown().await;
    assert!(audit::pending_faults().is_empty());
}
