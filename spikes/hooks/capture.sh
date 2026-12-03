#!/bin/sh
# Spike S2: log one file per Claude Code hook invocation. Payload contains no secrets,
# but it does contain prompts and tool inputs — keep the output directory private.
d="${S2_OUT:-/tmp/s2/payloads}"
mkdir -p "$d"
n=$(date +%s%N)
start=$(date +%s%N)
cat > "$d/$n.json"
end=$(date +%s%N)
printf '%s %s %s\n' "$n" "$start" "$end" >> "$d/../invocations.log"
exit 0
