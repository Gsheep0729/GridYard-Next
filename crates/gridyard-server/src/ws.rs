// SPDX-License-Identifier: MIT OR Apache-2.0
//! 可选 `WS` / `WSS` 二进制帧字节流适配器（基于已缓存的 `tokio-tungstenite`）。
//!
//! 将 WebSocket 的 `Message::Binary` 流无损适配为 `AsyncRead + AsyncWrite`，
//! 直接复用与原始 TCP 完全相同的 `Coord` / `RelayJoin` 首帧解析与零落盘盲转发管线。

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use futures::{Sink, Stream};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use crate::error::ServerError;

/// 单条 WS 二进制消息上限（`4 MiB`）。
const MAX_WS_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
/// 单个 WS 帧上限（`1 MiB`）。
const MAX_WS_FRAME_BYTES: usize = 1024 * 1024;
/// WS 读缓冲大小（`64 KiB`）。
const WS_READ_BUFFER_BYTES: usize = 64 * 1024;
/// WS 写缓冲上限（`2 MiB`）。
const WS_MAX_WRITE_BUFFER_BYTES: usize = 2 * 1024 * 1024;

/// 带超时与体积上限的 WebSocket 服务端握手。
pub async fn accept_ws_stream<S>(
    stream: S,
    handshake_timeout: Duration,
) -> Result<WsByteStream<S>, ServerError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut cfg = WebSocketConfig::default();
    cfg.read_buffer_size = WS_READ_BUFFER_BYTES;
    cfg.write_buffer_size = 0;
    cfg.max_write_buffer_size = WS_MAX_WRITE_BUFFER_BYTES;
    cfg.max_message_size = Some(MAX_WS_MESSAGE_BYTES);
    cfg.max_frame_size = Some(MAX_WS_FRAME_BYTES);
    let ws = tokio::time::timeout(
        handshake_timeout,
        tokio_tungstenite::accept_async_with_config(stream, Some(cfg)),
    )
    .await
    .map_err(|_| {
        ServerError::Io(io::Error::new(
            io::ErrorKind::TimedOut,
            "ws_handshake_timeout",
        ))
    })?
    .map_err(|_| {
        ServerError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            "ws_handshake_failed",
        ))
    })?;
    Ok(WsByteStream::new(ws))
}

/// 将 `WebSocketStream<S>` 的二进制消息序列包装为字节流。
///
/// - `Binary` 消息原样切入读缓冲，确保 `read_exact` 不越界丢字节；
/// - `Ping` / `Pong` 由 `tungstenite` 在 `poll_next` 内自动处理；
/// - `Close` 与流结束映射为 EOF（`0` 字节）；
/// - `Text` 与原始 `Frame` 直接视为非法数据拒绝。
pub struct WsByteStream<S> {
    ws: WebSocketStream<S>,
    read_buf: Vec<u8>,
    read_pos: usize,
}

impl<S> WsByteStream<S> {
    /// 创建适配器。
    pub fn new(ws: WebSocketStream<S>) -> Self {
        Self {
            ws,
            read_buf: Vec::new(),
            read_pos: 0,
        }
    }
}

impl<S> AsyncRead for WsByteStream<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        loop {
            if this.read_pos < this.read_buf.len() {
                let remaining = &this.read_buf[this.read_pos..];
                let take = remaining.len().min(buf.remaining());
                buf.put_slice(&remaining[..take]);
                this.read_pos += take;
                if this.read_pos >= this.read_buf.len() {
                    this.read_buf.clear();
                    this.read_pos = 0;
                }
                return Poll::Ready(Ok(()));
            }
            match Pin::new(&mut this.ws).poll_next(cx) {
                Poll::Ready(Some(Ok(Message::Binary(data)))) => {
                    if !data.is_empty() {
                        this.read_buf.extend_from_slice(data.as_ref());
                        this.read_pos = 0;
                    }
                }
                Poll::Ready(Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_)))) => continue,
                Poll::Ready(Some(Ok(Message::Close(_))) | None) => {
                    return Poll::Ready(Ok(()));
                }
                Poll::Ready(Some(Ok(Message::Text(_))) | Some(Ok(Message::Frame(_)))) => {
                    return Poll::Ready(Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "unexpected_non_binary_ws_message",
                    )));
                }
                Poll::Ready(Some(Err(_))) => {
                    return Poll::Ready(Err(io::Error::new(
                        io::ErrorKind::ConnectionAborted,
                        "ws_read_error",
                    )));
                }
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

impl<S> AsyncWrite for WsByteStream<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let this = self.get_mut();
        let slice = &buf[..buf.len().min(MAX_WS_FRAME_BYTES)];
        match Pin::new(&mut this.ws).poll_ready(cx) {
            Poll::Ready(Ok(())) => {
                Pin::new(&mut this.ws)
                    .start_send(Message::Binary(slice.to_vec().into()))
                    .map_err(|_| io::Error::other("ws_send_error"))?;
                Poll::Ready(Ok(slice.len()))
            }
            Poll::Ready(Err(_)) => Poll::Ready(Err(io::Error::other("ws_ready_error"))),
            Poll::Pending => Poll::Pending,
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().ws)
            .poll_flush(cx)
            .map_err(|_| io::Error::other("ws_flush_error"))
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().ws)
            .poll_close(cx)
            .map_err(|_| io::Error::other("ws_close_error"))
    }
}
