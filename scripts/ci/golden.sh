#!/usr/bin/env bash
# Replays every tests/golden/*.fatereplay and checks it against its .hashes
# file. Any mismatch fails the job with the first diverging tick and a note
# that changing golden hashes needs owner review.
#
# Usage: scripts/ci/golden.sh [path/to/fate-sim-run]
set -uo pipefail

bin=${1:-target/release/fate-sim-run}
shopt -s nullglob
replays=(tests/golden/*.fatereplay)
[ ${#replays[@]} -gt 0 ] || { echo "no golden replays found"; exit 1; }

fail=0
rows=""
for replay in "${replays[@]}"; do
  hashes=${replay%.fatereplay}.hashes
  name=$(basename "$replay" .fatereplay)
  if [ ! -f "$hashes" ]; then
    echo "::error file=$replay::missing $hashes"
    rows+="| \`$name\` | missing .hashes | ❌ |\n"
    fail=1
    continue
  fi
  if out=$("$bin" --replay "$replay" --check "$hashes" 2>&1); then
    echo "$out"
    rows+="| \`$name\` | $(grep -c . "$hashes") hashes | ✅ match |\n"
  else
    echo "$out"
    tick=$(sed -n 's/.*diverges at tick \([0-9]*\).*/\1/p' <<<"$out" | head -1)
    echo "::error file=$hashes::Golden replay $name diverged at tick ${tick:-?}. Changing golden hashes needs owner review: if intended, regenerate with 'fate-sim-run --replay $replay --write-hashes' and add the needs-owner label to the Plane item and the PR."
    rows+="| \`$name\` | first divergence at tick ${tick:-?} | ❌ needs owner review |\n"
    fail=1
  fi
done

if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  {
    echo "### Golden replays"
    echo
    echo "| Replay | Result | Status |"
    echo "| --- | --- | --- |"
    printf "%b" "$rows"
    if [ $fail -ne 0 ]; then
      echo
      echo "> **Golden hashes changed. This needs the owner's review.** Regenerate with \`fate-sim-run --replay <file> --write-hashes\` only if the change is intended, and add the \`needs-owner\` label."
    fi
  } >> "$GITHUB_STEP_SUMMARY"
fi
exit $fail
