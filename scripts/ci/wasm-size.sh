#!/usr/bin/env bash
# Prints the raw and gzip size of a .wasm file and adds them to the GitHub job
# summary. Once perf-budgets.toml exists (FATE-20), it fails when the gzip size
# exceeds [web] wasm_gz_mb.
#
# Usage: scripts/ci/wasm-size.sh path/to/file.wasm
set -euo pipefail

wasm=${1:?usage: wasm-size.sh <file.wasm>}
[ -f "$wasm" ] || { echo "no such file: $wasm" >&2; exit 2; }

raw=$(wc -c < "$wasm" | tr -d ' ')
gz=$(gzip -9 -c "$wasm" | wc -c | tr -d ' ')
mb() { awk -v b="$1" 'BEGIN { printf "%.3f", b / 1048576 }'; }

budget=""
budgets_file="$(dirname "$0")/../../perf-budgets.toml"
if [ -f "$budgets_file" ]; then
  budget=$(awk '/^\[web\]/ { s = 1; next } /^\[/ { s = 0 } s && /^wasm_gz_mb/ { gsub(/[^0-9.]/, "", $0); print; exit }' "$budgets_file")
fi

line="$(basename "$wasm"): $(mb "$raw") MB raw, $(mb "$gz") MB gzip"
[ -n "$budget" ] && line="$line (budget $budget MB)"
echo "$line"

if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  {
    echo "### wasm size"
    echo
    echo "| File | Raw | gzip -9 | Budget |"
    echo "| --- | --- | --- | --- |"
    echo "| \`$(basename "$wasm")\` | $(mb "$raw") MB | $(mb "$gz") MB | ${budget:-none yet} |"
  } >> "$GITHUB_STEP_SUMMARY"
fi

if [ -n "$budget" ] && awk -v g="$gz" -v b="$budget" 'BEGIN { exit !(g / 1048576 > b) }'; then
  echo "::error::wasm gzip size $(mb "$gz") MB exceeds the budget of $budget MB"
  exit 1
fi
