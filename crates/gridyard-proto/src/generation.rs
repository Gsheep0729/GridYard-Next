// SPDX-License-Identifier: MIT OR Apache-2.0
//! `generation` 不可变与防复活（规格 01 §8）：四条硬拒绝不变量与两级代次登记。
//!
//! | # | 错误码 | 触发条件 | 处置 |
//! |---|---|---|---|
//! | 1 | `NonMonotonicGeneration` | 打开代次 `== 0` 或 `≤` 已见最高 | 拒绝打开并计入丢弃；被拒代次永不重试 |
//! | 2 | `StaleGeneration` | 帧或流头代次 `== 0`、小于活跃代次，或大于活跃代次且非打开帧 | 静默丢弃，`dropped_stale_frames + 1` |
//! | 3 | `TerminalSession` | 终态后到达的任何帧与新流头（任意代次） | 静默丢弃，`dropped_terminal_frames + 1`；复活计数恒为 `0` |
//! | 4 | `UnsupportedVersion` | 帧头或流头 `Ver` ≠ 协商值 | 关闭连接（见 [`crate::frame`] 与 [`crate::stream_header`]） |
//!
//! 传输会话登记表 [`SessionRegistry`] 按 `session_id` 记录最高代次与终态，并持有每个活跃会话的
//! 四阶段 ACK 状态机；`TransferReq` 命中已终态 `session_id` → `TerminalSession`（即使代次更高；
//! 复活必须换新 `session_id`）。连接级代次 `conn_gen` 由 [`ConnGenRegistry`] 校验单调。

use std::collections::HashMap;

use crate::control::{ChatRelayPolicy, ControlFrame, PathClass};
use crate::data::RawDataChunk;
use crate::error::ProtoError;
use crate::json_scalar::SessionId;
use crate::manifest::ManifestCore;
use crate::state_machine::{Applied, TransferEvent, TransferState, TransferStateMachine};

/// 连接级代次登记（每对端每进程）：应答方要求 `SessionOpen.generation` 严格大于已见最高。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnGenRegistry {
    highest_seen: u64,
}

impl ConnGenRegistry {
    /// 新建（已见最高为 `0`）。
    pub const fn new() -> Self {
        Self { highest_seen: 0 }
    }

    /// 已见最高的 `conn_gen`。
    pub const fn highest_seen(&self) -> u64 {
        self.highest_seen
    }

    /// 应答方：校验发起方提议值（不变量 #1）。`g == 0` 或 `g ≤ 已见最高` → `NonMonotonicGeneration`。
    pub fn observe_open(&mut self, proposed: u64) -> Result<(), ProtoError> {
        if proposed == 0 || proposed <= self.highest_seen {
            return Err(ProtoError::NonMonotonicGeneration {
                attempted: proposed,
                highest: self.highest_seen,
            });
        }
        self.highest_seen = proposed;
        Ok(())
    }

    /// 发起方：本进程对该对端上次成功值 `+ 1`（恒 `≥ 1`）。
    pub const fn next_proposal(&self) -> u64 {
        self.highest_seen.saturating_add(1)
    }

    /// 发起方：被拒后以 `detail + 1` 重试一次的提议值。
    pub const fn proposal_after(rejected_detail: u64) -> u64 {
        rejected_detail.saturating_add(1)
    }
}

/// 单个传输会话的登记项。
#[derive(Debug, Default)]
struct SessionEntry {
    highest_generation: u64,
    active_generation: Option<u64>,
    machine: Option<TransferStateMachine>,
}

/// 传输会话登记表：按 `session_id` 记录最高代次、活跃代次与终态，并持有状态机。
///
/// 经登记表驱动时，§8 闸门先于状态机执行：被丢弃的帧不会进入状态机，因此两层的计数互不重复。
#[derive(Debug, Default)]
pub struct SessionRegistry {
    sessions: HashMap<SessionId, SessionEntry>,
    dropped_stale_frames: u64,
    dropped_terminal_frames: u64,
    rejected_non_monotonic_opens: u64,
    revived_sessions: u64,
}

impl SessionRegistry {
    /// 新建空登记表。
    pub fn new() -> Self {
        Self::default()
    }

    /// 已登记的 `session_id` 个数。
    pub fn len(&self) -> usize {
        self.sessions.len()
    }

    /// 是否为空。
    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    /// 已静默丢弃的陈旧代次帧/流头数（不变量 #2 与 #1 的「计入丢弃」）。
    pub const fn dropped_stale_frames(&self) -> u64 {
        self.dropped_stale_frames
    }

    /// 终态后静默丢弃的帧/流头数（不变量 #3）。
    pub const fn dropped_terminal_frames(&self) -> u64 {
        self.dropped_terminal_frames
    }

    /// 被 `NonMonotonicGeneration` 拒绝的打开次数。
    pub const fn rejected_non_monotonic_opens(&self) -> u64 {
        self.rejected_non_monotonic_opens
    }

    /// 复活次数：恒为 `0`（登记表不提供任何把终态会话变回非终态的路径）。
    pub const fn revived_sessions(&self) -> u64 {
        self.revived_sessions
    }

    /// 会话当前状态（未打开为 `None`）。
    pub fn state(&self, session_id: &SessionId) -> Option<TransferState> {
        self.sessions
            .get(session_id)
            .and_then(|e| e.machine.as_ref())
            .map(TransferStateMachine::state)
    }

    /// 会话是否已终态。
    pub fn is_terminal(&self, session_id: &SessionId) -> bool {
        self.state(session_id)
            .is_some_and(TransferState::is_terminal)
    }

    /// 会话已见最高代次。
    pub fn highest_generation(&self, session_id: &SessionId) -> Option<u64> {
        self.sessions.get(session_id).map(|e| e.highest_generation)
    }

    /// 会话当前活跃代次（未打开或已终态为 `None`）。
    pub fn active_generation(&self, session_id: &SessionId) -> Option<u64> {
        self.sessions
            .get(session_id)
            .filter(|e| e.machine.as_ref().is_some_and(|m| !m.state().is_terminal()))
            .and_then(|e| e.active_generation)
    }

    /// 借用会话状态机。
    pub fn machine(&self, session_id: &SessionId) -> Option<&TransferStateMachine> {
        self.sessions
            .get(session_id)
            .and_then(|e| e.machine.as_ref())
    }

    /// 可变借用会话状态机。
    pub fn machine_mut(&mut self, session_id: &SessionId) -> Option<&mut TransferStateMachine> {
        self.sessions
            .get_mut(session_id)
            .and_then(|e| e.machine.as_mut())
    }

    /// 不变量 #1 / #3 + §9 行 1：处理 `TransferReq`（打开或重开传输会话）。
    ///
    /// - `session_id` 已终态 → `TerminalSession`（即使代次更高；复活必须换新 `session_id`）；
    /// - `generation == 0` 或 `≤ 已见最高` → `NonMonotonicGeneration`（计入丢弃，被拒代次永不重试）；
    /// - `manifest` 为 `None`（清单校验失败）→ 状态机走 `Rejected`。
    pub fn open_transfer(
        &mut self,
        session_id: &SessionId,
        generation: u64,
        manifest: Option<&ManifestCore>,
    ) -> Result<Applied, ProtoError> {
        if session_id.is_zero() {
            return Err(ProtoError::violation("zero_session_id"));
        }
        if let Some(entry) = self.sessions.get_mut(session_id) {
            if entry
                .machine
                .as_ref()
                .is_some_and(|m| m.state().is_terminal())
            {
                self.dropped_terminal_frames += 1;
                return Err(ProtoError::TerminalSession);
            }
            if generation == 0 || generation <= entry.highest_generation {
                self.dropped_stale_frames += 1;
                self.rejected_non_monotonic_opens += 1;
                return Err(ProtoError::NonMonotonicGeneration {
                    attempted: generation,
                    highest: entry.highest_generation,
                });
            }
            if let Some(existing) = entry.machine.as_mut() {
                if existing.state() != TransferState::Interrupted {
                    // 在途会话不允许以更高代次重建状态机：状态机本身返回
                    // `InvalidTransition`，同时保留原代次、状态与已保存条目。
                    return existing.apply(TransferEvent::TransferReq { manifest });
                }
                entry.highest_generation = generation;
                entry.active_generation = Some(generation);
                let applied = existing.apply(TransferEvent::TransferReq { manifest })?;
                if applied.to.is_terminal() {
                    entry.active_generation = None;
                }
                return Ok(applied);
            }
            entry.highest_generation = generation;
            entry.active_generation = Some(generation);
            entry.machine = Some(Self::new_machine());
        } else {
            if generation == 0 {
                self.dropped_stale_frames += 1;
                self.rejected_non_monotonic_opens += 1;
                return Err(ProtoError::NonMonotonicGeneration {
                    attempted: 0,
                    highest: 0,
                });
            }
            let entry = SessionEntry {
                highest_generation: generation,
                active_generation: Some(generation),
                machine: Some(Self::new_machine()),
            };
            self.sessions.insert(*session_id, entry);
        }
        let applied = self
            .machine_mut(session_id)
            .ok_or_else(|| ProtoError::violation("session_machine_missing"))?
            .apply(TransferEvent::TransferReq { manifest })?;
        if applied.to.is_terminal()
            && let Some(entry) = self.sessions.get_mut(session_id)
        {
            entry.active_generation = None;
        }
        Ok(applied)
    }

    fn new_machine() -> TransferStateMachine {
        // 登记表路径只承载传输会话帧；连接级 DEC-016 守卫由调用方的 RelayChatGuard 执行。
        TransferStateMachine::new(ChatRelayPolicy::Forbid, PathClass::Direct)
    }

    /// 不变量 #2 / #3：传输会话的帧或 `FileData` 流头闸门（非打开帧）。
    ///
    /// 会话未打开、代次为 `0`、小于或大于活跃代次 → `StaleGeneration`；已终态 → `TerminalSession`。
    pub fn check(&mut self, session_id: &SessionId, generation: u64) -> Result<(), ProtoError> {
        let entry = self.sessions.get(session_id).ok_or_else(|| {
            self.dropped_stale_frames += 1;
            ProtoError::StaleGeneration {
                frame_generation: generation,
                active_generation: 0,
            }
        })?;
        if entry
            .machine
            .as_ref()
            .is_some_and(|m| m.state().is_terminal())
        {
            self.dropped_terminal_frames += 1;
            return Err(ProtoError::TerminalSession);
        }
        match entry.active_generation {
            Some(active) if generation == active => Ok(()),
            Some(active) => {
                self.dropped_stale_frames += 1;
                Err(ProtoError::StaleGeneration {
                    frame_generation: generation,
                    active_generation: active,
                })
            }
            None => {
                self.dropped_stale_frames += 1;
                Err(ProtoError::StaleGeneration {
                    frame_generation: generation,
                    active_generation: 0,
                })
            }
        }
    }

    /// 先过 §8 闸门，再把传输会话事件输入该会话的状态机。
    pub fn ingest(
        &mut self,
        session_id: &SessionId,
        generation: u64,
        event: TransferEvent<'_>,
    ) -> Result<Applied, ProtoError> {
        self.check(session_id, generation)?;
        self.machine_mut(session_id)
            .ok_or_else(|| ProtoError::violation("session_machine_missing"))?
            .apply(event)
    }

    /// §9 行 19（`DEC-022` / `F1`）：将活跃会话置为可续传非硬终态 `Interrupted`。
    ///
    /// 清空 `active_generation`，使断线前连接的迟到帧按 `StaleGeneration` 丢弃，直至以严格更高
    /// `transfer_generation` 的 `TransferReq` 续传重开（保留已 `saved` 条目）。
    pub fn interrupt(
        &mut self,
        session_id: &SessionId,
        generation: u64,
    ) -> Result<Applied, ProtoError> {
        self.check(session_id, generation)?;
        let entry = self
            .sessions
            .get_mut(session_id)
            .ok_or_else(|| ProtoError::violation("session_machine_missing"))?;
        let machine = entry
            .machine
            .as_mut()
            .ok_or_else(|| ProtoError::violation("session_machine_missing"))?;
        let applied = machine.apply(TransferEvent::Interrupt)?;
        entry.active_generation = None;
        Ok(applied)
    }

    /// 先过 §8 闸门，再装配一块 `DataChunk`（`FileData` 流）。
    pub fn ingest_chunk(
        &mut self,
        session_id: &SessionId,
        generation: u64,
        chunk: &RawDataChunk<'_>,
    ) -> Result<Applied, ProtoError> {
        self.ingest(session_id, generation, TransferEvent::DataChunk(chunk))
    }

    /// 已解码控制帧的统一入口：按帧类型分派到 [`Self::open_transfer`] 或 [`Self::ingest`]。
    ///
    /// 返回 `None` 表示该帧为连接级帧（不属任何传输会话）。`TransferReq` 的清单校验失败时，
    /// 仍以更高代次打开会话并令状态机走 `Rejected`。
    pub fn ingest_control_frame(
        &mut self,
        frame: &ControlFrame,
    ) -> Result<Option<Applied>, ProtoError> {
        let Some((session_id, generation)) = frame.transfer_binding() else {
            return Ok(None);
        };
        if let ControlFrame::TransferReq(req) = frame {
            let manifest = req.validate_manifest().ok().map(|()| req.core());
            return self
                .open_transfer(&session_id, generation, manifest.as_ref())
                .map(Some);
        }
        self.ingest(&session_id, generation, event_of(frame)?)
            .map(Some)
    }
}

/// 把传输会话级控制帧映射为状态机事件（不含 `TransferReq`，其由 `open_transfer` 处理）。
///
/// 非传输会话帧返回 `ProtocolViolation`（调用方已保证帧携带 `(session_id, transfer_generation)`，
/// 因此正常情况下不可达；fail-closed 而不是猜测语义）。
fn event_of(frame: &ControlFrame) -> Result<TransferEvent<'static>, ProtoError> {
    let event = match frame {
        ControlFrame::TransferRsp(r) => TransferEvent::TransferRsp {
            accepted: r.accepted,
        },
        ControlFrame::FileOffer(f) => TransferEvent::FileOffer {
            file_index: f.file_index,
        },
        ControlFrame::EmptyDirOffer(d) => TransferEvent::EmptyDirOffer {
            file_index: d.file_index,
        },
        ControlFrame::FileEnd(e) => TransferEvent::FileEnd {
            file_index: e.file_index,
            chunk_count: e.chunk_count,
        },
        ControlFrame::FileVerifyAck(a) => TransferEvent::FileVerifyAck {
            file_index: a.file_index,
            verified: a.verified,
        },
        ControlFrame::FileFailed(f) => TransferEvent::FileFailed {
            file_index: f.file_index,
        },
        ControlFrame::TransferDone(_) => TransferEvent::TransferDone,
        ControlFrame::TransferDoneAck(a) => TransferEvent::TransferDoneAck { ok: a.ok },
        ControlFrame::Cancel(_) => TransferEvent::Cancel,
        ControlFrame::Reject(_) => TransferEvent::Reject,
        ControlFrame::Error(_) => TransferEvent::Error,
        _ => return Err(ProtoError::violation("frame_not_a_transfer_event")),
    };
    Ok(event)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sid(n: u8) -> SessionId {
        let mut b = [0u8; 16];
        b[15] = n;
        SessionId::from_bytes(b)
    }

    fn manifest(n: u32) -> ManifestCore {
        ManifestCore {
            is_directory: false,
            root_name: "r".into(),
            empty_dirs: vec![],
            total_files: n,
            total_bytes: 0,
            files: (0..n)
                .map(|i| crate::manifest::ManifestFile {
                    index: i,
                    rel_path: format!("f{i}"),
                    size: 0,
                    blake3_root: crate::json_scalar::Hex64::from_hex(
                        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
                    )
                    .unwrap(),
                    chunk_size: 65_536,
                })
                .collect(),
        }
    }

    #[test]
    fn conn_gen_monotonic() {
        use crate::error_code::ErrorCode;
        let mut reg = ConnGenRegistry::new();
        assert_eq!(reg.next_proposal(), 1);
        assert_eq!(
            reg.observe_open(0).unwrap_err().code(),
            ErrorCode::NonMonotonicGeneration
        );
        reg.observe_open(5).unwrap();
        assert_eq!(reg.highest_seen(), 5);
        assert_eq!(
            reg.observe_open(5).unwrap_err().code(),
            ErrorCode::NonMonotonicGeneration
        );
        assert_eq!(
            reg.observe_open(4).unwrap_err().code(),
            ErrorCode::NonMonotonicGeneration
        );
        reg.observe_open(6).unwrap();
        assert_eq!(reg.next_proposal(), 7);
        assert_eq!(ConnGenRegistry::proposal_after(6), 7);
    }

    #[test]
    fn higher_generation_cannot_rebuild_active_session() {
        use crate::error_code::ErrorCode;

        let mut reg = SessionRegistry::new();
        let session_id = sid(9);
        let manifest = manifest(2);
        reg.open_transfer(&session_id, 1, Some(&manifest)).unwrap();
        reg.ingest(&session_id, 1, TransferEvent::FileOffer { file_index: 0 })
            .unwrap();
        reg.ingest(
            &session_id,
            1,
            TransferEvent::FileEnd {
                file_index: 0,
                chunk_count: 0,
            },
        )
        .unwrap();
        reg.ingest(
            &session_id,
            1,
            TransferEvent::FileVerifyAck {
                file_index: 0,
                verified: true,
            },
        )
        .unwrap();

        let error = reg
            .open_transfer(&session_id, 2, Some(&manifest))
            .unwrap_err();
        assert_eq!(error.code(), ErrorCode::InvalidTransition);
        assert_eq!(reg.state(&session_id), Some(TransferState::Accepted));
        assert_eq!(reg.active_generation(&session_id), Some(1));
        assert_eq!(reg.highest_generation(&session_id), Some(1));
        assert_eq!(
            reg.machine(&session_id).unwrap().counts(),
            crate::state_machine::EntryCounts {
                saved: 1,
                failed: 0,
                incomplete: 1,
            }
        );
    }

    #[test]
    fn higher_generation_rejects_receiving_and_syncing_without_mutation() {
        use crate::error_code::ErrorCode;
        use crate::state_machine::EntryCounts;

        for (session_id, state_after_offer) in [
            (sid(10), TransferState::Receiving),
            (sid(11), TransferState::Syncing),
        ] {
            let mut reg = SessionRegistry::new();
            let original = manifest(2);
            let mut changed = original.clone();
            changed.root_name = "changed".into();

            reg.open_transfer(&session_id, 1, Some(&original)).unwrap();
            for event in [
                TransferEvent::FileOffer { file_index: 0 },
                TransferEvent::FileEnd {
                    file_index: 0,
                    chunk_count: 0,
                },
                TransferEvent::FileVerifyAck {
                    file_index: 0,
                    verified: true,
                },
            ] {
                reg.ingest(&session_id, 1, event).unwrap();
            }
            reg.ingest(&session_id, 1, TransferEvent::FileOffer { file_index: 1 })
                .unwrap();
            if state_after_offer == TransferState::Syncing {
                reg.ingest(
                    &session_id,
                    1,
                    TransferEvent::FileEnd {
                        file_index: 1,
                        chunk_count: 0,
                    },
                )
                .unwrap();
            }

            let counts = reg.machine(&session_id).unwrap().counts();
            assert_eq!(
                counts,
                EntryCounts {
                    saved: 1,
                    failed: 0,
                    incomplete: 1,
                }
            );
            let error = reg
                .open_transfer(&session_id, 2, Some(&changed))
                .unwrap_err();
            assert_eq!(error.code(), ErrorCode::InvalidTransition);
            assert_eq!(reg.state(&session_id), Some(state_after_offer));
            assert_eq!(reg.highest_generation(&session_id), Some(1));
            assert_eq!(reg.active_generation(&session_id), Some(1));
            assert_eq!(reg.machine(&session_id).unwrap().counts(), counts);
        }
    }

    #[test]
    fn generation_invariants() {
        use crate::error_code::ErrorCode;
        let mut reg = SessionRegistry::new();
        let m = manifest(1);
        let sid = sid(1);
        // 零代次打开 → NonMonotonicGeneration。
        assert_eq!(
            reg.open_transfer(&sid, 0, Some(&m)).unwrap_err().code(),
            ErrorCode::NonMonotonicGeneration
        );
        // 未打开的会话：任何帧 → StaleGeneration。
        assert_eq!(
            reg.check(&sid, 1).unwrap_err().code(),
            ErrorCode::StaleGeneration
        );
        assert_eq!(
            reg.open_transfer(&sid, 2, Some(&m)).unwrap().to,
            TransferState::Accepted
        );
        assert_eq!(reg.active_generation(&sid), Some(2));
        // 旧代次 / 零代次 / 超前代次 → StaleGeneration。
        assert_eq!(
            reg.check(&sid, 1).unwrap_err().code(),
            ErrorCode::StaleGeneration
        );
        assert_eq!(
            reg.check(&sid, 0).unwrap_err().code(),
            ErrorCode::StaleGeneration
        );
        assert_eq!(
            reg.check(&sid, 3).unwrap_err().code(),
            ErrorCode::StaleGeneration
        );
        assert_eq!(reg.check(&sid, 2), Ok(()));
        // 非单调重开 → NonMonotonicGeneration。
        assert_eq!(
            reg.open_transfer(&sid, 2, Some(&m)).unwrap_err().code(),
            ErrorCode::NonMonotonicGeneration
        );
        // 在途会话不允许以更高代次重建；必须先进入 Interrupted。
        assert_eq!(
            reg.open_transfer(&sid, 3, Some(&m)).unwrap_err().code(),
            ErrorCode::InvalidTransition
        );
        assert_eq!(reg.highest_generation(&sid), Some(2));
        assert_eq!(reg.active_generation(&sid), Some(2));
        reg.interrupt(&sid, 2).unwrap();
        assert_eq!(
            reg.open_transfer(&sid, 3, Some(&m)).unwrap().to,
            TransferState::Accepted
        );
        assert_eq!(reg.dropped_stale_frames(), 6);
        assert_eq!(reg.rejected_non_monotonic_opens(), 2);
        // 终态后：任意代次的帧 → TerminalSession；更高代次重开也拒绝（禁止复活）。
        reg.ingest(&sid, 3, TransferEvent::Cancel).unwrap();
        assert_eq!(reg.state(&sid), Some(TransferState::Cancelled));
        assert_eq!(reg.active_generation(&sid), None);
        assert_eq!(
            reg.check(&sid, 3).unwrap_err().code(),
            ErrorCode::TerminalSession
        );
        assert_eq!(
            reg.check(&sid, 9).unwrap_err().code(),
            ErrorCode::TerminalSession
        );
        assert_eq!(
            reg.open_transfer(&sid, 4, Some(&m)).unwrap_err().code(),
            ErrorCode::TerminalSession
        );
        assert_eq!(reg.dropped_terminal_frames(), 3);
        assert_eq!(reg.state(&sid), Some(TransferState::Cancelled));
        assert_eq!(reg.highest_generation(&sid), Some(3));
        assert_eq!(reg.revived_sessions(), 0);
    }
}
