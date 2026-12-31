# Load testing

How to measure what an activity server costs with 30 players. The results so far are in
[Phase 3 load](../perf/phase-3-load.md).

```sh
cargo build --release -p fate-server-activity

# One minute at 60 Hz with 30 bots and 5% packet loss
scripts/ci/server-load.sh target/release/fate-server-activity "" 3600

# The same, against an older build
scripts/ci/server-load.sh target/release/fate-server-activity /path/to/older/fate-server-activity 3600

# An MVP activity: a bot in each of its 12 slots, from the lobby on
scripts/ci/server-load.sh target/release/fate-server-activity "" 3600 activity.scrapyard_brawl
scripts/ci/server-load.sh target/release/fate-server-activity "" 3600 activity.quarry_rush
```

An activity's run writes `load-out/brawl-new.json` or `load-out/quarry-new.json`, and no tick log.
If the ticks outlast a match, the next one starts in the same process (`--rematch`, seed + 1), and the
times cover every match.

The yard's run prints a table and writes `load-out/new.json` (the report) and `load-out/new.csv`: one line per
tick with the time on the clock in ms, the CPU time in ms, and how many vehicles are in an
[impact boost](../adr/0005-impact-solver-boost.md). With an older build it fails when the new one
needs over 10% more CPU per tick.

It also fails when the run misses a `[server]` budget in `perf-budgets.toml` (spec 07b §12) by more
than the `[tolerance]`:

| Budget | Value | From |
| --- | --- | --- |
| `core_pct` | 60 % of one core | the report |
| `tick_p99_ms` | 12 ms | the report |
| `ticks_over_pct` | 0.1 % of ticks over 16.67 ms | the report |
| `rss_mb` | 512 MB peak | `/usr/bin/time` |
| `out_mb_s_at_30` | 1.2 MB/s an instance | the mixed match in `web-transport.yml`; these bots send nothing |

The first run with these budgets, on GitHub's hosted Linux (5 minutes, run 52694446689), used 36.9 %
of a core, with a p99 tick of 8.3 ms, the slowest tick at 12.65 ms and no tick over 16.67 ms.

## Which number to trust

| Number | Use it when |
| --- | --- |
| `tick_p99_ms`, `ticks_over_budget` | The machine is quiet; this is what players feel |
| `core_pct` and the CPU column | Other work is running; time the thread did not have the core is left out |
| Cycles and instructions, `/usr/bin/time -l` on macOS with `--unpaced` | Comparing two builds; they repeat best |

Say the load average (`uptime`) next to any time you report. When it is above the number of cores,
the times on the clock measure the other work as much as the server. CPU time is also longer then,
since the thread gets slower cores and colder caches; compare builds, not single numbers.

A faster server must still play the same match:

```sh
target/release/fate-server-activity --unpaced --loss-pct 5 --record /tmp/yard.fatereplay
cmp /tmp/yard.hashes tests/golden/server_yard30.hashes
```

## The nightly run

`load.yml` runs five minutes every night at 04:30 UTC and on demand:

```sh
gh workflow run load.yml -R raybello/fate -f ticks=18000
```

It runs three jobs side by side, each against the last good night's build on the same runner:

| Job | Hosts | Bots |
| --- | --- | --- |
| `server load (server.yard30)` | the 30-player yard, a free run | 30 |
| `server load (activity.scrapyard_brawl)` | a Scrapyard Brawl match, from the lobby on | 12 |
| `server load (activity.quarry_rush)` | a Quarry Rush match, from the lobby on | 12 |

The same `[server]` budgets apply to each. Each table goes to the run summary, and `load-out/` to the
`server-load-<activity>` artefact.
