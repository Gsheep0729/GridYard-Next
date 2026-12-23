// SPDX-License-Identifier: MIT OR Apache-2.0
//! 异步帧与流头读写（规格 `01` §2 / §3）：取消安全的读取状态机与只写不拆的写入封装。
//!
//! `gridyard_proto::frame::FrameDecoder` 是阻塞 `std::io::Read` 版；本模块提供异步等价物并严格保持
//! §2「六步解码次序」：读满 `10 B` 头 → `FrameHeader::validate`（`Ver` → `Type` → `Flags` → **先校验
//! `Len` 再分配**）→ 才按 `Len` 分配并读入载荷。
//!
//! # 取消安全
//!
//! - [`FrameReader::poll_read_frame`] 把全部部分读取进度保存在读取器自身：外层 `select!` 丢弃
//!   `Pending` 的轮询不会丢失任何进度，故可安全地与取消令牌竞争。
//! - 任一错误（半帧、头部违约、对端中断）都把读取器置为**流失同步**，此后恒返回
//!   `StreamDesync`：绝不在失同步流上续读。
//! - 写入侧 [`write_frame`] **不是**取消安全的：只允许在专属写出任务内调用，该任务要么把一帧写完，
//!   要么随连接整体拆除（丢弃整条流），绝不半帧续写。

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use gridyard_proto::ProtoError;
use gridyard_proto::frame::{FRAME_HEADER_LEN, Frame, FrameHeader, PROTO_VER_1_0, RawFrameHeader};
use gridyard_proto::msg_type::{MAX_PROBE_PAYLOAD, MsgType};
use gridyard_proto::stream_header::StreamHeader;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadBuf};

use crate::error::NetError;

/// UDP 数据报总长上限（`10 B` 帧头 + `1024 B` 载荷）。
pub(crate) const MAX_DATAGRAM_LEN: usize = FRAME_HEADER_LEN + MAX_PROBE_PAYLOAD as usize;

/// 取消安全的增量帧读取器：读到合法头之前零载荷分配；失同步后拒绝续读。
#[derive(Debug)]
pub(crate) struct FrameReader {
    header: [u8; FRAME_HEADER_LEN],
    header_filled: usize,
    payload: Vec<u8>,
    payload_filled: usize,
    desynced: bool,
}

impl FrameReader {
    /// 新建读取器。
    pub(crate) const fn new() -> Self {
        Self {
            header: [0u8; FRAME_HEADER_LEN],
            header_filled: 0,
            payload: Vec::new(),
            payload_filled: 0,
            desynced: false,
        }
    }

    fn desync(&mut self, err: ProtoError) -> ProtoError {
        self.desynced = true;
        self.header = [0u8; FRAME_HEADER_LEN];
        self.header_filled = 0;
        self.payload = Vec::new();
        self.payload_filled = 0;
        err
    }

    /// 读下一帧；流在帧边界干净结束返回 `Ok(None)`。
    ///
    /// 步骤 1（读满 `10 B`）可跨多次轮询完成，进度保存在 `self`；步骤 2–5 在头部读满后一次性校验，
    /// **违约时不读任何载荷、不按 `Len` 分配**；步骤 6 才按已校验的 `Len`（≤ 该类型上限）分配。
    pub(crate) fn poll_read_frame<R: AsyncRead + Unpin>(
        &mut self,
        cx: &mut Context<'_>,
        io: &mut R,
        negotiated_ver: u16,
    ) -> Poll<Result<Option<Frame>, ProtoError>> {
        if self.desynced {
            return Poll::Ready(Err(ProtoError::StreamDesync));
        }
        if self.header_filled < FRAME_HEADER_LEN {
            loop {
                let mut buf = ReadBuf::new(&mut self.header[self.header_filled..]);
                match Pin::new(&mut *io).poll_read(cx, &mut buf) {
                    Poll::Pending => return Poll::Pending,
                    Poll::Ready(Err(e)) => {
                        return Poll::Ready(Err(self.desync(ProtoError::Io(e))));
                    }
                    Poll::Ready(Ok(())) => {
                        let n = buf.filled().len();
                        if n == 0 {
                            if self.header_filled == 0 {
                                return Poll::Ready(Ok(None));
                            }
                            // 半帧即流失同步：对端中断或取消，丢弃半帧状态。
                            return Poll::Ready(Err(self.desync(ProtoError::BadFrameHeader)));
                        }
                        self.header_filled += n;
                        if self.header_filled == FRAME_HEADER_LEN {
                            break;
                        }
                    }
                }
            }
        }
        // 步骤 2–5：零分配校验。
        let header =
            match FrameHeader::validate(&RawFrameHeader::decode_exact(self.header), negotiated_ver)
            {
                Ok(header) => header,
                Err(e) => return Poll::Ready(Err(self.desync(e))),
            };
        let len = header.len as usize;
        if self.payload.len() != len {
            self.payload = vec![0u8; len];
            self.payload_filled = 0;
        }
        loop {
            if self.payload_filled == len {
                let payload = std::mem::take(&mut self.payload);
                self.payload_filled = 0;
                self.header = [0u8; FRAME_HEADER_LEN];
                self.header_filled = 0;
                return Poll::Ready(Ok(Some(Frame { header, payload })));
            }
            let mut buf = ReadBuf::new(&mut self.payload[self.payload_filled..]);
            match Pin::new(&mut *io).poll_read(cx, &mut buf) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Err(e)) => {
                    return Poll::Ready(Err(self.desync(ProtoError::Io(e))));
                }
                Poll::Ready(Ok(())) => {
                    let n = buf.filled().len();
                    if n == 0 {
                        let e = ProtoError::Io(io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "frame payload truncated",
                        ));
                        return Poll::Ready(Err(self.desync(e)));
                    }
                    self.payload_filled += n;
                }
            }
        }
    }
}

/// 定长缓冲的增量读取（流头 `31 B` 等）；进度保存在 `self`，取消安全。
#[derive(Debug)]
pub(crate) struct FillBuffer<const N: usize> {
    buf: [u8; N],
    filled: usize,
}

impl<const N: usize> FillBuffer<N> {
    /// 新建空缓冲。
    pub(crate) const fn new() -> Self {
        Self {
            buf: [0u8; N],
            filled: 0,
        }
    }

    /// 已读满时的完整内容。
    pub(crate) fn as_slice(&self) -> &[u8] {
        &self.buf[..self.filled]
    }

    /// 继续读满；不足（对端中断）返回 `eof_error`。
    pub(crate) fn poll_fill<R: AsyncRead + Unpin>(
        &mut self,
        cx: &mut Context<'_>,
        io: &mut R,
        eof_error: ProtoError,
    ) -> Poll<Result<(), ProtoError>> {
        while self.filled < N {
            let mut buf = ReadBuf::new(&mut self.buf[self.filled..]);
            match Pin::new(&mut *io).poll_read(cx, &mut buf) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Err(e)) => return Poll::Ready(Err(ProtoError::Io(e))),
                Poll::Ready(Ok(())) => {
                    let n = buf.filled().len();
                    if n == 0 {
                        return Poll::Ready(Err(eof_error));
                    }
                    self.filled += n;
                }
            }
        }
        Poll::Ready(Ok(()))
    }
}

/// 写出一整帧（`10 B` 头 + 载荷）。**非取消安全**：只能在专属写出任务内调用。
pub(crate) async fn write_frame<W: AsyncWrite + Unpin>(
    io: &mut W,
    header: FrameHeader,
    payload: &[u8],
) -> Result<(), NetError> {
    io.write_all(&header.encode()).await?;
    io.write_all(payload).await?;
    io.flush().await?;
    Ok(())
}

/// 写出 `31 B` 流头。**非取消安全**：只能在专属写出任务内、且为该流的首个写入。
pub(crate) async fn write_stream_header<W: AsyncWrite + Unpin>(
    io: &mut W,
    header: StreamHeader,
) -> Result<(), NetError> {
    io.write_all(&header.encode()).await.map_err(NetError::from)
}

/// 编码无流头数据报（`10 B` 帧头 + 载荷，总长 ≤ `1034 B`）。
pub(crate) fn encode_datagram(
    ver: u16,
    msg_type: MsgType,
    payload: &[u8],
) -> Result<Vec<u8>, ProtoError> {
    if !matches!(
        msg_type,
        MsgType::Hello | MsgType::DiscoPing | MsgType::DiscoPong
    ) {
        return Err(ProtoError::violation("datagram_type_not_allowed"));
    }
    let out = Frame::encode(ver, msg_type, 0, payload)?;
    if out.len() > MAX_DATAGRAM_LEN {
        return Err(ProtoError::PayloadTooLarge {
            len: out.len() as u64,
            limit: MAX_DATAGRAM_LEN as u64,
        });
    }
    Ok(out)
}

/// 解析无流头数据报：整份数据报必须恰好是一帧（`Flags = 0`、`Len` 与剩余字节一致）。
pub(crate) fn decode_datagram(buf: &[u8]) -> Result<Frame, ProtoError> {
    if buf.len() > MAX_DATAGRAM_LEN {
        return Err(ProtoError::PayloadTooLarge {
            len: buf.len() as u64,
            limit: MAX_DATAGRAM_LEN as u64,
        });
    }
    let raw = RawFrameHeader::decode(buf)?;
    let header = FrameHeader::validate(&raw, PROTO_VER_1_0)?;
    if !matches!(
        header.msg_type,
        MsgType::Hello | MsgType::DiscoPing | MsgType::DiscoPong
    ) {
        return Err(ProtoError::violation("datagram_type_not_allowed"));
    }
    let rest = &buf[FRAME_HEADER_LEN..];
    if rest.len() != header.len as usize {
        return Err(ProtoError::violation("datagram_length_mismatch"));
    }
    Ok(Frame {
        header,
        payload: rest.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gridyard_proto::error_code::ErrorCode;
    use gridyard_proto::stream_header::STREAM_HEADER_LEN;
    use std::task::Waker;

    /// 把字节流按每次至多 `step` 字节吐出的慢速读端，模拟分片到达。
    struct SlowReader {
        data: Vec<u8>,
        pos: usize,
        step: usize,
    }

    impl AsyncRead for SlowReader {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            if self.pos >= self.data.len() {
                return Poll::Ready(Ok(()));
            }
            let n = self
                .step
                .min(self.data.len() - self.pos)
                .min(buf.remaining());
            buf.put_slice(&self.data[self.pos..self.pos + n]);
            self.pos += n;
            Poll::Ready(Ok(()))
        }
    }

    fn poll<R: AsyncRead + Unpin>(
        reader: &mut FrameReader,
        io: &mut R,
    ) -> Poll<Result<Option<Frame>, ProtoError>> {
        let mut cx = Context::from_waker(Waker::noop());
        reader.poll_read_frame(&mut cx, io, PROTO_VER_1_0)
    }

    /// 反复轮询直到就绪：每一次轮询都像外层 `select!` 被取消后重来，进度必须保留。
    fn drive<R: AsyncRead + Unpin>(
        reader: &mut FrameReader,
        io: &mut R,
    ) -> Result<Option<Frame>, ProtoError> {
        for _ in 0..4096 {
            if let Poll::Ready(result) = poll(reader, io) {
                return result;
            }
        }
        Err(ProtoError::violation("test_drive_exhausted"))
    }

    #[test]
    fn progress_survives_repeated_cancellation_between_polls() {
        let mut bytes = Frame::encode(PROTO_VER_1_0, MsgType::Cancel, 0, b"{}").unwrap();
        bytes.extend(Frame::encode(PROTO_VER_1_0, MsgType::Hello, 0, b"{\"x\":1}").unwrap());
        let mut io = SlowReader {
            data: bytes,
            pos: 0,
            step: 1,
        };
        let mut reader = FrameReader::new();
        let first = drive(&mut reader, &mut io).unwrap().unwrap();
        assert_eq!(first.header.msg_type, MsgType::Cancel);
        assert_eq!(first.payload, b"{}");
        assert_eq!(reader.header_filled, 0);
        let second = drive(&mut reader, &mut io).unwrap().unwrap();
        assert_eq!(second.header.msg_type, MsgType::Hello);
        // 帧边界上的干净 EOF。
        assert_eq!(drive(&mut reader, &mut io).unwrap(), None);
        assert!(!reader.desynced);
    }

    #[test]
    fn half_frame_at_eof_is_desync_and_never_resumes() {
        let mut bytes = Frame::encode(PROTO_VER_1_0, MsgType::Cancel, 0, b"{}").unwrap();
        bytes.extend_from_slice(&[0x02, 0x00, 0x01]);
        let mut io = SlowReader {
            data: bytes.clone(),
            pos: 0,
            step: 3,
        };
        let mut reader = FrameReader::new();
        assert!(drive(&mut reader, &mut io).unwrap().is_some());
        let err = drive(&mut reader, &mut io).unwrap_err();
        assert_eq!(err, ProtoError::BadFrameHeader);
        assert!(reader.desynced);
        assert_eq!(
            drive(&mut reader, &mut io).unwrap_err(),
            ProtoError::StreamDesync
        );
        // 载荷截断同样流失同步。
        let mut reader = FrameReader::new();
        let mut io = SlowReader {
            data: bytes[..FRAME_HEADER_LEN + 1].to_vec(),
            pos: 0,
            step: 64,
        };
        assert_eq!(
            drive(&mut reader, &mut io).unwrap_err().code(),
            ErrorCode::IoError
        );
        assert!(reader.desynced);
    }

    #[test]
    fn oversized_len_is_rejected_from_header_without_reading_payload() {
        // Len = 0xFFFF_FFFF 的 Cancel 帧头，其后对端挂起（不再有字节）。
        let bytes = [0x02, 0x00, 0x04, 0x01, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF];
        let mut io = SlowReader {
            data: bytes.to_vec(),
            pos: 0,
            step: 4,
        };
        let mut reader = FrameReader::new();
        let err = drive(&mut reader, &mut io).unwrap_err();
        assert_eq!(err.code(), ErrorCode::PayloadTooLarge);
        assert_eq!(io.pos, FRAME_HEADER_LEN, "payload must not be consumed");
        assert!(reader.desynced);
    }

    #[test]
    fn header_rejections_follow_six_step_order() {
        let cases: [([u8; FRAME_HEADER_LEN], ErrorCode); 5] = [
            // 步骤 2 先于 3：Ver 不符且码位未分配。
            (
                [0x03, 0x00, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0],
                ErrorCode::UnsupportedVersion,
            ),
            // 步骤 3：未分配码位。
            (
                [0x02, 0x00, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0],
                ErrorCode::InvalidMsgType,
            ),
            // 步骤 4：保留 Flags 位。
            (
                [0x02, 0x00, 0x04, 0x01, 0x00, 0x04, 0, 0, 0, 0],
                ErrorCode::ProtocolViolation,
            ),
            // 步骤 4：非 DataChunk 置位 bit0。
            (
                [0x02, 0x00, 0x01, 0x01, 0x00, 0x01, 0, 0, 0, 0],
                ErrorCode::ProtocolViolation,
            ),
            // 步骤 5：控制帧 Len 超上限。
            (
                [0x02, 0x00, 0x04, 0x01, 0x00, 0x00, 0x00, 0x10, 0x00, 0x01],
                ErrorCode::PayloadTooLarge,
            ),
        ];
        for (bytes, want) in cases {
            let mut io = SlowReader {
                data: bytes.to_vec(),
                pos: 0,
                step: 16,
            };
            let mut reader = FrameReader::new();
            assert_eq!(
                drive(&mut reader, &mut io).unwrap_err().code(),
                want,
                "{bytes:02x?}"
            );
            assert_eq!(io.pos, FRAME_HEADER_LEN);
        }
    }

    async fn read_async<R: AsyncRead + Unpin>(
        reader: &mut FrameReader,
        io: &mut R,
    ) -> Result<Option<Frame>, ProtoError> {
        std::future::poll_fn(|cx| reader.poll_read_frame(cx, io, PROTO_VER_1_0)).await
    }

    #[tokio::test]
    async fn async_round_trip_over_duplex_and_clean_eof() {
        let (mut a, mut b) = tokio::io::duplex(64);
        let writer = async {
            for payload in [&b"alpha"[..], &b"beta"[..], &b"gamma"[..]] {
                let header =
                    FrameHeader::new(PROTO_VER_1_0, MsgType::Cancel, 0, payload.len() as u32)
                        .unwrap();
                write_frame(&mut a, header, payload).await.unwrap();
            }
            a.shutdown().await.unwrap();
        };
        let reader = async {
            let mut reader = FrameReader::new();
            let mut got = Vec::new();
            while let Some(frame) = read_async(&mut reader, &mut b).await.unwrap() {
                got.push(String::from_utf8(frame.payload).unwrap());
            }
            got
        };
        let (_, got) = tokio::join!(writer, reader);
        assert_eq!(got, ["alpha", "beta", "gamma"]);
    }

    #[test]
    fn datagrams_are_exactly_one_frame() {
        let payload = br#"{"tx_id":"000102030405060708090a0b","sent_at_mono_ns":"7"}"#;
        let datagram = encode_datagram(PROTO_VER_1_0, MsgType::DiscoPing, payload).unwrap();
        let frame = decode_datagram(&datagram).unwrap();
        assert_eq!(frame.header.msg_type, MsgType::DiscoPing);
        assert_eq!(frame.payload, payload);
        // 多一个字节 / 少一个字节 / 探测类之外的数据报 / 超长 → 拒绝。
        let mut extra = datagram.clone();
        extra.push(0);
        assert_eq!(
            decode_datagram(&extra).unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        assert_eq!(
            decode_datagram(&datagram[..datagram.len() - 1])
                .unwrap_err()
                .code(),
            ErrorCode::ProtocolViolation
        );
        // 探测类之外的帧类型不能作为数据报编码，亦不能被解析。
        assert_eq!(
            encode_datagram(PROTO_VER_1_0, MsgType::Cancel, b"{}")
                .unwrap_err()
                .code(),
            ErrorCode::ProtocolViolation
        );
        let mut cancel = Vec::new();
        cancel.extend_from_slice(&[0x02, 0x00, 0x04, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
        assert_eq!(
            decode_datagram(&cancel).unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        assert_eq!(
            decode_datagram(&vec![0u8; MAX_DATAGRAM_LEN + 1])
                .unwrap_err()
                .code(),
            ErrorCode::PayloadTooLarge
        );
    }

    #[test]
    fn fill_buffer_reports_truncation() {
        let mut io = SlowReader {
            data: vec![1u8; STREAM_HEADER_LEN - 1],
            pos: 0,
            step: 5,
        };
        let mut fill = FillBuffer::<STREAM_HEADER_LEN>::new();
        let mut cx = Context::from_waker(Waker::noop());
        for _ in 0..16 {
            if let Poll::Ready(result) =
                fill.poll_fill(&mut cx, &mut io, ProtoError::BadFrameHeader)
            {
                assert_eq!(result.unwrap_err(), ProtoError::BadFrameHeader);
                return;
            }
        }
        panic!("fill_buffer should have reported truncation");
    }
}
