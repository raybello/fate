# Run an activity server

`fate-server-activity` hosts one match and exits when it is over. Its players are bots in the
same process, or real clients with `--listen` (see [Play a networked match](#play-a-networked-match)). How it works is in
[Activity server](../architecture/server-activity.md).

```sh
cargo build --release -p fate-server-activity

# A whole match: 10 s countdown, then up to 10 minutes
target/release/fate-server-activity --activity activity.yard_skirmish --metrics 127.0.0.1:9100

# 20 s of a scenario, with no match around it
target/release/fate-server-activity --activity server.yard30

# As fast as it runs, recorded, then checked by re-simulating
target/release/fate-server-activity --unpaced --record yard.fatereplay
cargo run --release -p fate-tools --bin fate-sim-run -- --replay yard.fatereplay --check yard.hashes
```

| Option | Meaning |
| --- | --- |
| `--activity ID` | An activity from `data/activities`, or a scenario id |
| `--seed N` | World seed |
| `--ticks N` | Stop after N ticks (60 a second), even if the match is not over |
| `--bots N` | Fill only the first N slots |
| `--loss-pct P` | Lose this share of the bots' packets |
| `--unpaced` | Run as fast as possible |
| `--tick-log FILE` | Write each tick's time, CPU time (ms) and boosted vehicles |
| `--record FILE` | Write a replay, and its hashes beside it |
| `--match-id N`, `--orchestrator-key HEX`, `--players N` | Set by the [orchestrator](../architecture/matchmaking.md): the match, the key its join tokens are signed with, and how many players are coming |
| `--server-id N`, `--key FILE` | This server's registered `server_key` id and secret key (64 hex digits in the file), which sign the match report ([Match results](../architecture/match-results.md)) |
| `--meta-url URL`, `--meta-db DB` | The meta store the report goes to. Without them the report is only spooled |
| `FATE_S3_ENDPOINT`, `FATE_S3_BUCKET`, `FATE_S3_ACCESS_KEY`, `FATE_S3_SECRET_KEY` (environment) | With `--record` on an activity, upload the match replay to S3 at the end of the match (FATE-64; [Match replays](replays.md#upload)) |
| `--spool DIR` | Where undelivered reports wait (default `/var/lib/fate/reports`, `data/match_reports.ron`) |
| `--metrics ADDR` | Serve `http://ADDR/metrics` |
| `--listen ADDR`, `--cert PEM`, `--cert-key PEM` | Host real players over WebTransport on ADDR (and the WebSocket fallback on the next port), with this TLS certificate and its key. A `--listen` server sends its match report when the match closes |

The report is one JSON object on stdout. Logs go to stderr; `RUST_LOG=warn` keeps only warnings,
which include aim snaps.

## Metrics

```sh
curl -s http://127.0.0.1:9100/metrics
```

The page is updated once a second. It has no login, so keep it on a private address.

| Metric | Meaning |
| --- | --- |
| `fate_tick_p50_ms`, `fate_tick_p99_ms` | Tick time since the start |
| `fate_tick_seconds` | The same as a histogram, for rates over any period |
| `fate_ticks_over_budget_total` | Ticks longer than 1/60 s |
| `fate_players`, `fate_players_held` | Connected, and dropped with their slot kept |
| `fate_bytes_in_total`, `fate_bytes_out_total` | Traffic; 0 while players are bots in the process |
| `fate_snapshots_skipped_total` | Snapshots a player did not get because their last one was still being written. Growing means the machine is overloaded |
| `fate_sim_cpu_ratio` | Simulation thread time as a share of one core |
| `process_cpu_seconds_total` | CPU time of the whole process, on Linux |
| `fate_inputs_late_total` | Input frames that came after their tick. Packets repeat old frames on purpose, so this always grows |
| `fate_inputs_repeated_total` | Ticks a player's last input was used again because none came |
| `fate_aim_snaps_total` | Aims logged for turning too fast |
| `fate_phase` | The match's phase, as a label |

## Play a networked match

With `--listen` the server hosts real clients (FATE-57): WebTransport on the address, the
WebSocket fallback on the next port. `activity.net_duel` is the smallest real match: two
players on the lag-compensation test ground, a 1 s countdown once both are in.
The duel lasts 45 s, and with `--match-id`, `--server-id` and `--key` its report rolls Scrapyard
Brawl drops. The server sends the report when the match closes, also with `--listen`.
`activity.net_trio` (three pickups, `test.net.trio`) fits two desktop clients and a browser.
`activity.net_open` starts as soon as one player is in, for trying late joins and reconnects.

```sh
tools/dev/certs.sh   # a dev certificate, valid 14 days (see the dev certificates guide)
fate-server-activity --activity activity.net_duel --listen 127.0.0.1:4433 \
  --cert tools/dev/certs/cert.pem --cert-key tools/dev/certs/key.pem
# It prints: listening: ... certificate SHA-256 <hash>

# Two desktop clients, joining at start
fate-client-native --join 127.0.0.1:4433 --join-hash <hash> --join-token alice
fate-client-native --join 127.0.0.1:4433 --join-hash <hash> --join-token bob

# Or from the title screen's "Join server" row
fate-client-native --menu --server 127.0.0.1:4433 --join-hash <hash>

# A browser client (the web build, served with COOP and COEP by scripts/devserve.py)
http://127.0.0.1:8080/?scene=test.lagcomp.strafe&join=127.0.0.1:4433&hash=<hash>
```

| Flag (native) | URL key (web) | Meaning |
| --- | --- | --- |
| `--join host:port` | `join=host:port` | Join the server's WebTransport endpoint at start |
| `--join-ws PORT` | `join_ws=PORT` | Its WebSocket port (default: the next port) |
| `--join-ws-url URL` | `ws_url=URL` | The fallback's address, with `{host}`, `{port}` and `{ws_port}`: `wss://fate-play.DOMAIN/m/{ws_port}/play-ws` through the playtest tunnel (ADR 0017). Desktop checks the certificate against the platform roots (`SSL_CERT_FILE` for a dev CA) |
| `--join-wt off` | `wt=0` | Skip WebTransport, as behind a tunnel, which carries no UDP |
| `--join-hash HEX` | `hash=HEX` | The dev certificate's SHA-256 |
| `--join-token TEXT` | `token=TEXT` | Who you are (any text in dev; a reconnect with the same token gets the same slot) |
| `--server host:port` | | Offer it on the title screen instead |

The client builds the match's scene itself, as the server did. It predicts its own vehicle, draws
the other ones from interpolated snapshots, and sends its inputs with the aim point. With
`--hud off` on native or `hud=demo` in browser debug builds and builds with
`FEATURES=net-diagnostics scripts/web-build.sh` shows detailed network diagnostics:

```text
net: slot 1 | tick 812 (server 809) | RTT 18 ms
corrections 0 (0/min, last 0.000 m)
near 0
remotes 1 | buffer 32.0 | delay 2.00 intervals
snapshot 46 B | 301 received
hits 0 | damage 0 | wrecks 0
link WebTransport | 162 KB in | loss 0.0 %
```

`near` counts the other vehicles close enough to touch yours, which are posed on the server's
path at your predicted tick; `hits`, `damage` and `wrecks` count the server's hit markers for
your shots, the part changes taken from it, and the wrecks it reported.

In the lobby and the countdown, the client catches up by stepping its scene on hold inputs to
the server's tick. An activity with `late_join: true` (all three above) also takes players after
the start. They get the server's world as it is (bodies, parts, terrain edits) and play on from
there. A player who drops comes back on the same token, in the same slot, within the activity's
`reconnect_s`, by the same path. Damage is the server's: hits, parts coming off and wrecks show
in every player's world.

These clients join with any text as their token, because the server has no `--match-id`. It warns about
that when it starts: anyone who reaches the address can play. A server the
[orchestrator](../architecture/matchmaking.md) starts lets in only players with a signed token for its
match.

## Play the whole loop

`fate-tools dev-match` runs the meta store, the orchestrator and the report delivery on this
machine, so a client can go from the title screen to a match and its results (FATE-60, FATE-61).
Every key it uses is a fixed dev key: never point it at anything real.

```sh
cargo build --release -p fate-tools -p fate-server-activity -p fate-client-native
target/release/fate-tools dev-match --rival activity.net_duel
# dev match: lobby on 127.0.0.1:7400, servers' certificate SHA-256 <hash>
target/release/fate-client-native --menu --lobby 127.0.0.1:7400 --join-hash <hash> --join-token ada
```

On the title, **Play online** lists the activities. Pick **Net duel**, then a vehicle from your
garage, and wait in the queue: with `--rival`, a headless player joins the queue too, so the
match starts at once. After the 45 s match the server closes it, and the results show your
placement, rating and drops. Without `--rival`, start a second client with another
`--join-token`.

| `fate-tools dev-match` option | Meaning |
| --- | --- |
| `--lobby ADDR` | Where clients sign in and queue (default 127.0.0.1:7400) |
| `--rival ACTIVITY` | A headless player who queues for ACTIVITY whenever someone else waits |
| `--server-bin PATH` | The `fate-server-activity` to start (default: next to `fate-tools`) |
| `--dir DIR` | Where the certificate, the report key and the spool go (default: a temporary folder) |

### On the real store

The clients can play online on SpacetimeDB itself, where an orchestrator is running (see
[Running one](../architecture/matchmaking.md#running-one)):

```sh
fate-client-native --menu --meta-url http://127.0.0.1:3010 --meta-db fate-meta --join-token ada
# The web build: the same, as URL options
http://127.0.0.1:8080/?menu=title&meta=http%3A%2F%2F127.0.0.1%3A3010&db=fate-meta
```

The first launch makes a new anonymous player named `--join-token` (`token=` on the web) and keeps
its sign-in token (the save folder's `meta-token`, or `localStorage`); later launches sign in as
the same player. `tools/dev/spacetime.sh match-loop` runs the whole loop on a local SpacetimeDB
without windows.
