// SPDX-License-Identifier: MIT OR Apache-2.0
//! `FrameDecoder` 的增量读帧：超长 `Len` 被拒时**零载荷读取、零按 `Len` 分配**（计数 Reader 证明），
//! 半帧即流失同步且绝不续读，干净 EOF 与 I/O 错误的区分。规格 01 §2 步骤 1、5、6。
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]
#![forbid(unsafe_code)]

use std::io::{self, Read};

use gridyard_proto::error::ProtoError;
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::frame::{
    FLAG_COMPRESSED_ZSTD, FLAG_LAST_CHUNK, FRAME_HEADER_LEN, FrameDecoder, MAX_CONTROL_PAYLOAD,
    MAX_DATA_PAYLOAD, MAX_PROBE_PAYLOAD, MAX_RELAY_CONTROL_PAYLOAD, PROTO_VER_1_0,
};
use gridyard_proto::msg_type::MsgType;

/// 记录累计读取字节数、单次 `read` 请求的最大缓冲长度与调用次数的 Reader。
struct CountingReader {
    data: Vec<u8>,
    pos: usize,
    bytes_read: usize,
    max_buf: usize,
    calls: usize,
    /// 在第 `fail_at` 次调用时返回该错误（用于注入 I/O 错误 / Interrupted）。
    inject: Option<(usize, io::ErrorKind)>,
}

impl CountingReader {
    fn new(data: Vec<u8>) -> Self {
        Self {
            data,
            pos: 0,
            bytes_read: 0,
            max_buf: 0,
            calls: 0,
            inject: None,
        }
    }

    fn with_injection(data: Vec<u8>, call: usize, kind: io::ErrorKind) -> Self {
        Self {
            inject: Some((call, kind)),
            ..Self::new(data)
        }
    }
}

impl Read for CountingReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.calls += 1;
        self.max_buf = self.max_buf.max(buf.len());
        if let Some((at, kind)) = self.inject
            && self.calls == at
        {
            return Err(io::Error::new(kind, "injected"));
        }
        if self.pos >= self.data.len() {
            return Ok(0);
        }
        let n = buf.len().min(self.data.len() - self.pos);
        buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        self.bytes_read += n;
        Ok(n)
    }
}

fn be16(v: u16) -> [u8; 2] {
    v.to_be_bytes()
}

fn be32(v: u32) -> [u8; 4] {
    v.to_be_bytes()
}

fn frame_bytes(ver: u16, ty: u16, flags: u16, len: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(FRAME_HEADER_LEN + payload.len());
    out.extend_from_slice(&be16(ver));
    out.extend_from_slice(&be16(ty));
    out.extend_from_slice(&be16(flags));
    out.extend_from_slice(&be32(len));
    out.extend_from_slice(payload);
    out
}

fn code_of(e: &ProtoError) -> String {
    e.code().to_string()
}

#[test]
fn oversized_len_is_rejected_before_any_payload_read_or_allocation() {
    // (帧类型, Len, 类型上限)。超长 Len 在步骤 5 被拒：读端只被读取了 10 B 头，且从未请求过更大的缓冲。
    let cases: [(u16, u32, u32, ErrorCode); 10] = [
        (
            0x0101,
            u32::MAX,
            MAX_CONTROL_PAYLOAD,
            ErrorCode::PayloadTooLarge,
        ),
        (
            0x0101,
            1_048_577,
            MAX_CONTROL_PAYLOAD,
            ErrorCode::PayloadTooLarge,
        ),
        (
            0x0101,
            16 * 1024 * 1024,
            MAX_CONTROL_PAYLOAD,
            ErrorCode::PayloadTooLarge,
        ),
        (
            0x0201,
            4_194_353,
            MAX_DATA_PAYLOAD,
            ErrorCode::PayloadTooLarge,
        ),
        (
            0x0201,
            u32::MAX,
            MAX_DATA_PAYLOAD,
            ErrorCode::PayloadTooLarge,
        ),
        (0x0001, 1_025, MAX_PROBE_PAYLOAD, ErrorCode::PayloadTooLarge),
        (
            0x0002,
            u32::MAX,
            MAX_PROBE_PAYLOAD,
            ErrorCode::PayloadTooLarge,
        ),
        (
            0x0603,
            4_097,
            MAX_RELAY_CONTROL_PAYLOAD,
            ErrorCode::PayloadTooLarge,
        ),
        (
            0x0604,
            4_097,
            MAX_RELAY_CONTROL_PAYLOAD,
            ErrorCode::PayloadTooLarge,
        ),
        (
            0x0605,
            u32::MAX,
            MAX_RELAY_CONTROL_PAYLOAD,
            ErrorCode::PayloadTooLarge,
        ),
    ];
    for (ty, len, limit, want) in cases {
        // 头部声称 `len` 字节，读端实际只提供 10 B 头 + 64 B 垃圾：若解码器按 Len 分配或续读，
        // 计数 Reader 会如实记录。
        let data = frame_bytes(0x0200, ty, 0, len, &[0xEE; 64]);
        let mut decoder = FrameDecoder::new(CountingReader::new(data));
        let err = decoder.read_frame(PROTO_VER_1_0).unwrap_err();
        assert_eq!(
            err,
            ProtoError::PayloadTooLarge {
                len: u64::from(len),
                limit: u64::from(limit)
            }
        );
        assert_eq!(code_of(&err), want.to_string(), "type {ty:#06x} len {len}");
        assert!(decoder.is_desynced(), "type {ty:#06x} len {len}");
        assert_eq!(
            decoder.read_frame(PROTO_VER_1_0).unwrap_err(),
            ProtoError::StreamDesync
        );
        let reader = decoder.into_inner();
        // 零载荷读取：恰好只读了 10 B 头。
        assert_eq!(
            reader.bytes_read, FRAME_HEADER_LEN,
            "type {ty:#06x} len {len}: payload was read"
        );
        // 零按 Len 分配：读头用栈上逐字节缓冲，任何一次 read 请求都 ≤ 10 B，从未出现 Len 大小的缓冲。
        assert!(
            reader.max_buf <= FRAME_HEADER_LEN,
            "type {ty:#06x} len {len}: max_buf {}",
            reader.max_buf
        );
    }
}

#[test]
fn malformed_headers_poison_the_decoder() {
    // 版本 / 码位 / 标志位违约同样在读满 10 B 后立即拒收，零载荷读取。
    let cases: [(u16, u16, u16, u32, ErrorCode); 5] = [
        (0x0300, 0x0101, 0, 0, ErrorCode::UnsupportedVersion),
        (0x0200, 0xFFFF, 0, 0, ErrorCode::InvalidMsgType),
        (0x0200, 0x0101, 0x0004, 0, ErrorCode::ProtocolViolation),
        (0x0200, 0x0101, 0x0001, 0, ErrorCode::ProtocolViolation),
        (0x0200, 0x0201, 0x0000, 47, ErrorCode::ProtocolViolation),
    ];
    for (ver, ty, flags, len, want) in cases {
        let data = frame_bytes(ver, ty, flags, len, &[0xEE; 64]);
        let mut decoder = FrameDecoder::new(CountingReader::new(data));
        let err = decoder.read_frame(PROTO_VER_1_0).unwrap_err();
        assert_eq!(
            code_of(&err),
            want.to_string(),
            "ver {ver:#06x} type {ty:#06x} flags {flags:#06x}"
        );
        assert!(decoder.is_desynced());
        assert_eq!(
            decoder.read_frame(PROTO_VER_1_0).unwrap_err(),
            ProtoError::StreamDesync
        );
        let reader = decoder.into_inner();
        assert_eq!(reader.bytes_read, FRAME_HEADER_LEN);
        assert!(reader.max_buf <= FRAME_HEADER_LEN);
    }
}

#[test]
fn half_frame_desyncs_and_never_resumes() {
    // 头部只有 5 B 就 EOF：视为流失同步（IoError），后续调用拒绝续读。
    let data = frame_bytes(0x0200, 0x0101, 0, 42, &[0u8; 42]);
    let mut decoder = FrameDecoder::new(CountingReader::new(data[..5].to_vec()));
    let err = decoder.read_frame(PROTO_VER_1_0).unwrap_err();
    assert_eq!(code_of(&err), "IoError");
    assert!(matches!(err, ProtoError::Io(ref e) if e.kind() == io::ErrorKind::UnexpectedEof));
    assert!(decoder.is_desynced());
    assert_eq!(
        decoder.read_frame(PROTO_VER_1_0).unwrap_err(),
        ProtoError::StreamDesync
    );
    let reader = decoder.into_inner();
    assert_eq!(reader.bytes_read, 5);
    // 头部合法但载荷只有 3 B 就 EOF：同样流失同步。
    let mut decoder = FrameDecoder::new(CountingReader::new(data[..FRAME_HEADER_LEN + 3].to_vec()));
    let err = decoder.read_frame(PROTO_VER_1_0).unwrap_err();
    assert!(matches!(err, ProtoError::Io(ref e) if e.kind() == io::ErrorKind::UnexpectedEof));
    assert_eq!(
        decoder.read_frame(PROTO_VER_1_0).unwrap_err(),
        ProtoError::StreamDesync
    );
    assert_eq!(decoder.into_inner().bytes_read, FRAME_HEADER_LEN + 3);
    // 头部只差 1 B（9 B）同样如此。
    let mut decoder = FrameDecoder::new(CountingReader::new(data[..FRAME_HEADER_LEN - 1].to_vec()));
    assert!(decoder.read_frame(PROTO_VER_1_0).is_err());
    assert!(decoder.is_desynced());
}

#[test]
fn clean_eof_at_frame_boundary_is_not_desync() {
    // 空流：Ok(None)，且可重复调用。
    let mut decoder = FrameDecoder::new(CountingReader::new(vec![]));
    assert_eq!(decoder.read_frame(PROTO_VER_1_0).unwrap(), None);
    assert_eq!(decoder.read_frame(PROTO_VER_1_0).unwrap(), None);
    assert!(!decoder.is_desynced());
    // 一帧后干净结束：先 Ok(Some)，再 Ok(None)。
    let data = frame_bytes(0x0200, 0x0101, 0, 5, b"hello");
    let mut decoder = FrameDecoder::new(CountingReader::new(data));
    let frame = decoder.read_frame(PROTO_VER_1_0).unwrap().unwrap();
    assert_eq!(frame.payload.as_slice(), &b"hello"[..]);
    assert_eq!(frame.header.len, 5);
    assert_eq!(decoder.read_frame(PROTO_VER_1_0).unwrap(), None);
    assert!(!decoder.is_desynced());
    // 帧头按 10 B 栈缓冲批量读取（绝不越过边界），载荷按恰好 Len 字节读取：
    // 最大单次缓冲 == FRAME_HEADER_LEN (10 B)，且总计仅 3 次 read（头 + 载荷 + EOF）。
    let reader = decoder.into_inner();
    assert_eq!(reader.max_buf, FRAME_HEADER_LEN);
    assert_eq!(reader.bytes_read, FRAME_HEADER_LEN + 5);
    assert_eq!(reader.calls, 3);
}

#[test]
fn multi_frame_stream_decodes_in_sequence() {
    // 两个 DataChunk 帧：48 B 子头 + 4 B 体（Len = 52），分别为原样末块与 zstd 压缩块。
    let mut chunk_a = vec![0u8; 48];
    chunk_a.extend_from_slice(b"wxyz");
    let mut chunk_b = vec![0u8; 48];
    chunk_b.extend_from_slice(b"abcd");
    let mut data = Vec::new();
    data.extend_from_slice(&frame_bytes(0x0200, 0x0001, 0, 0, b""));
    data.extend_from_slice(&frame_bytes(0x0200, 0x0101, 0, 3, b"abc"));
    data.extend_from_slice(&frame_bytes(0x0200, 0x0201, FLAG_LAST_CHUNK, 52, &chunk_a));
    data.extend_from_slice(&frame_bytes(
        0x0200,
        0x0201,
        FLAG_COMPRESSED_ZSTD | FLAG_LAST_CHUNK,
        52,
        &chunk_b,
    ));
    data.extend_from_slice(&frame_bytes(0x0200, 0x0001, 0, 0, b""));
    let mut decoder = FrameDecoder::new(CountingReader::new(data));
    let f1 = decoder.read_frame(PROTO_VER_1_0).unwrap().unwrap();
    let f2 = decoder.read_frame(PROTO_VER_1_0).unwrap().unwrap();
    let f3 = decoder.read_frame(PROTO_VER_1_0).unwrap().unwrap();
    let f4 = decoder.read_frame(PROTO_VER_1_0).unwrap().unwrap();
    let f5 = decoder.read_frame(PROTO_VER_1_0).unwrap().unwrap();
    assert_eq!(f1.header.msg_type, MsgType::Hello);
    assert!(f1.payload.is_empty());
    assert_eq!(f2.header.msg_type, MsgType::TransferReq);
    assert_eq!(f2.payload.as_slice(), &b"abc"[..]);
    assert_eq!(f3.header.msg_type, MsgType::DataChunk);
    assert_eq!(
        (f3.header.is_last_chunk(), f3.header.is_compressed()),
        (true, false)
    );
    assert_eq!(f3.payload, chunk_a);
    assert_eq!(f4.header.msg_type, MsgType::DataChunk);
    assert_eq!(
        (f4.header.is_compressed(), f4.header.is_last_chunk()),
        (true, true)
    );
    assert_eq!(f4.payload, chunk_b);
    assert_eq!(f5.header.msg_type, MsgType::Hello);
    assert_eq!(decoder.read_frame(PROTO_VER_1_0).unwrap(), None);
    assert!(!decoder.is_desynced());
}

#[test]
fn io_errors_poison_but_interrupted_is_retried() {
    // 读头中途遇到真实 I/O 错误：IoError 并置流失同步。
    let data = frame_bytes(0x0200, 0x0101, 0, 2, b"ok");
    let mut decoder = FrameDecoder::new(CountingReader::with_injection(
        data.clone(),
        1,
        io::ErrorKind::PermissionDenied,
    ));
    let err = decoder.read_frame(PROTO_VER_1_0).unwrap_err();
    assert_eq!(code_of(&err), "IoError");
    assert!(matches!(err, ProtoError::Io(ref e) if e.kind() == io::ErrorKind::PermissionDenied));
    assert!(decoder.is_desynced());
    assert_eq!(
        decoder.read_frame(PROTO_VER_1_0).unwrap_err(),
        ProtoError::StreamDesync
    );
    // Interrupted：重试后照常完成。
    let mut decoder = FrameDecoder::new(CountingReader::with_injection(
        data,
        1,
        io::ErrorKind::Interrupted,
    ));
    let frame = decoder.read_frame(PROTO_VER_1_0).unwrap().unwrap();
    assert_eq!(frame.payload.as_slice(), &b"ok"[..]);
    assert!(!decoder.is_desynced());
}

#[test]
fn accepted_frames_allocate_exactly_len() {
    // 只有通过六步校验后才会分配：分配量恰为 Len（此处 48 B 子头 + 8 B 体）。
    let mut payload = vec![0u8; 48];
    payload.extend_from_slice(b"GridYard");
    let data = frame_bytes(
        0x0200,
        0x0201,
        FLAG_LAST_CHUNK,
        u32::try_from(payload.len()).unwrap(),
        &payload,
    );
    let mut decoder = FrameDecoder::new(CountingReader::new(data));
    let frame = decoder.read_frame(PROTO_VER_1_0).unwrap().unwrap();
    assert_eq!(frame.payload, payload);
    assert_eq!(decoder.into_inner().max_buf, payload.len());
    // 上限处的帧（DataChunk 48 + 4 MiB）可以解码：分配量恰为 MAX_DATA_PAYLOAD。
    let payload = vec![7u8; usize::try_from(MAX_DATA_PAYLOAD).unwrap()];
    let data = frame_bytes(0x0200, 0x0201, 0, MAX_DATA_PAYLOAD, &payload);
    let mut decoder = FrameDecoder::new(CountingReader::new(data));
    let frame = decoder.read_frame(PROTO_VER_1_0).unwrap().unwrap();
    assert_eq!(
        frame.payload.len(),
        usize::try_from(MAX_DATA_PAYLOAD).unwrap()
    );
    assert_eq!(
        decoder.into_inner().max_buf,
        usize::try_from(MAX_DATA_PAYLOAD).unwrap()
    );
}
