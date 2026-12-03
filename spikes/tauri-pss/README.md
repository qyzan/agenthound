# Spike T-092 — the Tauri shell's PSS, and the tray on stock GNOME

Measured 2026-12-03 on the machine this card was run on:

| | |
|---|---|
| OS | Ubuntu 26.04.1 LTS (`resolute`) |
| Session | KDE Plasma, Wayland (`session=KDE type=wayland`) |
| WebKit | WebKit2GTK 2.52.6 (`libwebkit2gtk-4.1-0`) |
| Toolchain | no `tauri` crate, no GTK/WebKit `-dev` packages, no Rust Tauri shell yet |

The project's target desktop is stock GNOME; this host runs KDE, so the GNOME half of the card
is **not answered here** (see “What this does not answer”).

## How it was measured

`scripts/measure-pss.sh --profile tauri` drives `spikes/tauri-pss/harness.py` through four
states and samples `/proc/<pid>/smaps_rollup` for the whole process tree (the GTK process plus
`WebKitWebProcess`, `WebKitNetworkProcess` and the sandbox wrappers). PSS, not RSS: the shared
WebKit libraries are counted once (`docs/stack.md`, memory measurement row). Three samples per
state; the worst one is reported and checked against the budget.

The Tauri shell does not exist yet, so the harness stands in for it: Tauri on Linux is GTK 3 +
WebKit2GTK, and the webview is what the budget is about. The harness is **Python + PyGObject**,
which inflates every number by the interpreter and its bindings; that floor is measured
separately (same window, `AH_NO_WEBVIEW=1`, no WebKit loaded at all).

The WebKit typelibs and the C/gtk headers are not installed system-wide on this host, and the
script may not change packages. It fetches the three introspection debs into
`~/.cache/agenthound/pss-typelibs` with `apt-get download` (no privileges) and points
`GI_TYPELIB_PATH` there. A native build was attempted and abandoned: the `-dev` packages cannot
be installed without root, so the numbers below carry the interpreter floor.

## Results

| State | PSS (worst of 3) | Budget | Verdict |
|---|---|---|---|
| window open | 151.8 MB | ≤ 150 MB | OVER (by 1.8 MB, i.e. within noise of the line) |
| hidden (webview alive) | 150.0 MB | ≤ 90 MB | OVER |
| tray-only (hidden + status-notifier icon) | 150.6 MB | ≤ 90 MB | OVER |
| webview destroyed (tray alive) | 92.1 MB | — | informational |
| GTK + interpreter floor (no WebKit) | 25.9 MB | — | — |

Derived, subtracting the floor: the WebKit stack costs **~126 MB** in every state where the
webview exists, and **~66 MB** remains after the webview is destroyed (the network process and
the library mappings stay until the process exits). A native Rust shell replaces the 25.9 MB
floor with roughly 10–20 MB, so the shell lands near **141 MB open** and **140 MB tray-only**.

## What this says

1. **Tray-only does not fit its 90 MB budget.** The webview alone is ~126 MB; no amount of
   app-side cleanup recovers 50 MB. Per ADR-0006 decision 6 the consequence is
   **launch-on-demand only, or a different webview shell** — not a resident tray icon behind a
   hidden window.
2. **Window-open fits, but with no headroom.** ~141 MB against 150 MB; the estimate's ±10 MB
   uncertainty straddles the line, so the open-window budget should be treated as "at the
   limit", not "comfortable".
3. **"Webview destroyed" is not a cheap state.** Destroying the view drops ~59 MB (151.8 → 92.1)
   but leaves the WebKit network process and its libraries mapped. If the product wants a
   sub-90 MB idle, it has to exit the process, not hide it.
4. **Hiding does not release anything.** Hidden and tray-only are within 1 MB of window-open:
   GTK keeps the webview fully resident when the window is unmapped.

## Does the tray icon appear on stock GNOME without an extension?

Not answered here. On KDE the harness registered the status-notifier item successfully
(`tray=registered`), which proves the export works, not that GNOME renders it. GNOME Shell shows
`StatusNotifierItem` icons only through the AppIndicator extension, so the expected answer is
"no icon on stock GNOME" — that expectation is **not measured** and must be confirmed on a
stock-GNOME machine before the tray is designed in.

## Reproducing

```bash
scripts/measure-pss.sh --profile tauri   # four rows, exit 1 when over budget
```

On a GNOME machine the script prints its session and asks for a manual look at the top bar.
The native numbers need `libgtk-3-dev` + `libwebkit2gtk-4.1-dev` and a real Tauri shell; that is
the follow-up this spike cannot do without root.
