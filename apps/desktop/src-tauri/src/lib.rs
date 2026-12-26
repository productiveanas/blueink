mod clipboard_watcher;

use blueink_daemon::{start_daemon, DaemonHandle};
use clipboard_watcher::{spawn_clipboard_watcher, ClipboardAutoSyncState};
use serde::Serialize;
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt as AutostartExt};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_updater::UpdaterExt;

struct AppDaemon(Mutex<DaemonHandle>);
struct PendingSendPaths(Mutex<Vec<String>>);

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

fn extract_send_paths(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        if args[i] == "--send" {
            if let Some(next) = args.get(i + 1) {
                let p = next.trim();
                if !p.is_empty() && std::path::Path::new(p).exists() {
                    out.push(p.to_string());
                }
                i += 2;
                continue;
            }
        } else if let Some(rest) = args[i].strip_prefix("--send=") {
            let p = rest.trim();
            if !p.is_empty() && std::path::Path::new(p).exists() {
                out.push(p.to_string());
            }
        }
        i += 1;
    }
    out
}

fn enqueue_send_paths(app: &AppHandle, paths: Vec<String>) {
    if paths.is_empty() {
        return;
    }
    if let Some(pending) = app.try_state::<PendingSendPaths>() {
        let mut q = pending.0.lock().unwrap();
        for p in paths {
            if !q.contains(&p) {
                q.push(p);
            }
        }
    }
    show_main_window(app);
    let _ = app.emit("blueink://send-files", true);
}

#[tauri::command]
fn take_pending_send_paths(pending: State<'_, PendingSendPaths>) -> Vec<String> {
    let mut q = pending.0.lock().unwrap();
    let out = q.clone();
    q.clear();
    out
}

#[tauri::command]
fn get_clipboard_autosync(sync: State<'_, ClipboardAutoSyncState>) -> serde_json::Value {
    serde_json::json!({
        "enabled": sync.enabled.load(Ordering::Relaxed),
        "paused": sync.paused.load(Ordering::Relaxed),
    })
}

#[tauri::command]
fn set_clipboard_autosync(
    enabled: bool,
    sync: State<'_, ClipboardAutoSyncState>,
    daemon: State<'_, AppDaemon>,
) -> serde_json::Value {
    if enabled {
        // Seed last_hash with current daemon hash so enabling does not echo existing item
        let seed = daemon.0.lock().unwrap().latest_clipboard_hash();
        *sync.last_hash.lock().unwrap() = seed;
        sync.paused.store(false, Ordering::Relaxed);
    }
    sync.enabled.store(enabled, Ordering::Relaxed);
    serde_json::json!({
        "enabled": sync.enabled.load(Ordering::Relaxed),
        "paused": sync.paused.load(Ordering::Relaxed),
    })
}

#[tauri::command]
fn set_clipboard_autosync_paused(
    paused: bool,
    sync: State<'_, ClipboardAutoSyncState>,
) -> serde_json::Value {
    sync.paused.store(paused, Ordering::Relaxed);
    serde_json::json!({
        "enabled": sync.enabled.load(Ordering::Relaxed),
        "paused": sync.paused.load(Ordering::Relaxed),
    })
}

pub fn run() {
    let launch_args: Vec<String> = std::env::args().collect();
    let start_minimized = launch_args.iter().any(|a| a == "--minimized");
    let initial_send_paths = extract_send_paths(&launch_args);

    let handle = start_daemon(None, false, false).expect("Failed to start BlueInk engine");
    let daemon_for_watcher = handle.clone();
    let notify_state = handle.state.clone();
    let clip_sync_state = ClipboardAutoSyncState::default();
    let clip_sync_for_watcher = clip_sync_state.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            let send_paths = extract_send_paths(&args);
            if !send_paths.is_empty() {
                enqueue_send_paths(app, send_paths);
            } else {
                show_main_window(app);
            }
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
        .manage(PendingSendPaths(Mutex::new(initial_send_paths.clone())))
        .manage(clip_sync_state)
        .invoke_handler(tauri::generate_handler![
            get_daemon_info,
            pick_folder,
            pick_files,
            take_pending_send_paths,
            get_autostart,
            set_autostart,
            get_clipboard_autosync,
            set_clipboard_autosync,
            set_clipboard_autosync_paused,
            check_update,
            install_update
        ])
        .setup(move |app| {
            spawn_clipboard_watcher(daemon_for_watcher, clip_sync_for_watcher);
            if start_minimized && initial_send_paths.is_empty() {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.hide();
                }
            } else if !initial_send_paths.is_empty() {
                show_main_window(app.handle());
                let _ = app.handle().emit("blueink://send-files", true);
            }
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
            match event {
                // Minimize cleanly to System Tray when closed so active transfers keep running
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    let _ = window.hide();
                }
                // Native Tauri v2 OS drag-and-drop (delivers real file & folder paths straight to Rust)
                WindowEvent::DragDrop(dd) => {
                    match dd {
                        tauri::DragDropEvent::Enter { paths, .. } => {
                            let path_strs: Vec<String> =
                                paths.iter().map(|p| p.to_string_lossy().to_string()).collect();
                            let _ = window.emit(
                                "blueink://drag-drop",
                                serde_json::json!({ "type": "enter", "paths": path_strs }),
                            );
                        }
                        tauri::DragDropEvent::Over { .. } => {
                            let _ = window.emit(
                                "blueink://drag-drop",
                                serde_json::json!({ "type": "over" }),
                            );
                        }
                        tauri::DragDropEvent::Drop { paths, .. } => {
                            let path_strs: Vec<String> =
                                paths.iter().map(|p| p.to_string_lossy().to_string()).collect();
                            let _ = window.emit(
                                "blueink://drag-drop",
                                serde_json::json!({ "type": "drop", "paths": path_strs }),
                            );
                        }
                        tauri::DragDropEvent::Leave => {
                            let _ = window.emit(
                                "blueink://drag-drop",
                                serde_json::json!({ "type": "leave" }),
                            );
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        })
        .run(tauri::generate_context!())
        .expect("Error running BlueInk desktop application");
}
