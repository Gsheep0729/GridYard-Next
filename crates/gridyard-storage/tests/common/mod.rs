// SPDX-License-Identifier: MIT OR Apache-2.0
//! 集成测试共用工具：临时目录、行夹具、哈希与目录快照。
//!
//! 每个集成测试二进制各自 `mod common;` 引入本文件；未用到的辅助函数按二进制不同而不同，故整体
//! 放行 `dead_code`。临时目录位于 `std::env::temp_dir()/gridyard-storage-<pid>-<n>`，析构时递归清理。

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "集成测试代码"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use gridyard_storage::{
    ChatDeliveryState, ChatDirection, ChatFilter, ChatMessage, ChatPathTier, ItemState, OpenReport,
    PeerCacheEntry, PeerTier, SessionDirection, Storage, TerminalState, TransferItem,
    TransferSession, TransportTier,
};
use ring::digest::{SHA256, digest};

/// 测试用对端标识（64 位小写 hex）。
pub const PEER_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
/// 测试用对端标识。
pub const PEER_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
/// 测试用公钥（64 位小写 hex，含字母）。
pub const KEY_A1: &str = "ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01";
/// 测试用公钥（与 `KEY_A1` 不同）。
pub const KEY_A2: &str = "cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02";
/// 测试用公钥。
pub const KEY_B: &str = "ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03";
/// 测试用对端标识。
pub const PEER_C: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
/// 测试用公钥。
pub const KEY_C: &str = "1234123412341234123412341234123412341234123412341234123412341234";

/// `std::env::temp_dir()/gridyard-storage-<pid>-<n>`，析构时递归清理。
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    /// 新建空临时目录。
    pub fn new(tag: &str) -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        loop {
            let index = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "gridyard-storage-{}-{tag}-{index}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self { path },
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => panic!("cannot create temp dir {}: {err}", path.display()),
            }
        }
    }

    /// 临时目录路径。
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = make_writable(&self.path);
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Unix 下把目录及其内容恢复为可写（只读场景结束后清理用）。
pub fn make_writable(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut writable = fs::metadata(dir)?.permissions();
        writable.set_mode(0o755);
        fs::set_permissions(dir, writable)?;
    }
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// 打开存储并断言成功。
pub fn open(dir: &Path) -> (Storage, OpenReport) {
    let opened = Storage::open(dir);
    match opened {
        Ok(opened) => opened,
        Err(error) => panic!("Storage::open failed: {error}"),
    }
}

/// SHA-256 十六进制。
pub fn sha256_hex(bytes: &[u8]) -> String {
    digest(&SHA256, bytes)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Unix 权限位的低 9 位；非 Unix 返回 `0`。
pub fn mode_of(path: &Path) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        0
    }
}

/// 目录内一级条目名（排序）。
pub fn list_sorted(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// 目录内全部文件的内容哈希快照 `(相对名, SHA-256)`（不含锁文件）。
pub fn snapshot(dir: &Path) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for name in list_sorted(dir) {
        let path = dir.join(&name);
        if path.is_file() && name != "gridyard.lock" {
            out.push((name, sha256_hex(&fs::read(&path).unwrap())));
        }
    }
    out
}

/// 目录内 `.corrupt.` 隔离文件名（排序）。
pub fn corrupt_files(dir: &Path) -> Vec<String> {
    list_sorted(dir)
        .into_iter()
        .filter(|name| name.contains(".corrupt."))
        .collect()
}

/// 残留的信任库临时文件名。
pub fn trust_temp_leftovers(dir: &Path) -> Vec<String> {
    list_sorted(dir)
        .into_iter()
        .filter(|name| name.starts_with(".trust_pins"))
        .collect()
}

/// 当前进程中本 crate 的 Actor 线程数（Linux：按线程名统计）。
pub fn actor_threads() -> usize {
    let tasks = match fs::read_dir("/proc/self/task") {
        Ok(tasks) => tasks,
        Err(_) => return 0,
    };
    tasks
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            matches!(
                fs::read_to_string(entry.path().join("comm"))
                    .unwrap_or_default()
                    .trim_end(),
                "gy-hist-actor" | "gy-trust-actor"
            )
        })
        .count()
}

/// 等待本 crate 的 Actor 线程数变为 `expected`（至多 `3 s`），返回是否达到。
///
/// 线程名由新线程启动后自行设置，刚 `spawn` 完的一瞬间读到的可能还是创建者线程名，故需要轮询。
pub fn wait_actor_threads(expected: usize) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        if actor_threads() == expected {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// 直接以读写方式打开历史库（测试注入用，绕过 Actor）。
pub fn raw_open(db_path: &Path) -> rusqlite::Connection {
    let connection = rusqlite::Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
            | rusqlite::OpenFlags::SQLITE_OPEN_CREATE
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .unwrap();
    connection
        .pragma_update(None, "journal_mode", "WAL")
        .unwrap();
    connection
        .pragma_update(None, "synchronous", "FULL")
        .unwrap();
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .unwrap();
    connection
}

/// 关闭连接且不做关闭时 checkpoint（保留 `-wal` / `-shm`，模拟崩溃后的副文件残留）。
pub fn close_without_checkpoint(connection: rusqlite::Connection) {
    let _ = connection.set_db_config(
        rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,
        true,
    );
    match connection.close() {
        Ok(()) => {}
        Err((connection, _)) => drop(connection),
    }
}

/// 会话行夹具。
pub fn session(index: u32) -> TransferSession {
    TransferSession {
        session_id: format!("{index:032x}"),
        peer_id: Some(PEER_A.to_owned()),
        direction: SessionDirection::Send,
        generation: u64::from(index) + 1,
        transport_tier: TransportTier::Direct,
        terminal_state: TerminalState::PeerSaved,
        total_files: 1,
        saved_files: 1,
        failed_files: 0,
        created_at_ms: 1_700_000_000_000 + u64::from(index),
        finished_at_ms: Some(1_700_000_000_500 + u64::from(index)),
    }
}

/// 条目行夹具。
pub fn item(session_index: u32, file_index: u32) -> TransferItem {
    TransferItem {
        session_id: session(session_index).session_id,
        file_index,
        rel_path: format!("docs/file_{file_index}.txt"),
        final_name: Some(format!("file_{file_index}.txt")),
        size_bytes: 128 * u64::from(file_index + 1),
        blake3_root: Some(format!("{file_index:0>64}")),
        item_state: ItemState::Saved,
        error_code: None,
    }
}

/// 聊天行夹具（`utc_ms` 随序号递增，便于按时刻倒序验证 FIFO）。
pub fn chat(index: u32) -> ChatMessage {
    ChatMessage {
        msg_id: format!("00000000-0000-0000-0000-{index:012x}"),
        peer_id: PEER_A.to_owned(),
        direction: ChatDirection::Send,
        path_tier: ChatPathTier::Direct,
        delivery_state: ChatDeliveryState::Sent,
        body: format!("message {index}"),
        utc_ms: 1_700_000_000_000 + u64::from(index),
    }
}

/// 对端展示缓存行夹具。
pub fn peer_cache(peer: &str, name: &str) -> PeerCacheEntry {
    PeerCacheEntry {
        peer_id: peer.to_owned(),
        display_name: name.to_owned(),
        last_seen_ms: 1_700_000_000_000,
        last_tier: Some(PeerTier::Direct),
    }
}

/// 覆盖全部行的默认聊天筛选。
pub fn all_chat() -> ChatFilter {
    ChatFilter {
        peer_id: None,
        before_utc_ms: None,
        before_msg_id: None,
        limit: 10_000,
    }
}

/// 测试常量的 owned 副本（句柄方法按值收参，校验后零拷贝移交 Actor）。
pub fn owned(text: &str) -> String {
    text.to_owned()
}

/// 当前进程是否以 root（euid 0）运行；root 不受目录权限位约束，相关场景须跳过。
pub fn is_root() -> bool {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find(|line| line.starts_with("Uid:"))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|uid| uid.parse::<u32>().ok())
        })
        .is_some_and(|uid| uid == 0)
}
