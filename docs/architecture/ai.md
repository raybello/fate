# AI: the Hollow

`fate_game::ai` (FATE-50) runs the Hollow drones. The design and the numbers
are in [Enemies](../design/enemies.md). This page covers how the code works.

| Module | What it holds |
| --- | --- |
| `ai` | `HollowFile` (`data/enemies/hollow.ron`), the `Drone` component, `HollowBrain`, the resources and messages, `spawn_drone`, `spawn_group` and the tick system |
| `ai::nav` | `NavGrid` (tiles of ground cells) and `FlowField` (Dijkstra distances) |
| `ai::swarm` | Skitters on the [navmesh](navigation.md#the-hollow-on-the-navmesh), with `nav.navmesh` on (the default) |
| `ai::steer` | Seek, the intercept (`lead`), the acceleration limit and Wasp velocity obstacles |
| `ai::spawn` | The spawn rules, as pure functions: `plan_nest`, `point_allowed`, `room`, `refilled`, `roll_nest` |
| `ai::anim` | How the models' moving parts move (rotor spin, arm bank, leg gait), for the clients: `part_rotation`, `facing`, `node_poses` |

## One tick

`ai::install` adds one system, `hollow_tick`, in the `HollowStep` set, after
the physics step and the vehicle damage systems. In order, it:

1. collects the targets: every vehicle with a `DriverInput`, with its pose,
   velocity, attached mass and attached part bodies;
2. applies `HollowHits` (weapons and abilities: damage, disable, alert);
3. runs senses and brains, in drone-id order. Nest-mates of a drone that
   alerted this tick are alerted after the loop;
4. streams navmesh tiles around the chased players (with `nav.navmesh` off,
   builds or reuses a flow field for every vehicle a Skitter chases);
5. moves each drone: picks a goal, steers, limits acceleration, snaps to
   the ground or the hover height, and sets its kinematic body's next pose;
6. resolves attacks (a `DroneAttack` message) and rams;
7. applies damage. A drone at 0 HP loses its body and its entity, writes
   `HollowKilled`, counts in `HollowLedger` and updates its nest;
8. updates the active count and the nests (wake, sleep, refill). A nest's
   drones spawn through a deferred command at the end of the tick.

A nest may carry an `AreaTuning` (FATE-128, `fate_game::world_areas`, see
[World enemy areas](../design/world-areas.md)): its own drone count,
respawn time and hit-point multiplier, an aggro radius that replaces
`sight_m` for its drones, a leash (a drone farther than it from home stops
chasing), and a patrol loop that moves its resting drones' homes every leg
(step 8), walked at the patrol pace. A nest without one behaves exactly as
before.

```mermaid
flowchart LR
    P[physics step] --> V[vehicle damage] --> H[hollow_tick]
    H -->|DroneAttack| D[vehicle damage, PR 90]
    H -->|HollowKilled| W[wave hook, FATE-52]
    H -->|HollowLedger| C[solo claim]
    X[weapons, abilities] -->|HollowHits| H
    N[gunfire, perks] -->|HollowNoise| H
    Cam[client cameras] -->|PlayerViews| H
```

## Bodies and contact

Each drone has a kinematic body with a ball sensor. The sensor's group is
`SENSOR`, and it pairs only with `PROJECTILE`. The drone's `pos` is the
source of truth, and the body follows it through `set_body_state`, so the
physics state hash (and the golden replays) cover every drone. Tyre rays
and other queries skip sensors.

"Is this drone touching that vehicle?" is one ray from the drone toward the
vehicle's frame, against the `VEHICLE` group, as long as the drone's reach.
A ray that starts inside the hull hits at 0. It counts only if the body it
hits is one of that vehicle's attached parts. A ball shape-cast against all
of a pickup's parts cost about 12 µs. The ray is about ten times cheaper,
and it took the 24-drone tick from 0.34 ms to 0.13 ms. The ray is skipped
when it cannot meet the box around any part (`PhysicsWorld::body_bounds`).
The ray is level, at the frame's height: from a Skitter's own height it
would pass under the body, through the ground clearance.

## Nav grid and flow fields

Skitters walk the [navmesh](navigation.md) now. This is what they walk with
`nav.navmesh` off. Wasps still read ground heights from it.

The grid has square cells of `cell_m` (2 m), grouped into tiles of 16 × 16
cells (32 m, one terrain chunk). `NavGrid::ensure` builds missing tiles
around a point. Each cell gets one ray down against `TERRAIN`, which gives
its height, and it is walkable when the ground's normal has an up component
of at least `min_normal_y` (cos 40°). Two neighbours connect when both are
walkable and the step between them is at most `max_step_m`. A wall's top is
walkable, but nothing can step up to it. `NavGrid::invalidate(min, max)`
drops the tiles under an edit.

**Terrain changes (FATE-133).** Tiles are built from rays against the
terrain colliders, so they follow the colliders, not the voxels. Every tick,
`terrain_pre` records the LOD 0 chunks whose collider swapped
(`Terrain::swapped`). Then `nav_dirty`, the first Hollow system after the
physics step, drops the nav tiles over each of them, and every flow field
whose window crosses one. A dig, a crater or a fallen bridge is therefore
walked as it is from the next field build on, and a tile is never built
from a collider that is about to change. `tests/nav_dirty.rs` blasts a 40 MJ
crater beside a nav tile and a flow field. Both are dropped two ticks
later, and the rebuilt tile reads the crater floor, more than a metre down.

```mermaid
flowchart LR
  E["dig, crater, island drop"] --> C["collider swap<br/>(terrain_pre, PreStep)"]
  C --> S["Terrain::swapped"]
  S --> N["nav_dirty (PostStep::Hollow)<br/>drop tiles + crossing flow fields"]
  N --> H["hollow_tick<br/>ensure() rebuilds tiles from the new colliders"]
```

A `FlowField` holds the distances to the target's cell over a square window
of ±`reach_m`. It runs Dijkstra with integer costs (10 per straight step, 14
per diagonal), and a diagonal is allowed only when both straight steps
beside it are open. The window's cells are copied into a dense array first,
so the search does no map lookups. Ties break on the cell index, so the
field is the same on every machine. A Skitter whose straight path is
blocked steps toward its lowest-distance neighbour, at full speed. A field
is rebuilt when its target changes cell, at most every `rebuild_s`.

## Steering

- **Intercept** (`steer::lead`): the meeting point from the quadratic in
  [Enemies](../design/enemies.md#where-a-drone-aims).
- **Seek and acceleration**: horizontal velocity toward the goal, slowing
  inside 2 m. It changes by at most `accel_mps2 × dt` per tick.
- **Velocity obstacles** (Wasps, `steer::avoid`): the candidates are the
  preferred velocity, then 16 headings (a table of exact constants, with no
  trigonometry) at full and half speed. Each candidate's cost is its
  distance from the preferred velocity, plus a penalty that grows as the
  first contact with a neighbour gets closer, within `horizon_s`. Drones
  that already overlap count as hitting now unless the candidate moves them
  apart, so a stack of Wasps spreads out.

## Drawing the models

Each kind names its glb and its moving parts in `hollow.ron` (FATE-50 part
2). The client (`Demo::draw_drones`) swaps a drone's debug ball for the glb's
nodes once the file is loaded (it streams on the web), then every frame sets
each node's pose from `ai::anim::node_poses`:

$$
P(n) = P(\text{parent}) \cdot R(\text{parent})^{-1} \cdot R(n) \cdot Q(n),
$$

where $R$ is a node's rest pose from the glb, $Q$ its turn about its own
origin (the hinge), and the drawn heading turns the whole model. The heading
(`Drone::facing`) and the ground covered (`Drone::gait_m`) live on the
component and turn and advance with the velocity; the kinematic body itself
never turns, so the physics state hash and the golden replays do not see
any of it. Only the clients call `ai::anim`, so it may use `sin` and `cos`.

Skitters also push apart where they crowd (`steer::separate`): each other
drone within the two radii plus `separation_m` adds a push away from it of up
to `push_mps`, so a pack spreads around its target.

## Determinism

Drones update in spawn-id order. All their randomness comes from
`fate_core::rng` streams: a nest uses `stream(seed ^ generation, AI)`, and
a wave uses `stream(seed, AI)`. The maths is arithmetic, `sqrt` and
`floor`, which give the same result on every platform. The golden replay
`test_hollow_nest` checks it on CI, and `tests/hollow.rs` runs the nest
fight twice and compares every recorded value.

## Seams with other work

| Seam | Owner | State |
| --- | --- | --- |
| `DroneAttack → HitEvent`, with armour mitigation | `ai::drone_hits_vehicles` | Live: the part is chosen by `ai::struck_part` (a segment from the drone through the frame, resolved by `weapons::pick_hit`), less `WeaponsConfig::mitigation` of its armour |
| Rounds → drones (`weapons::Hitbox`, `weapons::TargetHit`) | `weapons::fly_projectiles`, `ai::take_target_hits` | Live: each drone carries a `Hitbox` cube kept on it by `ai::sync_hitboxes`; a round that meets one before any vehicle part or terrain writes a `TargetHit`, which becomes a `DroneHit` credited to the shooter |
| `WaveSpawner` → `spawn_group`, `HollowKilled` | World worker, FATE-52 PR 4 | FATE-50 part 3 |
| EMP: `DroneHit::disable_ticks`, `vehicle::EngineStall` | FATE-51 part 2 | Both read; nothing casts the EMP yet |
| Noise: `HollowNoise` | Weapons, perks | Read; nothing writes it yet |

## Budgets

`cargo run --release -p fate-game --example hollow_bench` measures both
budgets in the CI `perf` job. It writes `hollow.json`, and `fate-tools
perf-check --hollow-json` checks it against `perf-budgets.toml`.

| Metric | Budget | Measured (Apple M-series, release) |
| --- | --- | --- |
| `sim.hollow24_tick_ms`: the mean step-time cost of 24 drones chasing a pickup (`bench.hollow24`, against the same drive with the drones removed) | 0.5 ms | 0.15 ms |
| `sim.nav_tile_ms`: one nav tile (a terrain chunk) built, median | 2 ms | 0.015 ms |

The bench turns rams off, so all 24 drones stay alive and chasing for the
whole run.
