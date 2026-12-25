use blueink_daemon::{start_daemon, DaemonHandle};
use serde::Serialize;
use std::sync::Mutex;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, State, WindowEvent};
use tauri_plugin_dialog::DialogExt;

struct AppDaemon(Mutex<DaemonHandle>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DaemonInfo {
    api_base: String,
    local_url: String,
    mdns_url: String,
    port: u16,
    is_desktop: bool,
}

#[tauri::command]
fn get_daemon_info(daemon: State<'_, AppDaemon>) -> DaemonInfo {
    let h = daemon.0.lock().unwrap();
    let (local_url, mdns_url) = {
        let st = h.state.lock().unwrap();
        (
            format!("http://{}:{}/", st.lan_ip, st.port),
            format!("http://{}.local{}/", st.local_phrase, if st.port == 80 { String::new() } else { format!(":{}", st.port) }),
        )
    };
    DaemonInfo {
        api_base: h.local_api_base.clone(),
        local_url,
        mdns_url,
        port: h.port,
        is_desktop: true,
    }
}

#[tauri::command]
async fn pick_folder(app: AppHandle) -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.dialog().file().pick_folder(move |folder| {
        let path = folder.map(|f| f.to_string());
        let _ = tx.send(path);
    });
    rx.recv().ok().flatten()
}

fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

pub fn run() {
    let handle = start_daemon(None, false, false).expect("Failed to start BlueInk engine");

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppDaemon(Mutex::new(handle)))
        .invoke_handler(tauri::generate_handler![get_daemon_info, pick_folder])
        .setup(|app| {
            let open_i = MenuItem::with_id(app, "open", "Open BlueInk", true, None::<&str>)?;
            let pause_i = MenuItem::with_id(app, "pause", "Pause / Resume Sharing", true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(app)?;
            let quit_i = MenuItem::with_id(app, "quit", "Quit BlueInk", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_i, &pause_i, &sep, &quit_i])?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("BlueInk — Local-first personal cloud")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => show_main_window(app),
                    "pause" => {
                        let d = app.state::<AppDaemon>();
                        let h = d.0.lock().unwrap();
                        let cur = h.is_sharing_paused();
                        h.set_sharing_paused(!cur);
                    }
                    "quit" => app.exit(0),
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
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _ = tray_builder.build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            // Minimize cleanly to System Tray when closed so active transfers keep running
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .run(tauri::generate_context!())
        .expect("Error running BlueInk desktop application");
}
