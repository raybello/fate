# World dressing

FATE-128. The open world should look like a world gone to ruin and still be
good to look at. Dressing covers two things:

- the **look**: colour grade, sky, fog and haze by biome and time of day;
- the **stray items** along the roads: tyres, drums, wrecks of everyday
  things, abandoned camps.

The big landmarks (crashed plane, ruins, overpass, wreck yards), the foliage
variants and the post-processing passes (bloom, volumetric light, chromatic
aberration, depth of field) are other workers' parts. The look owns the
grade, fog and sky **parameters**. The post-processing stack owns the passes
that use them.

## The look

`data/world_look.ron` (`fate_world::look`, applied by
`crates/client-web/src/look_view.rs`) multiplies the shared lighting cycle
(`CONFIG` in `render/src/day_night.rs` over the presets in `data/lighting.ron`). **Only open
worlds take it**: mission scenes, captures and visual baselines keep their
look. It runs on the client only, so it changes no replay.

Each frame:

1. The cycle is sampled for the hour, as before.
2. **Time weights** $w_t$ for dawn, noon, dusk and night come from the
   sun's direction $\mathbf s$ (towards the sun, +X east):

    $$
    \begin{aligned}
    n &= \operatorname{smoothstep}(0.02, -0.2, s_y) \\
    d &= \operatorname{smoothstep}(0.22, 0.6, s_y)\,(1 - n) \\
    l &= 1 - n - d, \qquad m = \operatorname{smoothstep}(-0.15, 0.15, s_x) \\
    w &= (l\,m,\; d,\; l\,(1-m),\; n)
    \end{aligned}
    $$

    So a low sun in the east is dawn and a low sun in the west is dusk. The
    four weights always sum to 1.
3. **Biome weights** $w_b$ come from the ground under the camera (weight 2)
   and at four points `blend_radius_m` (90 m) around it (weight 1 each),
   divided by 6. They follow the camera at `blend_per_s` (0.5 per second:
   $w \leftarrow w + (w^* - w)(1 - e^{-0.5\,\Delta t})$), so crossing into a
   mesa shifts the look over a few seconds, not in one frame.
4. Each lighting term is multiplied by the time's value blended by $w_t$,
   then by the biome's blended by $w_b$. At night the biome's part is weakened
   to `night_keep` (0.35): $k = 1 - w_{night}(1 - 0.35)$, and each biome
   multiplier $b$ becomes $1 + (b - 1)\,k$.

**Worked example:** noon over a mesa: fog $= 0.85 \times 1.35 = 1.15$ times
the preset's distance fog, and the dust rate is $2.2\times$. At midnight over
the same mesa the fog factor is $1.0 \times (1 + 0.35 \times 0.35) = 1.12$
and the grade's warm shift drops to about a third.

### Look presets (by time of day)

Multipliers on the cycle's values (linear RGB):

| Time | grade | zenith | horizon (fog colour) | sun | fog | height fog | exposure |
| --- | --- | --- | --- | --- | --- | --- | --- |
| dawn | 1.06, 0.98, 0.92 | 1.0, 0.95, 1.05 | 1.0, 0.95, 0.92 | 1.0, 0.95, 0.9 | 0.85 | 1.1 | 1.0 |
| noon | 1.03, 1.0, 0.95 | 0.95, 0.98, 1.0 | 1.06, 1.02, 0.95 | 1, 1, 1 | 0.85 | 0.9 | 1.0 |
| dusk | 1.05, 0.98, 0.92 | 1.05, 0.92, 1.0 | 1.02, 0.94, 0.9 | 1.05, 0.95, 0.85 | 0.85 | 1.0 | 1.0 |
| night | 0.92, 0.98, 1.08 | 1.0, 1.0, 1.1 | 0.95, 1.0, 1.1 | 1, 1, 1 | 1.0 | 1.0 | 1.05 |

### Look presets (by biome)

| Biome | grade | fog tint | fog (haze) | height fog | dust |
| --- | --- | --- | --- | --- | --- |
| plains | 0.98, 1.02, 0.96 | 0.98, 1.02, 1.0 | 0.8 | 0.8 | 0.7 |
| rocky hills | 0.97, 0.99, 1.03 | 0.97, 0.99, 1.04 | 0.9 | 1.0 | 1.0 |
| mesa (wasteland) | 1.08, 0.98, 0.86 | 1.12, 0.98, 0.82 | 1.35 | 0.8 | 2.2 |

The mesa is the wasteland: warmer and dustier, with more haze and more than
twice the ambient dust (`data/ambient.ron` dust, scaled by `dust`). The
plains are clearer and a little greener; the rocky hills a little cooler.

### Before and after

Each sheet: dawn, noon, dusk and night left to right; the top row without
the look, the bottom row with it. From `fate-client-native
--dressing-capture <dir>` (world.sandbox, seed 1, release build, 1280 × 720).

![Plains: before (top) and after (bottom), dawn to night](../assets/img/world/fate-128-look-plains.jpg)

![Rocky hills: before (top) and after (bottom), dawn to night](../assets/img/world/fate-128-look-hills.jpg)

![Mesa: before (top) and after (bottom), dawn to night](../assets/img/world/fate-128-look-mesa.jpg)

The mesa with the look, full size:

| | |
| --- | --- |
| ![Mesa at dawn](../assets/img/world/fate-128-look-mesa-dawn.jpg) | ![Mesa at noon](../assets/img/world/fate-128-look-mesa-noon.jpg) |
| ![Mesa at dusk](../assets/img/world/fate-128-look-mesa-dusk.jpg) | ![Mesa at night](../assets/img/world/fate-128-look-mesa-night.jpg) |

### Cost

The look changes only uniforms already sent each frame, plus five generator
column samples per frame for the biome. No pass, texture or draw is added.
The capture writes the mean frame time of each pair over the same 60 frames
(native, release, headless, including the readback) to
`dressing-frames.txt`. Before and after stay within noise of each other.

## Stray items

`data/roadside.ron` `strays` (`fate_world::roadside::strays` and `camps`) places them along every road of an open world, from the seed, after every other roadside prop (on their own random streams, so those props keep their places). They are foliage species (`data/foliage.ron`):

- kind **Litter**: small things, drawn half again as far as bushes (`LITTER_REACH` = 1.5 × the preset's `bush_distance_m`, never past the plants);
- kind **Prop**: the tall pole and billboard, drawn as far as the other roadside props.

They collide, stream and are dug away like rocks, and they are the same on the server, every client and every tier. A vehicle **stops on** the items with a box collider and **rolls over** the rest. Making them pushable (dynamic bodies) would be a simulation change that moves replays, so this PR leaves it for a follow-up that Tiny clears first.

### Catalogue

Every model: Codex concept → TRELLIS.2 → Blender (`optimize_glb.py`, `split_yard.py`) → `fate-tools mesh-opt` (3 LODs). Each has its prompt file, preview and credit file in `assets/props/<id>/`. Upright, base at y = 0.

| | Item | Kind | Size (m, L × D × H) | Triangles | Collider |
| --- | --- | --- | --- | --- | --- |
| ![stray_billboard](../assets/img/world/strays/stray_billboard.jpg){ width=110 } | `stray_billboard` | Prop | 8.0 × 2.19 × 8.0 | 6000 | `Box(half_m: (4.0, 4.0, 1.1), centre_m: 4.0)` |
| ![stray_car_door](../assets/img/world/strays/stray_car_door.jpg){ width=110 } | `stray_car_door` | Litter | 1.1 × 0.9 × 0.2 (lying flat) | 1500 | none (rolled over) |
| ![stray_cart](../assets/img/world/strays/stray_cart.jpg){ width=110 } | `stray_cart` | Litter | 1.0 × 0.81 × 1.0 | 3000 | none (rolled over) |
| ![stray_crates](../assets/img/world/strays/stray_crates.jpg){ width=110 } | `stray_crates` | Litter | 1.8 × 1.58 × 2.0 | 2499 | `Box(half_m: (0.9, 1.0, 0.79), centre_m: 1.0)` |
| ![stray_drum](../assets/img/world/strays/stray_drum.jpg){ width=110 } | `stray_drum` | Litter | 0.6 × 0.6 × 0.9 | 2000 | `Box(half_m: (0.3, 0.45, 0.3), centre_m: 0.45)` |
| ![stray_engine](../assets/img/world/strays/stray_engine.jpg){ width=110 } | `stray_engine` | Litter | 0.9 × 0.85 × 0.75 | 3000 | `Box(half_m: (0.45, 0.375, 0.43), centre_m: 0.375)` |
| ![stray_fence_broken](../assets/img/world/strays/stray_fence_broken.jpg){ width=110 } | `stray_fence_broken` | Litter | 3.0 × 0.64 × 1.3 | 2500 | none (rolled over) |
| ![stray_firepit](../assets/img/world/strays/stray_firepit.jpg){ width=110 } | `stray_firepit` | Litter | 1.4 × 1.3 × 0.9 | 3000 | none (rolled over) |
| ![stray_mattress](../assets/img/world/strays/stray_mattress.jpg){ width=110 } | `stray_mattress` | Litter | 1.9 × 0.98 × 0.25 | 1200 | none (rolled over) |
| ![stray_pole](../assets/img/world/strays/stray_pole.jpg){ width=110 } | `stray_pole` | Prop | 4.3 × 2.17 × 7.5 (leaning) | 1996 | `Trunk(radius_m: 0.18, height_m: 3.0)` |
| ![stray_rubble](../assets/img/world/strays/stray_rubble.jpg){ width=110 } | `stray_rubble` | Litter | 2.4 × 1.69 × 1.0 | 2999 | `Box(half_m: (1.1, 0.45, 0.8), centre_m: 0.45)` |
| ![stray_sign_fallen](../assets/img/world/strays/stray_sign_fallen.jpg){ width=110 } | `stray_sign_fallen` | Litter | 2.2 × 1.64 × 0.35 | 1500 | none (rolled over) |
| ![stray_tarp](../assets/img/world/strays/stray_tarp.jpg){ width=110 } | `stray_tarp` | Litter | 3.0 × 1.86 × 1.5 | 1999 | none (rolled over) |
| ![stray_tyres](../assets/img/world/strays/stray_tyres.jpg){ width=110 } | `stray_tyres` | Litter | 0.7 × 0.7 × 0.65 | 2500 | `Box(half_m: (0.35, 0.33, 0.35), centre_m: 0.33)` |

### Density by biome

Each item lies in groups along the road: `per_km` groups per kilometre, kept in a biome with that biome's weight (0 to 1), each group of `count_min` to `count_max` items within `spread_m` of its centre. Only dry ground under `max_slope`, off every road's asphalt and shoulder (a collider's whole footprint, the same test as the props) and off the ground other props stand on. Each placed item keeps trees and rocks 1 m away.

| Item | Groups per km | Plains | Hills | Mesa | Off the centre line (m) | Per group | Spread (m) | Max slope | Faces road |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `stray_tyres` | 3.0 | 1.0 | 0.8 | 0.8 | 7.0–18.0 | 1–3 | 3.0 | 0.5 | no |
| `stray_drum` | 2.5 | 1.0 | 0.8 | 0.9 | 7.0–20.0 | 1–4 | 3.5 | 0.5 | no |
| `stray_car_door` | 1.5 | 1.0 | 1.0 | 1.0 | 6.5–14.0 | 1–2 | 4.0 | 0.5 | no |
| `stray_rubble` | 1.2 | 0.8 | 1.0 | 1.0 | 7.0–16.0 | 1–3 | 3.0 | 0.6 | no |
| `stray_pole` | 1.0 | 1.0 | 1.0 | 0.7 | 11.0–14.0 | 1–1 | 0.0 | 0.4 | yes |
| `stray_fence_broken` | 0.8 | 1.0 | 0.5 | 0.3 | 9.0–14.0 | 1–2 | 4.0 | 0.4 | yes |
| `stray_crates` | 0.8 | 1.0 | 0.8 | 0.8 | 8.0–18.0 | 1–2 | 3.0 | 0.4 | no |
| `stray_engine` | 0.8 | 1.0 | 1.0 | 1.0 | 7.0–14.0 | 1–1 | 0.0 | 0.5 | no |
| `stray_mattress` | 0.7 | 1.0 | 0.6 | 0.8 | 8.0–20.0 | 1–1 | 0.0 | 0.4 | no |
| `stray_cart` | 0.6 | 1.0 | 0.5 | 0.6 | 7.0–16.0 | 1–1 | 0.0 | 0.4 | no |
| `stray_sign_fallen` | 0.6 | 1.0 | 1.0 | 1.0 | 6.5–9.0 | 1–1 | 0.0 | 0.5 | no |
| `stray_billboard` | 0.25 | 1.0 | 0.6 | 1.0 | 15.0–20.0 | 1–1 | 0.0 | 0.3 | yes |

**Camps:** 0.35 per km, 22–45 m off the road. Each is a `stray_firepit` with a `stray_tarp` shelter 3.5 m beyond it (away from the road, open side to the fire) and 2 to 4 of crates, mattress, drum and tyres around it. No trees or rocks within 9 m, on slopes under 0.3.

**Worked example:** seed 26 has 13.1 km of road. Tyres: 3.0 × 13.1 = 39.3 groups expected, so 39, plus one more with probability 0.3. Each group is kept with its biome's weight (1.0 in plains, 0.8 elsewhere) and holds 1 to 3 tyre stacks. The layout gives 46 stacks. Over the whole world: 213 stray items including 3 camps, about 16 per km.

### Before and after

Each sheet: dawn, noon, dusk and night left to right; the top row without
the stray items, the bottom row with them (the look on in both). From
`fate-client-native --dressing-capture <dir> --dressing-strays`
(world.sandbox, seed 1, release build, 1280 × 720).

![Plains roadside: before (top) and after (bottom)](../assets/img/world/fate-128-strays-plains.jpg)

![Rocky hills roadside: before (top) and after (bottom)](../assets/img/world/fate-128-strays-hills.jpg)

![Mesa roadside: before (top) and after (bottom)](../assets/img/world/fate-128-strays-mesa.jpg)

![A camp: before (top) and after (bottom)](../assets/img/world/fate-128-strays-camp.jpg)

Litter is drawn only to 1.5 × the bush distance (75, 135 and 210 m on Low, Medium and High). Each model is 1,200 to 3,000 triangles, plus 6,000 for the billboard, with three LODs. Frame times are in the PR.

## Rocks and ground cover

Scattered by the foliage rules (`data/foliage.ron`, `fate_world::foliage::scatter_cell`) with four species fields this slice adds:

| Field | Meaning |
| --- | --- |
| `min_slope` | gentlest ground it stands on (rise over run); cliffs only on steep slopes |
| `face_downhill` | turned so its face (+Z) looks downhill (±17°), not any way |
| `sink_m` | its base sinks this far below the ground (× scale), so a model on a slope meets the ground on its downhill side |
| `satellites` | `count_min`–`count_max` of another species within `radius_m` (× the parent's scale) of a point `downhill_m` downhill of it. Each satellite keeps its own species' ground rules and stays in its parent's cell. Satellites draw from a stream of their own per parent, so they shift no other species' draws. |

Small rocks and scree are kind `Bush`: no collider, drawn as near as bushes and thinned by the preset like them.

| | Species | Kind | Where | per ha | Slope | Collider | Satellites |
| --- | --- | --- | --- | --- | --- | --- | --- |
| ![rock_cliff_a](../assets/img/world/strays/rock_cliff_a.jpg){ width=110 } | `rock_cliff_a` (8 × 2.2 × 6 m) | Rock | mesa, rocky hills | 1.5 | 0.85–4.0, faces downhill, sunk 1.2 m | box | 1–3 `rock_scree` 4 m downhill, within 3 m |
| ![rock_scree](../assets/img/world/strays/rock_scree.jpg){ width=110 } | `rock_scree` (3.2 × 2.3 × 0.6 m) | Bush | at cliff feet | 0 | ≤ 1.4 | none | |
| ![tree_stump](../assets/img/world/strays/tree_stump.jpg){ width=110 } | `tree_stump` (1.6 × 1.8 × 0.9 m) | Rock | plains, rocky hills, in woods (forest 0.6) | 2.0 | ≤ 0.6 | trunk 0.45 m | |
| ![tree_fallen](../assets/img/world/strays/tree_fallen.jpg){ width=110 } | `tree_fallen` (7 × 3.3 × 2.2 m) | Rock | all biomes (forest 0.4) | 0.8 | ≤ 0.4, sunk 0.15 m | box over the trunk | |

Boulder clusters: the existing rocks gather small rocks (`rock_small_*`, models from the earlier small-rock set):

| Parent | Satellites |
| --- | --- |
| `rock_boulder` | 2–4 `rock_small_granite_a` within 2.5 m |
| `rock_mossy` | 1–3 `rock_small_mossy_a` within 2 m |
| `rock_slab` | 2–4 `rock_small_sandstone_a` within 3.5 m |
| `rock_granite_pile` | 1–3 `rock_small_granite_b` within 2.5 m |

Dead trees (`tree_dead`) go from 1.2 to 2.0 per hectare, mixed with the living variants.

**Worked example:** a cliff candidate on ground with gradient $(s_x, s_z) = (0.9, -0.4)$ has slope $\sqrt{0.81 + 0.16} = 0.98 \ge 0.85$, so it stays. Downhill is $(-0.9, 0.4)/0.98 = (-0.92, 0.41)$, and its yaw is $\operatorname{atan2}(-0.92, 0.41) = -66°$, give or take 17°. At scale 1.1 its base sinks $1.2 \times 1.1 = 1.32$ m, and its scree lands within $3 \times 1.1 = 3.3$ m of a point $4 \times 1.1 = 4.4$ m downhill.

### Before and after

The top row is without the new ground cover, the bottom row with it; dawn, noon, dusk and night. From `fate-client-native --dressing-capture <dir> --dressing-cover`.

![A cliff face on a mesa slope](../assets/img/world/fate-128-cover-cliff.jpg)

![A boulder with its small rocks](../assets/img/world/fate-128-cover-boulders.jpg)

![A stump in the woods](../assets/img/world/fate-128-cover-stump.jpg)

![A fallen tree](../assets/img/world/fate-128-cover-fallen.jpg)
