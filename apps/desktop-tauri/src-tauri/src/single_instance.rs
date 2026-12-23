// SPDX-License-Identifier: MIT OR Apache-2.0
//! 第二实例本地唤起通道（`0o700` 专属子目录 `ipc/activate.sock` + `0o600` socket，
//! 配合 `CoreRuntime` 的 OS 单实例锁，并接入取消信号有界退出）。

use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
#[cfg(unix)]
use tokio::sync::watch;
#[cfg(unix)]
use tokio::task::JoinHandle;

#[cfg(unix)]
const IPC_SUBDIR: &str = "ipc";
#[cfg(unix)]
const SOCKET_NAME: &str = "activate.sock";
#[cfg(unix)]
const SHUTDOWN_JOIN_TIMEOUT: Duration = Duration::from_secs(1);

/// 确保 `<app_data_dir>/ipc` 为非符号链接的真实目录且权限严格为 `0o700`（在 `bind` 之前调用，
/// 消除 `bind` → `chmod 0o600` TOCTOU 暴露窗口）。
#[cfg(unix)]
fn ensure_private_ipc_dir(app_data_dir: &Path) -> Option<PathBuf> {
    let dir = app_data_dir.join(IPC_SUBDIR);
    match std::fs::symlink_metadata(&dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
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
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return None;
    }
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).ok()?;
    Some(dir)
}

#[cfg(unix)]
fn socket_path_for_connect(app_data_dir: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::FileTypeExt;
    let dir = app_data_dir.join(IPC_SUBDIR);
    let meta = std::fs::symlink_metadata(&dir).ok()?;
    if meta.file_type().is_symlink() || !meta.is_dir() || (meta.permissions().mode() & 0o077) != 0 {
        return None;
    }
    let path = dir.join(SOCKET_NAME);
    let sock_meta = std::fs::symlink_metadata(&path).ok()?;
    if sock_meta.file_type().is_symlink() || !sock_meta.file_type().is_socket() {
        return None;
    }
    Some(path)
}

/// 单实例唤起监听句柄；支持经取消信号有界停机并清理 socket 文件。
pub struct ActivateListener {
    #[cfg(unix)]
    path: PathBuf,
    #[cfg(unix)]
    cancel_tx: watch::Sender<bool>,
    #[cfg(unix)]
    task: Option<JoinHandle<()>>,
    #[cfg(not(unix))]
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
            if meta.file_type().is_symlink() {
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
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        let task = rt_handle.spawn(async move {
            use tokio::io::AsyncReadExt;
            loop {
                tokio::select! {
                    biased;
                    changed = cancel_rx.changed() => {
                        if changed.is_err() || *cancel_rx.borrow() {
                            break;
                        }
                    }
                    accepted = listener.accept() => {
                        let Ok((mut stream, _)) = accepted else {
                            break;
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

    #[cfg(not(unix))]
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

    /// 发送取消信号、在有界超时内汇合 `accept` 任务并清理 socket 文件。
    #[cfg(unix)]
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
        let _ = std::fs::remove_file(&self.path);
    }

    #[cfg(not(unix))]
    pub async fn shutdown(self) {}

    /// 显式发出取消信号并清理唤起 socket 文件（`Drop` 兜底）。
    pub fn cleanup(&self) {
        #[cfg(unix)]
        {
            let _ = self.cancel_tx.send(true);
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

#[cfg(not(unix))]
pub fn notify_existing_instance(_app_data_dir: &Path) -> bool {
    false
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "gy-desktop-si-{}-{tag}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ipc_dir_is_0700_socket_is_0600_and_shutdown_cleans_up() {
        let dir = temp_dir("perm");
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
            let dir_mode = std::fs::symlink_metadata(&ipc_dir)
                .map(|m| m.permissions().mode() & 0o777)
                .unwrap_or(0);
            let sock_mode = std::fs::symlink_metadata(&sock_path)
                .map(|m| m.permissions().mode() & 0o777)
                .unwrap_or(0);
            assert_eq!(dir_mode, 0o700);
            assert_eq!(sock_mode, 0o600);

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
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn symlink_ipc_dir_is_rejected() {
        let dir = temp_dir("symlink");
        let real = dir.join("real");
        let _ = std::fs::create_dir_all(&real);
        let _ = std::os::unix::fs::symlink(&real, dir.join(IPC_SUBDIR));
        let listener =
            ActivateListener::bind_and_spawn(&dir, &tokio::runtime::Handle::current(), || {});
        assert!(listener.is_none());
        assert!(!notify_existing_instance(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
