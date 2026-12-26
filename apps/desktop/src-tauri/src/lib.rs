use blueink_daemon::{start_daemon, DaemonHandle};
use serde::Serialize;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, State, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt as AutostartExt};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_updater::UpdaterExt;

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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateInfo {
    available: bool,
    version: Option<String>,
    notes: Option<String>,
    error: Option<String>,
}

#[tauri::command]
fn get_daemon_info(daemon: State<'_, AppDaemon>) -> DaemonInfo {
    let h = daemon.0.lock().unwrap();
    let (local_url, mdns_url) = {
        let st = h.state.lock().unwrap();
        (
            format!("http://{}:{}/", st.lan_ip, st.port),
            format!(
                "http://{}.local{}/",
                st.local_phrase,
                if st.port == 80 {
                    String::new()
                } else {
                    format!(":{}", st.port)
                }
            ),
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

#[tauri::command]
async fn pick_files(app: AppHandle) -> Vec<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.dialog().file().pick_files(move |files| {
        let paths = files
            .map(|list| list.into_iter().map(|f| f.to_string()).collect::<Vec<_>>())
            .unwrap_or_default();
        let _ = tx.send(paths);
    });
    rx.recv().ok().unwrap_or_default()
}

#[tauri::command]
fn get_autostart(app: AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
fn set_autostart(app: AppHandle, enabled: bool) -> bool {
    let res = if enabled {
        app.autolaunch().enable()
    } else {
        app.autolaunch().disable()
    };
    let _ = res;
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
async fn check_update(app: AppHandle) -> UpdateInfo {
    match app.updater() {
        Ok(updater) => match updater.check().await {
            Ok(Some(update)) => UpdateInfo {
                available: true,
                version: Some(update.version.clone()),
                notes: update.body.clone(),
                error: None,
            },
            Ok(None) => UpdateInfo {
                available: false,
                version: None,
                notes: None,
                error: None,
            },
            Err(e) => UpdateInfo {
                available: false,
                version: None,
                notes: None,
                error: Some(e.to_string()),
            },
        },
        Err(e) => UpdateInfo {
            available: false,
            version: None,
            notes: None,
            error: Some(e.to_string()),
        },
    }
}

#[tauri::command]
async fn install_update(app: AppHandle) -> Result<(), String> {
    let updater = app.updater().map_err(|e| e.to_string())?;
    let Some(update) = updater.check().await.map_err(|e| e.to_string())? else {
        return Err("No update available".into());
    };
    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(|e| e.to_string())?;
    app.restart();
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
    let notify_state = handle.state.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--minimized"]),
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppDaemon(Mutex::new(handle)))
        .invoke_handler(tauri::generate_handler![
            get_daemon_info,
            pick_folder,
            pick_files,
            get_autostart,
            set_autostart,
            check_update,
            install_update
        ])
        .setup(move |app| {
            let open_i = MenuItem::with_id(app, "open", "Open BlueInk", true, None::<&str>)?;
            let pause_i = MenuItem::with_id(app, "pause", "Pause / Resume Sharing", true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(app)?;
            let quit_i = MenuItem::with_id(app, "quit", "Quit BlueInk", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_i, &pause_i, &sep, &quit_i])?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("BlueInk")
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

            // Native OS notification watcher for incoming pairing requests & received files
            let app_handle = app.handle().clone();
            thread::spawn(move || {
                let mut seen_seq = 0u64;
                loop {
                    thread::sleep(Duration::from_millis(1500));
                    let alert = {
                        let st = notify_state.lock().unwrap();
                        if st.notification_seq != seen_seq {
                            seen_seq = st.notification_seq;
                            st.last_notification.clone()
                        } else {
                            None
                        }
                    };
                    if let Some((title, body)) = alert {
                        let _ = app_handle
                            .notification()
                            .builder()
                            .title(title)
                            .body(body)
                            .show();
                    }
                }
            });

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
