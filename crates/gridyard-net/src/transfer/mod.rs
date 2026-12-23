// SPDX-License-Identifier: MIT OR Apache-2.0
//! 传输流水线（规格 `01` §6–§7、§9–§11）：发送端与接收端各自的任务、清单构建与续传元数据。
//!
//! - [`meta`]：`.part.meta` 不可变快照 + `publish_once` 无覆盖发布、暂存索引与 LRU/TTL 清扫。
//! - [`plan`]：遍历 `TransferSource` 构建清单（拒绝符号链接与不安全路径）、两级哈希、`(size, mtime_ns)` 记录。
//! - [`sender`]：条目严格串行 `FileOffer → DataChunk… → FileEnd → FileVerifyAck`，`TransferDone` →
//!   `TransferDoneAck` → `PeerSaved`；续传前校验源 `(size, mtime_ns)` 与块哈希。
//! - [`receiver`]：`TransferReq` → 续传计划 → `TransferOffered` → `Accept/Reject` → 落盘 `.part` →
//!   无覆盖发布 → `FileVerifyAck(verified=true)`；失败仅清当前条目，已发布条目保留。
//!
//! 两个任务都不拥有状态机：状态机（`SessionRegistry`）由连接任务独占，任务只收发已过闸门的帧并
//! 负责文件 I/O（全部在 `spawn_blocking` 中）。

pub(crate) mod meta;
pub(crate) mod plan;
mod receiver;
mod sender;

pub(crate) use meta::StagingStore;
pub(crate) use plan::{LocalEntry, SendPlan};
pub(crate) use receiver::spawn_receiver;
pub(crate) use sender::{SenderArgs, spawn_sender};

/// 接收确认等待上限。
pub(crate) const OFFER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
/// 单条目回执（`FileVerifyAck` / `TransferRsp` / `TransferDoneAck`）等待上限。
pub(crate) const ACK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
/// 续传快照刷新间隔（块数）。
pub(crate) const SNAPSHOT_EVERY_CHUNKS: u32 = 16;
