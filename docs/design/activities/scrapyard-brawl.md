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
    - **The contribution weights are tuned, not the spec's** (owner-approved 2026-12-30). The spec has $100k + 25a + d/10 + 50h$.
      Damage alone passed the store's cap of 1,000 at that rate, and with damage at 100 a point
      hunters still earned 43% more than escorts. [Role balance](#role-balance) has the numbers.
    - **The end screen shows how many drops each player earned, not which.** The store rolls the items
      after the match ([Activity HUD](activity-hud.md#scrapyard-brawl)).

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
C = 30k + 10a + \frac{d}{150} + 150h
$$

for $k$ kills, $a$ assists, $d$ damage dealt to enemies and $h$ objective holds. Worked example:
3 kills, 2 assists, 12,000 damage and one hold give $90 + 20 + 80 + 150 = 340$. The winning team
places 1 and the other 2; a draw places both 1.

The store takes 1,000 at most. What the 12 bots of a full match earn (seed 1), highest first, before
that cap:

```mermaid
xychart-beta
  title "Contribution of each bot in a full match, before the cap of 1,000"
  x-axis ["0 escort", "10 holder", "7 holder", "8 hunter", "9 escort", "5 hunter", "2 hunter", "11 hunter", "3 escort", "4 holder", "1 holder", "6 escort"]
  y-axis "points" 0 --> 1000
  bar [899, 837, 837, 808, 711, 688, 676, 631, 583, 578, 527, 490]
  line [299, 357, 297, 388, 291, 418, 376, 361, 283, 268, 317, 280]
```

The line is the part that comes from damage. The hardest hitter of six full matches dealt 67,128,
which is 448 points, so nobody reaches the cap by shooting alone.

### Role balance

Every role should earn the same (07b §10). `crates/game/tests/brawl_roles.rs` plays three full matches
(seeds 1 to 3) in which each side has two holders, two hunters and two escorts, and checks that the
mean of each role is within 15% of the mean of all three, before and after the cap. Seeds 4 to 6 were
not used to tune the weights.

| Mean of 12 bots a role | Holder | Hunter | Escort | Furthest from the mean | Bots over 1,000 |
| --- | --- | --- | --- | --- | --- |
| Before, seeds 1 to 3 | 1,283 | 1,504 | 1,052 | 18% | 26 of 36 |
| **Now, seeds 1 to 3** | **754** | **712** | **656** | **7%** | **5 of 36** |
| Before, seeds 4 to 6 | 1,206 | 1,616 | 1,258 | 19% | 30 of 36 |
| Now, seeds 4 to 6 | 785 | 765 | 760 | 2% | 8 of 36 |

"Before" is the same matches at 100 a kill, 25 an assist, 100 damage a point and 50 a hold.

```mermaid
xychart-beta
  title "Contribution by role, seeds 1 to 3: before (bars) and now (line)"
  x-axis [holder, hunter, escort]
  y-axis "points" 0 --> 1600
  bar [1283, 1504, 1052]
  line [754, 712, 656]
```

What each role did, on average (seeds 1 to 3):

| Role | Kills | Assists | Damage | Holds | Times wrecked |
| --- | --- | --- | --- | --- | --- |
| Holder | 7.50 | 0.25 | 45,182 | 1.50 | 10.50 |
| Hunter | 9.25 | 0.00 | 55,800 | 0.42 | 6.25 |
| Escort | 5.75 | 0.00 | 40,664 | 1.42 | 10.42 |

### Drops

The loot table gives one drop, and one more for every `per_drop` of contribution, up to three. The new
weights earn less, so `per_drop` came down with them and the average match still gives about 2.9
(owner-approved 2026-12-30). Bots of seeds 1 to 6, 12 a match:

| Drops a match, mean | Seed 1 | 2 | 3 | 4 | 5 | 6 | All |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Old weights, a drop per 400 | 2.83 | 2.75 | 2.92 | 2.92 | 2.92 | 3.00 | **2.89** |
| New weights, a drop per 400 | 2.33 | 2.08 | 2.33 | 2.42 | 2.33 | 2.25 | 2.29 |
| **New weights, a drop per 240** | 3.00 | 2.92 | 2.75 | 2.83 | 2.83 | 3.00 | **2.89** |

By role that is 2.88 for holders, 2.96 for hunters and 2.83 for escorts. Of the 72 bots, 64 get three
drops and 8 get two, the same as before.

### Limits

Holds go mostly to the team that is winning the middle, so a single holder's match can be
far from the mean. And bots almost never make an assist, so `per_assist` is not tested by this.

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
| `fields`: `hold_contested` | 1 while both teams are in the zone |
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

Each bot plays one of three roles. `bots:` in the activity's file lists a team's roles, and the match's
seed picks which player starts the list, for each team on its own (`BrawlDef::bot_role`). So a seed is
always the same match, and different seeds are different ones.

```mermaid
flowchart LR
    seed["seed + slot"] --> role{role}
    role -->|holder| H["park in the hold zone;<br/>shoot whoever contests it first"]
    role -->|escort| E["park beside the holder nearest the zone;<br/>shoot whoever is nearest to them"]
    role -->|hunter| K["chase one enemy to 22 m;<br/>change only for one 25 m nearer"]
    H & E & K --> way["drive: through the nearest gap,<br/>round the ramps"]
    way --> fire["fire inside 90 m"]
```

When a wreck line is in the way a bot drives to the near side of the nearest gap, then through it. It
keeps 9 m from the middle of a ramp: a truck that takes one crooked rolls over, and the yard has
nothing that rights it. It backs out after 3 s of driving without getting anywhere. An escort with no
holder alive goes to the zone itself. A bot's input is a function of its memory and what a client sees,
so the server's bots play from snapshots with the same code. `cargo run --release -p fate-game --example
brawl_probe -- <scene> [ticks] [seed]` prints the score every 10 s.

| Scene | What it is |
| --- | --- |
| `activity.scrapyard_brawl` | the activity's scene, 12 slots; offline, 12 bots play the match |
| `test.brawl.bots12` | 12 bots for 90 s (golden) |
| `bench.brawl30` | 30 bots, 15 a side: the tick cost run |

On the activity server, `BotLink` gives the same bots only the snapshots a client gets.

## Numbers

A full match of 12 bots offline (seed 1), on an M-series Mac mini. The step times were taken with
little else running, before the bots had roles; the rest is from the bots as they are now:

| | |
| --- | --- |
| Score | 46.25 to 48.00, on time |
| Kills, assists, times wrecked | 94, 1, 117 |
| Contribution, before the cap | 490 to 899, mean 689 |
| Simulation step | mean 3.9 ms, median 3.8, p99 5.8, max 19.0 |
| Step in the first and the last 10 s | 3.2 ms, 3.6 ms |
| Pickups lying around | about 33 |

The activity server with 30 bots (`bench.brawl30`, 2 minutes, unpaced) takes about 5.6 ms of CPU a tick
on average and 8.3 at p99, on an M1 Mac mini with the pickups' sensor change
([Server load](../../perf/phase-3-load.md)). The budget is 12 ms at p99. The Mac mini was also running CI
tests, so single runs of the same match gave 7.9 to 14.3 ms at p99. Every run plays the same match, so
these numbers take the median of six runs for each tick; none of those medians is over 12 ms. A run on
an idle machine is still to do. Before the bots played the zone it was 4.7 ms and 6.0.

```mermaid
xychart-beta
  title "12 bots: simulation step. 30 bots: whole server tick, ms"
  x-axis ["12 bots, mean", "12 bots, p99", "30 bots, mean", "30 bots, p99"]
  y-axis "ms (a tick is 16.7)" 0 --> 17
  bar [3.9, 5.8, 5.6, 8.3]
```

## Playtest

The 12-human internal playtest the acceptance asks for needs the networked client (FATE-57 to
FATE-59) and a hosted server; its notes go in `docs/playtests/` when it runs.
