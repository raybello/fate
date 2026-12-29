# Activity server

!!! abstract "Status: simulation core (FATE-56, first part)"
    The server ticks a match at 60 Hz for 30 bot players in its own process, writes a replay and
    reports its CPU use. The network (FATE-54, FATE-55), the match lifecycle, reconnects and
    `/metrics` are still to come.

`fate-server-activity` hosts one activity instance. The server alone decides what happens; players
only send inputs. It links no render, audio or ui crate.

## One tick

```mermaid
flowchart TB
  link["Link::receive<br/>input packets"] --> q["one InputQueue per player"]
  q -->|"this tick's input,<br/>or the last one again"| step["SimHost::step"]
  q --> log["replay log"]
  step --> even{"even tick?"}
  even -->|"yes, 30 Hz"| snap["NetIds::update, replicas"]
  snap --> out["Link::send"]
  step -->|"every 60 ticks"| hash["state hash"]
```

| Module | Role |
| --- | --- |
| `server` | `ActivityServer`: the tick above |
| `input_queue` | One player's inputs by tick: repeats the last when one is missing, drops late ones, refuses those over 128 ticks ahead, clamps the axes |
| `link` | The `Link` trait: what the transport has to provide |
| `loopback` | Bots in the same process, with seeded packet loss |
| `clock` | 60 Hz pacing, and the tick-time histogram |

The simulation has its own thread. `Link` calls must not block it.

## Late and lost inputs

Each packet repeats the player's last 8 inputs, and the bots send 3 ticks ahead of the server. An
input for tick $t$ therefore has 4 chances to arrive in time, so with packet loss $p$ a tick has to
repeat the previous input with probability

$$P_\text{repeat} = p^4$$

At 5% loss that is $0.05^4 = 6.25 \times 10^{-6}$: for 30 players at 60 Hz, about one repeated
input every 90 seconds across the whole match.

The first copy of a tick's input wins, and a tick that has run never changes. The log holds what the
server used, including repeats, so it replays to the same hashes whatever the network did.

## Simulation LOD tiers

The server uses the [LOD tiers](../specs/lod-tiers.md) the game already has, measured from the
nearest player. Every player's vehicle is tier 0.

## Load

`server.yard30` has 30 armed pickups driving and firing in rows, with 6 more parked at distances
that cover tiers 1 to 3.

Measured on the Mac mini (Apple M1, 8 cores) on 2026-12-29: 1,200 ticks, 5% packet loss, release
build. Other builds and CI jobs were running at the same time, so treat these as rough. FATE-66 takes
the real measurement on the reference server.

| | p50 | p99 | Slowest tick | Ticks over 16.67 ms | Share of one core |
| --- | --- | --- | --- | --- | --- |
| Target (07b §12) | | 12 ms | | 0.1% | 60% |
| 60 Hz, load average about 15 | 8.5 ms | 15.2 ms | 19.4 ms | 3 (0.25%) | 52.9% |
| 60 Hz, load average about 10 | 8.7 ms | 10.7 ms | 13.1 ms | 0 | 50.5% |

The share of a core counts the simulation thread only, with no network work. By the end the fire has
damaged 415 parts; none has come off.

## Running it

```sh
cargo run --release -p fate-server-activity -- --ticks 3600                      # 60 s at 60 Hz
cargo run --release -p fate-server-activity -- --unpaced --record yard.fatereplay
fate-sim-run --replay yard.fatereplay --check yard.hashes
```

`--bots N` fills only the first N slots and `--loss-pct P` drops that share of the bots' packets.
The report is one JSON object on stdout.

!!! info "Differences from Plane (07b §3)"
    - **LOD tiers are decided every tick**, not every 30 ticks. The game already did so, and the
      1-second dwell and 10 m hysteresis stop them flickering.
    - **Part bodies are disabled and kept**, not taken from a pool, below tier 1. See
      [LOD tiers](../specs/lod-tiers.md).
    - Snapshots are built on the simulation thread. One job per client comes with per-client
      snapshots (FATE-54).
    - After falling more than 5 ticks behind, the server gives up the missed time and reports it as
      `ticks_dropped`.
