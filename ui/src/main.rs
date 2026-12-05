//! The Tauri 2 shell.
//!
//! Built with `cargo build -p ui --features desktop`; it needs `libgtk-3-dev` and
//! `libwebkit2gtk-4.1-dev` (plus `libsoup-3.0-dev`), so it is not part of the default workspace
//! build. Everything below is a wrapper: the work is in `ui::bridge` and `ui::single_instance`.
//!
//! The browser side talks to these two commands only (`src/ipc_client.ts`), and both go through
//! the daemon's own socket — the app is just another client (`docs/desktop.md` §5).

use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{Emitter, Manager};
use tauri_plugin_deep_link::DeepLinkExt;
use ui::bridge;
use ui::single_instance::SingleInstance;
use ui::types::DaemonState;

#[tauri::command]
fn daemon_status() -> DaemonState {
    bridge::status()
}

/// `docs/desktop.md` §8: *Start monitoring* — run `agenthoundd` and wait for its socket.
#[tauri::command]
fn start_monitoring() -> DaemonState {
    bridge::start_monitoring()
}

/// §5's methods take arguments (`settings.set`, `sinks.test`, `incident.ack`, …); the window
/// sends them, and this passes them through unchanged (T-147).
#[tauri::command]
fn daemon_request(
    method: String,
    args: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    match args {
        Some(args) => bridge::request_with_args(&method, args),
        None => bridge::request(&method),
    }
    .map_err(|error| error.to_string())
}

fn main() {
    // WebKit's DMA-BUF renderer costs ~26 MB on this stack and put the open window over the
    // `docs/desktop.md` §7 budget (151.7 MB measured, 125.1 MB without it; T-056). Must be set
    // before GTK/WebKit initialise, which is why it is the first line of `main`.
    unsafe {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    // Taken before the webview exists: a duplicate launch exits without a window. The plugin
    // below covers the case where the first shell is already past this point.
    match SingleInstance::acquire(bridge::instance_lock_path()) {
        Ok(Some(_guard)) => {}
        Ok(None) => {
            eprintln!("agenthound: another window is already running");
            std::process::exit(0);
        }
        Err(error) => eprintln!("agenthound: could not take the single-instance lock: {error}"),
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_deep_link::init())
        .setup(|app| {
            // §4: the tray forwards the menu ids and the UI decides what they mean
            // (`ui/src/tray/model.ts`), so the two cannot drift: Open, Snooze, Pause, Cut, Quit.
            let items: Vec<MenuItem<tauri::Wry>> = [
                ("open", "Open"),
                ("snooze", "Snooze 1 h"),
                ("pause", "Pause monitoring"),
                ("cut", "Cut the cord"),
                ("quit", "Quit"),
            ]
            .into_iter()
            .map(|(id, label)| MenuItem::with_id(app, id, label, true, None::<&str>))
            .collect::<tauri::Result<Vec<_>>>()?;
            let refs: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = items
                .iter()
                .map(|item| item as &dyn tauri::menu::IsMenuItem<tauri::Wry>)
                .collect();
            let menu = Menu::with_items(app, &refs)?;
            TrayIconBuilder::with_id("tray")
                .menu(&menu)
                .show_menu_on_left_click(true)
                .on_menu_event(|app, event| {
                    let _ = app.emit("agenthound://tray", event.id.as_ref());
                })
                .build(app)?;

            // `agenthound://` comes from chat messages, not from an HTTP callback (ADR-0006 dec. 7).
            // `OpenUrlEvent` is not an emitter; the event goes out through the app handle.
            let handle = app.handle().clone();
            app.deep_link().on_open_url(move |event| {
                if let Some(url) = event.urls().first() {
                    let _ = handle.emit("agenthound://deep-link", url.as_str());
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            daemon_status,
            daemon_request,
            start_monitoring
        ])
        .run(tauri::generate_context!())
        .expect("agenthound shell failed to start");
}
