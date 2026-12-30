# Run an activity server

`fate-server-activity` hosts one match and exits when it is over. Until the network lands (FATE-55)
its players are bots in the same process. How it works is in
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
| `fate_sim_cpu_ratio` | Simulation thread time as a share of one core |
| `process_cpu_seconds_total` | CPU time of the whole process, on Linux |
| `fate_inputs_late_total` | Input frames that came after their tick. Packets repeat old frames on purpose, so this always grows |
| `fate_inputs_repeated_total` | Ticks a player's last input was used again because none came |
| `fate_aim_snaps_total` | Aims logged for turning too fast |
| `fate_phase` | The match's phase, as a label |
