// SPDX-License-Identifier: MIT OR Apache-2.0
//! 极薄 Tauri IPC 桥接层：零业务裁决逻辑，全部安全校验/授权/覆盖避让留在 Rust 核心 crate。

use std::collections::HashSet;
use std::path::{Component, Path};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use gridyard_core::{CoreCommand, CoreError, CoreHandle};
use gridyard_proto::error_code::ErrorCode;
use serde::Serialize;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::{DialogExt, FilePath};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::Mutex;

use crate::host::{platform_name, HostEnvDto, LanCandidateDto};
use crate::single_instance::ActivateListener;
use crate::tray::TrayHandle;

const MAX_HOST_DETAIL_BYTES: usize = 256;

/// 宿主侧 B15 待确认传输请求与隐藏期间未读聊天计数（短锁维护，绝不跨 `.await`）。
#[derive(Debug, Default)]
pub struct NotificationTracker {
    pending_offers: HashSet<String>,
    unread_chat_count: usize,
}

impl NotificationTracker {
    /// 登记一条待确认的入站传输请求并返回最新总待处理数。
    pub fn on_offer(&mut self, session_id: String) -> usize {
        self.pending_offers.insert(session_id);
        self.pending_count()
    }

    /// 移除已确认/拒绝/取消/终态的传输请求并返回最新总待处理数。
    pub fn on_offer_resolved(&mut self, session_id: &str) -> usize {
        self.pending_offers.remove(session_id);
        self.pending_count()
    }

    /// 隐藏态收到一条新聊天消息，返回 `(未读聊天数, 总待处理数)`。
    pub fn on_chat_hidden(&mut self) -> (usize, usize) {
        self.unread_chat_count = self.unread_chat_count.saturating_add(1);
        (self.unread_chat_count, self.pending_count())
    }

    /// 主窗口重新聚焦时清零未读聊天计数，保留仍待确认的传输请求数。
    pub fn clear_unread_on_focus(&mut self) -> usize {
        self.unread_chat_count = 0;
        self.pending_count()
    }

    /// 当前待处理总数（待确认传输请求 + 隐藏期间未读消息）。
    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.pending_offers
            .len()
            .saturating_add(self.unread_chat_count)
    }
}

/// 纯宿主 IPC 命令错误结构（仅映射到 6 个既有规范码，`detail` 脱敏且 ≤ 256 B）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostCommandError {
    /// 规范错误码（仅限 `ProtocolViolation` / `HistoryStoreCorrupt` / `PermissionDenied` / `UnsafePath` / `UnsupportedPlatform` / `IoError`）。
    pub code: String,
    /// 脱敏且截断至 `256 B` 以内的简短说明（不含绝对路径/PIN/指纹）。
    pub detail: String,
}

fn sanitize_host_detail(raw: &str) -> String {
    let redacted = gridyard_core::logging::redact(raw);
    let mut cleaned = String::with_capacity(redacted.len().min(MAX_HOST_DETAIL_BYTES));
    for ch in redacted.chars() {
        let out = if ch.is_control() { ' ' } else { ch };
        if cleaned.len() + out.len_utf8() > MAX_HOST_DETAIL_BYTES {
            break;
        }
        cleaned.push(out);
    }
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "host operation failed".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn map_host_code(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::ProtocolViolation => "ProtocolViolation",
        ErrorCode::HistoryStoreCorrupt => "HistoryStoreCorrupt",
        ErrorCode::PermissionDenied => "PermissionDenied",
        ErrorCode::UnsafePath => "UnsafePath",
        ErrorCode::UnsupportedPlatform => "UnsupportedPlatform",
        _ => "IoError",
    }
}

fn map_core_error(err: CoreError) -> HostCommandError {
    HostCommandError {
        code: map_host_code(err.code).to_owned(),
        detail: sanitize_host_detail(&err.detail),
    }
}

fn host_error(code: ErrorCode, detail: &str) -> HostCommandError {
    HostCommandError {
        code: map_host_code(code).to_owned(),
        detail: sanitize_host_detail(detail),
    }
}

fn is_hex32_lower(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// 更新系统托盘上的待处理计数（无托盘宿主时静默跳过）。
pub fn sync_tray_pending(tray: &std::sync::Mutex<Option<TrayHandle>>, count: usize) {
    let guard = tray.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(handle) = guard.as_ref() {
        handle.update_pending(count);
    }
}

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
    /// 核心 Actor 命令句柄（动态门户句柄与实时接收目录均由此读取）。
    pub core: CoreHandle,
    /// 核心 Tokio 运行时句柄。
    pub rt_handle: tokio::runtime::Handle,
    /// `CoreRuntime::run` 任务句柄。
    pub runtime_task: CoreRuntimeSlot,
    /// `core-event` 转发任务取消与句柄（短锁同步写入/取走，绝不跨 `.await`）。
    pub event_forward_task: EventForwardSlot,
    /// 单实例本地唤起监听句柄（短锁同步写入/取走，绝不跨 `.await`）。
    pub activate_listener: Arc<std::sync::Mutex<Option<ActivateListener>>>,
    /// 可选系统托盘句柄（短锁同步更新待处理计数）。
    pub tray_handle: Arc<std::sync::Mutex<Option<TrayHandle>>>,
    /// B15 待确认传输请求与未读聊天计数。
    pub notifications: Arc<std::sync::Mutex<NotificationTracker>>,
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
    /// 局域网候选地址（物理网卡四档排序快照）。
    pub lan_candidates: Vec<LanCandidateDto>,
    /// 环境变量 `GY_DISABLE_PORTAL=1/true` 强制禁用门户标记。
    pub portal_disabled_by_env: bool,
    /// 环境变量 `GY_PORTAL_PORT` 提供的开发覆盖端口。
    pub portal_port_override: Option<u16>,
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
    let cleared_offer = match &command {
        CoreCommand::AcceptTransfer { session_id }
        | CoreCommand::RejectTransfer { session_id, .. }
        | CoreCommand::CancelTransfer { session_id, .. } => Some(session_id.clone()),
        _ => None,
    };
    state
        .core
        .command(command)
        .await
        .map_err(|err| err.to_string())?;
    if let Some(session_id) = cleared_offer {
        let count = state
            .notifications
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .on_offer_resolved(&session_id);
        sync_tray_pending(&state.tray_handle, count);
    }
    Ok(())
}

/// 获取桌面宿主环境快照（读取动态 `receive_dir` 与环境变量覆盖标记）。
#[tauri::command]
pub async fn host_env(state: State<'_, AppState>) -> Result<HostEnvDto, String> {
    // 前端先订阅 core-event。由同一 Core 队列补送当前身份与发现状态，重连不重放启动时的旧信任。
    let (device_name, receive_dir) = state
        .core
        .refresh_host_state()
        .await
        .map_err(|err| err.to_string())?;
    Ok(HostEnvDto {
        platform: platform_name(),
        dmabuf_disabled: state.dmabuf_disabled,
        default_material: state.default_material,
        tray_available: state.tray_available.load(Ordering::SeqCst),
        receive_dir: receive_dir.map(|p| p.to_string_lossy().into_owned()),
        compat_publish_mode: state.core.compat_publish_mode(),
        device_name,
        app_version: env!("CARGO_PKG_VERSION"),
        lan_candidates: state.lan_candidates.clone(),
        portal_disabled_by_env: state.portal_disabled_by_env,
        portal_port_override: state.portal_port_override,
    })
}

/// 查询当前门户状态与一次性 `PIN`（仅供桌面主窗口本地渲染；读取动态句柄槽）。
#[tauri::command]
pub async fn portal_snapshot(state: State<'_, AppState>) -> Result<PortalSnapshotDto, String> {
    let locked_until = *state.locked_until_ms.lock().await;
    let Some(portal) = state.core.portal_handle().await else {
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
    let live_dir = state
        .core
        .receive_dir()
        .await
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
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
            receive_dir: summary.preferences.receive_dir.unwrap_or(live_dir),
        },
        session_count: summary.session_count.to_string(),
        chat_count: summary.chat_count.to_string(),
    })
}

/// DEC-028a：只传记录键。Core 通过同一 Actor 重查当前根目录、历史和磁盘。
async fn verified_saved_file(
    state: &AppState,
    session_id: &str,
    item_index: u32,
) -> Result<String, HostCommandError> {
    if !is_hex32_lower(session_id) {
        return Err(host_error(
            ErrorCode::ProtocolViolation,
            "invalid session_id",
        ));
    }
    let path = state
        .core
        .resolve_saved_file_path(session_id, item_index)
        .await
        .map_err(map_core_error)?;
    sanitize_picked_path(&path)
        .ok_or_else(|| host_error(ErrorCode::UnsafePath, "invalid file path"))
}

/// 仅返回这一次明确选择的已收文件，供本机群发待发列表使用。
#[tauri::command(rename_all = "snake_case")]
pub async fn resolve_saved_item_for_forward(
    state: State<'_, AppState>,
    session_id: String,
    item_index: u32,
) -> Result<String, HostCommandError> {
    verified_saved_file(&state, &session_id, item_index).await
}

/// 返回一条重新核验的路径供桌面立即复制，不开放文件管理器执行能力。
#[tauri::command(rename_all = "snake_case")]
pub async fn copy_saved_item_path(
    state: State<'_, AppState>,
    session_id: String,
    item_index: u32,
) -> Result<String, HostCommandError> {
    verified_saved_file(&state, &session_id, item_index).await
}

/// B16：在系统文件管理器中定位已保存接收文件（只定位不执行；外包 `spawn_blocking`）。
#[tauri::command(rename_all = "snake_case")]
pub async fn reveal_saved_item(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    item_index: u32,
) -> Result<(), HostCommandError> {
    if !is_hex32_lower(&session_id) {
        return Err(host_error(
            ErrorCode::ProtocolViolation,
            "invalid session_id",
        ));
    }
    let path = state
        .core
        .resolve_saved_item_path(&session_id, item_index)
        .await
        .map_err(map_core_error)?;
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    {
        let join = tauri::async_runtime::spawn_blocking(move || {
            app.opener().reveal_item_in_dir(&path).map_err(|_| {
                host_error(ErrorCode::IoError, "failed to reveal item in file manager")
            })
        })
        .await;
        match join {
            Ok(res) => res,
            Err(_) => Err(host_error(ErrorCode::IoError, "file manager task failed")),
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = (app, path);
        Err(host_error(
            ErrorCode::UnsupportedPlatform,
            "reveal is unsupported on this platform",
        ))
    }
}

/// B16：打开当前生效的已校验接收目录（仅对 `is_dir()` 目录调用，外包 `spawn_blocking`）。
#[tauri::command]
pub async fn open_receive_dir(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), HostCommandError> {
    let dir = state
        .core
        .resolve_receive_dir_for_open()
        .await
        .map_err(map_core_error)?;
    let path_str = dir
        .to_str()
        .ok_or_else(|| host_error(ErrorCode::UnsafePath, "non-utf8 receive directory"))?
        .to_owned();
    #[cfg(windows)]
    let path_str = simplify_windows_verbatim_path(&path_str);
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    {
        let join = tauri::async_runtime::spawn_blocking(move || {
            app.opener()
                .open_path(path_str, None::<&str>)
                .map_err(|_| host_error(ErrorCode::IoError, "failed to open receive directory"))
        })
        .await;
        match join {
            Ok(res) => res,
            Err(_) => Err(host_error(ErrorCode::IoError, "file manager task failed")),
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = (app, path_str);
        Err(host_error(
            ErrorCode::UnsupportedPlatform,
            "open directory is unsupported on this platform",
        ))
    }
}

#[cfg(any(windows, test))]
fn simplify_windows_verbatim_path(path: &str) -> String {
    if path.contains('\0') {
        return path.to_owned();
    }
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        let mut parts = rest.split('\\');
        let valid_unc = matches!(
            (parts.next(), parts.next()),
            (Some(server), Some(share))
                if !server.is_empty()
                    && !share.is_empty()
                    && server != "."
                    && server != ".."
                    && share != "."
                    && share != ".."
                    && !server.contains('/')
                    && !share.contains('/')
        );
        if valid_unc
            && 2usize.saturating_add(rest.len()) <= 248
            && !rest.split(['\\', '/']).any(|seg| seg == "." || seg == "..")
        {
            return format!(r"\\{rest}");
        }
        return path.to_owned();
    }
    if let Some(rest) = path.strip_prefix(r"\\?\") {
        let mut chars = rest.chars();
        let is_drive_prefix = matches!(
            (chars.next(), chars.next(), chars.next()),
            (Some(drive), Some(':'), Some('\\')) if drive.is_ascii_alphabetic()
        );
        if is_drive_prefix && rest.len() <= 248 && !rest.split(['\\', '/']).any(|seg| seg == "..") {
            return rest.to_owned();
        }
    }
    path.to_owned()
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

    use gridyard_proto::error_code::ErrorCode;

    use super::{
        host_error, is_hex32_lower, map_host_code, sanitize_picked_path,
        simplify_windows_verbatim_path, NotificationTracker, MAX_HOST_DETAIL_BYTES,
    };

    #[test]
    fn coordination_bridge_is_validated_and_events_are_public_only(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use gridyard_core::{CoreCommand, CoreEvent};
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../crates/gridyard-core/tests/fixtures/core_dtos.v1_5_t028.json"
        ))?;
        for row in fixture["commands"].as_array().ok_or("commands")? {
            let cmd: CoreCommand = serde_json::from_value(row["json"].clone())?;
            cmd.validate()?;
            assert_eq!(cmd.tag(), "configure_coord_server");
        }
        let mut invalid = fixture["commands"][1]["json"].clone();
        let marker = "x".repeat(257);
        invalid["auth_token"] = serde_json::Value::from(marker.clone());
        let cmd: CoreCommand = serde_json::from_value(invalid)?;
        assert!(!format!("{cmd:?}").contains(&marker));
        assert!(!cmd
            .validate()
            .err()
            .ok_or("accepted oversized credential")?
            .to_string()
            .contains(&marker));
        for row in fixture["events"].as_array().ok_or("events")? {
            let event: CoreEvent = serde_json::from_value(row["json"].clone())?;
            let payload = serde_json::to_value(event)?;
            assert_eq!(payload, row["json"]);
            assert!(payload.get("auth_token").is_none());
        }
        Ok(())
    }

    #[test]
    fn sanitize_picked_path_accepts_clean_absolute_and_rejects_traversal() {
        #[cfg(not(windows))]
        {
            assert_eq!(
                sanitize_picked_path(Path::new("/tmp/sample.txt")).as_deref(),
                Some("/tmp/sample.txt")
            );
            assert_eq!(sanitize_picked_path(Path::new("relative/sample.txt")), None);
            assert_eq!(sanitize_picked_path(Path::new("/tmp/../etc/passwd")), None);
            assert_eq!(sanitize_picked_path(Path::new("/tmp/./a")), None);
            assert_eq!(sanitize_picked_path(Path::new("/tmp/bad\0name")), None);
        }
        #[cfg(windows)]
        {
            assert_eq!(
                sanitize_picked_path(Path::new(r"C:\Temp\sample.txt")).as_deref(),
                Some(r"C:\Temp\sample.txt")
            );
            assert_eq!(
                sanitize_picked_path(Path::new(r"relative\sample.txt")),
                None
            );
            assert_eq!(
                sanitize_picked_path(Path::new(r"C:\Temp\..\secret.txt")),
                None
            );
            assert_eq!(sanitize_picked_path(Path::new(r"C:\Temp\.\a")), None);
            assert_eq!(sanitize_picked_path(Path::new("C:\\Temp\\bad\0name")), None);
        }
    }

    #[test]
    fn host_command_error_sanitizes_truncates_and_maps_six_codes() {
        let err = host_error(
            ErrorCode::UnsafePath,
            &format!("/home/alice/secret.txt PIN=123456\n{}", "中".repeat(200)),
        );
        assert_eq!(err.code, "UnsafePath");
        assert!(err.detail.len() <= MAX_HOST_DETAIL_BYTES);
        assert!(!err.detail.contains("/home/alice"));
        assert!(!err.detail.contains("123456"));
        assert!(!err.detail.contains('\n'));
        assert_eq!(
            map_host_code(ErrorCode::ProtocolViolation),
            "ProtocolViolation"
        );
        assert_eq!(
            map_host_code(ErrorCode::HistoryStoreCorrupt),
            "HistoryStoreCorrupt"
        );
        assert_eq!(
            map_host_code(ErrorCode::PermissionDenied),
            "PermissionDenied"
        );
        assert_eq!(map_host_code(ErrorCode::UnsafePath), "UnsafePath");
        assert_eq!(
            map_host_code(ErrorCode::UnsupportedPlatform),
            "UnsupportedPlatform"
        );
        assert_eq!(map_host_code(ErrorCode::TicketExpired), "IoError");
    }

    #[test]
    fn hex32_lower_and_notification_tracker_behave_accurately() {
        assert!(is_hex32_lower("0123456789abcdef0123456789abcdef"));
        assert!(!is_hex32_lower("0123456789ABCDEF0123456789abcdef"));
        assert!(!is_hex32_lower("short"));

        let mut tracker = NotificationTracker::default();
        assert_eq!(tracker.on_offer("s1".to_owned()), 1);
        assert_eq!(tracker.on_offer("s1".to_owned()), 1);
        assert_eq!(tracker.on_chat_hidden(), (1, 2));
        assert_eq!(tracker.on_chat_hidden(), (2, 3));
        assert_eq!(tracker.clear_unread_on_focus(), 1);
        assert_eq!(tracker.on_offer_resolved("s1"), 0);
    }

    #[test]
    fn simplify_windows_verbatim_path_handles_drive_unc_and_long_paths() {
        assert_eq!(
            simplify_windows_verbatim_path(r"\\?\C:\Users\Alice\Downloads\GridYard"),
            r"C:\Users\Alice\Downloads\GridYard"
        );
        assert_eq!(
            simplify_windows_verbatim_path(r"\\?\UNC\server\share\dir"),
            r"\\server\share\dir"
        );
        assert_eq!(
            simplify_windows_verbatim_path(r"C:\Users\Alice\Downloads"),
            r"C:\Users\Alice\Downloads"
        );
        assert_eq!(
            simplify_windows_verbatim_path("/home/u/Downloads"),
            "/home/u/Downloads"
        );
        let long_path = format!(r"\\?\C:\{}", "a".repeat(250));
        assert_eq!(simplify_windows_verbatim_path(&long_path), long_path);
        assert_eq!(
            simplify_windows_verbatim_path(r"\\?\C:\Users\..\secret"),
            r"\\?\C:\Users\..\secret"
        );
        // UNC boundary guards: require non-empty server\share, reject .. and \0, enforce <= 248.
        for bad_unc in [
            r"\\?\UNC\server",
            r"\\?\UNC\server\",
            r"\\?\UNC\\share",
            r"\\?\UNC\.\share\file",
            r"\\?\UNC\server\..\file",
            r"\\?\UNC\server\share\.",
            r"\\?\UNC\server\share\.\dir",
            r"\\?\UNC\server\share\sub\.\file",
            r"\\?\UNC\server\share\..\secret",
            "\\\\?\\UNC\\server\\share\\bad\0name",
        ] {
            assert_eq!(
                simplify_windows_verbatim_path(bad_unc),
                bad_unc,
                "bad UNC should stay verbatim: {bad_unc}"
            );
        }
        // Simplified UNC length = 2 ("\\") + len("s\\h\\") + len(tail) = 6 + tail.
        let unc_248 = format!(r"\\?\UNC\s\h\{}", "a".repeat(242));
        let expected_248 = format!(r"\\s\h\{}", "a".repeat(242));
        assert_eq!(expected_248.len(), 248);
        assert_eq!(simplify_windows_verbatim_path(&unc_248), expected_248);
        let unc_249 = format!(r"\\?\UNC\s\h\{}", "a".repeat(243));
        assert_eq!(simplify_windows_verbatim_path(&unc_249), unc_249);
    }
}
