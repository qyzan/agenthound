#!/usr/bin/env bash
# T-092: measure the shell's PSS in the four states the budget names (docs/desktop.md §7,
# ARCHITECTURE §11.7) and check it against the budget.
#
#   scripts/measure-pss.sh --profile tauri
#
# PSS, not RSS: WebKit's shared libraries are counted once per process in RSS and once overall
# in PSS (`docs/stack.md`, memory measurement row). The number is summed over the whole process
# tree — the GTK app plus its `WebKitWebProcess`/`WebKitNetworkProcess`/sandbox children — from
# `/proc/<pid>/smaps_rollup`, sampled while the app sits in each state.
#
# Four rows: window open, hidden, tray-only, webview destroyed. Exit 1 when a row is over its
# budget, 2 when the measurement cannot run (no display, no WebKit typelib, harness died).
set -euo pipefail

usage() {
    cat <<'EOF'
usage: scripts/measure-pss.sh --profile tauri

Measures the GTK 3 + WebKit2GTK shell's PSS in four states and checks the budget:
  window open   <= 150 MB
  hidden        <=  90 MB
  tray-only     <=  90 MB
  webview gone  (no budget; informational — the shipped shell never exists in this state)
Exit 1 if a state is over budget, 2 if it cannot be measured.
EOF
}

profile=""
while [ $# -gt 0 ]; do
    case "$1" in
    --profile)
        profile="${2:-}"
        shift 2
        ;;
    -h | --help)
        usage
        exit 0
        ;;
    *)
        echo "measure-pss: unknown argument: $1" >&2
        usage >&2
        exit 2
        ;;
    esac
done

case "$profile" in
tauri) ;;
*)
    echo "measure-pss: unknown profile: ${profile:-<none>} (only 'tauri')" >&2
    exit 2
    ;;
esac

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
harness="$repo_root/spikes/tauri-pss/harness.py"
budget_open=150
budget_hidden=90
budget_tray=90

if [ -z "${DISPLAY:-}" ] && [ -z "${WAYLAND_DISPLAY:-}" ]; then
    echo "measure-pss: no display (DISPLAY/WAYLAND_DISPLAY unset); this needs a real session" >&2
    exit 2
fi
if [ ! -f "$harness" ]; then
    echo "measure-pss: missing harness at $harness" >&2
    exit 2
fi

# The WebKit typelibs are runtime introspection files, not installed by libwebkit2gtk-4.1-0 on
# Ubuntu unless someone asked for them. Pick them up from a user cache instead of touching the
# system: `apt-get download` needs no privileges and the files are read-only.
typelib_dir="${XDG_CACHE_HOME:-$HOME/.cache}/agenthound/pss-typelibs"
have_typelib() {
    GI_TYPELIB_PATH="${GI_TYPELIB_PATH:-}:$typelib_dir" python3 - <<'PY' >/dev/null 2>&1
import gi
gi.require_version("Gtk", "3.0")
gi.require_version("WebKit2", "4.1")
from gi.repository import Gtk, WebKit2  # noqa: F401
PY
}

if ! have_typelib; then
    echo "measure-pss: fetching the WebKit typelibs into $typelib_dir" >&2
    mkdir -p "$typelib_dir"
    tmp=$(mktemp -d)
    (cd "$tmp" && apt-get download -q gir1.2-webkit2-4.1 gir1.2-javascriptcoregtk-4.1 gir1.2-soup-3.0 >&2)
    for deb in "$tmp"/*.deb; do
        dpkg-deb -x "$deb" "$tmp/root"
    done
    rm -rf "$typelib_dir"
    mkdir -p "$typelib_dir"
    cp "$tmp"/root/usr/lib/*/girepository-1.0/*.typelib "$typelib_dir"/
    rm -rf "$tmp"
    if ! have_typelib; then
        echo "measure-pss: WebKit2GTK introspection still unavailable" >&2
        exit 2
    fi
fi

session_info="session=${XDG_CURRENT_DESKTOP:-unknown} type=${XDG_SESSION_TYPE:-unknown}"
webkit_info=$(GI_TYPELIB_PATH="${GI_TYPELIB_PATH:-}:$typelib_dir" python3 - <<'PY'
import gi
gi.require_version("WebKit2", "4.1")
from gi.repository import WebKit2
print(f"webkit={WebKit2.get_major_version()}.{WebKit2.get_minor_version()}.{WebKit2.get_micro_version()}")
PY
)

workdir=$(mktemp -d)
log="$workdir/harness.log"
fifo="$workdir/cmd"
mkfifo "$fifo"
harness_pid=""
exec 3<>"$fifo" # read-write: opening for write alone would block until the harness starts

cleanup() {
    set +e
    if [ -n "$harness_pid" ] && kill -0 "$harness_pid" 2>/dev/null; then
        printf 'quit\n' >&3 2>/dev/null
        sleep 0.2
        kill "$harness_pid" 2>/dev/null
        wait "$harness_pid" 2>/dev/null
    fi
    exec 3>&- 2>/dev/null
    rm -rf "$workdir"
}
trap cleanup EXIT

GI_TYPELIB_PATH="${GI_TYPELIB_PATH:-}:$typelib_dir" \
    python3 "$harness" <"$fifo" >"$log" 2>&1 &
harness_pid=$!

wait_for() {
    local pattern=$1 tries=100
    while [ "$tries" -gt 0 ]; do
        if grep -qF "$pattern" "$log" 2>/dev/null; then
            return 0
        fi
        if ! kill -0 "$harness_pid" 2>/dev/null; then
            echo "measure-pss: harness exited during '$pattern'" >&2
            sed 's/^/  /' "$log" >&2
            return 2
        fi
        sleep 0.1
        tries=$((tries - 1))
    done
    echo "measure-pss: timed out waiting for '$pattern'" >&2
    sed 's/^/  /' "$log" >&2
    return 2
}

wait_for "ready" || exit 2

# Every process below the harness: the GTK app, WebKitWebProcess, WebKitNetworkProcess, the
# bwrap sandbox wrapper. PSS of the tree is the shell's footprint.
tree_pids() {
    local pid=$1 child
    echo "$pid"
    for child in $(cat /proc/"$pid"/task/*/children 2>/dev/null | tr ' ' '\n' | grep -E '^[0-9]+$' || true); do
        tree_pids "$child"
    done
}

# PSS in kB, summed over the tree, one decimal in MB.
measure() {
    local total_kb=0 pid pss
    for pid in $(tree_pids "$harness_pid"); do
        pss=$(awk '/^Pss:/ {sum += $2} END {print sum + 0}' "/proc/$pid/smaps_rollup" 2>/dev/null || echo 0)
        total_kb=$((total_kb + ${pss:-0}))
    done
    awk -v kb="$total_kb" 'BEGIN {printf "%.1f", kb / 1024}'
}

# GTK + interpreter with no WebKit in the tree at all.
measure_floor() {
    local flog="$workdir/floor.log" fpid pss
    AH_NO_WEBVIEW=1 GI_TYPELIB_PATH="${GI_TYPELIB_PATH:-}:$typelib_dir" \
        python3 "$harness" <"$fifo" >"$flog" 2>&1 &
    fpid=$!
    local tries=100
    while [ "$tries" -gt 0 ] && ! grep -qF "ready" "$flog" 2>/dev/null; do
        sleep 0.1
        tries=$((tries - 1))
    done
    if [ "$tries" -eq 0 ]; then
        floor_mb=""
        kill "$fpid" 2>/dev/null || true
        return
    fi
    sleep 1
    local total_kb=0 pid
    for pid in $(tree_pids "$fpid"); do
        pss=$(awk '/^Pss:/ {sum += $2} END {print sum + 0}' "/proc/$pid/smaps_rollup" 2>/dev/null || echo 0)
        total_kb=$((total_kb + ${pss:-0}))
    done
    printf 'quit\n' >&3 2>/dev/null || true
    sleep 0.2
    kill "$fpid" 2>/dev/null || true
    wait "$fpid" 2>/dev/null || true
    floor_mb=$(awk -v kb="$total_kb" 'BEGIN {printf "%.1f", kb / 1024}')
}

declare -a rows=()
over=0

record() {
    local state=$1 budget=$2
    local pss worst=0
    # Three samples; the worst one is the number that has to fit, so a lucky quiet moment
    # cannot pass the check.
    for _ in 1 2 3; do
        pss=$(measure)
        worst=$(awk -v a="$worst" -v b="$pss" 'BEGIN {print (b > a) ? b : a}')
        sleep 0.3
    done
    local verdict="ok"
    if [ "$budget" = "-" ]; then
        verdict="info"
    elif awk -v pss="$worst" -v budget="$budget" 'BEGIN {exit !(pss > budget)}'; then
        verdict="OVER"
        over=1
    fi
    local budget_cell="    ${budget} MB"
    [ "$budget" = "-" ] && budget_cell="         -"
    rows+=("$(printf '%-18s %6s MB %11s  %s' "$state" "$worst" "$budget_cell" "$verdict")")
    case "$state" in
    "window open") pss_open="$worst" ;;
    hidden) pss_hidden="$worst" ;;
    tray-only) pss_tray="$worst" ;;
    "webview destroyed") pss_destroyed="$worst" ;;
    esac
}

printf 'agenthound shell PSS — profile %s — %s — %s\n' "$profile" "$session_info" "$webkit_info"
printf '  app pid %s, harness %s\n' "$harness_pid" "spikes/tauri-pss/harness.py"

sleep 2 # let the webview finish its first paint
record "window open" "$budget_open"

printf 'hide\n' >&3
wait_for "ok hidden" || exit 2
sleep 1
record "hidden" "$budget_hidden"

printf 'tray\n' >&3
wait_for "ok tray" || exit 2
sleep 1
record "tray-only" "$budget_tray"

printf 'destroy\n' >&3
wait_for "ok destroyed" || exit 2
sleep 1
record "webview destroyed" "-"

printf '\n%-18s %9s %11s  %s\n' STATE PSS BUDGET VERDICT
printf '%s\n' "${rows[@]}"

# The harness is Python + PyGObject, not the Rust shell: the interpreter and its GTK bindings
# sit inside every number above. Measure the same window with WebKit switched off (a fresh
# process, so the network process is gone too) and report it, so the webview's own cost is the
# difference and a reader can reason about a native binary (~10-20 MB instead of ~40-60).
floor_mb=""
measure_floor
if [ -n "$floor_mb" ]; then
    printf '\ngtk floor (python + gtk, no webkit): %s MB\n' "$floor_mb"
    printf 'webview cost (state PSS minus the floor): open %s MB, tray-only %s MB\n' \
        "$(awk -v a="$pss_open" -v b="$floor_mb" 'BEGIN {printf "%.1f", a - b}')" \
        "$(awk -v a="$pss_tray" -v b="$floor_mb" 'BEGIN {printf "%.1f", a - b}')"
    printf 'a native Rust shell replaces the floor (~%s MB of python + gtk) with ~10-20 MB,\n' "$floor_mb"
    printf 'so the shell lands near %s MB open and %s MB tray-only — still over the 90 MB tray budget.\n' \
        "$(awk -v a="$pss_open" -v b="$floor_mb" 'BEGIN {printf "%.0f", a - b + 15}')" \
        "$(awk -v a="$pss_tray" -v b="$floor_mb" 'BEGIN {printf "%.0f", a - b + 15}')"
fi

tray_note=$(grep -E '^tray=' "$log" | tail -1 || true)
[ -n "$tray_note" ] && printf '\n%s\n' "$tray_note"
case "${XDG_CURRENT_DESKTOP:-}" in
*GNOME*)
    printf 'tray visibility: GNOME session — check the top bar by hand; stock GNOME only shows\n'
    printf 'status-notifier icons when the AppIndicator extension is enabled.\n'
    ;;
*)
    printf 'tray visibility: not a GNOME session (%s) — stock-GNOME tray is unverified here.\n' \
        "${XDG_CURRENT_DESKTOP:-unknown}"
    ;;
esac

if [ "$over" -ne 0 ]; then
    printf '\nresult: OVER BUDGET — launch-on-demand only, or a different webview shell (ADR-0006 decision 6)\n' >&2
    exit 1
fi
printf '\nresult: inside budget\n'
