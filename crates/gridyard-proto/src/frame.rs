// SPDX-License-Identifier: MIT OR Apache-2.0
//! 帧头（规格 01 §2）：`10 B` 大端 `Ver(2)|Type(2)|Flags(2)|Len(4)`，无帧魔数。
//!
//! 解码次序与拒收码（任一步失败即停止，绝不进入下一步）：
//! 1. 读满 `10 B`（不足即流失同步，丢弃半帧状态）；
//! 2. 校验 `Ver`（`Hello` 只校验主版本 `0x02`，其余须等于协商值）→ `UnsupportedVersion`；
//! 3. 解析 `Type`（未分配码位 → `InvalidMsgType`）；
//! 4. 校验 `Flags`（保留位/非法位 → `ProtocolViolation`）；
//! 5. **先校验 `Len` 再分配内存**（超上限 → `PayloadTooLarge`；`DataChunk Len < 48` → `ProtocolViolation`）；
//! 6. 通过后才分配 `Len` 字节并读入载荷。
//!
//! [`FrameDecoder`] 按 `Read` 增量读帧：读到合法头之前**不按 `Len` 分配任何缓冲**；半帧或任一拒收
//! 即置流失同步态，后续调用直接返回 [`ProtoError::StreamDesync`]，绝不在失同步流上续读。

use std::io::Read;

use crate::error::ProtoError;
use crate::msg_type::MsgType;

pub use crate::msg_type::{
    MAX_CONTROL_PAYLOAD, MAX_DATA_PAYLOAD, MAX_PROBE_PAYLOAD, MAX_RELAY_CONTROL_PAYLOAD,
};

/// 帧头字节数。
pub const FRAME_HEADER_LEN: usize = 10;
/// `Ver` 高字节主版本。
pub const PROTO_MAJOR: u8 = 0x02;
/// `v1.0` 的 `Ver`（次版本恒为 `0x00`）。
pub const PROTO_VER_1_0: u16 = 0x0200;
/// `Flags.bit0`：`COMPRESSED_ZSTD`（仅 `DataChunk` 可置位）。
pub const FLAG_COMPRESSED_ZSTD: u16 = 0x0001;
/// `Flags.bit1`：`LAST_CHUNK`（仅 `DataChunk` 可置位）。
pub const FLAG_LAST_CHUNK: u16 = 0x0002;
/// 已定义的 `Flags` 位（`bit0 | bit1`）。
pub const FLAG_DEFINED_MASK: u16 = FLAG_COMPRESSED_ZSTD | FLAG_LAST_CHUNK;
/// `Flags.bit2..15` 保留，必须为 0。
pub const FLAG_RESERVED_MASK: u16 = !FLAG_DEFINED_MASK;
/// `DataChunk` 定长子头长度。
pub const DATA_CHUNK_SUBHEADER_LEN: usize = 48;
/// `DataChunk` 定长子头长度（`u32` 形式，用于与 `Len` 比较）。
pub const MIN_DATA_CHUNK_PAYLOAD: u32 = 48;

/// 仅完成字节解析的原始帧头（未对照协商值、未确认码位）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawFrameHeader {
    /// 原始 `Ver`。
    pub ver: u16,
    /// 原始 `Type` 码位。
    pub msg_type: u16,
    /// 原始 `Flags`。
    pub flags: u16,
    /// 原始 `Len`（载荷字节数）。
    pub len: u32,
}

impl RawFrameHeader {
    /// 解析 `10 B`；长度不足 → `BadFrameHeader`。
    pub fn decode(bytes: &[u8]) -> Result<Self, ProtoError> {
        let raw: [u8; FRAME_HEADER_LEN] = bytes
            .get(..FRAME_HEADER_LEN)
            .and_then(|s| <[u8; FRAME_HEADER_LEN]>::try_from(s).ok())
            .ok_or(ProtoError::BadFrameHeader)?;
        Ok(Self::decode_exact(raw))
    }

    /// 解析定长 `10 B`。
    pub fn decode_exact(raw: [u8; FRAME_HEADER_LEN]) -> Self {
        Self {
            ver: u16::from_be_bytes([raw[0], raw[1]]),
            msg_type: u16::from_be_bytes([raw[2], raw[3]]),
            flags: u16::from_be_bytes([raw[4], raw[5]]),
            len: u32::from_be_bytes([raw[6], raw[7], raw[8], raw[9]]),
        }
    }

    /// 大端 `10 B` 编码。
    pub fn encode(&self) -> [u8; FRAME_HEADER_LEN] {
        let mut out = [0u8; FRAME_HEADER_LEN];
        out[0..2].copy_from_slice(&self.ver.to_be_bytes());
        out[2..4].copy_from_slice(&self.msg_type.to_be_bytes());
        out[4..6].copy_from_slice(&self.flags.to_be_bytes());
        out[6..10].copy_from_slice(&self.len.to_be_bytes());
        out
    }
}

/// 已校验的帧头（六步解码次序全部通过）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameHeader {
    /// 等于协商值的 `Ver`（`Hello` 帧仅保证主版本为 `0x02`）。
    pub ver: u16,
    /// 已分配的帧类型。
    pub msg_type: MsgType,
    /// 已校验的 `Flags`。
    pub flags: u16,
    /// 不超过该类型上限的 `Len`。
    pub len: u32,
}

impl FrameHeader {
    /// 发送端构造并校验（`Ver` 须等于协商值；`Len` 与 `Flags` 须满足六步规则）。
    pub fn new(ver: u16, msg_type: MsgType, flags: u16, len: u32) -> Result<Self, ProtoError> {
        Self::validate(
            &RawFrameHeader {
                ver,
                msg_type: msg_type.to_u16(),
                flags,
                len,
            },
            ver,
        )
    }

    /// 按规格 01 §2「解码次序与拒收码」六步校验原始帧头。
    ///
    /// `negotiated_ver` 为协商值；协商完成前（首条 `Control` 流上的 `Hello`）可传 [`PROTO_VER_1_0`]。
    /// 本函数不分配任何内存。
    pub fn validate(raw: &RawFrameHeader, negotiated_ver: u16) -> Result<Self, ProtoError> {
        // 步骤 2：Ver。
        let is_hello = raw.msg_type == MsgType::Hello.to_u16();
        let ver_ok = if is_hello {
            raw.ver >> 8 == u16::from(PROTO_MAJOR)
        } else {
            raw.ver == negotiated_ver
        };
        if !ver_ok {
            return Err(ProtoError::UnsupportedVersion {
                expected: negotiated_ver,
                found: raw.ver,
            });
        }
        // 步骤 3：Type。
        let msg_type = MsgType::try_from(raw.msg_type)?;
        // 步骤 4：Flags。
        if raw.flags & FLAG_RESERVED_MASK != 0 {
            return Err(ProtoError::violation("reserved_flag_bits"));
        }
        if msg_type != MsgType::DataChunk && raw.flags != 0 {
            return Err(ProtoError::violation("flags_on_non_data_chunk"));
        }
        // 步骤 5：先校验 Len 再分配内存。
        let limit = msg_type.max_payload();
        if raw.len > limit {
            return Err(ProtoError::PayloadTooLarge {
                len: u64::from(raw.len),
                limit: u64::from(limit),
            });
        }
        if msg_type == MsgType::DataChunk && raw.len < MIN_DATA_CHUNK_PAYLOAD {
            return Err(ProtoError::violation("data_chunk_len_below_subheader"));
        }
        Ok(Self {
            ver: raw.ver,
            msg_type,
            flags: raw.flags,
            len: raw.len,
        })
    }

    /// 大端 `10 B` 编码。
    pub fn encode(&self) -> [u8; FRAME_HEADER_LEN] {
        RawFrameHeader {
            ver: self.ver,
            msg_type: self.msg_type.to_u16(),
            flags: self.flags,
            len: self.len,
        }
        .encode()
    }

    /// `Flags.bit0` 是否置位。
    pub const fn is_compressed(&self) -> bool {
        self.flags & FLAG_COMPRESSED_ZSTD != 0
    }

    /// `Flags.bit1` 是否置位。
    pub const fn is_last_chunk(&self) -> bool {
        self.flags & FLAG_LAST_CHUNK != 0
    }
}

/// 一整帧：已校验的帧头与 `Len` 字节载荷。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// 帧头。
    pub header: FrameHeader,
    /// 载荷（长度恒等于 `header.len`）。
    pub payload: Vec<u8>,
}

impl Frame {
    /// 发送端编码整帧：`payload` 的长度即 `Len`。
    pub fn encode(
        ver: u16,
        msg_type: MsgType,
        flags: u16,
        payload: &[u8],
    ) -> Result<Vec<u8>, ProtoError> {
        let len = u32::try_from(payload.len()).map_err(|_| ProtoError::PayloadTooLarge {
            len: u64::try_from(payload.len()).unwrap_or(u64::MAX),
            limit: u64::from(msg_type.max_payload()),
        })?;
        let header = FrameHeader::new(ver, msg_type, flags, len)?;
        let mut out = Vec::with_capacity(FRAME_HEADER_LEN + payload.len());
        out.extend_from_slice(&header.encode());
        out.extend_from_slice(payload);
        Ok(out)
    }
}

/// 按 `Read` 增量读帧的解码器：合法头之前零分配、零载荷读取；失同步后拒绝续读。
#[derive(Debug)]
pub struct FrameDecoder<R> {
    reader: R,
    desynced: bool,
}

impl<R> FrameDecoder<R> {
    /// 包裹一个读端。
    pub const fn new(reader: R) -> Self {
        Self {
            reader,
            desynced: false,
        }
    }

    /// 是否已流失同步（半帧或拒收后恒为 `true`，须关闭受影响流/连接）。
    pub const fn is_desynced(&self) -> bool {
        self.desynced
    }

    /// 取回内部读端。
    pub fn into_inner(self) -> R {
        self.reader
    }

    fn mark_desynced<E>(&mut self, err: E) -> E {
        self.desynced = true;
        err
    }
}

impl<R: Read> FrameDecoder<R> {
    /// 读下一帧；流在帧边界干净结束返回 `Ok(None)`。
    ///
    /// 读到合法头之前不会按 `Len` 分配缓冲；任何错误（含对端中断留下的半帧）都会置流失同步态，
    /// 之后每次调用返回 [`ProtoError::StreamDesync`]。
    pub fn read_frame(&mut self, negotiated_ver: u16) -> Result<Option<Frame>, ProtoError> {
        if self.desynced {
            return Err(ProtoError::StreamDesync);
        }
        // 步骤 1：读满 10 B（栈上缓冲，零堆分配；按剩余字节批量读取，绝不越过帧头边界）。
        let mut raw = [0u8; FRAME_HEADER_LEN];
        let mut got = 0usize;
        while got < FRAME_HEADER_LEN {
            match self.reader.read(&mut raw[got..]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(self.mark_desynced(ProtoError::Io(e))),
            }
        }
        if got == 0 {
            return Ok(None);
        }
        if got < FRAME_HEADER_LEN {
            // 半帧即流失同步：对端中断或取消，丢弃半帧状态。
            let err = ProtoError::Io(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "frame header truncated",
            ));
            return Err(self.mark_desynced(err));
        }
        // 步骤 2–5：校验（零分配）。
        let raw = RawFrameHeader::decode_exact(raw);
        let header =
            FrameHeader::validate(&raw, negotiated_ver).map_err(|e| self.mark_desynced(e))?;
        // 步骤 6：通过后才分配 Len 字节并读入载荷（Len 已 ≤ 该类型上限，且 ≤ 4 MiB）。
        let len = usize::try_from(header.len).map_err(|_e| {
            self.mark_desynced(ProtoError::PayloadTooLarge {
                len: u64::from(header.len),
                limit: u64::from(header.msg_type.max_payload()),
            })
        })?;
        let mut payload = vec![0u8; len];
        if let Err(e) = self.reader.read_exact(&mut payload) {
            return Err(self.mark_desynced(ProtoError::Io(e)));
        }
        Ok(Some(Frame { header, payload }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(ver: u16, ty: u16, flags: u16, len: u32) -> RawFrameHeader {
        RawFrameHeader {
            ver,
            msg_type: ty,
            flags,
            len,
        }
    }

    #[test]
    fn limits_reexported() {
        assert_eq!(MAX_PROBE_PAYLOAD, 1_024);
        assert_eq!(MAX_RELAY_CONTROL_PAYLOAD, 4_096);
        assert_eq!(MAX_CONTROL_PAYLOAD, 1_048_576);
        assert_eq!(MAX_DATA_PAYLOAD, 4_194_352);
    }

    #[test]
    fn six_step_order() {
        // 步骤 2 先于步骤 3：Ver 不符且码位未分配 → UnsupportedVersion。
        let e = FrameHeader::validate(&raw(0x0300, 0xFFFF, 0, 0), PROTO_VER_1_0).unwrap_err();
        assert_eq!(e.code(), crate::error_code::ErrorCode::UnsupportedVersion);
        // 步骤 3 先于步骤 4。
        let e = FrameHeader::validate(&raw(0x0200, 0xFFFF, 0x0004, 0), PROTO_VER_1_0).unwrap_err();
        assert_eq!(e.code(), crate::error_code::ErrorCode::InvalidMsgType);
        // 步骤 4 先于步骤 5。
        let e = FrameHeader::validate(
            &raw(0x0200, 0x0101, 0x0001, MAX_CONTROL_PAYLOAD + 1),
            PROTO_VER_1_0,
        )
        .unwrap_err();
        assert_eq!(e.code(), crate::error_code::ErrorCode::ProtocolViolation);
        // Hello 只校验主版本。
        assert!(FrameHeader::validate(&raw(0x02FF, 0x0001, 0, 1_024), PROTO_VER_1_0).is_ok());
        let e = FrameHeader::validate(&raw(0x02FF, 0x0101, 0, 0), PROTO_VER_1_0).unwrap_err();
        assert_eq!(e.code(), crate::error_code::ErrorCode::UnsupportedVersion);
    }

    struct CountingReader {
        data: Vec<u8>,
        pos: usize,
        reads: usize,
    }

    impl Read for CountingReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.reads += 1;
            let remaining = &self.data[self.pos..];
            let n = remaining.len().min(buf.len());
            buf[..n].copy_from_slice(&remaining[..n]);
            self.pos += n;
            Ok(n)
        }
    }

    #[test]
    fn header_read_batches_bytes_without_crossing_boundary() {
        let bytes = Frame::encode(PROTO_VER_1_0, MsgType::Cancel, 0, b"{}").unwrap();
        let mut decoder = FrameDecoder::new(CountingReader {
            data: bytes,
            pos: 0,
            reads: 0,
        });
        let frame = decoder.read_frame(PROTO_VER_1_0).unwrap().unwrap();
        assert_eq!(frame.payload, b"{}");
        // 1 read for the 10-byte header + 1 read for the 2-byte payload.
        assert_eq!(decoder.into_inner().reads, 2);
    }
}
