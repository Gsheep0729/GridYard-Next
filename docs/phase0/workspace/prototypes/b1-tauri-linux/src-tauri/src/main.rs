// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]

use serde::Serialize;
use std::process::Command;
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, DragDropEvent, Emitter, Manager, State, WindowEvent};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct HostStatus {
    dbus_available: bool,
    tray_available: bool,
    message: String,
}

#[derive(Clone, Debug, Serialize)]
struct NativeFileDrop {
    paths: Vec<String>,
    count: usize,
}

#[derive(Clone, Debug, Serialize)]
struct MessageSubmitted {
    message: String,
}

fn show_main_window(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        eprintln!("P0-B1 tray action could not find main window");
        return;
    };
    if let Err(error) = window.show() {
        eprintln!("P0-B1 tray show failed: {error}");
    }
    if let Err(error) = window.unminimize() {
        eprintln!("P0-B1 tray unminimize failed: {error}");
    }
    if let Err(error) = window.set_focus() {
        eprintln!("P0-B1 tray focus failed: {error}");
    }
}

fn session_dbus_available() -> bool {
    std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some()
}

fn status_notifier_watcher_available() -> bool {
    if !session_dbus_available() {
        return false;
    }
    let result = Command::new("dbus-send")
        .args([
            "--session",
            "--dest=org.freedesktop.DBus",
            "--type=method_call",
            "--print-reply",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus.NameHasOwner",
            "string:org.kde.StatusNotifierWatcher",
        ])
        .output();
    match result {
        Ok(output) => output.status.success() && String::from_utf8_lossy(&output.stdout).contains("boolean true"),
        Err(error) => {
            eprintln!("P0-B1 status notifier watcher probe failed: {error}");
            false
        }
    }
}

fn setup_tray(app: &mut tauri::App) -> Result<(), String> {
    let show_item = MenuItemBuilder::with_id("show", "显示窗口").build(app).map_err(|error| error.to_string())?;
    let quit_item = MenuItemBuilder::with_id("quit", "退出").build(app).map_err(|error| error.to_string())?;
    let menu = MenuBuilder::new(app)
        .items(&[&show_item, &quit_item])
        .build()
        .map_err(|error| error.to_string())?;
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/icon.png"))
        .map_err(|error| error.to_string())?;

    let builder = TrayIconBuilder::new()
        .icon(icon)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip("GridYard P0-B1/B2/B3 Probe");
    #[cfg(target_os = "macos")]
    let builder = builder.icon_as_template(true);
    builder
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main_window(app),
            "quit" => app.exit(0),
            _ => eprintln!("P0-B1 unknown tray menu event: {}", event.id.as_ref()),
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(&tray.app_handle());
            }
        })
        .build(app)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn emit_status(app: &AppHandle, status: HostStatus) {
    if let Err(error) = app.emit("host-status", status) {
        eprintln!("P0-B1 host status emit failed: {error}");
    }
}

fn handle_window_event(app: &AppHandle, tray_available: bool, event: &WindowEvent) {
    match event {
        WindowEvent::CloseRequested { api, .. } if tray_available => {
            api.prevent_close();
            if let Some(window) = app.get_webview_window("main") {
                if let Err(error) = window.hide() {
                    eprintln!("P0-B1 close-to-tray hide failed: {error}");
                }
            }
            if let Some(status) = app.try_state::<HostStatus>() {
                emit_status(app, HostStatus {
                    dbus_available: status.dbus_available,
                    tray_available: status.tray_available,
                    message: "窗口已隐藏，进程继续保活；使用托盘左键唤回或右键退出。".to_owned(),
                });
            }
        }
        WindowEvent::CloseRequested { .. } => {
            eprintln!("P0-B1 no usable tray; allowing normal window exit");
        }
        WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
            let paths = paths
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect::<Vec<String>>();
            let payload = NativeFileDrop {
                count: paths.len(),
                paths,
            };
            if let Err(error) = app.emit("native-file-drop", payload) {
                eprintln!("P0-B1 native file drop emit failed: {error}");
            }
        }
        WindowEvent::DragDrop(DragDropEvent::Enter { paths, .. }) => {
            eprintln!("P0-B1 native drag enter: {} path(s)", paths.len());
        }
        WindowEvent::DragDrop(DragDropEvent::Leave) => {
            eprintln!("P0-B1 native drag leave");
        }
        WindowEvent::DragDrop(DragDropEvent::Over { .. }) => {}
        _ => {}
    }
}

#[tauri::command]
fn get_host_status(state: State<'_, HostStatus>) -> HostStatus {
    state.inner().clone()
}

#[tauri::command]
fn submit_message(app: AppHandle, message: String) -> Result<(), String> {
    if message.trim().is_empty() {
        return Err("message must not be empty".to_owned());
    }
    app.emit("message-submitted", MessageSubmitted { message })
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn record_ui_log(event: String, detail: String) -> Result<(), String> {
    eprintln!("P0-B1 UI log {event}: {detail}");
    Ok(())
}

fn main() {
    let context = tauri::generate_context!();
    let result = tauri::Builder::default()
        .setup(|app| {
            let dbus_available = if cfg!(target_os = "linux") { session_dbus_available() } else { true };
            let watcher_available = if cfg!(target_os = "linux") { status_notifier_watcher_available() } else { true };
            let (tray_available, tray_message) = if cfg!(target_os = "linux") && !dbus_available {
                eprintln!("P0-B1 DBUS_SESSION_BUS_ADDRESS is missing; tray disabled");
                (false, "未发现会话 DBus，托盘已禁用；关闭窗口将退出。".to_owned())
            } else if cfg!(target_os = "linux") && !watcher_available {
                eprintln!("P0-B1 StatusNotifierWatcher is unavailable; tray disabled");
                (false, "未发现托盘 watcher，托盘已禁用；关闭窗口将退出。".to_owned())
            } else {
                match setup_tray(app) {
                    Ok(()) => (true, "托盘已启用；左键唤回，右键显示菜单。".to_owned()),
                    Err(error) => {
                        eprintln!("P0-B1 tray unavailable: {error}");
                        (false, format!("托盘初始化失败，窗口仍可使用，关闭窗口将退出：{error}"))
                    }
                }
            };

            let status = HostStatus {
                dbus_available,
                tray_available,
                message: tray_message,
            };
            app.manage(status.clone());
            emit_status(app.handle(), status);

            if let Some(window) = app.get_webview_window("main") {
                let app_handle = app.handle().clone();
                window.on_window_event(move |event| handle_window_event(&app_handle, tray_available, event));
            } else {
                eprintln!("P0-B1 main window is missing; close and drag handlers are unavailable");
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![get_host_status, submit_message, record_ui_log])
        .run(context);

    if let Err(error) = result {
        eprintln!("P0-B1 Tauri runtime failed: {error}");
        std::process::exit(1);
    }
}
