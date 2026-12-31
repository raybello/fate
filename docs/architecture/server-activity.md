# Activity server

!!! abstract "Status: playable over the network"
    The server runs a whole match, from lobby to close, for bots in its own process or for real clients
    who join with [signed tokens](matchmaking.md#join-tokens). It keeps a dropped player's slot,
    scores wrecks, judges hits from the history, serves `/metrics` and writes a replay. To run it, see
    [Run an activity server](../guides/run-server.md).

`fate-server-activity` hosts one activity instance. The server alone decides what happens; players
only send inputs. It links no render, audio or ui crate. Its world is `SimHost::headless`,
which drops effects, sounds and audio cues where they are made ([boundary](servers.md)); the state
hashes are the same.

## One tick

```mermaid
flowchart TB
  link["Link::receive<br/>joins, losses, inputs"] --> s["Sessions<br/>who has which slot"]
  s --> life["Lifecycle<br/>the phase of this tick"]
  life --> q["one InputQueue per player"]
  q -->|"this tick's input,<br/>or the last one again"| step["SimHost::step"]
  q --> log["replay log"]
  step --> hist["LagHistory::record"]
  step --> rules["ActivityRules<br/>wrecks, score, over?"]
  step --> even{"even tick?"}
  even -->|"yes, 30 Hz"| snap["NetIds::update, replicas"]
  snap --> out["Link::send"]
  out -.->|"job pool"| jobs["one job per player:<br/>write, send"]
  step -->|"every 60 ticks"| hash["state hash"]
```

| Module | Role |
| --- | --- |
| `server` | `ActivityServer`: the tick above |
| `lifecycle` | The phases of a match |
| `session` | Player slots, and slots kept for players who dropped |
| `rules` | The `ActivityRules` trait, and points for wrecks |
| `aim_watch` | Logs aims that turn too fast |
| `metrics` | `/metrics` on a thread of its own |
| `input_queue` | One player's inputs by tick: repeats the last when one is missing, drops late ones, refuses those over 128 ticks ahead, clamps the axes |
| `link` | The `Link` trait: what the transport has to provide |
| `loopback` | Bots in the same process, with seeded packet loss |
| `netlink` | Real clients: the [protocol](net-protocol.md) over the [transport](transport.md). Checks joins, sends each player their own snapshots, and closes every connection when the match does |
| `door` | Checks [join tokens](matchmaking.md#join-tokens) |
| `clock` | 60 Hz pacing, and the tick-time histogram |

The simulation has its own thread. `Link` calls must not block it.

## Snapshots off the simulation thread

`Link::send` hands the snapshot to the job pool and returns. One job quantises the world, then one
job per player picks, compresses and sends what that player gets.

```mermaid
sequenceDiagram
  participant S as Simulation thread
  participant Q as Quantise job
  participant P as One job per player
  S->>Q: even tick: Arc<Snapshot>, who gets one
  Note over S: next tick starts
  Q->>P: the world as protocol records
  P->>P: priority, delta against what they acked
  P-->>S: connection is free again
```

A player's connection state belongs to their job while it runs. The simulation thread never waits
for it:

| While the job runs | What happens |
| --- | --- |
| A datagram arrives from that player | It is kept for the next tick, up to 64 of them |
| The next snapshot is due | That player skips it, and `fate_snapshots_skipped_total` counts it. The one after covers both |

`net_load` measures it with 30 WebTransport clients on loopback and `server.yard30`: 900 ticks at
60 Hz, on the Mac mini. Seven runs of each build, in turns, each figure the median of the seven and
the range in brackets. Other builds kept the load average between 9 and 53 on 8 cores, so the
table gives the simulation thread's own CPU time, which other processes inflate far less than time
on the clock.

| CPU time of the simulation thread | Written on it | Jobs |
| --- | --- | --- |
| `Link::send`, median | 432 µs (419 to 466) | 10 µs (8 to 12) |
| `Link::send`, p99 | 1,322 µs (1,009 to 1,619) | 30 µs (20 to 54) |
| Whole tick, p99 | 18.8 ms (18.0 to 20.0) | 18.2 ms (16.6 to 19.3) |

The jobs take about 0.4 ms off each even tick. The p99 of the whole tick is mostly physics: its
ranges overlap, so these runs do not show that it improved. On the clock, the two quietest pairs of
runs (load average about 9) had a p99 of 18.3 and 18.5 ms before, and 18.9 and 18.2 ms with jobs:
no difference, and above the 12 ms target. CI holds `send` to
100 µs (`server_send30_cpu_us` in `perf-budgets.toml`).

Snapshots are not part of the state hash, so their timing cannot change a match or its replay.

## A match

```mermaid
stateDiagram-v2
  [*] --> Lobby
  Lobby --> Countdown: every slot filled, or the wait is over with enough players
  Lobby --> Closed: too few came
  Countdown --> Running: countdown over
  Running --> Ended: score reached, or time up
  Ended --> Closed: results shown
  Countdown --> Closed: everyone left
  Running --> Closed: everyone left
  Closed --> [*]
```

Vehicles obey their players only in Running. In every other phase, and while a player is away, the
server uses a hold input instead: full brake and handbrake. The replay log holds that input, so it
needs no knowledge of phases.

Activities are data, one file each in `data/activities`:

--8<-- "reference/generated/activities.md"

The activity server polls for joins at 60 Hz before the first player arrives. The lobby deadline
counts down during this wait, and the first join starts simulation at tick zero. A scenario id in
place of an activity is a **free run** that can wait indefinitely for its first player and never
ends by itself.

### Rules

`ActivityRules` has four calls: `on_event`, `on_tick`, `score` and `is_over`. The server makes the
first two only while the match runs. `WreckRules` gives points for wrecking an enemy vehicle to the
player and team whose shot hit it last, within 5 seconds. Wrecking an ally, or yourself, gives
nothing. An activity with rules of its own keeps its ledger in the simulation, and its
`ActivityRules` read that after each tick: `BrawlRules` for
[Scrapyard Brawl](../design/activities/scrapyard-brawl.md) and `QuarryRules` for
[Quarry Rush](../design/activities/quarry-rush.md). They may also say each player's role, placement
and the outcome.

The match report has everyone who was in the match when it began, also those who left for good. A
player's line names the vehicle in their join token and whether it was wrecked, and their contribution
is capped at `matches.max_contribution` in `data/economy.ron`, because the store refuses a report with
more.

`hud_state` (defaulted) adds what the activity's HUD shows to the generic
activity record: the server fills the phase and a line per player (team,
score, connected), and the rules add team scores, kills and deaths, roles,
the quota, the wave clock, the kill feed and their own fields. `NetLink`
sends the record reliably when it changes ([Net protocol: Activity
state](net-protocol.md#activity-state-protocol-4)). `WreckRules` fills team
scores, kills, deaths and the last six wrecks. `BrawlRules` adds the hold
zone's clock ([Scrapyard Brawl](../design/activities/scrapyard-brawl.md#what-the-hud-gets)).

### Dropping and coming back

| What happens | Result |
| --- | --- |
| A player's connection is lost | Their slot is kept and their vehicle brakes to a stop |
| They join again within the grace | The same slot and vehicle, from the next tick |
| They join again while still connected | The new connection takes over, and the old one is closed |
| The grace ends | The slot is given up; the vehicle stays where it is, parked |
| Somebody new joins | Accepted in the lobby and countdown, refused once the match runs |
| Every slot has been given up | The match closes |

Players from the queue present a [join token](matchmaking.md#join-tokens), which `door` checks. It also
carries their garage vehicle, which the server
[builds in their slot](matchmaking.md#the-vehicle-a-player-brings) before the match runs.

## Where things were 200 ms ago

After each tick `fate_game::lag_comp::LagHistory` keeps the pose of every part of every vehicle at
LOD tier 0 or 1. It holds the current tick and the 12 before it:

$$12 \text{ ticks} \times \tfrac{1}{60} \text{ s} = 200 \text{ ms}$$

A request further back than that gets the oldest frame. Each frame knows the floating origin it was
taken in, so a pose is still right after the origin moves. Lag-compensated hits read it
([lag compensation](lag-compensation.md), FATE-59). It is outside the state hash.

## Aim snaps

The server adds up how far each player's aim direction turned over a window of $n$ ticks and logs it
when the mean rate is over the limit:

$$\frac{60}{n} \sum_{i=1}^{n} \angle(\mathbf{d}_{i-1}, \mathbf{d}_i) > 720\,°/\text{s}, \qquad n = 12$$

One quick flick does not reach it: a 90° jump in a single tick averages 450°/s over the window. Each
spell over the limit is logged once and counted in `/metrics`. It changes nothing for the player.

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

One instance needs a third of a fast core on the Mac mini at best, and about half of one while the
machine is busy. The 12 ms p99 target still has to be measured on a quiet machine. The numbers are in
[Phase 3 load](../perf/phase-3-load.md). `fate_sim_cpu_ratio` and `core_pct` count the CPU time of the
simulation thread, so other work on the machine does not raise them.

!!! info "Differences from Plane (07b §3)"
    - **A vehicle whose player does not come back is parked, not removed.** Replays hold inputs and
      no leave events, so removing it would make the replay differ from the match.
    - **The orchestrator registers the server.** The server talks to the meta store once, at the end, to
      send its signed match report (FATE-61). With `FATE_S3_ENDPOINT` set, it uploads the match replay
      too (FATE-64).
    - **LOD tiers are decided every tick**, not every 30 ticks. The game already did so, and the
      1-second dwell and 10 m hysteresis stop them flickering.
    - **Part bodies are disabled and kept**, not taken from a pool, below tier 1. See
      [LOD tiers](../specs/lod-tiers.md).
    - **The world is quantised in a job too**, once for all players, before the job per player that
      07b asks for. The simulation thread only makes the list of replicas.
    - After falling more than 5 ticks behind, the server gives up the missed time and reports it as
      `ticks_dropped`.
