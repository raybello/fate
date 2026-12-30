#!/usr/bin/env bash
# The Phase 3 gate's activity soak (FATE-67, row 8): one activity server
# hosts the 30-player yard with 30 driving, firing bots for TICKS ticks
# (216,000 is an hour of game time), as fast as it runs. It passes when the
# server exits 0, nothing panicked, every tick ran and the peak resident
# memory stayed under 512 MB (07b §12).
#
# activity.yard_skirmish's match ends after 10 minutes, so the soak hosts its
# scene, server.yard30, as a free run with no match around it: the same
# yard, bots and weapons, for the whole hour in one process.
#
# Usage: scripts/ci/activity-soak.sh SERVER [TICKS]
# Writes soak-out/report.json (the server's report) and soak-out/stderr.log.
set -uo pipefail

server=$1
ticks=${2:-216000}
limit_mb=512
mkdir -p soak-out

# Peak RSS: GNU time on Linux (-v, kB), BSD time on macOS (-l, bytes).
if /usr/bin/time -v true 2>/dev/null; then
  timer=(/usr/bin/time -v)
else
  timer=(/usr/bin/time -l)
fi

start=$(date +%s)
RUST_LOG=warn "${timer[@]}" "$server" --activity server.yard30 --bots 30 \
  --ticks "$ticks" --unpaced > soak-out/report.json 2> soak-out/stderr.log
code=$?
secs=$(( $(date +%s) - start ))

rss_mb=$(python3 - <<'PY'
import re
text = open("soak-out/stderr.log").read()
m = re.search(r"Maximum resident set size \(kbytes\): (\d+)", text)
if m:
    print(int(m.group(1)) // 1024)
else:
    m = re.search(r"(\d+)\s+maximum resident set size", text)
    print(int(m.group(1)) // (1024 * 1024) if m else -1)
PY
)
ran=$(python3 -c 'import json; print(json.load(open("soak-out/report.json"))["ticks"])' 2>/dev/null || echo 0)
panics=$(grep -c "panicked" soak-out/stderr.log || true)

fail=0
check() { # label, ok (0/1), detail
  if [ "$2" = 1 ]; then echo "| $1 | ok | $3 |"; else echo "| $1 | **failed** | $3 |"; fail=1; fi
}
{
  echo "## Activity soak: server.yard30, 30 bots, $ticks ticks"
  echo
  echo "| Check | Result | Measured |"
  echo "| --- | --- | --- |"
  check "Exit code 0" "$([ "$code" = 0 ] && echo 1 || echo 0)" "$code"
  check "No panic" "$([ "$panics" = 0 ] && echo 1 || echo 0)" "$panics panic lines"
  check "Every tick ran" "$([ "$ran" = "$ticks" ] && echo 1 || echo 0)" "$ran of $ticks"
  check "Peak memory under $limit_mb MB" "$([ "$rss_mb" -ge 0 ] && [ "$rss_mb" -lt "$limit_mb" ] && echo 1 || echo 0)" "$rss_mb MB"
  echo
  echo "Wall time: $secs s."
  python3 - <<'PY' || true
import json
r = json.load(open("soak-out/report.json"))
keys = ["tick_p50_ms", "tick_p99_ms", "tick_max_ms", "ticks_over_budget", "core_pct", "parts_damaged", "parts_lost"]
print("Server report: " + ", ".join(f"{k} {r[k]}" for k in keys if k in r) + ".")
PY
} | tee soak-out/summary.md

if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  cat soak-out/summary.md >> "$GITHUB_STEP_SUMMARY"
fi
if [ "$fail" != 0 ] || grep -q '\*\*failed\*\*' soak-out/summary.md; then
  echo "activity soak failed; the last lines of the server's log:"
  tail -n 40 soak-out/stderr.log
  exit 1
fi
