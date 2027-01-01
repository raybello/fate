#!/usr/bin/env bash
# Local SpacetimeDB for fate-meta (FATE-43, ADR 0010). Non-production use,
# which the BSL allows; nothing here touches Maincloud.
#
#   tools/dev/spacetime.sh up       start a local server; publish the dev build and the production build
#   tools/dev/spacetime.sh test     run the fate-meta-spacetime tests against it
#   tools/dev/spacetime.sh bindings regenerate crates/meta-spacetime/src/module_bindings
#   tools/dev/spacetime.sh allow-issuer <url> [audience...]
#                                   allow an identity provider's tokens on the dev database
#                                   (FATE-99; the publisher's call)
#   tools/dev/spacetime.sh match-loop
#                                   the match loop (FATE-60) on the production build:
#                                   orchestrator, activity server and two clients
#   tools/dev/spacetime.sh down     stop the server
#   tools/dev/spacetime.sh restart-test
#                                   the backend restart test (FATE-53): a second,
#                                   persistent server (on disk, port $PERSIST_PORT) with the
#                                   production build, a scripted session, the server stopped and
#                                   started again, and the session checked; needs `up` first
#   tools/dev/spacetime.sh persist-up [--publish] | persist-down
#                                   start or stop that persistent server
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
PERSIST_PORT=${SPACETIME_PERSIST_PORT:-3011}
PERSIST_URL="http://127.0.0.1:$PERSIST_PORT"
RESTART_DB=${FATE_SPACETIME_RESTART_DB:-fate-meta-restart}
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

# The persistent server: the same keys as `up`, its data on disk under
# $STATE/persist, so a restart keeps the databases.
persist_up() {
  fetch
  [ -f "$STATE/jwt-priv.pem" ] || { echo "run tools/dev/spacetime.sh up first" >&2; exit 1; }
  mkdir -p "$STATE/persist"
  if ! curl -fs "$PERSIST_URL/v1/ping" >/dev/null 2>&1; then
    "$HOME_DIR/spacetimedb-standalone" start --non-interactive \
      --listen-addr "127.0.0.1:$PERSIST_PORT" --data-dir "$STATE/persist" \
      --jwt-pub-key-path "$STATE/jwt-pub.pem" --jwt-priv-key-path "$STATE/jwt-priv.pem" \
      >>"$STATE/persist.log" 2>&1 &
    echo $! >"$STATE/persist.pid"
    for _ in $(seq 1 60); do curl -fs "$PERSIST_URL/v1/ping" >/dev/null 2>&1 && break; sleep 0.5; done
  fi
  if [ "${1:-}" = --publish ]; then
    cli server add --url "$PERSIST_URL" fatepersist --no-fingerprint >/dev/null 2>&1 || true
    # The production build: the game's content (the dev build runs the
    # conformance fixtures).
    [ -f "$PROD_WASM" ] || build prod
    cli publish -s fatepersist -b "$PROD_WASM" "$RESTART_DB" -y --delete-data=always
  fi
}

persist_down() {
  if [ -f "$STATE/persist.pid" ]; then
    pid=$(cat "$STATE/persist.pid")
    kill "$pid" 2>/dev/null || true
    for _ in $(seq 1 40); do kill -0 "$pid" 2>/dev/null || break; sleep 0.25; done
    rm -f "$STATE/persist.pid"
  fi
}

case "${1:-}" in
  up) up ;;
  fetch) fetch ;; # the pinned release only (scripts/playtest-host.sh)
  persist-up) persist_up "${2:-}" ;;
  persist-down) persist_down ;;
  restart-test)
    persist_down
    rm -rf "$STATE/persist"
    persist_up --publish
    status=0
    FATE_SPACETIME_RESTART_URL=$PERSIST_URL FATE_SPACETIME_RESTART_DB=$RESTART_DB \
      FATE_SPACETIME_OWNER_TOKEN=$(owner_token) FATE_SPACETIME_SCRIPT="$ROOT/tools/dev/spacetime.sh" \
      cargo test -p fate-meta-spacetime --test restart -- --nocapture || status=$?
    persist_down
    exit $status ;;
  test)
    FATE_SPACETIME_URL=$URL FATE_SPACETIME_DB=$DB FATE_SPACETIME_PROD_DB=$PROD_DB FATE_SPACETIME_DUPE_DB=$DUPE_DB \
      FATE_SPACETIME_OWNER_TOKEN=$(owner_token) \
      cargo test -p fate-meta-spacetime -- --nocapture --test-threads 1 ;;
  match-loop)
    # FATE-60: the match loop end to end on the production build, the
    # orchestrator, a real fate-server-activity and two SpacetimeDB clients.
    FATE_SPACETIME_URL=$URL FATE_SPACETIME_PROD_DB=$PROD_DB FATE_SPACETIME_OWNER_TOKEN=$(owner_token) \
      cargo --config 'profile.dev.package."*".opt-level=2' test -p fate-server-activity \
        --test match_loop the_loop_on_spacetimedb -- --nocapture ;;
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
  allow-issuer)
    # The issuer, and each audience its tokens may have (FATE-99): the dev
    # provider's is `fate`.
    [ -n "${2:-}" ] || { echo "usage: $0 allow-issuer <issuer url> [audience...]" >&2; exit 2; }
    iss=$2; shift 2
    cli call -s fatelocal -y "$DB" allow_issuer "\"$iss\"" true
    for aud in "${@:-fate}"; do
      cli call -s fatelocal -y "$DB" allow_issuer "\"$iss\\n$aud\"" true
    done ;;
  down)
    if [ -f "$STATE/server.pid" ]; then kill "$(cat "$STATE/server.pid")" 2>/dev/null || true; rm -f "$STATE/server.pid"; fi ;;
  *) sed -n 2,22p "$0"; exit 1 ;;
esac
