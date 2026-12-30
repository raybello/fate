# Load testing

How to measure what an activity server costs with 30 players. The results so far are in
[Phase 3 load](../perf/phase-3-load.md).

```sh
cargo build --release -p fate-server-activity

# One minute at 60 Hz with 30 bots and 5% packet loss
scripts/ci/server-load.sh target/release/fate-server-activity "" 3600

# The same, against an older build
scripts/ci/server-load.sh target/release/fate-server-activity /path/to/older/fate-server-activity 3600
```

It prints a table and writes `load-out/new.json` (the report) and `load-out/new.csv`: one line per
tick with the time on the clock in ms, the CPU time in ms, and how many vehicles are in an
[impact boost](../adr/0005-impact-solver-boost.md). With an older build it fails when the new one
needs over 10% more CPU per tick.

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
