#!/usr/bin/env bash
# The Fate dev stack (FATE-65, docs/guides/dev-stack.md; docker-compose.dev.yml).
#
#   scripts/dev-stack.sh up     # build the images and start the stack
#   scripts/dev-stack.sh test   # a bot match end to end, then down
#   scripts/dev-stack.sh down   # stop and drop every volume
#
# `test`: the activity server plays a short bot match (FATE_DEV_TICKS, 1800 by
# default), records it as a match replay and uploads it to the stack's S3
# store; the replay is then read back from the bucket and re-simulated with
# `fate-tools replay verify`. Exits non-zero if any step fails.
# JOBS (default 2) caps cargo inside the image builds.
set -euo pipefail
cd "$(dirname "$0")/.."
compose() { docker compose -f docker-compose.dev.yml "$@"; }
export JOBS=${JOBS:-2}
# The classic builder: bake fails when stdin is closed (CI, background runs).
export COMPOSE_BAKE=${COMPOSE_BAKE:-false}

up() {
  compose build --build-arg "JOBS=$JOBS"
  compose up -d spacetimedb s3 s3-init keys-init orchestrator caddy
  compose up -d --wait spacetimedb s3
}

case "${1:-}" in
  up) up ;;
  down) compose down -v --remove-orphans ;;
  test)
    trap 'compose logs --no-color --tail 80 > dev-stack.log 2>&1 || true; compose down -v --remove-orphans >/dev/null 2>&1 || true' EXIT
    up
    # The bot match: runs to its tick limit, records, uploads, exits.
    compose run --rm activity | tee dev-stack-match.json
    grep -q '"replay_upload": "uploaded: ' dev-stack-match.json \
      || { echo "the replay was not uploaded" >&2; exit 1; }
    key=$(sed -n 's/.*"replay_upload": "uploaded: fate-replays\/\([^"]*\)".*/\1/p' dev-stack-match.json)
    echo "replay at s3://fate-replays/$key"
    # Read it back from the bucket and re-simulate it.
    compose run --rm --entrypoint /bin/sh -e KEY="$key" -v "$PWD:/out" s3-init -c \
      'aws --endpoint-url http://s3:9000 s3 cp "s3://fate-replays/$KEY" /out/dev-stack.fatereplay'
    compose run --rm -v "$PWD:/out" --entrypoint fate-tools activity replay verify /out/dev-stack.fatereplay
    compose run --rm --entrypoint /bin/sh s3-init -c \
      'aws --endpoint-url http://s3:9000 s3api get-bucket-lifecycle-configuration --bucket fate-replays'
    echo "dev stack: ok"
    ;;
  *) sed -n 2,13p "$0"; exit 2 ;;
esac
