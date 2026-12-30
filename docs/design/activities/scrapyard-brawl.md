# Scrapyard Brawl (PVP)

FATE-62, spec 07b §10: the first PVP activity. Six against six in armed vehicles in a junkyard
arena, for 10 minutes or until a team reaches 50 points.

The rules are data, `brawl:` in `data/activities/scrapyard_brawl.ron`; the simulation's ledger is
`crates/game/src/brawl.rs`, the yard and its bots are `crates/game/src/scenarios/scrapyard_brawl.rs`,
and the activity server plays it with `BrawlRules` (`crates/server-activity/src/rules.rs`).

!!! info "Differences from Plane (FATE-62)"
    - **The wreck rule is a data flag, `persist_wrecks`, set to `false`** until the owner
      chooses (needs-owner). With `true`, a player whose own vehicle (the one they started in) is
      wrecked during the match has it listed as wrecked for good in the results, and FATE-61 turns
      it into breakdown parts. With `false`, activity wrecks only cost condition. The match plays the
      same either way; only the report differs, and a test checks both.
    - **The respawn vehicle is a stock armed pickup, not a loaner rebuilt from Common parts.** The
      loaner copy of the chosen vehicle comes with the garage selection on the server (FATE-61's
      join data); the 5 s delay and the team spawn are as specified. The spark is not flown in the
      activity.
    - **The yard is fixed ground, not voxel terrain**: asphalt with a wall, two lines of breakable
      wreck shells (`prop.wreck_shell`) with three gaps each, and four ramps. Nothing in it is
      dug, so "edits reset each run" holds by construction; the wrecks are rebuilt every match.
    - **No objective holds yet.** The contribution formula keeps its `50 × holds` term, at 0 until
      the yard has a hold zone.
    - **Teams are the first and second six slots.** Drafting by mmr is matchmaking's job (FATE-60),
      which fills the slots.
    - **Scoreboard, kill feed, team indicators and the end screen are not in this part.** The
      results the server reports carry everything they show.

## The match

```mermaid
sequenceDiagram
    participant S as Activity server
    participant W as Yard (fate-game)
    participant R as BrawlRules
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
    S-->>S: MatchResults: contribution, placement, wrecked_for_good per slot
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
  nothing.

A player's contribution, which FATE-61 rolls loot from, is

$$
C = 100k + 25a + \frac{d}{10} + 50h
$$

for $k$ kills, $a$ assists, $d$ damage dealt to enemies and $h$ objective holds. Worked example:
3 kills, 2 assists, 1,250 damage and one hold give $300 + 50 + 125 + 50 = 525$. The winning team
places 1 and the other 2; a draw places both 1.

## The yard

```mermaid
flowchart TB
    subgraph north["Team 0 spawn, z = +105"]
    end
    L1["wreck line z = +40 · gaps at x = −75, 0, +75"]
    mid["ramps at (±30, 0) and (0, ±18)"]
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

## Offline results

`test.brawl.bots12`, seed 1, 90 s of play: 3 : 3.5 points, 6 kills, 2 assists, 52,344 damage and
10 respawns, 6.5 ms mean and 21.3 ms p99 per tick at a load average of about 50 on the shared Mac.
At 410 s into the full 12-bot match the score stood at 20.5 : 15.25 (33 kills, 11 assists). The
full match, the 30-bot cost and the golden are still to record.

## Playtest

The 12-human internal playtest the acceptance asks for needs the networked client (FATE-57 to
FATE-59) and a hosted server; its notes go in `docs/playtests/` when it runs.
