# Activity server

!!! abstract "Status: playable by bots, no network yet (FATE-56)"
    The server runs a whole match, from lobby to close, for 30 bot players in its own process. It
    keeps a dropped player's slot, scores wrecks, serves `/metrics` and writes a replay. The wire
    protocol (FATE-54), the transport (FATE-55), signed join tokens (FATE-60) and hits judged from
    the history (FATE-59) are still to come. To run it, see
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
| `clock` | 60 Hz pacing, and the tick-time histogram |

The simulation has its own thread. `Link` calls must not block it.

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

A scenario id in place of an activity is a **free run**: it plays from the first tick with whoever
joined, and never ends by itself.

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

### Dropping and coming back

| What happens | Result |
| --- | --- |
| A player's connection is lost | Their slot is kept and their vehicle brakes to a stop |
| They join again within the grace | The same slot and vehicle, from the next tick |
| They join again while still connected | The new connection takes over, and the old one is closed |
| The grace ends | The slot is given up; the vehicle stays where it is, parked |
| Somebody new joins | Accepted in the lobby and countdown, refused once the match runs |
| Every slot has been given up | The match closes |

Players from the queue present a [join token](matchmaking.md#join-tokens), which `door` checks.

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

The first two rows were measured before the match lifecycle and the history were added. With them,
1,500 ticks of `activity.yard_skirmish` at a load average of about 4 took 8.9 ms at p50 and 13.0 ms
at p99, with one tick over budget (23.0 ms) and 54.0% of a core. That p99 is above the 12 ms target.
These are single runs, so they do not show what the new work costs.

!!! info "Differences from Plane (07b §3)"
    - **A vehicle whose player does not come back is parked, not removed.** Replays hold inputs and
      no leave events, so removing it would make the replay differ from the match.
    - **An empty or waiting server still steps the physics.** The target of 1% CPU for an empty
      instance (07b §12) is not met yet.
    - **There is no replay upload yet.**
    - **LOD tiers are decided every tick**, not every 30 ticks. The game already did so, and the
      1-second dwell and 10 m hysteresis stop them flickering.
    - **Part bodies are disabled and kept**, not taken from a pool, below tier 1. See
      [LOD tiers](../specs/lod-tiers.md).
    - Snapshots are built on the simulation thread. One job per client comes with per-client
      snapshots (FATE-54).
    - After falling more than 5 ticks behind, the server gives up the missed time and reports it as
      `ticks_dropped`.
