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

Each landmark has one key part whose species id is the landmark's own name
(`airliner_crashed`, the cabin section; `building_demolished`, the block).
World loot places its containers by prop species id (`caches.props` in
`data/world_areas.ron`), so its spots attach to these parts without code.
Later landmarks keep the agreed names: `gas_station_burnt`,
`overpass_collapsed`, `train_derailed` and `wreck_pileup`.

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

| Day | Night |
| --- | --- |
| ![The crashed airliner by day, smoke rising from the nose and the wing](../assets/img/fate-128/landmarks/landmark-airliner_crashed-day.jpg) | ![The crashed airliner by night](../assets/img/fate-128/landmarks/landmark-airliner_crashed-night.jpg) |

![An orbit of the airliner at dusk](../assets/img/fate-128/landmarks/landmark-airliner_crashed.gif)

*`fate-client-native --landmark-capture <dir>`: `world.sandbox` (seed 26), Medium, 11:30, 22:30 and an orbit at 19:36.*

| Part | Species | At (u, v) | Turn | Sunk | Collider (half extents) |
| --- | --- | --- | --- | --- | --- |
| scorch trench | `lm_scorch_trench` | (−34, 0.5) | 0° | 0.15 m | none |
| scorch trench | `lm_scorch_trench` | (−6, 1.5) | 4° | 0.15 m | none |
| tail | `lm_plane_tail` | (−18, −3) | 18° | 0.5 m | 6.0 × 1.9 × 1.9 m (fuselage, not the fin) |
| cabin section | `airliner_crashed` | (0, 4) | −24° | 0.6 m | 4.5 × 2.0 × 1.95 m |
| nose | `lm_plane_nose` | (17, −1) | 9° | 0.7 m | 5.5 × 2.1 × 1.98 m |
| wing | `lm_plane_wing` | (−3, −17) | 74° | 0.2 m | 7.5 × 1.3 × 2.1 m |
| seats × 9 | `lm_plane_seats` | within 24 m of (2, 0) | random | | 0.8 × 0.55 × 0.35 m |
| luggage × 11 | `lm_luggage` | within 28 m of (6, 2) | random | | 0.75 × 0.45 × 0.75 m |

- **Loot:** two salvage crates (`cache_crate`) at (4, 10) and (22, 6.5),
  rolling `salvage.landmark.airliner` (`data/loot/landmark_airliner.ron`:
  two picks of steel and wire, cabin plastics, glass and cloth, or an
  armour panel or tyre).
- **Lighting moment:** smoke still wisps from the nose and the wing's
  engine, and a broken light on the tail fin stutters at night.

### Half-collapsed apartment block

Two per world, a disc of 20 m. A four-storey concrete block whose corner
fell into a rubble heap, with a car crushed by the debris.

| Day | Night |
| --- | --- |
| ![The apartment block by day](../assets/img/fate-128/landmarks/landmark-building_demolished-day.jpg) | ![The apartment block by night](../assets/img/fate-128/landmarks/landmark-building_demolished-night.jpg) |

![An orbit of the apartment block at dusk](../assets/img/fate-128/landmarks/landmark-building_demolished.gif)

| Part | Species | At (u, v) | Turn | Sunk | Collider (half extents) |
| --- | --- | --- | --- | --- | --- |
| block | `building_demolished` | (0, 0) | 0° | 0.3 m | 6.0 × 7.0 × 5.6 m (the solid core) |
| rubble heap | `lm_rubble_heap` | (10.5, 3) | 12° | 0.4 m | 4.0 × 1.0 × 2.8 m (the solid core) |
| crushed car | `wreck_roadside` | (−5, 11.5) | 160° | | 2.25 × 0.7 × 0.9 m |

- **Loot:** a salvage crate at (−3, 9), rolling `salvage.landmark.ruin`
  (`data/loot/landmark_ruin.ron`: two picks of glass, cloth, wire, steel
  and polymer, or a tyre or armour panel).
- **Lighting moment:** grit sifts off the broken floors, and a stairwell
  light by the door stutters at night.

## Models

Every part went through the asset pipeline: a Codex concept, TRELLIS.2, Blender (`optimize_glb.py`, then `tools/blender/split_yard.py` to fit, name and add a `COL_` box), and `fate-tools mesh-opt` LOD chains. Each has its `<id>.prompt.md`, preview and credit row in `assets/props/<id>/`. None has a moving part. Size is length × depth × height, base at y = 0.

| Preview | Species | What | Size | Triangles (LOD 0) |
| --- | --- | --- | --- | --- |
| ![nose and cockpit](../assets/img/fate-128/landmarks/lm_plane_nose.png) | `lm_plane_nose` | nose and cockpit | 11 × 4.0 × 4.2 m | 6,000 |
| ![cabin section](../assets/img/fate-128/landmarks/lm_plane_mid.png) | `airliner_crashed` | cabin section (model `lm_plane_mid`) | 9 × 3.9 × 4.0 m | 5,000 |
| ![tail and fin](../assets/img/fate-128/landmarks/lm_plane_tail.png) | `lm_plane_tail` | tail and fin | 12 × 7.8 × 7.0 m | 6,000 |
| ![wing and engine](../assets/img/fate-128/landmarks/lm_plane_wing.png) | `lm_plane_wing` | wing and engine | 15 × 4.3 × 2.6 m | 4,999 |
| ![seat row](../assets/img/fate-128/landmarks/lm_plane_seats.png) | `lm_plane_seats` | seat row | 1.6 × 0.7 × 1.1 m | 2,500 |
| ![luggage pile](../assets/img/fate-128/landmarks/lm_luggage.png) | `lm_luggage` | luggage pile | 1.5 × 1.6 × 0.9 m | 2,499 |
| ![scorch trench (no collider)](../assets/img/fate-128/landmarks/lm_scorch_trench.png) | `lm_scorch_trench` | scorch trench (no collider) | 30 × 7 × 0.6 m | 1,999 |
| ![apartment block](../assets/img/fate-128/landmarks/lm_ruin_block.png) | `building_demolished` | apartment block (model `lm_ruin_block`) | 14 × 13.3 × 14 m | 10,000 |
| ![rubble heap](../assets/img/fate-128/landmarks/lm_rubble_heap.png) | `lm_rubble_heap` | rubble heap | 10 × 7.1 × 2.6 m | 4,000 |

## Lighting moments

The client plays each landmark's moments within `range_m` of the camera
(`moments` in `data/ambient.ron`), scaled by the preset's `ambient_density`
like the rest of the ambient life. They are particle bursts into the
renderer's pools, so they cost no draw calls of their own.

| Moment | When | Look | Parameters |
| --- | --- | --- | --- |
| `smoke` | always | dark soft wisps, 0.9 to 3.2 m, rising 1.1 m/s for 5 to 8 s | `smoke_rate_per_s` 7, `smoke`, `smoke_size_m`, `smoke_life_s`, `smoke_rise_mps` |
| `flicker` | night | a warm HDR glow (it blooms), lit in 45 % of 9 steps a second, by a hash of the step so every run stutters the same | `flicker_hz` 9, `flicker_on` 0.45, `flicker` (4.0, 2.7, 1.3), `flicker_size_m` 0.9 |
| `dust` | always | pale grit falling from the moment's height | `dust_rate_per_s` 5, `dust` |

`range_m` is 260 m.

## Frame time

At each landmark's capture view (`--landmark-capture`, `world.sandbox`, Medium,
1280 × 720, 11:30), 300 frames: this branch against the same build with every
landmark's parts and moments taken out (the same sites, so the same view).
Five interleaved pairs on the Mac Pro (shared with a VM); medians of each side
and the median of the paired differences.

| View | CPU p50 before → after (Δ) | GPU p50 before → after (Δ) | GPU p99 before → after (Δ) | Draws | Triangles |
| --- | --- | --- | --- | --- | --- |
| Crashed airliner | 6.87 → 6.75 ms (+0.17) | 7.33 → 7.59 ms (+0.24) | 11.42 → 13.07 ms (+0.52) | 2,424 → 2,446 | +33,800 |
| Apartment block | 5.92 → 6.22 ms (+0.30) | 6.54 → 6.59 ms (+0.12) | 13.74 → 14.10 ms (+0.36) | 1,748 → 1,751 | +17,400 |

The CPU p99 swings from 15 to 39 ms between runs of the same build on this
machine (load from the VM), so it is not compared; its paired median moved
+1.2 ms (airliner) and +0.04 ms (block). The GPU stays well inside the
16.7 ms frame on both views. Each seat row and luggage pile is its own draw
(the foliage instancing draws per instance), which is the airliner's 22 extra
draws.

## Tests

- `crates/world/tests/landmarks.rs`: every open world (five seeds) has
  every landmark, each meeting every rule above; every part stands where its
  frame says; the layout is pure and only in open worlds.
- `crates/world/tests/roadside.rs`: no prop collider (landmark parts
  included) reaches a road.
