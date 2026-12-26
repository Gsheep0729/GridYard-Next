// SPDX-License-Identifier: MIT OR Apache-2.0
//! 系统托盘接线（`StatusNotifierWatcher` / `libappindicator`），无扩展时优雅降级。

#[cfg(target_os = "linux")]
use std::process::Command;

use tauri::{
    menu::{MenuBuilder, MenuItem, MenuItemBuilder},
    tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, Wry,
};

/// 已创建的系统托盘句柄，用于同步待处理计数到 tooltip 与菜单项。
pub struct TrayHandle {
    tray_icon: TrayIcon<Wry>,
    show_item: MenuItem<Wry>,
}

impl TrayHandle {
    /// 刷新托盘 tooltip 与主菜单「显示主窗口」项上的待处理计数（失败静默降级）。
    pub fn update_pending(&self, count: usize) {
        let tooltip = if count > 0 {
            format!("GridYard — {count} 项待处理")
        } else {
            "GridYard".to_owned()
        };
        let label = if count > 0 {
            format!("显示主窗口（{count} 项待处理）")
        } else {
            "显示主窗口".to_owned()
        };
        let _ = self.tray_icon.set_tooltip(Some(tooltip));
        let _ = self.show_item.set_text(label);
    }
}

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

/// 从深色图标提取浅色图形：去除暗底和描边，保留抗锯齿与原始透明度。
#[cfg(any(target_os = "macos", test))]
fn template_rgba(rgba: &[u8]) -> Vec<u8> {
    let mut mask = rgba.to_vec();
    for pixel in mask.as_chunks_mut::<4>().0 {
        let light = pixel[0].min(pixel[1]).min(pixel[2]);
        let coverage = u16::from(light.saturating_sub(80).min(170));
        pixel[3] = (coverage * u16::from(pixel[3]) / 170) as u8;
        pixel[..3].fill(0);
    }
    mask
}

#[test]
fn template_removes_background_and_preserves_glyph_alpha() {
    assert_eq!(
        template_rgba(&[24, 24, 27, 255, 69, 69, 75, 255, 250, 250, 250, 190, 165, 165, 165, 200]),
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 190, 0, 0, 0, 100]
    );
}

/// 尝试创建系统托盘；若宿主不支持或初始化失败则返回 `None`（优雅降级）。
pub fn setup_tray(
    app: &AppHandle,
    on_quit: impl Fn(&AppHandle) + Send + Sync + 'static,
) -> Option<TrayHandle> {
    if !tray_host_available() {
        return None;
    }
    let show_item = MenuItemBuilder::with_id("show", "显示主窗口")
        .build(app)
        .ok()?;
    let quit_item = MenuItemBuilder::with_id("quit", "退出 GridYard")
        .build(app)
        .ok()?;
    let menu = MenuBuilder::new(app)
        .items(&[&show_item, &quit_item])
        .build()
        .ok()?;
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
        #[cfg(target_os = "macos")]
        {
            builder = builder.icon_templated(tauri::image::Image::new_owned(
                template_rgba(icon.rgba()),
                icon.width(),
                icon.height(),
            ));
        }
        #[cfg(not(target_os = "macos"))]
        {
            builder = builder.icon(icon.clone());
        }
    }
    let tray_icon = builder.build(app).ok()?;
    Some(TrayHandle {
        tray_icon,
        show_item,
    })
}
