#!/usr/bin/env bash
# Hosts a Phase 3 playtest on this machine (gate row 7): the meta store, the
# orchestrator, and the activity servers it starts, with everything the
# session leaves behind in one folder.
#
#   scripts/playtest-host.sh up [options]   build, start, and print how to join
#   scripts/playtest-host.sh status         what is running, and how to join
#   scripts/playtest-host.sh down [--force] stop, and finish the session folder;
#                                           refuses while a match runs unless --force
#
# Options of `up`:
#   --host ADDR       the address testers reach this machine at
#                     (default: its address on the local network)
#   --players N       a match waits for N players, or 60 s (default 12)
#   --web-store URL   an https:// address that leads to the store here; adds a
#                     link for browser testers
#   --public DOMAIN   browser testers anywhere: starts the local Caddy and this
#                     playtest's own Cloudflare Tunnel (never Plane's), and
#                     puts https://fate-store.DOMAIN and
#                     wss://fate-play.DOMAIN/m/<port>/play-ws in the link
#                     (ADR 0018). --public localhost is the stand-in: Caddy
#                     with its own dev CA on https://fate-*.localhost:8443,
#                     no tunnel
#   --tunnel ID       the tunnel's id (default $FATE_TUNNEL_ID); its
#                     credentials are ~/.cloudflared/ID.json
#   --bin-dir DIR     use the fate-tools and fate-server-activity in DIR
#                     instead of building them
#
# Every session starts with an empty store: no items, no ratings, and nobody
# still queued from last time. Testers keep their sign-in, because the keys
# behind it are kept.
#
# The guide is docs/playtests/phase3-guide.md. Folders, under $FATE_PLAYTESTS
# (default ~/fate-playtests):
#
#   <date-time>/   one session: join.txt, session.txt, balance.md, players.csv,
#                  logs/, replays/, reports/, spool/, feedback/. No keys in it.
#   .host/         the store's data and every secret key. Never share it.
#
# Caddy and cloudflared need to be on PATH for --public; the guide has the
# owner's one-off commands for the tunnel and its DNS names.
#
# The store listens on every network interface over plain HTTP. Use it on a
# network you trust, or a VPN; never forward its port to the internet.
set -euo pipefail
export NO_COLOR=1 # the logs are files

ROOT=$(cd "$(dirname "$0")/.." && pwd)
BASE=${FATE_PLAYTESTS:-$HOME/fate-playtests}
HOST_DIR=$BASE/.host
PORT=${FATE_PLAYTEST_PORT:-3012}
DB=fate-meta
URL=http://127.0.0.1:$PORT
WEB_PAGE=https://fate.raymondbello11.workers.dev/play/
SPACETIME=${SPACETIME_HOME:-$HOME/.local/share/spacetime-2.19.0}
export SPACETIME_STATE=$HOST_DIR/store

die() { echo "playtest-host: $*" >&2; exit 1; }
say() { echo "== $*"; }

# running PIDFILE NAME: the process is alive and still the program we started.
running() {
  [ -f "$1" ] && ps -p "$(cat "$1")" -o command= 2>/dev/null | grep -q "$2"
}

stop() { # PIDFILE NAME
  if running "$1" "$2"; then
    local pid; pid=$(cat "$1")
    kill "$pid" 2>/dev/null || true
    for _ in $(seq 1 40); do kill -0 "$pid" 2>/dev/null || break; sleep 0.25; done
  fi
  rm -f "$1"
}

session() { cat "$HOST_DIR/session" 2>/dev/null || true; }

live_matches() { # prints the match ids that are still running
  local f
  for f in "$HOST_DIR"/matches/*.pid; do
    if running "$f" fate-server-activity; then basename "$f" .pid; fi
  done
}

lan_address() {
  case "$(uname -s)" in
    Darwin) ipconfig getifaddr "$(route -n get default 2>/dev/null | awk '/interface:/{print $2}')" 2>/dev/null ;;
    *) hostname -I 2>/dev/null | awk '{print $1}' ;;
  esac
}

secret_key() { # FILE: 64 hexadecimal digits, made once
  [ -f "$1" ] || (umask 077; openssl rand -hex 32 >"$1")
}

start_store() {
  "$ROOT/tools/dev/spacetime.sh" fetch
  local s=$SPACETIME_STATE
  mkdir -p "$s/data"
  if [ ! -f "$s/jwt-pub.pem" ]; then
    openssl ecparam -name prime256v1 -genkey -noout | openssl pkcs8 -topk8 -nocrypt -out "$s/jwt-priv.pem"
    openssl ec -in "$s/jwt-priv.pem" -pubout -out "$s/jwt-pub.pem" 2>/dev/null
  fi
  curl -fs "$URL/v1/ping" >/dev/null 2>&1 && die "port $PORT is taken; set FATE_PLAYTEST_PORT"
  nohup "$SPACETIME/spacetimedb-standalone" start --non-interactive \
    --listen-addr "0.0.0.0:$PORT" --data-dir "$s/data" \
    --jwt-pub-key-path "$s/jwt-pub.pem" --jwt-priv-key-path "$s/jwt-priv.pem" \
    >"$SESSION/logs/store.log" 2>&1 </dev/null &
  echo $! >"$HOST_DIR/store.pid"
  for _ in $(seq 1 60); do curl -fs "$URL/v1/ping" >/dev/null 2>&1 && break; sleep 0.5; done
  curl -fs "$URL/v1/ping" >/dev/null || die "the store did not start: $SESSION/logs/store.log"
  store_cli server add --url "$URL" "playtest-$PORT" --no-fingerprint >/dev/null 2>&1 || true
  # The publisher is an identity of this store's own, never a spacetimedb.com
  # login.
  grep -q '^spacetimedb_token' "$s/cli.toml" ||
    store_cli login --server-issued-login "playtest-$PORT" >/dev/null
  # Always the production build.
  "$ROOT/tools/dev/spacetime.sh" publish "playtest-$PORT" "$DB" ||
    die "the store refused this build's module"
  # The sign-in provider (FATE-99, docs/guides/sign-in-provider.md): its
  # issuer exactly as its id_tokens' `iss` says, Auth0's with the slash.
  # Its tokens count only for the game's two applications, whose client ids
  # are their audience.
  if [ -n "${FATE_OIDC_ISSUER:-}" ]; then
    [ -n "${FATE_OIDC_WEB_CLIENT:-}" ] && [ -n "${FATE_OIDC_DESKTOP_CLIENT:-}" ] ||
      die "FATE_OIDC_ISSUER needs FATE_OIDC_WEB_CLIENT and FATE_OIDC_DESKTOP_CLIENT too"
    for key in "$FATE_OIDC_ISSUER" "$FATE_OIDC_ISSUER\\n$FATE_OIDC_WEB_CLIENT" \
      "$FATE_OIDC_ISSUER\\n$FATE_OIDC_DESKTOP_CLIENT"; do
      store_cli call -s "playtest-$PORT" -y "$DB" allow_issuer "\"$key\"" true >/dev/null ||
        die "the store refused allow_issuer $key"
    done
  fi
}

store_cli() { "$SPACETIME/spacetimedb-cli" --config-path "$SPACETIME_STATE/cli.toml" "$@"; }

# The orchestrator starts this in place of fate-server-activity, so that each
# match leaves a replay, a log and a report. `exec` keeps the process id, which
# is the one the orchestrator stops.
write_wrapper() {
  local ticks=
  # Older servers do not log their ticks.
  case "$("$BIN/fate-server-activity" --help 2>&1)" in
    *--tick-log*) ticks="--tick-log \"$SESSION/logs/match-\$match.ticks.csv\"" ;;
  esac
  cat >"$HOST_DIR/server.sh" <<W
#!/usr/bin/env bash
match=unknown previous=
for a in "\$@"; do
  [ "\$previous" = --match-id ] && match=\$a
  previous=\$a
done
echo \$\$ >"$HOST_DIR/matches/\$match.pid"
exec "$BIN/fate-server-activity" "\$@" \\
  --record "$SESSION/replays/match-\$match.fatereplay" \\
  $ticks >"$SESSION/reports/match-\$match.json" 2>"$SESSION/logs/match-\$match.log"
W
  chmod +x "$HOST_DIR/server.sh"
}

join_text() {
  local hash
  hash=$(openssl x509 -in "$HOST_DIR/cert.pem" -outform der | openssl dgst -sha256 -r | cut -d' ' -f1)
  cat <<J
Fate playtest, build $COMMIT

Desktop: use the build of $COMMIT, and start it with these options
(put your own name in place of NAME, 3 to 20 characters):

  --menu --meta-url http://$HOST:$PORT --meta-db $DB --join-hash $hash --join-token NAME

  macOS    Fate.app/Contents/MacOS/Fate <options>
  Windows  "Play Fate.bat" <options>
  Linux    ./play.sh <options>

J
  if [ -n "$PUBLIC" ]; then
    local store ws
    store=$(urlencode "$WEB_STORE")
    ws=$(urlencode "$PUBLIC_WS")
    cat <<J
Browser, from anywhere: open this link (put your own name in place of NAME):

  $WEB_PAGE?menu=title&meta=$store&db=$DB&token=NAME&ws_url=$ws&wt=0

J
  elif [ -n "$WEB_STORE" ]; then
    local store
    store=$(urlencode "$WEB_STORE")
    cat <<J
Browser: open this link (put your own name in place of NAME):

  $WEB_PAGE?menu=title&meta=$store&db=$DB&hash=$hash&token=NAME

J
  else
    echo "Browser: not in this session (the host gave no --web-store)."
    echo
  fi
  echo "Then choose Play online. The guide: docs/playtests/phase3-guide.md"
}

urlencode() { python3 -c 'import sys, urllib.parse as u; print(u.quote(sys.argv[1], safe=""))' "$1"; }

# The public front for browser testers (ADR 0018): Caddy routes
# fate-store.DOMAIN to the store and fate-play.DOMAIN/m/<port>/play-ws to a
# match's WebSocket listener; the tunnel brings both names here.
start_public() {
  command -v caddy >/dev/null || die "--public needs caddy on PATH (brew install caddy)"
  local tls='' bind=127.0.0.1 port=${FATE_PLAYTEST_CADDY_PORT:-8088} scheme=http
  if [ "$PUBLIC" = localhost ]; then
    tls='tls internal' port=${FATE_PLAYTEST_CADDY_PORT:-8443} scheme=https
    WEB_STORE=https://fate-store.localhost:$port
    PUBLIC_WS="wss://fate-play.localhost:$port/m/{ws_port}/play-ws"
  else
    command -v cloudflared >/dev/null || die "--public needs cloudflared on PATH"
    [ -n "$TUNNEL" ] || die "--public needs the tunnel's id: --tunnel ID or FATE_TUNNEL_ID (see the guide)"
    local creds=$HOME/.cloudflared/$TUNNEL.json
    [ -f "$creds" ] || die "no $creds: the owner creates the tunnel first (see the guide)"
    sed -e "s|\${TUNNEL_ID}|$TUNNEL|" -e "s|\${CREDENTIALS}|$creds|" \
      -e "s|\${DOMAIN}|$PUBLIC|g" -e "s|\${CADDY_PORT}|$port|g" \
      "$ROOT/tools/playtest/cloudflared.yml" >"$HOST_DIR/cloudflared.yml"
    WEB_STORE=https://fate-store.$PUBLIC
    PUBLIC_WS="wss://fate-play.$PUBLIC/m/{ws_port}/play-ws"
  fi
  local site=$scheme://fate-%s.$PUBLIC:$port
  # shellcheck disable=SC2059
  FATE_STORE_SITE=$(printf "$site" store) FATE_PLAY_SITE=$(printf "$site" play) \
    FATE_STORE_PORT=$PORT FATE_STORE_DB=$DB FATE_TLS=$tls FATE_BIND=$bind FATE_CADDY_DATA=$HOST_DIR/caddy \
    nohup caddy run --config "$ROOT/tools/playtest/Caddyfile" --adapter caddyfile \
    >"$SESSION/logs/caddy.log" 2>&1 </dev/null &
  echo $! >"$HOST_DIR/caddy.pid"
  if [ "$PUBLIC" != localhost ]; then
    # Its own config file and process; the Plane tunnel's are not read.
    nohup cloudflared tunnel --no-autoupdate --config "$HOST_DIR/cloudflared.yml" run "$TUNNEL" \
      >"$SESSION/logs/tunnel.log" 2>&1 </dev/null &
    echo $! >"$HOST_DIR/tunnel.pid"
  fi
  local ok=
  for _ in $(seq 1 60); do
    curl -fsk "$WEB_STORE/v1/ping" >/dev/null 2>&1 && { ok=1; break; }
    sleep 0.5
  done
  [ -n "$ok" ] || die "$WEB_STORE does not answer: $SESSION/logs/caddy.log and tunnel.log"
}

stop_public() {
  stop "$HOST_DIR/tunnel.pid" cloudflared
  stop "$HOST_DIR/caddy.pid" caddy
}

undo() { # a failed `up` leaves nothing running
  local status=$?
  [ $status -eq 0 ] && return
  stop "$HOST_DIR/orchestrator.pid" fate-tools
  stop_public
  stop "$HOST_DIR/store.pid" spacetimedb-standalone
  rm -f "$HOST_DIR/session"
  echo "playtest-host: up failed; what it logged is in ${SESSION:-$BASE}" >&2
}

up() {
  HOST='' PLAYERS=12 WEB_STORE='' BIN='' PUBLIC='' PUBLIC_WS='' TUNNEL=${FATE_TUNNEL_ID:-}
  while [ $# -gt 0 ]; do
    case "$1" in
      --host) HOST=${2:?--host needs an address}; shift ;;
      --players) PLAYERS=${2:?--players needs a number}; shift ;;
      --web-store) WEB_STORE=${2:?--web-store needs a URL}; shift ;;
      --public) PUBLIC=${2:?--public needs a domain}; shift ;;
      --tunnel) TUNNEL=${2:?--tunnel needs an id}; shift ;;
      --bin-dir) BIN=$(cd "${2:?--bin-dir needs a folder}" && pwd); shift ;;
      *) die "unknown option $1" ;;
    esac
    shift
  done
  case "$PLAYERS" in ''|*[!0-9]*) die "--players needs a number" ;; esac
  [ -z "$PUBLIC" ] || [ -z "$WEB_STORE" ] || die "--public sets the store's address; leave out --web-store"
  case "$WEB_STORE" in ''|https://*) ;; *) die "--web-store must be https://: the page is, and browsers block http:// from it" ;; esac
  local tool
  for tool in openssl python3 curl; do command -v $tool >/dev/null || die "$tool is needed"; done
  running "$HOST_DIR/store.pid" spacetimedb-standalone && die "a session is running: $(session)"
  [ -n "$(live_matches)" ] && die "a match of the last session is still running; run down first"
  [ -n "$HOST" ] || HOST=$(lan_address) || true
  [ -n "$HOST" ] || die "no network address found; give one with --host"

  if [ -z "$BIN" ]; then
    say "building the servers"
    (cd "$ROOT" && cargo build --release -p fate-tools -p fate-server-activity)
    BIN=$ROOT/target/release
  fi
  [ -x "$BIN/fate-tools" ] && [ -x "$BIN/fate-server-activity" ] || die "no fate-tools and fate-server-activity in $BIN"
  # Its usage, which it prints with an error status.
  case "$("$BIN/fate-tools" help 2>&1 || true)" in
    *--min-players*) ;;
    *) die "this build's orchestrator has no --min-players (FATE-60); use a newer one" ;;
  esac

  case "$("$BIN/fate-server-activity" --help 2>&1)" in
    *--listen*) ;;
    *) die "this build's fate-server-activity cannot take players over the network (--listen, FATE-57)" ;;
  esac

  (umask 077; mkdir -p "$HOST_DIR")
  chmod 700 "$HOST_DIR"
  rm -rf "$HOST_DIR/store/data" "$HOST_DIR/matches"
  mkdir -p "$HOST_DIR/matches"
  SESSION=$BASE/$(date +%Y-%m-%d-%H%M%S)
  mkdir -p "$SESSION"/{logs,replays,reports,spool,feedback}
  trap undo EXIT
  echo "$SESSION" >"$HOST_DIR/session"
  COMMIT=$(git -C "$ROOT" rev-parse --short HEAD)
  [ -z "$(git -C "$ROOT" status --porcelain --untracked-files=no)" ] || COMMIT="$COMMIT (with local changes)"
  {
    echo "build:   $COMMIT"
    echo "machine: $(uname -sm), $(getconf _NPROCESSORS_ONLN) cores"
    echo "players: $PLAYERS a match"
    echo "started: $(date '+%Y-%m-%d %H:%M:%S %z')"
  } >"$SESSION/session.txt"

  say "starting the store"
  start_store

  say "registering the servers"
  secret_key "$HOST_DIR/orchestrator.key"
  secret_key "$HOST_DIR/activity.key"
  local token
  token=$(sed -n 's/^spacetimedb_token = "\(.*\)"$/\1/p' "$SPACETIME_STATE/cli.toml")
  "$BIN/fate-tools" admin register-server --server-id 3 --role orchestrator \
    --key "$HOST_DIR/orchestrator.key" --url "$URL" --db "$DB" --token "$token"
  "$BIN/fate-tools" admin register-server --server-id 4 --role activity \
    --key "$HOST_DIR/activity.key" --url "$URL" --db "$DB" --token "$token"

  # Browsers take a pinned certificate for 14 days at most; a new one each
  # session never runs out in the middle.
  (umask 077; openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
    -keyout "$HOST_DIR/cert-key.pem" -out "$HOST_DIR/cert.pem" -days 13 \
    -subj "/CN=fate-playtest" 2>/dev/null)

  say "starting the orchestrator"
  write_wrapper
  nohup "$BIN/fate-tools" orchestrator --server-id 3 --key "$HOST_DIR/orchestrator.key" \
    --activity-server-id 4 --report-key "$HOST_DIR/activity.key" --spool "$SESSION/spool" \
    --host "$HOST" --url "$URL" --db "$DB" --min-players "$PLAYERS" \
    --cert "$HOST_DIR/cert.pem" --cert-key "$HOST_DIR/cert-key.pem" \
    --server-bin "$HOST_DIR/server.sh" >"$SESSION/logs/orchestrator.log" 2>&1 </dev/null &
  echo $! >"$HOST_DIR/orchestrator.pid"
  for _ in $(seq 1 60); do
    grep -q "orchestrator ready" "$SESSION/logs/orchestrator.log" && break
    running "$HOST_DIR/orchestrator.pid" fate-tools || break
    sleep 0.5
  done
  grep -q "orchestrator ready" "$SESSION/logs/orchestrator.log" ||
    die "the orchestrator did not start: $SESSION/logs/orchestrator.log"
  # A sleeping Mac drops everyone.
  if command -v caffeinate >/dev/null; then
    nohup caffeinate -i -w "$(cat "$HOST_DIR/orchestrator.pid")" >/dev/null 2>&1 </dev/null &
  fi

  if [ -n "$PUBLIC" ]; then
    say "starting the public front"
    start_public
    {
      echo "public:  store $WEB_STORE"
      echo "public:  matches $PUBLIC_WS"
    } >>"$SESSION/session.txt"
  fi

  join_text >"$SESSION/join.txt"
  trap - EXIT
  echo
  cat "$SESSION/join.txt"
  echo
  if [ -n "$PUBLIC" ]; then
    say "public store:   $WEB_STORE"
    say "public matches: $PUBLIC_WS"
  fi
  say "send testers $SESSION/join.txt"
  say "stop with: scripts/playtest-host.sh down"
}

status() {
  local s; s=$(session)
  [ -n "$s" ] || die "no session is running"
  local n=stopped o=stopped
  running "$HOST_DIR/store.pid" spacetimedb-standalone && n=running
  running "$HOST_DIR/orchestrator.pid" fate-tools && o=running
  echo "session:       $s"
  echo "store:         $n"
  echo "orchestrator:  $o"
  if [ -f "$HOST_DIR/caddy.pid" ]; then
    local c=stopped t=none
    running "$HOST_DIR/caddy.pid" caddy && c=running
    [ -f "$HOST_DIR/tunnel.pid" ] && { t=stopped; running "$HOST_DIR/tunnel.pid" cloudflared && t=running; }
    echo "public front:  caddy $c, tunnel $t"
    sed -n 's/^public: */public:        /p' "$s/session.txt"
  fi
  echo "matches live:  $(live_matches | tr '\n' ' ')"
  echo "matches ended: $(find "$s/reports" -name '*.json' -size +0 | wc -l | tr -d ' ')"
  echo
  cat "$s/join.txt"
}

down() {
  local s live f; s=$(session)
  [ -n "$s" ] || die "no session is running"
  live=$(live_matches)
  if [ -n "$live" ] && [ "${1:-}" != --force ]; then
    die "still playing: match $(echo $live). Wait for the results, or use down --force and lose its replay and report"
  fi
  stop "$HOST_DIR/orchestrator.pid" fate-tools
  stop_public
  for f in "$HOST_DIR"/matches/*.pid; do
    if [ -f "$f" ]; then stop "$f" fate-server-activity; fi
  done
  if running "$HOST_DIR/store.pid" spacetimedb-standalone; then
    # Who the account numbers in the reports are.
    store_cli sql -s "playtest-$PORT" "$DB" "SELECT id, display_name FROM account" \
      >"$s/accounts.txt" 2>>"$s/logs/host.log" || echo "could not read the accounts: logs/host.log"
  fi
  stop "$HOST_DIR/store.pid" spacetimedb-standalone
  echo "stopped: $(date '+%Y-%m-%d %H:%M:%S %z')" >>"$s/session.txt"
  rm -f "$HOST_DIR/session"
  python3 "$ROOT/scripts/playtest-balance.py" "$s"
  if [ -n "$(ls "$s/spool")" ]; then
    echo "some reports never reached the store; their players have no drops: $s/spool"
  fi
  say "everything is in $s"
}

case "${1:-}" in
  up) shift; up "$@" ;;
  status) status ;;
  down) shift; down "$@" ;;
  *) sed -n '2,44s/^# \{0,1\}//p' "$0"; exit 1 ;;
esac
