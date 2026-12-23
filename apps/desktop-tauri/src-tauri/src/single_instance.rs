// SPDX-License-Identifier: MIT OR Apache-2.0
//! 第二实例本地唤起通道（Unix Domain Socket `0600`，配合 `CoreRuntime` 的 OS 单实例锁）。

use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

/// 单实例唤起监听句柄，停机时清理 socket 文件。
pub struct ActivateListener {
    #[cfg(unix)]
    path: PathBuf,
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
        let path = app_data_dir.join("activate.sock");
        let _ = std::fs::remove_file(&path);
        let _guard = rt_handle.enter();
        let listener = tokio::net::UnixListener::bind(&path).ok()?;
        if std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).is_err() {
            drop(listener);
            let _ = std::fs::remove_file(&path);
            return None;
        }
        rt_handle.spawn(async move {
            use tokio::io::AsyncReadExt;
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 16];
                let read = tokio::time::timeout(
                    std::time::Duration::from_millis(500),
                    stream.read(&mut buf),
                )
                .await;
                if let Ok(Ok(n)) = read {
                    if buf.get(..n).is_some_and(|b| b.starts_with(b"SHOW")) {
                        on_activate();
                    }
                }
            }
        });
        Some(Self { path })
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
            _path: app_data_dir.join("activate.sock"),
        })
    }

    /// 显式清理唤起 socket 文件。
    pub fn cleanup(&self) {
        #[cfg(unix)]
        let _ = std::fs::remove_file(&self.path);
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
    let path = app_data_dir.join("activate.sock");
    let Ok(mut stream) = std::os::unix::net::UnixStream::connect(path) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(500)));
    stream.write_all(b"SHOW\n").is_ok()
}

#[cfg(not(unix))]
pub fn notify_existing_instance(_app_data_dir: &Path) -> bool {
    false
}
