// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]
//! 仅 Phase 0 回环调度/停机测量；字节为循环内存模式，不是产品文件协议。
mod tls;

use std::{future::Future, net::Shutdown, sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}}, time::Duration};
use futures::future::poll_fn;
use serde_json::{Value, json};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, sync::{Barrier, mpsc}, task::JoinHandle,
    time::{Instant, MissedTickBehavior, interval_at, sleep_until, timeout}};
use tokio_util::{compat::{Compat, FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt},
    sync::CancellationToken, task::TaskTracker};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;
const GIB: u64 = 1 << 30;
const MIB: f64 = (1 << 20) as f64;
const PERIOD: Duration = Duration::from_millis(20);
const STRONG_DURATION: Duration = Duration::from_secs(31);
const CHUNK: usize = 64 * 1024;
const FRAME: usize = 64;
const EXPECTED_TASKS: usize = 10;

pub fn require(ok: bool, error: &str) -> Result<()> {
    if !ok { return Err(error.to_string().into()); }
    Ok(())
}
pub fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }
fn ns(epoch: Instant) -> u64 { epoch.elapsed().as_nanos().min(u64::MAX as u128) as u64 }
fn lock<T>(value: &Mutex<T>) -> Result<std::sync::MutexGuard<'_,T>> {
    value.lock().map_err(|_| "measurement mutex poisoned".into())
}

#[derive(Clone)]
struct CloseSocket(Arc<std::net::TcpStream>);
impl CloseSocket {
    fn shutdown(&self) -> Result<()> {
        match self.0.shutdown(Shutdown::Both) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotConnected => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

#[derive(Default)]
struct Progress {
    bytes: AtomicU64, first: AtomicU64, last: AtomicU64, max_gap: AtomicU64,
    cycles: Mutex<Vec<Value>>,
}
impl Progress {
    fn add(&self, count: usize, epoch: Instant) {
        let now = ns(epoch);
        let _ = self.first.compare_exchange(0,now,Ordering::Relaxed,Ordering::Relaxed);
        let previous = self.last.swap(now,Ordering::Relaxed);
        if previous != 0 { self.max_gap.fetch_max(now.saturating_sub(previous),Ordering::Relaxed); }
        self.bytes.fetch_add(count as u64,Ordering::Relaxed);
    }
    fn json(&self, elapsed: Duration) -> Result<Value> {
        let bytes = self.bytes.load(Ordering::Relaxed);
        let active = self.last.load(Ordering::Relaxed).saturating_sub(self.first.load(Ordering::Relaxed));
        Ok(json!({"bytes":bytes,"first_progress_ns":self.first.load(Ordering::Relaxed),
            "last_progress_ns":self.last.load(Ordering::Relaxed),"active_span_seconds":active as f64/1e9,
            "wall_mib_s":bytes as f64/MIB/elapsed.as_secs_f64(),
            "active_mib_s":if active>0 {bytes as f64/MIB/(active as f64/1e9)}else{0.0},
            "max_progress_gap_ms":self.max_gap.load(Ordering::Relaxed) as f64/1e6,
            "completed_cycles":&*lock(&self.cycles)?}))
    }
}
#[derive(Default)]
struct Rtt {
    sent: AtomicU64, echoed: AtomicU64, last_sent: AtomicU64, max_gap: AtomicU64,
    max_lateness: AtomicU64, missed_slots: AtomicU64, samples: Mutex<Vec<Value>>,
}
impl Rtt {
    fn json(&self) -> Result<Value> {
        let samples = lock(&self.samples)?;
        let mut values: Vec<u64> = samples.iter().filter_map(|v| v["rtt_ns"].as_u64()).collect();
        values.sort_unstable();
        let rank = (values.len()*95).div_ceil(100);
        let p95 = rank.checked_sub(1).and_then(|i|values.get(i)).map(|v|*v as f64/1e6);
        Ok(json!({"sent_frames":self.sent.load(Ordering::Relaxed),
            "server_echoed_frames":self.echoed.load(Ordering::Relaxed),"received_frames":values.len(),
            "period_ms":20,"frame_bytes":FRAME,"p95_rtt_ms":p95,"quantile":"nearest-rank",
            "max_send_gap_ms":self.max_gap.load(Ordering::Relaxed) as f64/1e6,
            "max_schedule_lateness_ms":self.max_lateness.load(Ordering::Relaxed) as f64/1e6,
            "missed_send_slots":self.missed_slots.load(Ordering::Relaxed),"samples":&*samples}))
    }
}

struct Tasks { tracker: TaskTracker, handles: Vec<(String,JoinHandle<Result<Value>>)>, cancel: CancellationToken }
impl Tasks {
    fn new(cancel: CancellationToken) -> Self {
        Self { tracker: TaskTracker::new(), handles: Vec::new(), cancel }
    }
    fn spawn(&mut self, name: String, close: CloseSocket, work: impl Future<Output=Result<Value>> + Send + 'static) {
        let cancel = self.cancel.clone();
        let handle = self.tracker.spawn(async move {
            // work 在 select 外持有：先 shutdown 再销毁半帧，永不在失同步流上恢复。
            // 这里只销毁 I/O future，不丢弃 task。每个 JoinHandle 都在 finish 中 await。
            tokio::pin!(work);
            let result = tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    close.shutdown()?;
                    Ok(json!({"termination":"cancelled","half_frame_policy":"connection_shutdown_discard_never_resume"}))
                }
                result = &mut work => result,
            };
            if let Err(error) = result {
                // 另一 worker 可能正 poll I/O 时协调者已取消并 shutdown；只接纳预期关闭错误，保留原文。
                let shutdown_error = |e: &std::io::Error| matches!(e.kind(),
                    std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::BrokenPipe |
                    std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted |
                    std::io::ErrorKind::NotConnected | std::io::ErrorKind::WriteZero);
                let expected = error.downcast_ref::<std::io::Error>().is_some_and(shutdown_error)
                    || error.downcast_ref::<yamux::ConnectionError>().is_some_and(|e|match e {
                        yamux::ConnectionError::Closed => true,
                        yamux::ConnectionError::Io(e) => shutdown_error(e),
                        _ => false,
                    });
                if cancel.is_cancelled() && expected {
                    close.shutdown()?;
                    return Ok(json!({"termination":"cancelled_io","observed_error":error.to_string(),
                        "half_frame_policy":"connection_shutdown_discard_never_resume"}));
                }
                let closed = close.shutdown();
                cancel.cancel();
                return match closed {
                    Ok(()) => Err(error),
                    Err(close_error) => Err(format!("{error}; socket shutdown also failed: {close_error}").into()),
                };
            }
            result
        });
        self.handles.push((name,handle));
    }
    async fn finish(mut self, sockets: &[CloseSocket;2]) -> Result<Value> {
        let active = self.tracker.len();
        let t = Instant::now();
        self.cancel.cancel();
        let close_results = sockets.iter().map(|s| s.shutdown().map(|_|"ok".to_string()).unwrap_or_else(|e| e.to_string())).collect::<Vec<_>>();
        self.tracker.close();
        // timeout 只撤销 wait future，绝不撤销/遗弃注册任务。超时后仍显式排空所有 handle。
        let within_budget = timeout(Duration::from_millis(500),self.tracker.wait()).await.is_ok();
        let waited = t.elapsed();
        let mut forced_aborts = 0;
        if !within_budget && timeout(Duration::from_secs(5),self.tracker.wait()).await.is_err() {
            for (_,handle) in &self.handles { if !handle.is_finished() { handle.abort(); forced_aborts+=1; } }
        }
        let mut joined = Vec::new();
        let mut errors = Vec::new();
        for (name,handle) in self.handles.drain(..) {
            match handle.await {
                Ok(Ok(value)) => joined.push(json!({"name":name,"result":value})),
                Ok(Err(e)) => errors.push(json!({"name":name,"error":e.to_string()})),
                Err(e) => errors.push(json!({"name":name,"join_error":e.to_string()})),
            }
        }
        self.tracker.wait().await;
        let joined_at = t.elapsed();
        Ok(json!({"event":"shutdown","task_tracker_wait_ms":waited.as_secs_f64()*1000.0,
            "cancel_to_all_join_ms":joined_at.as_secs_f64()*1000.0,
            "within_500ms":within_budget && joined_at<=Duration::from_millis(500),
            "active_tasks_at_cancel":active,"expected_tasks":EXPECTED_TASKS,
            "registered_tasks":joined.len()+errors.len(),"joined_tasks":joined.len()+errors.len(),
            "tracker_remaining":self.tracker.len(),"orphan_tasks":self.tracker.len(),
            "forced_aborts":forced_aborts,"connection_shutdown":close_results,"tasks":joined,"errors":errors}))
    }
}

async fn driver<I>(io: I, mode: yamux::Mode, tx: mpsc::Sender<yamux::Stream>) -> Result<Value>
where I: futures::AsyncRead + futures::AsyncWrite + Send + Unpin + 'static {
    let mut config = yamux::Config::default();
    config.set_max_num_streams(8).set_max_connection_receive_window(Some(16*1024*1024))
        .set_split_send_size(16*1024).set_read_after_close(false);
    let mut connection = yamux::Connection::new(io,config,mode);
    if mode == yamux::Mode::Client {
        for _ in 0..4 {
            let stream = poll_fn(|cx| connection.poll_new_outbound(cx)).await?;
            tx.try_send(stream).map_err(|e|format!("outbound queue: {e}"))?;
        }
    }
    let mut accepted = 0;
    loop {
        // poll_next_inbound 保留 partial TLS/yamux 状态于 connection，只有整个连接取消时才丢弃。
        match poll_fn(|cx|connection.poll_next_inbound(cx)).await {
            Some(Ok(stream)) if mode == yamux::Mode::Server && accepted<4 => {
                accepted+=1;
                tx.try_send(stream).map_err(|e|format!("inbound queue: {e}"))?;
            }
            Some(Ok(_)) => return Err("unexpected fifth/reverse yamux stream".into()),
            Some(Err(e)) => return Err(e.into()),
            None => return Err(yamux::ConnectionError::Closed.into()),
        }
    }
}

type Stream = Compat<yamux::Stream>;
async fn file_sender(mut s: Stream, id: u8, ready: Arc<Barrier>, stats: Arc<Progress>, epoch: Instant, diagnostic: bool) -> Result<Value> {
    s.write_all(&[id]).await?;
    s.flush().await?;
    ready.wait().await;
    let cycle = if diagnostic {CHUNK as u64} else {GIB};
    let pattern = vec![b'A'+id;CHUNK];
    let mut total = 0u64;
    loop {
        let began = Instant::now();
        let mut left = cycle;
        while left>0 {
            let mut offset = 0;
            let n = left.min(CHUNK as u64) as usize;
            while offset<n {
                let wrote = s.write(&pattern[offset..n]).await?;
                require(wrote>0,"file write returned zero")?;
                stats.add(wrote,epoch);
                offset+=wrote;
                left-=wrote as u64;
            }
            tokio::task::yield_now().await;
        }
        s.flush().await?;
        let ack = s.read_u64().await?;
        total+=cycle;
        require(ack==total,"receiver byte acknowledgment mismatch")?;
        lock(&stats.cycles)?.push(json!({"bytes":cycle,"cumulative_acknowledged_bytes":total,
            "elapsed_seconds":began.elapsed().as_secs_f64(),"mib_s":cycle as f64/MIB/began.elapsed().as_secs_f64()}));
        if diagnostic { std::future::pending::<()>().await; }
    }
}
async fn file_receiver(mut s: Stream, id: u8, ready: Arc<Barrier>, stats: Arc<Progress>, epoch: Instant, diagnostic: bool) -> Result<Value> {
    ready.wait().await;
    let cycle = if diagnostic {CHUNK as u64} else {GIB};
    let mut buf = vec![0u8;CHUNK];
    let mut total = 0u64;
    loop {
        let began = Instant::now();
        let mut left = cycle;
        while left>0 {
            let n = s.read(&mut buf[..left.min(CHUNK as u64) as usize]).await?;
            if n==0 { return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof,"file EOF").into()); }
            require(buf[..n].iter().all(|b|*b==b'A'+id),"simulated file payload mismatch")?;
            stats.add(n,epoch);
            left-=n as u64;
            total+=n as u64;
            tokio::task::yield_now().await;
        }
        let elapsed = began.elapsed();
        lock(&stats.cycles)?.push(json!({"bytes":cycle,"cumulative_verified_bytes":total,
            "elapsed_seconds":elapsed.as_secs_f64(),"mib_s":cycle as f64/MIB/elapsed.as_secs_f64()}));
        s.write_u64(total).await?;
        s.flush().await?;
        if diagnostic { std::future::pending::<()>().await; }
    }
}

async fn small_client(mut s: Stream, id: u8, ready: Arc<Barrier>, stats: Arc<Rtt>, epoch: Instant) -> Result<Value> {
    s.write_all(&[id]).await?;
    s.flush().await?;
    ready.wait().await;
    let (mut reader,mut writer) = tokio::io::split(s);
    // 同一受跟踪 task 内同时驱动发送与回包，不用串行 ping-pong 将 20ms 发送偷偷变慢。
    let send = async {
        let mut timer = interval_at(Instant::now(),PERIOD);
        timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut sequence = 0u64;
        loop {
            let due = timer.tick().await;
            let now = Instant::now();
            let lateness = now.saturating_duration_since(due).as_nanos().min(u64::MAX as u128) as u64;
            stats.max_lateness.fetch_max(lateness,Ordering::Relaxed);
            if lateness>=PERIOD.as_nanos() as u64 { stats.missed_slots.fetch_add(lateness/(PERIOD.as_nanos() as u64),Ordering::Relaxed); }
            let at = ns(epoch);
            let last = stats.last_sent.swap(at,Ordering::Relaxed);
            if last!=0 { stats.max_gap.fetch_max(at.saturating_sub(last),Ordering::Relaxed); }
            let mut frame = [0x5au8;FRAME];
            frame[0] = id;
            frame[1..9].copy_from_slice(&sequence.to_be_bytes());
            frame[9..17].copy_from_slice(&at.to_be_bytes());
            writer.write_all(&frame).await?;
            writer.flush().await?;
            stats.sent.fetch_add(1,Ordering::Relaxed);
            sequence+=1;
        }
        #[allow(unreachable_code)] Ok::<(),Error>(())
    };
    let receive = async {
        let mut sequence = 0u64;
        loop {
            let mut frame = [0u8;FRAME];
            reader.read_exact(&mut frame).await?;
            let seq = u64::from_be_bytes(frame[1..9].try_into()?);
            let sent = u64::from_be_bytes(frame[9..17].try_into()?);
            require(frame[0]==id && seq==sequence && frame[17..].iter().all(|b|*b==0x5a),"small frame corrupted/reordered")?;
            let now = ns(epoch);
            require(sent<=now,"small frame future timestamp")?;
            lock(&stats.samples)?.push(json!({"sequence":seq,"sent_ns":sent,"rtt_ns":now-sent}));
            sequence+=1;
        }
        #[allow(unreachable_code)] Ok::<(),Error>(())
    };
    // 错误只退出本 task 的 I/O future，并立刻触发全连接拆除；绝不复用部分帧。
    tokio::try_join!(send,receive)?;
    Err("small frame loops exited unexpectedly".into())
}
async fn small_echo(mut s: Stream, ready: Arc<Barrier>, stats: Arc<Rtt>) -> Result<Value> {
    ready.wait().await;
    loop {
        let mut frame = [0u8;FRAME];
        s.read_exact(&mut frame).await?;
        s.write_all(&frame).await?;
        s.flush().await?;
        stats.echoed.fetch_add(1,Ordering::Relaxed);
    }
}

struct Measurements {
    sent: [Arc<Progress>;2], received: [Arc<Progress>;2], rtt: [Arc<Rtt>;2],
    barrier: Arc<Barrier>, epoch: Instant,
}
impl Measurements {
    fn new() -> Self {
        Self { sent: std::array::from_fn(|_|Arc::new(Progress::default())),
            received: std::array::from_fn(|_|Arc::new(Progress::default())),
            rtt: std::array::from_fn(|_|Arc::new(Rtt::default())),barrier: Arc::new(Barrier::new(9)),epoch: Instant::now() }
    }
}
async fn measure(tasks: &mut Tasks, crx: &mut mpsc::Receiver<yamux::Stream>, srx: &mut mpsc::Receiver<yamux::Stream>,
    sockets: &[CloseSocket;2], m: &Measurements, diagnostic: bool) -> Result<(Duration,Vec<Value>)> {
    let setup_cancel = tasks.cancel.clone();
    let setup = async {
        for id in 0..4u8 {
            let s = crx.recv().await.ok_or("missing outbound stream")?.compat();
            if id<2 {
                tasks.spawn(format!("file-{id}-sender"),sockets[0].clone(),file_sender(s,id,m.barrier.clone(),m.sent[id as usize].clone(),m.epoch,diagnostic));
            } else {
                tasks.spawn(format!("small-{id}-client"),sockets[0].clone(),small_client(s,id,m.barrier.clone(),m.rtt[(id-2) as usize].clone(),m.epoch));
            }
        }
        let mut seen = 0u8;
        for _ in 0..4 {
            let mut s = srx.recv().await.ok_or("missing inbound stream")?.compat();
            let id = s.read_u8().await?;
            require(id<4 && seen & (1<<id)==0,"unknown/duplicate diagnostic stream tag")?;
            seen |= 1<<id;
            if id<2 {
                tasks.spawn(format!("file-{id}-receiver"),sockets[1].clone(),file_receiver(s,id,m.barrier.clone(),m.received[id as usize].clone(),m.epoch,diagnostic));
            } else {
                tasks.spawn(format!("small-{id}-echo"),sockets[1].clone(),small_echo(s,m.barrier.clone(),m.rtt[(id-2) as usize].clone()));
            }
        }
        m.barrier.wait().await;
        Ok::<(),Error>(())
    };
    {
        // setup 在 select 外持有：超时/取消先 shutdown 两侧 TCP，再销毁半读 tag。
        tokio::pin!(setup);
        let outcome = tokio::select! {
            biased;
            _ = setup_cancel.cancelled() => Err::<(),Error>("task failed during startup".into()),
            _ = tokio::time::sleep(Duration::from_secs(5)) => Err("startup exceeded 5s".into()),
            result = &mut setup => result,
        };
        if outcome.is_err() { for socket in sockets { socket.shutdown()?; } }
        outcome?;
    }
    require(tasks.handles.len()==EXPECTED_TASKS,"task registration count mismatch")?;
    let started = Instant::now();
    let duration = if diagnostic { Duration::from_millis(100) } else {STRONG_DURATION};
    let mut samples = Vec::new();
    let mut previous = [0u64;2];
    let mut tick = started + duration.min(Duration::from_secs(1));
    loop {
        tokio::select! {
            biased;
            _ = tasks.cancel.cancelled() => return Err("task failed during active measurement".into()),
            _ = sleep_until(tick) => {},
        }
        let counts = m.received.each_ref().map(|v|v.bytes.load(Ordering::Relaxed));
        let delta = [counts[0]-previous[0],counts[1]-previous[1]];
        let sample = json!({"event":"activity","elapsed_seconds":started.elapsed().as_secs_f64(),
            "received_bytes":counts,"delta_received_bytes":delta});
        println!("{sample}");
        samples.push(sample);
        previous=counts;
        if started.elapsed()>=duration { break; }
        tick+=Duration::from_secs(1);
    }
    Ok((started.elapsed(),samples))
}

fn criteria(files: &[Value], small: &[Value], shutdown: &Value, activity: &[Value], elapsed: Duration) -> Value {
    let files_ok = files.iter().all(|f| f["receiver"]["bytes"].as_u64().is_some_and(|n|n>=GIB)
        && f["receiver"]["active_span_seconds"].as_f64().is_some_and(|v|v>=30.0)
        && f["receiver"]["wall_mib_s"].as_f64().is_some_and(|v|v>=100.0)
        && f["receiver"]["max_progress_gap_ms"].as_f64().is_some_and(|v|v<500.0)
        && f["receiver"]["completed_cycles"].as_array().is_some_and(|v|!v.is_empty())
        && f["sender"]["completed_cycles"].as_array().is_some_and(|v|!v.is_empty()));
    let activity_ok = activity.len()>=30 && activity.iter().all(|v|
        v["delta_received_bytes"].as_array().is_some_and(|a|a.len()==2 && a.iter().all(|n|n.as_u64().is_some_and(|n|n>0))));
    let small_ok = small.iter().all(|r|r["p95_rtt_ms"].as_f64().is_some_and(|v|v<50.0)
        && r["received_frames"].as_u64().is_some_and(|v|v>=1500)
        && r["sent_frames"].as_u64().is_some_and(|v|v>=1500)
        && r["missed_send_slots"]==0);
    let latest_start = files.iter().filter_map(|f|f["receiver"]["first_progress_ns"].as_u64()).max();
    let earliest_end = files.iter().filter_map(|f|f["receiver"]["last_progress_ns"].as_u64()).min();
    let overlap_ns = earliest_end.zip(latest_start).map(|(end,start)|end.saturating_sub(start));
    let overlap_ok = overlap_ns.is_some_and(|n|n>=30_000_000_000);
    let drain_ok = shutdown["within_500ms"]==true && shutdown["orphan_tasks"]==0 && shutdown["tracker_remaining"]==0
        && shutdown["registered_tasks"]==EXPECTED_TASKS && shutdown["joined_tasks"]==EXPECTED_TASKS
        && shutdown["active_tasks_at_cancel"]==EXPECTED_TASKS && shutdown["forced_aborts"]==0
        && shutdown["errors"].as_array().is_some_and(|v|v.is_empty())
        && shutdown["connection_shutdown"].as_array().is_some_and(|a|a.iter().all(|v|v=="ok"));
    json!({"tls_and_negative_pins":true,"two_1gib_sustained_files_each_at_least_100mib_s":files_ok,
        "simultaneous_file_activity_seconds":overlap_ns.map(|n|n as f64/1e9),
        "continuous_activity_at_least_30s":elapsed.as_secs_f64()>=30.0 && activity_ok && overlap_ok,
        "both_20ms_small_streams_p95_lt_50ms":small_ok,"all_tasks_joined_le_500ms_zero_orphans":drain_ok,
        "all":files_ok && activity_ok && overlap_ok && small_ok && drain_ok && elapsed.as_secs_f64()>=30.0})
}

async fn run(diagnostic: bool) -> Result<bool> {
    let (client,server,sockets,tls_evidence) = tls::prepare().await?;
    let cancel = CancellationToken::new();
    let mut tasks = Tasks::new(cancel);
    let (ctx,mut crx) = mpsc::channel(4);
    let (stx,mut srx) = mpsc::channel(4);
    tasks.spawn("yamux-client-driver".into(),sockets[0].clone(),driver(client.compat(),yamux::Mode::Client,ctx));
    tasks.spawn("yamux-server-driver".into(),sockets[1].clone(),driver(server.compat(),yamux::Mode::Server,stx));
    let m = Measurements::new();
    let measured = measure(&mut tasks,&mut crx,&mut srx,&sockets,&m,diagnostic).await;
    // 无论启动/运行成功与否均走同一显式取消、TaskTracker.wait、逐 handle join。
    let shutdown = tasks.finish(&sockets).await?;
    println!("{shutdown}");
    let (elapsed,activity) = measured?;
    let files = (0..2).map(|i| Ok(json!({"id":i,"cycle_bytes":if diagnostic {CHUNK as u64}else{GIB},
        "sender":m.sent[i].json(elapsed)?,"receiver":m.received[i].json(elapsed)?}))).collect::<Result<Vec<_>>>()?;
    let small = m.rtt.iter().map(|s|s.json()).collect::<Result<Vec<_>>>()?;
    let checks = if diagnostic {json!({"all":null,"reason":"diagnostic-only; no strong criteria evaluated"})}
        else { criteria(&files,&small,&shutdown,&activity,elapsed) };
    let diagnostic_ok = files.iter().all(|f|f["receiver"]["bytes"]==CHUNK && f["sender"]["completed_cycles"].as_array().is_some_and(|v|v.len()==1))
        && small.iter().all(|s|s["received_frames"].as_u64().is_some_and(|v|v>0))
        && shutdown["within_500ms"]==true && shutdown["orphan_tasks"]==0 && shutdown["errors"].as_array().is_some_and(|v|v.is_empty());
    let ok = if diagnostic {diagnostic_ok} else {checks["all"]==true};
    let output = json!({"item":"P0-M1","scope":if diagnostic {"diagnostic-only"}else{"full-strong"},
        "state":if diagnostic {"NotRun"}else if ok {"Pass"}else{"Fail"},"diagnostic_ok":if diagnostic {Some(ok)}else{None},
        "platform":std::env::consts::OS,"arch":std::env::consts::ARCH,"runtime":"tokio 4 workers",
        "elapsed_seconds":elapsed.as_secs_f64(),"cycle_bytes":if diagnostic {CHUNK as u64}else{GIB},
        "strong_min_seconds":30,"tls":tls_evidence,"files":files,"small_streams":small,"shutdown":shutdown,
        "activity":activity,"criteria":checks,"transport":"loopback TCP + rustls TLS1.3 RFC7250 RPK + yamux",
        "versions":{"rustls":"0.23.46","yamux":"0.13.10","tokio":"1.54.1","tokio_rustls":"0.26.6","tokio_util":"0.7.20","ring":"0.17.14"}});
    println!("{output}");
    Ok(ok)
}

#[tokio::main(flavor="multi_thread",worker_threads=4)]
async fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let diagnostic = args.as_slice()==["--diagnostic"];
    if !diagnostic && args.as_slice()!=["--full"] {
        eprintln!("usage: p0-m1-rpk-yamux --full | --diagnostic (never full acceptance)");
        return std::process::ExitCode::from(2);
    }
    match run(diagnostic).await {
        Ok(true) => std::process::ExitCode::SUCCESS,
        Ok(false) => std::process::ExitCode::from(20),
        Err(e) => { eprintln!("{}",json!({"item":"P0-M1","state":"Fail","error":e.to_string(),"scope":if diagnostic {"diagnostic-only"}else{"full-strong"}})); std::process::ExitCode::from(20) }
    }
}
