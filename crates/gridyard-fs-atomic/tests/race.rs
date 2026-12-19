// SPDX-License-Identifier: MIT OR Apache-2.0
//! 并发同名抢建（`03` §7.1、`tests/e2e-oracle` #1）：每轮 **8 个线程 + 1 个独立外部 OS 子进程**，
//! 共 9 个不受任何应用锁约束的竞争者，同时把各自的 `.part` 发布到同一接收目录。
//!
//! - 原名已有哨兵（100 轮）：哨兵字节与 SHA-256 零变化，0 个竞争者取得原名，其余全部避让为
//!   `name (n)` 且 `n` 互不重复，每个竞争者内容完整无覆写；
//! - 原名空白（100 轮）：恰好 1 个取得原名，其余避让且 `n` 唯一，全部内容完整。
//!
//! 外部子进程以 `current_exe() --exact race_child_racer` 重新运行本测试二进制，经环境变量取得
//! 规格，并用 stdin/stdout 与父进程对齐起跑（子进程就绪后父进程才放行线程竞争者）。

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "集成测试代码"
)]

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdout, Command, ExitStatus, Stdio};
use std::sync::{Barrier, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use gridyard_fs_atomic::{Trace, create_staging, publish_with_avoidance};

use common::{TempDir, list_sorted, payload, sha256, sha256_hex};

const ROUNDS: u32 = 100;
const THREADS: u32 = 8;
/// 外部 OS 子进程竞争者的编号（线程竞争者为 `0..THREADS`）。
const EXTERNAL_RACER: u32 = THREADS;
const NAME: &str = "report.pdf";

const ENV_SPEC: &str = "GRIDYARD_FS_ATOMIC_RACER";
const CHILD_TEST: &str = "race_child_racer";
const FIELD: char = '\u{1f}';
const READY: &str = "GRIDYARD_RACER_READY";
const RESULT_PREFIX: &str = "GRIDYARD_RACER_RESULT ";
const ERROR_PREFIX: &str = "GRIDYARD_RACER_ERROR ";
/// 子进程超过这个时长仍未结束即被看门狗强制结束：协议缺陷应表现为**失败**，而不是挂死整套测试。
const CHILD_WATCHDOG: Duration = Duration::from_secs(60);

/// 两组 100 轮测试串行执行，避免互相抢占 CPU 而放大耗时。
static SERIAL: Mutex<()> = Mutex::new(());

/// 竞争者的负载种子：同一轮内不同竞争者互不相同。
fn seed(round: u32, racer: u32) -> u32 {
    round
        .wrapping_mul(1_000_003)
        .wrapping_add(racer)
        .wrapping_add(1)
}

struct Outcome {
    racer: u32,
    result: Result<PathBuf, String>,
}

/// 读取子进程输出直到出现就绪信号。
///
/// 子进程由同一个 libtest 二进制运行，harness 会先打印 `running 1 test` 以及不带换行的
/// `test race_child_racer ... `，所以按**行尾**匹配信号，而不是整行相等。
fn wait_for_ready(stdout: &mut BufReader<ChildStdout>) {
    let mut noise = String::new();
    let mut line = String::new();
    loop {
        line.clear();
        let read = stdout.read_line(&mut line).unwrap();
        assert!(
            read != 0,
            "child racer exited before signalling READY; output so far:\n{noise}"
        );
        if line.trim_end().ends_with(READY) {
            return;
        }
        noise.push_str(&line);
        assert!(
            noise.len() < 64 * 1024,
            "child racer flooded stdout before signalling READY"
        );
    }
}

fn external_result(rest: &str, status: &ExitStatus) -> Result<PathBuf, String> {
    if let Some(path) = rest
        .lines()
        .find_map(|line| line.strip_prefix(RESULT_PREFIX))
    {
        if status.success() {
            return Ok(PathBuf::from(path));
        }
        return Err(format!("child exited {status} after reporting {path}"));
    }
    match rest
        .lines()
        .find_map(|line| line.strip_prefix(ERROR_PREFIX))
    {
        Some(code) => Err(format!("child racer failed: {code}")),
        None => Err(format!(
            "child racer produced no result line (status {status}); output:\n{rest}"
        )),
    }
}

/// 一轮抢建：返回 9 个竞争者的结果（8 个线程 + 1 个外部子进程）。
fn race_once(dest: &Path, round: u32) -> Vec<Outcome> {
    let spec = format!(
        "{}{FIELD}{NAME}{FIELD}{}",
        dest.to_str().unwrap(),
        seed(round, EXTERNAL_RACER)
    );
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", CHILD_TEST, "--nocapture", "--test-threads=1"])
        .env(ENV_SPEC, &spec)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let mut child_stdin = child.stdin.take().unwrap();
    let mut child_stdout = BufReader::new(child.stdout.take().unwrap());
    let child = Mutex::new(child);

    let racers = usize::try_from(THREADS).unwrap();
    let start = Barrier::new(racers + 1);
    // 就绪握手走通道：某个竞争者线程若在就绪前 panic，其 Sender 被丢弃，主线程立刻得到失败而不是永等。
    let (prepared_tx, prepared_rx) = mpsc::channel::<()>();
    let mut outcomes: Vec<Outcome> = Vec::with_capacity(racers + 1);
    thread::scope(|scope| {
        let watchdog = scope.spawn(|| {
            let deadline = Instant::now() + CHILD_WATCHDOG;
            loop {
                {
                    let mut guard = child.lock().unwrap();
                    if guard.try_wait().unwrap().is_some() {
                        return;
                    }
                }
                if Instant::now() > deadline {
                    let mut guard = child.lock().unwrap();
                    let _ = guard.kill();
                    let _ = guard.wait();
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
        });

        let start = &start;
        let mut handles = Vec::with_capacity(racers);
        for racer in 0..THREADS {
            let prepared_tx = prepared_tx.clone();
            handles.push(scope.spawn(move || {
                // 准备阶段：各自独占创建暂存文件并写满负载。
                let bytes = payload(seed(round, racer));
                let (part, mut file) = create_staging(dest, NAME).unwrap();
                file.write_all(&bytes).unwrap();
                drop(file);
                prepared_tx.send(()).unwrap();
                start.wait();
                // 竞争阶段：只做内核无覆盖发布。
                let mut trace = Trace::default();
                let result = publish_with_avoidance(&part, dest, NAME, &mut trace)
                    .map_err(|err| format!("{}: {err}", err.code()));
                Outcome { racer, result }
            }));
        }
        drop(prepared_tx);
        // 全部线程竞争者就绪、外部子进程也就绪之后，同一时刻放行。
        for racer in 0..THREADS {
            prepared_rx.recv().unwrap_or_else(|_| {
                panic!("round {round}: racer thread {racer} failed before it was prepared")
            });
        }
        wait_for_ready(&mut child_stdout);
        child_stdin.write_all(b"GO\n").unwrap();
        child_stdin.flush().unwrap();
        drop(child_stdin);
        start.wait();
        for handle in handles {
            outcomes.push(handle.join().unwrap());
        }
        watchdog.join().unwrap();
    });

    let mut rest = String::new();
    child_stdout.read_to_string(&mut rest).unwrap();
    let status = child.lock().unwrap().wait().unwrap();
    outcomes.push(Outcome {
        racer: EXTERNAL_RACER,
        result: external_result(&rest, &status),
    });
    outcomes
}

/// 从 `report (n).pdf` 中取出 `n`。
fn avoidance_index(file_name: &str) -> Option<u32> {
    file_name
        .strip_prefix("report (")?
        .strip_suffix(").pdf")?
        .parse()
        .ok()
}

fn verify_round(dest: &Path, round: u32, sentinel: Option<&[u8]>, outcomes: &[Outcome]) {
    let racers = usize::try_from(THREADS + 1).unwrap();
    assert_eq!(outcomes.len(), racers, "round {round}: expected 9 racers");
    let mut taken: BTreeSet<String> = BTreeSet::new();
    let mut avoided: BTreeSet<u32> = BTreeSet::new();
    let mut original_winners = Vec::new();
    for outcome in outcomes {
        let path = outcome.result.clone().unwrap_or_else(|message| {
            panic!("round {round}: racer {} failed: {message}", outcome.racer)
        });
        assert_eq!(
            path.parent(),
            Some(dest),
            "round {round}: racer {} escaped the destination directory",
            outcome.racer
        );
        let file_name = path.file_name().unwrap().to_str().unwrap().to_owned();
        // 每个竞争者内容完整无覆写。
        let bytes = fs::read(&path).unwrap();
        assert_eq!(
            bytes,
            payload(seed(round, outcome.racer)),
            "round {round}: racer {} content is incomplete or overwritten",
            outcome.racer
        );
        assert_eq!(bytes.len(), common::PAYLOAD_BYTES);
        if file_name == NAME {
            original_winners.push(outcome.racer);
        } else {
            let index = avoidance_index(&file_name)
                .unwrap_or_else(|| panic!("round {round}: unexpected name {file_name}"));
            assert!(
                avoided.insert(index),
                "round {round}: avoidance index {index} taken by two racers"
            );
        }
        assert!(
            taken.insert(file_name),
            "round {round}: two racers published the same name"
        );
    }

    let mut expected_names: Vec<String> = taken.into_iter().collect();
    match sentinel {
        Some(sentinel) => {
            // 0 个竞争者取得原名；哨兵字节与 SHA-256 零变化。
            assert!(
                original_winners.is_empty(),
                "round {round}: original name was taken by {original_winners:?}"
            );
            let now = fs::read(dest.join(NAME)).unwrap();
            assert_eq!(now, sentinel, "round {round}: sentinel bytes changed");
            assert_eq!(
                sha256(&now),
                sha256(sentinel),
                "round {round}: sentinel SHA-256 changed"
            );
            expected_names.push(NAME.to_owned());
            // 9 个竞争者恰好占满 report (1..=9)。
            let expected: BTreeSet<u32> = (1..=THREADS + 1).collect();
            assert_eq!(
                avoided, expected,
                "round {round}: avoidance indices are not exactly 1..=9"
            );
        }
        None => {
            // 恰好 1 个取得原名；其余 8 个恰好占满 report (1..=8)。
            assert_eq!(
                original_winners.len(),
                1,
                "round {round}: original name winners = {original_winners:?}"
            );
            let expected: BTreeSet<u32> = (1..=THREADS).collect();
            assert_eq!(
                avoided, expected,
                "round {round}: avoidance indices are not exactly 1..=8"
            );
        }
    }
    expected_names.sort();
    // 目录里只有这些最终文件：没有残留 .part，也没有任何多余产物。
    assert_eq!(
        list_sorted(dest),
        expected_names,
        "round {round}: unexpected directory contents"
    );
}

fn run_rounds(root: &Path, with_sentinel: bool) -> Duration {
    let started = Instant::now();
    for round in 0..ROUNDS {
        let dest = root.join(format!("round-{round}"));
        fs::create_dir(&dest).unwrap();
        let sentinel = with_sentinel.then(|| {
            let bytes = payload(u32::MAX - round);
            fs::write(dest.join(NAME), &bytes).unwrap();
            bytes
        });
        let outcomes = race_once(&dest, round);
        verify_round(&dest, round, sentinel.as_deref(), &outcomes);
        fs::remove_dir_all(&dest).unwrap();
    }
    started.elapsed()
}

#[test]
fn sentinel_name_100_rounds_8_threads_plus_external_process_never_overwrites() {
    let _serial = SERIAL.lock().unwrap();
    let root = TempDir::new();
    let elapsed = run_rounds(root.path(), true);
    eprintln!(
        "GRIDYARD_TIMING group=sentinel rounds={ROUNDS} racers={} payload_bytes={} elapsed_ms={} sha256_abc={}",
        THREADS + 1,
        common::PAYLOAD_BYTES,
        elapsed.as_millis(),
        sha256_hex(b"abc")
    );
    assert!(list_sorted(root.path()).is_empty());
}

#[test]
fn blank_name_100_rounds_8_threads_plus_external_process_exactly_one_winner() {
    let _serial = SERIAL.lock().unwrap();
    let root = TempDir::new();
    let elapsed = run_rounds(root.path(), false);
    eprintln!(
        "GRIDYARD_TIMING group=blank rounds={ROUNDS} racers={} payload_bytes={} elapsed_ms={}",
        THREADS + 1,
        common::PAYLOAD_BYTES,
        elapsed.as_millis()
    );
    assert!(list_sorted(root.path()).is_empty());
}

/// 外部 OS 子进程竞争者的入口：仅在携带 `GRIDYARD_FS_ATOMIC_RACER` 时工作，否则直接返回。
#[test]
#[allow(clippy::exit, reason = "外部竞争者子进程以退出码向父进程回报结果")]
fn race_child_racer() {
    let Ok(spec) = std::env::var(ENV_SPEC) else {
        return;
    };
    let code = match child_main(&spec) {
        Ok(()) => 0,
        Err(message) => {
            eprintln!("{ERROR_PREFIX}{message}");
            1
        }
    };
    std::process::exit(code);
}

fn child_main(spec: &str) -> Result<(), String> {
    let mut fields = spec.split(FIELD);
    let mut field = || {
        fields
            .next()
            .ok_or_else(|| "racer spec is missing a field".to_owned())
    };
    let dest = field()?;
    let desired_name = field()?;
    let racer_seed: u32 = field()?
        .parse()
        .map_err(|_| "racer seed is not a u32".to_owned())?;

    // 准备：独占创建暂存文件并写满负载。
    let (part, mut file) = create_staging(Path::new(dest), desired_name)
        .map_err(|err| format!("create_staging: {err}"))?;
    file.write_all(&payload(racer_seed))
        .map_err(|err| format!("write staging: {err}"))?;
    drop(file);

    // 就绪信号 → 等待父进程放行（stdin 收到 GO）。
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "{READY}").map_err(|err| format!("signal ready: {err}"))?;
    stdout
        .flush()
        .map_err(|err| format!("flush ready: {err}"))?;
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|err| format!("read go signal: {err}"))?;
    if line.trim() != "GO" {
        return Err(format!("unexpected go signal: {line:?}"));
    }

    // 竞争：内核无覆盖发布，把最终路径回报给父进程。
    let mut trace = Trace::default();
    match publish_with_avoidance(Path::new(&part), Path::new(dest), desired_name, &mut trace) {
        Ok(path) => {
            writeln!(stdout, "{RESULT_PREFIX}{}", path.display())
                .map_err(|err| format!("report result: {err}"))?;
            stdout
                .flush()
                .map_err(|err| format!("flush result: {err}"))?;
            Ok(())
        }
        Err(err) => {
            writeln!(stdout, "{ERROR_PREFIX}{}", err.code())
                .map_err(|err| format!("report error: {err}"))?;
            let _ = stdout.flush();
            Err(format!("publish failed: {}", err.code()))
        }
    }
}
