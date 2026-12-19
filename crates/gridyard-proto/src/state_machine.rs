// SPDX-License-Identifier: MIT OR Apache-2.0
//! 四阶段 ACK 状态机（规格 01 §9，无 IO，逐帧按会话序输入）。
//!
//! 状态：`Idle` / `Accepted` / `Receiving` / `Syncing` / `Interrupted`（可续传非硬终态）/
//! `PeerSaved` / `Cancelled` / `Rejected` / `Failed`；硬终态＝后四个。§9 转移表 20 行逐行实现，
//! 含固化不变量 `(Receiving, TransferDoneAck) → InvalidTransition`、`EmptyDirOffer → Syncing`、
//! `FileVerifyAck(true) → Accepted`、`Interrupted` 续传清单不可变校验（`DEC-022`）与终态吸收。
//!
//! 同一模型对发送端与接收端对称：每侧把**自己发出的与收到的**传输会话帧按会话序输入。
//! 条目严格串行：同一时刻至多一个条目在传。
//!
//! 「零假报」：`PeerSaved` 是唯一允许向用户显示「对端已完整保存」的状态；仅当 `done_seen` 置位
//! 且全部条目均已 `FileVerifyAck(verified=true)` 时，`TransferDoneAck(ok=true)` 才进入 `PeerSaved`。

use core::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::chat_guard::RelayChatGuard;
use crate::control::{ChatRelayPolicy, ControlFrame, PathClass};
use crate::data::{ChunkAssembler, RawDataChunk, chunk_count};
use crate::error::ProtoError;
use crate::error_code::ErrorCode;
use crate::json_scalar::Hex64;
use crate::manifest::ManifestCore;

/// 传输会话状态（§9 状态枚举）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TransferState {
    /// 未打开。
    Idle,
    /// 阶段①完成前/后：`TransferReq` 已受理。
    Accepted,
    /// 条目数据块接收中。
    Receiving,
    /// 条目数据已齐，等待阶段③回执或阶段④。
    Syncing,
    /// 可续传非硬终态：原生可恢复断网或强杀（`DEC-022` / `F1`），允许同 `session_id` + 严格更高
    /// `transfer_generation` 的 `TransferReq` 重开。
    Interrupted,
    /// 硬终态：对端已完整保存（阶段④唯一终点；对应原 `ADR-001` 的 `Completed`）。
    PeerSaved,
    /// 硬终态：已取消。
    Cancelled,
    /// 硬终态：已拒收。
    Rejected,
    /// 硬终态：失败（已发布条目保留）。
    Failed,
}

impl TransferState {
    /// 全部九个状态（声明序）。
    pub const ALL: [TransferState; 9] = [
        TransferState::Idle,
        TransferState::Accepted,
        TransferState::Receiving,
        TransferState::Syncing,
        TransferState::Interrupted,
        TransferState::PeerSaved,
        TransferState::Cancelled,
        TransferState::Rejected,
        TransferState::Failed,
    ];

    /// 是否为硬终态（后四个；不含可续传非硬终态 `Interrupted`）。
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            TransferState::PeerSaved
                | TransferState::Cancelled
                | TransferState::Rejected
                | TransferState::Failed
        )
    }

    /// 是否为可续传非硬终态（`Interrupted`）。
    pub const fn is_resumable(self) -> bool {
        matches!(self, TransferState::Interrupted)
    }

    /// 状态名（与规格表一致，供夹具与脱敏日志使用）。
    pub const fn as_str(self) -> &'static str {
        match self {
            TransferState::Idle => "Idle",
            TransferState::Accepted => "Accepted",
            TransferState::Receiving => "Receiving",
            TransferState::Syncing => "Syncing",
            TransferState::Interrupted => "Interrupted",
            TransferState::PeerSaved => "PeerSaved",
            TransferState::Cancelled => "Cancelled",
            TransferState::Rejected => "Rejected",
            TransferState::Failed => "Failed",
        }
    }
}

impl core::fmt::Display for TransferState {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TransferState {
    type Err = ProtoError;

    /// 由状态名解析（夹具与测试使用）。
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "Idle" => Ok(TransferState::Idle),
            "Accepted" => Ok(TransferState::Accepted),
            "Receiving" => Ok(TransferState::Receiving),
            "Syncing" => Ok(TransferState::Syncing),
            "Interrupted" => Ok(TransferState::Interrupted),
            "PeerSaved" => Ok(TransferState::PeerSaved),
            "Cancelled" => Ok(TransferState::Cancelled),
            "Rejected" => Ok(TransferState::Rejected),
            "Failed" => Ok(TransferState::Failed),
            _ => Err(ProtoError::violation("state_name")),
        }
    }
}

/// 条目种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryKind {
    File,
    Dir,
}

/// 条目处理进度。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryStatus {
    Pending,
    InFlight,
    Saved,
    Failed,
}

#[derive(Debug, Clone)]
struct Entry {
    index: u32,
    kind: EntryKind,
    size: u64,
    chunk_size: u32,
    blake3_root: Hex64,
    status: EntryStatus,
}

fn entries_from_manifest(core: &ManifestCore) -> Vec<Entry> {
    let mut entries = Vec::with_capacity(core.files.len().saturating_add(core.empty_dirs.len()));
    for f in &core.files {
        entries.push(Entry {
            index: f.index,
            kind: EntryKind::File,
            size: f.size,
            chunk_size: f.chunk_size,
            blake3_root: f.blake3_root,
            status: EntryStatus::Pending,
        });
    }
    for d in &core.empty_dirs {
        entries.push(Entry {
            index: d.index,
            kind: EntryKind::Dir,
            size: 0,
            chunk_size: 0,
            blake3_root: Hex64::default(),
            status: EntryStatus::Pending,
        });
    }
    entries
}

fn entries_match_manifest(entries: &[Entry], core: &ManifestCore) -> bool {
    let expected = entries_from_manifest(core);
    entries.len() == expected.len()
        && entries.iter().zip(expected.iter()).all(|(a, b)| {
            a.index == b.index
                && a.kind == b.kind
                && a.size == b.size
                && a.chunk_size == b.chunk_size
                && a.blake3_root == b.blake3_root
        })
}

/// 传输会话事件（由控制帧或数据帧映射而来；§9 转移表的「事件」列）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferEvent<'a> {
    /// `TransferReq`：`manifest` 为 `None` 表示清单校验失败（行 1 → 行 3 `Rejected`）。
    TransferReq {
        /// 已校验的清单核心。
        manifest: Option<&'a ManifestCore>,
    },
    /// `TransferRsp`。
    TransferRsp {
        /// 是否受理。
        accepted: bool,
    },
    /// `FileOffer`。
    FileOffer {
        /// 清单中的文件条目索引。
        file_index: u32,
    },
    /// `EmptyDirOffer`。
    EmptyDirOffer {
        /// 清单中的空目录条目索引。
        file_index: u32,
    },
    /// `FileEnd`。
    FileEnd {
        /// 清单中的文件条目索引。
        file_index: u32,
        /// 发送端声明的块数。
        chunk_count: u32,
    },
    /// `DataChunk`（仅 `Receiving`）。
    DataChunk(&'a RawDataChunk<'a>),
    /// `FileVerifyAck`（阶段③）。
    FileVerifyAck {
        /// 清单中的条目索引。
        file_index: u32,
        /// 是否已无覆盖原子发布并可见。
        verified: bool,
    },
    /// `FileFailed`。
    FileFailed {
        /// 清单中的条目索引。
        file_index: u32,
    },
    /// `TransferDone`。
    TransferDone,
    /// `TransferDoneAck`（阶段④）。
    TransferDoneAck {
        /// 对端是否已完整保存。
        ok: bool,
    },
    /// `Cancel`。
    Cancel,
    /// `Reject`。
    Reject,
    /// `Error`。
    Error,
    /// 原生可恢复断网/强杀（内部事件；§9 行 19，进入可续传非硬终态 `Interrupted`）。
    Interrupt,
}

impl TransferEvent<'_> {
    /// 事件名（与规格表一致）。
    pub const fn name(&self) -> &'static str {
        match self {
            TransferEvent::TransferReq { .. } => "TransferReq",
            TransferEvent::TransferRsp { .. } => "TransferRsp",
            TransferEvent::FileOffer { .. } => "FileOffer",
            TransferEvent::EmptyDirOffer { .. } => "EmptyDirOffer",
            TransferEvent::FileEnd { .. } => "FileEnd",
            TransferEvent::DataChunk(_) => "DataChunk",
            TransferEvent::FileVerifyAck { .. } => "FileVerifyAck",
            TransferEvent::FileFailed { .. } => "FileFailed",
            TransferEvent::TransferDone => "TransferDone",
            TransferEvent::TransferDoneAck { .. } => "TransferDoneAck",
            TransferEvent::Cancel => "Cancel",
            TransferEvent::Reject => "Reject",
            TransferEvent::Error => "Error",
            TransferEvent::Interrupt => "Interrupt",
        }
    }
}

/// 一次状态机步进的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    /// 步进前状态。
    pub from: TransferState,
    /// 步进后状态。
    pub to: TransferState,
    /// 被接受的 `DataChunk` 解压后的明文（其余事件为 `None`）。
    pub chunk_plaintext: Option<Vec<u8>>,
}

/// 条目三段计数（§10：`saved / failed / incomplete`，严禁整批回滚）。
///
/// `failed`＝已开始（`FileOffer`/`EmptyDirOffer`）或被 `FileFailed` 点名但未获
/// `FileVerifyAck(verified=true)` 的条目；`incomplete`＝从未开始的条目。三者之和恒等于条目总数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryCounts {
    /// 已获 `FileVerifyAck(verified=true)` 的条目数。
    pub saved: u64,
    /// 已开始或被点名失败但未保存的条目数。
    pub failed: u64,
    /// 从未开始的条目数。
    pub incomplete: u64,
}

/// 四阶段 ACK 状态机。
#[derive(Debug)]
pub struct TransferStateMachine {
    state: TransferState,
    done_seen: bool,
    manifest_id: Option<Hex64>,
    entries: Vec<Entry>,
    current: Option<usize>,
    assembler: Option<ChunkAssembler>,
    chat_guard: RelayChatGuard,
    dropped_terminal_frames: u64,
    invalid_transitions: u64,
    protocol_violations: u64,
}

impl TransferStateMachine {
    /// 以**生效**的聊天中继策略与路径分类构造（`DEC-016`：仅当策略为 `Allow` 且路径为中继时放行）。
    pub const fn new(chat_relay_policy: ChatRelayPolicy, path: PathClass) -> Self {
        Self {
            state: TransferState::Idle,
            done_seen: false,
            manifest_id: None,
            entries: Vec::new(),
            current: None,
            assembler: None,
            chat_guard: RelayChatGuard::new(chat_relay_policy, path),
            dropped_terminal_frames: 0,
            invalid_transitions: 0,
            protocol_violations: 0,
        }
    }

    /// 当前状态。
    pub const fn state(&self) -> TransferState {
        self.state
    }

    /// `done_seen` 标志。
    pub const fn done_seen(&self) -> bool {
        self.done_seen
    }

    /// 在传条目的 `file_index`（无则为 `None`）。
    pub fn current_entry(&self) -> Option<u32> {
        self.current.map(|pos| self.entries[pos].index)
    }

    /// 当前文件的块装配器（`FileOffer` 后、`FileEnd` 前）。
    pub const fn assembler(&self) -> Option<&ChunkAssembler> {
        self.assembler.as_ref()
    }

    /// 连接级 `DEC-016` 守卫。
    pub const fn chat_guard(&self) -> &RelayChatGuard {
        &self.chat_guard
    }

    /// 可变借用连接级 `DEC-016` 守卫。
    pub const fn chat_guard_mut(&mut self) -> &mut RelayChatGuard {
        &mut self.chat_guard
    }

    /// 条目三段计数。
    pub fn counts(&self) -> EntryCounts {
        let saved = self.count_status(EntryStatus::Saved);
        let failed = self.count_status(EntryStatus::Failed);
        EntryCounts {
            saved,
            failed,
            incomplete: u64::try_from(self.entries.len()).unwrap_or(u64::MAX) - saved - failed,
        }
    }

    fn count_status(&self, status: EntryStatus) -> u64 {
        u64::try_from(self.entries.iter().filter(|e| e.status == status).count())
            .unwrap_or(u64::MAX)
    }

    /// 终态后被丢弃的帧数（行 18）。
    pub const fn dropped_terminal_frames(&self) -> u64 {
        self.dropped_terminal_frames
    }

    /// 被拒的非法状态转移数（`InvalidTransition`）。
    pub const fn invalid_transitions(&self) -> u64 {
        self.invalid_transitions
    }

    /// 字段级违约计数（`ProtocolViolation` / `DigestMismatch`）。
    pub const fn protocol_violations(&self) -> u64 {
        self.protocol_violations
    }

    /// 任一终态后到达新流头：丢弃并计入（行 18）。
    pub fn on_stream_header(&mut self) -> Result<(), ProtoError> {
        if self.state.is_terminal() {
            self.dropped_terminal_frames += 1;
            return Err(ProtoError::TerminalSession);
        }
        Ok(())
    }

    /// 输入一个传输会话事件（§9 转移表逐行实现）。
    ///
    /// - 允许的转移返回 [`Applied`]（含「不变」的合法行，如 `Accepted + TransferRsp(true)`）；
    /// - 非法转移返回 `InvalidTransition`，状态不变；
    /// - 字段级违约返回 `ProtocolViolation`/`DigestMismatch`，状态不变（调用方随后以
    ///   `FileFailed`/`Error` 驱动到终态）；
    /// - 终态吸收：返回 `TerminalSession`，状态不变。
    pub fn apply(&mut self, event: TransferEvent<'_>) -> Result<Applied, ProtoError> {
        let result = self.step_event(event);
        if let Err(e) = &result
            && matches!(
                e.code(),
                ErrorCode::ProtocolViolation | ErrorCode::DigestMismatch
            )
        {
            self.protocol_violations += 1;
        }
        result
    }

    fn step_event(&mut self, event: TransferEvent<'_>) -> Result<Applied, ProtoError> {
        // 行 18：任一终态 + 任意帧 → 不变，丢弃。
        if self.state.is_terminal() {
            self.dropped_terminal_frames += 1;
            return Err(ProtoError::TerminalSession);
        }
        match (self.state, event) {
            // 行 1 / 3：Idle + TransferReq（清单不合法 → 走行 3）。
            (TransferState::Idle, TransferEvent::TransferReq { manifest }) => match manifest {
                Some(core) if core.validate().is_ok() => match core.manifest_id() {
                    Ok(manifest_id) => {
                        self.manifest_id = Some(manifest_id);
                        self.entries = entries_from_manifest(core);
                        self.current = None;
                        self.assembler = None;
                        self.done_seen = false;
                        Ok(self.step(TransferState::Accepted))
                    }
                    Err(_) => Ok(self.step(TransferState::Rejected)),
                },
                _ => Ok(self.step(TransferState::Rejected)),
            },
            // 行 2 / 3：Accepted + TransferRsp。
            (TransferState::Accepted, TransferEvent::TransferRsp { accepted: true }) => {
                Ok(self.step(TransferState::Accepted))
            }
            (TransferState::Accepted, TransferEvent::TransferRsp { accepted: false }) => {
                Ok(self.step(TransferState::Rejected))
            }
            // 行 4 / 5 / 6：Accepted + 条目开始或 TransferDone。
            (TransferState::Accepted, TransferEvent::FileOffer { file_index }) => {
                self.begin_entry(file_index, EntryKind::File)?;
                Ok(self.step(TransferState::Receiving))
            }
            (TransferState::Accepted, TransferEvent::EmptyDirOffer { file_index }) => {
                self.begin_entry(file_index, EntryKind::Dir)?;
                Ok(self.step(TransferState::Syncing))
            }
            (TransferState::Accepted, TransferEvent::TransferDone) => {
                self.require_all_saved()?;
                self.done_seen = true;
                Ok(self.step(TransferState::Syncing))
            }
            // 行 7：Accepted + Cancel / Reject / Error / FileFailed。
            (TransferState::Accepted, TransferEvent::Cancel) => {
                Ok(self.step(TransferState::Cancelled))
            }
            (TransferState::Accepted, TransferEvent::Reject) => {
                Ok(self.step(TransferState::Rejected))
            }
            (TransferState::Accepted, TransferEvent::Error) => Ok(self.step(TransferState::Failed)),
            (TransferState::Accepted, TransferEvent::FileFailed { file_index }) => {
                self.mark_failed(file_index)?;
                Ok(self.step(TransferState::Failed))
            }
            // 行 11：Receiving + TransferDoneAck / TransferDone / FileOffer / EmptyDirOffer /
            // FileVerifyAck → 不变，InvalidTransition（先于任何字段级约束检查）。
            (
                TransferState::Receiving,
                TransferEvent::TransferDoneAck { .. }
                | TransferEvent::TransferDone
                | TransferEvent::FileOffer { .. }
                | TransferEvent::EmptyDirOffer { .. }
                | TransferEvent::FileVerifyAck { .. },
            ) => Err(self.invalid(event.name())),
            // 行 8 / 9 / 10：Receiving。
            (TransferState::Receiving, TransferEvent::DataChunk(chunk)) => {
                let assembler = self
                    .assembler
                    .as_mut()
                    .ok_or_else(|| ProtoError::violation("no_entry_in_flight"))?;
                let plaintext = assembler.ingest(chunk)?;
                Ok(Applied {
                    from: TransferState::Receiving,
                    to: TransferState::Receiving,
                    chunk_plaintext: Some(plaintext),
                })
            }
            (
                TransferState::Receiving,
                TransferEvent::FileEnd {
                    file_index,
                    chunk_count,
                },
            ) => {
                self.finish_file(file_index, chunk_count)?;
                Ok(self.step(TransferState::Syncing))
            }
            (TransferState::Receiving, TransferEvent::Cancel) => {
                Ok(self.step(TransferState::Cancelled))
            }
            (TransferState::Receiving, TransferEvent::Reject) => {
                Ok(self.step(TransferState::Rejected))
            }
            (TransferState::Receiving, TransferEvent::Error) => {
                Ok(self.step(TransferState::Failed))
            }
            (TransferState::Receiving, TransferEvent::FileFailed { file_index }) => {
                self.mark_failed(file_index)?;
                Ok(self.step(TransferState::Failed))
            }
            // 行 17：Syncing + DataChunk / FileOffer / EmptyDirOffer / TransferReq → 不变，
            // InvalidTransition（先于任何字段级约束检查）。
            (
                TransferState::Syncing,
                TransferEvent::DataChunk(_)
                | TransferEvent::FileOffer { .. }
                | TransferEvent::EmptyDirOffer { .. }
                | TransferEvent::TransferReq { .. },
            ) => Err(self.invalid(event.name())),
            // 行 12–16：Syncing。
            (
                TransferState::Syncing,
                TransferEvent::FileVerifyAck {
                    file_index,
                    verified: true,
                },
            ) => {
                self.mark_saved(file_index)?;
                self.done_seen = false;
                Ok(self.step(TransferState::Accepted))
            }
            (
                TransferState::Syncing,
                TransferEvent::FileVerifyAck {
                    verified: false, ..
                },
            ) => Ok(self.step(TransferState::Failed)),
            (TransferState::Syncing, TransferEvent::FileFailed { file_index }) => {
                self.mark_failed(file_index)?;
                Ok(self.step(TransferState::Failed))
            }
            (TransferState::Syncing, TransferEvent::TransferDone) => {
                self.require_all_saved()?;
                self.done_seen = true;
                Ok(self.step(TransferState::Syncing))
            }
            (TransferState::Syncing, TransferEvent::TransferDoneAck { ok }) => {
                if !self.done_seen {
                    return Err(self.invalid(event.name()));
                }
                self.require_all_saved()?;
                // `ok=false` 的 TransferDoneAck 不得假报「对端已保存」。
                Ok(self.step(if ok {
                    TransferState::PeerSaved
                } else {
                    TransferState::Failed
                }))
            }
            (TransferState::Syncing, TransferEvent::Cancel) => {
                Ok(self.step(TransferState::Cancelled))
            }
            (TransferState::Syncing, TransferEvent::Reject) => {
                Ok(self.step(TransferState::Rejected))
            }
            (TransferState::Syncing, TransferEvent::Error) => Ok(self.step(TransferState::Failed)),
            // 行 19：Accepted / Receiving / Syncing + Interrupt → Interrupted（保留已保存条目）。
            (
                TransferState::Accepted | TransferState::Receiving | TransferState::Syncing,
                TransferEvent::Interrupt,
            ) => {
                if let Some(pos) = self.current
                    && self.entries[pos].status == EntryStatus::InFlight
                {
                    self.entries[pos].status = EntryStatus::Pending;
                }
                self.current = None;
                self.assembler = None;
                self.done_seen = false;
                Ok(self.step(TransferState::Interrupted))
            }
            // 行 20：Interrupted + TransferReq（同 sid + 更高 tg）→ 校验完整 `manifest_id` 与条目
            // 完全一致则 Accepted（保留 Saved）；任何篡改（含 is_directory/root_name/rel_path）→ Rejected。
            (TransferState::Interrupted, TransferEvent::TransferReq { manifest }) => match manifest
            {
                Some(core)
                    if core.validate().is_ok()
                        && self.manifest_id.is_some()
                        && core.manifest_id().ok() == self.manifest_id
                        && entries_match_manifest(&self.entries, core) =>
                {
                    self.current = None;
                    self.assembler = None;
                    self.done_seen = false;
                    Ok(self.step(TransferState::Accepted))
                }
                _ => Ok(self.step(TransferState::Rejected)),
            },
            (TransferState::Interrupted, TransferEvent::Cancel) => {
                Ok(self.step(TransferState::Cancelled))
            }
            (TransferState::Interrupted, TransferEvent::Reject) => {
                Ok(self.step(TransferState::Rejected))
            }
            (TransferState::Interrupted, TransferEvent::Error) => {
                Ok(self.step(TransferState::Failed))
            }
            (TransferState::Interrupted, TransferEvent::FileFailed { file_index }) => {
                self.mark_failed(file_index)?;
                Ok(self.step(TransferState::Failed))
            }
            // 其余未列组合：不变，InvalidTransition。
            _ => Err(self.invalid(event.name())),
        }
    }

    /// 把一个控制帧映射为事件并输入。
    ///
    /// 连接级帧（`Hello`/`Session*`/`Pair*`/`Disco*`/`Coord`/`Dcutr`/`Relay*`）不属传输状态机：状态不变。
    /// 聊天帧不入传输状态机，仅经过连接级 `DEC-016` 守卫。
    pub fn apply_frame(&mut self, frame: &ControlFrame) -> Result<Applied, ProtoError> {
        if self.state.is_terminal() {
            self.dropped_terminal_frames += 1;
            return Err(ProtoError::TerminalSession);
        }
        match frame {
            ControlFrame::ChatMsg(_) | ControlFrame::ChatAck(_) => {
                self.chat_guard.check_frame(frame.msg_type(), None)?;
                Ok(self.unchanged())
            }
            ControlFrame::Hello(_)
            | ControlFrame::DiscoPing(_)
            | ControlFrame::DiscoPong(_)
            | ControlFrame::PairReq(_)
            | ControlFrame::PairRsp(_)
            | ControlFrame::SessionOpen(_)
            | ControlFrame::SessionAccept(_)
            | ControlFrame::Coord(_)
            | ControlFrame::Dcutr(_)
            | ControlFrame::RelayInvite(_)
            | ControlFrame::RelayJoin(_)
            | ControlFrame::RelayReady(_) => Ok(self.unchanged()),
            ControlFrame::TransferReq(req) => {
                let core = req.core();
                self.apply(TransferEvent::TransferReq {
                    manifest: Some(&core),
                })
            }
            ControlFrame::TransferRsp(rsp) => self.apply(TransferEvent::TransferRsp {
                accepted: rsp.accepted,
            }),
            ControlFrame::FileOffer(f) => self.apply(TransferEvent::FileOffer {
                file_index: f.file_index,
            }),
            ControlFrame::EmptyDirOffer(d) => self.apply(TransferEvent::EmptyDirOffer {
                file_index: d.file_index,
            }),
            ControlFrame::FileEnd(e) => self.apply(TransferEvent::FileEnd {
                file_index: e.file_index,
                chunk_count: e.chunk_count,
            }),
            ControlFrame::FileVerifyAck(a) => self.apply(TransferEvent::FileVerifyAck {
                file_index: a.file_index,
                verified: a.verified,
            }),
            ControlFrame::FileFailed(f) => self.apply(TransferEvent::FileFailed {
                file_index: f.file_index,
            }),
            ControlFrame::TransferDone(_) => self.apply(TransferEvent::TransferDone),
            ControlFrame::TransferDoneAck(a) => {
                self.apply(TransferEvent::TransferDoneAck { ok: a.ok })
            }
            ControlFrame::Cancel(_) => self.apply(TransferEvent::Cancel),
            ControlFrame::Reject(_) => self.apply(TransferEvent::Reject),
            ControlFrame::Error(_) => self.apply(TransferEvent::Error),
        }
    }

    fn unchanged(&self) -> Applied {
        Applied {
            from: self.state,
            to: self.state,
            chunk_plaintext: None,
        }
    }

    /// 写入次态；进入终态时把在传条目标记为 `failed`（已发布条目保留，绝不回滚）。
    fn step(&mut self, to: TransferState) -> Applied {
        let from = self.state;
        if to.is_terminal()
            && let Some(pos) = self.current
            && self.entries[pos].status == EntryStatus::InFlight
        {
            self.entries[pos].status = EntryStatus::Failed;
        }
        self.state = to;
        Applied {
            from,
            to,
            chunk_plaintext: None,
        }
    }

    fn invalid(&mut self, event: &'static str) -> ProtoError {
        self.invalid_transitions += 1;
        ProtoError::InvalidTransition {
            from: self.state,
            event,
        }
    }

    /// 行 4/5 的约束：`file_index` 须在清单内（种类相符）且未处理。
    fn begin_entry(&mut self, index: u32, kind: EntryKind) -> Result<(), ProtoError> {
        let pos = self
            .entries
            .iter()
            .position(|e| e.index == index && e.kind == kind && e.status == EntryStatus::Pending)
            .ok_or_else(|| ProtoError::violation("entry_not_offerable"))?;
        let entry = &self.entries[pos];
        let assembler = match kind {
            EntryKind::File => Some(ChunkAssembler::new(index, entry.size, entry.chunk_size)?),
            EntryKind::Dir => None,
        };
        self.entries[pos].status = EntryStatus::InFlight;
        self.current = Some(pos);
        self.assembler = assembler;
        Ok(())
    }

    /// 行 9 的约束：`FileEnd` 对应在传文件，`chunk_count == ceil(size / chunk_size)`，
    /// 零字节文件可无 `DataChunk`，否则须已见 `LAST_CHUNK`；整文件 `blake3_root` 核对。
    fn finish_file(&mut self, file_index: u32, declared_chunks: u32) -> Result<(), ProtoError> {
        let pos = self
            .current
            .ok_or_else(|| ProtoError::violation("no_entry_in_flight"))?;
        let entry = &self.entries[pos];
        if entry.index != file_index || entry.kind != EntryKind::File {
            return Err(ProtoError::violation("file_end_index"));
        }
        if chunk_count(entry.size, entry.chunk_size)? != declared_chunks {
            return Err(ProtoError::violation("file_end_chunk_count"));
        }
        let assembler = self
            .assembler
            .as_ref()
            .ok_or_else(|| ProtoError::violation("no_entry_in_flight"))?;
        if entry.size == 0 {
            if assembler.chunks() != 0 {
                return Err(ProtoError::violation("file_end_after_chunks"));
            }
        } else if !assembler.is_complete() {
            return Err(ProtoError::violation("file_end_before_last_chunk"));
        }
        if entry.blake3_root != assembler.root() {
            return Err(ProtoError::DigestMismatch);
        }
        self.assembler = None;
        Ok(())
    }

    /// 行 12 的约束：`FileVerifyAck` 对应在传条目；该条目标记 `saved`。
    fn mark_saved(&mut self, file_index: u32) -> Result<(), ProtoError> {
        let pos = self
            .current
            .ok_or_else(|| ProtoError::violation("no_entry_in_flight"))?;
        if self.entries[pos].index != file_index {
            return Err(ProtoError::violation("file_verify_ack_index"));
        }
        self.entries[pos].status = EntryStatus::Saved;
        self.current = None;
        Ok(())
    }

    fn mark_failed(&mut self, file_index: u32) -> Result<(), ProtoError> {
        let pos = self
            .entries
            .iter()
            .position(|e| e.index == file_index)
            .ok_or_else(|| ProtoError::violation("unknown_file_index"))?;
        if self.entries[pos].status != EntryStatus::Saved {
            self.entries[pos].status = EntryStatus::Failed;
            if self.current == Some(pos) {
                self.current = None;
                self.assembler = None;
            }
        }
        Ok(())
    }

    /// `TransferDone` 仅当全部条目均收到 `FileVerifyAck(verified=true)` 后才合法。
    fn require_all_saved(&self) -> Result<(), ProtoError> {
        if self.entries.iter().any(|e| e.status != EntryStatus::Saved) {
            return Err(ProtoError::violation("transfer_done_before_all_saved"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn core(files: u32, dirs: u32) -> ManifestCore {
        ManifestCore {
            is_directory: true,
            root_name: "root".into(),
            empty_dirs: (0..dirs)
                .map(|i| crate::manifest::ManifestDir {
                    index: 1_000 + i,
                    rel_path: format!("d{i}"),
                })
                .collect(),
            total_files: files,
            total_bytes: 0,
            files: (0..files)
                .map(|i| crate::manifest::ManifestFile {
                    index: i,
                    rel_path: format!("f{i}"),
                    size: 0,
                    blake3_root: Hex64::from_hex(
                        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
                    )
                    .unwrap(),
                    chunk_size: 65_536,
                })
                .collect(),
        }
    }

    fn req<'a>(m: &'a ManifestCore) -> TransferEvent<'a> {
        TransferEvent::TransferReq { manifest: Some(m) }
    }

    #[test]
    fn receiving_to_transfer_done_ack_is_invalid() {
        let mut sm = TransferStateMachine::new(ChatRelayPolicy::Forbid, PathClass::Direct);
        let m = core(1, 0);
        assert_eq!(sm.apply(req(&m)).unwrap().to, TransferState::Accepted);
        assert_eq!(
            sm.apply(TransferEvent::FileOffer { file_index: 0 })
                .unwrap()
                .to,
            TransferState::Receiving
        );
        let err = sm
            .apply(TransferEvent::TransferDoneAck { ok: true })
            .unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidTransition);
        assert_eq!(sm.state(), TransferState::Receiving);
        assert_eq!(
            sm.apply(TransferEvent::FileEnd {
                file_index: 0,
                chunk_count: 0
            })
            .unwrap()
            .to,
            TransferState::Syncing
        );
        // 未置 done_seen → InvalidTransition。
        assert_eq!(
            sm.apply(TransferEvent::TransferDoneAck { ok: true })
                .unwrap_err()
                .code(),
            ErrorCode::InvalidTransition
        );
        assert_eq!(
            sm.apply(TransferEvent::FileVerifyAck {
                file_index: 0,
                verified: true
            })
            .unwrap()
            .to,
            TransferState::Accepted
        );
        assert_eq!(
            sm.apply(TransferEvent::TransferDone).unwrap().to,
            TransferState::Syncing
        );
        assert!(sm.done_seen());
        assert_eq!(
            sm.apply(TransferEvent::TransferDoneAck { ok: true })
                .unwrap()
                .to,
            TransferState::PeerSaved
        );
        assert!(sm.state().is_terminal());
        assert_eq!(
            sm.counts(),
            EntryCounts {
                saved: 1,
                failed: 0,
                incomplete: 0
            }
        );
        // 终态吸收。
        assert_eq!(
            sm.apply(TransferEvent::Cancel).unwrap_err().code(),
            ErrorCode::TerminalSession
        );
        assert_eq!(
            sm.apply(TransferEvent::TransferReq { manifest: None })
                .unwrap_err()
                .code(),
            ErrorCode::TerminalSession
        );
        assert_eq!(
            sm.on_stream_header().unwrap_err().code(),
            ErrorCode::TerminalSession
        );
        assert_eq!(sm.dropped_terminal_frames(), 3);
        assert_eq!(sm.state(), TransferState::PeerSaved);
    }

    #[test]
    fn empty_dir_offer_goes_to_syncing_then_peer_saved() {
        let mut sm = TransferStateMachine::new(ChatRelayPolicy::Forbid, PathClass::Direct);
        let m = core(0, 1);
        sm.apply(req(&m)).unwrap();
        assert_eq!(
            sm.apply(TransferEvent::EmptyDirOffer { file_index: 1_000 })
                .unwrap()
                .to,
            TransferState::Syncing
        );
        assert_eq!(
            sm.apply(TransferEvent::FileVerifyAck {
                file_index: 1_000,
                verified: true
            })
            .unwrap()
            .to,
            TransferState::Accepted
        );
        sm.apply(TransferEvent::TransferDone).unwrap();
        assert_eq!(sm.state(), TransferState::Syncing);
        assert_eq!(
            sm.apply(TransferEvent::TransferDoneAck { ok: true })
                .unwrap()
                .to,
            TransferState::PeerSaved
        );
    }

    #[test]
    fn partial_failure_keeps_saved_counts() {
        // P0-M4 口径：5 saved / 1 failed / 4 incomplete。
        let mut sm = TransferStateMachine::new(ChatRelayPolicy::Forbid, PathClass::Direct);
        let m = core(10, 0);
        sm.apply(req(&m)).unwrap();
        for i in 0..5u32 {
            sm.apply(TransferEvent::FileOffer { file_index: i })
                .unwrap();
            sm.apply(TransferEvent::FileEnd {
                file_index: i,
                chunk_count: 0,
            })
            .unwrap();
            sm.apply(TransferEvent::FileVerifyAck {
                file_index: i,
                verified: true,
            })
            .unwrap();
        }
        sm.apply(TransferEvent::FileOffer { file_index: 5 })
            .unwrap();
        assert_eq!(
            sm.apply(TransferEvent::FileFailed { file_index: 5 })
                .unwrap()
                .to,
            TransferState::Failed
        );
        assert_eq!(
            sm.counts(),
            EntryCounts {
                saved: 5,
                failed: 1,
                incomplete: 4
            }
        );
    }

    #[test]
    fn constraints_are_protocol_violations_without_state_change() {
        let mut sm = TransferStateMachine::new(ChatRelayPolicy::Forbid, PathClass::Direct);
        let m = core(1, 0);
        sm.apply(req(&m)).unwrap();
        // 清单外的 file_index。
        assert_eq!(
            sm.apply(TransferEvent::FileOffer { file_index: 9 })
                .unwrap_err()
                .code(),
            ErrorCode::ProtocolViolation
        );
        assert_eq!(sm.state(), TransferState::Accepted);
        // 空目录种类不符。
        assert_eq!(
            sm.apply(TransferEvent::EmptyDirOffer { file_index: 0 })
                .unwrap_err()
                .code(),
            ErrorCode::ProtocolViolation
        );
        // 零条目会话里 TransferDone 必须在全部 saved 之后。
        sm.apply(TransferEvent::FileOffer { file_index: 0 })
            .unwrap();
        sm.apply(TransferEvent::FileEnd {
            file_index: 0,
            chunk_count: 0,
        })
        .unwrap();
        assert_eq!(
            sm.apply(TransferEvent::TransferDone).unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        assert_eq!(sm.state(), TransferState::Syncing);
        assert_eq!(sm.protocol_violations(), 3);
    }
}
