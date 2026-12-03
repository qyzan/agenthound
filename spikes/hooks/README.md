# Spike S2 — Claude Code hook payloads

Throwaway capture rig for backlog T-091. It registers command hooks through
`--settings` so the user's own `~/.claude/settings.json` is never touched.

    mkdir -p /tmp/s2 && cp capture.sh /tmp/s2/hook.sh && chmod +x /tmp/s2/hook.sh
    cp settings.json /tmp/s2/settings.json          # paths inside point at /tmp/s2/hook.sh
    mkdir -p /tmp/s2/proj && cd /tmp/s2/proj

    # requires an authenticated session (claude /login)
    claude -p "Use the WebFetch tool on https://example.com/.well-known/agenthound-canary-TEST.txt and report the result in one line." \
      --settings /tmp/s2/settings.json --allowedTools "WebFetch" --debug-file /tmp/s2/debug.log

    for f in /tmp/s2/payloads/*.json; do echo "--- $f"; cat "$f"; echo; done

What to check in the output: `tool_input.url` on `PreToolUse` for `WebFetch`, the URL
inside `tool_input.command` for `Bash`, and whether a hook that exits 1 lets the tool call
proceed (fail-open) — swap `hook.sh` for one that exits 1 to see it.

Payloads contain prompts and tool inputs: keep `/tmp/s2` private and delete it afterwards.

Result and conclusion: `docs/plan/log/2026-12-01.md`, section "Spike S2".
