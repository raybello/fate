#!/usr/bin/env bash
# Prints the raw and gzip size of a .wasm file and adds them to the GitHub job
# summary. Once perf-budgets.toml exists (FATE-20), it fails when the gzip size
# exceeds [web] wasm_gz_mb.
#
# Usage: scripts/ci/wasm-size.sh [--report] path/to/file.wasm
#   --report  no budget: for a module the page loads on demand, which is not
#             part of the first download (fate_lobby_web, FATE-60)
set -euo pipefail

report=0
[ "${1:-}" = "--report" ] && { report=1; shift; }
wasm=${1:?usage: wasm-size.sh [--report] <file.wasm>}
[ -f "$wasm" ] || { echo "no such file: $wasm" >&2; exit 2; }

raw=$(wc -c < "$wasm" | tr -d ' ')
gz=$(gzip -9 -c "$wasm" | wc -c | tr -d ' ')
# Brotli, for spec 07b's 8 MB core-wasm budget (FATE-65), when the runner has it.
br=""
command -v brotli >/dev/null 2>&1 && br=$(brotli -q 11 -c "$wasm" | wc -c | tr -d ' ')
mb() { awk -v b="$1" 'BEGIN { printf "%.3f", b / 1048576 }'; }

budget=""
enforce=1
budgets_file="$(dirname "$0")/../../perf-budgets.toml"
if [ "$report" = 0 ] && [ -f "$budgets_file" ]; then
  # Either `wasm_gz_mb = N` or `wasm_gz_mb = { value = N, enforce = false }`.
  entry=$(awk '/^\[web\]/ { s = 1; next } /^\[/ { s = 0 } s && /^wasm_gz_mb/ { print; exit }' "$budgets_file")
  if [ -n "$entry" ]; then
    if [[ $entry == *"{"* ]]; then
      budget=$(sed -n 's/.*value *= *\([0-9.]*\).*/\1/p' <<<"$entry")
      [[ $entry == *"enforce = false"* || $entry == *"enforce=false"* ]] && enforce=0
    else
      budget=$(sed -n 's/^wasm_gz_mb *= *\([0-9.]*\).*/\1/p' <<<"$entry")
    fi
  fi
fi

line="$(basename "$wasm"): $(mb "$raw") MB raw, $(mb "$gz") MB gzip"
[ -n "$br" ] && line="$line, $(mb "$br") MB brotli"
[ -n "$budget" ] && line="$line (budget $budget MB)"
echo "$line"

if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  {
    echo "### wasm size"
    echo
    echo "| File | Raw | gzip -9 | brotli -q 11 | Budget |"
    echo "| --- | --- | --- | --- | --- |"
    echo "| \`$(basename "$wasm")\` | $(mb "$raw") MB | $(mb "$gz") MB | $([ -n "$br" ] && mb "$br" || echo "no brotli") | ${budget:-none yet} |"
  } >> "$GITHUB_STEP_SUMMARY"
fi

if [ -n "$budget" ] && awk -v g="$gz" -v b="$budget" 'BEGIN { exit !(g / 1048576 > b) }'; then
  if [ "$enforce" = 1 ]; then
    echo "::error::wasm gzip size $(mb "$gz") MB exceeds the budget of $budget MB"
    exit 1
  fi
  echo "::warning::wasm gzip size $(mb "$gz") MB exceeds the budget of $budget MB (not enforced)"
fi
