// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! Five hard destructive scenarios for P0-M4 protocol v2 verification.

use std::{
    fs::{self, File},
    io::Write,
    path::Path,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Instant,
};

use futures::future::poll_fn;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
};
use tokio_util::compat::{Compat, FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt};
use yamux::{Connection, Mode};

use crate::proto::{
    ChatPayload, EmptyDirPayload, ErrorPayload, FileOfferPayload, MsgType, ProtoError,
    SessionState, SessionStateMachine, StreamHeader, StreamKind, TransferDoneAckPayload,
    TransportMode, WireFrame,
};

pub type DynErr = Box<dyn std::error::Error + Send + Sync>;
pub type Res<T> = std::result::Result<T, DynErr>;

fn require(ok: bool, msg: &str) -> Res<()> {
    if ok {
        Ok(())
    } else {
        Err(msg.to_string().into())
    }
}

fn blake3_file(path: &Path) -> Res<String> {
    let mut hasher = blake3::Hasher::new();
    let file = File::open(path)?;
    hasher.update_reader(file)?;
    Ok(hasher.finalize().to_hex().to_string())
}

fn sync_dir(path: &Path) -> Res<()> {
    let dir = File::open(path)?;
    dir.sync_all()?;
    Ok(())
}

fn publish_file(part: &Path, dst: &Path) -> Res<()> {
    let mut trace = fs_atomic::Trace::default();
    fs_atomic::publish_once(part, dst, fs_atomic::Mode::Kernel, &mut trace)
        .map_err(|e| format!("fs_atomic publish failed: {e}"))?;
    Ok(())
}

struct WireTap {
    inner: TcpStream,
    tx_log: Arc<Mutex<Vec<u8>>>,
}

impl AsyncRead for WireTap {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for WireTap {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let poll = Pin::new(&mut self.inner).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = &poll
            && let Ok(mut guard) = self.tx_log.lock()
        {
            guard.extend_from_slice(&buf[..*n]);
        }
        poll
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

async fn tcp_pair() -> Res<(TcpStream, TcpStream)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let (c, s) = tokio::join!(TcpStream::connect(addr), listener.accept());
    let client = c?;
    let (server, _) = s?;
    client.set_nodelay(true)?;
    server.set_nodelay(true)?;
    Ok((client, server))
}

struct DriverPair {
    c_stop: tokio::sync::oneshot::Sender<()>,
    s_stop: tokio::sync::oneshot::Sender<()>,
    c_drv: tokio::task::JoinHandle<()>,
    s_drv: tokio::task::JoinHandle<()>,
}

impl DriverPair {
    async fn shutdown(self) {
        let _ = self.c_stop.send(());
        let _ = self.s_stop.send(());
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            let _ = tokio::join!(self.c_drv, self.s_drv);
        })
        .await;
    }
}

async fn open_yamux_pair_streams() -> Res<(
    Compat<yamux::Stream>,
    tokio::sync::oneshot::Receiver<yamux::Stream>,
    DriverPair,
)> {
    let (tx, rx) = tcp_pair().await?;
    let mut cfg = yamux::Config::default();
    cfg.set_read_after_close(false);
    let mut client = Connection::new(tx.compat(), cfg.clone(), Mode::Client);
    let mut server = Connection::new(rx.compat(), cfg, Mode::Server);
    let out_stream = poll_fn(|cx| client.poll_new_outbound(cx)).await?;
    let (in_tx, in_rx) = tokio::sync::oneshot::channel();
    let (c_stop, mut c_stop_rx) = tokio::sync::oneshot::channel();
    let (s_stop, mut s_stop_rx) = tokio::sync::oneshot::channel();
    let s_drv = tokio::spawn(async move {
        let mut tx_opt = Some(in_tx);
        loop {
            tokio::select! {
                _ = &mut s_stop_rx => {
                    let _ = tokio::time::timeout(
                        std::time::Duration::from_millis(200),
                        poll_fn(|cx| server.poll_close(cx)),
                    ).await;
                    break;
                }
                ev = poll_fn(|cx| server.poll_next_inbound(cx)) => {
                    match ev {
                        Some(Ok(s)) => {
                            if let Some(sender) = tx_opt.take() {
                                let _ = sender.send(s);
                            }
                        }
                        _ => break,
                    }
                }
            }
        }
    });
    let c_drv = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut c_stop_rx => {
                    let _ = tokio::time::timeout(
                        std::time::Duration::from_millis(200),
                        poll_fn(|cx| client.poll_close(cx)),
                    ).await;
                    break;
                }
                ev = poll_fn(|cx| client.poll_next_inbound(cx)) => {
                    if !matches!(ev, Some(Ok(_))) {
                        break;
                    }
                }
            }
        }
    });
    Ok((
        out_stream.compat(),
        in_rx,
        DriverPair { c_stop, s_stop, c_drv, s_drv },
    ))
}

async fn open_tapped_yamux_stream(
    tx_log: Arc<Mutex<Vec<u8>>>,
) -> Res<(
    Compat<yamux::Stream>,
    tokio::sync::oneshot::Receiver<yamux::Stream>,
    DriverPair,
)> {
    let (tx, rx) = tcp_pair().await?;
    let tapped = WireTap { inner: tx, tx_log };
    let mut cfg = yamux::Config::default();
    cfg.set_read_after_close(false);
    let mut client = Connection::new(tapped.compat(), cfg.clone(), Mode::Client);
    let mut server = Connection::new(rx.compat(), cfg, Mode::Server);
    let out_stream = poll_fn(|cx| client.poll_new_outbound(cx)).await?;
    let (in_tx, in_rx) = tokio::sync::oneshot::channel();
    let (c_stop, mut c_stop_rx) = tokio::sync::oneshot::channel();
    let (s_stop, mut s_stop_rx) = tokio::sync::oneshot::channel();
    let s_drv = tokio::spawn(async move {
        let mut tx_opt = Some(in_tx);
        loop {
            tokio::select! {
                _ = &mut s_stop_rx => {
                    let _ = tokio::time::timeout(
                        std::time::Duration::from_millis(200),
                        poll_fn(|cx| server.poll_close(cx)),
                    ).await;
                    break;
                }
                ev = poll_fn(|cx| server.poll_next_inbound(cx)) => {
                    match ev {
                        Some(Ok(s)) => {
                            if let Some(sender) = tx_opt.take() {
                                let _ = sender.send(s);
                            }
                        }
                        _ => break,
                    }
                }
            }
        }
    });
    let c_drv = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut c_stop_rx => {
                    let _ = tokio::time::timeout(
                        std::time::Duration::from_millis(200),
                        poll_fn(|cx| client.poll_close(cx)),
                    ).await;
                    break;
                }
                ev = poll_fn(|cx| client.poll_next_inbound(cx)) => {
                    if !matches!(ev, Some(Ok(_))) {
                        break;
                    }
                }
            }
        }
    });
    Ok((
        out_stream.compat(),
        in_rx,
        DriverPair { c_stop, s_stop, c_drv, s_drv },
    ))
}

pub async fn run_generation_monotonic() -> Res<Value> {
    let mut sm = SessionStateMachine::new(TransportMode::Direct);
    let mut non_mono_rejected = 0u64;
    let mut dropped_total = 0u64;
    let mut injected_total = 0u64;
    let mut resurrection_count = 0u64;
    let mut case_reports = Vec::new();

    // Verify stale/non-monotonic generation cannot open sessions and terminals cannot resurrect.
    for (idx, terminal_msg) in [MsgType::Cancel, MsgType::Reject, MsgType::Error]
        .into_iter()
        .enumerate()
    {
        let gen_id = (idx as u64) + 1;
        sm.open_session(gen_id)?;
        require(sm.active_generation() == gen_id, "active generation mismatch")?;
        let expected_terminal = match terminal_msg {
            MsgType::Cancel => SessionState::Cancelled,
            MsgType::Reject => SessionState::Rejected,
            _ => SessionState::Failed,
        };
        let offer = WireFrame::json(
            gen_id,
            MsgType::FileOffer,
            &FileOfferPayload {
                target_id: "peer-a".to_string(),
                rel_path: "sample.bin".to_string(),
                file_size: 16,
                blake3_hex: blake3::hash(b"0123456789abcdef").to_hex().to_string(),
            },
        )?;
        sm.apply_frame(&offer)?;
        sm.apply_frame(&WireFrame::new(gen_id, terminal_msg, b"stop".to_vec()))?;
        require(sm.state() == expected_terminal, "failed to reach terminal state")?;

        // Attempt non-monotonic reopen (same and lower generations).
        for bad_gen in [0u64, gen_id.saturating_sub(1), gen_id] {
            if sm.open_session(bad_gen).is_err() {
                non_mono_rejected += 1;
            } else {
                resurrection_count += 1;
            }
        }

        let before_bytes = sm.accepted_data_bytes();
        let before_stale = sm.dropped_stale_frames();
        let before_term = sm.dropped_terminal_frames();
        let mut injected = Vec::new();
        // Inject stale generation frames and same-generation late frames.
        for g in 0..=gen_id {
            injected.push(WireFrame::new(g, MsgType::SessionOpen, Vec::new()));
            injected.push(WireFrame::new(g, MsgType::FileChunk, b"late-bytes".to_vec()));
            injected.push(WireFrame::new(g, MsgType::TransferDoneAck, Vec::new()));
        }
        let mut dropped_here = 0u64;
        for f in &injected {
            injected_total += 1;
            if sm.apply_frame(f).is_err() {
                dropped_here += 1;
            } else {
                resurrection_count += 1;
            }
            if sm.state() != expected_terminal {
                resurrection_count += 1;
            }
        }
        dropped_total += dropped_here;
        require(sm.accepted_data_bytes() == before_bytes, "late bytes accepted")?;
        require(
            (sm.dropped_stale_frames() - before_stale) + (sm.dropped_terminal_frames() - before_term)
                == dropped_here,
            "drop counter mismatch",
        )?;
        case_reports.push(json!({
            "generation": gen_id,
            "terminalState": sm.state().as_str(),
            "injected": injected.len(),
            "dropped": dropped_here,
        }));
    }

    // Real loopback yamux stream header check binding immutable generation.
    let (mut sender, receiver_rx, drivers) = open_yamux_pair_streams().await?;
    let stale_header = StreamHeader::new(2, StreamKind::Data);
    stale_header.write_to(&mut sender).await?;
    let mut receiver = receiver_rx.await?.compat();
    let rx_header = StreamHeader::read_from(&mut receiver).await?;
    let stream_header_err = sm.validate_stream_header(&rx_header);
    let stream_header_rejected = matches!(stream_header_err, Err(ProtoError::StaleGeneration { .. }));
    require(stream_header_rejected, "stale yamux stream header was not rejected")?;
    // Same-generation header on terminal session 3 must also be rejected.
    let term_header = StreamHeader::new(3, StreamKind::Data);
    term_header.write_to(&mut sender).await?;
    let rx_term_header = StreamHeader::read_from(&mut receiver).await?;
    let term_header_rejected = matches!(
        sm.validate_stream_header(&rx_term_header),
        Err(ProtoError::TerminalSession { .. })
    );
    require(term_header_rejected, "terminal yamux stream header was not rejected")?;
    drop(sender);
    drop(receiver);
    drivers.shutdown().await;

    require(resurrection_count == 0, "state machine resurrected after terminal")?;
    require(dropped_total == injected_total, "not all late frames dropped")?;
    Ok(json!({
        "scenario": "generation_monotonic",
        "state": "Pass",
        "nonMonotonicOpensRejected": non_mono_rejected,
        "injectedLateFrames": injected_total,
        "droppedLateFrames": dropped_total,
        "resurrectionCount": resurrection_count,
        "dataBytesAcceptedAfterTerminal": sm.accepted_data_bytes(),
        "staleYamuxStreamHeaderRejected": stream_header_rejected,
        "terminalYamuxStreamHeaderRejected": term_header_rejected,
        "cases": case_reports,
    }))
}

pub async fn run_ack_4_stages_and_empty_dir(work_dir: &Path) -> Res<Value> {
    let base = work_dir.join("ack-cases");
    fs::create_dir_all(&base)?;
    let payload = vec![0x5Au8; 64 * 1024];
    let payload_hex = blake3::hash(&payload).to_hex().to_string();
    let mut stage_results = Vec::new();

    for (idx, stage) in [
        "stage1_after_accept",
        "stage2_before_flush",
        "stage3_before_sync_and_publish",
        "stage4_before_transfer_done_ack",
    ]
    .into_iter()
    .enumerate()
    {
        let gen_id = (idx as u64) + 1;
        let case_dir = base.join(stage);
        fs::create_dir_all(&case_dir)?;
        let part_path = case_dir.join("payload.bin.part");
        let dst_path = case_dir.join("payload.bin");
        let (mut tx_stream, rx_in, drivers) = open_yamux_pair_streams().await?;
        let payload_tx = payload.clone();
        let hex_tx = payload_hex.clone();

        let send_task = tokio::spawn(async move {
            let mut sm = SessionStateMachine::new(TransportMode::Direct);
            let _ = sm.open_session(gen_id);
            let send_res: Res<()> = async {
                StreamHeader::new(gen_id, StreamKind::Control)
                    .write_to(&mut tx_stream)
                    .await?;
                WireFrame::json(
                    gen_id,
                    MsgType::FileOffer,
                    &FileOfferPayload {
                        target_id: "peer-ack".to_string(),
                        rel_path: "payload.bin".to_string(),
                        file_size: payload_tx.len() as u64,
                        blake3_hex: hex_tx,
                    },
                )?
                .write_to(&mut tx_stream)
                .await?;
                let _ = sm.apply_frame(&WireFrame::new(gen_id, MsgType::FileOffer, Vec::new()));
                let accept = WireFrame::read_from(&mut tx_stream).await?;
                require(accept.msg_type == MsgType::SessionAccept, "expected SessionAccept")?;
                // Stream chunks only if receiver hasn't closed yet.
                WireFrame::new(gen_id, MsgType::FileChunk, payload_tx)
                    .write_to(&mut tx_stream)
                    .await?;
                WireFrame::new(gen_id, MsgType::FileEnd, Vec::new())
                    .write_to(&mut tx_stream)
                    .await?;
                let ack = WireFrame::read_from(&mut tx_stream).await?;
                if ack.msg_type == MsgType::TransferDoneAck {
                    let _ = sm.apply_frame(&ack);
                    Ok(())
                } else {
                    Err("unexpected ack msg type".into())
                }
            }
            .await;
            if send_res.is_err() && !sm.state().is_terminal() {
                let _ = sm.apply_frame(&WireFrame::new(gen_id, MsgType::Error, b"stream_cut".to_vec()));
            }
            (sm.state().as_str().to_string(), send_res.err().map(|e| e.to_string()))
        });

        let part_rx = part_path.clone();
        let dst_rx = dst_path.clone();
        let hex_rx = payload_hex.clone();
        let stage_name = stage.to_string();
        let recv_task = tokio::spawn(async move {
            let mut rx_stream = rx_in.await?.compat();
            let hdr = StreamHeader::read_from(&mut rx_stream).await?;
            require(hdr.generation == gen_id, "rx hdr gen mismatch")?;
            let offer = WireFrame::read_from(&mut rx_stream).await?;
            require(offer.msg_type == MsgType::FileOffer, "expected FileOffer")?;
            WireFrame::new(gen_id, MsgType::SessionAccept, Vec::new())
                .write_to(&mut rx_stream)
                .await?;
            if stage_name == "stage1_after_accept" {
                drop(rx_stream);
                return Ok::<bool, DynErr>(false);
            }
            let chunk = WireFrame::read_from(&mut rx_stream).await?;
            require(chunk.msg_type == MsgType::FileChunk, "expected FileChunk")?;
            let mut buffered = std::io::BufWriter::with_capacity(128 * 1024, File::create_new(&part_rx)?);
            buffered.write_all(&chunk.payload)?;
            if stage_name == "stage2_before_flush" {
                // Drop buffered writer without flush/sync/publish, then cut stream and clean up.
                drop(buffered);
                let _ = fs::remove_file(&part_rx);
                drop(rx_stream);
                return Ok(false);
            }
            buffered.flush()?;
            let file = buffered.into_inner().map_err(|e| e.into_error())?;
            if stage_name == "stage3_before_sync_and_publish" {
                drop(file);
                let _ = fs::remove_file(&part_rx);
                drop(rx_stream);
                return Ok(false);
            }
            file.sync_all()?;
            drop(file);
            require(blake3_file(&part_rx)? == hex_rx, "stage4 part digest mismatch")?;
            publish_file(&part_rx, &dst_rx)?;
            sync_dir(dst_rx.parent().ok_or("missing parent")?)?;
            let _end = WireFrame::read_from(&mut rx_stream).await?;
            // Cut stream immediately BEFORE sending TransferDoneAck.
            drop(rx_stream);
            Ok(true)
        });

        let (sender_state, sender_err) = send_task.await?;
        let receiver_published = recv_task.await??;
        drivers.shutdown().await;
        require(sender_state != "PeerSaved", "sender falsely reported PeerSaved on cut stream")?;
        let final_exists = dst_path.exists();
        let part_exists = part_path.exists();
        if stage != "stage4_before_transfer_done_ack" {
            require(!final_exists, "unexpected final file before stage 4")?;
        } else {
            require(receiver_published && final_exists, "stage 4 should have published before ack cut")?;
        }
        require(!part_exists, "dangling .part file left behind")?;
        stage_results.push(json!({
            "stage": stage,
            "senderTerminalState": sender_state,
            "senderError": sender_err,
            "receiverPublished": receiver_published,
            "finalFileExists": final_exists,
            "partFileExists": part_exists,
        }));
    }

    // Empty directory publication test (0 bytes, must succeed with PeerSaved).
    let empty_base = base.join("empty_dir");
    fs::create_dir_all(&empty_base)?;
    let (mut tx_stream, rx_in, drivers) = open_yamux_pair_streams().await?;
    let gen_id = 5u64;
    let empty_base_rx = empty_base.clone();
    let send_empty = tokio::spawn(async move {
        let mut sm = SessionStateMachine::new(TransportMode::Direct);
        sm.open_session(gen_id)?;
        StreamHeader::new(gen_id, StreamKind::Control)
            .write_to(&mut tx_stream)
            .await?;
        let offer = WireFrame::json(
            gen_id,
            MsgType::EmptyDirOffer,
            &EmptyDirPayload {
                target_id: "peer-ack".to_string(),
                rel_path: "empty_folder".to_string(),
            },
        )?;
        offer.write_to(&mut tx_stream).await?;
        sm.apply_frame(&offer)?;
        let empty_mid_state = sm.state();
        require(empty_mid_state == SessionState::Syncing, "empty dir must enter Syncing before ACK")?;
        let ack = WireFrame::read_from(&mut tx_stream).await?;
        require(ack.msg_type == MsgType::TransferDoneAck, "empty dir missing TransferDoneAck")?;
        let body: TransferDoneAckPayload = serde_json::from_slice(&ack.payload)?;
        require(body.status == "PeerSaved" && body.bytes == 0 && body.entry_count == 1, "bad empty dir ack")?;
        sm.apply_frame(&ack)?;
        Ok::<(String, String, TransferDoneAckPayload), DynErr>((
            empty_mid_state.as_str().to_string(),
            sm.state().as_str().to_string(),
            body,
        ))
    });
    let recv_empty = tokio::spawn(async move {
        let mut rx_stream = rx_in.await?.compat();
        let hdr = StreamHeader::read_from(&mut rx_stream).await?;
        require(hdr.generation == gen_id, "empty dir gen mismatch")?;
        let offer = WireFrame::read_from(&mut rx_stream).await?;
        require(offer.msg_type == MsgType::EmptyDirOffer, "expected EmptyDirOffer")?;
        let payload: EmptyDirPayload = serde_json::from_slice(&offer.payload)?;
        require(
            !payload.rel_path.contains('/') && !payload.rel_path.contains(".."),
            "unsafe empty dir name",
        )?;
        let target = empty_base_rx.join(&payload.rel_path);
        fs::create_dir(&target)?;
        sync_dir(&target)?;
        sync_dir(&empty_base_rx)?;
        WireFrame::json(
            gen_id,
            MsgType::TransferDoneAck,
            &TransferDoneAckPayload {
                status: "PeerSaved".to_string(),
                bytes: 0,
                entry_count: 1,
                blake3_hex: None,
            },
        )?
        .write_to(&mut rx_stream)
        .await?;
        Ok::<(), DynErr>(())
    });
    let (empty_mid_state, empty_state, empty_ack) = send_empty.await??;
    recv_empty.await??;
    drivers.shutdown().await;
    let created_dir = empty_base.join("empty_folder");
    let child_count = fs::read_dir(&created_dir)?.count();
    require(empty_state == "PeerSaved" && created_dir.is_dir() && child_count == 0, "empty dir check failed")?;

    // Negative assertion: Receiving must reject TransferDoneAck directly (only Syncing -> PeerSaved).
    let mut neg_sm = SessionStateMachine::new(TransportMode::Direct);
    neg_sm.open_session(6)?;
    let mid = neg_sm.apply_frame(&WireFrame::new(6, MsgType::FileOffer, Vec::new()))?;
    require(mid == SessionState::Receiving, "expected Receiving after FileOffer")?;
    let neg_res = neg_sm.apply_frame(&WireFrame::new(6, MsgType::TransferDoneAck, Vec::new()));
    let receiving_direct_ack_rejected = matches!(
        neg_res,
        Err(ProtoError::InvalidTransition {
            from: SessionState::Receiving,
            msg: MsgType::TransferDoneAck,
        })
    ) && neg_sm.state() == SessionState::Receiving;
    require(receiving_direct_ack_rejected, "Receiving accepted TransferDoneAck directly")?;

    Ok(json!({
        "scenario": "ack_4_stages_and_empty_dir",
        "state": "Pass",
        "stages": stage_results,
        "receivingDirectAckRejected": receiving_direct_ack_rejected,
        "emptyDir": {
            "intermediateState": empty_mid_state,
            "senderTerminalState": empty_state,
            "ackStatus": empty_ack.status,
            "bytes": empty_ack.bytes,
            "entryCount": empty_ack.entry_count,
            "dirExists": created_dir.is_dir(),
            "childCount": child_count,
            "path": created_dir.to_string_lossy(),
        },
    }))
}

pub async fn run_partial_failure_preserve(work_dir: &Path) -> Res<Value> {
    let base = work_dir.join("partial");
    let src_dir = base.join("src");
    let dst_dir = base.join("dst");
    fs::create_dir_all(&src_dir)?;
    fs::create_dir_all(&dst_dir)?;

    let mut files = Vec::new();
    for i in 1..=10usize {
        let name = format!("file_{i:02}.bin");
        let path = src_dir.join(&name);
        let mut data = vec![0u8; 64 * 1024];
        for (pos, byte) in data.iter_mut().enumerate() {
            *byte = ((i * 31 + pos * 17 + (pos >> 8) * 13) & 0xFF) as u8;
        }
        fs::write(&path, &data)?;
        let digest = blake3::hash(&data).to_hex().to_string();
        files.push((i, name, data, digest));
    }

    let (mut tx_stream, rx_in, drivers) = open_yamux_pair_streams().await?;
    let gen_id = 1u64;
    let tx_files = files.clone();
    let send_task = tokio::spawn(async move {
        StreamHeader::new(gen_id, StreamKind::Data)
            .write_to(&mut tx_stream)
            .await?;
        let mut acks = Vec::new();
        for (idx, name, mut data, digest) in tx_files {
            WireFrame::json(
                gen_id,
                MsgType::FileOffer,
                &FileOfferPayload {
                    target_id: "peer-partial".to_string(),
                    rel_path: name.clone(),
                    file_size: data.len() as u64,
                    blake3_hex: digest,
                },
            )?
            .write_to(&mut tx_stream)
            .await?;
            // Inject digest mismatch on file #6 by flipping 1 byte after advertising genuine blake3.
            if idx == 6 && !data.is_empty() {
                data[0] ^= 0xFF;
            }
            WireFrame::new(gen_id, MsgType::FileChunk, data)
                .write_to(&mut tx_stream)
                .await?;
            let reply = WireFrame::read_from(&mut tx_stream).await?;
            match reply.msg_type {
                MsgType::TransferDoneAck => {
                    let body: TransferDoneAckPayload = serde_json::from_slice(&reply.payload)?;
                    acks.push((name, body.status));
                }
                MsgType::FileFailed => {
                    let err: ErrorPayload = serde_json::from_slice(&reply.payload)?;
                    acks.push((name, err.code));
                    break;
                }
                _ => return Err("unexpected reply in batch transfer".into()),
            }
        }
        Ok::<Vec<(String, String)>, DynErr>(acks)
    });

    let dst_rx = dst_dir.clone();
    let recv_task = tokio::spawn(async move {
        let mut rx_stream = rx_in.await?.compat();
        let hdr = StreamHeader::read_from(&mut rx_stream).await?;
        require(hdr.generation == gen_id, "partial gen mismatch")?;
        let mut succeeded = Vec::new();
        let mut failed = Vec::new();
        let mut part_cleanup_ms = 0.0f64;
        let mut part_path_checked = String::new();
        for _ in 0..10 {
            let offer_frame = WireFrame::read_from(&mut rx_stream).await?;
            let offer: FileOfferPayload = serde_json::from_slice(&offer_frame.payload)?;
            let chunk = WireFrame::read_from(&mut rx_stream).await?;
            require(chunk.msg_type == MsgType::FileChunk, "expected batch FileChunk")?;
            let part = dst_rx.join(format!("{}.part", offer.rel_path));
            let dst = dst_rx.join(&offer.rel_path);
            let mut file = File::create_new(&part)?;
            file.write_all(&chunk.payload)?;
            file.sync_all()?;
            drop(file);
            let got_digest = blake3_file(&part)?;
            if got_digest != offer.blake3_hex {
                let t0 = Instant::now();
                fs::remove_file(&part)?;
                sync_dir(&dst_rx)?;
                part_cleanup_ms = t0.elapsed().as_secs_f64() * 1000.0;
                part_path_checked = part.to_string_lossy().to_string();
                WireFrame::json(
                    gen_id,
                    MsgType::FileFailed,
                    &ErrorPayload {
                        code: "DigestMismatch".to_string(),
                        file: Some(offer.rel_path.clone()),
                    },
                )?
                .write_to(&mut rx_stream)
                .await?;
                failed.push(offer.rel_path);
                break;
            }
            publish_file(&part, &dst)?;
            sync_dir(&dst_rx)?;
            WireFrame::json(
                gen_id,
                MsgType::TransferDoneAck,
                &TransferDoneAckPayload {
                    status: "PeerSaved".to_string(),
                    bytes: offer.file_size,
                    entry_count: 1,
                    blake3_hex: Some(got_digest),
                },
            )?
            .write_to(&mut rx_stream)
            .await?;
            succeeded.push(offer.rel_path);
        }
        Ok::<(Vec<String>, Vec<String>, f64, String), DynErr>((
            succeeded,
            failed,
            part_cleanup_ms,
            part_path_checked,
        ))
    });

    let sender_acks = send_task.await??;
    let (succeeded, failed, part_cleanup_ms, part_path_checked) = recv_task.await??;
    drivers.shutdown().await;

    let incomplete: Vec<String> = files
        .iter()
        .skip(6)
        .map(|(_, name, _, _)| name.clone())
        .collect();
    require(succeeded.len() == 5 && failed.len() == 1 && incomplete.len() == 4, "bad partial split")?;
    require(sender_acks.len() == 6, "sender ack count mismatch")?;
    require(part_cleanup_ms <= 500.0, "part cleanup exceeded 500ms")?;

    let mut verified_hashes = serde_json::Map::new();
    for (idx, name, _, expected_hex) in &files {
        let final_path = dst_dir.join(name);
        if *idx <= 5 {
            require(final_path.is_file(), "succeeded file missing on disk")?;
            let got = blake3_file(&final_path)?;
            require(&got == expected_hex, "succeeded file digest corrupted")?;
            verified_hashes.insert(name.clone(), json!(got));
        } else {
            require(!final_path.exists(), "failed/incomplete file unexpectedly published")?;
        }
    }
    let part_exists_after = Path::new(&part_path_checked).exists();
    require(!part_exists_after, "failed .part still exists")?;

    Ok(json!({
        "scenario": "partial_failure_preserve",
        "state": "Pass",
        "dstDir": dst_dir.to_string_lossy(),
        "succeeded": succeeded,
        "failed": failed,
        "incomplete": incomplete,
        "verifiedSucceededHashes": verified_hashes,
        "partCleanupMs": part_cleanup_ms,
        "partExistsAfter": part_exists_after,
    }))
}

pub async fn run_fanout_isolation_12_choose_10(work_dir: &Path) -> Res<Value> {
    let base = work_dir.join("fanout");
    fs::create_dir_all(&base)?;
    // Deliberately choose IDs/addresses/lengths free of accidental "10" in target #1 wire bytes.
    let candidates: Vec<(String, String)> = [
        "alpha", "bravo", "charlie", "delta", "echo", "foxtrot",
        "golf", "hotel", "india", "juliet", "kilo", "lima",
    ]
    .into_iter()
    .enumerate()
    .map(|(i, label)| {
        let id = format!("peer-cand-{label}-{}", format!("{:02x}", i + 0x21));
        let addr = format!("198.51.100.{}:4{}0{}", i + 21, (i % 7) + 2, (i % 5) + 3);
        // Replace .100. so it doesn't accidentally contain substring "10" either!
        let addr_clean = addr.replace(".100.", ".22.");
        (id, addr_clean)
    })
    .collect();
    let selected = &candidates[..10];
    let excluded = &candidates[10..];
    let target1_id = selected[0].0.clone();

    // Neutral payload without "10" substring.
    let file_bytes = b"GRIDYARD_FANOUT_ISOLATED_PAYLOAD_DATA_BLOCK_XYZ_".repeat(48); // 2304 bytes
    let file_hex = blake3::hash(&file_bytes).to_hex().to_string();
    // Ensure hex doesn't interfere with ASCII audit check (note Python also parses frames).
    let tx_log = Arc::new(Mutex::new(Vec::new()));
    let mut delivered = 0usize;

    for (idx, (peer_id, _addr)) in selected.iter().enumerate() {
        let (mut tx_stream, rx_in, drivers) = if idx == 0 {
            open_tapped_yamux_stream(tx_log.clone()).await?
        } else {
            open_yamux_pair_streams().await?
        };
        let gen_id = (idx as u64) + 21; // avoid "10"
        let pid = peer_id.clone();
        let data = file_bytes.clone();
        let digest = file_hex.clone();
        let send_task = tokio::spawn(async move {
            StreamHeader::new(gen_id, StreamKind::Data)
                .write_to(&mut tx_stream)
                .await?;
            // Only target's own ID and file metadata are placed on the wire: zero fanout peers/counts.
            WireFrame::json(
                gen_id,
                MsgType::FileOffer,
                &FileOfferPayload {
                    target_id: pid,
                    rel_path: "shared.dat".to_string(),
                    file_size: data.len() as u64,
                    blake3_hex: digest,
                },
            )?
            .write_to(&mut tx_stream)
            .await?;
            WireFrame::new(gen_id, MsgType::FileChunk, data)
                .write_to(&mut tx_stream)
                .await?;
            let ack = WireFrame::read_from(&mut tx_stream).await?;
            require(ack.msg_type == MsgType::TransferDoneAck, "fanout target ack missing")?;
            Ok::<(), DynErr>(())
        });
        let expected_hex = file_hex.clone();
        let recv_task = tokio::spawn(async move {
            let mut rx_stream = rx_in.await?.compat();
            let _hdr = StreamHeader::read_from(&mut rx_stream).await?;
            let _offer = WireFrame::read_from(&mut rx_stream).await?;
            let chunk = WireFrame::read_from(&mut rx_stream).await?;
            let got = blake3::hash(&chunk.payload).to_hex().to_string();
            require(got == expected_hex, "fanout payload digest mismatch")?;
            WireFrame::json(
                gen_id,
                MsgType::TransferDoneAck,
                &TransferDoneAckPayload {
                    status: "PeerSaved".to_string(),
                    bytes: chunk.payload.len() as u64,
                    entry_count: 1,
                    blake3_hex: Some(got),
                },
            )?
            .write_to(&mut rx_stream)
            .await?;
            Ok::<(), DynErr>(())
        });
        send_task.await??;
        recv_task.await??;
        drivers.shutdown().await;
        delivered += 1;
    }

    let wire_bytes = tx_log
        .lock()
        .map_err(|_| "wire tap lock poisoned")?
        .clone();
    let wire_path = base.join("target1_wire.bin");
    fs::write(&wire_path, &wire_bytes)?;

    let other_selected: Vec<Value> = selected[1..]
        .iter()
        .map(|(id, addr)| json!({"id": id, "addr": addr}))
        .collect();
    let excluded_list: Vec<Value> = excluded
        .iter()
        .map(|(id, addr)| json!({"id": id, "addr": addr}))
        .collect();
    let manifest_path = base.join("fanout_manifest.json");
    let manifest = json!({
        "candidateCount": candidates.len(),
        "selectedCount": selected.len(),
        "deliveredCount": delivered,
        "target1Id": target1_id,
        "target1Addr": selected[0].1,
        "otherSelectedPeers": other_selected,
        "excludedPeers": excluded_list,
        "wireCapturePath": wire_path.to_string_lossy(),
        "wireCaptureBytes": wire_bytes.len(),
    });
    fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest)?)?;

    Ok(json!({
        "scenario": "fanout_isolation_12_choose_10",
        "state": "Pass",
        "candidateCount": candidates.len(),
        "selectedCount": selected.len(),
        "deliveredCount": delivered,
        "target1Id": target1_id,
        "wireCapturePath": wire_path.to_string_lossy(),
        "wireCaptureBytes": wire_bytes.len(),
        "manifestPath": manifest_path.to_string_lossy(),
    }))
}

pub async fn run_dec016_chat_direct_only() -> Res<Value> {
    let chat = ChatPayload {
        message_id: "msg-dec016-001".to_string(),
        text: "hello direct dec016".to_string(),
    };

    // Mode 1: Direct -> must succeed and deliver chat message.
    let (mut tx_d, rx_d_in, d_drivers) = open_yamux_pair_streams().await?;
    let chat_d = chat.clone();
    let send_d = tokio::spawn(async move {
        let mut sm = SessionStateMachine::new(TransportMode::Direct);
        sm.open_session(1)?;
        StreamHeader::new(1, StreamKind::Chat)
            .write_to(&mut tx_d)
            .await?;
        WireFrame::json(1, MsgType::ChatText, &chat_d)?
            .write_to(&mut tx_d)
            .await?;
        let ack = WireFrame::read_from(&mut tx_d).await?;
        require(ack.msg_type == MsgType::ChatAck, "expected ChatAck in Direct mode")?;
        sm.apply_frame(&ack)?;
        Ok::<(), DynErr>(())
    });
    let recv_d = tokio::spawn(async move {
        let mut rx_d = rx_d_in.await?.compat();
        let mut sm = SessionStateMachine::new(TransportMode::Direct);
        sm.open_session(1)?;
        let hdr = StreamHeader::read_from(&mut rx_d).await?;
        sm.validate_stream_header(&hdr)?;
        let frame = WireFrame::read_from(&mut rx_d).await?;
        sm.apply_frame(&frame)?;
        let decoded: ChatPayload = serde_json::from_slice(&frame.payload)?;
        require(decoded.text == "hello direct dec016", "direct chat text mismatch")?;
        WireFrame::new(1, MsgType::ChatAck, b"ok".to_vec())
            .write_to(&mut rx_d)
            .await?;
        Ok::<(u64, u64), DynErr>((sm.delivered_chat_count(), sm.delivered_chat_bytes()))
    });
    send_d.await??;
    let (direct_count, direct_bytes) = recv_d.await??;
    d_drivers.shutdown().await;
    require(direct_count == 1 && direct_bytes > 0, "direct chat not delivered")?;

    // Mode 2: Relay -> inject genuine ChatText frame on wire; receiver/relay layer rejects fail-closed.
    let (mut tx_r, rx_r_in, r_drivers) = open_yamux_pair_streams().await?;
    let chat_r = chat.clone();
    let send_r = tokio::spawn(async move {
        StreamHeader::new(1, StreamKind::Control)
            .write_to(&mut tx_r)
            .await?;
        WireFrame::json(1, MsgType::ChatText, &chat_r)?
            .write_to(&mut tx_r)
            .await?;
        let reply = WireFrame::read_from(&mut tx_r).await?;
        require(reply.msg_type == MsgType::Error, "expected Error reply on relayed chat")?;
        let err: ErrorPayload = serde_json::from_slice(&reply.payload)?;
        Ok::<String, DynErr>(err.code)
    });
    let recv_r = tokio::spawn(async move {
        let mut rx_r = rx_r_in.await?.compat();
        let mut sm = SessionStateMachine::new(TransportMode::Relay);
        sm.open_session(1)?;
        let hdr = StreamHeader::read_from(&mut rx_r).await?;
        sm.validate_stream_header(&hdr)?;
        let frame = WireFrame::read_from(&mut rx_r).await?;
        let res = sm.apply_frame(&frame);
        let err_code = match res {
            Err(e) => e.code().to_string(),
            Ok(_) => return Err("relay mode unexpectedly accepted ChatText".into()),
        };
        WireFrame::json(
            1,
            MsgType::Error,
            &ErrorPayload {
                code: err_code.clone(),
                file: None,
            },
        )?
        .write_to(&mut rx_r)
        .await?;
        Ok::<(String, u64, u64, u64), DynErr>((
            err_code,
            sm.delivered_chat_count(),
            sm.delivered_chat_bytes(),
            sm.rejected_relay_chat(),
        ))
    });
    let sender_got_code = send_r.await??;
    let (receiver_code, relay_count, relay_bytes, rejected_cnt) = recv_r.await??;
    r_drivers.shutdown().await;

    // Also verify Relay stream header with StreamKind::Chat is rejected immediately.
    let mut sm_hdr = SessionStateMachine::new(TransportMode::Relay);
    sm_hdr.open_session(1)?;
    require(sm_hdr.mode() == TransportMode::Relay, "expected relay mode")?;
    let hdr_code = match sm_hdr.validate_stream_header(&StreamHeader::new(1, StreamKind::Chat)) {
        Err(e) => e.code().to_string(),
        Ok(()) => return Err("relay mode accepted Chat stream header".into()),
    };

    require(
        sender_got_code == "ChatRelayForbidden"
            && receiver_code == "ChatRelayForbidden"
            && hdr_code == "ChatRelayForbidden",
        "unexpected DEC-016 error code",
    )?;
    require(relay_count == 0 && relay_bytes == 0 && rejected_cnt == 1, "relay delivered chat bytes")?;

    Ok(json!({
        "scenario": "dec016_chat_direct_only",
        "state": "Pass",
        "direct": {
            "deliveredCount": direct_count,
            "deliveredBytes": direct_bytes,
            "ackReceived": true,
        },
        "relay": {
            "senderErrorCode": sender_got_code,
            "receiverErrorCode": receiver_code,
            "streamHeaderErrorCode": hdr_code,
            "deliveredCount": relay_count,
            "deliveredBytes": relay_bytes,
            "rejectedCount": rejected_cnt,
        },
    }))
}
