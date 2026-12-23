// SPDX-License-Identifier: MIT OR Apache-2.0
//! 系统托盘接线（`StatusNotifierWatcher` / `libappindicator`），无扩展时优雅降级。

use std::process::Command;

use tauri::{
    menu::{MenuBuilder, MenuItemBuilder},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager,
};

/// 探测 Linux 桌面会话是否具备 `org.kde.StatusNotifierWatcher` 托盘宿主。
#[must_use]
pub fn tray_host_available() -> bool {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
            return false;
        }
        let Ok(output) = Command::new("dbus-send")
            .args([
                "--session",
                "--print-reply",
                "--dest=org.freedesktop.DBus",
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus.NameHasOwner",
                "string:org.kde.StatusNotifierWatcher",
            ])
            .output()
        else {
            return false;
        };
        if !output.status.success() {
            return false;
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        stdout.contains("boolean true")
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

/// 唤起并聚焦主窗口。
pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// 尝试创建系统托盘；若宿主不支持或初始化失败则返回 `false`（优雅降级）。
pub fn setup_tray(app: &AppHandle, on_quit: impl Fn(&AppHandle) + Send + Sync + 'static) -> bool {
    if !tray_host_available() {
        return false;
    }
    let Ok(show_item) = MenuItemBuilder::with_id("show", "显示主窗口").build(app) else {
        return false;
    };
    let Ok(quit_item) = MenuItemBuilder::with_id("quit", "退出 GridYard").build(app) else {
        return false;
    };
    let Ok(menu) = MenuBuilder::new(app)
        .items(&[&show_item, &quit_item])
        .build()
    else {
        return false;
    };
    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("GridYard")
        .show_menu_on_left_click(false)
        .on_menu_event(move |app_handle, event| match event.id().as_ref() {
            "show" => show_main_window(app_handle),
            "quit" => on_quit(app_handle),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app).is_ok()
}
