#!/usr/bin/env bash
# Local SpacetimeDB for fate-meta (FATE-43, ADR 0010). Non-production use,
# which the BSL allows; nothing here touches Maincloud.
#
#   tools/dev/spacetime.sh up       start a standalone server and publish the conformance build
#   tools/dev/spacetime.sh test     run the fate-meta-spacetime tests against it
#   tools/dev/spacetime.sh bindings regenerate crates/meta-spacetime/src/module_bindings
#   tools/dev/spacetime.sh down     stop the server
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
URL="http://127.0.0.1:$PORT"
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
WASM="$ROOT/backend/spacetime/target/wasm32-unknown-unknown/release/fate_spacetime_module.wasm"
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

build() {
  (cd "$ROOT/backend/spacetime" && CARGO_PROFILE_RELEASE_DEBUG=0 cargo build --release \
    --target wasm32-unknown-unknown --features conformance)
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
  build
  cli publish -s fatelocal -b "$WASM" "$DB" -y --delete-data=always
  echo "SpacetimeDB $VERSION at $URL, database $DB"
  echo "export FATE_SPACETIME_URL=$URL FATE_SPACETIME_DB=$DB"
}

case "${1:-}" in
  up) up ;;
  test)
    FATE_SPACETIME_URL=$URL FATE_SPACETIME_DB=$DB cargo test -p fate-meta-spacetime -- --nocapture --test-threads 1 ;;
  bindings)
    fetch; build
    rm -rf "$ROOT/crates/meta-spacetime/src/module_bindings"
    cli generate -l rust -o "$ROOT/crates/meta-spacetime/src/module_bindings" -b "$WASM" -y --no-config
    (cd "$ROOT" && cargo fmt -p fate-meta-spacetime) ;;
  down)
    if [ -f "$STATE/server.pid" ]; then kill "$(cat "$STATE/server.pid")" 2>/dev/null || true; rm -f "$STATE/server.pid"; fi ;;
  *) sed -n 2,13p "$0"; exit 1 ;;
esac
