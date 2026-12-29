#!/usr/bin/env bash
# Downloads artefact $1 of this workflow run into $2, waiting up to $3
# minutes (default 20) for another job of the run to upload it (FATE-145:
# linux-release does not wait for the whole wasm job, only for its upload).
# Needs GH_TOKEN with actions: read.
set -euo pipefail
name=$1 dest=$2 limit=${3:-20}
deadline=$(( $(date +%s) + limit * 60 ))
while :; do
  id=$(gh api "repos/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID/artifacts" \
    -q ".artifacts[] | select(.name == \"$name\") | .id" 2>/dev/null | head -1 || true)
  if [ -n "$id" ]; then
    mkdir -p "$dest"
    gh api "repos/$GITHUB_REPOSITORY/actions/artifacts/$id/zip" > "$RUNNER_TEMP/$name.zip"
    unzip -q -o "$RUNNER_TEMP/$name.zip" -d "$dest"
    rm -f "$RUNNER_TEMP/$name.zip"
    echo "downloaded $name ($id) into $dest"
    exit 0
  fi
  if [ "$(date +%s)" -ge "$deadline" ]; then
    echo "artefact $name did not appear within $limit min" >&2
    exit 1
  fi
  sleep 20
done
