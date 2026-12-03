//! The Tauri 2 shell.
//!
//! Built with `cargo build -p ui --features desktop`; it needs `libgtk-3-dev` and
//! `libwebkit2gtk-4.1-dev` (plus `libsoup-3.0-dev`), so it is not part of the default workspace
//! build. Everything below is a wrapper: the work is in `ui::bridge` and `ui::single_instance`.
//!
//! The browser side talks to these two commands only (`src/ipc_client.ts`), and both go through
//! the daemon's own socket — the app is just another client (`docs/desktop.md` §5).

use tauri::Manager;
use ui::bridge;
use ui::single_instance::SingleInstance;
use ui::types::DaemonState;

#[tauri::command]
fn daemon_status() -> DaemonState {
    bridge::status()
}

#[tauri::command]
fn daemon_request(method: String) -> Result<serde_json::Value, String> {
    bridge::request(&method).map_err(|error| error.to_string())
}

fn main() {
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
        .invoke_handler(tauri::generate_handler![daemon_status, daemon_request])
        .run(tauri::generate_context!())
        .expect("agenthound shell failed to start");
}
