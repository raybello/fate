#!/usr/bin/env bash
# The Phase 3 gate's activity soak (FATE-67, row 8): one activity server
# hosts WHAT with driving, firing bots in every slot for TICKS ticks
# (216,000 is an hour of game time), as fast as it runs. It passes when the
# server exits 0, nothing panicked, every tick ran and the peak resident
# memory stayed under 512 MB (07b §12).
#
# WHAT is server.yard30 (the default), the 30-player yard as a free run with
# no match around it, or an MVP activity, activity.scrapyard_brawl or
# activity.quarry_rush, whose scenes have 12 slots. An activity's match ends
# after 10 or 12 minutes, so it runs with --rematch: when a match closes the
# next one starts in the same process, seed after seed, until the hour is up.
#
# Usage: scripts/ci/activity-soak.sh SERVER [TICKS] [WHAT]
# Writes soak-out/WHAT/report.json (the server's report), stderr.log and
# summary.md.
set -uo pipefail

server=$1
ticks=${2:-216000}
what=${3:-server.yard30}
limit_mb=512
out=soak-out/$what
mkdir -p "$out"
if [ "$what" = server.yard30 ]; then
  args=(--bots 30)
else
  args=(--rematch)
fi

# Peak RSS: GNU time on Linux (-v, kB), BSD time on macOS (-l, bytes).
if /usr/bin/time -v true 2>/dev/null; then
  timer=(/usr/bin/time -v)
else
  timer=(/usr/bin/time -l)
fi

start=$(date +%s)
RUST_LOG=warn "${timer[@]}" "$server" --activity "$what" "${args[@]}" \
  --ticks "$ticks" --unpaced > "$out/report.json" 2> "$out/stderr.log"
code=$?
secs=$(( $(date +%s) - start ))

rss_mb=$(OUT=$out python3 - <<'PY'
import os, re
text = open(os.environ["OUT"] + "/stderr.log").read()
m = re.search(r"Maximum resident set size \(kbytes\): (\d+)", text)
if m:
    print(int(m.group(1)) // 1024)
else:
    m = re.search(r"(\d+)\s+maximum resident set size", text)
    print(int(m.group(1)) // (1024 * 1024) if m else -1)
PY
)
ran=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["ticks"])' "$out/report.json" 2>/dev/null || echo 0)
bots=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["bots"])' "$out/report.json" 2>/dev/null || echo "?")
panics=$(grep -c "panicked" "$out/stderr.log" || true)

fail=0
check() { # label, ok (0/1), detail
  if [ "$2" = 1 ]; then echo "| $1 | ok | $3 |"; else echo "| $1 | **failed** | $3 |"; fail=1; fi
}
{
  echo "## Activity soak: $what, $bots bots, $ticks ticks"
  echo
  echo "| Check | Result | Measured |"
  echo "| --- | --- | --- |"
  check "Exit code 0" "$([ "$code" = 0 ] && echo 1 || echo 0)" "$code"
  check "No panic" "$([ "$panics" = 0 ] && echo 1 || echo 0)" "$panics panic lines"
  check "Every tick ran" "$([ "$ran" = "$ticks" ] && echo 1 || echo 0)" "$ran of $ticks"
  check "Peak memory under $limit_mb MB" "$([ "$rss_mb" -ge 0 ] && [ "$rss_mb" -lt "$limit_mb" ] && echo 1 || echo 0)" "$rss_mb MB"
  echo
  echo "Wall time: $secs s."
  OUT=$out python3 - <<'PY' || true
import json, os
r = json.load(open(os.environ["OUT"] + "/report.json"))
keys = ["matches", "tick_p50_ms", "tick_p99_ms", "tick_max_ms", "ticks_over_budget", "core_pct", "parts_damaged", "parts_lost"]
print("Server report: " + ", ".join(f"{k} {r[k]}" for k in keys if k in r) + ".")
PY
} | tee "$out/summary.md"

if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  cat "$out/summary.md" >> "$GITHUB_STEP_SUMMARY"
fi
if [ "$fail" != 0 ] || grep -q '\*\*failed\*\*' "$out/summary.md"; then
  echo "activity soak failed; the last lines of the server's log:"
  tail -n 40 "$out/stderr.log"
  exit 1
fi
