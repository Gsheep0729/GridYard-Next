// SPDX-License-Identifier: MIT OR Apache-2.0
//! 传输台账：把传输层的进度 / 状态流折叠为可落库的历史行与脱敏事件（`03` §1 事务边界、§3.2，`01` §9–§10）。
//!
//! - **成功才落库**（`DEC-008`）：只有到达硬终态 `PeerSaved` / `Cancelled` / `Rejected` / `Failed` 才产出
//!   历史行；可续传的 `Interrupted` 是在途状态，**不归档**。
//! - **三段计数逐条一致**：`saved / failed / incomplete` 来自传输层状态机，`transfer_items.item_state`
//!   逐条与之吻合（失败条目 = 进入 `Failed` 时在传的那个条目，其余未保存条目为 `incomplete`）。
//! - **绝不整批回滚**：已发布条目在台账里保持 `saved`，失败只影响当前条目。
//! - 同一 `session_id` 只归档一次；续传以更高代次重开后仍只产出一份终态行。

use std::collections::BTreeMap;
use std::sync::Arc;

use gridyard_net::NetError;
use gridyard_net::api::TransferUpdate;
use gridyard_proto::control::{LinkTier, TransferReq};
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::{Hex64, SessionId};
use gridyard_proto::state_machine::{EntryCounts, TransferState};
use gridyard_storage::{
    ItemState, SessionDirection, TerminalState, TransferItem, TransferSession, TransportTier,
};

use crate::error::CoreError;

/// 单个传输会话在组合根内的台账。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRecord {
    /// 会话标识。
    pub session_id: SessionId,
    /// 对端标识（`Web` 接收无对端）。
    pub peer_id: Option<Hex64>,
    /// 对端公钥。
    pub peer_pubkey: Option<Hex64>,
    /// 对端设备名。
    pub device_name: String,
    /// 方向。
    pub direction: SessionDirection,
    /// 当前传输代次。
    pub generation: u64,
    /// 已观察到可续传中断、等待更高代次 `Resumed` 回调。
    pub resume_pending: bool,
    /// 路径层级。
    pub tier: TransportTier,
    /// 首次登记时刻（Unix 纪元毫秒）。
    pub created_at_ms: u64,
    /// 清单（发送端在传输层建好清单后补入）。
    pub manifest: Option<Arc<TransferReq>>,
    /// 已无覆盖发布的条目：`file_index → 最终名`。
    pub saved: BTreeMap<u32, String>,
    /// 在传条目。
    pub current: Option<u32>,
    /// 当前状态。
    pub state: TransferState,
    /// 三段计数。
    pub counts: EntryCounts,
    /// 致命错误。
    pub error: Option<NetError>,
    /// 到达硬终态的时刻。
    pub finished_at_ms: Option<u64>,
}

/// 台账对一次更新的处置结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedgerChange {
    /// 更新已被吸收（进度 / 条目发布 / 非终态迁移）。
    Absorbed,
    /// 会话因断连进入可续传的 `Interrupted`（不归档）。
    Interrupted {
        /// 会话标识。
        session_id: SessionId,
    },
    /// 会话首次到达硬终态：产出一次归档。
    Terminal {
        /// 终态快照。
        record: Box<SessionRecord>,
    },
    /// 该会话已归档过（迟到 / 重复终态，忽略）。
    AlreadyArchived,
    /// 未知会话。
    Unknown,
}

/// 对端发起传输的台账登记参数。
#[derive(Debug, Clone)]
pub struct IncomingRegistration {
    /// 会话标识。
    pub session_id: SessionId,
    /// 对端标识。
    pub peer_id: Hex64,
    /// 对端公钥。
    pub peer_pubkey: Hex64,
    /// 对端设备名。
    pub device_name: String,
    /// 路径层级。
    pub tier: LinkTier,
    /// 传输清单。
    pub manifest: Arc<TransferReq>,
    /// 首次登记时刻（Unix 纪元毫秒）。
    pub created_at_ms: u64,
}

/// `LinkTier` → 历史库 `transport_tier`。
#[must_use]
pub const fn tier_of(tier: LinkTier) -> TransportTier {
    match tier {
        LinkTier::Tier0Direct => TransportTier::Direct,
        LinkTier::Tier1HolePunch => TransportTier::HolePunch,
        LinkTier::Tier2PeerRelay => TransportTier::PeerRelay,
        LinkTier::Tier3ServerRelay => TransportTier::ServerRelay,
    }
}

/// 硬终态 → 历史库 `terminal_state`（非硬终态为 `None`，不归档）。
#[must_use]
pub const fn terminal_state_of(state: TransferState) -> Option<TerminalState> {
    match state {
        TransferState::PeerSaved => Some(TerminalState::PeerSaved),
        TransferState::Cancelled => Some(TerminalState::Cancelled),
        TransferState::Rejected => Some(TerminalState::Rejected),
        TransferState::Failed => Some(TerminalState::Failed),
        TransferState::Idle
        | TransferState::Accepted
        | TransferState::Receiving
        | TransferState::Syncing
        | TransferState::Interrupted => None,
    }
}

/// 传输台账（组合根 Actor 独占，无锁）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TransferLedger {
    sessions: Vec<(SessionId, SessionRecord)>,
}

impl TransferLedger {
    /// 新建空台账。
    #[must_use]
    pub const fn new() -> Self {
        Self {
            sessions: Vec::new(),
        }
    }

    /// 登记本机发起的传输（清单稍后由传输层补入）。
    pub fn register_outgoing(
        &mut self,
        session_id: SessionId,
        peer_id: Hex64,
        peer_pubkey: Hex64,
        device_name: String,
        tier: LinkTier,
        created_at_ms: u64,
    ) {
        self.upsert(SessionRecord {
            session_id,
            peer_id: Some(peer_id),
            peer_pubkey: Some(peer_pubkey),
            device_name,
            direction: SessionDirection::Send,
            generation: 1,
            resume_pending: false,
            tier: tier_of(tier),
            created_at_ms,
            manifest: None,
            saved: BTreeMap::new(),
            current: None,
            state: TransferState::Accepted,
            counts: EntryCounts {
                saved: 0,
                failed: 0,
                incomplete: 0,
            },
            error: None,
            finished_at_ms: None,
        });
    }

    /// 登记对端发起的传输（受理后调用；清单随 `TransferReq` 已知）。
    pub fn register_incoming(&mut self, registration: IncomingRegistration) {
        let IncomingRegistration {
            session_id,
            peer_id,
            peer_pubkey,
            device_name,
            tier,
            manifest,
            created_at_ms,
        } = registration;
        let entries =
            u64::try_from(manifest.files.len() + manifest.empty_dirs.len()).unwrap_or(u64::MAX);
        self.upsert(SessionRecord {
            session_id,
            peer_id: Some(peer_id),
            peer_pubkey: Some(peer_pubkey),
            device_name,
            direction: SessionDirection::Recv,
            generation: manifest.transfer_generation,
            resume_pending: false,
            tier: tier_of(tier),
            created_at_ms,
            manifest: Some(manifest),
            saved: BTreeMap::new(),
            current: None,
            state: TransferState::Accepted,
            counts: EntryCounts {
                saved: 0,
                failed: 0,
                incomplete: entries,
            },
            error: None,
            finished_at_ms: None,
        });
    }

    /// 发送端清单就绪。
    pub fn set_manifest(
        &mut self,
        session_id: &SessionId,
        manifest: Arc<TransferReq>,
    ) -> Result<(), CoreError> {
        let record = self.get_mut(session_id).ok_or_else(|| {
            CoreError::new(ErrorCode::ProtocolViolation, "manifest for unknown session")
        })?;
        record.counts.incomplete =
            u64::try_from(manifest.files.len() + manifest.empty_dirs.len()).unwrap_or(u64::MAX);
        record.manifest = Some(manifest);
        Ok(())
    }

    /// 吸收一次传输更新；首次到达硬终态时返回 [`LedgerChange::Terminal`]。
    pub fn on_update(&mut self, update: &TransferUpdate, now_ms: u64) -> LedgerChange {
        let session_id = match update {
            TransferUpdate::StateChanged { session_id, .. }
            | TransferUpdate::Progress { session_id, .. }
            | TransferUpdate::Resumed { session_id, .. }
            | TransferUpdate::ItemSaved { session_id, .. } => *session_id,
        };
        let Some(record) = self.get_mut(&session_id) else {
            return LedgerChange::Unknown;
        };
        // A hard terminal is absorbing: no late progress, item, state, or resume callback may
        // mutate its archived snapshot or reopen it at a higher generation.
        if record.finished_at_ms.is_some() {
            return LedgerChange::AlreadyArchived;
        }
        match update {
            TransferUpdate::Progress { file_index, .. } => {
                record.current = Some(*file_index);
                LedgerChange::Absorbed
            }
            TransferUpdate::ItemSaved {
                file_index,
                final_name,
                ..
            } => {
                record.saved.insert(*file_index, final_name.clone());
                LedgerChange::Absorbed
            }
            TransferUpdate::Resumed {
                transfer_generation,
                ..
            } => {
                // Session-state callbacks can report the resumed generation as Accepted before
                // the sender emits its resume-offset notification. The Interrupted marker is
                // retained across that open callback; a higher generation is accepted only while
                // that marker is pending. Terminal sessions were filtered above.
                if record.resume_pending && *transfer_generation > record.generation {
                    record.generation = *transfer_generation;
                    record.state = TransferState::Accepted;
                    record.resume_pending = false;
                    record.error = None;
                }
                LedgerChange::Absorbed
            }
            TransferUpdate::StateChanged {
                state,
                counts,
                error,
                ..
            } => {
                record.state = *state;
                record.counts = *counts;
                record.error = error.clone();
                if *state == TransferState::Interrupted {
                    record.resume_pending = true;
                }
                match terminal_state_of(*state) {
                    Some(_) => {
                        record.finished_at_ms = Some(now_ms);
                        LedgerChange::Terminal {
                            record: Box::new(record.clone()),
                        }
                    }
                    None if *state == TransferState::Interrupted => {
                        LedgerChange::Interrupted { session_id }
                    }
                    None => LedgerChange::Absorbed,
                }
            }
        }
    }

    /// 归档完成后移除会话。
    pub fn remove(&mut self, session_id: &SessionId) -> Option<SessionRecord> {
        let index = self.sessions.iter().position(|(id, _)| id == session_id)?;
        Some(self.sessions.swap_remove(index).1)
    }

    /// 读取会话台账。
    #[must_use]
    pub fn get(&self, session_id: &SessionId) -> Option<&SessionRecord> {
        self.sessions
            .iter()
            .find(|(id, _)| id == session_id)
            .map(|(_, record)| record)
    }

    /// 续传：以更高代次重开。
    pub fn resume(&mut self, session_id: &SessionId, generation: u64) -> Result<(), CoreError> {
        let record = self.get_mut(session_id).ok_or_else(|| {
            CoreError::new(ErrorCode::ProtocolViolation, "resume for unknown session")
        })?;
        if record.finished_at_ms.is_some() || generation <= record.generation {
            return Err(CoreError::new(
                ErrorCode::NonMonotonicGeneration,
                "resume on an archived session or with a non-monotonic generation",
            ));
        }
        if record.state != TransferState::Interrupted {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "resume requires an interrupted session",
            ));
        }
        record.generation = generation;
        record.state = TransferState::Accepted;
        record.resume_pending = false;
        Ok(())
    }

    /// 当前在途（未归档）的会话快照。
    #[must_use]
    pub fn active(&self) -> Vec<&SessionRecord> {
        self.sessions
            .iter()
            .filter(|(_, record)| record.finished_at_ms.is_none())
            .map(|(_, record)| record)
            .collect()
    }

    fn get_mut(&mut self, session_id: &SessionId) -> Option<&mut SessionRecord> {
        self.sessions
            .iter_mut()
            .find(|(id, _)| id == session_id)
            .map(|(_, record)| record)
    }

    fn upsert(&mut self, record: SessionRecord) {
        match self.get_mut(&record.session_id) {
            Some(existing) => *existing = record,
            None => self.sessions.push((record.session_id, record)),
        }
    }
}

/// 把终态台账转换为历史库行（会话行 + 逐条目行），并按存储模型校验。
///
/// # Errors
///
/// 清单未知或行不满足存储模型约束时返回 [`CoreError`]。
pub fn rows(record: &SessionRecord) -> Result<(TransferSession, Vec<TransferItem>), CoreError> {
    let manifest = record.manifest.as_deref().ok_or_else(|| {
        CoreError::new(
            ErrorCode::ProtocolViolation,
            "archived session lacks a manifest",
        )
    })?;
    let terminal_state = terminal_state_of(record.state).ok_or_else(|| {
        CoreError::new(
            ErrorCode::ProtocolViolation,
            "non-terminal session cannot be archived",
        )
    })?;
    let session_id = record.session_id.to_hex_string();
    let session = TransferSession {
        session_id: session_id.clone(),
        peer_id: record.peer_id.as_ref().map(Hex64::to_hex_string),
        direction: record.direction,
        generation: record.generation,
        transport_tier: record.tier,
        terminal_state,
        total_files: u64::try_from(manifest.files.len() + manifest.empty_dirs.len())
            .unwrap_or(u64::MAX),
        saved_files: record.counts.saved,
        failed_files: record.counts.failed,
        created_at_ms: record.created_at_ms,
        finished_at_ms: record.finished_at_ms,
    };
    session
        .validate()
        .map_err(|error| CoreError::new(ErrorCode::IoError, error.to_string()))?;

    // Net emits ItemSaved only on the receiver. The sender's state-machine saved count is an
    // authenticated FileVerifyAck receipt: entries are strictly serial (01 §10), so it identifies
    // the saved prefix without inventing the receiver's collision-avoided final names.
    let send_saved: std::collections::BTreeSet<u32> = if record.direction == SessionDirection::Send
    {
        manifest
            .files
            .iter()
            .map(|file| file.index)
            .chain(manifest.empty_dirs.iter().map(|dir| dir.index))
            .take(usize::try_from(record.counts.saved).unwrap_or(usize::MAX))
            .collect()
    } else {
        std::collections::BTreeSet::new()
    };
    let is_saved = |index: &u32| record.saved.contains_key(index) || send_saved.contains(index);

    // 失败条目：进入 Failed 时在传的那个条目；若在传条目未知则取首个未保存条目。
    let failed_index = (record.state == TransferState::Failed && record.counts.failed > 0)
        .then(|| {
            record.current.filter(|index| !is_saved(index)).or_else(|| {
                manifest
                    .files
                    .iter()
                    .map(|file| file.index)
                    .chain(manifest.empty_dirs.iter().map(|dir| dir.index))
                    .find(|index| !is_saved(index))
            })
        })
        .flatten();
    let item_state = |index: u32| match (is_saved(&index), failed_index == Some(index)) {
        (true, _) => ItemState::Saved,
        (false, true) => ItemState::Failed,
        (false, false) => ItemState::Incomplete,
    };
    let mut items: Vec<TransferItem> = manifest
        .files
        .iter()
        .map(|file| TransferItem {
            session_id: session_id.clone(),
            file_index: file.index,
            rel_path: file.rel_path.clone(),
            final_name: record.saved.get(&file.index).cloned(),
            size_bytes: file.size,
            blake3_root: Some(file.blake3_root.to_hex_string()),
            item_state: item_state(file.index),
            error_code: (failed_index == Some(file.index))
                .then(|| {
                    record
                        .error
                        .as_ref()
                        .map(|error| error.code.code().to_owned())
                })
                .flatten(),
        })
        .collect();
    for dir in &manifest.empty_dirs {
        items.push(TransferItem {
            session_id: session_id.clone(),
            file_index: dir.index,
            rel_path: dir.rel_path.clone(),
            final_name: record.saved.get(&dir.index).cloned(),
            size_bytes: 0,
            blake3_root: None,
            item_state: item_state(dir.index),
            error_code: (failed_index == Some(dir.index))
                .then(|| {
                    record
                        .error
                        .as_ref()
                        .map(|error| error.code.code().to_owned())
                })
                .flatten(),
        });
    }
    for item in &items {
        item.validate()
            .map_err(|error| CoreError::new(ErrorCode::IoError, error.to_string()))?;
    }
    Ok((session, items))
}

/// `Web` 门户接收完成后的历史行（`direction = web_recv`、`peer_id = NULL`、`transport_tier = WebPortal`）。
///
/// # Errors
///
/// 行不满足存储模型约束时返回 [`CoreError`]。
pub fn web_recv_rows(
    session_id: &SessionId,
    file_name: &str,
    bytes: u64,
    created_at_ms: u64,
    finished_at_ms: u64,
) -> Result<(TransferSession, Vec<TransferItem>), CoreError> {
    let session_id = session_id.to_hex_string();
    let session = TransferSession {
        session_id: session_id.clone(),
        peer_id: None,
        direction: SessionDirection::WebRecv,
        generation: 1,
        transport_tier: TransportTier::WebPortal,
        terminal_state: TerminalState::PeerSaved,
        total_files: 1,
        saved_files: 1,
        failed_files: 0,
        created_at_ms,
        finished_at_ms: Some(finished_at_ms),
    };
    let item = TransferItem {
        session_id,
        file_index: 0,
        rel_path: file_name.to_owned(),
        final_name: Some(file_name.to_owned()),
        size_bytes: bytes,
        blake3_root: None,
        item_state: ItemState::Saved,
        error_code: None,
    };
    session
        .validate()
        .map_err(|error| CoreError::new(ErrorCode::IoError, error.to_string()))?;
    item.validate()
        .map_err(|error| CoreError::new(ErrorCode::IoError, error.to_string()))?;
    Ok((session, vec![item]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session_id(byte: u8) -> SessionId {
        SessionId::from_bytes([byte; 16])
    }

    fn hex64(byte: u8) -> Hex64 {
        Hex64::from_bytes([byte; 32])
    }

    fn counts(saved: u64, failed: u64, incomplete: u64) -> EntryCounts {
        EntryCounts {
            saved,
            failed,
            incomplete,
        }
    }

    fn outgoing_ledger() -> (TransferLedger, SessionId) {
        let session_id = session_id(1);
        let mut ledger = TransferLedger::new();
        ledger.register_outgoing(
            session_id,
            hex64(2),
            hex64(3),
            "sender-device".to_owned(),
            LinkTier::Tier0Direct,
            10,
        );
        (ledger, session_id)
    }

    fn resumed(session_id: SessionId, transfer_generation: u64) -> TransferUpdate {
        TransferUpdate::Resumed {
            session_id,
            transfer_generation,
            resume_offsets: Vec::new(),
            reset_from_zero: Vec::new(),
        }
    }

    #[test]
    fn sender_saved_count_proves_serial_prefix_without_receiver_local_callbacks() {
        use gridyard_proto::manifest::ManifestFile;
        let (mut ledger, id) = outgoing_ledger();
        let request = TransferReq {
            session_id: id,
            transfer_generation: 1,
            root_name: "batch".to_owned(),
            is_directory: true,
            total_files: 10,
            total_bytes: 10,
            manifest_id: hex64(7),
            files: (0..10)
                .map(|index| ManifestFile {
                    index,
                    rel_path: format!("batch/f{index}.bin"),
                    size: 1,
                    chunk_size: 1_048_576,
                    blake3_root: hex64(8),
                })
                .collect(),
            empty_dirs: Vec::new(),
        };
        ledger.set_manifest(&id, Arc::new(request)).unwrap();
        let LedgerChange::Terminal { record } = ledger.on_update(
            &TransferUpdate::StateChanged {
                session_id: id,
                state: TransferState::Failed,
                counts: counts(5, 1, 4),
                error: None,
            },
            30,
        ) else {
            panic!("terminal snapshot missing");
        };
        assert!(record.saved.is_empty());
        let (session, items) = rows(&record).unwrap();
        assert_eq!(session.saved_files, 5);
        for (index, item) in items.iter().enumerate() {
            assert_eq!(
                item.item_state,
                match index {
                    0..=4 => ItemState::Saved,
                    5 => ItemState::Failed,
                    _ => ItemState::Incomplete,
                }
            );
            assert_eq!(item.final_name, None);
        }
    }

    #[test]
    fn resumed_update_advances_generation_and_keeps_published_items() {
        let (mut ledger, session_id) = outgoing_ledger();
        let item_update = TransferUpdate::ItemSaved {
            session_id,
            file_index: 4,
            final_name: "published.bin".to_owned(),
        };
        assert_eq!(ledger.on_update(&item_update, 20), LedgerChange::Absorbed);
        let interrupted = TransferUpdate::StateChanged {
            session_id,
            state: TransferState::Interrupted,
            counts: counts(1, 0, 1),
            error: None,
        };
        assert_eq!(
            ledger.on_update(&interrupted, 21),
            LedgerChange::Interrupted { session_id }
        );

        assert_eq!(
            ledger.on_update(&resumed(session_id, 2), 22),
            LedgerChange::Absorbed
        );
        let record = ledger
            .get(&session_id)
            .expect("registered session remains in the ledger");
        assert_eq!(record.generation, 2);
        assert_eq!(record.state, TransferState::Accepted);
        assert_eq!(
            record.saved.get(&4).map(String::as_str),
            Some("published.bin")
        );
        assert_eq!(record.finished_at_ms, None);
    }

    #[test]
    fn resumed_generation_survives_an_accepted_open_callback() {
        let (mut ledger, session_id) = outgoing_ledger();
        let interrupted = TransferUpdate::StateChanged {
            session_id,
            state: TransferState::Interrupted,
            counts: counts(0, 0, 1),
            error: None,
        };
        assert_eq!(
            ledger.on_update(&interrupted, 20),
            LedgerChange::Interrupted { session_id }
        );
        let opened = TransferUpdate::StateChanged {
            session_id,
            state: TransferState::Accepted,
            counts: counts(0, 0, 1),
            error: None,
        };
        assert_eq!(ledger.on_update(&opened, 21), LedgerChange::Absorbed);
        assert_eq!(
            ledger
                .get(&session_id)
                .expect("interrupted record remains registered")
                .generation,
            1
        );
        assert_eq!(
            ledger.on_update(&resumed(session_id, 2), 22),
            LedgerChange::Absorbed
        );
        let record = ledger
            .get(&session_id)
            .expect("resumed record remains registered");
        assert_eq!(record.generation, 2);
        assert_eq!(record.state, TransferState::Accepted);
        assert!(!record.resume_pending);
    }

    #[test]
    fn resumed_update_does_not_rewind_or_reapply_generation() {
        let (mut ledger, session_id) = outgoing_ledger();
        // A high-generation callback is also inert before the session has entered Interrupted.
        assert_eq!(
            ledger.on_update(&resumed(session_id, 2), 18),
            LedgerChange::Absorbed
        );
        let initial = ledger
            .get(&session_id)
            .expect("registered session remains in the ledger");
        assert_eq!(initial.generation, 1);
        assert_eq!(initial.state, TransferState::Accepted);

        let interrupted = TransferUpdate::StateChanged {
            session_id,
            state: TransferState::Interrupted,
            counts: counts(0, 0, 1),
            error: None,
        };
        assert_eq!(
            ledger.on_update(&interrupted, 19),
            LedgerChange::Interrupted { session_id }
        );
        assert_eq!(
            ledger.on_update(&resumed(session_id, 3), 20),
            LedgerChange::Absorbed
        );

        for generation in [0, 1, 3] {
            assert_eq!(
                ledger.on_update(&resumed(session_id, generation), 21),
                LedgerChange::Absorbed
            );
        }
        let record = ledger
            .get(&session_id)
            .expect("registered session remains in the ledger");
        assert_eq!(record.generation, 3);
        assert_eq!(record.state, TransferState::Accepted);
    }

    #[test]
    fn resumed_update_for_unknown_session_is_ignored() {
        let mut ledger = TransferLedger::new();
        assert_eq!(
            ledger.on_update(&resumed(session_id(9), 2), 20),
            LedgerChange::Unknown
        );
    }

    #[test]
    fn every_hard_terminal_absorbs_a_higher_generation_resume() {
        for state in [
            TransferState::PeerSaved,
            TransferState::Cancelled,
            TransferState::Rejected,
            TransferState::Failed,
        ] {
            let (mut ledger, session_id) = outgoing_ledger();
            let terminal = TransferUpdate::StateChanged {
                session_id,
                state,
                counts: counts(1, 0, 0),
                error: None,
            };
            assert!(matches!(
                ledger.on_update(&terminal, 40),
                LedgerChange::Terminal { .. }
            ));
            let before = ledger.get(&session_id).cloned();

            assert_eq!(
                ledger.on_update(&resumed(session_id, 2), 41),
                LedgerChange::AlreadyArchived
            );
            assert_eq!(ledger.get(&session_id).cloned(), before);
            assert_eq!(
                ledger.resume(&session_id, 2),
                Err(CoreError::new(
                    ErrorCode::NonMonotonicGeneration,
                    "resume on an archived session or with a non-monotonic generation",
                ))
            );
        }
    }

    #[test]
    fn resume_requires_interrupted_state_and_a_strictly_higher_generation() {
        let (mut ledger, session_id) = outgoing_ledger();
        assert_eq!(
            ledger.resume(&session_id, 1),
            Err(CoreError::new(
                ErrorCode::NonMonotonicGeneration,
                "resume on an archived session or with a non-monotonic generation",
            ))
        );
        assert_eq!(
            ledger.resume(&session_id, 2),
            Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "resume requires an interrupted session",
            ))
        );
        let interrupted = TransferUpdate::StateChanged {
            session_id,
            state: TransferState::Interrupted,
            counts: counts(0, 0, 1),
            error: None,
        };
        assert_eq!(
            ledger.on_update(&interrupted, 19),
            LedgerChange::Interrupted { session_id }
        );
        assert_eq!(ledger.resume(&session_id, 2), Ok(()));
        assert_eq!(
            ledger.resume(&session_id, 2),
            Err(CoreError::new(
                ErrorCode::NonMonotonicGeneration,
                "resume on an archived session or with a non-monotonic generation",
            ))
        );
    }
}
