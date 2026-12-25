// SPDX-License-Identifier: MIT OR Apache-2.0
//! 极薄 Tauri IPC 桥接层：零业务裁决逻辑，全部安全校验/授权/覆盖避让留在 Rust 核心 crate。

use std::path::{Component, Path};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use gridyard_core::{CoreCommand, CoreHandle};
use gridyard_web_portal::PortalHandle;
use serde::Serialize;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::{DialogExt, FilePath};
use tokio::sync::Mutex;

use crate::host::{platform_name, HostEnvDto, LanCandidateDto};
use crate::single_instance::ActivateListener;

/// 后台 `CoreRuntime::run` 任务槽位，保留运行结果供宿主汇报真实停机状态。
pub type CoreRuntimeSlot = Arc<
    Mutex<
        Option<
            tokio::task::JoinHandle<
                Result<gridyard_core::ShutdownReport, gridyard_core::CoreError>,
            >,
        >,
    >,
>;

/// 后台 `core-event` 转发任务的取消信号与汇合句柄槽位。
pub type EventForwardSlot = Arc<
    std::sync::Mutex<
        Option<(
            tokio::sync::watch::Sender<bool>,
            tokio::task::JoinHandle<()>,
        )>,
    >,
>;

/// Tauri 托管的进程级句柄集合（仅薄引用，零巨型业务 `Mutex`）。
pub struct AppState {
    /// 核心 Actor 命令句柄。
    pub core: CoreHandle,
    /// 门户句柄（仅用于读取 `PIN` / 证书指纹 / URL / 兼容档状态）。
    pub portal: Option<PortalHandle>,
    /// 核心 Tokio 运行时句柄。
    pub rt_handle: tokio::runtime::Handle,
    /// `CoreRuntime::run` 任务句柄。
    pub runtime_task: CoreRuntimeSlot,
    /// `core-event` 转发任务取消与句柄（短锁同步写入/取走，绝不跨 `.await`）。
    pub event_forward_task: EventForwardSlot,
    /// 单实例本地唤起监听句柄（短锁同步写入/取走，绝不跨 `.await`）。
    pub activate_listener: Arc<std::sync::Mutex<Option<ActivateListener>>>,
    /// 最近一次观测到的 `PIN` 锁定到期毫秒。
    pub locked_until_ms: Arc<Mutex<Option<u64>>>,
    /// 系统托盘是否可用。
    pub tray_available: Arc<AtomicBool>,
    /// 幂等停机标记。
    pub shutdown_started: Arc<AtomicBool>,
    /// Linux 下是否禁用 DMABUF。
    pub dmabuf_disabled: bool,
    /// 宿主默认材质档位。
    pub default_material: &'static str,
    /// 接收目录路径文本（仅供桌面 UI 展示）。
    pub receive_dir: String,
    /// 本机设备名。
    pub device_name: String,
    /// 局域网候选地址（物理网卡四档排序快照）。
    pub lan_candidates: Vec<LanCandidateDto>,
}

/// 门户管理面板快照（对齐 `apps/web-ui/shared/schemas.ts::portalSnapshotSchema`）。
#[derive(Debug, Clone, Serialize)]
pub struct PortalSnapshotDto {
    /// 门户是否运行中。
    pub running: bool,
    /// 可访问的局域网 HTTPS 地址列表。
    pub urls: Vec<String>,
    /// 64-hex DER SHA-256 指纹。
    pub fingerprint_hex: Option<String>,
    /// HTTPS 端口。
    pub port: Option<u16>,
    /// 展示主机名。
    pub display_host: Option<String>,
    /// 当前一次性 6 位 `PIN`（仅桌面本地展示，绝不进入事件广播）。
    pub current_pin: Option<String>,
    /// 明文 HTTP 兼容档是否开启。
    pub compat_enabled: bool,
    /// 明文 HTTP 兼容档端口。
    pub compat_port: Option<u16>,
    /// 明文 HTTP 兼容档独立 `PIN`。
    pub compat_pin: Option<String>,
    /// 明文 HTTP 兼容档到期毫秒（十进制字符串）。
    pub compat_expires_at_ms: Option<String>,
    /// `PIN` 锁定到期毫秒（十进制字符串）。
    pub locked_until_ms: Option<String>,
}

/// 封闭键偏好子集（零秘密）。
#[derive(Debug, Clone, Serialize)]
pub struct BackupPreferencesDto {
    /// 本机设备名。
    pub device_name: String,
    /// 宿主默认材质档位。
    pub material_mode: String,
    /// 兼容发布模式开关。
    pub compat_publish_mode: bool,
    /// 接收目录。
    pub receive_dir: String,
}

/// 零秘密备份摘要（对齐 `apps/web-ui/shared/schemas.ts::backupManifestSchema`）。
#[derive(Debug, Clone, Serialize)]
pub struct BackupManifestDto {
    /// 摘要结构版本。
    pub schema_version: u32,
    /// 导出时间（Unix 纪元毫秒，十进制字符串）。
    pub exported_at_ms: String,
    /// 强制排除本机私钥、身份密钥与 `trust_pins.json`。
    pub exclude_secrets: bool,
    /// 导入后须重新配对。
    pub requires_repairing_on_import: bool,
    /// 封闭偏好键集。
    pub preferences: BackupPreferencesDto,
    /// 传输会话计数（十进制字符串）。
    pub session_count: String,
    /// 聊天消息计数（十进制字符串）。
    pub chat_count: String,
}

/// 转发经过校验的 `CoreCommand` 至 `gridyard-core`。
#[tauri::command]
pub async fn core_command(state: State<'_, AppState>, command: CoreCommand) -> Result<(), String> {
    command.validate().map_err(|err| err.to_string())?;
    state
        .core
        .command(command)
        .await
        .map_err(|err| err.to_string())
}

/// 获取桌面宿主环境快照。
#[tauri::command]
pub fn host_env(state: State<'_, AppState>) -> HostEnvDto {
    HostEnvDto {
        platform: platform_name(),
        dmabuf_disabled: state.dmabuf_disabled,
        default_material: state.default_material,
        tray_available: state.tray_available.load(Ordering::SeqCst),
        receive_dir: Some(state.receive_dir.clone()),
        compat_publish_mode: state.core.compat_publish_mode(),
        device_name: state.device_name.clone(),
        app_version: env!("CARGO_PKG_VERSION"),
        lan_candidates: state.lan_candidates.clone(),
    }
}

/// 查询当前门户状态与一次性 `PIN`（仅供桌面主窗口本地渲染）。
#[tauri::command]
pub async fn portal_snapshot(state: State<'_, AppState>) -> Result<PortalSnapshotDto, String> {
    let locked_until = *state.locked_until_ms.lock().await;
    let Some(portal) = state.portal.as_ref() else {
        return Ok(PortalSnapshotDto {
            running: false,
            urls: Vec::new(),
            fingerprint_hex: None,
            port: None,
            display_host: None,
            current_pin: None,
            compat_enabled: false,
            compat_port: None,
            compat_pin: None,
            compat_expires_at_ms: None,
            locked_until_ms: locked_until.map(|v| v.to_string()),
        });
    };
    let info = portal.info().await.map_err(|err| err.to_string())?;
    let current_pin = portal.current_pin().await.ok();
    let compat = portal
        .compat_status()
        .await
        .map_err(|err| err.to_string())?;
    let compat_pin = if compat.enabled {
        portal.compat_pin().await.ok()
    } else {
        None
    };
    Ok(PortalSnapshotDto {
        running: true,
        urls: info.urls,
        fingerprint_hex: Some(info.fingerprint_hex),
        port: Some(info.port),
        display_host: Some(info.display_host),
        current_pin,
        compat_enabled: compat.enabled,
        compat_port: compat.port,
        compat_pin,
        compat_expires_at_ms: compat.expires_at_ms.map(|v| v.to_string()),
        locked_until_ms: locked_until.map(|v| v.to_string()),
    })
}

/// 导出零秘密备份摘要（经 `CoreCommand::ExportBackupSummary` 读取 SQLite 持久化真实计数）。
#[tauri::command]
pub async fn export_backup_summary(
    state: State<'_, AppState>,
) -> Result<BackupManifestDto, String> {
    let summary = state
        .core
        .export_backup_summary()
        .await
        .map_err(|err| err.to_string())?;
    Ok(BackupManifestDto {
        schema_version: summary.schema_version,
        exported_at_ms: summary.exported_at_ms.to_string(),
        exclude_secrets: summary.exclude_secrets,
        requires_repairing_on_import: summary.requires_repairing_on_import,
        preferences: BackupPreferencesDto {
            device_name: summary.preferences.device_name,
            material_mode: summary
                .preferences
                .material_mode
                .unwrap_or_else(|| state.default_material.to_owned()),
            compat_publish_mode: summary.preferences.compat_publish_mode,
            receive_dir: summary
                .preferences
                .receive_dir
                .unwrap_or_else(|| state.receive_dir.clone()),
        },
        session_count: summary.session_count.to_string(),
        chat_count: summary.chat_count.to_string(),
    })
}

fn sanitize_picked_path(path: &Path) -> Option<String> {
    if !path.is_absolute() {
        return None;
    }
    if !path
        .components()
        .all(|component| !matches!(component, Component::ParentDir | Component::CurDir))
    {
        return None;
    }
    let text = path.to_str()?;
    if text.is_empty()
        || text.contains('\0')
        || text.split(['/', '\\']).any(|seg| seg == "." || seg == "..")
    {
        return None;
    }
    Some(text.to_owned())
}

/// 调用宿主原生文件选择器（仅返回路径字符串，文件字节绝不经过 JS/IPC）。
#[tauri::command]
pub async fn pick_files(app: AppHandle) -> Vec<String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_files(move |selected| {
        let paths = selected
            .unwrap_or_default()
            .into_iter()
            .filter_map(|item| match item {
                FilePath::Path(path) => sanitize_picked_path(&path),
                FilePath::Url(_) => None,
            })
            .collect();
        let _ = tx.send(paths);
    });
    rx.await.unwrap_or_default()
}

/// 调用宿主原生目录选择器（仅返回路径字符串，`capabilities/default.json` 维持零放宽）。
#[tauri::command]
pub async fn pick_directory(app: AppHandle) -> Option<String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_folder(move |selected| {
        let path = selected.and_then(|item| match item {
            FilePath::Path(path) => sanitize_picked_path(&path),
            FilePath::Url(_) => None,
        });
        let _ = tx.send(path);
    });
    rx.await.ok().flatten()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::sanitize_picked_path;

    #[test]
    fn sanitize_picked_path_accepts_clean_absolute_and_rejects_traversal() {
        assert_eq!(
            sanitize_picked_path(Path::new("/tmp/sample.txt")).as_deref(),
            Some("/tmp/sample.txt")
        );
        assert_eq!(sanitize_picked_path(Path::new("relative/sample.txt")), None);
        assert_eq!(sanitize_picked_path(Path::new("/tmp/../etc/passwd")), None);
        assert_eq!(sanitize_picked_path(Path::new("/tmp/./a")), None);
        assert_eq!(sanitize_picked_path(Path::new("/tmp/bad\0name")), None);
    }
}
