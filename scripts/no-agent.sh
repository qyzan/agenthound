#!/bin/bash
# T-246: run a command where no agent is visible and the capability-gated sources are the
# unprivileged ones an ordinary user gets.
#
#   scripts/no-agent.sh cargo test -p daemon --test runtime runtime_wake_
#
# A host running `claude` is WARM (§6.4 keeps its session open), so the IDLE numbers and
# `runtime_wake_an_idle_loop_with_nothing_due_stays_asleep` cannot be read on it. A new user
# namespace with its own PID namespace hides every host process (`--mount-proc`), and dropping
# CAP_NET_ADMIN/CAP_SYS_ADMIN from the bounding set stops the probes from picking a privileged
# source: without `setpriv` a user namespace still grants both, and the process probe then picks a
# proc connector that delivers nothing there (T-252).
#
# If the host cannot provide that environment this script exits 2 with the reason. It never falls
# back to running the command on the host: that would report an IDLE number from a machine with an
# agent on it, which is exactly what the caller wants to avoid.
#
# `#!/bin/bash`, not `env bash`: the negative test runs this with `PATH=/nonexistent` to prove the
# refusal path, and `env` could not find a shell to run it with.

set -euo pipefail

refuse() {
    printf 'no-agent: %s\n' "$1" >&2
    exit 2
}

if [ "$#" -eq 0 ]; then
    refuse "usage: scripts/no-agent.sh <command> [args...]"
fi

unshare_bin=$(command -v unshare) \
    || refuse "unshare is not on PATH; refusing to run the command on the host"
setpriv_bin=$(command -v setpriv) \
    || refuse "setpriv is not on PATH; refusing to run the command on the host"

# The environment below is only honest if an unprivileged user namespace works here.
if ! "$unshare_bin" -r true >/dev/null 2>&1; then
    refuse "unprivileged user namespaces do not work here (unshare -r true failed); \
refusing to run the command on the host"
fi

exec "$unshare_bin" -r -p -f --mount-proc \
    "$setpriv_bin" --bounding-set -net_admin,-sys_admin -- "$@"
