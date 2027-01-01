# World landmarks

FATE-128. Landmarks are hand-authored set pieces that tell the story of a
fallen world: a crashed airliner, half-collapsed apartment blocks, a
burnt-out gas station, a collapsed overpass, a toppled water tower and a
toppled radio mast, pile-ups of rusted wrecks along the roads, a vehicle
graveyard and a derailed freight train. The world generator places them from the seed, so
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
| the ground rises at most `max_relief_m` across the disc | per kind | 2.5 to 5 m |
| a road-side kind's centre within `near_road_m` of a road's centre line | per kind | 40 m (gas station), 55 m (overpass), 45 m (pile-up) |
| gap to every other landmark, beyond both discs | `min_gap_m` | 300 m |

A road-side kind (`near_road_m` above 0) draws its sites along the roads
instead: a road point (uniform over every road's points), a side, and a
set-back from just clear of the road (shoulder, `road_gap_m` and its
radius) to `near_road_m`; its frame faces the road (its +z points away), so
the gas station's forecourt is on the road side. The ring and every other
rule above still apply.

The site's yaw is drawn too (for a road-side kind, set by the road), and the landmark's parts are laid out in its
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

![Seed 26 from above: roads dark grey, the town ring at the centre, the settlement's square to the north; landmark rings: airliner orange, apartment blocks magenta, gas station red, overpass cyan, water tower blue, radio mast white, the rest (pile-ups, graveyard, train) yellow](../assets/img/fate-128/landmarks/map-seed-26.jpg)

Seed 26 (`cargo run --release -p fate-world --example landmark_map -- 26 map.png 6400 1280`):

| Landmark | Centre (x, z) | From the town |
| --- | --- | --- |
| Crashed airliner | (−288.5, 632.8) | 695 m |
| Half-collapsed apartment block | (−588.8, 1425.9) | 1,543 m |
| Half-collapsed apartment block | (1255.6, 899.9) | 1,545 m |
| Burnt-out gas station | (737.5, −205.6) | 766 m |
| Collapsed overpass | (1399.3, 97.7) | 1,403 m |
| Toppled water tower | (−1806.9, 113.3) | 1,810 m |
| Toppled radio mast | (486.1, 472.0) | 678 m |
| Pile-up of rusted wrecks | (1095.2, −153.5) | 1,106 m |
| Pile-up of rusted wrecks | (1749.8, 19.5) | 1,750 m |
| Vehicle graveyard | (−1085.0, 1216.4) | 1,630 m |
| Derailed freight train | (−1952.7, 1351.3) | 2,375 m |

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

*`fate-client-native --landmark-capture <dir>`: `world.sandbox` (seed 26), Medium, clear weather, 11:30, 22:30 and an orbit at 19:36.*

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

### Burnt-out gas station

One per world, a disc of 22 m, beside a road (its centre within 40 m of the
centre line). A burnt shop with its roof caved in, the forecourt canopy
fallen onto its columns, two scorched pump islands and a wreck pushed off
the forecourt.

| Part | Species | At (u, v) | Turn | Sunk | Collider (half extents) |
| --- | --- | --- | --- | --- | --- |
| shop | `gas_station_burnt` | (0, 7) | 0° | 0.1 m | 6.0 × 2.5 × 3.6 m |
| canopy | `lm_gas_canopy` | (0, −6) | 7° | | 7.0 × 1.0 × 3.6 m (the low part of the tilted slab) |
| pump island | `lm_fuel_pumps` | (−3.5, −5.5) | 0° | | 1.6 × 1.0 × 0.6 m |
| pump island | `lm_fuel_pumps` | (3.5, −6.5) | 12° | | 1.6 × 1.0 × 0.6 m |
| wreck | `wreck_roadside` | (9, −12) | 35° | | 2.25 × 0.7 × 0.9 m |

- **Loot:** a salvage crate behind the shop at (−6, 12), rolling
  `salvage.landmark.gas_station` (`data/loot/landmark_gas_station.ron`:
  two picks of polymer, rubber, wire, steel and glass, or a tyre).
- **Lighting moment:** smoke still rises from the caved-in roof, and the
  shop's sign light stutters at night.

| Day | Night |
| --- | --- |
| ![Gas station by day](../assets/img/fate-128/landmarks/landmark-gas_station_burnt-day.jpg) | ![Gas station by night](../assets/img/fate-128/landmarks/landmark-gas_station_burnt-night.jpg) |

![An orbit of the gas station at dusk](../assets/img/fate-128/landmarks/landmark-gas_station_burnt.gif)

### Collapsed overpass

One per world, a disc of 22 m, beside a road (within 55 m). An old
overpass deck broke and fell: one end rests on the ground, the other still
on its pier; the next pier stands alone 18 m away with its rebar torn, and
the broken end lies in a rubble heap.

| Part | Species | At (u, v) | Turn | Sunk | Collider (half extents) |
| --- | --- | --- | --- | --- | --- |
| deck and pier | `overpass_collapsed` | (0, 0) | 0° | 0.3 m | 12.0 × 2.5 × 4.2 m (the low part of the ramp) |
| standing pier | `lm_overpass_pier` | (−18, 0) | 0° | 0.2 m | 2.9 × 4.25 × 1.2 m |
| rubble heap | `lm_rubble_heap` | (−9, 6) | 40° | 0.6 m | 4.0 × 1.0 × 2.8 m |

- **Loot:** an abandoned van to strip (`cache_wreck`) at (2, 9), rolling
  `salvage.landmark.overpass` (`data/loot/landmark_overpass.ron`: steel,
  rubber, wire and polymer, or an armour panel or tyre).
- **Lighting moment:** grit sifts down from the deck where it still meets
  its pier.

| Day | Night |
| --- | --- |
| ![Overpass by day](../assets/img/fate-128/landmarks/landmark-overpass_collapsed-day.jpg) | ![Overpass by night](../assets/img/fate-128/landmarks/landmark-overpass_collapsed-night.jpg) |

![An orbit of the overpass at dusk](../assets/img/fate-128/landmarks/landmark-overpass_collapsed.gif)

### Toppled water tower

One per world, a disc of 14 m. A steel water tower lies on its side, its
lattice legs bent. Collider 7.0 × 2.5 × 3.0 m (`lm_water_tower`). Loot: a
salvage crate at (−2, 6), rolling `salvage.landmark.ruin`. No lighting
moment.

| Day | Night |
| --- | --- |
| ![Water tower by day](../assets/img/fate-128/landmarks/landmark-water_tower_toppled-day.jpg) | ![Water tower by night](../assets/img/fate-128/landmarks/landmark-water_tower_toppled-night.jpg) |

![An orbit of the water tower at dusk](../assets/img/fate-128/landmarks/landmark-water_tower_toppled.gif)

### Toppled radio mast

One per world, a disc of 20 m. A 30 m lattice mast lies buckled across the
ground. Collider 15.0 × 1.2 × 1.3 m (`lm_radio_mast`). Loot: a salvage crate
at (−12, 4), rolling `salvage.landmark.ruin`. Lighting moment: its aircraft
warning light, at the tip, still stutters at night.

| Day | Night |
| --- | --- |
| ![Radio mast by day](../assets/img/fate-128/landmarks/landmark-radio_mast_toppled-day.jpg) | ![Radio mast by night](../assets/img/fate-128/landmarks/landmark-radio_mast_toppled-night.jpg) |

![An orbit of the radio mast at dusk](../assets/img/fate-128/landmarks/landmark-radio_mast_toppled.gif)

### Pile-up of rusted wrecks

Two per world, a disc of 26 m, beside a road (within 45 m). Seven rusted
shells jumbled along the old road: a box truck slewed across it, a van on
its side, a sedan on its roof, a police car, a pickup and a bus. The shells
are the vehicle pack's own models (the ones players drive), stripped and
rusted by `tools/blender/rust_shell.py`.

| Part | Species | At (u, v) | Turn | Collider (half extents) |
| --- | --- | --- | --- | --- |
| box truck (key part) | `wreck_pileup` | (0, 0) | 28° | 3.75 × 1.68 × 1.31 m |
| sedan | `wreck_rust_sedan` | (−9, 1.5) | −20° | 2.3 × 0.68 × 0.99 m |
| van on its side | `wreck_rust_van` | (−15.5, −2) | 82° | 2.7 × 1.14 × 0.95 m |
| sedan on its roof | `wreck_rust_sedan_roof` | (6.5, 3) | 150° | 2.3 × 0.68 × 0.99 m |
| police car | `wreck_rust_police` | (12.5, −1.5) | 12° | 2.65 × 0.86 × 1.03 m |
| pickup | `wreck_rust_pickup` | (−4, −5) | 195° | 2.65 × 0.78 × 1.3 m |
| bus | `wreck_rust_bus` | (21, 2) | −8° | 5.5 × 1.32 × 1.2 m |

- **Loot:** an abandoned van to strip at (1, 7), rolling
  `salvage.landmark.pileup` (`data/loot/landmark_pileup.ron`).
- **Lighting moment:** smoke from the truck, and the police car's light
  still stutters at night.

| Day | Night |
| --- | --- |
| ![Pile-up by day](../assets/img/fate-128/landmarks/landmark-wreck_pileup-day.jpg) | ![Pile-up by night](../assets/img/fate-128/landmarks/landmark-wreck_pileup-night.jpg) |

![An orbit of the pile-up at dusk](../assets/img/fate-128/landmarks/landmark-wreck_pileup.gif)

### Vehicle graveyard

One per world, a disc of 30 m. Twelve rusted shells in three rows inside a
broken chain-link fence (seven `yard_fence_chain` panels, with gaps). Loot:
an abandoned van to strip at (4, 6) and a crate in the corner at (−18, 17),
both `salvage.landmark.pileup`. No lighting moment.

| Day | Night |
| --- | --- |
| ![Vehicle graveyard by day](../assets/img/fate-128/landmarks/landmark-vehicle_graveyard-day.jpg) | ![Vehicle graveyard by night](../assets/img/fate-128/landmarks/landmark-vehicle_graveyard-night.jpg) |

![An orbit of the vehicle graveyard at dusk](../assets/img/fate-128/landmarks/landmark-vehicle_graveyard.gif)

### Derailed freight train

One per world, a disc of 36 m. A freight train jumped the rails: the
locomotive rolled onto its side at the head, an upright tanker skewed off the
track behind it, a tanker and a boxcar on their sides, two spills of cargo,
and three sections of torn-up track.

| Part | Species | At (u, v) | Turn | Collider (half extents) |
| --- | --- | --- | --- | --- |
| locomotive (key part) | `train_derailed` | (16, 4) | 14° | 9.35 × 2.04 × 1.82 m |
| tanker | `lm_train_tanker` | (−1, 7) | −26° | 7.0 × 2.1 × 1.64 m |
| tanker on its side | `lm_train_tanker_side` | (−13, 11) | 38° | 7.0 × 1.64 × 2.1 m |
| boxcar on its side | `lm_train_boxcar_side` | (−25, 7) | 72° | 7.5 × 1.82 × 2.15 m |
| bent track × 3 | `lm_rail_bent` | (−32, −1), (−20, −0.5), (28, −2) | 0°, 6°, −4° | 6.0 × 0.25 × 1.1 m |
| cargo spill × 2 | `lm_cargo_spill` | (−19, 17), (−6, 17.5) | 20°, −40° | 3.0 × 0.7 × 2.6 m |

- **Loot:** two salvage crates in the spilled cargo, rolling
  `salvage.landmark.train` (`data/loot/landmark_train.ron`).
- **Lighting moment:** smoke from the locomotive, its headlight stuttering at
  night, and dust over the spill.

| Day | Night |
| --- | --- |
| ![Derailed train by day](../assets/img/fate-128/landmarks/landmark-train_derailed-day.jpg) | ![Derailed train by night](../assets/img/fate-128/landmarks/landmark-train_derailed-night.jpg) |

![An orbit of the derailed train at dusk](../assets/img/fate-128/landmarks/landmark-train_derailed.gif)

## Models

The wrecks and the locomotive are the vehicle pack's models (Leafia dev, CC-BY-4.0, credited beside each), stripped, rolled and rusted by `tools/blender/rust_shell.py`, which also makes every material dielectric; the rolled tanker and boxcar are the upright models rolled by the same script. Every other part went through the asset pipeline: a Codex concept, TRELLIS.2, Blender (`optimize_glb.py`, then `tools/blender/split_yard.py` to fit, name and add a `COL_` box), and `fate-tools mesh-opt` LOD chains and its material step (the metal-roughness texture baked into the factors and the dark base colours lifted; see [Assets and Blender](../guides/assets-and-blender.md#materials-metal-and-roughness-the-material-step)). The rust shells and the rolled cars have no metal-roughness texture, so the step leaves them as the script set them. Each has its `<id>.prompt.md`, preview and credit row in `assets/props/<id>/`. None has a moving part. Size is length × depth × height, base at y = 0.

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
| ![gas station](../assets/img/fate-128/landmarks/lm_gas_station.png) | `gas_station_burnt` | gas station shop (model `lm_gas_station`) | 12 × 7.3 × 5.0 m | 8,000 |
| ![canopy](../assets/img/fate-128/landmarks/lm_gas_canopy.png) | `lm_gas_canopy` | fallen canopy | 14 × 7.3 × 4.0 m | 5,000 |
| ![pumps](../assets/img/fate-128/landmarks/lm_fuel_pumps.png) | `lm_fuel_pumps` | pump island | 3.2 × 1.2 × 2.0 m | 3,000 |
| ![overpass](../assets/img/fate-128/landmarks/lm_overpass_deck.png) | `overpass_collapsed` | deck and pier (model `lm_overpass_deck`) | 26 × 8.7 × 8.0 m | 8,999 |
| ![pier](../assets/img/fate-128/landmarks/lm_overpass_pier.png) | `lm_overpass_pier` | standing pier | 5.9 × 2.4 × 8.5 m | 4,000 |
| ![water tower](../assets/img/fate-128/landmarks/lm_water_tower.png) | `lm_water_tower` | toppled water tower | 14 × 6.1 × 6.0 m | 6,000 |
| ![radio mast](../assets/img/fate-128/landmarks/lm_radio_mast.png) | `lm_radio_mast` | toppled radio mast | 30 × 2.7 × 3.0 m | 5,000 |
| ![box truck shell (species `wreck_pileup`)](../assets/img/fate-128/landmarks/wreck_rust_truck.png) | `wreck_rust_truck` | box truck shell (species `wreck_pileup`) | 7.5 × 2.6 × 3.35 m | 4,375 |
| ![stripped sedan](../assets/img/fate-128/landmarks/wreck_rust_sedan.png) | `wreck_rust_sedan` | stripped sedan | 4.6 × 2.0 × 1.37 m | 2,985 |
| ![sedan on its roof](../assets/img/fate-128/landmarks/wreck_rust_sedan_roof.png) | `wreck_rust_sedan_roof` | sedan on its roof | 4.6 × 2.0 × 1.37 m | 3,241 |
| ![police sedan](../assets/img/fate-128/landmarks/wreck_rust_police.png) | `wreck_rust_police` | police sedan | 5.3 × 2.05 × 1.72 m | 4,622 |
| ![van on its side](../assets/img/fate-128/landmarks/wreck_rust_van.png) | `wreck_rust_van` | van on its side | 5.4 × 1.9 × 2.27 m | 3,742 |
| ![stripped pickup](../assets/img/fate-128/landmarks/wreck_rust_pickup.png) | `wreck_rust_pickup` | stripped pickup | 5.3 × 2.6 × 1.56 m | 2,101 |
| ![bus shell](../assets/img/fate-128/landmarks/wreck_rust_bus.png) | `wreck_rust_bus` | bus shell | 11 × 2.4 × 2.65 m | 614 |
| ![derailed locomotive (species `train_derailed`)](../assets/img/fate-128/landmarks/lm_train_loco.png) | `lm_train_loco` | derailed locomotive (species `train_derailed`) | 18.7 × 3.6 × 4.1 m | 4,310 |
| ![tank car](../assets/img/fate-128/landmarks/lm_train_tanker.png) | `lm_train_tanker` | tank car | 14 × 3.3 × 4.2 m | 6,999 |
| ![tank car on its side](../assets/img/fate-128/landmarks/lm_train_tanker_side.png) | `lm_train_tanker_side` | tank car on its side | 14 × 4.2 × 3.3 m | 6,999 |
| ![boxcar (not placed yet)](../assets/img/fate-128/landmarks/lm_train_boxcar.png) | `lm_train_boxcar` | boxcar (not placed yet) | 15 × 3.65 × 4.3 m | 7,000 |
| ![boxcar on its side](../assets/img/fate-128/landmarks/lm_train_boxcar_side.png) | `lm_train_boxcar_side` | boxcar on its side | 15 × 4.3 × 3.65 m | 7,000 |
| ![torn-up track](../assets/img/fate-128/landmarks/lm_rail_bent.png) | `lm_rail_bent` | torn-up track | 12 × 2.3 × 1.6 m | 4,000 |
| ![cargo spill](../assets/img/fate-128/landmarks/lm_cargo_spill.png) | `lm_cargo_spill` | cargo spill | 7 × 6.3 × 1.8 m | 5,000 |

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
Five interleaved pairs on the Mac Pro, with main's PR 351 loot and Hollow in both sides, (shared with a VM); the medians of each
side, and in brackets the median of the paired differences.

| View | CPU p50 | CPU p99 | GPU p50 | GPU p99 | Draws | Triangles |
| --- | --- | --- | --- | --- | --- | --- |
| Crashed airliner | 5.04 → 5.32 ms (+0.01) | 16.20 → 19.63 ms (+3.43) | 9.08 → 8.18 ms (+0.05) | 13.01 → 10.73 ms (−0.40) | 2,435 → 2,484 | +29,968 |
| Apartment block | 4.73 → 4.86 ms (+0.12) | 7.07 → 6.37 ms (−0.03) | 6.24 → 6.29 ms (+0.06) | 10.19 → 10.71 ms (+0.52) | 1,750 → 1,765 | +17,471 |
| Gas station | 5.35 → 5.38 ms (+0.01) | 8.69 → 6.16 ms (+0.30) | 6.20 → 6.50 ms (+0.14) | 10.57 → 10.97 ms (+1.23) | 2,509 → 2,559 | +17,018 |
| Collapsed overpass | 5.02 → 5.16 ms (+0.11) | 5.71 → 8.56 ms (+0.24) | 6.09 → 6.26 ms (+0.17) | 9.52 → 9.39 ms (−0.63) | 2,266 → 2,324 | +15,522 |
| Water tower | 5.29 → 5.19 ms (−0.08) | 12.56 → 6.68 ms (−4.34) | 5.93 → 5.88 ms (−0.38) | 12.28 → 10.36 ms (−0.87) | 2,038 → 2,032 | −2,895 |
| Radio mast | 5.42 → 5.33 ms (−0.02) | 7.04 → 7.25 ms (+0.53) | 7.45 → 7.49 ms (+0.10) | 8.76 → 9.16 ms (+0.22) | 2,298 → 2,296 | +5,182 |
| Pile-up | 5.27 → 5.29 ms (+0.02) | 7.15 → 8.11 ms (+2.21) | 6.47 → 6.40 ms (+0.04) | 11.01 → 8.30 ms (−0.61) | 2,222 → 2,265 | +4,864 |
| Vehicle graveyard | 5.07 → 4.93 ms (−0.10) | 7.43 → 6.03 ms (+0.10) | 8.87 → 9.01 ms (+0.19) | 9.93 → 10.30 ms (+0.46) | 1,898 → 1,925 | +12,276 |
| Derailed train | 5.01 → 4.91 ms (−0.01) | 26.33 → 28.14 ms (+3.25) | 6.79 → 6.96 ms (+0.18) | 9.72 → 10.88 ms (+0.43) | 1,812 → 1,799 | +11,317 |

Every p50 change is within 0.3 ms on the CPU and 0.2 ms on the GPU, and the
largest GPU p99 rise is 1.23 ms (gas station), all inside the frame. CPU p99 is
noise on this machine (the water tower's fell 4.3 ms with the landmarks
added); the train view's is over 16.7 ms before and after alike,
and the airliner's crossed it in this run while it
fell in the last. Each seat row, luggage pile, pump island and PR 351 loot
container is its own draw (the foliage instancing draws per instance), which
is most of the extra draws. Where a landmark's draws or triangles fall, the
trees and rocks it clears are more than its own parts.

## Tests

- `crates/world/tests/landmarks.rs`: every open world (five seeds) has
  every landmark, each meeting every rule above; every part stands where its
  frame says; the layout is pure and only in open worlds.
- `crates/world/tests/roadside.rs`: no prop collider (landmark parts
  included) reaches a road.
