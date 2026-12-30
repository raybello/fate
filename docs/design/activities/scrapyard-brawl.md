# Scrapyard Brawl (PVP)

FATE-62, spec 07b §10: the first PVP activity. Six against six in armed vehicles in a junkyard
arena, for 10 minutes or until a team reaches 50 points.

The rules are data, `brawl:` in `data/activities/scrapyard_brawl.ron`; the simulation's ledger is
`crates/game/src/brawl.rs`, the yard and its bots are `crates/game/src/scenarios/scrapyard_brawl.rs`,
and the activity server plays it with `BrawlRules` (`crates/server-activity/src/rules.rs`).

!!! info "Differences from Plane (FATE-62)"
    - **The respawn vehicle is a stock armed pickup, not a copy of yours in Common parts**, and
      everyone starts in one too. The server does not load players' loadouts from the store yet, so
      the report names the vehicle a player brought and that it was wrecked, but not the damage of
      each part. Breaking the wreck down then uses the store's smallest wreck damage.
    - **The yard is fixed ground, not voxel terrain**: asphalt with a wall, two lines of breakable
      wreck shells (`prop.wreck_shell`) with three gaps each, and four ramps. Nothing in it is
      dug, so "edits reset each run" holds by construction; the wrecks are rebuilt every match.
    - **The objective is one zone in the middle of the yard.** 07b §10 scores "objective holds"
      without saying what they are. A hold counts towards contribution only, never team points.
    - **A point of contribution takes 100 damage, not the spec's 10.** At 10, damage alone was worth
      2,300 to 4,800 to every bot in a full match, and the store takes 1,000 at most, so everyone
      earned the same. The other weights are the spec's.
    - **Scoreboard, kill feed, team indicators and the end screen are not in this part.** Clients are
      sent what they show ([What the HUD gets](#what-the-hud-gets)), but nothing draws it for Brawl yet.

## The match

```mermaid
sequenceDiagram
    participant S as Activity server
    participant W as Yard (fate-game)
    participant R as BrawlRules
    participant M as Meta store
    S->>W: build activity.scrapyard_brawl
    S->>S: Lobby (8 to start), Countdown
    S->>W: MatchClock.running_from = t
    loop every tick
        S->>W: step(inputs)
        W->>W: hits, vital parts, wrecks, respawns (BrawlRun ledger)
        S->>R: on_tick(world)
        R-->>S: is_over = a team at 50
    end
    S->>S: Ended (Score or Time)
    S->>M: signed report: contribution, placement, vehicle, wrecked
    M->>M: loot, rating, own wrecks wrecked for good
```

## Rules

--8<-- "reference/generated/scrapyard-brawl.md"

## Scoring

Each tick the ledger reads the weapons' and damage's messages:

- every hit on an enemy vehicle adds its damage to the shooter, and remembers them as the last enemy
  to hit that part;
- when a vital part breaks (the kinds in `data/damage.ron` `vital`), its last enemy hitter is noted;
- when a vehicle is wrecked, the last shooter within the weapons' 5 s kill-credit window gets the
  kill and their team 1 point; every other enemy who broke one of its vital parts in the last 10 s
  gets an assist and their team 0.25. A wreck by a team mate, or with no recent enemy hit, scores
  nothing;
- a team alone in the hold zone for 15 s earns one hold for each of its players inside, and the count
  starts again. An enemy in the zone, or nobody, resets it. Clients show the zone with the `Defend`
  [objective cues](../objective-cues.md): a ring, a marker and an edge arrow (`brawl::cue_targets`). Online, every enemy vehicle that still runs has a marker too (`brawl::match_targets`).

A player's contribution, which FATE-61 rolls loot from, is

$$
C = 100k + 25a + \frac{d}{100} + 50h
$$

for $k$ kills, $a$ assists, $d$ damage dealt to enemies and $h$ objective holds. Worked example:
3 kills, 2 assists, 12,500 damage and one hold give $300 + 50 + 125 + 50 = 525$. The winning team
places 1 and the other 2; a draw places both 1.

The store takes 1,000 at most. What the 12 bots of a full match earn (seed 1), highest first, before
that cap:

```mermaid
xychart-beta
  title "Contribution of each bot in a full match, before the cap of 1,000"
  x-axis "slot" [6, 0, 1, 2, 8, 5, 3, 4, 9, 7, 10, 11]
  y-axis "points" 0 --> 1600
  bar [1505, 1204, 1054, 1013, 998, 882, 865, 857, 852, 831, 776, 254]
  line [380, 479, 304, 363, 398, 357, 440, 357, 402, 281, 326, 229]
```

The line is the part that comes from damage: 229 to 479, so nobody reaches the cap by shooting alone.
Four of the twelve reach it with six kills or more. Three ways to play a good match come out within
15% of each other, which a test checks:

| Style | Kills | Assists | Damage | Holds | Contribution |
| --- | --- | --- | --- | --- | --- |
| Striker | 6 | 1 | 30,000 | 0 | 925 |
| Breaker | 3 | 5 | 47,910 | 0 | 904 |
| Holder | 1 | 2 | 25,000 | 10 | 900 |

Kills and damage are in the range the bots reach. The breaker's five assists and the holder are
assumptions: bots make two assists at most, and do not play for the zone, so nothing measured says how
often a team can hold it. A team that held it all match would earn 40 holds, 2,000 points. The playtest
should check this first.

![The online cues at noon and dusk: enemy markers and none on the team mate, the hold zone's ring from outside and inside, and edge arrows](../../assets/img/fate-62/brawl-online-cues.jpg)

A networked match with 11 bots, at noon (left) and dusk (right). The cues follow the server's match
phase, so nothing shows during the countdown.

## What the HUD gets

`BrawlRules::hud_state` fills the [activity record](../../architecture/net-protocol.md#activity-state-protocol-4)
that every client gets:

| Field | In Scrapyard Brawl |
| --- | --- |
| `teams` | Both teams' points, rounded down: 50 shows when a team has 50 |
| `players` | Team, contribution, kills and deaths of each player |
| `feed` | The latest six wrecks |
| `fields`: `to_win` | The points that win, 50 |
| `fields`: `hold_team`, `hold_at` | While a team has the zone to itself: the team, and the tick it earns the hold |
| `winner_team` | At the end, by the exact points: 35.75 beats 35.5, though both show 35 |

The record is sent when it changes, and every hit moves a contribution. So the contributions in it
follow once a second, and at once when somebody earns a kill, an assist or a hold. When the match ends
they are exact.

## Wrecked

```mermaid
stateDiagram-v2
  [*] --> Own: the match starts
  Own --> Spark: wrecked
  Spark --> StandIn: 5 s after the wreck, at the team's spawn
  StandIn --> Spark: wrecked again
  Own --> Kept: the match ends
  StandIn --> Lost: the match ends
  Lost: Own vehicle wrecked for good, back as parts
  Kept: Own vehicle as it was
```

The owner's rule: a player's own vehicle that was wrecked stays wrecked once the match is over, and
they break it down for its parts. During the match they fly as a spark, then drive a stand-in. Leaving
early changes nothing: everyone who played is in the report. `persist_wrecks` in the activity's file
and in `data/economy.ron` turns the rule off together, and a test checks that they agree.

Wrecks and salvage pickups are cleared away after 20 s. The game keeps wrecks for two minutes and
pickups until somebody collects them, and nobody can in the yard: over 1,000 lay there after ten
minutes, and a tick cost almost three times as much as at the start.

## Teams

Matchmaking drafts two teams by rating ([snake draft](../../architecture/matchmaking.md)). The join
token carries the team, and the server seats each player in that team's half of the slots.

## The yard

```mermaid
flowchart TB
    subgraph north["Team 0 spawn, z = +105"]
    end
    L1["wreck line z = +40 · gaps at x = −75, 0, +75"]
    mid["hold zone at (0, 0)<br/>ramps at (±30, 0) and (0, ±18)"]
    L2["wreck line z = −40 · gaps at x = −75, 0, +75"]
    subgraph south["Team 1 spawn, z = −105"]
    end
    north --> L1 --> mid --> L2 --> south
```

## Bots

A bot goes for the nearest enemy. When a wreck line is in the way it drives to the near side of the
nearest gap, then through it; inside 22 m it holds its ground, and inside 90 m it fires. It backs
out after 3 s of driving without getting anywhere. Its input is a function of what a client sees,
so the server's bots can use it from snapshots. `cargo run --release -p fate-game --example
brawl_probe -- <scene> [ticks] [seed]` prints the score every 10 s.

| Scene | What it is |
| --- | --- |
| `activity.scrapyard_brawl` | the activity's scene, 12 slots; offline, 12 bots play the match |
| `test.brawl.bots12` | 12 bots for 90 s (golden) |
| `bench.brawl30` | 30 bots, 15 a side: the tick cost run |

On the activity server, `BotLink` gives the same bots only the snapshots a client gets.

## Numbers

A full match of 12 bots offline (seed 1, 602 s), on an M-series Mac mini with little else running:

| | |
| --- | --- |
| Score | 35.75 to 32.00, on time |
| Kills, assists, respawns | 64, 15, 81 |
| Contribution, before the cap | 254 to 1,505, mean 924 |
| Simulation step | mean 3.9 ms, median 3.8, p99 5.8, max 19.0 |
| Step in the first and the last 10 s | 3.2 ms, 3.6 ms |
| Pickups lying around | about 33 |

The activity server with 30 bots (`bench.brawl30`, 2 minutes, unpaced), on an M1 Mac mini with nothing
else building, takes 4.7 ms of CPU a tick on average and 6.0 at p99. The budget is 12 ms at p99. That is
with the pickups' sensor change ([Server load](../../perf/phase-3-load.md)); three runs differ by 0.13 ms
at p99.

```mermaid
xychart-beta
  title "12 bots: simulation step. 30 bots: whole server tick, ms"
  x-axis ["12 bots, mean", "12 bots, p99", "30 bots, mean", "30 bots, p99"]
  y-axis "ms (a tick is 16.7)" 0 --> 17
  bar [3.9, 5.8, 4.7, 6.0]
```

## Playtest

The 12-human internal playtest the acceptance asks for needs the networked client (FATE-57 to
FATE-59) and a hosted server; its notes go in `docs/playtests/` when it runs.
