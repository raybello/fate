# Quarry Rush (PVE)

FATE-63, spec 07b §10: the first group PVE activity. Four to twelve players mine ore out of a
quarry pit and deliver a quota of it to the refinery before a 12-minute timer runs out, while Hollow
waves come over the rim. Diggers, haulers and guards each earn the same: the plan's "the bulldozer
driver earns as much as the top gunner".

The rules are data, `quarry:` in `data/activities/quarry_rush.ron`; the simulation is
`crates/game/src/quarry.rs`, the scenes and bots are `crates/game/src/scenarios/quarry_rush.rs`,
and the activity server plays it with `QuarryRules` (`crates/server-activity/src/rules.rs`).

!!! info "Differences from Plane (FATE-63)"
    - **Ore is carried as ore units in a bed, not as cargo manifest entries.** Every vehicle in the
      activity has an `OreLoad` (units). A digger whose bed is full tips it as a pile 5 m to its right, clear of its own cut; a pickup that is
      not mining picks a pile up by stopping at it; a bed inside the refinery's zone is delivered.
      Moving the load into the FATE-32 cargo manifest is a follow-up once the manifest replicates.
    - **One ore unit is 10 kg of ore** (`units_per_kg: 0.1`). Plane gives the quota (900 per
      player) but not the unit. With it, six bots reach about 80% of their quota in the 12
      minutes (below); playtests set it.
    - **A wrecked player comes back after 5 s** (`respawn_s`) in a fresh pickup at their spawn
      point, or the nearest one with no husk or vehicle within 6 m (`respawn_clear_m`); with none
      clear they wait. This is the [Brawl's rule](scrapyard-brawl.md#rules), in the same code
      (`activity::respawn_spot`). The ore in the wreck's bed stays behind as a pile; the husk is cleared 20 s
      after the wreck (`wreck_clear_s`) so a long match does not pile up bodies. Plane gives
      Quarry Rush no wreck rule; this follows the Brawl proposal without the loaner.
    - **The HUD's role icons are placeholders.** The crew panel draws each role's initial in a
      hexagon until the `role.digger`, `role.hauler` and `role.guard` icons arrive from the UI
      art pipeline; the quota bar, timer and wave warning are final.
    - **The wave warning shows 15 s before each wave** (`warn_s`). Plane asks for a warning, not
      its lead time.
    - **The veins hold far more than twice the quota.** They are at least three (`min_veins`), so
      four diggers have room; with the 10 kg unit, three veins hold 7.5 to 8.5 times the
      12-player quota.
    - **The quarry is a fixed pit with a seeded layout**, not a generated biome: the plateau, pit
      and slope are the same every run; the veins, nest angles and wave placement come from the
      seed.
    - **Veins are planned for 12 players.** The 30-bot bench scene uses the 12-player map with more
      spawn rows; a 30-player quarry (Phase 4) needs a bigger floor.
    - **Wave drones come straight at the pit.** Each wave drone's home is the pit floor and it
      starts chasing the nearest player, so a wave always reaches the players.
    - **Guard "damage prevented near allies"** is the damage a guard does to drones within
      25 m of another player.

## The match

```mermaid
sequenceDiagram
    participant S as Activity server
    participant W as Scene (fate-game)
    participant R as QuarryRules
    S->>W: build activity.quarry_rush (seed)
    Note over W: terrain from QuarrySource, 12 pickups at the spawn rows
    S->>S: Lobby, Countdown (vehicles held)
    S->>W: MatchClock.running_from = t, players = connected
    Note over W: quota = 900 x players
    loop every tick
        S->>W: step(inputs)
        W->>W: mine, waves, haul, deliver, kills (QuarryRun ledger)
        S->>R: on_tick(world)
        R-->>S: is_over = quota met
    end
    S->>S: Ended (Score or Time)
    S->>R: score, role, outcome per slot
    S-->>S: MatchResults for FATE-61 (contribution, role, drop scale)
```

The server drives the scene's `MatchClock`; offline, the scene starts it itself at tick 120 and ends
it on the quota or the timer. Nothing in the quarry runs before the clock does, so the lobby and
countdown cost nothing.

## Rules

--8<-- "reference/generated/quarry-rush.md"

## The map

A plateau at 24.25 m with a pit in it: a flat rock floor 36 m across the radius at 12.25 m, and a
straight 13.5° slope up to the rim at 86 m. Dirt tops the plateau; the refinery is a concrete pad
112 m from the centre on the spawn side, and the spawn rows stand behind it. Three Hollow nests sit
104 m out on the plateau at seeded angles, none within 50° of the refinery.

Each ore vein is a flat ellipsoid in the floor (iron, copper and bauxite in turn): a radius $r$
from the seed in 6 to 9 m, half-thickness $h = 2$ m, its centre $s h$ under the floor
($s = 0.5$). Its ore under the floor is

$$
V = \pi r^2 h \left(s + \tfrac{2}{3} - \tfrac{s^3}{3}\right), \qquad
U = V \cdot \rho \cdot f \cdot u,
$$

with density $\rho = 2600$ kg/m³, ore share $f = 0.3$ (`data/materials.ron`) and
$u = 0.1$ units per kg. Worked example: $r = 7.5$ m gives
$V = \pi \cdot 56.25 \cdot 2 \cdot 1.125 = 397.6$ m³ and $U = 397.6 \cdot 2600 \cdot 0.3 \cdot 0.1 = 31{,}013$
units. The generator adds veins until they hold at least twice the 12-player quota
($2 \times 10{,}800 = 21{,}600$ units) and there are at least three, so the floor holds about
eight times the quota. A test checks the formula
against the voxels the source makes (within 3%) and the guarantee over several seeds.

The terrain is built from the seed every run and never attached to a world store, so no dig outlives
the match.

## Roles and contribution

Roles are inferred from what a player did:

| Role | Metric |
| --- | --- |
| Digger | terrain dug out with the mining tool, m³ |
| Hauler | ore delivered to the refinery, units |
| Guard | $1 \times$ kills $+ 0.01 \times$ hit points done to drones within 25 m of another player |

A player's contribution is their share of each role against the team mean, summed and capped:

$$
C_p = \min\!\left(1000,\; \sum_{\text{role}} \frac{m_{p,\text{role}}}{\bar m_\text{role}} \times 300\right),
\qquad \bar m_\text{role} = \frac{1}{N}\sum_q m_{q,\text{role}}.
$$

Their role is the one with the largest share. Worked example: six players, two to a role. Each
digger digs 410 m³, so the team mean is $820 / 6 = 136.7$ m³ and each digger scores
$410 / 136.7 \times 300 = 900$. The haulers and the guards come out the same way, so all six score
900: every role earns the same (the acceptance test asks for ±15%). A role with fewer players pays
more per player: one digger among six, with the same team total, scores $6 \times 300$, capped at
1,000. Filling an empty role is the best way up.

```mermaid
xychart-beta
    title "Contribution against your share of the team's work in one role (6 players)"
    x-axis "your metric / team total" [0, 0.1, 0.2, 0.3, 0.333, 0.4, 0.5, 0.556, 0.6]
    y-axis "points" 0 --> 1000
    line [0, 180, 360, 540, 600, 720, 900, 1000, 1000]
```

## Outcome

| Delivered | Outcome | Loot (FATE-61) |
| --- | --- | --- |
| the quota | win: the match ends at once | `data/loot/quarry_rush.ron`, full drop count, origin Quarry-Born |
| at least 60% | partial | the same table at 0.5× the drop count |
| less | consolation | consolation materials only (drop scale 0) |

The server reports `MatchResults`: the activity, why it ended, time played, the outcome and its drop
scale, and per slot the contribution, role and whether the player was there at the end.

## Hollow waves

Every 90 s from 90 s in, a wave of $\lfloor 2 + 0.5 \times \text{players} \rfloor$ drones, a quarter of
them Wasps, comes from the nests in turn, through the same `WaveSpawner` hook the pump hold uses
(FATE-52): the hook places them under the Hollow's spawn rules (never on screen or close, the active
cap). The AI behind the hook is the flow field now; the swarm navmesh replaces it behind a flag
without changing this.

## Scenes and bots

| Scene | What it is |
| --- | --- |
| `activity.quarry_rush` | the activity's scene, 12 slots; offline, 12 bots play the whole match |
| `test.quarry.rush6` | 6 bots, two to a role, 2 minutes with the first wave (golden) |
| `bench.quarry.rush30` | 30 bots on the 12-player map: the tick cost run |

A bot plays one role from what a client sees (`BotView`): a digger drives to its spot on a vein and
holds Mine, creeping a metre on after three sweeps so it works a ramp down into the ore; a hauler
carries the nearest pile to the refinery; a guard stays by its digger and shoots the nearest drone.
`cargo run --release -p fate-game --example quarry_probe -- <scene> [ticks] [seed]` prints the
ledger every 10 s.

## Offline results

Full 12-minute matches with bots, seed 1 (`quarry_probe`):

| Scene | Delivered | Quota | Share | Outcome | Waves (drones) | Respawns |
| --- | --- | --- | --- | --- | --- | --- |
| `test.quarry.rush6` (6 bots) | 4,265 | 5,400 | 79% | partial | 7 (35) | 0 |
| `activity.quarry_rush` (12 bots) | 6,042 | 10,800 | 56% | consolation | 7 (56) | 0 |

The bots are the limit, not the rules: haulers lose time getting stuck among the diggers and their
cuts, and twelve bots crowd three veins.

Tick cost offline on the Mac Pro (release, the whole step including physics, terrain and the Hollow;
the 6- and 12-bot runs shared the machine with each other),
12-minute runs for 6 and 12 bots, 2 minutes for 30:

| Bots | Mean ms | p99 ms | Max ms |
| --- | --- | --- | --- |
| 6 | 2.7 | 11.1 | 75.8 |
| 12 | 4.8 | 15.2 | 90.9 |
| 30 | 13.2 | 26.5 | 135.0 |

The 30-bot run (9,000 ticks) ran at a load average of 46 to 54 on the shared Mac, so its numbers
are high; the activity server's own numbers are below. Thirty bots are over the
server budget (p99 ≤ 12 ms, 07b §12) either way. A profile of that run (macOS `sample`, 10 s)
puts most of the time in Rapier's joint solver for 30 part-level pickups (the multibody joints of
their wheels and parts), as in the server's `server.yard30` load scene (p50 8.5 ms, FATE-56); the
quarry's own systems and the terrain mesher are about 1% each. Quarry Rush costs more than the yard
because the pickups stand on terrain trimeshes instead of a box and the Hollow are in play. The
fix is in vehicle physics and the LOD tiers, not in the quarry.

## HUD

The activity HUD ([Activity HUD](activity-hud.md)) shows the quota bar, the match clock, the crew's
roles and the wave line, which turns into a warning banner `warn_s` (15 s) before each wave.
`QuarryRules::hud_state` fills them from the ledger on the server, and every client gets them
in the activity record.

![Quarry Rush HUD in a networked match with 11 bots, a timelapse of the whole match](../../assets/img/fate-63/hud-quarry.gif){ width="640" }

The GIF is a timelapse of a networked match: `fate-server-activity --activity
activity.quarry_rush --listen 127.0.0.1:4455 --bots 11`, joined by `fate-client-native --join`.
It runs from the countdown through the first wave's warning, wave 2 with its Hollow left, and
ore climbing to 5,265 of 10,800. It is a frame every minute or so because a predicting client in
the quarry spends about a second a frame saving the physics world for rewinds, terrain colliders
included (the netcode lane has the profile).

![The networked client 7 minutes in: ore 5,265 of 10,800, the next wave's clock and the crew](../../assets/img/fate-63/hud-quarry-net.jpg){ width="640" }

## Objective cues

The activity returns its own cue targets (`quarry::cue_targets`) through FATE-158's cue system, for
the local player's slot (`activity::LocalSlot`): the nearest vein as a gather ring with the hint
"Stop inside the ring and hold E" while the bed has room, the nearest pile as a park ring, and,
once the bed is full or no pile waits, only the refinery ("Refinery: deliver N ore").

| Without the cues | With the cues |
| --- | --- |
| ![The first digger at its vein, cues hidden](../../assets/img/fate-63/quarry-dig-before.jpg) | ![The same frame with the vein's ring and hint](../../assets/img/fate-63/quarry-dig-after.jpg) |

![The first digger mining its vein with 12 bots, the vein's ring around it](../../assets/img/fate-63/quarry-dig.gif){ width="320" }
![The first hauler's cues over the digger's spot, three times real time](../../assets/img/fate-63/quarry-haul.gif){ width="320" }
![The first Hollow wave over the pit, twice real time](../../assets/img/fate-63/quarry-wave.gif){ width="320" }

`fate-client-native --quarry-capture <dir>` records these headless.

## On the activity server

A scene whose bots read the world lends them to the server's in-process bots (`BotInputs`), so the
bots play on the server as they do offline; `fate-server-activity --activity activity.quarry_rush
--unpaced` runs a match with them and reports the ledger. A Quarry Rush scene hosted as a free run
(`bench.quarry.rush30`) plays the quarry rules too.

| Run (server, unpaced, release, Mac Pro) | Ticks | p50 ms | p99 ms | Max ms | Over 16.6 ms | Core | Delivered |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `activity.quarry_rush`, 12 bots | 12,600 | 4.3 | 7.2 | 50.9 | 5 | 26.8% | 3,025 by 3.5 min |
| `bench.quarry.rush30`, 30 bots | 7,200 | 11.7 | 17.8 | 48.3 | 199 (2.8%) | 74.2% | piles not yet hauled at 2 min |

Twelve players fit the budget. Thirty are over it (p99 ≤ 12 ms, ≤ 0.1% of ticks over 16.6 ms, 60%
of a core), measured at a load average of about 15, for the reason above: 30 part-level vehicles in
Rapier. That is the Phase 4 scale for Quarry Rush and goes with the vehicle physics and LOD work.

## Budgets

Terrain edits are capped at `edits_per_tick` (64) across all players; a dig over the cap waits a
tick. Collider rebuilds follow the FATE-29 budget (`data/terrain_edits.ron`).
