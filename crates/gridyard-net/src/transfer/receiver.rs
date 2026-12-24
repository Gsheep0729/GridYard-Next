// SPDX-License-Identifier: MIT OR Apache-2.0
//! 接收端任务（规格 `01` §9–§11）。
//!
//! `TransferReq`（已过信任 / 代次 / 清单闸门）→ 续传计划（校验 `.part.meta` 五元组、TTL、前缀哈希）→
//! `TransferOffered` 等待本地确认（未回执前接收目录零 `.part`）→ `TransferRsp` → 逐条目
//! `FileOffer` → 落盘 `.part`（`create_staging`）→ 两级哈希已由连接任务核验的块 → `FileEnd` →
//! `sync_all` → `publish_with_avoidance`（空目录 `create_dir` 独占）→ **成功后才** `FileVerifyAck(verified=true)`。
//!
//! 部分失败：仅删除当前条目的 `.part` / `.part.meta`（≤ `500 ms`），已发布条目保留，终态 `Failed`。
//! 连接中断：刷新续传快照后退出，`.part` / `.part.meta` 保留供续传（`Interrupted`）。
//! 续传偏移恒 `< size`：已收齐但未发布的条目回退一块，使 `FileOffer → … → FileEnd` 走完整路径。

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gridyard_proto::control::{
    ControlFrame, EmptyDirOffer, ErrorFrame, FileFailed, FileOffer, FileVerifyAck, ResumeOffset,
    TransferDoneAck, TransferReq, TransferRsp,
};
use gridyard_proto::data::DataChunkHeader;
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::{Hex64, SessionId};
use gridyard_proto::manifest::ManifestFile;
use tokio::sync::oneshot;

use crate::api::{NetEvent, ResetEntry, TransferDecision, TransferUpdate};
use crate::error::NetError;
use crate::node::NodeCtx;
use crate::session::{TransferInbound, TransferPort};
use crate::transfer::meta::{
    self, DEFAULT_TTL_MS, MetaKey, PartMeta, StagedEntry, StagingLease, create_empty_dir,
    publish_entry_with_mode, random_hex32, reopen_part, sync_dir, verify_prefix, write_snapshot,
};
use crate::transfer::{OFFER_TIMEOUT, SNAPSHOT_EVERY_CHUNKS};
use crate::util::now_ms;

/// 在传文件。
struct ActiveFile {
    key: MetaKey,
    index: u32,
    rel_path: String,
    size: u64,
    chunk_size: u32,
    blake3_root: Hex64,
    part_path: PathBuf,
    file: Option<File>,
    written: u64,
    hashes: Vec<Hex64>,
    meta_id: String,
    seq: u32,
    meta_path: Option<PathBuf>,
}

/// 续传计划中的单个文件。
#[derive(Clone)]
enum Planned {
    /// 此前已发布（本会话内已 `saved`）：对端无须再发。
    Saved,
    /// 从 0 开始。
    Fresh,
    /// 从已校验偏移继续。
    Resume { offset: u64 },
}

enum Flow {
    Continue,
    Stop,
}

fn plan_empty_dirs(
    plan: &mut HashMap<u32, Planned>,
    indices: impl IntoIterator<Item = u32>,
    saved: &HashSet<u32>,
) {
    for index in indices {
        plan.insert(
            index,
            if saved.contains(&index) {
                Planned::Saved
            } else {
                Planned::Fresh
            },
        );
    }
}

/// 接收端状态。
struct Receiver {
    ctx: Arc<NodeCtx>,
    port: TransferPort,
    request: Arc<TransferReq>,
    dest_dir: Option<PathBuf>,
    plan: HashMap<u32, Planned>,
    current: Option<ActiveFile>,
    lease: Option<StagingLease>,
    queued: VecDeque<TransferInbound>,
}

/// 为一条已受理的 `TransferReq` 启动接收端任务。`saved` 为本会话内此前已发布的条目集合。
pub(crate) fn spawn_receiver(
    ctx: Arc<NodeCtx>,
    port: TransferPort,
    request: Arc<TransferReq>,
    saved: HashSet<u32>,
) {
    let tracker = Arc::clone(&ctx.tracker);
    tracker.spawn(async move {
        let mut receiver = Receiver {
            ctx,
            port,
            request,
            dest_dir: None,
            plan: HashMap::new(),
            current: None,
            lease: None,
            queued: VecDeque::new(),
        };
        receiver.run(saved).await;
        receiver.lease = None;
        receiver.port.detach().await;
    });
}

fn io_code(error: &std::io::Error) -> ErrorCode {
    match error.kind() {
        std::io::ErrorKind::PermissionDenied => ErrorCode::PermissionDenied,
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::WriteZero => ErrorCode::DiskFull,
        _ => ErrorCode::IoError,
    }
}

/// Resolve and create only real directories beneath the user-authorized receive root.
fn ensure_safe_parent(dest_root: &Path, relative_parent: &Path) -> Result<PathBuf, NetError> {
    fs::create_dir_all(dest_root)
        .map_err(|error| NetError::new(io_code(&error), "dest_dir_create_failed"))?;
    let root = fs::canonicalize(dest_root)
        .map_err(|_| NetError::new(ErrorCode::UnsafePath, "dest_root_unresolvable"))?;
    let root_meta = fs::symlink_metadata(&root)
        .map_err(|_| NetError::new(ErrorCode::UnsafePath, "dest_root_unresolvable"))?;
    if !root_meta.is_dir() || root_meta.file_type().is_symlink() {
        return Err(NetError::new(
            ErrorCode::UnsafePath,
            "dest_root_not_directory",
        ));
    }
    let mut current = root.clone();
    for component in relative_parent.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(NetError::new(
                ErrorCode::UnsafePath,
                "dest_parent_not_normalized",
            ));
        };
        let next = current.join(name);
        match fs::symlink_metadata(&next) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(NetError::new(
                    ErrorCode::UnsafePath,
                    "dest_parent_not_directory",
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match fs::create_dir(&next) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(error) => {
                        return Err(NetError::new(io_code(&error), "dest_dir_create_failed"));
                    }
                }
            }
            Err(error) => return Err(NetError::new(io_code(&error), "dest_dir_create_failed")),
        }
        let metadata = fs::symlink_metadata(&next)
            .map_err(|_| NetError::new(ErrorCode::UnsafePath, "dest_parent_unresolvable"))?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(NetError::new(
                ErrorCode::UnsafePath,
                "dest_parent_not_directory",
            ));
        }
        current = fs::canonicalize(&next)
            .map_err(|_| NetError::new(ErrorCode::UnsafePath, "dest_parent_unresolvable"))?;
        if !current.starts_with(&root) {
            return Err(NetError::new(
                ErrorCode::UnsafePath,
                "dest_parent_escapes_root",
            ));
        }
    }
    Ok(current)
}

impl Receiver {
    fn session_id(&self) -> SessionId {
        self.port.session_id
    }

    fn generation(&self) -> u64 {
        self.port.generation
    }

    fn key_of(&self, file_index: u32) -> MetaKey {
        (self.session_id(), self.request.manifest_id, file_index)
    }

    async fn emit(&self, update: TransferUpdate) {
        self.ctx.emit(NetEvent::TransferChanged { update }).await;
    }

    async fn send(&mut self, frame: ControlFrame) -> bool {
        self.port.send_control(frame).await.is_ok()
    }

    async fn run(&mut self, saved: HashSet<u32>) {
        let (plan, mut resets) = match self.resume_plan(&saved).await {
            Ok(outcome) => outcome,
            Err(error) => {
                // 受理前失败（例如暂存目录不可用）：按拒收处理，接收目录零 .part。
                let _ = self
                    .send(ControlFrame::TransferRsp(TransferRsp {
                        session_id: self.session_id(),
                        transfer_generation: self.generation(),
                        accepted: false,
                        error_code: Some(error.code),
                        reason: Some(error.detail),
                        resume_offsets: Vec::new(),
                    }))
                    .await;
                return;
            }
        };
        if let Err(error) = self.reserve_quota(&plan).await {
            let _ = self
                .send(ControlFrame::TransferRsp(TransferRsp {
                    session_id: self.session_id(),
                    transfer_generation: self.generation(),
                    accepted: false,
                    error_code: Some(error.code),
                    reason: Some(error.detail),
                    resume_offsets: Vec::new(),
                }))
                .await;
            return;
        }
        // 本地接收确认：未回执前接收目录零 .part。
        let (reply_tx, reply_rx) = oneshot::channel();
        self.ctx
            .emit(NetEvent::TransferOffered {
                session_id: self.session_id(),
                peer_id: self.port.peer_id,
                path_tier: self.port.path_tier,
                request: Arc::clone(&self.request),
                reply: reply_tx,
            })
            .await;
        let dest_dir = match self.await_decision(reply_rx).await {
            Some(TransferDecision::Accept { dest_dir }) => dest_dir,
            Some(TransferDecision::Reject { error_code, reason }) => {
                let _ = self
                    .send(ControlFrame::TransferRsp(TransferRsp {
                        session_id: self.session_id(),
                        transfer_generation: self.generation(),
                        accepted: false,
                        error_code: Some(error_code),
                        reason,
                        resume_offsets: Vec::new(),
                    }))
                    .await;
                return;
            }
            None => {
                let _ = self
                    .send(ControlFrame::TransferRsp(TransferRsp {
                        session_id: self.session_id(),
                        transfer_generation: self.generation(),
                        accepted: false,
                        error_code: Some(ErrorCode::IoError),
                        reason: Some("offer_timeout_or_peer_cancelled".to_owned()),
                        resume_offsets: Vec::new(),
                    }))
                    .await;
                return;
            }
        };
        let offsets = self.resume_offsets(&plan);
        let accepted = self
            .send(ControlFrame::TransferRsp(TransferRsp {
                session_id: self.session_id(),
                transfer_generation: self.generation(),
                accepted: true,
                error_code: None,
                reason: None,
                resume_offsets: offsets.clone(),
            }))
            .await;
        if !accepted {
            return;
        }
        if !offsets.is_empty() || !resets.is_empty() {
            self.emit(TransferUpdate::Resumed {
                session_id: self.session_id(),
                transfer_generation: self.generation(),
                resume_offsets: offsets,
                reset_from_zero: std::mem::take(&mut resets),
            })
            .await;
        }
        self.dest_dir = Some(dest_dir);
        self.plan = plan;
        self.entry_loop().await;
    }

    /// 等待本地确认；期间对端的取消类帧终止等待，其余早到帧排队稍后重放。
    async fn await_decision(
        &mut self,
        mut reply: oneshot::Receiver<TransferDecision>,
    ) -> Option<TransferDecision> {
        let deadline = tokio::time::sleep(OFFER_TIMEOUT);
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                biased;
                _ = self.ctx.cancel.cancelled() => return None,
                result = &mut reply => return result.ok(),
                _ = &mut deadline => return None,
                event = self.port.recv() => match event {
                    TransferInbound::LinkGone { .. } => return None,
                    TransferInbound::Frame(frame) if Self::is_terminal(&frame) => return None,
                    other => self.queued.push_back(other),
                },
            }
        }
    }

    fn is_terminal(frame: &ControlFrame) -> bool {
        matches!(
            frame,
            ControlFrame::Cancel(_) | ControlFrame::Reject(_) | ControlFrame::Error(_)
        )
    }

    fn resume_offsets(&self, plan: &HashMap<u32, Planned>) -> Vec<ResumeOffset> {
        let mut offsets: Vec<ResumeOffset> = plan
            .iter()
            .filter_map(|(file_index, planned)| {
                let offset = match planned {
                    Planned::Saved => self
                        .request
                        .files
                        .iter()
                        .find(|file| file.index == *file_index)
                        .map(|file| file.size)
                        .or_else(|| {
                            self.request
                                .empty_dirs
                                .iter()
                                .find(|directory| directory.index == *file_index)
                                .map(|_| 0)
                        })?,
                    Planned::Fresh => return None,
                    Planned::Resume { offset } => *offset,
                };
                Some(ResumeOffset {
                    file_index: *file_index,
                    verified_uncompressed_offset: offset,
                })
            })
            .collect();
        offsets.sort_by_key(|o| o.file_index);
        offsets
    }

    /// 逐文件校验 `.part.meta`；不可续用者清理并记为从 0 重启。
    async fn resume_plan(
        &mut self,
        saved: &HashSet<u32>,
    ) -> Result<(HashMap<u32, Planned>, Vec<ResetEntry>), NetError> {
        let mut plan = HashMap::new();
        let mut resets = Vec::new();
        for file in &self.request.files {
            let key = self.key_of(file.index);
            if saved.contains(&file.index) {
                plan.insert(file.index, Planned::Saved);
                continue;
            }
            let Some(entry) = self.ctx.staging.get(&key).await else {
                plan.insert(file.index, Planned::Fresh);
                continue;
            };
            let verdict = self.inspect_entry(&entry, file).await?;
            match verdict {
                Ok(()) => {
                    let offset = self.back_off_complete(&entry, file).await?;
                    plan.insert(file.index, Planned::Resume { offset });
                }
                Err(code) => {
                    resets.push(ResetEntry {
                        file_index: file.index,
                        code,
                    });
                    plan.insert(file.index, Planned::Fresh);
                    self.discard_entry(&entry).await;
                }
            }
        }
        plan_empty_dirs(
            &mut plan,
            self.request
                .empty_dirs
                .iter()
                .map(|directory| directory.index),
            saved,
        );
        Ok((plan, resets))
    }

    /// 五元组 / TTL / `.part` 存在性 / 前缀哈希校验（阻塞 I/O）。
    async fn inspect_entry(
        &self,
        entry: &StagedEntry,
        file: &ManifestFile,
    ) -> Result<Result<(), ErrorCode>, NetError> {
        let entry = entry.clone();
        let expected = file.clone();
        self.ctx
            .tracker
            .blocking(move || {
                let tuple_ok = entry.file_size == expected.size
                    && entry.chunk_size == expected.chunk_size
                    && entry.blake3_root == expected.blake3_root;
                if !tuple_ok {
                    return Ok(Err(ErrorCode::ManifestMismatch));
                }
                if now_ms().saturating_sub(entry.updated_at_ms) > DEFAULT_TTL_MS {
                    return Ok(Err(ErrorCode::ResumeExpired));
                }
                let part_path = PathBuf::from(&entry.part_path);
                if !part_path.is_file() {
                    return Ok(Err(ErrorCode::CorruptedMeta));
                }
                let meta = PartMeta {
                    version: 1,
                    session_id: entry.key.0,
                    manifest_id: entry.key.1,
                    file_index: entry.key.2,
                    file_size: entry.file_size,
                    chunk_size: entry.chunk_size,
                    blake3_root: entry.blake3_root,
                    meta_id: entry.meta_id.clone(),
                    part_path: entry.part_path.to_string_lossy().into_owned(),
                    verified_offset: entry.verified_offset,
                    chunk_hashes: entry.chunk_hashes.clone(),
                    created_at_ms: entry.updated_at_ms,
                    updated_at_ms: entry.updated_at_ms,
                };
                match verify_prefix(&part_path, &meta) {
                    Ok(()) => Ok(Ok(())),
                    Err(error) => Ok(Err(error.resume_code())),
                }
            })
            .await
    }

    /// 已收齐但未发布（`offset ≥ size`）的条目回退一块，使续传偏移 `< size`。
    async fn back_off_complete(
        &self,
        entry: &StagedEntry,
        file: &ManifestFile,
    ) -> Result<u64, NetError> {
        if entry.verified_offset < file.size {
            return Ok(entry.verified_offset);
        }
        let count = entry.chunk_hashes.len();
        let kept = count.saturating_sub(1);
        let offset = u64::from(entry.chunk_size) * kept as u64;
        let part_path = PathBuf::from(&entry.part_path);
        let mut truncated = entry.clone();
        truncated.chunk_hashes.truncate(kept);
        truncated.verified_offset = offset;
        truncated.updated_at_ms = now_ms();
        let meta_dir = self.ctx.staging.dir().to_path_buf();
        let snapshot = truncated.clone();
        let seq = entry.seq.saturating_add(1);
        self.ctx
            .tracker
            .blocking(move || {
                let handle =
                    reopen_part(&part_path).map_err(|_| NetError::io("part_reopen_failed"))?;
                handle
                    .set_len(offset)
                    .map_err(|_| NetError::io("part_truncate_failed"))?;
                let _ = handle.sync_all();
                let path = write_snapshot(
                    &meta_dir,
                    &snapshot.to_meta(),
                    seq,
                    Some(&snapshot.meta_path),
                )
                .map_err(|_| NetError::io("meta_snapshot_failed"))?;
                Ok(path)
            })
            .await
            .map(|path| {
                truncated.seq = seq;
                truncated.meta_path = path;
            })
            .ok();
        self.ctx.staging.insert(truncated).await;
        Ok(offset)
    }

    /// 清理一条不可续用的记录（`.part` + 全部快照）并移出索引。
    async fn discard_entry(&self, entry: &StagedEntry) {
        let victim = entry.clone();
        self.ctx.staging.remove(&entry.key).await;
        self.ctx.staging.delete_entries(vec![victim]).await;
    }

    async fn reserve_quota(&mut self, plan: &HashMap<u32, Planned>) -> Result<(), NetError> {
        let mut ceilings: HashMap<MetaKey, u64> = HashMap::new();
        let mut keep: Vec<MetaKey> = Vec::with_capacity(self.request.files.len());
        for file in &self.request.files {
            let key = self.key_of(file.index);
            keep.push(key);
            if !matches!(plan.get(&file.index), Some(Planned::Saved)) {
                ceilings.insert(key, file.size);
            }
        }
        let (lease, victims) =
            self.ctx
                .staging
                .reserve_lease(self.session_id(), &keep, ceilings, now_ms())?;
        self.lease = Some(lease);
        self.ctx.staging.delete_entries(victims).await;
        Ok(())
    }

    async fn entry_loop(&mut self) {
        loop {
            let event = match self.queued.pop_front() {
                Some(event) => event,
                None => tokio::select! {
                    biased;
                    _ = self.ctx.cancel.cancelled() => { self.on_link_gone().await; return; },
                    event = self.port.recv() => event,
                },
            };
            let flow = match event {
                TransferInbound::Frame(frame) => self.on_frame(frame).await,
                TransferInbound::Chunk { header, plaintext } => {
                    self.on_chunk(header, plaintext).await
                }
                TransferInbound::Violation { file_index, error } => {
                    self.on_violation(file_index, error).await;
                    Flow::Stop
                }
                TransferInbound::LinkGone { .. } => {
                    self.on_link_gone().await;
                    Flow::Stop
                }
            };
            if matches!(flow, Flow::Stop) {
                return;
            }
        }
    }

    async fn on_frame(&mut self, frame: ControlFrame) -> Flow {
        match frame {
            ControlFrame::FileOffer(offer) => self.begin_file(offer).await,
            ControlFrame::EmptyDirOffer(offer) => self.on_empty_dir(offer).await,
            ControlFrame::FileEnd(end) => self.finish_file(end.file_index, end.chunk_count).await,
            ControlFrame::TransferDone(_) => {
                // 全部条目均已 FileVerifyAck(verified=true)：阶段④唯一终点。
                let _ = self
                    .send(ControlFrame::TransferDoneAck(TransferDoneAck {
                        session_id: self.session_id(),
                        transfer_generation: self.generation(),
                        ok: true,
                        error_code: None,
                    }))
                    .await;
                Flow::Stop
            }
            frame if Self::is_terminal(&frame) => {
                // Cancel / Reject / Error：硬终态（迁移由连接任务发出），当前 .part ≤ 500 ms 清理。
                self.cleanup_current().await;
                Flow::Stop
            }
            _ => {
                self.fail(ErrorCode::ProtocolViolation, "unexpected_frame")
                    .await
            }
        }
    }

    async fn begin_file(&mut self, offer: FileOffer) -> Flow {
        let Some(dest_dir) = self.dest_dir.clone() else {
            return self
                .fail(ErrorCode::ProtocolViolation, "offer_before_accept")
                .await;
        };
        let Some(file) = self
            .request
            .files
            .iter()
            .find(|file| file.index == offer.file_index)
            .cloned()
        else {
            return self
                .fail(ErrorCode::ProtocolViolation, "file_offer_unknown_index")
                .await;
        };
        if offer.rel_path != file.rel_path
            || offer.size != file.size
            || offer.blake3_root != file.blake3_root
            || offer.chunk_size != file.chunk_size
        {
            return self
                .fail(ErrorCode::ProtocolViolation, "file_offer_mismatch")
                .await;
        }
        if self.current.is_some() {
            return self
                .fail(ErrorCode::ProtocolViolation, "overlapping_entries")
                .await;
        }
        let key = self.key_of(file.index);
        let planned = self
            .plan
            .get(&file.index)
            .cloned()
            .unwrap_or(Planned::Fresh);
        let relative_parent = Path::new(&file.rel_path)
            .parent()
            .unwrap_or(Path::new(""))
            .to_path_buf();
        let desired = file
            .rel_path
            .rsplit('/')
            .next()
            .unwrap_or(&file.rel_path)
            .to_owned();
        let session_id = self.session_id();
        let manifest_id = self.request.manifest_id;
        let chunk_size = file.chunk_size;
        let size = file.size;
        let blake3_root = file.blake3_root;
        let index = file.index;
        let requested_rel_path = file.rel_path.clone();
        match planned {
            Planned::Saved => {
                self.fail(ErrorCode::ProtocolViolation, "entry_already_saved")
                    .await
            }
            Planned::Fresh => {
                let meta_dir = self.ctx.staging.dir().to_path_buf();
                let prepared = self
                    .ctx
                    .tracker
                    .blocking(move || -> Result<(ActiveFile, PathBuf), NetError> {
                        prepare_fresh_entry(
                            &dest_dir,
                            &relative_parent,
                            &desired,
                            &meta_dir,
                            session_id,
                            manifest_id,
                            index,
                            requested_rel_path,
                            size,
                            chunk_size,
                            blake3_root,
                            key,
                        )
                    })
                    .await;
                match prepared {
                    Ok((active, parent)) => {
                        self.register(&active).await;
                        self.current = Some(active);
                        let _ = parent;
                        self.port.release_data().await;
                        Flow::Continue
                    }
                    Err(error) => self.fail(error.code, "staging_prepare_failed").await,
                }
            }
            Planned::Resume { offset } => {
                let Some(entry) = self.ctx.staging.get(&key).await else {
                    return self
                        .fail(ErrorCode::CorruptedMeta, "resume_entry_missing")
                        .await;
                };
                let part_path = PathBuf::from(&entry.part_path);
                let opened = self
                    .ctx
                    .tracker
                    .blocking(move || {
                        reopen_part(&part_path).map_err(|_| NetError::io("part_reopen_failed"))
                    })
                    .await;
                let handle = match opened {
                    Ok(handle) => handle,
                    Err(error) => {
                        self.discard_entry(&entry).await;
                        return self.fail(error.code, "part_reopen_failed").await;
                    }
                };
                let mut active = ActiveFile {
                    index,
                    rel_path: requested_rel_path,
                    size,
                    chunk_size,
                    blake3_root,
                    part_path: PathBuf::from(&entry.part_path),
                    file: Some(handle),
                    written: offset,
                    hashes: entry.chunk_hashes.clone(),
                    meta_id: entry.meta_id.clone(),
                    seq: entry.seq,
                    meta_path: Some(entry.meta_path.clone()),
                    key,
                };
                self.emit(TransferUpdate::Progress {
                    session_id: self.session_id(),
                    file_index: index,
                    bytes_done: offset,
                    bytes_total: size,
                })
                .await;
                // 前缀回放：把已校验的本地前缀输入本地装配器，使哈希链推进到续传偏移。
                if !self.replay_prefix(&active, &entry).await {
                    self.current = Some(active);
                    return self
                        .fail(ErrorCode::InvalidPrefix, "prefix_replay_failed")
                        .await;
                }
                active.seq = active.seq.max(entry.seq);
                self.register(&active).await;
                self.current = Some(active);
                self.port.release_data().await;
                Flow::Continue
            }
        }
    }

    async fn register(&self, active: &ActiveFile) {
        // 索引更新经异步锁：克隆所需字段后在独立任务语义里同步完成（锁内无 I/O）。
        let entry = StagedEntry {
            key: active.key,
            meta_id: active.meta_id.clone(),
            part_path: active.part_path.clone(),
            meta_path: active.meta_path.clone().unwrap_or_default(),
            seq: active.seq,
            verified_offset: active.written,
            chunk_hashes: active.hashes.clone(),
            file_size: active.size,
            chunk_size: active.chunk_size,
            blake3_root: active.blake3_root,
            updated_at_ms: now_ms(),
        };
        self.ctx.staging.insert(entry).await;
    }

    async fn replay_prefix(&self, active: &ActiveFile, entry: &StagedEntry) -> bool {
        let chunk = usize::try_from(active.chunk_size).unwrap_or(usize::MAX);
        let part_path = PathBuf::from(&entry.part_path);
        let mut offset = 0u64;
        for want in &entry.chunk_hashes {
            let expected = usize::try_from(
                active
                    .size
                    .saturating_sub(offset)
                    .min(u64::from(active.chunk_size)),
            )
            .unwrap_or(0);
            let at = offset;
            let path = part_path.clone();
            let chunk_len = chunk;
            let read = self
                .ctx
                .tracker
                .blocking(move || -> Result<Vec<u8>, NetError> {
                    let mut handle =
                        File::open(&path).map_err(|_| NetError::io("part_open_failed"))?;
                    std::io::Seek::seek(&mut handle, std::io::SeekFrom::Start(at))
                        .map_err(|_| NetError::io("part_seek_failed"))?;
                    let mut buffer = vec![0u8; chunk_len];
                    handle
                        .read_exact(&mut buffer[..expected])
                        .map_err(|_| NetError::io("part_read_failed"))?;
                    buffer.truncate(expected);
                    Ok(buffer)
                })
                .await;
            let plaintext = match read {
                Ok(plaintext) => plaintext,
                Err(_) => return false,
            };
            let header = DataChunkHeader {
                file_index: active.index,
                uncompressed_offset: offset,
                uncompressed_len: u32::try_from(expected).unwrap_or(u32::MAX),
                chunk_blake3: *want,
            };
            offset += expected as u64;
            if self
                .port
                .replay_chunk(header, plaintext, active.size)
                .await
                .is_err()
            {
                return false;
            }
        }
        offset == active.written
    }

    async fn on_chunk(&mut self, header: DataChunkHeader, plaintext: Vec<u8>) -> Flow {
        let len = u64::try_from(plaintext.len()).unwrap_or(u64::MAX);
        if self
            .current
            .as_ref()
            .is_some_and(|active| active.written.saturating_add(len) > active.size)
        {
            return self
                .fail(ErrorCode::ProtocolViolation, "chunk_exceeds_file_size")
                .await;
        }
        let handle = match self.current.as_mut().and_then(|active| active.file.take()) {
            Some(handle) => handle,
            None if self.current.is_some() => {
                return self.fail(ErrorCode::IoError, "part_not_open").await;
            }
            None => return Flow::Continue,
        };
        let written = self
            .ctx
            .tracker
            .blocking(move || {
                let mut handle = handle;
                handle
                    .write_all(&plaintext)
                    .map_err(|error| NetError::new(io_code(&error), "part_write_failed"))?;
                Ok(handle)
            })
            .await;
        let handle = match written {
            Ok(handle) => handle,
            Err(error) => return self.fail(error.code, "part_write_failed").await,
        };
        let Some(active) = self.current.as_mut() else {
            return Flow::Stop;
        };
        active.file = Some(handle);
        active.written += len;
        active.hashes.push(header.chunk_blake3);
        let (index, written, total) = (active.index, active.written, active.size);
        let due = active.hashes.len() % SNAPSHOT_EVERY_CHUNKS as usize == 0;
        if due {
            self.snapshot().await;
        }
        self.emit(TransferUpdate::Progress {
            session_id: self.session_id(),
            file_index: index,
            bytes_done: written,
            bytes_total: total,
        })
        .await;
        Flow::Continue
    }

    /// 把当前进度写成新快照并更新索引。
    async fn snapshot(&mut self) {
        let Some(active) = self.current.as_mut() else {
            return;
        };
        let seq = active.seq.saturating_add(1);
        let meta = PartMeta {
            version: 1,
            session_id: active.key.0,
            manifest_id: active.key.1,
            file_index: active.index,
            file_size: active.size,
            chunk_size: active.chunk_size,
            blake3_root: active.blake3_root,
            meta_id: active.meta_id.clone(),
            part_path: active.part_path.to_string_lossy().into_owned(),
            verified_offset: active.written,
            chunk_hashes: active.hashes.clone(),
            created_at_ms: now_ms(),
            updated_at_ms: now_ms(),
        };
        let dir = self.ctx.staging.dir().to_path_buf();
        let previous = active.meta_path.clone();
        let written = self
            .ctx
            .tracker
            .blocking(move || {
                write_snapshot(&dir, &meta, seq, previous.as_deref())
                    .map_err(|_| NetError::io("meta_snapshot_failed"))
            })
            .await;
        match written {
            Ok(path) => {
                active.seq = seq;
                active.meta_path = Some(path);
            }
            Err(_) => tracing::debug!(target: "gridyard_net::resume", "part meta snapshot failed"),
        }
        let entry = StagedEntry {
            key: active.key,
            meta_id: active.meta_id.clone(),
            part_path: active.part_path.clone(),
            meta_path: active.meta_path.clone().unwrap_or_default(),
            seq: active.seq,
            verified_offset: active.written,
            chunk_hashes: active.hashes.clone(),
            file_size: active.size,
            chunk_size: active.chunk_size,
            blake3_root: active.blake3_root,
            updated_at_ms: now_ms(),
        };
        self.ctx.staging.insert(entry).await;
    }

    async fn finish_file(&mut self, file_index: u32, declared_chunks: u32) -> Flow {
        let Some(active) = self.current.take() else {
            return self
                .fail(ErrorCode::ProtocolViolation, "file_end_without_entry")
                .await;
        };
        if active.index != file_index || declared_chunks as usize != active.hashes.len() {
            return self
                .fail_with(active, ErrorCode::ProtocolViolation, "file_end_chunk_count")
                .await;
        }
        let ActiveFile {
            part_path,
            rel_path,
            file,
            key,
            meta_id,
            index,
            ..
        } = active;
        let dest_root = self.dest_dir.clone().unwrap_or_default();
        let relative_parent = Path::new(&rel_path)
            .parent()
            .unwrap_or(Path::new(""))
            .to_path_buf();
        let desired = rel_path.rsplit('/').next().unwrap_or(&rel_path).to_owned();
        let publish_part_path = part_path.clone();
        let compat_mode = self
            .ctx
            .compat_publish_mode
            .load(std::sync::atomic::Ordering::SeqCst);
        let app_data_dir = self.ctx.config.app_data_dir.clone();
        let outcome = self
            .ctx
            .tracker
            .blocking(move || -> Result<(String, bool), NetError> {
                let parent = ensure_safe_parent(&dest_root, &relative_parent)?;
                if let Some(handle) = file.as_ref() {
                    handle
                        .sync_all()
                        .map_err(|_| NetError::io("part_sync_failed"))?;
                }
                drop(file);
                let published = publish_entry_with_mode(
                    &publish_part_path,
                    &parent,
                    &desired,
                    compat_mode,
                    &app_data_dir,
                )
                .map_err(|e| {
                    NetError::new(meta::publish_error_code(&e), meta::publish_error_reason(&e))
                })?;
                Ok((
                    published
                        .path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&desired)
                        .to_owned(),
                    published.used_compat_mode,
                ))
            })
            .await;
        match outcome {
            Ok((final_name, used_compat_mode)) => {
                if used_compat_mode {
                    tracing::warn!(
                        target: "gridyard_net::receiver",
                        event = "net.transfer.compat_publish_used",
                        file_index = index,
                        non_atomic = true,
                        "published via non-atomic compat mode; verify compat journal after crash"
                    );
                }
                // 已发布：清理本条续传快照（.part 已原子改名为最终目标）。
                let meta_dir = self.ctx.staging.dir().to_path_buf();
                let _ = self
                    .ctx
                    .tracker
                    .spawn_blocking(move || {
                        if let Ok(entries) = std::fs::read_dir(&meta_dir) {
                            for entry in entries.flatten() {
                                let name = entry.file_name().to_string_lossy().into_owned();
                                if name.contains(&meta_id) {
                                    let _ = std::fs::remove_file(entry.path());
                                }
                            }
                        }
                    })
                    .await;
                self.ctx.staging.remove(&key).await;
                if let Some(lease) = &self.lease {
                    lease.release_key(&key);
                }
                self.emit(TransferUpdate::ItemSaved {
                    session_id: self.session_id(),
                    file_index: index,
                    final_name,
                })
                .await;
                self.send(ControlFrame::FileVerifyAck(FileVerifyAck {
                    session_id: self.session_id(),
                    transfer_generation: self.generation(),
                    file_index: index,
                    verified: true,
                    error_code: None,
                    reason: None,
                }))
                .await;
                Flow::Continue
            }
            Err(code) => {
                let source_retained = code.code == ErrorCode::PublishedButSourceRetained;
                self.ctx.staging.remove(&key).await;
                if let Some(lease) = &self.lease {
                    lease.release_key(&key);
                }
                if !source_retained {
                    // 发布失败：仅清当前条目，已发布条目保留。
                    // PublishedButSourceRetained 表示目标已写入成功但源 .part 未能移除，按契约不删源 .part。
                    let victim = StagedEntry {
                        key,
                        meta_id,
                        part_path,
                        meta_path: PathBuf::new(),
                        seq: 0,
                        verified_offset: 0,
                        chunk_hashes: Vec::new(),
                        file_size: 0,
                        chunk_size: 0,
                        blake3_root: Hex64::default(),
                        updated_at_ms: now_ms(),
                    };
                    self.ctx.staging.delete_entries(vec![victim]).await;
                }
                let reason = if source_retained {
                    "publish_source_retained"
                } else {
                    "publish_failed"
                };
                let _ = self
                    .send(ControlFrame::FileFailed(FileFailed {
                        session_id: self.session_id(),
                        transfer_generation: self.generation(),
                        file_index: index,
                        error_code: code.code,
                        reason: Some(reason.to_owned()),
                    }))
                    .await;
                Flow::Stop
            }
        }
    }

    async fn on_empty_dir(&mut self, offer: EmptyDirOffer) -> Flow {
        let Some(dest_dir) = self.dest_dir.clone() else {
            return self
                .fail(ErrorCode::ProtocolViolation, "offer_before_accept")
                .await;
        };
        let Some(dir) = self
            .request
            .empty_dirs
            .iter()
            .find(|dir| dir.index == offer.file_index)
        else {
            return self
                .fail(ErrorCode::ProtocolViolation, "empty_dir_unknown_index")
                .await;
        };
        if dir.rel_path != offer.rel_path {
            return self
                .fail(ErrorCode::ProtocolViolation, "empty_dir_mismatch")
                .await;
        }
        let rel = dir.rel_path.clone();
        let index = dir.index;
        let created = self
            .ctx
            .tracker
            .blocking(move || -> Result<String, NetError> {
                let target = Path::new(&rel);
                let relative_parent = target.parent().unwrap_or(Path::new(""));
                let parent = ensure_safe_parent(&dest_dir, relative_parent)?;
                let name = target.file_name().and_then(|n| n.to_str()).ok_or_else(|| {
                    NetError::new(ErrorCode::UnsafePath, "empty_dir_name_invalid")
                })?;
                let path = create_empty_dir(&parent, name)
                    .map_err(|e| NetError::new(io_code(&e), "empty_dir_create_failed"))?;
                sync_dir(&parent).map_err(|_| NetError::io("dest_dir_sync_failed"))?;
                Ok(path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(name)
                    .to_owned())
            })
            .await;
        match created {
            Ok(final_name) => {
                self.emit(TransferUpdate::ItemSaved {
                    session_id: self.session_id(),
                    file_index: index,
                    final_name,
                })
                .await;
                self.send(ControlFrame::FileVerifyAck(FileVerifyAck {
                    session_id: self.session_id(),
                    transfer_generation: self.generation(),
                    file_index: index,
                    verified: true,
                    error_code: None,
                    reason: None,
                }))
                .await;
                Flow::Continue
            }
            Err(error) => self.fail(error.code, "empty_dir_create_failed").await,
        }
    }

    /// 连接任务报出的字段级违约：令当前条目 `FileFailed`（无在传条目则会话级 `Error`）。
    async fn on_violation(&mut self, file_index: Option<u32>, error: NetError) {
        let Some(active) = self.current.take() else {
            let _ = self
                .send(ControlFrame::Error(ErrorFrame {
                    session_id: Some(self.session_id()),
                    transfer_generation: Some(self.generation()),
                    error_code: error.code,
                    detail: Some(error.detail),
                }))
                .await;
            return;
        };
        let _ = file_index;
        let ActiveFile {
            index,
            key,
            meta_id,
            part_path,
            ..
        } = active;
        let _ = self
            .send(ControlFrame::FileFailed(FileFailed {
                session_id: self.session_id(),
                transfer_generation: self.generation(),
                file_index: index,
                error_code: error.code,
                reason: Some(error.detail),
            }))
            .await;
        self.ctx.staging.remove(&key).await;
        self.ctx
            .staging
            .delete_entries(vec![StagedEntry {
                key,
                meta_id,
                part_path,
                meta_path: PathBuf::new(),
                seq: 0,
                verified_offset: 0,
                chunk_hashes: Vec::new(),
                file_size: 0,
                chunk_size: 0,
                blake3_root: Hex64::default(),
                updated_at_ms: now_ms(),
            }])
            .await;
    }

    /// 硬终态：当前 `.part` / `.part.meta` 清理（≤ 500 ms）。
    async fn cleanup_current(&mut self) {
        if let Some(active) = self.current.take() {
            self.discard_active(active).await;
        }
    }

    async fn discard_active(&self, active: ActiveFile) {
        self.ctx.staging.remove(&active.key).await;
        if let Some(lease) = &self.lease {
            lease.release_key(&active.key);
        }
        self.ctx
            .staging
            .delete_entries(vec![StagedEntry {
                key: active.key,
                meta_id: active.meta_id,
                part_path: active.part_path,
                meta_path: active.meta_path.unwrap_or_default(),
                seq: active.seq,
                verified_offset: active.written,
                chunk_hashes: active.hashes,
                file_size: active.size,
                chunk_size: active.chunk_size,
                blake3_root: active.blake3_root,
                updated_at_ms: now_ms(),
            }])
            .await;
    }

    /// 连接中断：刷新快照后退出，`.part` / `.part.meta` 保留供续传。
    async fn on_link_gone(&mut self) {
        if !self
            .ctx
            .sessions
            .lock()
            .await
            .is_terminal(&self.session_id())
            && self.current.is_some()
        {
            self.snapshot().await;
        }
        if self
            .ctx
            .sessions
            .lock()
            .await
            .is_terminal(&self.session_id())
        {
            self.cleanup_current().await;
            self.ctx.staging.remove_session(&self.session_id()).await;
        } else {
            self.current = None;
        }
    }

    async fn fail(&mut self, code: ErrorCode, reason: &'static str) -> Flow {
        match self.current.take() {
            Some(active) => self.fail_with(active, code, reason).await,
            None => {
                let _ = self
                    .send(ControlFrame::Error(ErrorFrame {
                        session_id: Some(self.session_id()),
                        transfer_generation: Some(self.generation()),
                        error_code: code,
                        detail: Some(reason.to_owned()),
                    }))
                    .await;
                Flow::Stop
            }
        }
    }

    async fn fail_with(
        &mut self,
        active: ActiveFile,
        code: ErrorCode,
        reason: &'static str,
    ) -> Flow {
        let index = active.index;
        let _ = self
            .send(ControlFrame::FileFailed(FileFailed {
                session_id: self.session_id(),
                transfer_generation: self.generation(),
                file_index: index,
                error_code: code,
                reason: Some(reason.to_owned()),
            }))
            .await;
        self.discard_active(active).await;
        Flow::Stop
    }
}

/// 保护尚未登记进 `StagingStore` 的新建 `.part` 与首份快照：任一步失败或被取消时立即清理。
struct UnregisteredPartGuard {
    file: Option<File>,
    part_path: Option<PathBuf>,
    meta_path: Option<PathBuf>,
}

impl UnregisteredPartGuard {
    fn take_file(&mut self) -> Option<File> {
        self.file.take()
    }

    fn disarm(&mut self) {
        self.part_path = None;
        self.meta_path = None;
    }
}

impl Drop for UnregisteredPartGuard {
    fn drop(&mut self) {
        drop(self.file.take());
        if let Some(part_path) = self.part_path.take() {
            let _ = fs::remove_file(part_path);
        }
        if let Some(meta_path) = self.meta_path.take() {
            let _ = fs::remove_file(meta_path);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_fresh_entry(
    dest_dir: &Path,
    relative_parent: &Path,
    desired: &str,
    meta_dir: &Path,
    session_id: SessionId,
    manifest_id: Hex64,
    index: u32,
    requested_rel_path: String,
    size: u64,
    chunk_size: u32,
    blake3_root: Hex64,
    key: MetaKey,
) -> Result<(ActiveFile, PathBuf), NetError> {
    let parent = ensure_safe_parent(dest_dir, relative_parent)?;
    let (part_path, handle) = gridyard_fs_atomic::create_staging(&parent, desired)
        .map_err(|_| NetError::io("staging_create_failed"))?;
    let mut guard = UnregisteredPartGuard {
        file: Some(handle),
        part_path: Some(part_path.clone()),
        meta_path: None,
    };
    let meta_id = random_hex32().map_err(|_| NetError::io("rng_unavailable"))?;
    let meta = PartMeta {
        version: 1,
        session_id,
        manifest_id,
        file_index: index,
        file_size: size,
        chunk_size,
        blake3_root,
        meta_id: meta_id.clone(),
        part_path: part_path.to_string_lossy().into_owned(),
        verified_offset: 0,
        chunk_hashes: Vec::new(),
        created_at_ms: now_ms(),
        updated_at_ms: now_ms(),
    };
    let meta_path = write_snapshot(meta_dir, &meta, 1, None)
        .map_err(|_| NetError::io("meta_snapshot_failed"))?;
    guard.meta_path = Some(meta_path.clone());
    let file = guard.take_file();
    guard.disarm();
    let active = ActiveFile {
        index,
        rel_path: requested_rel_path,
        size,
        chunk_size,
        blake3_root,
        part_path,
        file,
        written: 0,
        hashes: Vec::new(),
        meta_id,
        seq: 1,
        meta_path: Some(meta_path),
        key,
    };
    Ok((active, parent))
}

#[cfg(test)]
mod write_error_tests {
    use std::collections::{HashMap, HashSet};
    use std::fs;
    use std::path::Path;

    use super::{Planned, io_code, plan_empty_dirs, prepare_fresh_entry};
    use crate::transfer::meta::random_hex32;
    use gridyard_proto::error_code::ErrorCode;
    use gridyard_proto::json_scalar::{Hex64, SessionId};

    #[test]
    fn saved_empty_directories_remain_saved_in_resume_plan() {
        let saved = HashSet::from([2]);
        let mut plan = HashMap::new();
        plan_empty_dirs(&mut plan, [2, 3], &saved);

        assert!(matches!(plan.get(&2), Some(Planned::Saved)));
        assert!(matches!(plan.get(&3), Some(Planned::Fresh)));
    }

    #[test]
    fn storage_full_and_write_zero_map_to_disk_full() {
        assert_eq!(
            io_code(&std::io::Error::from(std::io::ErrorKind::StorageFull)),
            ErrorCode::DiskFull
        );
        assert_eq!(
            io_code(&std::io::Error::from(std::io::ErrorKind::WriteZero)),
            ErrorCode::DiskFull
        );
    }

    #[test]
    fn fresh_part_cleanup_guard_removes_part_when_snapshot_fails() {
        let root = std::env::temp_dir().join(format!(
            "gridyard-receiver-fresh-cleanup-{}-{}",
            std::process::id(),
            random_hex32().unwrap()
        ));
        let dest = root.join("dest");
        fs::create_dir_all(&dest).unwrap();
        // 把 meta_dir 做成普通文件，使 write_snapshot 确定性失败。
        let bad_meta_dir = root.join("not-a-dir");
        fs::write(&bad_meta_dir, b"blocker").unwrap();
        let sid = SessionId::from_bytes([9; 16]);
        let mid = Hex64::from_bytes([8; 32]);
        let err = prepare_fresh_entry(
            &dest,
            Path::new(""),
            "payload.bin",
            &bad_meta_dir,
            sid,
            mid,
            0,
            "payload.bin".to_owned(),
            1024,
            4096,
            Hex64::from_bytes([7; 32]),
            (sid, mid, 0),
        )
        .err()
        .expect("snapshot write failure must fail preparation");
        assert_eq!(err.detail, "meta_snapshot_failed");
        let dest_entries: Vec<_> = fs::read_dir(&dest).unwrap().collect();
        assert!(
            dest_entries.is_empty(),
            "failed initial snapshot must leave zero unregistered .part files"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
