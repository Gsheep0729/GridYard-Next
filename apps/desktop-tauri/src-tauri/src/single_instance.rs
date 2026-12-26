// SPDX-License-Identifier: MIT OR Apache-2.0
//! 第二实例本地唤起通道（`0o700` 专属子目录 `ipc/activate.sock` + `0o600` socket，
//! 配合 `CoreRuntime` 的 OS 单实例锁，并接入取消信号有界退出）。

use std::path::Path;
#[cfg(not(windows))]
use std::path::PathBuf;
#[cfg(any(unix, windows))]
use std::time::Duration;

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
#[cfg(any(unix, windows))]
use tokio::sync::watch;
#[cfg(any(unix, windows))]
use tokio::task::JoinHandle;

#[cfg(unix)]
const IPC_SUBDIR: &str = "ipc";
#[cfg(unix)]
const SOCKET_NAME: &str = "activate.sock";
#[cfg(any(windows, test))]
const WINDOWS_PIPE_PREFIX: &str = r"\\.\pipe\GridYard-Next-Activate-";
#[cfg(any(unix, windows))]
const SHUTDOWN_JOIN_TIMEOUT: Duration = Duration::from_secs(1);
#[cfg(any(unix, windows))]
const ACCEPT_RETRY_BASE: Duration = Duration::from_millis(10);
#[cfg(any(unix, windows))]
const ACCEPT_RETRY_MAX: Duration = Duration::from_millis(250);

/// 生成按当前用户与归一化 `app_data_dir` 隔离的 Windows 命名管道名（纯安全标准库）。
#[cfg(any(windows, test))]
fn windows_pipe_name(directory_hash: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for &byte in bytes {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    let domain = std::env::var("USERDOMAIN")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let user = std::env::var("USERNAME")
        .unwrap_or_default()
        .to_ascii_lowercase();
    feed(domain.as_bytes());
    feed(b"\0");
    feed(user.as_bytes());
    format!("{WINDOWS_PIPE_PREFIX}{hash:016x}-{directory_hash}")
}

/// 返回当前进程的 effective uid，不依赖额外 crate。
#[cfg(unix)]
fn current_effective_uid() -> Option<u32> {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let uid_line = status.lines().find(|line| line.starts_with("Uid:"))?;
        uid_line.split_whitespace().nth(2)?.parse().ok()
    }

    #[cfg(not(target_os = "linux"))]
    {
        let output = std::process::Command::new("/usr/bin/id")
            .arg("-u")
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        String::from_utf8(output.stdout).ok()?.trim().parse().ok()
    }
}

#[cfg(unix)]
fn is_owned_by_uid(meta: &std::fs::Metadata, uid: u32) -> bool {
    meta.uid() == uid
}

#[cfg(unix)]
fn is_owned_by_current_user(meta: &std::fs::Metadata) -> bool {
    current_effective_uid().is_some_and(|uid| is_owned_by_uid(meta, uid))
}

#[cfg(any(unix, windows))]
fn is_transient_accept_error(kind: std::io::ErrorKind) -> bool {
    matches!(
        kind,
        std::io::ErrorKind::Interrupted
            | std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::BrokenPipe
            | std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::OutOfMemory
    )
}

#[cfg(any(unix, windows))]
fn next_accept_retry_delay(delay: Duration) -> Duration {
    delay.saturating_mul(2).min(ACCEPT_RETRY_MAX)
}

/// 确保 `<app_data_dir>/ipc` 为非符号链接的真实目录、当前用户所有且权限严格为 `0o700`
/// （在 `bind` 之前调用，消除 `bind` → `chmod 0o600` TOCTOU 暴露窗口）。
#[cfg(unix)]
fn ensure_private_ipc_dir(app_data_dir: &Path) -> Option<PathBuf> {
    let dir = app_data_dir.join(IPC_SUBDIR);
    match std::fs::symlink_metadata(&dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() || !is_owned_by_current_user(&meta) {
                return None;
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&dir)
                .ok()?;
        }
        Err(_) => return None,
    }
    let meta = std::fs::symlink_metadata(&dir).ok()?;
    if meta.file_type().is_symlink() || !meta.is_dir() || !is_owned_by_current_user(&meta) {
        return None;
    }
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).ok()?;
    Some(dir)
}

#[cfg(unix)]
fn socket_path_for_connect(app_data_dir: &Path) -> Option<PathBuf> {
    let dir = app_data_dir.join(IPC_SUBDIR);
    let meta = std::fs::symlink_metadata(&dir).ok()?;
    if meta.file_type().is_symlink()
        || !meta.is_dir()
        || !is_owned_by_current_user(&meta)
        || (meta.permissions().mode() & 0o077) != 0
    {
        return None;
    }
    let path = dir.join(SOCKET_NAME);
    let sock_meta = std::fs::symlink_metadata(&path).ok()?;
    if sock_meta.file_type().is_symlink()
        || !sock_meta.file_type().is_socket()
        || !is_owned_by_current_user(&sock_meta)
        || (sock_meta.permissions().mode() & 0o077) != 0
    {
        return None;
    }
    Some(path)
}

/// 单实例唤起监听句柄；支持经取消信号有界停机并清理 socket 文件。
pub struct ActivateListener {
    #[cfg(unix)]
    path: PathBuf,
    #[cfg(any(unix, windows))]
    cancel_tx: watch::Sender<bool>,
    #[cfg(any(unix, windows))]
    task: Option<JoinHandle<()>>,
    #[cfg(windows)]
    _pipe_name: String,
    #[cfg(not(any(unix, windows)))]
    _path: PathBuf,
}

impl ActivateListener {
    /// 绑定本地唤起 socket（失败不阻断主实例启动，因 OS 互斥锁已由 `gridyard-storage` 持有）。
    #[cfg(unix)]
    pub fn bind_and_spawn<F>(
        app_data_dir: &Path,
        rt_handle: &tokio::runtime::Handle,
        on_activate: F,
    ) -> Option<Self>
    where
        F: Fn() + Send + Sync + 'static,
    {
        let ipc_dir = ensure_private_ipc_dir(app_data_dir)?;
        let path = ipc_dir.join(SOCKET_NAME);
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            if meta.file_type().is_symlink()
                || !meta.file_type().is_socket()
                || !is_owned_by_current_user(&meta)
            {
                return None;
            }
            let _ = std::fs::remove_file(&path);
        }
        let _guard = rt_handle.enter();
        let listener = tokio::net::UnixListener::bind(&path).ok()?;
        if std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).is_err() {
            drop(listener);
            let _ = std::fs::remove_file(&path);
            return None;
        }
        let Ok(socket_meta) = std::fs::symlink_metadata(&path) else {
            drop(listener);
            let _ = std::fs::remove_file(&path);
            return None;
        };
        if socket_meta.file_type().is_symlink()
            || !socket_meta.file_type().is_socket()
            || !is_owned_by_current_user(&socket_meta)
            || (socket_meta.permissions().mode() & 0o077) != 0
        {
            drop(listener);
            let _ = std::fs::remove_file(&path);
            return None;
        }
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        let task = rt_handle.spawn(async move {
            use tokio::io::AsyncReadExt;
            let mut retry_delay = ACCEPT_RETRY_BASE;
            loop {
                tokio::select! {
                    biased;
                    changed = cancel_rx.changed() => {
                        if changed.is_err() || *cancel_rx.borrow() {
                            break;
                        }
                    }
                    accepted = listener.accept() => {
                        let (mut stream, _) = match accepted {
                            Ok(pair) => {
                                retry_delay = ACCEPT_RETRY_BASE;
                                pair
                            }
                            Err(err) if is_transient_accept_error(err.kind()) => {
                                tracing::debug!(
                                    target: "gridyard_desktop",
                                    error_kind = ?err.kind(),
                                    "transient activate socket accept error; retrying"
                                );
                                tokio::select! {
                                    biased;
                                    changed = cancel_rx.changed() => {
                                        if changed.is_err() || *cancel_rx.borrow() {
                                            break;
                                        }
                                    }
                                    _ = tokio::time::sleep(retry_delay) => {
                                        retry_delay = next_accept_retry_delay(retry_delay);
                                    }
                                }
                                continue;
                            }
                            Err(err) => {
                                tracing::warn!(
                                    target: "gridyard_desktop",
                                    error_kind = ?err.kind(),
                                    "activate socket accept loop stopped"
                                );
                                break;
                            }
                        };
                        let mut buf = [0u8; 16];
                        let read = tokio::time::timeout(
                            Duration::from_millis(500),
                            stream.read(&mut buf),
                        )
                        .await;
                        if let Ok(Ok(n)) = read {
                            if buf.get(..n).is_some_and(|b| b.starts_with(b"SHOW")) {
                                on_activate();
                            }
                        }
                    }
                }
            }
        });
        Some(Self {
            path,
            cancel_tx,
            task: Some(task),
        })
    }

    #[cfg(windows)]
    pub fn bind_and_spawn<F>(
        app_data_dir: &Path,
        rt_handle: &tokio::runtime::Handle,
        on_activate: F,
    ) -> Option<Self>
    where
        F: Fn() + Send + Sync + 'static,
    {
        let hash = gridyard_storage::windows_instance_hash(app_data_dir).ok()?;
        let pipe_name = windows_pipe_name(&hash);
        let task_pipe_name = pipe_name.clone();
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        let task = rt_handle.spawn(async move {
            use tokio::io::AsyncReadExt;
            use tokio::net::windows::named_pipe::ServerOptions;
            let mut server = match ServerOptions::new()
                .first_pipe_instance(true)
                .max_instances(1)
                .reject_remote_clients(true)
                .create(&task_pipe_name)
            {
                Ok(server) => server,
                Err(error) => {
                    tracing::warn!(
                        target: "gridyard_desktop",
                        error_kind = ?error.kind(),
                        "failed to create Windows activation pipe"
                    );
                    return;
                }
            };
            let mut retry_delay = ACCEPT_RETRY_BASE;
            loop {
                tokio::select! {
                    biased;
                    changed = cancel_rx.changed() => {
                        if changed.is_err() || *cancel_rx.borrow() {
                            break;
                        }
                    }
                    connected = server.connect() => {
                        match connected {
                            Ok(()) => {
                                retry_delay = ACCEPT_RETRY_BASE;
                                let mut buf = [0u8; 16];
                                let read = tokio::time::timeout(
                                    Duration::from_millis(500),
                                    server.read(&mut buf),
                                )
                                .await;
                                if let Ok(Ok(n)) = read {
                                    if buf.get(..n).is_some_and(|bytes| bytes.starts_with(b"SHOW")) {
                                        on_activate();
                                    }
                                }
                                if let Err(error) = server.disconnect() {
                                    tracing::debug!(
                                        target: "gridyard_desktop",
                                        error_kind = ?error.kind(),
                                        "Windows activation pipe disconnect returned error"
                                    );
                                }
                            }
                            Err(error) if is_transient_accept_error(error.kind()) => {
                                tracing::debug!(
                                    target: "gridyard_desktop",
                                    error_kind = ?error.kind(),
                                    "transient Windows activation pipe error; retrying"
                                );
                                tokio::select! {
                                    biased;
                                    changed = cancel_rx.changed() => {
                                        if changed.is_err() || *cancel_rx.borrow() {
                                            break;
                                        }
                                    }
                                    _ = tokio::time::sleep(retry_delay) => {
                                        retry_delay = next_accept_retry_delay(retry_delay);
                                    }
                                }
                            }
                            Err(error) => {
                                tracing::warn!(
                                    target: "gridyard_desktop",
                                    error_kind = ?error.kind(),
                                    "Windows activation pipe loop stopped"
                                );
                                break;
                            }
                        }
                    }
                }
            }
        });
        Some(Self {
            cancel_tx,
            task: Some(task),
            _pipe_name: pipe_name,
        })
    }

    #[cfg(not(any(unix, windows)))]
    pub fn bind_and_spawn<F>(
        app_data_dir: &Path,
        _rt_handle: &tokio::runtime::Handle,
        _on_activate: F,
    ) -> Option<Self>
    where
        F: Fn() + Send + Sync + 'static,
    {
        Some(Self {
            _path: app_data_dir.join("ipc").join("activate.sock"),
        })
    }

    /// 发送取消信号、在有界超时内汇合激活任务并清理本地唤起通道。
    #[cfg(any(unix, windows))]
    pub async fn shutdown(mut self) {
        let _ = self.cancel_tx.send(true);
        if let Some(mut handle) = self.task.take() {
            if tokio::time::timeout(SHUTDOWN_JOIN_TIMEOUT, &mut handle)
                .await
                .is_err()
            {
                handle.abort();
                let _ = handle.await;
            }
        }
        #[cfg(unix)]
        let _ = std::fs::remove_file(&self.path);
    }

    #[cfg(not(any(unix, windows)))]
    pub async fn shutdown(self) {}

    /// 显式发出取消信号并清理唤起 socket 文件（`Drop` 兜底）。
    pub fn cleanup(&self) {
        #[cfg(any(unix, windows))]
        {
            let _ = self.cancel_tx.send(true);
            #[cfg(unix)]
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

impl Drop for ActivateListener {
    fn drop(&mut self) {
        self.cleanup();
    }
}

/// 当检测到大概率已有实例在运行时，向主实例发送 `SHOW` 唤起信号。
#[cfg(unix)]
pub fn notify_existing_instance(app_data_dir: &Path) -> bool {
    use std::io::Write;
    let Some(path) = socket_path_for_connect(app_data_dir) else {
        return false;
    };
    let Ok(mut stream) = std::os::unix::net::UnixStream::connect(path) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    stream.write_all(b"SHOW\n").is_ok()
}

#[cfg(windows)]
pub fn notify_existing_instance(app_data_dir: &Path) -> bool {
    use std::io::Write;
    let Ok(hash) = gridyard_storage::windows_instance_hash(app_data_dir) else {
        return false;
    };
    let pipe_name = windows_pipe_name(&hash);
    let Ok(mut stream) = std::fs::OpenOptions::new().write(true).open(&pipe_name) else {
        return false;
    };
    stream.write_all(b"SHOW\n").is_ok()
}

#[cfg(not(any(unix, windows)))]
pub fn notify_existing_instance(_app_data_dir: &Path) -> bool {
    false
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn test_dir_name(pid: u32, sequence: u32) -> String {
        format!("gy-{pid:x}-{sequence:x}")
    }

    fn temp_dir() -> std::io::Result<PathBuf> {
        use std::sync::atomic::AtomicU32;
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir();
        for _ in 0..128 {
            let name = test_dir_name(std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
            let dir = root.join(name);
            match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
                Ok(()) => return Ok(dir),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(std::io::Error::other(
            "could not reserve a fresh test directory",
        ))
    }

    #[test]
    fn longest_test_socket_fits_darwin_sun_path() {
        // macOS 临时目录前缀常达 49 B，sun_path 的 104 B 还要预留末尾 NUL。
        let root = Path::new("/").join("a".repeat(48));
        assert_eq!(root.as_os_str().len(), 49);
        let socket = root
            .join(test_dir_name(u32::MAX, u32::MAX))
            .join(IPC_SUBDIR)
            .join(SOCKET_NAME);
        assert!(socket.as_os_str().len() <= 103);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ipc_dir_is_0700_socket_is_0600_and_shutdown_cleans_up() -> std::io::Result<()> {
        let dir = temp_dir()?;
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_cb = Arc::clone(&hits);
        let listener =
            ActivateListener::bind_and_spawn(&dir, &tokio::runtime::Handle::current(), move || {
                hits_cb.fetch_add(1, Ordering::SeqCst);
            });
        assert!(listener.is_some(), "failed to bind activate listener");
        if let Some(listener) = listener {
            let ipc_dir = dir.join(IPC_SUBDIR);
            let sock_path = ipc_dir.join(SOCKET_NAME);
            let dir_meta = std::fs::symlink_metadata(&ipc_dir).expect("ipc dir metadata");
            let sock_meta = std::fs::symlink_metadata(&sock_path).expect("socket metadata");
            let uid = current_effective_uid().expect("effective uid");
            let dir_mode = dir_meta.permissions().mode() & 0o777;
            let sock_mode = sock_meta.permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700);
            assert_eq!(sock_mode, 0o600);
            assert_eq!(dir_meta.uid(), uid);
            assert_eq!(sock_meta.uid(), uid);

            let sent = tokio::task::spawn_blocking({
                let dir = dir.clone();
                move || notify_existing_instance(&dir)
            })
            .await
            .unwrap_or(false);
            assert!(sent);

            for _ in 0..40 {
                if hits.load(Ordering::SeqCst) == 1 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert_eq!(hits.load(Ordering::SeqCst), 1);

            listener.shutdown().await;
            assert!(!sock_path.exists());
        }
        std::fs::remove_dir_all(&dir)
    }

    #[test]
    fn current_user_uid_is_used_for_ownership_checks() -> std::io::Result<()> {
        let dir = temp_dir()?;
        let meta = std::fs::symlink_metadata(&dir).expect("temp dir metadata");
        let uid = current_effective_uid().expect("effective uid");
        assert_eq!(meta.uid(), uid);
        assert!(is_owned_by_uid(&meta, uid));
        assert!(!is_owned_by_uid(&meta, uid.saturating_add(1)));
        assert!(is_owned_by_current_user(&meta));
        std::fs::remove_dir_all(&dir)
    }

    #[test]
    fn transient_accept_errors_have_bounded_backoff() {
        assert!(is_transient_accept_error(std::io::ErrorKind::Interrupted));
        assert!(is_transient_accept_error(std::io::ErrorKind::WouldBlock));
        assert!(is_transient_accept_error(
            std::io::ErrorKind::ConnectionAborted
        ));
        assert!(!is_transient_accept_error(
            std::io::ErrorKind::PermissionDenied
        ));
        assert_eq!(
            next_accept_retry_delay(ACCEPT_RETRY_BASE),
            Duration::from_millis(20)
        );
        assert_eq!(
            next_accept_retry_delay(ACCEPT_RETRY_MAX),
            ACCEPT_RETRY_MAX,
            "retry delay must remain bounded"
        );
    }

    #[tokio::test]
    async fn symlink_ipc_dir_is_rejected() -> std::io::Result<()> {
        let dir = temp_dir()?;
        let real = dir.join("real");
        std::fs::create_dir(&real)?;
        std::os::unix::fs::symlink(&real, dir.join(IPC_SUBDIR))?;
        let listener =
            ActivateListener::bind_and_spawn(&dir, &tokio::runtime::Handle::current(), || {});
        assert!(listener.is_none());
        assert!(!notify_existing_instance(&dir));
        std::fs::remove_dir_all(&dir)
    }
}

#[cfg(test)]
mod pipe_name_tests {
    use super::{windows_pipe_name, WINDOWS_PIPE_PREFIX};
    use gridyard_storage::windows_directory_hash;
    #[test]
    fn windows_pipe_name_is_deterministic_normalized_and_scoped() {
        let hash = windows_directory_hash(r"\\?\C:\Users\Alice\AppData\Local\gridyard\");
        let a = windows_pipe_name(&hash);
        let b = windows_pipe_name(&windows_directory_hash(
            "c:/users/alice/appdata/local/gridyard",
        ));
        let c = windows_pipe_name(&windows_directory_hash(
            r"C:\Users\Alice\AppData\Local\gridyard-other",
        ));
        assert!(a.ends_with(&hash));
        assert!(a.starts_with(WINDOWS_PIPE_PREFIX));
        assert_eq!(a, b);
        assert_ne!(a, c);
    }
}
