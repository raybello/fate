#!/bin/sh
# Starts SpacetimeDB, publishes the Fate module as `fate-meta`, and writes the
# publisher's token to /shared/owner.token for the stack's keys-init (which
# registers the server keys) and the admin tools. The data lives in memory:
# the dev stack starts fresh every time.
set -eu
S=/opt/spacetime
mkdir -p /state /shared
openssl ecparam -name prime256v1 -genkey -noout | openssl pkcs8 -topk8 -nocrypt -out /state/jwt-priv.pem
openssl ec -in /state/jwt-priv.pem -pubout -out /state/jwt-pub.pem 2>/dev/null
"$S/spacetimedb-standalone" start --in-memory --non-interactive --listen-addr 0.0.0.0:3000 \
  --data-dir /state/data --jwt-pub-key-path /state/jwt-pub.pem --jwt-priv-key-path /state/jwt-priv.pem &
pid=$!
for _ in $(seq 60); do curl -fs http://127.0.0.1:3000/v1/ping >/dev/null && break; sleep 0.5; done
cli() { "$S/spacetimedb-cli" --config-path /state/cli.toml "$@"; }
cli server add --url http://127.0.0.1:3000 local --no-fingerprint >/dev/null 2>&1 || true
cli server set-default local >/dev/null
cli publish -s local -b /opt/fate.wasm fate-meta -y --delete-data=always
sed -n 's/^spacetimedb_token = "\(.*\)"$/\1/p' /state/cli.toml > /shared/owner.token
touch /shared/ready
echo "SpacetimeDB ready: database fate-meta"
wait "$pid"
