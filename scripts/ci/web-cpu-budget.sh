#!/usr/bin/env bash
# Measures web main-thread CPU frame time (p95, ms) in headless Chromium on
# `world.sandbox` and `activity.scrapyard_brawl` (12 vehicles) and checks
# against [web] budgets in perf-budgets.toml via `fate-tools budget-check`.
#
# Usage: scripts/ci/web-cpu-budget.sh [dist-dir] [out-dir]
set -euo pipefail
cd "$(dirname "$0")/../.."

dist=${1:-dist/web}
out=${2:-web-cpu-out}
port=${WEB_CPU_PORT:-18089}

if [ ! -f "$dist/index.html" ]; then
  echo "error: $dist/index.html not found; run scripts/web-build.sh first." >&2
  exit 1
fi

mkdir -p "$out"
python3 scripts/devserve.py --dir "$dist" --port "$port" >"$out/devserve.log" 2>&1 &
srv=$!
trap 'kill "$srv" 2>/dev/null || true' EXIT
sleep 1

node scripts/perf-web.mjs "$out" \
  --url "http://127.0.0.1:$port/" \
  --scenes sandbox,scrapyard_brawl \
  --seconds "${WEB_CPU_SECONDS:-15}" \
  --summary "$out/web-cpu.json"

tools_bin="${FATE_TOOLS_BIN:-target/release/fate-tools}"
if [ -x "$tools_bin" ]; then
  "$tools_bin" budget-check "$out/web-cpu.json" perf-budgets.toml \
    web.sandbox_cpu_p95_ms \
    web.brawl_cpu_p95_ms=scrapyard_brawl_cpu_p95_ms
else
  cargo run --release -q -p fate-tools --bin fate-tools -- \
    budget-check "$out/web-cpu.json" perf-budgets.toml \
    web.sandbox_cpu_p95_ms \
    web.brawl_cpu_p95_ms=scrapyard_brawl_cpu_p95_ms
fi
