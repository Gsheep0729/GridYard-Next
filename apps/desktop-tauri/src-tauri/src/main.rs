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

use std::process::ExitCode;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

use gridyard_core::{CoreCommand, CoreConfig, CoreRuntime, WebPortalSettings};
use gridyard_net::config::ListenConfig;
use gridyard_proto::error_code::ErrorCode;
use tauri::{AppHandle, DragDropEvent, Emitter, Manager, RunEvent, WindowEvent};
use tokio::sync::Mutex;

use crate::host::{
    default_material, detect_lan_addrs, is_dmabuf_disabled, resolve_app_data_dir,
    resolve_device_name, resolve_receive_dir,
};
use crate::ipc::{AppState, CoreRuntimeSlot};
use crate::single_instance::{notify_existing_instance, ActivateListener};
use crate::tray::{setup_tray, show_main_window};

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(6);
const HELPER_JOIN_TIMEOUT: Duration = Duration::from_secs(1);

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

    let dmabuf_disabled = is_dmabuf_disabled();
    let initial_material = default_material(dmabuf_disabled);
    let app_data_dir = resolve_app_data_dir();
    let receive_dir = resolve_receive_dir(&app_data_dir);
    let device_name = resolve_device_name();
    let lan_addrs = detect_lan_addrs();
    if lan_addrs.iter().all(std::net::IpAddr::is_loopback) {
        tracing::warn!(
            target: "gridyard_desktop",
            "no non-loopback LAN address detected; web portal is loopback-only unless GY_LAN_ADDRS is set"
        );
    }

    let portal_port: u16 = std::env::var("GY_PORTAL_PORT")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .filter(|p| *p >= 1024)
        .unwrap_or(8443);
    let listen_port: u16 = std::env::var("GY_LISTEN_PORT")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(0);
    let disable_portal = std::env::var("GY_DISABLE_PORTAL")
        .ok()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));

    let _ = std::fs::create_dir_all(&receive_dir);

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
        device_name: device_name.clone(),
        listen: ListenConfig {
            preferred_port: listen_port,
        },
        disco_bind: None,
        announced_addrs: lan_addrs,
        relay_host_enabled: false,
        params: Default::default(),
        receive_dir: Some(receive_dir.clone()),
        auto_accept_incoming: false,
        web_portal: if disable_portal {
            None
        } else {
            Some(WebPortalSettings {
                port: portal_port,
                host_local_name: None,
            })
        },
        outbound_tap: None,
    };

    let started = rt.block_on(CoreRuntime::start(core_config));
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

    let portal_handle = runtime.portal_handle();
    let locked_until_ms = Arc::new(Mutex::new(None::<u64>));
    let event_lock_state = Arc::clone(&locked_until_ms);

    let runtime_task = Arc::new(Mutex::new(Some(
        rt.spawn(async move { runtime.run().await }),
    )));

    let rt_handle = rt.handle().clone();
    let activate_slot = Arc::new(std::sync::Mutex::new(None::<ActivateListener>));
    let activate_slot_setup = Arc::clone(&activate_slot);
    let event_forward_slot: crate::ipc::EventForwardSlot = Arc::new(std::sync::Mutex::new(None));
    let event_forward_setup = Arc::clone(&event_forward_slot);
    let core_for_signals = core_handle.clone();
    let app_data_for_setup = app_data_dir.clone();

    let state = AppState {
        core: core_handle,
        portal: portal_handle,
        rt_handle: rt_handle.clone(),
        runtime_task: Arc::clone(&runtime_task),
        event_forward_task: Arc::clone(&event_forward_slot),
        activate_listener: Arc::clone(&activate_slot),
        locked_until_ms,
        tray_available: Arc::new(AtomicBool::new(false)),
        shutdown_started: Arc::new(AtomicBool::new(false)),
        dmabuf_disabled,
        default_material: initial_material,
        receive_dir: receive_dir.to_string_lossy().into_owned(),
        device_name,
    };

    let context = tauri::generate_context!();
    let app_build = tauri::Builder::default()
        .plugin(navigation_guard_plugin())
        .manage(state)
        .on_webview_event(|_, _| {})
        .invoke_handler(tauri::generate_handler![
            ipc::core_command,
            ipc::host_env,
            ipc::portal_snapshot,
            ipc::export_backup_summary,
            ipc::pick_files,
            ipc::pick_directory,
        ])
        .setup(move |app| {
            let app_handle = app.handle().clone();
            let tray_ok = setup_tray(&app_handle, |handle| {
                initiate_graceful_shutdown(handle, 0);
            });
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
                        gridyard_core::CoreEvent::WebPortalPinLocked {
                            locked_until_ms: until,
                        } => {
                            *event_lock_state.lock().await = Some(*until);
                        }
                        gridyard_core::CoreEvent::WebPortalPinUnlocked => {
                            *event_lock_state.lock().await = None;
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
    use super::is_allowed_desktop_navigation;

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
}
