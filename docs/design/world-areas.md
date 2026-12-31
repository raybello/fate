# World enemy areas

FATE-128, world lane step 5. In an open world the Hollow live in **areas**
placed from the world seed: **nests** in the hills, **patrols** walking the
plains and **hot zones** beside points of interest. Areas farther from the
settlement are harder. Every number is in `data/world_areas.ron`.

!!! warning "Behind a flag"
    This is new gameplay. `enabled: false` in the file keeps it out of every
    existing scene. It is on in the synthetic scenes below and in
    `world.sandbox` (`areas: true` in `data/world_sandbox.ron`), which places
    the areas and caches of its open world. Until the road network lands,
    that world's points of interest are its town's prefabs.

??? note "Differences from Plane (FATE-128 and spec 07a §11)"
    - 07a §11 has nests placed by world generation through a `hollow_nest`
      ruin tag. Here a separate, seeded pass places them from the
      ground and the points of interest, so the terrain generator stays
      free of enemy rules.
    - **New:** each area sets its drones' aggro radius (the sight range)
      and a leash. A drone farther than its leash from home gives up its
      chase and ignores targets until it is halfway home. Drones outside
      areas (missions, waves) keep the file's senses unchanged.
    - **New:** patrols, and per-area respawn times, counts and hit points.
    - Points of interest: the road network's sites (`RoadNetwork.pois`,
      the roads PR) once it lands; until then the town's prefabs, one per
      200 m.

## How areas are placed

```mermaid
flowchart LR
    seed["world seed"] --> hot["hot zones: one beside each point of interest ≥ 600 m out"]
    seed --> grid["site grid: 200 m cells, jittered, 300–3,000 m from the settlement"]
    grid --> roll["one roll per site, split across the kinds in order"]
    roll --> checks{"dry? slope? spacing?"}
    checks -- yes --> area["area: kind, tier by distance, count, aggro, leash, respawn"]
    hot --> area
    area --> nest["a Hollow nest with its area tuning"]
```

`fate_game::world_areas::place` is a pure function of the seed, the
settlement, the points of interest and the ground. Sites are visited row by
row; every site draws the same four numbers from the seed's stream whether
it is used or not, and the hot zones draw from a second stream, so one
change never shifts the rest. The maths is plain arithmetic and libm, and
there is no hash-map iteration, so the server and every client place the
same areas.

Each area becomes a Hollow nest ([Enemies](enemies.md)) with its own
tuning. The Hollow's global spawn rules still decide when it fills: at most
24 active drones within 300 m of a player, none within 60 m of a player or
in a camera's view, and a nest fills whole or not at all. Drones walk the
navmesh ([Navigation](../architecture/navigation.md)) as they always have.

--8<-- "reference/generated/world-areas-kinds.md"

### Hollow at the landmarks

The world's landmarks have their own Hollow. `landmarks` in
`data/world_areas.ron` lists them by the prop's species id:

| Landmark | Hollow | Chance | Drones (share of the tier's) |
| --- | --- | --- | --- |
| `airliner_crashed` | nest 35 m off | 100 % | 125 % |
| `train_derailed` | patrol on a 30 m loop round it | 100 % | 100 % |
| `building_demolished` | nest 20 m off | 70 % | 100 % |
| `gas_station_burnt` | nest 25 m off | 60 % | 100 % |
| `overpass_collapsed` | patrol on a 30 m loop round it | 80 % | 100 % |
| `shack_abandoned` | nest 20 m off | 35 % | 50 % |

`fate_game::world_areas::place_at_landmarks` places them after the grid,
from a seed stream of their own, so no other area moves. A landmark gets
nothing within 80 m of another area, inside the settlement's safe ring or
beyond the farthest area. The tier comes from distance, as for any area, so
a crashed airliner 2.6 km out holds more and tougher drones than one at
700 m. Each site and patrol point stands on the **navmesh**: the placer
builds the tiles under it from the generator's ground with
`data/nav.ron`'s settings (`GroundMesh`, as the live mesh is built from
the terrain) and moves the point onto the nearest walkable polygon within
6 m. A site with no mesh near it (under water, too steep) is skipped, and
so is a patrol with fewer than 3 loop points on the mesh. The landmark ids
are the landmarks lane's, and a world without a landmark's prop gets none
of its Hollow.

## Difficulty by distance

The tier is the first one whose outer distance is beyond the area:

--8<-- "reference/generated/world-areas-tiers.md"

Drones per fill for a kind with count scale $s$ and at most $c_\max$, in a
tier with range $[n_\min, n_\max]$:

$$
n = \operatorname{clamp}\left(\left\lfloor s \cdot n + \tfrac12 \right\rfloor,\ 1,\ c_\max\right)
\quad\text{for } n \in \{n_\min, n_\max\}
$$

**Worked example.** A hot zone ($s = 1.5$, $c_\max = 12$) 2,000 m out is in
T3 ($6$ to $9$): $\lfloor 1.5 \cdot 6 + 0.5 \rfloor = 9$ and
$\lfloor 1.5 \cdot 9 + 0.5 \rfloor = 14$, clamped to $12$, so it fills with
9 to 12 drones, 30 % of them Wasps, each with $1.3\times$ hit points (a
Skitter has $60 \times 1.3 = 78$).

![Areas per 250 m band and drones per fill, mean of 20 seeds](../assets/img/fate-128/areas-by-distance.svg)

## Drops

A drone killed in an area claims its tier's table instead of the plain
`enemy.hollow_drone`: the kind's loot source plus the tier's `loot_suffix`
(`enemy.hollow_drone.t3` is `data/loot/hollow_drone_t3.ron`). The kill goes
into the `HollowLedger` as before; the client claims it and the server
rolls it, so solo drops stay capped at Uncommon (07a §6) and the `enemy.`
claim rate applies. Farther tiers add fixed scrap on every kill, a second
pick from T3, and better part odds:

--8<-- "reference/generated/world-areas-drops.md"

The chance of at least one part in a kill with $k$ picks, when a pick is a
part with probability $p$, is $1-(1-p)^k$. **Worked example:** T3 has two
picks and parts weigh 20 of 100, so $1-0.8^2 = 36\%$; half of its parts are
Uncommon, so an Uncommon part is $1-0.9^2 = 19\%$ of kills.

Each table's full odds, with the 100k-roll check, are on
[Loot tables and tiers](loot.md#odds-per-table).

## World loot caches

Beside the areas and the points of interest lie **caches**: salvage crates,
abandoned vans to strip and, from T3 out, supply drop pods. Each is a
salvage node like any wreck (hold Interact beside it, 2.5 s a charge) with
its kind's table for its tier (`salvage.crate.t2` is
`data/loot/cache_crate_t2.ron`), rolled by the store as any salvage is.
`fate_game::world_caches::place` places them from the seed and the areas,
so every cache has the same spot and id on the server and every client.

The world's props hold **containers** too: a car trunk on each roadside
wreck, lockers by abandoned shacks and in demolished buildings and burnt gas
stations, trunks among a collapsed overpass's cars, and luggage strewn round
a crashed airliner or a derailed train (with its crates). `caches.props` in
`data/world_areas.ron` lists them by the prop's species id, with each
container's spots in the prop's frame and the chance a prop has them;
`fate_game::world_caches::place_on_props` places them from the seed and the
props' layout, on a seed stream of their own, so adding one leaves every
other cache where it was. They are salvage nodes with their own tables
(`salvage.trunk`, `salvage.locker`, `salvage.luggage`, by tier), rolled by
the server's store with the same rarities as any cache, and they refill by
the same rule. With no objective in hand, the nearest one not yet emptied
within 25 m gets a ring and a marker with its name (`Loot` in
`data/objective_cues.ron`), and the hint "Stop by it and hold E to open
it".

--8<-- "reference/generated/world-areas-caches.md"

**Respawn rule (the owner's choice, 2026-12-30).** An activity map is
built fresh each run, so its caches start full every time and never refill
within the run. A player world records each cache it empties with the time
it was emptied (`LootedCaches`, saved in the local save's `looted_caches`
by world seed) and refills it `refill_s` later: **24 hours** of real time
(`data/world_areas.ron`). The time is the world store's own: when the
player world attaches its store, and again at each flush, it asks
`WorldStore::now_ms` (a backend store answers from its clock through
`MetaStore::now_ms`), and between readings the simulation carries it
forward by its ticks (60 a second), so it never reads the client's clock
and replays the same everywhere (`StoreClock`). Local stores (save files,
IndexedDB) have no trusted clock and answer none, so nothing refills in a
world kept only on the device. A cache that came due while the world was
closed spawns full on load; one that comes due while it runs refills
within a second, and its lid, doors or petals close.

```mermaid
sequenceDiagram
    participant W as player world (sim)
    participant S as world store (backend)
    W->>S: attach: now_ms()
    S-->>W: store time T
    Note over W: StoreClock = T at tick k; time at tick n = T + (n - k) / 60 s
    W->>S: flush (autosave, quit): now_ms()
    S-->>W: store time T'
    Note over W: re-anchored; caches emptied 24 h before refill
```

```mermaid
stateDiagram-v2
    Full --> Emptied: last charge scavenged (emptied_at = store time)
    Emptied --> Full: player world, store time ≥ emptied_at + 24 h (on load or while running)
    Emptied --> Emptied: activity map (until the run ends; the next run is a new world)
```

| Salvage crate | Abandoned van | Supply drop |
| --- | --- | --- |
| ![The crate's lid opening](../assets/img/fate-128/cache_crate.gif) | ![The van's rear doors opening](../assets/img/fate-128/cache_wreck.gif) | ![The pod's petals opening](../assets/img/fate-128/cache_supply.gif) |

The models come from the owner's Codex → TRELLIS.2 → Blender pipeline
(`assets/props/cache_*`, prompts in each `*.prompt.md`), split into their
moving parts by `tools/blender/split_cache.py`. A part's origin is its
hinge; the clients swing it open once the cache has been scavenged:

| Cache | Moving part | Hinge (model frame, m) | Axis | Swing |
| --- | --- | --- | --- | --- |
| crate | `lid` | back top edge (0, 0.465, −0.46) | −x | 0 to 105° |
| van | `door_l`, `door_r` | outer rear corners (∓1.01, 1.43, −1.97) | +y, −y | 0 to 110° |
| pod | `petal_fl`, `petal_fr`, `petal_bl`, `petal_br` | each petal's foot | horizontal tangent (falls outward) | 0 to 80° |

## Maps

Seeds 1 to 3 of the current generator (6.4 km across, centred on the
settlement). Red: nests; orange: patrols, with their loops; magenta: hot
zones; a marker's size is its most drones per fill. Small squares are the
loot caches: crates cyan, vans yellow, supply pods white, containers on
props pink. White: the settlement
and its 300 m safe ring; dashed grey: the tier boundaries at 800, 1,600 and
2,400 m.

| Seed 1 | Seed 2 | Seed 3 |
| --- | --- | --- |
| ![Areas, seed 1](../assets/img/fate-128/areas-seed-1.jpg) | ![Areas, seed 2](../assets/img/fate-128/areas-seed-2.jpg) | ![Areas, seed 3](../assets/img/fate-128/areas-seed-3.jpg) |

Make them again with:

```text
cargo run -p fate-game --example area_map -- map <seed> <out.png>
cargo run -p fate-game --example area_map -- chart 20 <out.svg>
```

## Aggro, leash and patrols

```mermaid
stateDiagram-v2
    Dormant --> Alert: a target within the area's aggro radius
    Alert --> Chase
    Chase --> Return: lost, 120 m behind, or past the leash
    Return --> Dormant: home (ground distance under 2 m)
    Return --> Alert: sees a target again, unless pulled back by the leash and not yet halfway home
    Dormant --> Return: patrol leg: home moves to the next point, walked at 4 m/s
```

A patrol's home moves round its loop: every leg, each resting drone's home
moves to the next point plus its own offset, and it walks there at the
patrol pace. A chase or a leash return runs at full speed.

## Tests

| Scene or test | What it checks |
| --- | --- |
| `world_areas` unit tests | placement is a pure function of the seed; spacing, safe ring, dry ground, tiers and counts hold over 20 seeds; difficulty rises with distance |
| `test.world.areas` | areas from seed on a 2.6 km synthetic square; a pickup drives through at 60 km/h; nests, patrols and the hot zone fill and chase, under the 24-drone cap |
| `test.world.leash` | a T1 pack chases a pickup at 40 km/h (slower than a Skitter) and turns back at its 200 m leash |
| `test.world.patrol` | a patrol walks at least three points of its loop past a parked pickup outside its aggro radius |
| `test.world.caches` | caches placed from seed; the parked pickup empties a T1 crate (its `salvage.crate.t1` roll lands in the inventory), the looted set records it, and a player world built again with that set spawns it emptied |
| `world_areas` landmark tests | landmarks get their nest or patrol by the seed, every point on the navmesh, farther out in a higher tier with more drones; nothing for an unknown species, inside the safe ring, beside another area, in water or on a cliff |
| `world_caches` unit tests | every cache table exists for every tier it appears in; placement is a pure function of the seed with unique ids and spacing; containers on props are placed from the seed (an unknown species or one inside the safe ring gets none, the crashed airliner always gets its luggage) without moving any other cache; the looted record round-trips through the save for player worlds only; with a fake clock a cache stays empty at 24 h − 1 ms and refills at 24 h, never without a store clock and never in an activity map |
| `a_crate_empties_and_a_player_world_refills_it_24_hours_later` | a fake store clock: the crate is recorded at its emptied time; loaded 23 h later it is still empty, 24 h later full; in the running world it refills once 24 h pass |
| `an_activity_map_starts_every_run_full_and_never_refills` | an emptied crate stays empty for the run after a week on the store clock, and the next run starts full |
