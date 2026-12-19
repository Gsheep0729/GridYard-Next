// SPDX-License-Identifier: MIT OR Apache-2.0
//! 帧级闸门：把 R4（流类型 × 帧类型白名单）、`DEC-016` 帧级守卫与 §8 代次闸门组合成一次调用。
//!
//! 接收侧典型次序：`FrameDecoder::read_frame` → [`StreamHeader::validate`]（得到 [`StreamBinding`]）→
//! [`FrameGate::check_frame`] → [`FrameGate::decode_control`] →
//! [`SessionRegistry::ingest_control_frame`] / [`SessionRegistry::ingest_chunk`]。
//!
//! [`StreamHeader::validate`]: crate::stream_header::StreamHeader::validate
//! [`SessionRegistry::ingest_control_frame`]: crate::generation::SessionRegistry::ingest_control_frame
//! [`SessionRegistry::ingest_chunk`]: crate::generation::SessionRegistry::ingest_chunk

use crate::chat_guard::RelayChatGuard;
use crate::control::ControlFrame;
use crate::error::ProtoError;
use crate::frame::Frame;
use crate::generation::SessionRegistry;
use crate::stream_header::StreamBinding;

/// 一次连接 ingress 的可变上下文。
pub struct FrameGate<'a> {
    /// 协商后的 `Ver`（`FrameDecoder::read_frame` 已按它校验帧头）。
    pub negotiated_ver: u16,
    /// 连接级 `DEC-016` 守卫。
    pub chat_guard: &'a mut RelayChatGuard,
    /// 传输会话登记表。
    pub sessions: &'a mut SessionRegistry,
}

impl<'a> FrameGate<'a> {
    /// 组合闸门。
    pub const fn new(
        negotiated_ver: u16,
        chat_guard: &'a mut RelayChatGuard,
        sessions: &'a mut SessionRegistry,
    ) -> Self {
        Self {
            negotiated_ver,
            chat_guard,
            sessions,
        }
    }

    /// 对一整帧执行：R4 白名单 → `DEC-016` 帧级守卫 →（`FileData` 流）§8 代次闸门。
    pub fn check_frame(
        &mut self,
        binding: &StreamBinding,
        frame: &Frame,
    ) -> Result<(), ProtoError> {
        // R4：流类型 × 帧类型白名单。
        if !binding.header.kind.allows(frame.header.msg_type) {
            return Err(ProtoError::violation("frame_type_not_allowed_on_stream"));
        }
        // DEC-016 守卫 3（帧级）：中继路径上的 ChatMsg/ChatAck → 丢弃并计数。
        self.chat_guard
            .check_frame(frame.header.msg_type, Some(frame.payload.len()))?;
        // §8：FileData 流头已绑定的 (session_id, transfer_generation) 对每一帧再次核对。
        if let Some((session_id, generation)) = binding.transfer {
            self.sessions.check(&session_id, generation)?;
        }
        Ok(())
    }

    /// 把已过闸门的帧载荷解码为控制帧（`DataChunk` 不在此列）。
    pub fn decode_control(
        &self,
        frame: &Frame,
        tls_rpk: &[u8; 32],
    ) -> Result<ControlFrame, ProtoError> {
        ControlFrame::from_frame(frame, tls_rpk)
    }
}
