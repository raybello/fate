#!/usr/bin/env bash
# Runs the sign-in end-to-end test (FATE-99) locally or in CI:
#   1. a local SpacetimeDB with the dev module (tools/dev/spacetime.sh up),
#   2. the dev identity provider (fate-auth --dev) on 127.0.0.1:8090, allowed
#      on the dev database,
#   3. the packaged web build (scripts/web-play-package.sh from dist/web)
#      served with COOP/COEP on 127.0.0.1:8085,
#   4. scripts/web-sign-in.mjs in headless Chrome.
#
#   scripts/web-sign-in.sh [dist/web]
#
# Needs a web build in dist/web (scripts/web-build.sh), playwright-core
# (PLAYWRIGHT_DIR) and a Chromium. Leaves the SpacetimeDB server running
# (tools/dev/spacetime.sh down stops it); stops the provider and the web
# server it started.
set -euo pipefail
cd "$(dirname "$0")/.."

web=${1:-dist/web}
port=${SPACETIME_PORT:-3010}
db=${FATE_SPACETIME_DB:-fate-meta-test}
tmp=$(mktemp -d)
pids=()
trap 'kill "${pids[@]}" 2>/dev/null || true; rm -rf "$tmp"' EXIT

tools/dev/spacetime.sh up
cargo build -q -p fate-auth --bin fate-auth
target/debug/fate-auth --dev --listen 127.0.0.1:8090 --key "$tmp/dev-oidc.pk8" &
pids+=($!)
for _ in $(seq 50); do
  curl -sf http://127.0.0.1:8090/jwks.json >/dev/null && break
  sleep 0.1
done
tools/dev/spacetime.sh allow-issuer http://127.0.0.1:8090

scripts/web-play-package.sh "$web" "$tmp/site/play" >/dev/null
python3 scripts/devserve.py --dir "$tmp/site" --port 8085 --host 127.0.0.1 2>/dev/null &
pids+=($!)
sleep 1

node scripts/web-sign-in.mjs --url http://127.0.0.1:8085/play/ \
  --meta "http://127.0.0.1:$port" --db "$db" --issuer http://127.0.0.1:8090
