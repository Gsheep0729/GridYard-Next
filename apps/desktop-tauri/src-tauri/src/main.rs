// SPDX-License-Identifier: MIT OR Apache-2.0
//! GridYard Tauri 2 桌面宿主入口（极薄外壳，零业务裁决逻辑）。
//!
//! 职责仅限：
//! - Linux 默认设置 `WEBKIT_DISABLE_DMABUF_RENDERER=1` 并注入 `solid` 默认材质；
//! - 启动无 UI 的 `gridyard_core::CoreRuntime` 并持有 `CoreHandle`/`PortalHandle`；
//! - 单实例互斥（由 `CoreRuntime`/SQLite OS 锁强制）+ 第二实例经 `0o700` `ipc/activate.sock` 唤起主窗；
//! - `StatusNotifierWatcher` / `libappindicator` 托盘接线（无宿主优雅降级）；
//! - 原生拖放路径回传（CSP + 默认拖放监听 + `nav-guard` 插件显式 `on_navigation` 白名单阻断外部 URL/非预期协议跳转）；
//! - 四阶段有序停机（停止新接入 → 网络/门户汇合 → 存储 FIFO 排空 → 取消并汇合唤起监听与事件转发 → 释放单实例锁）。

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod host;
mod ipc;
mod single_instance;
mod tray;

use std::fmt::Write as _;
use std::io::Write as _;
use std::process::ExitCode;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

use gridyard_core::{CoreCommand, CoreConfig, CoreEvent, CoreRuntime, DesktopStartOptions};
use gridyard_net::config::ListenConfig;
use gridyard_proto::error_code::ErrorCode;
use gridyard_storage::NotificationPrivacy;
use tauri::{AppHandle, DragDropEvent, Emitter, Manager, RunEvent, WindowEvent};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::Mutex;
use tracing::field::{Field, Visit};
use tracing::{span, Event, Level, Metadata, Subscriber};

use crate::host::{
    default_material, detect_lan_addrs, detect_lan_candidates, is_dmabuf_disabled,
    resolve_app_data_dir, resolve_device_name, resolve_receive_dir,
};
use crate::ipc::{sync_tray_pending, AppState, CoreRuntimeSlot, NotificationTracker};
use crate::single_instance::{notify_existing_instance, ActivateListener};
use crate::tray::{setup_tray, show_main_window, TrayHandle};

enum NotificationKind<'a> {
    TransferOffer {
        device_name: &'a str,
        total_files: u32,
    },
    ChatMessage {
        unread_count: usize,
    },
}

fn sanitize_notification_name(raw: &str) -> String {
    let redacted = gridyard_core::logging::redact(raw);
    let mut out = String::with_capacity(redacted.len().min(64));
    for ch in redacted.chars() {
        if ch.is_control() {
            continue;
        }
        if out.len() + ch.len_utf8() > 64 {
            break;
        }
        out.push(ch);
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        "对端设备".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn format_notification(
    privacy: NotificationPrivacy,
    kind: NotificationKind<'_>,
) -> (String, String) {
    let title = "GridYard".to_owned();
    let body = match (privacy, kind) {
        (NotificationPrivacy::HideContent, NotificationKind::TransferOffer { .. }) => {
            "收到文件传输请求".to_owned()
        }
        (NotificationPrivacy::HideContent, NotificationKind::ChatMessage { .. }) => {
            "收到新消息".to_owned()
        }
        (
            NotificationPrivacy::ShowSenderAndCount,
            NotificationKind::TransferOffer {
                device_name,
                total_files,
            },
        ) => {
            let safe_name = sanitize_notification_name(device_name);
            format!("来自 {safe_name} 的传输请求（{total_files} 个文件）")
        }
        (
            NotificationPrivacy::ShowSenderAndCount,
            NotificationKind::ChatMessage { unread_count },
        ) => {
            format!("收到 {unread_count} 条新消息")
        }
    };
    (title, body)
}

fn is_main_window_hidden(app: &AppHandle) -> bool {
    let Some(window) = app.get_webview_window("main") else {
        return true;
    };
    !window.is_visible().unwrap_or(true) || window.is_minimized().unwrap_or(false)
}

fn send_desktop_notification(app: &AppHandle, title: String, body: String) {
    // 通知守护进程缺失或权限被拒时静默降级，绝不写终态错误码或发 CoreEvent::Error。
    let _ = app.notification().builder().title(title).body(body).show();
}

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(6);
const HELPER_JOIN_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_LOG_LINE_BYTES: usize = 2_048;

struct StderrSubscriber;

struct EventVisitor(String);

fn sensitive_field(name: &str) -> bool {
    if gridyard_core::logging::is_sensitive_field(name) {
        return true;
    }
    let name = name.to_ascii_lowercase();
    name == "pin"
        || name.contains("pin_")
        || name.ends_with("_pin")
        || name.contains("pin-")
        || name.ends_with("-pin")
        || name.contains("portalpin")
        || name.contains("compatpin")
        || name.contains("pincode")
        || name.contains("onetimepin")
        || name.contains("token")
        || name.contains("secret")
        || name.contains("private")
        || name.contains("password")
        || name.contains("passwd")
        || name.contains("key_hex")
        || name.contains("pkcs8")
        || name.contains("sas")
        || name.contains("exporter")
        || name.contains("spake2")
        || name.contains("mac")
        || name.contains("ticket")
        || name.contains("sig")
        || name.contains("auth")
        || name.contains("sec-websocket-protocol")
        || name.contains("sec_websocket_protocol")
        || name.contains("cookie")
}

fn sanitize_controls(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

fn contains_sensitive_value(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("sec-websocket-protocol")
        || lower.contains("authorization:")
        || lower.contains("proxy-authorization:")
        || lower.contains("cookie:")
        || lower.contains("set-cookie:")
        || lower.contains("bearer ")
        || lower.contains("bearer\t")
}

fn truncate_log_line(mut line: String) -> String {
    if !line.ends_with('\n') {
        line.push('\n');
    }
    if line.len() > MAX_LOG_LINE_BYTES {
        let mut cut = MAX_LOG_LINE_BYTES - 1;
        while !line.is_char_boundary(cut) {
            cut -= 1;
        }
        line.truncate(cut);
        line.push('\n');
    }
    line
}

fn format_event_line(level: Level, target: &str, fields: &str) -> String {
    truncate_log_line(format!("{level}:{target}{fields}\n"))
}

impl Visit for EventVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if sensitive_field(field.name()) {
            let _ = write!(self.0, " {}=[REDACTED]", field.name());
            return;
        }
        let mut rendered = String::new();
        let _ = write!(rendered, "{value:?}");
        if contains_sensitive_value(&rendered) {
            let _ = write!(self.0, " {}=[REDACTED]", field.name());
        } else {
            let safe = sanitize_controls(&gridyard_core::logging::redact(&rendered));
            let _ = write!(self.0, " {}={safe}", field.name());
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if sensitive_field(field.name()) || contains_sensitive_value(value) {
            let _ = write!(self.0, " {}=[REDACTED]", field.name());
        } else {
            let safe = sanitize_controls(&gridyard_core::logging::redact(value));
            let _ = write!(self.0, " {}={safe}", field.name());
        }
    }
}

impl Subscriber for StderrSubscriber {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        let level = *metadata.level();
        matches!(level, Level::ERROR | Level::WARN)
            || (level == Level::INFO && metadata.target().starts_with("gridyard_"))
    }

    fn new_span(&self, _span: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }

    fn record(&self, _span: &span::Id, _values: &span::Record<'_>) {}

    fn record_follows_from(&self, _span: &span::Id, _follows: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut visitor = EventVisitor(String::new());
        event.record(&mut visitor);
        let line = format_event_line(
            *event.metadata().level(),
            event.metadata().target(),
            &visitor.0,
        );
        let _ = std::io::stderr().write_all(line.as_bytes());
    }

    fn enter(&self, _span: &span::Id) {}
    fn exit(&self, _span: &span::Id) {}
}

/// 桌面 WebView 导航白名单：仅放行桌面本地资产 origin，阻断任何外部 URL、非预期端口、
/// userinfo 或非预期协议跳转。
#[must_use]
fn is_allowed_desktop_navigation(url: &tauri::Url) -> bool {
    if !url.username().is_empty() || url.password().is_some() || url.port().is_some() {
        return false;
    }
    let scheme = url.scheme();
    if scheme == "tauri" {
        return !url.cannot_be_a_base() && url.host_str() == Some("localhost");
    }
    #[cfg(any(target_os = "windows", target_os = "android"))]
    if scheme == "http" || scheme == "https" {
        return url.host_str() == Some("tauri.localhost");
    }
    false
}

fn navigation_guard_plugin<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("nav-guard")
        .on_navigation(|_webview, url| {
            let allowed = is_allowed_desktop_navigation(url);
            if !allowed {
                tracing::warn!(
                    target: "gridyard_desktop",
                    scheme = url.scheme(),
                    host = ?url.host_str(),
                    "blocked unexpected webview navigation"
                );
            }
            allowed
        })
        .build()
}

fn configure_linux_rendering_defaults() {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
            // edition 2021，在创建任何子线程与初始化 GTK/WebKit 前执行。
            std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        }
    }
}

fn initiate_graceful_shutdown(app: &AppHandle, exit_code: i32) {
    let Some(state) = app.try_state::<AppState>() else {
        app.exit(exit_code);
        return;
    };
    if state.shutdown_started.swap(true, Ordering::SeqCst) {
        return;
    }
    let core = state.core.clone();
    let runtime_task = state.runtime_task.clone();
    let event_forward_task = state.event_forward_task.clone();
    let activate_listener = state.activate_listener.clone();
    let app_handle = app.clone();
    let rt_handle = state.rt_handle.clone();
    rt_handle.spawn(async move {
        let shutdown_started = Instant::now();
        let shutdown_deadline = shutdown_started + SHUTDOWN_TIMEOUT;
        let mut shutdown_ok = false;
        let mut runtime_joined = false;
        let mut runtime_handle = runtime_task.lock().await.take();
        let remaining = shutdown_deadline.saturating_duration_since(Instant::now());
        let shutdown_result = tokio::time::timeout(remaining, async {
            core.command(CoreCommand::Shutdown)
                .await
                .map_err(|error| error.to_string())?;
            let Some(handle) = runtime_handle.as_mut() else {
                return Err("core runtime task missing".to_owned());
            };
            let result = handle.await;
            runtime_joined = true;
            match result {
                Ok(Ok(_report)) => Ok(()),
                Ok(Err(error)) => Err(error.to_string()),
                Err(error) => Err(format!("core runtime join failed: {error}")),
            }
        })
        .await;
        match shutdown_result {
            Ok(Ok(())) => shutdown_ok = true,
            Ok(Err(error)) => {
                tracing::error!(target: "gridyard_desktop", error = %error, "core shutdown failed");
            }
            Err(_) => {
                tracing::error!(
                    target: "gridyard_desktop",
                    elapsed_ms = shutdown_started.elapsed().as_millis() as u64,
                    "core shutdown exceeded its deadline"
                );
            }
        }
        if !runtime_joined {
            if let Some(handle) = runtime_handle.as_mut() {
                handle.abort();
            }
            if let Some(handle) = runtime_handle {
                match handle.await {
                    Ok(Ok(_report)) => {}
                    Ok(Err(error)) => {
                        tracing::error!(target: "gridyard_desktop", error = %error, "core runtime exited with error");
                    }
                    Err(error) => {
                        tracing::warn!(target: "gridyard_desktop", error = %error, "core runtime aborted during shutdown");
                    }
                }
            }
        }
        let listener = activate_listener
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(listener) = listener {
            listener.shutdown().await;
        }
        let forwarder = event_forward_task
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some((cancel_tx, mut handle)) = forwarder {
            let _ = cancel_tx.send(true);
            if tokio::time::timeout(HELPER_JOIN_TIMEOUT, &mut handle)
                .await
                .is_err()
            {
                handle.abort();
                let _ = handle.await;
            }
        }
        app_handle.exit(if shutdown_ok { exit_code } else { 1 });
    });
}

fn handle_window_event(app: &AppHandle, tray_available: bool, event: &WindowEvent) {
    match event {
        WindowEvent::CloseRequested { api, .. } => {
            if tray_available {
                api.prevent_close();
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
            } else {
                api.prevent_close();
                initiate_graceful_shutdown(app, 0);
            }
        }
        WindowEvent::Focused(true) => {
            if let Some(state) = app.try_state::<AppState>() {
                let count = state
                    .notifications
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clear_unread_on_focus();
                sync_tray_pending(&state.tray_handle, count);
            }
        }
        WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
            let collected: Vec<String> = paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            let _ = app.emit("native-file-drop", collected);
        }
        _ => {}
    }
}

fn main() -> ExitCode {
    configure_linux_rendering_defaults();
    let _ = tracing::subscriber::set_global_default(StderrSubscriber);

    let dmabuf_disabled = is_dmabuf_disabled();
    let initial_material = default_material(dmabuf_disabled);
    let app_data_dir = resolve_app_data_dir();
    let (receive_dir, receive_dir_overridden) = resolve_receive_dir(&app_data_dir);
    let (device_name, device_name_overridden) = resolve_device_name();
    let lan_candidates = detect_lan_candidates();
    let lan_addrs = detect_lan_addrs();
    if lan_addrs.iter().all(std::net::IpAddr::is_loopback) {
        tracing::warn!(
            target: "gridyard_desktop",
            "no non-loopback LAN address detected; web portal is loopback-only unless GY_LAN_ADDRS is set"
        );
    }

    let portal_port_override: Option<u16> = std::env::var("GY_PORTAL_PORT")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .filter(|p| *p >= 1024);
    let listen_port: u16 = std::env::var("GY_LISTEN_PORT")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .filter(|p| *p >= gridyard_storage::MIN_LISTEN_PORT)
        .unwrap_or(0);
    let disco_port: u16 = std::env::var("GY_DISCO_PORT")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .filter(|p| *p >= gridyard_storage::MIN_LISTEN_PORT)
        .unwrap_or(gridyard_net::config::DEFAULT_DISCO_PORT);
    let disable_portal = std::env::var("GY_DISABLE_PORTAL")
        .ok()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));

    let Ok(rt) = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("gy-core-rt")
        .build()
    else {
        tracing::error!(target: "gridyard_desktop", "failed to initialize Tokio runtime");
        return ExitCode::FAILURE;
    };

    let core_config = CoreConfig {
        app_data_dir: app_data_dir.clone(),
        device_name,
        listen: ListenConfig {
            preferred_port: listen_port,
        },
        disco_bind: Some(std::net::SocketAddr::from((
            std::net::Ipv4Addr::UNSPECIFIED,
            disco_port,
        ))),
        announced_addrs: lan_addrs,
        relay_host_enabled: false,
        params: Default::default(),
        receive_dir: Some(receive_dir),
        auto_accept_incoming: false,
        web_portal: None,
        outbound_tap: None,
    };

    let desktop_options = DesktopStartOptions {
        receive_dir_overridden,
        device_name_overridden,
        persist_listen_port: true,
        persist_portal_preferences: true,
        portal_port_override,
        portal_disabled_by_env: disable_portal,
        portal_host_local_name: None,
    };
    let started = rt.block_on(CoreRuntime::start_desktop(core_config, desktop_options));
    let (runtime, core_handle, mut core_events) = match started {
        Ok(tuple) => tuple,
        Err(err) if err.code == ErrorCode::AnotherInstanceRunning => {
            if !notify_existing_instance(&app_data_dir) {
                tracing::warn!(
                    target: "gridyard_desktop",
                    "another instance is running, but activation notification failed"
                );
            }
            return ExitCode::SUCCESS;
        }
        Err(err) => {
            tracing::error!(
                target: "gridyard_desktop",
                code = %err.code,
                "failed to start CoreRuntime"
            );
            return ExitCode::FAILURE;
        }
    };

    let locked_until_ms = Arc::new(Mutex::new(None::<u64>));
    let event_lock_state = Arc::clone(&locked_until_ms);

    let runtime_task = Arc::new(Mutex::new(Some(
        rt.spawn(async move { runtime.run().await }),
    )));

    let rt_handle = rt.handle().clone();
    let activate_slot = Arc::new(std::sync::Mutex::new(None::<ActivateListener>));
    let activate_slot_setup = Arc::clone(&activate_slot);
    let tray_slot = Arc::new(std::sync::Mutex::new(None::<TrayHandle>));
    let tray_slot_setup = Arc::clone(&tray_slot);
    let notifications = Arc::new(std::sync::Mutex::new(NotificationTracker::default()));
    let notifications_events = Arc::clone(&notifications);
    let core_for_events = core_handle.clone();
    let event_forward_slot: crate::ipc::EventForwardSlot = Arc::new(std::sync::Mutex::new(None));
    let event_forward_setup = Arc::clone(&event_forward_slot);
    let core_for_signals = core_handle.clone();
    let app_data_for_setup = app_data_dir.clone();

    let state = AppState {
        core: core_handle,
        rt_handle: rt_handle.clone(),
        runtime_task: Arc::clone(&runtime_task),
        event_forward_task: Arc::clone(&event_forward_slot),
        activate_listener: Arc::clone(&activate_slot),
        tray_handle: Arc::clone(&tray_slot),
        notifications,
        locked_until_ms,
        tray_available: Arc::new(AtomicBool::new(false)),
        shutdown_started: Arc::new(AtomicBool::new(false)),
        dmabuf_disabled,
        default_material: initial_material,
        lan_candidates,
        portal_disabled_by_env: disable_portal,
        portal_port_override,
    };

    let context = tauri::generate_context!();
    let app_build = tauri::Builder::default()
        .plugin(navigation_guard_plugin())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .manage(state)
        .on_webview_event(|_, _| {})
        .invoke_handler(tauri::generate_handler![
            ipc::core_command,
            ipc::host_env,
            ipc::portal_snapshot,
            ipc::export_backup_summary,
            ipc::pick_files,
            ipc::pick_directory,
            ipc::reveal_saved_item,
            ipc::resolve_saved_item_for_forward,
            ipc::copy_saved_item_path,
            ipc::open_receive_dir,
        ])
        .setup(move |app| {
            let app_handle = app.handle().clone();
            let tray_handle = setup_tray(&app_handle, |handle| {
                initiate_graceful_shutdown(handle, 0);
            });
            let tray_ok = tray_handle.is_some();
            *tray_slot_setup
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = tray_handle;
            if let Some(st) = app.try_state::<AppState>() {
                st.tray_available.store(tray_ok, Ordering::SeqCst);
            }

            let activate_handle = app_handle.clone();
            let listener =
                ActivateListener::bind_and_spawn(&app_data_for_setup, &rt_handle, move || {
                    show_main_window(&activate_handle);
                });
            *activate_slot_setup
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = listener;

            if let Some(window) = app.get_webview_window("main") {
                let init_js = format!(
                    "document.documentElement.setAttribute('data-material', '{initial_material}');"
                );
                let _ = window.eval(&init_js);
                let win_handle = app_handle.clone();
                window.on_window_event(move |ev| handle_window_event(&win_handle, tray_ok, ev));
            }

            // 脱敏 CoreEvent 转发至前端 WebView（零业务裁决；接入取消信号以支持有界退出）。
            let events_app = app_handle.clone();
            let tray_for_events = Arc::clone(&tray_slot_setup);
            let (events_cancel_tx, mut events_cancel_rx) = tokio::sync::watch::channel(false);
            let events_handle = rt_handle.spawn(async move {
                loop {
                    let next_event = tokio::select! {
                        biased;
                        changed = events_cancel_rx.changed() => {
                            if changed.is_err() || *events_cancel_rx.borrow() {
                                break;
                            }
                            continue;
                        }
                        event = core_events.recv() => event,
                    };
                    let Some(event) = next_event else {
                        break;
                    };
                    match &event {
                        CoreEvent::WebPortalPinLocked {
                            locked_until_ms: until,
                        } => {
                            *event_lock_state.lock().await = Some(*until);
                        }
                        CoreEvent::WebPortalPinUnlocked | CoreEvent::WebPortalStopped => {
                            *event_lock_state.lock().await = None;
                        }
                        CoreEvent::TransferOffered {
                            session_id,
                            device_name,
                            total_files,
                            ..
                        } => {
                            let count = notifications_events
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .on_offer(session_id.clone());
                            sync_tray_pending(&tray_for_events, count);
                            if is_main_window_hidden(&events_app) {
                                let privacy = core_for_events.notification_privacy();
                                let (title, body) = format_notification(
                                    privacy,
                                    NotificationKind::TransferOffer {
                                        device_name,
                                        total_files: *total_files,
                                    },
                                );
                                send_desktop_notification(&events_app, title, body);
                            }
                        }
                        CoreEvent::TransferFinished { session_id, .. }
                        | CoreEvent::TransferInterrupted { session_id, .. } => {
                            let count = notifications_events
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .on_offer_resolved(session_id);
                            sync_tray_pending(&tray_for_events, count);
                        }
                        CoreEvent::ChatReceived { .. } if is_main_window_hidden(&events_app) => {
                            let (unread_count, total_count) = notifications_events
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .on_chat_hidden();
                            sync_tray_pending(&tray_for_events, total_count);
                            let privacy = core_for_events.notification_privacy();
                            let (title, body) = format_notification(
                                privacy,
                                NotificationKind::ChatMessage { unread_count },
                            );
                            send_desktop_notification(&events_app, title, body);
                        }
                        _ => {}
                    }
                    let _ = events_app.emit("core-event", &event);
                }
            });
            *event_forward_setup
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) =
                Some((events_cancel_tx, events_handle));

            // SIGINT / SIGTERM 有界四阶段停机。
            #[cfg(unix)]
            {
                let sig_app = app_handle.clone();
                rt_handle.spawn(async move {
                    let ctrl_c = tokio::signal::ctrl_c();
                    let mut sigterm = match tokio::signal::unix::signal(
                        tokio::signal::unix::SignalKind::terminate(),
                    ) {
                        Ok(s) => s,
                        Err(_) => {
                            let _ = ctrl_c.await;
                            initiate_graceful_shutdown(&sig_app, 0);
                            return;
                        }
                    };
                    tokio::select! {
                        _ = ctrl_c => {},
                        _ = sigterm.recv() => {},
                    }
                    initiate_graceful_shutdown(&sig_app, 0);
                });
            }

            Ok(())
        })
        .build(context);

    let app = match app_build {
        Ok(app) => app,
        Err(err) => {
            tracing::error!(target: "gridyard_desktop", error = %err, "failed to build Tauri app");
            rt.block_on(core_handle_shutdown(runtime_task, &core_for_signals));
            return ExitCode::FAILURE;
        }
    };

    app.run(|app_handle, event| {
        if let RunEvent::ExitRequested { api, .. } = event {
            if let Some(st) = app_handle.try_state::<AppState>() {
                if !st.shutdown_started.load(Ordering::SeqCst) {
                    api.prevent_exit();
                    initiate_graceful_shutdown(app_handle, 0);
                }
            }
        }
    });

    ExitCode::SUCCESS
}

async fn core_handle_shutdown(slot: CoreRuntimeSlot, core: &gridyard_core::CoreHandle) {
    let deadline = Instant::now() + SHUTDOWN_TIMEOUT;
    let remaining = deadline.saturating_duration_since(Instant::now());
    if tokio::time::timeout(remaining, core.command(CoreCommand::Shutdown))
        .await
        .is_err()
    {
        tracing::error!(target: "gridyard_desktop", "core shutdown command exceeded its deadline");
    }
    let Some(mut handle) = slot.lock().await.take() else {
        return;
    };
    let remaining = deadline.saturating_duration_since(Instant::now());
    if tokio::time::timeout(remaining, &mut handle).await.is_err() {
        handle.abort();
        let _ = handle.await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tracing::{span, Event, Level, Metadata, Subscriber};

    use super::{
        format_event_line, format_notification, is_allowed_desktop_navigation, sensitive_field,
        truncate_log_line, EventVisitor, NotificationKind, StderrSubscriber, MAX_LOG_LINE_BYTES,
    };
    use gridyard_storage::NotificationPrivacy;

    struct CaptureVisitor(Arc<Mutex<Vec<String>>>);

    impl Subscriber for CaptureVisitor {
        fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _span: &span::Attributes<'_>) -> span::Id {
            span::Id::from_u64(1)
        }

        fn record(&self, _span: &span::Id, _values: &span::Record<'_>) {}

        fn record_follows_from(&self, _span: &span::Id, _follows: &span::Id) {}

        fn event(&self, event: &Event<'_>) {
            let mut visitor = EventVisitor(String::new());
            event.record(&mut visitor);
            let line = format_event_line(
                *event.metadata().level(),
                event.metadata().target(),
                &visitor.0,
            );
            self.0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(line);
        }

        fn enter(&self, _span: &span::Id) {}
        fn exit(&self, _span: &span::Id) {}
    }

    type EnabledRecord = (&'static str, Level, bool);

    struct CaptureEnabled(Arc<Mutex<Vec<EnabledRecord>>>);

    impl Subscriber for CaptureEnabled {
        fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _span: &span::Attributes<'_>) -> span::Id {
            span::Id::from_u64(1)
        }

        fn record(&self, _span: &span::Id, _values: &span::Record<'_>) {}

        fn record_follows_from(&self, _span: &span::Id, _follows: &span::Id) {}

        fn event(&self, event: &Event<'_>) {
            let meta = event.metadata();
            let enabled = StderrSubscriber.enabled(meta);
            self.0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push((meta.target(), *meta.level(), enabled));
        }

        fn enter(&self, _span: &span::Id) {}
        fn exit(&self, _span: &span::Id) {}
    }

    #[test]
    fn navigation_whitelist_allows_only_local_tauri_origins() {
        for allowed in ["tauri://localhost/", "tauri://localhost/index.html"] {
            let parsed = tauri::Url::parse(allowed).ok();
            assert!(
                parsed.as_ref().is_some_and(is_allowed_desktop_navigation),
                "expected allowed: {allowed}"
            );
        }
        #[cfg(any(target_os = "windows", target_os = "android"))]
        for allowed in [
            "http://tauri.localhost/",
            "https://tauri.localhost/settings",
        ] {
            let parsed = tauri::Url::parse(allowed).ok();
            assert!(
                parsed.as_ref().is_some_and(is_allowed_desktop_navigation),
                "expected allowed: {allowed}"
            );
        }
        #[cfg(not(any(target_os = "windows", target_os = "android")))]
        for blocked in [
            "http://tauri.localhost/",
            "https://tauri.localhost/settings",
        ] {
            let parsed = tauri::Url::parse(blocked).ok();
            assert!(
                !parsed.as_ref().is_some_and(is_allowed_desktop_navigation),
                "expected blocked on Linux: {blocked}"
            );
        }
        for blocked in [
            "tauri://localhost:8443/",
            "tauri://user:pass@localhost/",
            "tauri:opaque",
            "tauri:///path",
            "http://tauri.localhost:8443/",
            "https://user:pass@tauri.localhost/",
            "https://example.com/",
            "http://127.0.0.1:8443/",
            "https://tauri.localhost.evil.example/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "about:blank",
        ] {
            let parsed = tauri::Url::parse(blocked).ok();
            assert!(
                !parsed.as_ref().is_some_and(is_allowed_desktop_navigation),
                "expected blocked: {blocked}"
            );
        }
    }

    #[test]
    fn sensitive_field_matches_secrets_without_false_positives() {
        for secret in [
            "pin",
            "PIN",
            "portal_pin",
            "compat_pin",
            "pin_code",
            "pin-code",
            "portal-pin",
            "token",
            "session_token",
            "ticket",
            "sig",
            "signature",
            "auth",
            "authorization",
            "Sec-WebSocket-Protocol",
            "sec_websocket_protocol",
            "secret",
            "private_key",
            "password",
            "mac",
            "cookie",
        ] {
            assert!(sensitive_field(secret), "expected sensitive: {secret}");
        }
        for safe in [
            "pinned_fingerprint",
            "pinned",
            "spinning",
            "code",
            "error",
            "scheme",
            "host",
            "elapsed_ms",
        ] {
            assert!(!sensitive_field(safe), "expected non-sensitive: {safe}");
        }
    }

    #[test]
    fn event_visitor_redacts_sensitive_fields_and_values() {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let subscriber = CaptureVisitor(Arc::clone(&lines));
        let dbg_tok = "dbg-secret-tok";
        let auth_hdr = "Authorization: Basic dXNlcjpwYXNz";
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(
                target: "gridyard_desktop",
                pin = 123_456_u32,
                portal_pin = "654321",
                portalPin = "999888",
                token = "tok-str-secret",
                session_token = ?dbg_tok,
                ticket = "tkt-secret",
                sig = "sig-secret",
                auth = "auth-secret",
                sec_websocket_protocol = "ws-proto-secret",
                cookie = "sid=secret",
                hdr_str = "Sec-WebSocket-Protocol: subproto-secret",
                msg_str = "Bearer bearer-secret-123",
                hdr_dbg = %auth_hdr,
                ws_tok = "gridyard-portal-token.v1.wstok9999",
                home_msg = "/home/alice/secret.txt",
                injected = "ok\nERROR:gridyard_desktop forged=1",
                code = "OK",
                scheme = "https",
                pinned_fingerprint = "abcd1234",
                "portal started"
            );
        });
        let captured = lines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        assert_eq!(captured.len(), 1);
        let line = &captured[0];
        assert!(line.starts_with("WARN:gridyard_desktop "));
        assert!(line.ends_with('\n'));
        assert_eq!(line.matches('\n').count(), 1);
        for expected in [
            "pin=[REDACTED]",
            "portal_pin=[REDACTED]",
            "portalPin=[REDACTED]",
            "token=[REDACTED]",
            "session_token=[REDACTED]",
            "ticket=[REDACTED]",
            "sig=[REDACTED]",
            "auth=[REDACTED]",
            "sec_websocket_protocol=[REDACTED]",
            "cookie=[REDACTED]",
            "hdr_str=[REDACTED]",
            "msg_str=[REDACTED]",
            "hdr_dbg=[REDACTED]",
            "injected=ok\\nERROR:gridyard_desktop forged=1",
            "code=OK",
            "scheme=https",
            "pinned_fingerprint=abcd1234",
            "message=portal started",
        ] {
            assert!(line.contains(expected), "missing {expected:?} in {line:?}");
        }
        for leaked in [
            "123456",
            "654321",
            "999888",
            "tok-str-secret",
            "dbg-secret-tok",
            "tkt-secret",
            "sig-secret",
            "auth-secret",
            "ws-proto-secret",
            "sid=secret",
            "subproto-secret",
            "bearer-secret-123",
            "dXNlcjpwYXNz",
            "wstok9999",
            "/home/alice",
        ] {
            assert!(!line.contains(leaked), "leaked {leaked:?} in {line:?}");
        }
    }

    #[test]
    fn truncate_log_line_preserves_utf8_boundaries_and_newline() {
        assert_eq!(truncate_log_line("INFO:ok".to_owned()), "INFO:ok\n");
        assert_eq!(truncate_log_line("INFO:ok\n".to_owned()), "INFO:ok\n");

        let exact = format!("{}\n", "a".repeat(MAX_LOG_LINE_BYTES - 1));
        assert_eq!(exact.len(), MAX_LOG_LINE_BYTES);
        assert_eq!(truncate_log_line(exact.clone()), exact);

        let long_ascii = "x".repeat(MAX_LOG_LINE_BYTES + 200);
        let cut_ascii = truncate_log_line(long_ascii);
        assert_eq!(cut_ascii.len(), MAX_LOG_LINE_BYTES);
        assert!(cut_ascii.ends_with('\n'));

        for prefix_len in 0..4 {
            let zh = format!("{}{}", "a".repeat(prefix_len), "中".repeat(900));
            let cut_zh = truncate_log_line(zh);
            assert!(cut_zh.len() <= MAX_LOG_LINE_BYTES);
            assert!(cut_zh.len() >= MAX_LOG_LINE_BYTES - 3);
            assert!(cut_zh.ends_with('\n'));

            let emoji = format!("{}{}", "b".repeat(prefix_len), "🚀".repeat(700));
            let cut_emoji = truncate_log_line(emoji);
            assert!(cut_emoji.len() <= MAX_LOG_LINE_BYTES);
            assert!(cut_emoji.len() >= MAX_LOG_LINE_BYTES - 4);
            assert!(cut_emoji.ends_with('\n'));
        }
    }

    #[test]
    fn stderr_subscriber_filters_by_level_and_target() {
        let records = Arc::new(Mutex::new(Vec::new()));
        let subscriber = CaptureEnabled(Arc::clone(&records));
        tracing::subscriber::with_default(subscriber, || {
            tracing::event!(target: "gridyard_desktop", Level::TRACE, "t");
            tracing::event!(target: "gridyard_desktop", Level::DEBUG, "d");
            tracing::event!(target: "gridyard_desktop", Level::INFO, "i");
            tracing::event!(target: "gridyard_desktop", Level::WARN, "w");
            tracing::event!(target: "gridyard_desktop", Level::ERROR, "e");
            tracing::event!(target: "gridyard_core", Level::INFO, "ci");
            tracing::event!(target: "hyper", Level::TRACE, "ht");
            tracing::event!(target: "hyper", Level::DEBUG, "hd");
            tracing::event!(target: "hyper", Level::INFO, "hi");
            tracing::event!(target: "hyper", Level::WARN, "hw");
            tracing::event!(target: "hyper", Level::ERROR, "he");
        });
        let got = records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        assert_eq!(
            got,
            vec![
                ("gridyard_desktop", Level::TRACE, false),
                ("gridyard_desktop", Level::DEBUG, false),
                ("gridyard_desktop", Level::INFO, true),
                ("gridyard_desktop", Level::WARN, true),
                ("gridyard_desktop", Level::ERROR, true),
                ("gridyard_core", Level::INFO, true),
                ("hyper", Level::TRACE, false),
                ("hyper", Level::DEBUG, false),
                ("hyper", Level::INFO, false),
                ("hyper", Level::WARN, true),
                ("hyper", Level::ERROR, true),
            ]
        );
    }

    #[test]
    fn notification_formatting_respects_privacy_matrix_and_zero_leaks() {
        let (title_h, body_h) = format_notification(
            NotificationPrivacy::HideContent,
            NotificationKind::TransferOffer {
                device_name: "Alice-Laptop",
                total_files: 3,
            },
        );
        assert_eq!(title_h, "GridYard");
        assert_eq!(body_h, "收到文件传输请求");
        assert!(!body_h.contains("Alice"));
        assert!(!body_h.contains('3'));
        assert!(!body_h.contains("安全"));

        let (title_s, body_s) = format_notification(
            NotificationPrivacy::ShowSenderAndCount,
            NotificationKind::TransferOffer {
                device_name: "Alice-Laptop\nPIN=123456",
                total_files: 3,
            },
        );
        assert_eq!(title_s, "GridYard");
        assert!(body_s.contains("Alice-Laptop"));
        assert!(body_s.contains("3 个文件"));
        assert!(!body_s.contains('\n'));
        assert!(!body_s.contains("123456"));
        assert!(!body_s.contains("安全"));

        let (_, chat_h) = format_notification(
            NotificationPrivacy::HideContent,
            NotificationKind::ChatMessage { unread_count: 5 },
        );
        assert_eq!(chat_h, "收到新消息");
        assert!(!chat_h.contains('5'));

        let (_, chat_s) = format_notification(
            NotificationPrivacy::ShowSenderAndCount,
            NotificationKind::ChatMessage { unread_count: 5 },
        );
        assert_eq!(chat_s, "收到 5 条新消息");
        assert!(!chat_s.contains("安全"));
    }
}
