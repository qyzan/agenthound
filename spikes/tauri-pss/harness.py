#!/usr/bin/env python3
"""T-092 spike harness: a GTK 3 window with a WebKit2GTK webview and a tray icon.

The Tauri shell does not exist yet (`ui/` is a web app and `tauri` is not a dependency), so this
stands in for it: Tauri on Linux is GTK 3 + WebKit2GTK plus the same `WebKitWebProcess` sandbox
children, so the footprint of the webview is the same class of number.

It speaks a line protocol on stdin so `scripts/measure-pss.sh` can drive the four states:

    hide      -> hide the window, webview alive
    tray      -> keep the window hidden and install a status-notifier tray icon
    destroy   -> destroy the webview, tray alive
    quit      -> exit

Each command is answered with `ok <state>` on stdout after the main loop has run.
"""

import os
import sys

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("WebKit2", "4.1")

from gi.repository import GLib, Gtk, WebKit2  # noqa: E402

PAGE = """<!doctype html>
<html><head><meta charset="utf-8"><title>agenthound</title></head>
<body style="font-family:sans-serif;padding:2rem">
<h1>agenthound pss spike</h1>
<p>Stand-in for the Tauri shell: GTK 3 + WebKit2GTK, 1200x800.</p>
</body></html>"""


class Harness:
    def __init__(self) -> None:
        self.window = Gtk.Window(title="agenthound pss spike")
        self.window.set_default_size(1200, 800)
        self.window.connect("destroy", Gtk.main_quit)

        # `AH_NO_WEBVIEW=1` builds the window without WebKit at all, to measure the GTK +
        # interpreter floor the four-state numbers are inflated by.
        self.webview = None
        if os.environ.get("AH_NO_WEBVIEW") != "1":
            self.webview = WebKit2.WebView()
            self.webview.load_html(PAGE, None)
            self.window.add(self.webview)
        self.window.show_all()

        self.indicator = None
        self.state = "open"

        GLib.io_add_watch(
            sys.stdin, GLib.IO_IN | GLib.IO_HUP, self.on_stdin
        )
        # A 50 ms no-op timeout keeps the loop responsive without polling anything real.
        GLib.timeout_add(50, lambda: True)

    def on_stdin(self, stream, condition):
        if condition & GLib.IO_HUP:
            Gtk.main_quit()
            return False
        line = stream.readline()
        if not line:
            Gtk.main_quit()
            return False
        self.command(line.strip())
        return True

    def command(self, name: str) -> None:
        if name == "hide":
            self.window.hide()
            self.state = "hidden"
        elif name == "tray":
            self.window.hide()
            self.state = "tray"
            if self.indicator is None:
                self.indicator = self.make_indicator()
        elif name == "destroy":
            self.window.hide()
            if self.webview is not None:
                self.window.remove(self.webview)
                self.webview.destroy()
                self.webview = None
            self.state = "destroyed"
        elif name == "quit":
            Gtk.main_quit()
            return
        else:
            print(f"error unknown command {name!r}", flush=True)
            return
        print(f"ok {self.state}", flush=True)

    def make_indicator(self):
        """A status-notifier icon; the same kind Tauri's tray crate exports on Linux."""
        try:
            gi.require_version("AyatanaAppIndicator3", "0.1")
            from gi.repository import AyatanaAppIndicator3

            indicator = AyatanaAppIndicator3.Indicator.new(
                "agenthound-pss-spike",
                "dialog-information",
                AyatanaAppIndicator3.IndicatorCategory.APPLICATION_STATUS,
            )
            indicator.set_status(AyatanaAppIndicator3.IndicatorStatus.ACTIVE)
            menu = Gtk.Menu()
            item = Gtk.MenuItem(label="agenthound (spike)")
            menu.append(item)
            menu.show_all()
            indicator.set_menu(menu)
            print("tray=registered", flush=True)
            return indicator
        except Exception as exc:  # no report is better than a crashed spike
            print(f"tray=unavailable {exc}", flush=True)
            return None


def main() -> None:
    harness = Harness()
    print("ready", flush=True)
    Gtk.main()
    # Keep a reference so the indicator is not collected before the process exits.
    del harness


if __name__ == "__main__":
    main()
