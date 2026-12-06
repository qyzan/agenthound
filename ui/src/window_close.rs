//! What closing the window and exiting the app do, decided from the `app.tray` setting
//! (`docs/desktop.md` §7, ARCHITECTURE §11.7). Pure functions, so the rule is testable without GTK;
//! `ui/src/main.rs` applies the answers to Tauri's events.

use serde_json::Value;

/// What closing the window does. The close is never prevented: the window and its webview are
/// destroyed, and `on_exit_requested` decides whether the process stays alive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseAction {
    /// Tray on: the window and webview are destroyed and the process stays (the tray's *Open*
    /// rebuilds the window). The webview's memory is freed (`docs/desktop.md` §7).
    Destroy,
    /// Tray off: the window closes and, as the last window, the app exits.
    Quit,
}

/// What an exit request does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitAction {
    /// Let the exit proceed.
    Exit,
    /// Keep the process alive (tray resident, last window gone).
    Prevent,
}

/// Tray on: destroy the window and stay resident. Tray off: closing quits.
pub fn on_close(tray: bool) -> CloseAction {
    if tray {
        CloseAction::Destroy
    } else {
        CloseAction::Quit
    }
}

/// `Some(code)` is a programmatic exit (the tray's *Quit* calls `app.exit(0)`), which always
/// proceeds. `None` is the last window closing by user action: with the tray on, the app stays
/// resident; with it off, it exits.
pub fn on_exit_requested(tray: bool, code: Option<i32>) -> ExitAction {
    match code {
        Some(_) => ExitAction::Exit,
        None if tray => ExitAction::Prevent,
        None => ExitAction::Exit,
    }
}

/// `app.tray` from a `settings.get` reply, which is `{"values": {"app.tray": bool, …}, "sources": …}`.
/// A missing key, a non-boolean, or no reply at all (daemon unreachable) means the default, `true`.
pub fn tray_setting(reply: Option<&Value>) -> bool {
    reply
        .and_then(|reply| reply.pointer("/values/app.tray"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hide_on_close_with_tray_on_destroys_and_stays() {
        assert_eq!(on_close(true), CloseAction::Destroy);
        // The last window going away with the tray on keeps the process (not prevented as Some).
        assert_eq!(on_exit_requested(true, None), ExitAction::Prevent);
    }

    #[test]
    fn hide_quits_on_close_with_tray_off() {
        assert_eq!(on_close(false), CloseAction::Quit);
    }

    #[test]
    fn hide_tray_quit_exits_and_is_not_prevented() {
        assert_eq!(on_exit_requested(true, Some(0)), ExitAction::Exit);
        assert_eq!(on_exit_requested(false, Some(0)), ExitAction::Exit);
    }

    #[test]
    fn hide_last_window_closed_with_tray_on_is_prevented() {
        assert_eq!(on_exit_requested(true, None), ExitAction::Prevent);
    }

    #[test]
    fn hide_last_window_closed_with_tray_off_exits() {
        assert_eq!(on_exit_requested(false, None), ExitAction::Exit);
    }

    #[test]
    fn hide_tray_setting_false_when_daemon_says_off() {
        let reply = json!({"values": {"app.tray": false}, "sources": {"app.tray": "file"}});
        assert!(!tray_setting(Some(&reply)));
    }

    #[test]
    fn hide_tray_setting_true_when_key_missing_or_daemon_unreachable() {
        assert!(tray_setting(Some(&json!({"values": {}}))));
        assert!(tray_setting(Some(&json!({"values": {"app.tray": "yes"}}))));
        assert!(tray_setting(None));
    }
}
