#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    Emitter, Manager,
};

#[cfg(windows)]
fn apply_no_activate_style(window: &tauri::WebviewWindow) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TRANSPARENT,
    };

    if let Ok(hwnd) = window.hwnd() {
        let hwnd = hwnd.0 as windows_sys::Win32::Foundation::HWND;
        unsafe {
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let new_style = ex_style
                | (WS_EX_NOACTIVATE as isize)
                | (WS_EX_TOOLWINDOW as isize)
                | (WS_EX_TRANSPARENT as isize);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_style);
        }
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(hud) = app.get_webview_window("hud") {
                let _ = hud.emit(
                    "hud:state",
                    serde_json::json!({
                        "state": "listening",
                        "text": "Crabb is already running"
                    }),
                );
            }
        }))
        .setup(|app| {
            if let Some(hud) = app.get_webview_window("hud") {
                #[cfg(windows)]
                apply_no_activate_style(&hud);
            }

            let status = MenuItem::with_id(app, "status", "Crabb — Ready", false, None::<&str>)?;
            let sep1 = PredefinedMenuItem::separator(app)?;
            let open_dashboard =
                MenuItem::with_id(app, "dashboard", "Open Dashboard...", true, None::<&str>)?;
            let pause = MenuItem::with_id(app, "pause", "Pause Hotkey", true, None::<&str>)?;
            let sep2 = PredefinedMenuItem::separator(app)?;
            let quit = MenuItem::with_id(app, "quit", "Quit Crabb", true, None::<&str>)?;

            let menu = Menu::with_items(
                app,
                &[&status, &sep1, &open_dashboard, &pause, &sep2, &quit],
            )?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("Crabb — Local Dictation")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "quit" => app.exit(0),
                    "pause" => {
                        let _ = app.emit("crabb:toggle-pause", ());
                    }
                    "dashboard" => {
                        let _ = app.emit("crabb:open-dashboard", ());
                    }
                    _ => {}
                });

            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }

            let _tray = tray_builder.build(app)?;

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Crabb");
}
