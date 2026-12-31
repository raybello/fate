#!/usr/bin/env bash
# The 30-player load test (FATE-66): runs the activity server at 60 Hz with 30
# bots, then a baseline build of it on the same machine if there is one, and
# fails when the new one needs over 10% more CPU per tick, or misses a [server]
# budget in perf-budgets.toml (07b §12: share of a core, p99 tick, ticks over
# 16.67 ms, peak memory), within its [tolerance].
#
# Usage: scripts/ci/server-load.sh SERVER [BASELINE] [TICKS] [WHAT]
#
# WHAT is server.yard30 (the default, 30 bots), or an MVP activity,
# activity.scrapyard_brawl or activity.quarry_rush, with a bot in each of its
# 12 slots, a whole match from the lobby on, and the next match after it
# (--rematch) if TICKS outlast one.
#
# Writes load-out/<name>.json (the server's report) and .csv (wall ms, CPU ms
# and boosted vehicles of every tick); <name> is new or baseline, after
# WHAT's name for an activity (brawl-new, quarry-baseline).
set -euo pipefail

server=$1
baseline=${2:-}
ticks=${3:-18000}
what=${4:-server.yard30}
case $what in
  server.yard30) prefix= ; extra=() ;;
  activity.scrapyard_brawl) prefix=brawl- ; extra=(--rematch) ;;
  activity.quarry_rush) prefix=quarry- ; extra=(--rematch) ;;
  *) prefix="${what##*.}-" ; extra=(--rematch) ;;
esac
mkdir -p load-out

# Peak RSS from GNU time (Linux, kB) or BSD time (macOS, bytes).
if /usr/bin/time -v true 2>/dev/null; then
  timer=(/usr/bin/time -v -o)
else
  timer=(/usr/bin/time -l -o)
fi

run() {
  # --rematch takes no --tick-log: an activity's ticks are only summed.
  local log=(--tick-log "load-out/$prefix$2.csv")
  [ ${#extra[@]} -gt 0 ] && log=()
  RUST_LOG=warn "${timer[@]}" "load-out/$prefix$2.time" "$1" --activity "$what" \
    --ticks "$ticks" --loss-pct 5 ${extra[@]+"${extra[@]}"} ${log[@]+"${log[@]}"} > "load-out/$prefix$2.json"
}

run "$server" new
# A baseline older than --rematch can still host the yard.
can_host() {
  [ -n "$baseline" ] && [ -x "$baseline" ] || return 1
  [ ${#extra[@]} = 0 ] || "$baseline" --help | grep -q -- --rematch
}
if can_host; then
  run "$baseline" baseline
else
  rm -f "load-out/${prefix}baseline".*
  echo "no baseline build that can host $what: nothing to compare with"
fi

PREFIX=$prefix WHAT=$what python3 - <<'PY'
import json, os, subprocess, sys

prefix = os.environ["PREFIX"]

def load(name):
    try:
        with open(f"load-out/{prefix}{name}.json") as f:
            return json.load(f)
    except FileNotFoundError:
        return None

import re, tomllib

def rss_mb(name):
    try:
        text = open(f"load-out/{prefix}{name}.time").read()
    except FileNotFoundError:
        return None
    m = re.search(r"Maximum resident set size \(kbytes\): (\d+)", text)
    if m:
        return round(int(m.group(1)) / 1024, 1)
    m = re.search(r"(\d+)\s+maximum resident set size", text)
    return round(int(m.group(1)) / 1024 / 1024, 1) if m else None

with open("perf-budgets.toml", "rb") as f:
    budgets = tomllib.load(f)
server = budgets.get("server", {})
slack = 1 + budgets.get("tolerance", {}).get("fail_over_pct", 15) / 100

def budget(key):
    v = server.get(key)
    if isinstance(v, dict):
        return v.get("value"), v.get("enforce", True)
    return v, True

new, old = load("new"), load("baseline")
over = 100 * new["ticks_over_budget"] / new["ticks"]
new["ticks_over_pct"] = round(over, 3)
new["rss_mb"] = rss_mb("new")
if old:
    old["ticks_over_pct"] = round(100 * old["ticks_over_budget"] / old["ticks"], 3)
    old["rss_mb"] = rss_mb("baseline")
rows = [
    ("Share of one core, %", "core_pct"),
    ("Tick p50, ms", "tick_p50_ms"),
    ("Tick p99, ms", "tick_p99_ms"),
    ("Slowest tick, ms", "tick_max_ms"),
    ("Ticks over 16.67 ms, %", "ticks_over_pct"),
    ("Peak memory, MB", "rss_mb"),
]
def cpu_model():
    try:
        for line in open("/proc/cpuinfo"):
            if line.startswith("model name"):
                return line.split(":", 1)[1].strip()
    except OSError:
        pass
    try:
        # macOS has no /proc.
        name = subprocess.run(["sysctl", "-n", "machdep.cpu.brand_string"], capture_output=True, text=True).stdout.strip()
        return name or "unknown CPU"
    except OSError:
        return "unknown CPU"

matches = f", {new['matches']} matches" if new.get("matches", 1) > 1 else ""
out = [f"## Server load: {os.environ['WHAT']}, {new['bots']} bots, {new['ticks']} ticks{matches}", "", f"CPU: {cpu_model()}, {os.cpu_count()} logical cores.", "",
       "| | This build | Baseline | Budget (perf-budgets.toml) | |", "| --- | --- | --- | --- | --- |"]
fail = False
for label, key in rows:
    value = new.get(key)
    was = old.get(key, "–") if old else "–"
    target, enforce = budget(key)
    status = ""
    if target is not None:
        if value is None:
            status = "not measured"
            fail = fail or enforce
        elif value > target * slack:
            status = "**over**" if enforce else "over (not enforced)"
            fail = fail or enforce
        else:
            status = "ok"
    out.append(f"| {label} | {value} | {was} | {'' if target is None else target} | {status} |")
out += ["", "The bytes out of an instance (`out_mb_s_at_30`) are measured by the mixed match in web-transport.yml: these bots send nothing."]
if old:
    change = 100 * (new["core_pct"] / old["core_pct"] - 1)
    fail = fail or change > 10
    out += ["", f"CPU per tick against the baseline: {change:+.1f}% (fails above +10%)."]
text = "\n".join(out)
print(text)
if path := os.environ.get("GITHUB_STEP_SUMMARY"):
    with open(path, "a") as f:
        f.write(text + "\n")
sys.exit(fail)
PY
