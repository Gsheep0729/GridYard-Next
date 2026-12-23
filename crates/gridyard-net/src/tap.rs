// SPDX-License-Identifier: MIT OR Apache-2.0
//! 出站明文帧记录器（`OutboundTap`）。
//!
//! 通过 `NetConfig::outbound_tap` 显式注入；`None` 时零记录（无全局收集器），供 `gridyard-core` 的
//! 12 选 10 隔离测试断言「发往任一接收方的全部报文零他机 `peer_id` / 公钥 / 地址 / 设备名 / 群组规模披露」。
//!
//! 记录内容：每个 `31 B` 流头的原始字节；每个控制帧的 `(MsgType 码, 载荷字节)`；`DataChunk` 只记
//! `(file_index, uncompressed_offset, uncompressed_len, flags)` 摘要，**不记字节体**。每条记录标注对端
//! `peer_id` 与路径层级。

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use gridyard_proto::control::LinkTier;
use gridyard_proto::data::DataChunkHeader;

use crate::api::PeerId;

/// 记录条数上限（防止长跑测试无界增长）。
const MAX_TAP_RECORDS: usize = 200_000;

/// 一条出站记录的内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordedKind {
    /// `31 B` 流头原始字节。
    StreamHeader(Vec<u8>),
    /// 控制帧：`MsgType` 码与载荷（不含 `10 B` 帧头）。
    Control {
        /// 冻结的 MsgType 数值码。
        msg_type: u16,
        /// JSON 原始字节，不含帧头。
        payload: Vec<u8>,
    },
    /// `DataChunk` 摘要（不记字节体）。
    DataChunk {
        /// 文件条目序号。
        file_index: u32,
        /// 未压缩偏移。
        uncompressed_offset: u64,
        /// 未压缩字节数。
        uncompressed_len: u32,
        /// 帧 Flags。
        flags: u16,
    },
}

/// 一条出站明文记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedFrame {
    /// 对端标识。
    pub peer: PeerId,
    /// 路径层级。
    pub path_tier: LinkTier,
    /// 记录内容。
    pub kind: RecordedKind,
}

impl RecordedFrame {
    /// 控制帧载荷文本（非控制帧为 `None`）；`lossy` 仅供测试做子串检索。
    #[must_use]
    pub fn payload_text(&self) -> Option<String> {
        match &self.kind {
            RecordedKind::Control { payload, .. } => {
                Some(String::from_utf8_lossy(payload).into_owned())
            }
            _ => None,
        }
    }
}

/// 出站明文帧记录器：经 `Arc` 注入 `NetConfig::outbound_tap`。
#[derive(Debug, Default)]
pub struct OutboundTap {
    records: Mutex<Vec<RecordedFrame>>,
    dropped_records: AtomicU64,
}

// 两份配置仅在引用同一个记录器时相等；不比较会变化的记录内容。
impl PartialEq for OutboundTap {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Eq for OutboundTap {}

impl OutboundTap {
    /// 新建空记录器。
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 记录一条。
    pub(crate) fn record(&self, frame: RecordedFrame) {
        let Ok(mut records) = self.records.lock() else {
            self.dropped_records.fetch_add(1, Ordering::Relaxed);
            return;
        };
        if records.len() >= MAX_TAP_RECORDS {
            self.dropped_records.fetch_add(1, Ordering::Relaxed);
            return;
        }
        records.push(frame);
    }

    /// 因容量上限或锁异常而未记录的条数；审计方不得把截断当作零披露。
    #[must_use]
    pub fn dropped_count(&self) -> u64 {
        self.dropped_records.load(Ordering::Relaxed)
    }

    /// 发往指定对端的全部记录（按发出顺序）。
    #[must_use]
    pub fn frames_for(&self, peer_id: &PeerId) -> Vec<RecordedFrame> {
        self.records
            .lock()
            .map(|records| {
                records
                    .iter()
                    .filter(|r| r.peer == *peer_id)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 全部记录数。
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.lock().map(|r| r.len()).unwrap_or(0)
    }

    /// 是否为空。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// 写出任务侧的显式可选记录器句柄。
#[derive(Debug, Clone)]
pub(crate) struct TapContext {
    /// 记录器。
    pub tap: Option<std::sync::Arc<OutboundTap>>,
    /// 对端标识。
    pub peer: PeerId,
    /// 路径层级。
    pub tier: LinkTier,
}

impl TapContext {
    /// 记录流头。
    pub(crate) fn record_header(
        &self,
        bytes: &[u8; gridyard_proto::stream_header::STREAM_HEADER_LEN],
    ) {
        if let Some(tap) = &self.tap {
            tap.record(RecordedFrame {
                peer: self.peer,
                path_tier: self.tier,
                kind: RecordedKind::StreamHeader(bytes.to_vec()),
            });
        }
    }

    /// 记录一帧。
    pub(crate) fn record_frame(
        &self,
        msg_type: gridyard_proto::msg_type::MsgType,
        flags: u16,
        payload: &[u8],
    ) {
        let Some(tap) = &self.tap else {
            return;
        };
        let kind = match msg_type {
            gridyard_proto::msg_type::MsgType::DataChunk => {
                match DataChunkHeader::decode(payload) {
                    Ok(header) => RecordedKind::DataChunk {
                        file_index: header.file_index,
                        uncompressed_offset: header.uncompressed_offset,
                        uncompressed_len: header.uncompressed_len,
                        flags,
                    },
                    Err(_) => RecordedKind::Control {
                        msg_type: msg_type.to_u16(),
                        payload: Vec::new(),
                    },
                }
            }
            _ => RecordedKind::Control {
                msg_type: msg_type.to_u16(),
                payload: payload.to_vec(),
            },
        };
        tap.record(RecordedFrame {
            peer: self.peer,
            path_tier: self.tier,
            kind,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gridyard_proto::control::LinkTier;

    #[test]
    fn none_context_is_zero_record_and_cap_drops_are_visible() {
        let peer = PeerId::from_bytes([0x11; 32]);
        let none = TapContext {
            tap: None,
            peer,
            tier: LinkTier::Tier0Direct,
        };
        none.record_header(&[0u8; gridyard_proto::stream_header::STREAM_HEADER_LEN]);
        none.record_frame(gridyard_proto::msg_type::MsgType::Hello, 0, b"{}");
        let tap = OutboundTap::new();
        assert!(tap.is_empty());
        assert_eq!(tap.dropped_count(), 0);
        for _ in 0..200_001 {
            tap.record(RecordedFrame {
                peer,
                path_tier: LinkTier::Tier0Direct,
                kind: RecordedKind::Control {
                    msg_type: gridyard_proto::msg_type::MsgType::Hello.to_u16(),
                    payload: Vec::new(),
                },
            });
        }
        assert_eq!(tap.len(), 200_000);
        assert_eq!(tap.dropped_count(), 1);
    }
}
