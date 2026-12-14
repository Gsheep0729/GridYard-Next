// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]

use crate::digest::sha256;
use p0_m2_fs_atomic_primitive::{Mode, PublishError, Trace, publish_once};
use std::{
    collections::BTreeSet,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read, Write},
    os::{linux::net::SocketAddrExt, unix::{fs::{DirBuilderExt, MetadataExt, OpenOptionsExt}, net::{SocketAddr, UnixListener, UnixStream}}},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

type R<T> = Result<T, String>;
const ROOT: &str = "/home/gy_ubuntu/QT_Code_gy/GridYard-Next";
const BYTES: usize = 65_536;
const WAIT: Duration = Duration::from_secs(30);
const WRITERS: u32 = 9;

fn need(condition: bool, message: &str) -> R<()> {
    if condition { Ok(()) } else { Err(message.to_owned()) }
}
fn io<T>(result: io::Result<T>) -> R<T> { result.map_err(|e| e.to_string()) }
fn number(value: &str) -> R<u64> { value.parse::<u64>().map_err(|e| e.to_string()) }
fn field<'a>(parts: &'a [&str], index: usize) -> R<&'a str> {
    parts.get(index).copied().ok_or_else(|| "missing wire field".to_owned())
}
fn num(parts: &[&str], index: usize) -> R<u64> { number(field(parts, index)?) }
fn narrow(value: u64) -> R<u32> { u32::try_from(value).map_err(|e| e.to_string()) }
fn stamp() -> R<u128> {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).map_err(|e| e.to_string())
}
fn json(value: &str) -> String {
    let mut result = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' => result.push_str("\\\""), '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"), '\r' => result.push_str("\\r"), '\t' => result.push_str("\\t"),
            c if c.is_control() => result.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => result.push(c),
        }
    }
    result.push('"');
    result
}
fn emit(line: String) -> R<()> {
    println!("{line}");
    io(io::stdout().flush())
}
fn directory(path: &Path) -> R<()> { io(DirBuilder::new().mode(0o700).create(path)) }
fn new_file(path: &Path) -> R<File> {
    io(OpenOptions::new().write(true).create_new(true).mode(0o600).open(path))
}
fn save(path: &Path, bytes: &[u8]) -> R<()> {
    let mut file = new_file(path)?;
    io(file.write_all(bytes))?;
    io(file.sync_all())
}
fn filename(index: u32) -> String {
    if index == 0 { "collision.bin".to_owned() } else { format!("collision ({index}).bin") }
}
fn payload(scenario: &str, round: u32, writer: u32) -> Vec<u8> {
    let mut data = vec![0_u8; BYTES];
    let mut state = 0x7a6e_0913_d544_aa01_u64 ^ (u64::from(round) << 24) ^ u64::from(writer);
    for b in scenario.bytes() { state = state.wrapping_mul(257).wrapping_add(u64::from(b)); }
    for byte in &mut data {
        state ^= state << 13; state ^= state >> 7; state ^= state << 17;
        *byte = state as u8;
    }
    let header = format!("P0-M2|{scenario}|round={round}|writer={writer}|bytes={BYTES}\n");
    for (slot, value) in data.iter_mut().zip(header.bytes()) { *slot = value; }
    data
}
fn trace_json(t: Trace) -> String {
    format!("{{\"renameAttempts\":{},\"kernelRenameat2Calls\":{},\"einval\":{},\"hardLinkFallbackAttempts\":{},\"kernelHardLinkCalls\":{},\"unlinkCalls\":{},\"injectedEinval\":{},\"injectedHardLinkDenials\":{}}}",
        t.rename_attempts, t.kernel_rename_calls, t.einval, t.fallback_attempts,
        t.kernel_hard_link_calls, t.unlink_calls, t.injected_einval, t.injected_hard_link_denials)
}

// M2a/b/c 共用的唯一避让循环。只有 Collision 才试 (n)，其余错误原样 fail-closed。
fn publish(source: &Path, destination: &Path, mode: Mode, trace: &mut Trace) -> Result<u32, PublishError> {
    for index in 0..=1024 {
        match publish_once(source, &destination.join(filename(index)), mode, trace) {
            Ok(()) => return Ok(index),
            Err(PublishError::Collision) => continue,
            Err(error) => return Err(error),
        }
    }
    Err(PublishError::Io(io::Error::other("bounded collision budget exhausted")))
}

fn read_record(stream: &mut UnixStream) -> R<String> {
    let mut record = Vec::new();
    loop {
        let mut byte = [0_u8; 1];
        io(stream.read_exact(&mut byte))?;
        if byte[0] == b'\n' { break; }
        need(record.len() < 4096, "oversize control record")?;
        record.push(byte[0]);
    }
    String::from_utf8(record).map_err(|e| e.to_string())
}
fn tid() -> R<u32> {
    let link = io(fs::read_link("/proc/thread-self"))?;
    let value = link.file_name().and_then(|n| n.to_str()).ok_or_else(|| "no Linux task id".to_owned())?;
    narrow(number(value)?)
}

fn participant(round_dir: &Path, endpoint: &str, scenario: &str, round: u32, id: u32) -> R<()> {
    need(id < WRITERS, "invalid writer id")?;
    let bytes = payload(scenario, round, id);
    let source = round_dir.join("sources").join(format!("writer-{id}.part"));
    save(&source, &bytes)?; // 句柄在 READY 前关闭，所有内容先完整落盘。
    let address = io(SocketAddr::from_abstract_name(endpoint.as_bytes()))?;
    let mut stream = io(UnixStream::connect_addr(&address))?;
    io(stream.set_read_timeout(Some(WAIT)))?;
    io(stream.set_write_timeout(Some(WAIT)))?;
    let ready = format!("READY {id} {} {} {}\n", std::process::id(), tid()?, sha256(&bytes));
    io(stream.write_all(ready.as_bytes()))?;
    let deadline = Instant::now() + WAIT;
    // 九方共享同一个开始屏障；它只控制起跑，不参与原子发布或候选名归属。
    loop {
        match fs::metadata(round_dir.join("release.gate")) {
            Ok(metadata) => { need(metadata.is_file(), "invalid start gate")?; break; }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
        need(Instant::now() < deadline, "start barrier timeout")?;
        thread::sleep(Duration::from_micros(100));
    }
    let started = stamp()?;
    let mut trace = Trace::default();
    let index = publish(&source, &round_dir.join("published"), Mode::Kernel, &mut trace)
        .map_err(|e| format!("writer {id}: {e}; trace={trace:?}"))?;
    let ended = stamp()?;
    let done = format!("DONE {id} {index} {started} {ended} {} {} {} {} {} {} {} {}\n",
        trace.rename_attempts, trace.kernel_rename_calls, trace.einval, trace.fallback_attempts,
        trace.kernel_hard_link_calls, trace.unlink_calls, trace.injected_einval, trace.injected_hard_link_denials);
    io(stream.write_all(done.as_bytes()))
}

struct Ready { id: u32, pid: u32, tid: u32, stream: UnixStream }
struct Finished { id: u32, index: u32, trace: Trace, started: u128, ended: u128 }
struct Race { peers: Vec<Ready>, results: Vec<Finished>, released: u128 }

fn coordinate(listener: &UnixListener, dir: &Path, scenario: &str, round: u32, child_pid: u32) -> R<Race> {
    let deadline = Instant::now() + WAIT;
    let mut peers = Vec::new();
    while peers.len() < WRITERS as usize {
        need(Instant::now() < deadline, "nine-party READY barrier timeout")?;
        let (mut stream, _) = match listener.accept() {
            Ok(pair) => pair,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(1)); continue;
            }
            Err(error) => return Err(error.to_string()),
        };
        io(stream.set_read_timeout(Some(WAIT)))?;
        let raw = read_record(&mut stream)?;
        save(&dir.join(format!("ready-{}.wire", peers.len())), raw.as_bytes())?;
        let parts: Vec<_> = raw.split_whitespace().collect();
        need(parts.len() == 5 && field(&parts, 0)? == "READY", "malformed READY")?;
        let id = narrow(num(&parts, 1)?)?;
        let pid = narrow(num(&parts, 2)?)?;
        let task = narrow(num(&parts, 3)?)?;
        need(id < WRITERS && peers.iter().all(|p: &Ready| p.id != id), "duplicate/invalid READY id")?;
        need(pid == if id == 8 { child_pid } else { std::process::id() }, "writer not in required OS process")?;
        need(if id == 8 { task == pid } else { task != pid }, "writer lacks required native thread identity")?;
        need(peers.iter().all(|p| p.tid != task), "duplicate native thread identity")?;
        need(field(&parts, 4)? == sha256(&payload(scenario, round, id)), "wrong prepared source hash")?;
        emit(format!("{{\"event\":\"ready\",\"item\":{},\"round\":{round},\"writer\":{id},\"pid\":{pid},\"tid\":{task},\"external\":{},\"sha256\":{}}}", json(scenario), id == 8, json(field(&parts, 4)?)))?;
        peers.push(Ready { id, pid, tid: task, stream });
    }
    need(child_pid != std::process::id(), "external writer is not a separate OS process")?;
    // 任何发布前，检查原名起始状态及九份临时内容；外进程已经发送 READY。
    let original = dir.join("published/collision.bin");
    if scenario == "P0-M2a" {
        need(io(fs::read(&original))? == payload("sentinel", round, 99), "sentinel changed before release")?;
    } else {
        need(!io(original.try_exists())?, "M2b original exists before release")?;
    }
    let prepared = io(io(fs::read_dir(dir.join("sources")))?.collect::<io::Result<Vec<_>>>())?;
    need(prepared.len() == 9, "nine sources not prepared before release")?;
    let released = stamp()?;
    let gate = new_file(&dir.join("release.gate"))?;
    drop(gate);
    emit(format!("{{\"event\":\"release\",\"item\":{},\"round\":{round},\"readyBeforeRelease\":{},\"internalThreads\":8,\"externalProcesses\":1,\"externalPid\":{child_pid},\"releasedUnixNs\":{released}}}", json(scenario), peers.len()))?;
    let mut results = Vec::new();
    let finish_deadline = Instant::now() + WAIT;
    for peer in &mut peers {
        let remaining = finish_deadline.checked_duration_since(Instant::now()).ok_or_else(|| "publish completion timeout".to_owned())?;
        io(peer.stream.set_read_timeout(Some(remaining)))?;
        let raw = read_record(&mut peer.stream)?;
        save(&dir.join(format!("done-{}.wire", peer.id)), raw.as_bytes())?;
        let parts: Vec<_> = raw.split_whitespace().collect();
        need(parts.len() == 13 && field(&parts, 0)? == "DONE", "malformed DONE")?;
        need(narrow(num(&parts, 1)?)? == peer.id, "DONE id mismatch")?;
        let index = narrow(num(&parts, 2)?)?;
        need(index <= 1024, "invalid destination index")?;
        let started = field(&parts, 3)?.parse::<u128>().map_err(|e| e.to_string())?;
        let ended = field(&parts, 4)?.parse::<u128>().map_err(|e| e.to_string())?;
        need(started >= released && ended >= started, "writer published outside start barrier")?;
        let trace = Trace { rename_attempts: num(&parts, 5)?, kernel_rename_calls: num(&parts, 6)?,
            einval: num(&parts, 7)?, fallback_attempts: num(&parts, 8)?, kernel_hard_link_calls: num(&parts, 9)?,
            unlink_calls: num(&parts, 10)?, injected_einval: num(&parts, 11)?, injected_hard_link_denials: num(&parts, 12)? };
        need(trace.rename_attempts == u64::from(index) + 1 && trace.kernel_rename_calls == trace.rename_attempts,
            "M2a/b did not use kernel renameat2 for each candidate")?;
        need(trace.injected_einval == 0 && trace.injected_hard_link_denials == 0, "fault injection forbidden in M2a/b")?;
        need(trace.einval == trace.fallback_attempts && trace.kernel_hard_link_calls == trace.fallback_attempts
            && trace.unlink_calls <= 1, "invalid real fallback trace")?;
        results.push(Finished { id: peer.id, index, trace, started, ended });
    }
    Ok(Race { peers, results, released })
}

fn reap(child: &mut Child) -> R<()> {
    let deadline = Instant::now() + WAIT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                emit(format!("{{\"event\":\"worker-wait\",\"pid\":{},\"endedUnixNs\":{},\"exitCode\":{},\"rawStatus\":{}}}",
                    child.id(), stamp()?, status.code().map(|c| c.to_string()).unwrap_or_else(|| "null".to_owned()),
                    json(&format!("{status:?}"))))?;
                return need(status.success(), &format!("external worker exit {status}"));
            },
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(1)),
            Ok(None) => {
                let kill = child.kill(); // 只处置本轮自己 spawn 的直属进程，不按名称/会话搜索。
                let waited = child.wait();
                return Err(format!("external worker timeout; kill={kill:?}; wait={waited:?}"));
            }
            Err(error) => {
                let kill = child.kill();
                let waited = child.wait();
                return Err(format!("external worker wait failed: {error}; kill={kill:?}; wait={waited:?}"));
            }
        }
    }
}

fn race(work: &Path, scenario: &str, round: u32) -> R<Trace> {
    let dir = work.join(format!("{scenario}-{round:03}"));
    directory(&dir)?;
    directory(&dir.join("sources"))?;
    directory(&dir.join("published"))?;
    let sentinel = payload("sentinel", round, 99);
    if scenario == "P0-M2a" { save(&dir.join("published/collision.bin"), &sentinel)?; }
    let endpoint = format!("p0-m2-{}-{}", std::process::id(), stamp()?);
    let address = io(SocketAddr::from_abstract_name(endpoint.as_bytes()))?;
    let listener = io(UnixListener::bind_addr(&address))?;
    io(listener.set_nonblocking(true))?;
    let exe = io(std::env::current_exe())?;
    let worker_argv = [exe.to_string_lossy().into_owned(), "--worker".to_owned(),
        dir.to_string_lossy().into_owned(), endpoint.clone(), scenario.to_owned(), round.to_string(), "8".to_owned()];
    let argv_json = worker_argv.iter().map(|arg| json(arg)).collect::<Vec<_>>().join(",");
    let before_spawn = stamp()?;
    let command_record = format!("{{\"event\":\"worker-command\",\"item\":{},\"round\":{round},\"argv\":[{argv_json}],\"cwd\":{},\"environmentPolicy\":\"inherit approved receipt environment unchanged; no values copied to child log\",\"beforeSpawnUnixNs\":{before_spawn},\"stdout\":\"worker.stdout.log\",\"stderr\":\"worker.stderr.log\"}}",
        json(scenario), json(&io(std::env::current_dir())?.to_string_lossy()));
    save(&dir.join("worker-command.json"), command_record.as_bytes())?;
    emit(command_record)?;
    // 外部进程在启动内部线程之前 spawn，绝不等线程完成才补测外进程。
    let mut child = io(Command::new(&exe).args(&worker_argv[1..])
        .stdin(Stdio::null()).stdout(new_file(&dir.join("worker.stdout.log"))?)
        .stderr(new_file(&dir.join("worker.stderr.log"))?).spawn())?;
    let child_pid = child.id();
    let gathered = thread::scope(|scope| {
        let mut handles = Vec::new();
        let mut spawn_error = None;
        for id in 0..8 {
            let dir = &dir;
            let endpoint = &endpoint;
            match thread::Builder::new().name(format!("m2-writer-{id}")).spawn_scoped(scope,
                move || participant(dir, endpoint, scenario, round, id)) {
                Ok(handle) => handles.push(handle),
                Err(error) => { spawn_error = Some(error.to_string()); break; }
            }
        }
        let collected = match spawn_error {
            Some(error) => Err(error),
            None => coordinate(&listener, &dir, scenario, round, child_pid),
        };
        let mut join_errors = Vec::new();
        for handle in handles {
            match handle.join() {
                Ok(Ok(())) => {}
                Ok(Err(error)) => join_errors.push(error),
                Err(_) => join_errors.push("native writer thread panicked".to_owned()),
            }
        }
        match collected {
            Err(error) => Err(format!("{error}; threadErrors={join_errors:?}")),
            Ok(value) => { need(join_errors.is_empty(), &format!("thread errors: {join_errors:?}"))?; Ok(value) }
        }
    });
    let child_result = reap(&mut child);
    // 不使用早退丢弃活跃 child；所有线程及 child 已先显式 join/wait。
    let worker_stdout = io(fs::read(dir.join("worker.stdout.log")))?;
    let worker_stderr = io(fs::read(dir.join("worker.stderr.log")))?;
    io(io::stdout().write_all(&worker_stdout))?;
    io(io::stderr().write_all(&worker_stderr))?;
    emit(format!("{{\"event\":\"worker-output\",\"pid\":{child_pid},\"stdoutBytes\":{},\"stderrBytes\":{},\"stdoutSha256\":{},\"stderrSha256\":{}}}",
        worker_stdout.len(), worker_stderr.len(), json(&sha256(&worker_stdout)), json(&sha256(&worker_stderr))))?;
    let result = gathered?;
    child_result?;
    need(result.results.len() == 9, "not all nine publishers completed")?;
    let wins = result.results.iter().filter(|p| p.index == 0).count();
    need(wins == usize::from(scenario == "P0-M2b"), "wrong number of original-name winners")?;
    let mut names = BTreeSet::new();
    let mut hashes = BTreeSet::new();
    let mut total = Trace::default();
    for writer in &result.results {
        need(names.insert(filename(writer.index)), "two writers claim same destination")?;
        let file = dir.join("published").join(filename(writer.index));
        let actual = io(fs::read(&file))?;
        let expected = payload(scenario, round, writer.id);
        need(actual == expected, "byte-for-byte content mismatch / overwritten writer")?;
        let digest = sha256(&actual);
        need(digest == sha256(&expected), "writer digest mismatch")?;
        need(hashes.insert(digest.clone()), "nine payloads are not distinct")?;
        let metadata = io(fs::symlink_metadata(&file))?;
        need(metadata.is_file() && metadata.nlink() == 1, "artifact is not an independent regular file")?;
        total.add(writer.trace);
        let peer = result.peers.iter().find(|p| p.id == writer.id).ok_or_else(|| "missing writer identity".to_owned())?;
        emit(format!("{{\"event\":\"artifact\",\"item\":{},\"round\":{round},\"writer\":{},\"pid\":{},\"tid\":{},\"external\":{},\"name\":{},\"bytes\":{},\"sha256\":{},\"byteExact\":true,\"startUnixNs\":{},\"endUnixNs\":{},\"trace\":{}}}",
            json(scenario), writer.id, peer.pid, peer.tid, writer.id == 8, json(&filename(writer.index)),
            actual.len(), json(&digest), writer.started, writer.ended, trace_json(writer.trace)))?;
    }
    let expected_names: BTreeSet<_> = if scenario == "P0-M2a" {
        (1..=9).map(filename).collect()
    } else { (0..9).map(filename).collect() };
    need(names == expected_names, "unexpected avoidance name set")?;
    let sentinel_after = if scenario == "P0-M2a" {
        let after = io(fs::read(dir.join("published/collision.bin")))?;
        need(after == sentinel && sha256(&after) == sha256(&sentinel), "sentinel modified / overwritten")?;
        names.insert("collision.bin".to_owned());
        json(&sha256(&after))
    } else { "null".to_owned() };
    let mut actual_names = BTreeSet::new();
    for entry in io(fs::read_dir(dir.join("published")))? {
        let name = io(entry)?.file_name().into_string().map_err(|_| "non-UTF8 artifact name".to_owned())?;
        actual_names.insert(name);
    }
    need(actual_names == names, "unexpected or missing retained artifact")?;
    let remaining_sources = io(fs::read_dir(dir.join("sources")))?.collect::<io::Result<Vec<_>>>().map_err(|e| e.to_string())?;
    need(remaining_sources.is_empty(), "successful publisher left source temporary file")?;
    let sentinel_before = if scenario == "P0-M2a" { json(&sha256(&sentinel)) } else { "null".to_owned() };
    emit(format!("{{\"event\":\"round\",\"item\":{},\"round\":{round},\"state\":\"Pass\",\"readyBeforeRelease\":{},\"releasedUnixNs\":{},\"externalPid\":{child_pid},\"externalExit\":0,\"joinedThreads\":8,\"retainedDistinctWriters\":{},\"originalWinners\":{wins},\"sentinelSha256Before\":{sentinel_before},\"sentinelSha256After\":{sentinel_after},\"remainingSources\":{},\"trace\":{}}}",
        json(scenario), result.peers.len(), result.released, hashes.len(), remaining_sources.len(), trace_json(total)))?;
    Ok(total)
}

fn unsupported(work: &Path, round: u32) -> R<u32> {
    let mut rejected = 0;
    for sentinel_exists in [true, false] {
        let dir = work.join(format!("P0-M2c-{round:03}-{}", if sentinel_exists { "sentinel" } else { "vacant" }));
        directory(&dir)?;
        directory(&dir.join("published"))?;
        let source = dir.join("writer.part");
        let target = dir.join("published/collision.bin");
        let input = payload("P0-M2c", round, u32::from(sentinel_exists));
        let sentinel = payload("M2c-sentinel", round, 99);
        save(&source, &input)?;
        if sentinel_exists { save(&target, &sentinel)?; }
        let source_before = io(fs::read(&source))?;
        let target_before = if sentinel_exists { Some(io(fs::read(&target))?) } else { None };
        let mut trace = Trace::default();
        // 与 M2a/b 完全相同的避让/发布入口，只在 OS 适配层注入手册许可的两个错误。
        let result = publish(&source, &dir.join("published"), Mode::InjectEinvalAndDenyHardLinks, &mut trace);
        need(matches!(result, Err(PublishError::DiskPublishUnsupportedFs)), &format!("M2c wrong error: {result:?}"))?;
        let source_after = io(fs::read(&source))?;
        need(source_after == source_before && source_after == input, "M2c lost or changed temporary content")?;
        let actual_count = io(fs::read_dir(dir.join("published")))?.collect::<io::Result<Vec<_>>>().map_err(|e| e.to_string())?.len();
        need(actual_count == usize::from(sentinel_exists), "M2c illegally published fallback artifact")?;
        if let Some(before) = &target_before {
            let after = io(fs::read(&target))?;
            need(after == *before && after == sentinel, "M2c target changed")?;
        } else { need(!io(target.try_exists())?, "M2c illegally created original target")?; }
        need(trace.rename_attempts == 1 && trace.einval == 1 && trace.fallback_attempts == 1
            && trace.kernel_rename_calls == 0 && trace.kernel_hard_link_calls == 0 && trace.unlink_calls == 0
            && trace.injected_einval == 1 && trace.injected_hard_link_denials == 1, "M2c did not exercise exact fail-closed branch")?;
        rejected += 1;
        emit(format!("{{\"event\":\"negative\",\"item\":\"P0-M2c\",\"round\":{round},\"originalExisted\":{sentinel_exists},\"error\":\"DiskPublishUnsupportedFs\",\"sourceSha256Before\":{},\"sourceSha256After\":{},\"targetSha256Before\":{},\"targetSha256After\":{},\"retainedPublishedEntries\":{actual_count},\"trace\":{}}}",
            json(&sha256(&source_before)), json(&sha256(&source_after)),
            target_before.as_ref().map(|b| json(&sha256(b))).unwrap_or_else(|| "null".to_owned()),
            if sentinel_exists { json(&sha256(&io(fs::read(&target))?)) } else { "null".to_owned() }, trace_json(trace)))?;
    }
    Ok(rejected)
}

pub fn entry(args: Vec<String>) -> R<()> {
    if args.first().map(String::as_str) == Some("--worker") {
        need(args.len() == 6, "worker arguments: --worker <round-dir> <abstract-endpoint> <scenario> <round> <id>")?;
        let scenario = &args[3];
        need(matches!(scenario.as_str(), "P0-M2a" | "P0-M2b"), "invalid worker scenario")?;
        return participant(Path::new(&args[1]), &args[2], scenario, narrow(number(&args[4])?)?, narrow(number(&args[5])?)?);
    }
    need(args.len() == 3 && args[1] == "--work-dir", "usage: <full|diagnostic> --work-dir <new absolute target/phase0/direct-child>")?;
    let full = match args[0].as_str() { "full" => true, "diagnostic" => false, _ => return Err("only full or diagnostic is accepted".to_owned()) };
    let work = PathBuf::from(&args[2]);
    need(work.is_absolute(), "work directory must be absolute")?;
    let base = Path::new(ROOT).join("target/phase0");
    need(io(fs::canonicalize(&base))? == base, "target/phase0 must not redirect via symlink")?;
    need(work.parent() == Some(base.as_path()), "work directory must be a direct child of target/phase0")?;
    directory(&work)?; // 必须新建；不复用、清空或删除已有负载。
    let rounds = if full { 100 } else { 1 };
    emit(format!("{{\"event\":\"config\",\"item\":\"P0-M2\",\"mode\":{},\"scope\":\"Linux-only\",\"roundsPerRace\":{rounds},\"threads\":8,\"externalProcesses\":1,\"payloadBytes\":{BYTES},\"sha256KnownAnswers\":3,\"retention\":\"all rounds\",\"workDir\":{}}}", json(&args[0]), json(&work.to_string_lossy())))?;
    let mut a = Trace::default();
    let mut b = Trace::default();
    // 顺序固定 M2a → M2b → M2c，不同时运行多轮/多专项。
    for round in 0..rounds { a.add(race(&work, "P0-M2a", round)?); }
    for round in 0..rounds { b.add(race(&work, "P0-M2b", round)?); }
    let mut rejected = 0;
    for round in 0..rounds { rejected += unsupported(&work, round)?; }
    emit(format!("{{\"event\":\"summary\",\"item\":\"P0-M2\",\"mode\":{},\"scope\":\"Linux-only\",\"state\":{},\"threePlatformGate\":\"Blocked\",\"windows\":\"Blocked: no authorized device\",\"macos\":\"Blocked: no authorized device\",\"m2aRounds\":{rounds},\"m2bRounds\":{rounds},\"retainedWritersPerRace\":9,\"m2cAttempts\":{},\"diskPublishUnsupportedFs\":{rejected},\"m2aTrace\":{},\"m2bTrace\":{},\"workDir\":{}}}",
        json(&args[0]), json(if full { "Pass" } else { "NotRun" }), rounds * 2, trace_json(a), trace_json(b), json(&work.to_string_lossy())))
}
