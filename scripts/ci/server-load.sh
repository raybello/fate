#!/usr/bin/env bash
# The 30-player load test (FATE-66): runs the activity server at 60 Hz with 30
# bots, then a baseline build of it on the same machine if there is one, and
# fails when the new one needs over 10% more CPU per tick.
#
# Usage: scripts/ci/server-load.sh SERVER [BASELINE] [TICKS]
#
# Writes load-out/<name>.json (the server's report) and .csv (wall ms, CPU ms
# and boosted vehicles of every tick).
set -euo pipefail

server=$1
baseline=${2:-}
ticks=${3:-18000}
mkdir -p load-out

run() {
  RUST_LOG=warn "$1" --activity server.yard30 --ticks "$ticks" --loss-pct 5 \
    --tick-log "load-out/$2.csv" > "load-out/$2.json"
}

run "$server" new
if [ -n "$baseline" ] && [ -x "$baseline" ]; then
  run "$baseline" baseline
else
  rm -f load-out/baseline.*
  echo "no baseline build: nothing to compare with"
fi

python3 - <<'PY'
import json, os, sys

def load(name):
    try:
        with open(f"load-out/{name}.json") as f:
            return json.load(f)
    except FileNotFoundError:
        return None

new, old = load("new"), load("baseline")
over = 100 * new["ticks_over_budget"] / new["ticks"]
rows = [
    ("Share of one core, %", "core_pct", new["core_pct"], 60),
    ("Tick p50, ms", "tick_p50_ms", new["tick_p50_ms"], None),
    ("Tick p99, ms", "tick_p99_ms", new["tick_p99_ms"], 12),
    ("Slowest tick, ms", "tick_max_ms", new["tick_max_ms"], None),
    ("Ticks over 16.67 ms, %", None, round(over, 2), 0.1),
]
out = [f"## Server load: {new['bots']} bots, {new['ticks']} ticks", "",
       "| | This build | Baseline | Target |", "| --- | --- | --- | --- |"]
for label, key, value, target in rows:
    was = old[key] if old and key else "–"
    mark = "" if target is None else f"{target}{' ⚠️' if value > target else ''}"
    out.append(f"| {label} | {value} | {was} | {mark} |")
fail = False
if old:
    change = 100 * (new["core_pct"] / old["core_pct"] - 1)
    fail = change > 10
    out += ["", f"CPU per tick against the baseline: {change:+.1f}% (fails above +10%)."]
text = "\n".join(out)
print(text)
if path := os.environ.get("GITHUB_STEP_SUMMARY"):
    with open(path, "a") as f:
        f.write(text + "\n")
sys.exit(fail)
PY
