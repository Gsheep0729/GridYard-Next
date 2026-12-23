// SPDX-License-Identifier: MIT OR Apache-2.0
//! 发送入口：准备好的清单逐条串行发送，收到阶段④回执才算完成。
//! 只接受已建立并授权的连接端口；重开时按对端回执回放已确认前缀，再从块边界续发。

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;

use gridyard_proto::control::{
    Cancel, ControlFrame, EmptyDirOffer, ErrorFrame, FileEnd, FileOffer, TransferDone,
};
use gridyard_proto::data::{DataChunkHeader, chunk_count};
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::frame::{FLAG_COMPRESSED_ZSTD, FLAG_LAST_CHUNK};
use gridyard_proto::msg_type::MsgType;
use gridyard_proto::state_machine::{TransferEvent, TransferState};
use tokio_util::sync::CancellationToken;

use super::{ACK_TIMEOUT, LocalEntry, SendPlan};
use crate::api::{NetEvent, ResetEntry, TransferUpdate};
use crate::error::NetError;
use crate::link::OutFrame;
use crate::node::{HubMsg, NodeCtx};
use crate::session::{TransferInbound, TransferPort};

/// 节点完成清单准备及连接登记后交给发送任务的参数。
pub(crate) struct SenderArgs {
    pub ctx: Arc<NodeCtx>,
    pub plan: SendPlan,
    pub port: TransferPort,
    pub cancel: CancellationToken,
}

/// 全部任务归入节点 tracker；本任务显式注销传输端口后才结束。
pub(crate) fn spawn_sender(ctx: Arc<NodeCtx>, mut args: SenderArgs) {
    let tracker = Arc::clone(&ctx.tracker);
    args.ctx = Arc::clone(&ctx);
    tracker.spawn(async move {
        let session_id = args.port.session_id;
        let generation = args.port.generation;
        let result = args.run().await;
        let terminal = args.close_is_terminal(&result).await;
        if let Err(error) = result {
            let frame = if args.cancel.is_cancelled() && !ctx.cancel.is_cancelled() {
                ControlFrame::Cancel(Cancel {
                    session_id,
                    transfer_generation: generation,
                    reason: Some("cancelled_locally".to_owned()),
                })
            } else {
                ControlFrame::Error(ErrorFrame {
                    session_id: Some(session_id),
                    transfer_generation: Some(generation),
                    error_code: error.code,
                    detail: Some(error.detail),
                })
            };
            if !ctx.cancel.is_cancelled() {
                let _ = args.port.send_control(frame).await;
            }
        }
        args.port.detach().await;
        let _ = ctx.hub_tx.try_send(HubMsg::TransferClosed {
            session_id,
            generation,
            terminal,
        });
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResumeAction {
    FromStart,
    FromOffset { offset: u64, start_chunk: u64 },
    Skip,
}

fn empty_dir_saved(offsets: &HashMap<u32, u64>, file_index: u32) -> bool {
    offsets.get(&file_index) == Some(&0)
}

fn resume_action(size: u64, chunk_size: u32, offset: u64) -> Result<ResumeAction, NetError> {
    if offset > size || (offset < size && !offset.is_multiple_of(u64::from(chunk_size))) {
        return Err(NetError::violation("invalid_resume_offset"));
    }
    if offset == size {
        Ok(ResumeAction::Skip)
    } else if offset == 0 {
        Ok(ResumeAction::FromStart)
    } else {
        Ok(ResumeAction::FromOffset {
            offset,
            start_chunk: offset / u64::from(chunk_size),
        })
    }
}

impl SenderArgs {
    async fn close_is_terminal(&self, result: &Result<(), NetError>) -> bool {
        let cancelled = self.cancel.is_cancelled() && !self.ctx.cancel.is_cancelled();
        let (state, changed) = {
            let mut sessions = self.ctx.sessions.lock().await;
            let mut changed = None;
            if sessions.highest_generation(&self.port.session_id) == Some(self.port.generation)
                && sessions.state(&self.port.session_id) == Some(TransferState::Interrupted)
            {
                // Interrupt clears the active generation. Queue/replay errors from the old link
                // must not turn it into Failed; an explicit cancellation or real business failure
                // still closes it permanently, even if that cause races Link::finish.
                let event = if cancelled {
                    Some(TransferEvent::Cancel)
                } else if result.as_ref().is_err_and(|error| {
                    !matches!(
                        error.code,
                        ErrorCode::PeerDisconnected | ErrorCode::StaleGeneration
                    )
                }) {
                    Some(TransferEvent::Error)
                } else {
                    None
                };
                if let Some(event) = event
                    && let Some(machine) = sessions.machine_mut(&self.port.session_id)
                    && let Ok(applied) = machine.apply(event)
                {
                    changed = Some((applied.to, machine.counts()));
                }
            }
            (sessions.state(&self.port.session_id), changed)
        };
        if let Some((state, counts)) = changed {
            self.ctx
                .emit(NetEvent::TransferChanged {
                    update: TransferUpdate::StateChanged {
                        session_id: self.port.session_id,
                        state,
                        counts,
                        error: if cancelled {
                            None
                        } else {
                            result.as_ref().err().cloned()
                        },
                    },
                })
                .await;
        }
        match state {
            Some(state) if state.is_terminal() => true,
            Some(TransferState::Interrupted) => false,
            _ => match result {
                Ok(()) => true,
                Err(_) if self.cancel.is_cancelled() => !self.ctx.cancel.is_cancelled(),
                Err(error) => error.code != ErrorCode::PeerDisconnected,
            },
        }
    }

    async fn next_frame(&mut self) -> Result<ControlFrame, NetError> {
        let event = tokio::select! {
            biased;
            _ = self.cancel.cancelled() => return Err(NetError::io("transfer_cancelled")),
            event = tokio::time::timeout(ACK_TIMEOUT, self.port.recv()) =>
                event.map_err(|_| NetError::io("transfer_ack_timeout"))?,
        };
        match event {
            TransferInbound::Frame(ControlFrame::Error(error)) => {
                Err(NetError::new(error.error_code, "peer_transfer_error"))
            }
            TransferInbound::Frame(ControlFrame::FileFailed(error)) => {
                Err(NetError::new(error.error_code, "peer_file_failed"))
            }
            TransferInbound::Frame(ControlFrame::Cancel(_) | ControlFrame::Reject(_)) => {
                Err(NetError::io("peer_transfer_stopped"))
            }
            TransferInbound::Frame(frame) => Ok(frame),
            TransferInbound::Violation { error, .. } | TransferInbound::LinkGone { error } => {
                Err(error)
            }
            TransferInbound::Chunk { .. } => {
                Err(NetError::violation("unexpected_inbound_chunk_at_sender"))
            }
        }
    }

    async fn run(&mut self) -> Result<(), NetError> {
        let request = self
            .plan
            .transfer_req(self.port.session_id, self.port.generation)?;
        self.port
            .send_control(ControlFrame::TransferReq(request))
            .await?;
        let offsets: HashMap<u32, u64> = match self.next_frame().await? {
            ControlFrame::TransferRsp(response) if response.accepted => response
                .resume_offsets
                .into_iter()
                .map(|offset| (offset.file_index, offset.verified_uncompressed_offset))
                .collect(),
            ControlFrame::TransferRsp(response) => {
                return Err(NetError::new(
                    response.error_code.unwrap_or(ErrorCode::ProtocolViolation),
                    "transfer_rejected",
                ));
            }
            _ => return Err(NetError::violation("expected_transfer_response")),
        };
        if offsets.keys().any(|index| {
            !self.plan.files.iter().any(|file| file.index == *index)
                && !self
                    .plan
                    .core
                    .empty_dirs
                    .iter()
                    .any(|directory| directory.index == *index)
        }) {
            return Err(NetError::violation("resume_offset_unknown_entry"));
        }
        let mut resume_offsets = Vec::new();
        for entry in &self.plan.files {
            if let Some(offset) = offsets.get(&entry.index).copied() {
                resume_action(entry.size, entry.chunk_size, offset)?;
                resume_offsets.push(gridyard_proto::control::ResumeOffset {
                    file_index: entry.index,
                    verified_uncompressed_offset: offset,
                });
            }
            if !SendPlan::source_unchanged(entry) {
                return Err(NetError::new(
                    ErrorCode::ManifestMismatch,
                    "source_metadata_changed",
                ));
            }
        }
        for directory in &self.plan.core.empty_dirs {
            if let Some(offset) = offsets.get(&directory.index).copied() {
                if offset != 0 {
                    return Err(NetError::violation("invalid_empty_dir_resume_offset"));
                }
                resume_offsets.push(gridyard_proto::control::ResumeOffset {
                    file_index: directory.index,
                    verified_uncompressed_offset: 0,
                });
            }
        }
        if !resume_offsets.is_empty() {
            self.ctx
                .emit(NetEvent::TransferChanged {
                    update: TransferUpdate::Resumed {
                        session_id: self.port.session_id,
                        transfer_generation: self.port.generation,
                        resume_offsets: resume_offsets.clone(),
                        reset_from_zero: Vec::<ResetEntry>::new(),
                    },
                })
                .await;
        }
        for entry in self.plan.files.clone() {
            let offset = offsets.get(&entry.index).copied();
            self.send_file(entry, offset).await?;
        }
        for directory in self.plan.core.empty_dirs.clone() {
            if empty_dir_saved(&offsets, directory.index) {
                continue;
            }
            self.port
                .send_control(ControlFrame::EmptyDirOffer(EmptyDirOffer {
                    session_id: self.port.session_id,
                    transfer_generation: self.port.generation,
                    file_index: directory.index,
                    rel_path: directory.rel_path,
                }))
                .await?;
            self.verify_ack(directory.index).await?;
        }
        self.port
            .send_control(ControlFrame::TransferDone(TransferDone {
                session_id: self.port.session_id,
                transfer_generation: self.port.generation,
            }))
            .await?;
        match self.next_frame().await? {
            ControlFrame::TransferDoneAck(ack) if ack.ok => Ok(()),
            ControlFrame::TransferDoneAck(ack) => Err(NetError::new(
                ack.error_code.unwrap_or(ErrorCode::IoError),
                "transfer_done_rejected",
            )),
            _ => Err(NetError::violation("expected_transfer_done_ack")),
        }
    }

    async fn verify_ack(&mut self, index: u32) -> Result<(), NetError> {
        match self.next_frame().await? {
            ControlFrame::FileVerifyAck(ack) if ack.file_index == index && ack.verified => Ok(()),
            ControlFrame::FileVerifyAck(ack) if ack.file_index == index => Err(NetError::new(
                ack.error_code.unwrap_or(ErrorCode::DigestMismatch),
                "file_verify_rejected",
            )),
            _ => Err(NetError::violation("expected_file_verify_ack")),
        }
    }

    async fn send_file(
        &mut self,
        entry: LocalEntry,
        resume_offset: Option<u64>,
    ) -> Result<(), NetError> {
        let source = entry.clone();
        let unchanged = self
            .ctx
            .tracker
            .blocking(move || Ok(SendPlan::source_unchanged(&source)))
            .await?;
        if !unchanged {
            return Err(NetError::new(
                ErrorCode::ManifestMismatch,
                "source_metadata_changed",
            ));
        }
        // `None` means this entry was not advertised as resumable; a fresh zero-byte file
        // must still go through `FileOffer`/`FileEnd` rather than being mistaken for `Skip`.
        let action = match resume_offset {
            Some(offset) => resume_action(entry.size, entry.chunk_size, offset)?,
            None => ResumeAction::FromStart,
        };
        let file_offer = ControlFrame::FileOffer(FileOffer {
            session_id: self.port.session_id,
            transfer_generation: self.port.generation,
            file_index: entry.index,
            rel_path: entry.rel_path.clone(),
            size: entry.size,
            blake3_root: entry.blake3_root,
            chunk_size: entry.chunk_size,
        });
        if matches!(action, ResumeAction::Skip) {
            // 已发布条目已由 Interrupted → TransferReq 的状态机保留，线上与本地均跳过。
            return Ok(());
        }
        self.port.send_control(file_offer).await?;
        let start_offset = match action {
            ResumeAction::FromStart => 0,
            ResumeAction::FromOffset { offset, .. } => offset,
            ResumeAction::Skip => entry.size,
        };
        if start_offset > 0 {
            self.replay_chunks(&entry, start_offset).await?;
        }
        let writer = if entry.size == 0 {
            None
        } else {
            Some(self.port.open_data().await?)
        };
        let mut offset = start_offset;
        while offset < entry.size {
            let plaintext = self.read_chunk(&entry, offset).await?;
            let digest = DataChunkHeader::hash_of(&plaintext);
            let index = (offset / u64::from(entry.chunk_size)) as usize;
            if entry.chunk_hashes.get(index) != Some(&digest) {
                return Err(NetError::new(
                    ErrorCode::ManifestMismatch,
                    "source_content_changed",
                ));
            }
            let header = DataChunkHeader {
                file_index: entry.index,
                uncompressed_offset: offset,
                uncompressed_len: plaintext.len() as u32,
                chunk_blake3: digest,
            };
            self.port
                .replay_chunk(header, plaintext.clone(), entry.size)
                .await?;
            let compress = matches!(
                self.port.path_tier,
                gridyard_proto::control::LinkTier::Tier2PeerRelay
                    | gridyard_proto::control::LinkTier::Tier3ServerRelay
            ) && !entry.skip_compression;
            let body = self
                .ctx
                .tracker
                .blocking(move || {
                    if compress {
                        Ok(gridyard_proto::compress::compress_chunk(&plaintext)?)
                    } else {
                        Ok(gridyard_proto::compress::ChunkBody::Raw(plaintext))
                    }
                })
                .await?;
            let mut flags = if matches!(&body, gridyard_proto::compress::ChunkBody::Zstd(_)) {
                FLAG_COMPRESSED_ZSTD
            } else {
                0
            };
            offset += u64::from(header.uncompressed_len);
            if offset == entry.size {
                flags |= FLAG_LAST_CHUNK;
            }
            let mut payload = header.encode().to_vec();
            payload.extend(body.into_body());
            let writer = writer
                .as_ref()
                .ok_or_else(|| NetError::io("data_writer_missing"))?;
            tokio::select! {
                biased;
                _ = self.cancel.cancelled() => return Err(NetError::io("transfer_cancelled")),
                result = writer.send(OutFrame { msg_type: MsgType::DataChunk, flags, payload }) => result?,
            }
        }
        drop(writer);
        self.port
            .send_control(ControlFrame::FileEnd(FileEnd {
                session_id: self.port.session_id,
                transfer_generation: self.port.generation,
                file_index: entry.index,
                chunk_count: chunk_count(entry.size, entry.chunk_size)?,
            }))
            .await?;
        self.verify_ack(entry.index).await
    }

    async fn read_chunk(&self, entry: &LocalEntry, offset: u64) -> Result<Vec<u8>, NetError> {
        let source = entry.clone();
        let length = (entry.size - offset).min(u64::from(entry.chunk_size)) as usize;
        self.ctx
            .tracker
            .blocking(move || {
                let mut file =
                    File::open(&source.path).map_err(|_| NetError::io("source_open_failed"))?;
                file.seek(SeekFrom::Start(offset))
                    .map_err(|_| NetError::io("source_seek_failed"))?;
                let mut bytes = vec![0u8; length];
                file.read_exact(&mut bytes)
                    .map_err(|_| NetError::io("source_read_failed"))?;
                Ok(bytes)
            })
            .await
    }

    async fn replay_chunks(&self, entry: &LocalEntry, end: u64) -> Result<(), NetError> {
        let mut offset = 0u64;
        while offset < end {
            let plaintext = self.read_chunk(entry, offset).await?;
            let digest = DataChunkHeader::hash_of(&plaintext);
            let index = (offset / u64::from(entry.chunk_size)) as usize;
            if entry.chunk_hashes.get(index) != Some(&digest) {
                return Err(NetError::new(
                    ErrorCode::ManifestMismatch,
                    "source_content_changed",
                ));
            }
            let header = DataChunkHeader {
                file_index: entry.index,
                uncompressed_offset: offset,
                uncompressed_len: plaintext.len() as u32,
                chunk_blake3: digest,
            };
            self.port
                .replay_chunk(header, plaintext, entry.size)
                .await?;
            offset += u64::from(header.uncompressed_len);
        }
        if offset != end {
            return Err(NetError::violation("resume_offset_not_chunk_boundary"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{ResumeAction, resume_action};

    #[test]
    fn resume_offset_maps_to_start_chunk_index() {
        assert_eq!(
            resume_action(5 * 1_048_576, 1_048_576, 2 * 1_048_576),
            Ok(ResumeAction::FromOffset {
                offset: 2 * 1_048_576,
                start_chunk: 2,
            })
        );
    }

    #[test]
    fn whole_file_resume_offset_skips_file_offer() {
        assert_eq!(
            resume_action(5 * 1_048_576, 1_048_576, 5 * 1_048_576),
            Ok(ResumeAction::Skip)
        );
    }

    #[test]
    fn previously_saved_empty_directory_is_not_offered_again() {
        let offsets = HashMap::from([(3, 0), (4, 65_536)]);
        assert!(super::empty_dir_saved(&offsets, 3));
        assert!(!super::empty_dir_saved(&offsets, 4));
        assert!(!super::empty_dir_saved(&offsets, 5));
    }

    #[test]
    fn non_aligned_resume_offset_is_rejected() {
        assert!(resume_action(5 * 1_048_576, 1_048_576, 1_048_577).is_err());
        assert!(resume_action(5 * 1_048_576, 1_048_576, 6 * 1_048_576).is_err());
    }
}
