# Scrapyard Brawl (PVP)

FATE-62, spec 07b §10: the first PVP activity. Six against six in armed vehicles in a junkyard
arena, for 10 minutes or until a team reaches 50 points.

The rules are data, `brawl:` in `data/activities/scrapyard_brawl.ron`; the simulation's ledger is
`crates/game/src/brawl.rs`, the yard is `crates/game/src/brawl_map.rs`, its
[props](scrapyard-props.md) are in `data/yard/`, its scene and bots are
`crates/game/src/scenarios/scrapyard_brawl.rs`,
and the activity server plays it with `BrawlRules` (`crates/server-activity/src/rules.rs`).

!!! info "Differences from Plane (FATE-62)"
    - **The respawn vehicle is a stock armed pickup, not a copy of yours in Common parts.** You
      start in [your own vehicle](../../architecture/matchmaking.md#the-vehicle-a-player-brings).
      Without a weapon on it you start in the stock pickup too, are told why, and cannot lose
      yours. The pickup every account starts with has a light machine gun on its hood, so it
      plays as it is (owner-approved 2026-12-31).
    - **The report does not say how damaged each part is,** only that the vehicle was wrecked. Breaking the wreck down then uses the store's smallest wreck damage.
    - **Nothing digs in the yard yet.** It is voxel terrain, but no weapon or vehicle here edits it, so
      "edits reset each run" holds by construction. The loose wrecks are rebuilt every match.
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

A player respawns on their own spawn point if no husk or vehicle is within `respawn_clear_m` (8 m) of
it, otherwise on their team's nearest point that is clear (ties go to the lower number). If none is
clear, the respawn waits until one is. Husks still stay for 20 s. Without this rule, a player wrecked
on their spawn point came back inside their own husk and was wrecked again until it was cleared.
[Quarry Rush](quarry-rush.md) uses the same rule with a 6 m radius.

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
  x-axis ["2 hunter", "10 holder", "8 hunter", "5 hunter", "0 escort", "11 hunter", "9 escort", "6 escort", "4 holder", "1 holder", "7 holder", "3 escort"]
  y-axis "points" 0 --> 1000
  bar [765, 723, 700, 697, 634, 548, 516, 514, 452, 432, 412, 410]
  line [345, 303, 340, 357, 244, 278, 186, 184, 272, 282, 262, 260]
```

The line is the part that comes from damage. The hardest hitter of twelve full matches (six
on the first test layout, six on this yard) dealt 67,128, which is 448 points, so nobody reaches the cap by shooting alone.

### Role balance

Every role should earn the same (07b §10). `crates/game/tests/brawl_roles.rs` plays three full matches
(seeds 1 to 3) in which each side has two holders, two hunters and two escorts, and checks that the
mean of each role is within 15% of the mean of all three, before and after the cap. Seeds 4 to 6 were
not used to tune the weights.

| Mean of 12 bots a role | Holder | Hunter | Escort | Furthest from the mean | Bots over 1,000 |
| --- | --- | --- | --- | --- | --- |
| Before, seeds 1 to 3 | 1,283 | 1,504 | 1,052 | 18% | 26 of 36 |
| New weights, seeds 1 to 3 | 754 | 712 | 656 | 7% | 5 of 36 |
| Before, seeds 4 to 6 | 1,206 | 1,616 | 1,258 | 19% | 30 of 36 |
| New weights, seeds 4 to 6 | 785 | 765 | 760 | 2% | 8 of 36 |

Those rows are from the first test layout, which the weights were tuned on. The yard as it is now, with
the same weights:

| Mean of 12 bots a role | Holder | Hunter | Escort | Furthest from the mean | Bots over 1,000 |
| --- | --- | --- | --- | --- | --- |
| **The real yard, seeds 1 to 3** | **627** | **653** | **615** | **3%** | **0 of 36** |
| **The real yard, seeds 4 to 6** | **656** | **659** | **607** | **5%** | **4 of 36** |
| With clear-spot respawns and the gearbox fix (FATE-57), seeds 1 to 3 | 686 | 650 | 570 | 10% | 1 of 36 |
| With clear-spot respawns and the gearbox fix (FATE-57), seeds 4 to 6 | 633 | 758 | 614 | 13% | 4 of 36 |
| **Hunters stop at 28 m, not 22 m, seeds 1 to 3** | **562** | **681** | **620** | **10%** | **2 of 36** |
| **Hunters stop at 28 m, not 22 m, seeds 4 to 6** | **557** | **578** | **576** | **2%** | **0 of 36** |

Three matches are a small sample: the furthest role moves by several percent from one set of three to the
next. Over seeds 1 to 12 the hunter was 7% above the mean before the gearbox fix and 11% after it, with
the escort 8% below. Hunters closed to 22 m of their target; at 32 m (seeds 1 to 6) they fell 9% below.
At 28 m, over seeds 1 to 12, holders earn 567, hunters 618 and escorts 582: 5% at most.
Seeds 13 to 24, not used to choose it, give 659, 646 and 639: 2% at most, and 2.92 drops a match.

"Before" is the same matches at 100 a kill, 25 an assist, 100 damage a point and 50 a hold.

```mermaid
xychart-beta
  title "Contribution by role, seeds 1 to 3: old weights (bars) and new (line), first layout"
  x-axis [holder, hunter, escort]
  y-axis "points" 0 --> 1600
  bar [1283, 1504, 1052]
  line [754, 712, 656]
```

What each role did in the real yard with hunters at 28 m, on average (seeds 1 to 12):

| Role | Kills | Assists | Damage | Holds | Times wrecked |
| --- | --- | --- | --- | --- | --- |
| Holder | 5.71 | 0.29 | 40,229 | 0.83 | 11.12 |
| Hunter | 8.31 | 0.65 | 48,737 | 0.25 | 6.67 |
| Escort | 5.69 | 0.31 | 36,363 | 1.10 | 9.02 |

### Drops

The loot table gives one drop, and one more for every `per_drop` of contribution, up to three. The owner
approved about 2.9 drops a match (2026-12-30), so `per_drop` follows what the bots earn: it was 400 with
the old weights and 240 with the new ones on the first test layout. In the real yard they earned a little
less, so it became 200. Two later fixes lowered the average again. Respawning on a clear spot took it
from 2.90 to 2.88, and the gearbox following the pedal (FATE-57), which changes how the bots turn,
took it to 2.83. So it is now 190. Bots of seeds 1 to 6, 12 a match:

| Drops a match, mean | Seed 1 | 2 | 3 | 4 | 5 | 6 | All |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Test layout, old weights, a drop per 400 | 2.83 | 2.75 | 2.92 | 2.92 | 2.92 | 3.00 | **2.89** |
| Test layout, new weights, a drop per 240 | 3.00 | 2.92 | 2.75 | 2.83 | 2.83 | 3.00 | **2.89** |
| Real yard, a drop per 240 | 2.67 | 2.83 | 2.92 | 2.83 | 2.42 | 3.00 | **2.78** |
| Real yard, a drop per 200 | 3.00 | 2.92 | 2.92 | 2.83 | 2.75 | 3.00 | **2.90** |
| With both fixes, a drop per 200 | 2.92 | 2.92 | 2.83 | 2.83 | 2.67 | 2.83 | **2.83** |
| With both fixes, a drop per 190 | 2.92 | 2.92 | 2.92 | 2.83 | 2.92 | 2.83 | **2.89** |
| **And hunters stopping at 28 m** | 2.83 | 2.83 | 2.83 | 2.92 | 2.75 | 3.00 | **2.86** |

Over seeds 1 to 12 the last row's average is 2.90.

By role, over seeds 1 to 6, that is 2.88 for holders, 2.96 for hunters and 2.75 for escorts. Of the
72 bots, 62 get three drops and 10 get two.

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

![The whole yard from above during a bot match](../../assets/img/fate-62/brawl-yard-top.gif)

![From behind a truck, from the spawn to the hold zone](../../assets/img/fate-62/brawl-yard-drive.gif)

`map:` in the activity's file lists one half of the yard, team 0's. The other half is the same turned
half a turn about the middle, so neither team has the better side (a test compares them).

```mermaid
flowchart TB
    S0["Team 0 spawn, z = +100<br/>behind a screen of containers two high"]
    W["west lane x = −75<br/>over a mound, past the berm"]
    M["middle lane x = 0<br/>round the second screen"]
    E["east lane x = +75<br/>past the ditch"]
    Z["hold zone: weigh station<br/>on a pad 1.2 m high"]
    S1["Team 1 spawn, z = −100"]
    S0 --> W & M & E
    W & M & E --> Z
    Z --> S1
```

- **Ground**: rough dirt, a ditch 1.6 m deep and a berm 1.6 m high on the flanks, and a mound in a
  lane. No slope is steeper than about 25° (a test).
- **Lanes**: three, at least 10 m clear between cover, and a way round on each flank.
- **Cover**: a line of car stacks, containers and scrap piles 36 to 50 m out, and looser pieces between
  it and the zone. Loose wrecks break and move.
- **Hold zone**: a concrete pad raised 1.2 m, with its slope as the ramp from every side. The gantry,
  7 m high, shows it from range; four low barriers cover a truck's body but not its gun.
- **Spawns**: containers two high in front, a second screen behind the gap in the middle, and ways out
  at both ends. `crates/game/tests/brawl_yard.rs` casts a ray between every pair of opposing spawns at
  1.5, 2.6 and 4.5 m up, and none gets through.
- **Bounds**: a 4 m fence on the flanks and containers behind the spawns, with an unseen wall 8 m high
  inside them.

## Bots

Each bot plays one of three roles. `bots:` in the activity's file lists a team's roles, and the match's
seed picks which player starts the list, for each team on its own (`BrawlDef::bot_role`). So a seed is
always the same match, and different seeds are different ones.

```mermaid
flowchart LR
    seed["seed + slot"] --> role{role}
    role -->|holder| H["park in the hold zone;<br/>shoot whoever contests it first"]
    role -->|escort| E["park beside the holder nearest the zone;<br/>shoot whoever is nearest to them"]
    role -->|hunter| K["chase one enemy to 28 m;<br/>change only for one 25 m nearer"]
    H & E & K --> way["drive: the cheapest way<br/>round what stands in the yard"]
    way --> fire["fire inside 90 m<br/>when nothing tall is between"]
```

A bot finds its way with A* over 2.5 m cells, three times a second, and drives at the farthest point of
it that a straight line reaches (`YardPlan`). It keeps 2 m from anything solid, and 4 m where it can. It
does not know about wrecks and other trucks: it backs out after 3 s of driving without getting anywhere.
It holds its fire while a piece over 2.2 m high is between it and its target, and shoots the nearest
enemy it can hit instead. A hunter closes to 28 m and goes on until it has a shot. An escort with no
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

A full match of 12 bots offline (seed 1) in the yard as it is now:

| | |
| --- | --- |
| Score | 44.25 to 37.00, on time |
| Kills, assists, times wrecked | 81, 1, 112 |
| Contribution, before the cap | 410 to 765, mean 567 |

The step times below are from the first test layout, flat ground with wreck shells. The real yard, with
placeholder boxes for its props, takes 18% more CPU cycles for the same 20 s of 30 bots (56.3 against
47.6 billion, one run each, solver on one thread). The perf job
now runs `bench.brawl30` on a calibrated runner, with a budget of 16.7 ms at p99
([CI](../../guides/ci.md)).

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

Everything the 12-human internal playtest needs is on `main`: the networked client (FATE-57 to
FATE-59), **Play online**, the hosted servers and remote joins through the tunnel (FATE-67). The
[Phase 3 playtest guide](../../playtests/phase3-guide.md) says how to host and join a session. Its
notes go in `docs/playtests/` from the [template](../../playtests/TEMPLATE.md); none has been
recorded yet, so this acceptance point is still open.

Until then, the bots stand in for the players. `twelve_bots_play_a_match_and_the_store_takes_the_report`
(`crates/server-activity/tests/brawl.rs`) drafts 12 bots by rating, plays a match to its end on the
real rules, with one player leaving halfway, and sends the report through the store. It checks:

- the standings, teams and placements;
- each player's contribution against the formula, up to the store's cap;
- the wrecked pickups in the garages, as `persist_wrecks` says;
- every player's drops from the real `data/loot/scrapyard_brawl.ron`: as many as their contribution
  earns, and every part Scrap-Born.

`crates/meta-memory/tests/match_wrecks.rs` runs the wreck rule with the flag on and off.
