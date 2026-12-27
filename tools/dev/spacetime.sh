#!/usr/bin/env bash
# Local SpacetimeDB for fate-meta (FATE-43, ADR 0010). Non-production use,
# which the BSL allows; nothing here touches Maincloud.
#
#   tools/dev/spacetime.sh up       start a local server; publish the dev build and the production build
#   tools/dev/spacetime.sh test     run the fate-meta-spacetime tests against it
#   tools/dev/spacetime.sh bindings regenerate crates/meta-spacetime/src/module_bindings
#   tools/dev/spacetime.sh down     stop the server
#   tools/dev/spacetime.sh publish <server> <database>
#                                   the ONLY way to publish anywhere else: always the
#                                   production build (no dev calls, no fixtures)
#
# The dev build (--features conformance) is only ever published by `up`, and
# only to 127.0.0.1. Its dev calls answer the publisher alone.
#
# The pinned release (v2.19.0) is downloaded once to a shared location,
# $SPACETIME_HOME (default ~/.local/share/spacetime-2.19.0), never per
# worktree. State (keys, CLI config, pid, log) goes to $SPACETIME_STATE
# (default ${TMPDIR:-/tmp}/fate-spacetime). The server runs in memory.
set -euo pipefail

VERSION=2.19.0
HOME_DIR=${SPACETIME_HOME:-$HOME/.local/share/spacetime-$VERSION}
STATE=${SPACETIME_STATE:-${TMPDIR:-/tmp}/fate-spacetime}
PORT=${SPACETIME_PORT:-3010}
DB=${FATE_SPACETIME_DB:-fate-meta-test}
PROD_DB=${FATE_SPACETIME_PROD_DB:-fate-meta-prod}
DUPE_DB=${FATE_SPACETIME_DUPE_DB:-fate-meta-dupe}
URL="http://127.0.0.1:$PORT"
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
WASM="$ROOT/backend/spacetime/target/wasm32-unknown-unknown/release/fate_spacetime_module.wasm"
DEV_WASM="$STATE/fate_spacetime_module.dev.wasm"
PROD_WASM="$STATE/fate_spacetime_module.prod.wasm"
CLI="$HOME_DIR/spacetimedb-cli"

fetch() {
  [ -x "$CLI" ] && return
  case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) asset=spacetime-aarch64-apple-darwin.tar.gz ;;
    Darwin-x86_64) asset=spacetime-x86_64-apple-darwin.tar.gz ;;
    Linux-x86_64) asset=spacetime-x86_64-unknown-linux-gnu.tar.gz ;;
    Linux-aarch64) asset=spacetime-aarch64-unknown-linux-gnu.tar.gz ;;
    *) echo "no SpacetimeDB $VERSION build for $(uname -s)-$(uname -m)" >&2; exit 1 ;;
  esac
  mkdir -p "$HOME_DIR"
  curl -fsSL "https://github.com/clockworklabs/SpacetimeDB/releases/download/v$VERSION/$asset" | tar -xz -C "$HOME_DIR"
  "$CLI" --version | head -1
}

# build dev|prod: builds and copies the wasm to $DEV_WASM or $PROD_WASM.
build() {
  local features=() out=$PROD_WASM
  if [ "$1" = dev ]; then features=(--features conformance); out=$DEV_WASM; fi
  mkdir -p "$STATE"
  (cd "$ROOT/backend/spacetime" && CARGO_PROFILE_RELEASE_DEBUG=0 cargo build --release \
    --target wasm32-unknown-unknown ${features[@]+"${features[@]}"})
  cp "$WASM" "$out"
}

# The publisher's token for the local server (the dev calls and
# register_server answer only the publisher).
owner_token() { sed -n 's/^spacetimedb_token = "\(.*\)"$/\1/p' "$STATE/cli.toml"; }

dev_build_of() { # server db -> prints true/false
  cli sql -s "$1" "$2" "SELECT dev_build FROM build_info" 2>/dev/null | grep -Eo 'true|false' | head -1
}

cli() { "$CLI" --config-path "$STATE/cli.toml" "$@"; }

up() {
  fetch
  mkdir -p "$STATE/data"
  if [ ! -f "$STATE/jwt-priv.pem" ]; then
    openssl ecparam -name prime256v1 -genkey -noout | openssl pkcs8 -topk8 -nocrypt -out "$STATE/jwt-priv.pem"
    openssl ec -in "$STATE/jwt-priv.pem" -pubout -out "$STATE/jwt-pub.pem" 2>/dev/null
  fi
  if ! curl -fs "$URL/v1/ping" >/dev/null 2>&1; then
    "$HOME_DIR/spacetimedb-standalone" start --in-memory --non-interactive \
      --listen-addr "127.0.0.1:$PORT" --data-dir "$STATE/data" \
      --jwt-pub-key-path "$STATE/jwt-pub.pem" --jwt-priv-key-path "$STATE/jwt-priv.pem" \
      >"$STATE/server.log" 2>&1 &
    echo $! >"$STATE/server.pid"
    for _ in $(seq 1 30); do curl -fs "$URL/v1/ping" >/dev/null 2>&1 && break; sleep 0.5; done
  fi
  cli server add --url "$URL" fatelocal --no-fingerprint >/dev/null 2>&1 || true
  cli server set-default fatelocal >/dev/null
  build dev
  cli publish -s fatelocal -b "$DEV_WASM" "$DB" -y --delete-data=always
  cli publish -s fatelocal -b "$DEV_WASM" "$DUPE_DB" -y --delete-data=always
  build prod
  cli publish -s fatelocal -b "$PROD_WASM" "$PROD_DB" -y --delete-data=always
  [ "$(dev_build_of fatelocal "$PROD_DB")" = false ] || { echo "$PROD_DB is not a production build" >&2; exit 1; }
  echo "SpacetimeDB $VERSION at $URL: $DB and $DUPE_DB (dev build), $PROD_DB (production build)"
}

case "${1:-}" in
  up) up ;;
  test)
    FATE_SPACETIME_URL=$URL FATE_SPACETIME_DB=$DB FATE_SPACETIME_PROD_DB=$PROD_DB FATE_SPACETIME_DUPE_DB=$DUPE_DB \
      FATE_SPACETIME_OWNER_TOKEN=$(owner_token) \
      cargo test -p fate-meta-spacetime -- --nocapture --test-threads 1 ;;
  publish)
    server=${2:?usage: publish <server> <database>}; db=${3:?usage: publish <server> <database>}
    fetch
    build prod
    cli publish -s "$server" -b "$PROD_WASM" "$db"
    flag=$(dev_build_of "$server" "$db")
    if [ "$flag" != false ]; then
      echo "refusing: $server/$db reports dev_build=${flag:-unknown}" >&2; exit 1
    fi
    echo "published the production build to $server/$db" ;;
  bindings)
    fetch; build dev
    rm -rf "$ROOT/crates/meta-spacetime/src/module_bindings"
    cli generate -l rust -o "$ROOT/crates/meta-spacetime/src/module_bindings" -b "$DEV_WASM" -y --no-config
    (cd "$ROOT" && cargo fmt -p fate-meta-spacetime) ;;
  down)
    if [ -f "$STATE/server.pid" ]; then kill "$(cat "$STATE/server.pid")" 2>/dev/null || true; rm -f "$STATE/server.pid"; fi ;;
  *) sed -n 2,19p "$0"; exit 1 ;;
esac
