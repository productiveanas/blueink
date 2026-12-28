#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod clipboard_watcher;

use blueink_daemon::{start_daemon_with_config, validate_handoff_url, DaemonHandle, DaemonStartConfig};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use clipboard_watcher::{spawn_clipboard_watcher, ClipboardAutoSyncState};
use serde::Serialize;
use std::sync::Mutex;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::sync::atomic::Ordering;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::thread;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::time::Duration;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, State};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri::{Emitter, WindowEvent};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri_plugin_autostart::{MacosLauncher, ManagerExt as AutostartExt};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri_plugin_dialog::DialogExt;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri_plugin_notification::NotificationExt;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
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
    is_android: bool,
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
        is_desktop: !cfg!(any(target_os = "android", target_os = "ios")),
        is_android: cfg!(target_os = "android"),
    }
}

#[tauri::command]
async fn pick_folder(app: AppHandle) -> Option<String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        app.dialog().file().pick_folder(move |folder| {
            let path = folder.map(|f| {
                f.clone()
                    .into_path()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|_| f.to_string())
            });
            let _ = tx.send(path);
        });
        rx.recv().ok().flatten()
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = app;
        None
    }
}

#[tauri::command]
async fn pick_files(app: AppHandle) -> Vec<String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        app.dialog().file().pick_files(move |files| {
            let paths = files
                .map(|list| {
                    list.into_iter()
                        .map(|f| {
                            f.clone()
                                .into_path()
                                .map(|p| p.to_string_lossy().to_string())
                                .unwrap_or_else(|_| f.to_string())
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let _ = tx.send(paths);
        });
        rx.recv().ok().unwrap_or_default()
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = app;
        Vec::new()
    }
}

#[tauri::command]
fn open_handoff_url(url: String) -> Result<(), String> {
    let safe_url = validate_handoff_url(&url)?;
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("rundll32.exe")
            .creation_flags(0x0800_0000)
            .args(["url.dll,FileProtocolHandler", &safe_url])
            .spawn()
            .map_err(|e| format!("Failed to open browser: {}", e))?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&safe_url)
            .spawn()
            .map_err(|e| format!("Failed to open browser: {}", e))?;
        return Ok(());
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android"), not(target_os = "ios")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&safe_url)
            .spawn()
            .map_err(|e| format!("Failed to open browser: {}", e))?;
        return Ok(());
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = safe_url;
        Err("Use the native mobile browser handoff bridge.".into())
    }
}

#[tauri::command]
fn take_pending_send_paths(pending: State<'_, PendingSendPaths>) -> Vec<String> {
    let mut q = pending.0.lock().unwrap();
    let out = q.clone();
    q.clear();
    out
}

#[tauri::command]
fn get_autostart(app: AppHandle) -> bool {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        return app.autolaunch().is_enabled().unwrap_or(false);
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = app;
        false
    }
}

#[tauri::command]
fn set_autostart(app: AppHandle, enabled: bool) -> bool {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let res = if enabled {
            app.autolaunch().enable()
        } else {
            app.autolaunch().disable()
        };
        let _ = res;
        return app.autolaunch().is_enabled().unwrap_or(false);
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = (app, enabled);
        false
    }
}

#[tauri::command]
async fn check_update(app: AppHandle) -> UpdateInfo {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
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
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = app;
        UpdateInfo {
            available: false,
            version: None,
            notes: None,
            error: Some("Install updates from GitHub Releases on mobile.".into()),
        }
    }
}

#[tauri::command]
async fn install_update(app: AppHandle) -> Result<(), String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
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
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = app;
        Err("Install updates from GitHub Releases on mobile.".into())
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[tauri::command]
fn get_clipboard_autosync(sync: State<'_, ClipboardAutoSyncState>) -> serde_json::Value {
    serde_json::json!({
        "enabled": sync.enabled.load(Ordering::Relaxed),
        "paused": sync.paused.load(Ordering::Relaxed),
    })
}

#[cfg(any(target_os = "android", target_os = "ios"))]
#[tauri::command]
fn get_clipboard_autosync() -> serde_json::Value {
    serde_json::json!({ "enabled": false, "paused": false })
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[tauri::command]
fn set_clipboard_autosync(
    enabled: bool,
    sync: State<'_, ClipboardAutoSyncState>,
    daemon: State<'_, AppDaemon>,
) -> serde_json::Value {
    if enabled {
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

#[cfg(any(target_os = "android", target_os = "ios"))]
#[tauri::command]
fn set_clipboard_autosync(enabled: bool) -> serde_json::Value {
    let _ = enabled;
    serde_json::json!({ "enabled": false, "paused": false })
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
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

#[cfg(any(target_os = "android", target_os = "ios"))]
#[tauri::command]
fn set_clipboard_autosync_paused(paused: bool) -> serde_json::Value {
    let _ = paused;
    serde_json::json!({ "enabled": false, "paused": false })
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

fn normalize_send_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.len() > 3 && (trimmed.ends_with('\\') || trimmed.ends_with('/')) {
        trimmed.trim_end_matches(['\\', '/']).to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn extract_send_paths(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        if args[i] == "--send" {
            if let Some(next) = args.get(i + 1) {
                let p = normalize_send_path(next);
                if !p.is_empty() && std::path::Path::new(&p).exists() {
                    out.push(p);
                }
                i += 2;
                continue;
            }
        } else if let Some(rest) = args[i].strip_prefix("--send=") {
            let p = normalize_send_path(rest);
            if !p.is_empty() && std::path::Path::new(&p).exists() {
                out.push(p);
            }
        }
        i += 1;
    }
    out
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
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

/// Silently ensures "Send with BlueInk" in Windows Explorer right-click menu (HKCU — zero UAC)
/// points to the active executable (`blueink-desktop.exe`), fixing stale `.msi` auto-updates.
#[cfg(target_os = "windows")]
fn ensure_windows_context_menu() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Ok(exe_path) = std::env::current_exe() else {
        return;
    };
    let exe = exe_path.to_string_lossy();
    let cmd_val = format!("\"{}\" --send \"%1\"", exe);
    let icon_val = format!("{},0", exe);
    for key in [
        r"HKCU\Software\Classes\*\shell\BlueInkSend",
        r"HKCU\Software\Classes\Directory\shell\BlueInkSend",
    ] {
        let _ = std::process::Command::new("reg")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["add", key, "/ve", "/d", "Send with BlueInk", "/f"])
            .status();
        let _ = std::process::Command::new("reg")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["add", key, "/v", "Icon", "/d", &icon_val, "/f"])
            .status();
        let cmd_key = format!(r"{}\command", key);
        let _ = std::process::Command::new("reg")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["add", &cmd_key, "/ve", "/d", &cmd_val, "/f"])
            .status();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        #[cfg(target_os = "windows")]
        ensure_windows_context_menu();

        let launch_args: Vec<String> = std::env::args().collect();
        let start_minimized = launch_args.iter().any(|a| a == "--minimized");
        let initial_send_paths = extract_send_paths(&launch_args);

        let handle = start_daemon_with_config(DaemonStartConfig::default())
            .expect("Failed to start BlueInk engine");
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
                open_handoff_url,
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
                let pause_i =
                    MenuItem::with_id(app, "pause", "Pause / Resume Sharing", true, None::<&str>)?;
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
            .on_window_event(|window, event| match event {
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    let _ = window.hide();
                }
                WindowEvent::DragDrop(dd) => match dd {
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
                },
                _ => {}
            })
            .run(tauri::generate_context!())
            .expect("Error running BlueInk desktop application");
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        tauri::Builder::default()
            .plugin(tauri_plugin_dialog::init())
            .plugin(tauri_plugin_notification::init())
            .manage(PendingSendPaths(Mutex::new(Vec::new())))
            .invoke_handler(tauri::generate_handler![
                get_daemon_info,
                pick_folder,
                pick_files,
                open_handoff_url,
                take_pending_send_paths,
                get_autostart,
                set_autostart,
                get_clipboard_autosync,
                set_clipboard_autosync,
                set_clipboard_autosync_paused,
                check_update,
                install_update
            ])
            .setup(|app| {
                let data_dir = app
                    .path()
                    .app_data_dir()
                    .unwrap_or_else(|_| std::path::PathBuf::from("."));
                let state_dir = data_dir.join("state");
                let received_dir = data_dir.join("received");
                let _ = std::fs::create_dir_all(&state_dir);
                let _ = std::fs::create_dir_all(&received_dir);
                let cfg = DaemonStartConfig {
                    preferred_port: Some(4310),
                    enable_tls: false,
                    open_browser: false,
                    state_dir: Some(state_dir),
                    received_dir: Some(received_dir),
                    device_name: Some("Android Phone".into()),
                };
                let handle = start_daemon_with_config(cfg)
                    .expect("Failed to start BlueInk mobile engine");
                let notify_state = handle.state.clone();
                app.manage(AppDaemon(Mutex::new(handle)));
                let app_handle = app.handle().clone();
                std::thread::spawn(move || {
                    use tauri_plugin_notification::NotificationExt;
                    let mut seen_seq = 0u64;
                    loop {
                        std::thread::sleep(std::time::Duration::from_millis(1500));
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
            .run(tauri::generate_context!())
            .expect("Error running BlueInk mobile application");
    }
}
