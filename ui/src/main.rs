//! The Tauri 2 shell.
//!
//! Built with `cargo build -p ui --features desktop`; it needs `libgtk-3-dev` and
//! `libwebkit2gtk-4.1-dev` (plus `libsoup-3.0-dev`), so it is not part of the default workspace
//! build. Everything below is a wrapper: the work is in `ui::bridge` and `ui::single_instance`.
//!
//! The browser side talks to these two commands only (`src/ipc_client.ts`), and both go through
//! the daemon's own socket — the app is just another client (`docs/desktop.md` §5).

use std::sync::atomic::{AtomicBool, Ordering};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;

use tauri::{Emitter, Manager, RunEvent};
use tauri_plugin_deep_link::DeepLinkExt;
use ui::bridge;
use ui::single_instance::SingleInstance;
use ui::types::DaemonState;
use ui::window_close::{ExitAction, on_exit_requested, tray_setting};

/// `app.tray` as the daemon last reported it (`docs/desktop.md` §7). Read at start and after each
/// successful `settings.set`; the window-close and exit handlers only read this flag.
static TRAY_ON: AtomicBool = AtomicBool::new(true);

fn refresh_tray_setting() {
    let reply = bridge::request("settings.get").ok();
    TRAY_ON.store(tray_setting(reply.as_ref()), Ordering::Relaxed);
}

fn tray_on() -> bool {
    TRAY_ON.load(Ordering::Relaxed)
}

#[tauri::command]
fn daemon_status() -> DaemonState {
    bridge::status()
}

/// `docs/desktop.md` §8: *Start monitoring* — run `agenthoundd` and wait for its socket.
#[tauri::command]
fn start_monitoring() -> DaemonState {
    bridge::start_monitoring()
}

/// `docs/desktop.md` §3, ARCHITECTURE §11.4: *Open in editor* opens `app.config_path` in the
/// desktop's own editor. The shell does it — the daemon has no window and no such method.
#[tauri::command]
fn open_config(path: String) -> Result<(), String> {
    bridge::open_config(&path)
}

/// `app.autostart` (T-235): the login entry is the shell's, because only the shell knows which
/// binary the session should run.
#[tauri::command]
fn apply_autostart(enabled: bool) -> Result<String, String> {
    bridge::apply_autostart(enabled, &bridge::autostart_exec())
        .map(|path| path.display().to_string())
}

/// §5's methods take arguments (`settings.set`, `sinks.test`, `incident.ack`, …); the window
/// sends them, and this passes them through unchanged (T-147).
#[tauri::command]
fn daemon_request(
    method: String,
    args: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    let result = match args {
        Some(args) => bridge::request_with_args(&method, args),
        None => bridge::request(&method),
    }
    .map_err(|error| error.to_string())?;
    if method == "settings.set" {
        refresh_tray_setting();
    }
    Ok(result)
}

/// The main window, shown and focused if it exists. Closing it destroys it (docs/desktop.md §7,
/// tray on), so when it is gone it is rebuilt from `app.windows` in `tauri.conf.json`.
fn show_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        return;
    }
    let Some(config) = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == "main")
    else {
        eprintln!("agenthound: tauri.conf.json has no main window to rebuild");
        return;
    };
    match tauri::WebviewWindowBuilder::from_config(app, config).and_then(|builder| builder.build())
    {
        Ok(window) => {
            let _ = window.set_focus();
        }
        Err(error) => eprintln!("agenthound: could not rebuild the window: {error}"),
    }
}

/// Tray *Open*: the window comes forward, un-minimised, or is rebuilt if it was destroyed (§4, §7).
#[tauri::command]
fn focus_window(app: tauri::AppHandle) {
    show_main_window(&app);
}

/// Tray *Quit*: the app exits and `agenthoundd` keeps running (§4). The confirmation the window
/// shows says exactly that.
#[tauri::command]
fn quit_app(app: tauri::AppHandle) {
    app.exit(0);
}

/// A 32 px disc in the tone's colour: the icon itself says calm / amber / red, without shipping
/// four PNGs that could drift from `trayTone` (T-155).
fn tone_icon(tone: &str) -> tauri::image::Image<'static> {
    const SIZE: u32 = 32;
    let (red, green, blue) = match tone {
        "red" => (0xdcu8, 0x26, 0x26),
        "amber" => (0xd9, 0x77, 0x06),
        _ => (0x6b, 0x72, 0x80),
    };
    let centre = (SIZE as f32 - 1.0) / 2.0;
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - centre;
            let dy = y as f32 - centre;
            if (dx * dx + dy * dy).sqrt() <= centre {
                rgba.extend_from_slice(&[red, green, blue, 255]);
            } else {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    tauri::image::Image::new_owned(rgba, SIZE, SIZE)
}

/// The window computes the tone and badge (`trayTone`/`badgeCount`) and sends them here; the shell
/// only paints them, so the model stays the single source of truth (T-155).
#[tauri::command]
fn set_tray_state(
    app: tauri::AppHandle,
    tone: String,
    badge: u32,
    tooltip: String,
) -> Result<(), String> {
    let tray = app
        .tray_by_id("tray")
        .ok_or_else(|| "this build has no tray icon".to_string())?;
    tray.set_icon(Some(tone_icon(&tone)))
        .map_err(|error| error.to_string())?;
    let text = if tooltip.is_empty() {
        format!("agenthound — {tone}, {badge} open incidents")
    } else {
        tooltip
    };
    tray.set_tooltip(Some(text))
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
            show_main_window(app);
        }))
        .plugin(tauri_plugin_deep_link::init())
        .setup(|app| {
            refresh_tray_setting();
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
                    // The window may be destroyed (tray on, closed): *Open* must rebuild it here,
                    // because the window's own listener is not there to answer the event.
                    if event.id.as_ref() == "open" {
                        show_main_window(app);
                    }
                    let _ = app.emit("agenthound://tray", event.id.as_ref());
                })
                .build(app)?;

            // `agenthound://` comes from chat messages, not from an HTTP callback (ADR-0006 dec. 7).
            // `OpenUrlEvent` is not an emitter; the event goes out through the app handle.
            let handle = app.handle().clone();
            app.deep_link().on_open_url(move |event| {
                if let Some(url) = event.urls().first() {
                    show_main_window(&handle);
                    let _ = handle.emit("agenthound://deep-link", url.as_str());
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            apply_autostart,
            daemon_status,
            daemon_request,
            focus_window,
            open_config,
            quit_app,
            set_tray_state,
            start_monitoring
        ])
        .build(tauri::generate_context!())
        .expect("agenthound shell failed to start")
        .run(|_app, event| {
            // The tray's *Quit* is `app.exit(0)` (`Some`), which always proceeds. `None` is the
            // last window going away: the tray keeps the app resident while it is on.
            if let RunEvent::ExitRequested { code, api, .. } = event
                && on_exit_requested(tray_on(), code) == ExitAction::Prevent
            {
                api.prevent_exit();
            }
        });
}
