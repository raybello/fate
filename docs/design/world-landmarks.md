# World landmarks

FATE-128. Landmarks are hand-authored set pieces that tell the story of a
fallen world: a crashed airliner, a half-collapsed apartment block, and
(in later slices) collapsed overpasses, toppled towers, vehicle graveyards
and a derailed train. The world generator places them from the seed, so
every open world has every landmark, the same on the server and every
client.

They use the open world's existing systems and add no new machinery to the
simulation:

- each part of a landmark is a foliage species of kind `Prop`
  (`data/foliage.ron`), placed with the roadside props
  ([World: foliage and props](../architecture/world.md#foliage-and-props-fate-128)),
  so it collides, streams by foliage cell, draws its `fate-tools mesh-opt`
  LODs out to the preset's `prop_distance_m`, and is dug away like a rock;
- big landmarks are split into parts (the airliner into nose, cabin, tail,
  wing and two scorch trenches) so each part streams and LODs on its own;
- their loot is the world's loot caches (`fate_game::world_caches`), each
  landmark with its own store table;
- their lighting moments are the client's ambient life
  (`crates/client-web/src/ambient_view.rs`), so no replay changes with them.

## Where they spawn

`fate_world::landmarks::place` runs last in `roadside::build`, so no
roadside prop's draws move with it. For each landmark it draws up to
`tries` sites from its own stream (seed, kind, index), uniform over the
ring between `min_from_spawn_m` and `max_from_spawn_m` around the town,
and keeps the first site where:

| Rule | Parameter | Value |
| --- | --- | --- |
| distance from the town (the spawn) | `min_from_spawn_m` to `max_from_spawn_m` | 420 to 2,400 m |
| distance from the settlement, beyond the disc | `min_from_settlement_m` | 260 m |
| distance from a point of interest (outposts), beyond the disc | `poi_gap_m` | 90 m |
| every test point of the disc (a grid every `sample_m`) off every road's asphalt and shoulder by | `road_gap_m` | 6 m (grid 6 m) |
| distance from the mission route (town, road, settlement pad), beyond the disc | `route_gap_m` | 30 m |
| the disc is dry and above the sea | | |
| the ground rises at most `max_relief_m` across the disc | per kind | 5 m (airliner), 3 m (block) |
| gap to every other landmark, beyond both discs | `min_gap_m` | 300 m |

The site's yaw is drawn too, and the landmark's parts are laid out in its
frame: a part at $(u, v)$ stands at

$$
(x, z) = (c_x + u\cos\psi + v\sin\psi,\; c_z - u\sin\psi + v\cos\psi)
$$

turned by $\psi + \text{yaw\_deg}$ and sunk `sink_m` into the ground.
**Worked example:** the airliner's nose at $(17, -1)$ in a frame turned
$\psi = 90°$ at $c = (-288.5, 632.8)$ stands at $(-288.5 - 1, 632.8 - 17)
= (-289.5, 615.8)$. Every prop also keeps the roadside rule that no
collider reaches a road's asphalt or shoulder (`no_prop_collider_reaches_a_road`).
Trees and rocks keep off `clear_m` around the centre.

![Seed 26 from above: roads dark grey, the town ring at the centre, the settlement's square to the north; the airliner's ring orange, the apartment blocks' magenta](../assets/img/fate-128/landmarks/map-seed-26.jpg)

Seed 26 (`cargo run --release -p fate-world --example landmark_map -- 26 map.png 6400 1280`):

| Landmark | Centre (x, z) | From the town |
| --- | --- | --- |
| Crashed airliner | (−288.5, 632.8) | 695 m |
| Half-collapsed apartment block | (−588.8, 1425.9) | 1,543 m |
| Half-collapsed apartment block | (1255.6, 899.9) | 1,545 m |

## The landmarks

All numbers are in `data/landmarks.ron`, where every value is tunable.

### Crashed airliner

One per world, a disc of 34 m. A narrow-body airliner came down along its
frame's +x and broke apart: two scorch trenches mark where it slid in, the
tail came to rest first, the cabin section skewed across the trench, and
the nose ploughed on furthest. A wing with its engine was torn off to one
side. Nine rows of seats and eleven piles of luggage are strewn around it.

| Part | Species | At (u, v) | Turn | Sunk | Collider (half extents) |
| --- | --- | --- | --- | --- | --- |
| scorch trench | `lm_scorch_trench` | (−34, 0.5) | 0° | 0.15 m | none |
| scorch trench | `lm_scorch_trench` | (−6, 1.5) | 4° | 0.15 m | none |
| tail | `lm_plane_tail` | (−18, −3) | 18° | 0.5 m | 6.0 × 1.9 × 1.9 m |
| cabin section | `lm_plane_mid` | (0, 4) | −24° | 0.6 m | 4.5 × 1.9 × 1.9 m |
| nose | `lm_plane_nose` | (17, −1) | 9° | 0.7 m | 5.5 × 2.0 × 1.9 m |
| wing | `lm_plane_wing` | (−3, −17) | 74° | 0.2 m | 7.5 × 1.0 × 2.2 m |
| seats × 9 | `lm_plane_seats` | within 24 m of (2, 0) | random | | 0.8 × 0.55 × 0.35 m |
| luggage × 11 | `lm_luggage` | within 28 m of (6, 2) | random | | 0.7 × 0.35 × 0.5 m |

- **Loot:** two salvage crates (`cache_crate`) at (4, 10) and (22, 6.5),
  rolling `salvage.landmark.airliner` (`data/loot/landmark_airliner.ron`:
  two picks of steel and wire, cabin plastics, glass and cloth, or an
  armour panel or tyre).
- **Lighting moment:** smoke still wisps from the nose and the wing's
  engine, and a broken light on the tail fin stutters at night.

### Half-collapsed apartment block

Two per world, a disc of 20 m. A four-storey concrete block whose corner
fell into a rubble heap, with a car crushed by the debris.

| Part | Species | At (u, v) | Turn | Sunk | Collider (half extents) |
| --- | --- | --- | --- | --- | --- |
| block | `lm_ruin_block` | (0, 0) | 0° | 0.3 m | 8.0 × 7.0 × 6.0 m |
| rubble heap | `lm_rubble_heap` | (10.5, 3) | 12° | 0.4 m | 5.0 × 1.4 × 4.0 m |
| crushed car | `wreck_roadside` | (−5, 11.5) | 160° | | 2.25 × 0.7 × 0.9 m |

- **Loot:** a salvage crate at (−3, 9), rolling `salvage.landmark.ruin`
  (`data/loot/landmark_ruin.ron`: two picks of glass, cloth, wire, steel
  and polymer, or a tyre or armour panel).
- **Lighting moment:** grit sifts off the broken floors, and a stairwell
  light by the door stutters at night.

## Lighting moments

The client plays each landmark's moments within `range_m` of the camera
(`moments` in `data/ambient.ron`), scaled by the preset's `ambient_density`
like the rest of the ambient life. They are particle bursts into the
renderer's pools, so they cost no draw calls of their own.

| Moment | When | Look | Parameters |
| --- | --- | --- | --- |
| `smoke` | always | dark soft wisps, 0.9 to 3.2 m, rising 1.1 m/s for 5 to 8 s | `smoke_rate_per_s` 7, `smoke`, `smoke_size_m`, `smoke_life_s`, `smoke_rise_mps` |
| `flicker` | night | a warm HDR glow (it blooms), lit in 45 % of 9 steps a second, by a hash of the step so every run stutters the same | `flicker_hz`, `flicker_on`, `flicker`, `flicker_size_m` |
| `dust` | always | pale grit falling from the moment's height | `dust_rate_per_s` 5, `dust` |

`range_m` is 260 m.

## Tests

- `crates/world/tests/landmarks.rs`: every open world (five seeds) has
  every landmark, each meeting every rule above; every part stands where its
  frame says; the layout is pure and only in open worlds.
- `crates/world/tests/roadside.rs`: no prop collider (landmark parts
  included) reaches a road.
