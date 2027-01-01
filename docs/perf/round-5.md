# Round 5: the open world at noon

FATE-128's noon perf item. `world.sandbox` at noon took 16.3 ms of GPU time on the M1, with 270 of
1,770 frames over 16.7 ms. The world is about to get denser (landmarks, scatter, stray items,
weather, wind, post-processing), so the target leaves room: **sandbox at noon and at night under
14 ms GPU p99 on the M1**, the web build still at 60 fps, and no golden replay changed.

Measured with [the profiler](index.md) (`fate-client-native --features perf --perf-capture`):
Metal off screen at 1920 × 1080, Medium, three runs of each binary alternated on the same M1 Mac
mini. "Before" is `main` after PR 341 (`0ded659`), built with this round's perf capture so it
plays the same scenes; "after" is this branch. GPU time is the frame's first pass start to last
pass end, from timestamp queries.

## Result

| Scene | GPU p50 | GPU p90 | GPU p99 | Max | Over 16.7 ms (of 5,400) | Triangles | Shadow triangles | Draws |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| sandbox noon, before | 10.79 ms | 13.66 ms | 15.43 ms | 23.5 ms | 36 | 1.81 M | 2.31 M | 2,121 |
| **sandbox noon, after** | **8.24 ms** | **10.70 ms** | **13.20 ms** | 18.9 ms | 12 | 1.74 M | 0.21 M | 1,207 |
| sandbox night, before | 8.45 ms | 10.06 ms | 11.96 ms | 16.2 ms | 0 | 1.81 M | 0 | 1,064 |
| **sandbox night, after** | **7.39 ms** | **9.27 ms** | **10.72 ms** | 12.1 ms | 0 | 1.74 M | 0 | 1,071 |
| brawl, before | 5.44 ms | 6.11 ms | 7.44 ms | 13.3 ms | 0 | 0.11 M | 0.24 M | 559 |
| **brawl, after** | **4.31 ms** | **5.29 ms** | **6.66 ms** | 29.4 ms | 2 | 0.11 M | 0.13 M | 323 |

The GPU time is read back every second frame, so each slow reading counts twice. The machine was
also running CI (load average 6 to 7). The frames over 16.7 ms after this change are single
isolated readings, not a pattern: brawl's 29.4 ms frame came in one of the three runs, at frame
1,485. On a quiet machine (load under 2), sandbox noon after was p50 8.4 to 8.6 ms and p99 13.1 to
13.6 ms, with none over 16.7 ms.

**Web** (WebGPU, headless Chromium on the same Mac, `scripts/perf-web.mjs`, 30 s per scene), after:

| Scene | Interval p50 | Interval p99 | Frames over 33 ms |
| --- | --- | --- | --- |
| sandbox | 16.7 ms | 16.7 ms | 3, all in the first 5 frames (loading) |
| night | 16.7 ms | 16.7 ms | 5, all in the first 21 frames |
| brawl | 16.7 ms | 16.7 ms | 4, all in the first 25 frames |

## Where the time went

GPU time per pass, sandbox at noon, median of 5,400 frames. Each pass is timed from its start to
its end. On the M1's tile renderer the passes overlap, so the spans add up to more than the frame.
Bloom is a dozen small passes; its span covers their overlap with the scene.

| Pass | Before | After |
| --- | --- | --- |
| shadows | 4.04 ms | 0.75 ms |
| scene | 7.60 ms | 6.32 ms |
| bloom (span) | 50.2 ms | 38.4 ms |
| tonemap | 5.84 ms | 4.63 ms |
| present | 6.05 ms | 4.89 ms |
| **frame** | **10.79 ms** | **8.24 ms** |

Because the spans overlap, the profile that set the work list came from switching one thing off
at a time on the `main` binary (GPU p50, sandbox noon, under load):

| Switched off | GPU p50 | Saves |
| --- | --- | --- |
| nothing | 11.4 ms | |
| terrain (drawing and shadows) | 4.9 ms | 6.5 ms |
| sun shadows | 8.7 ms | 2.7 ms |
| terrain in the shadow passes only | 10.8 ms | 0.6 ms |
| foliage | 11.0 ms | 0.5 ms |
| grass, roadside props or ambient life | 11.4 ms | none measurable |
| terrain shading only (flat colour, quiet machine) | 8.1 ms (from 9.4) | 1.3 ms |

Terrain is most of the frame. Its 1.6 M triangles (LOD 0 chunks, 0.5 m cells, out to 256 m) are
about 90 % of the view's, and its shading samples a texture array up to 18 times per fragment.
The sun shadows are next: the far cascade holds about 2 M of the 2.3 M shadow triangles.

## What changed

1. **Cutouts work again.** PR 300 (FATE-158) put the see-through mark in the instance's albedo
   alpha and dropped a cutout's negative threshold, so leaves, impostor cards and fences drew as
   solid quads. `instance_alpha` keeps the threshold (`crates/render/src/lib.rs`, with a test).
   The visual references predate PR 300, so this moves frames back towards them.
2. **The far shadow cascade**: half the map's side, reused for up to 4 frames while the view and
   sun hold, and small casters only in the first cascade
   ([render architecture](../architecture/render.md#shadows)). Shadows 4.0 → 0.75 ms on a
   reused frame. A refresh frame still costs about 3.8 ms of shadows. That is now the p99, once
   every fourth frame.
3. **Shadow lookups**: four bilinear compares instead of nine point taps.
4. **Terrain shading**: planes under 2 % and materials with no share are not sampled, the
   derivatives are shared, and the blend narrows to one material past 128 m
   ([render architecture](../architecture/render.md#terrain)).
5. **Front to back.** Terrain chunks, and the instances inside each batch, are drawn nearest
   first, so the depth test rejects hidden pixels before shading (early-Z on the web's desktop
   GPUs; on Apple's hidden-surface removal it matters for alpha-tested leaves).
6. **Grass**: a tuft shrunk under 3 px on screen in its fade is skipped. Grass measured no
   cost here (40 m on Medium), so this is headroom for High's 75 m and for denser scatter.
7. **Far trees as impostor cards** (below).

### Far trees as impostor cards

PR 310 baked an atlas for every tree: 8 views around the trunk, 512 px each, unlit base colour
with alpha. Past the preset's `impostor_m` (Low 60 m, Medium 150 m, High 220 m, the shadow
distances), a tree draws as one card instead of its model. The card is a quad facing the camera,
showing the view nearest to the direction it is seen from. Across the switch (`structure_fade`,
10 % of the distance), the model dithers out and the card dithers in, on the complementary
screen-door pixels of PR 341's LOD switch, so nothing pops. A card casts no shadow (`params.z`
below 0); at the shadow distance the model's shadow has faded out already.

`crates/client-web/src/impostor_view.rs` loads the atlas on the job pool and uploads it from
the mip level with 128 px per view (a 150 m tree covers fewer pixels). The full bake would take
about 10 MB of GPU memory per species. Two fixes make far cards match the models:

- **The crown keeps its coverage.** A box-filtered mip averages needles and twigs under the 0.45
  cutoff, and a far card lost most of its crown. Each level's alpha is scaled until as many texels
  pass as in the full-size atlas (`keep_coverage`).
- **Clear texels take the leaves' colour** (`fill_clear`), so the filter does not blend in the
  bake's white background.

The card's colour is the bake's times 0.12 (`SHADE`). The bake is unlit, and a card is one
plane, while a crown shades most of itself (its own shadow, leaves facing away). The factor was
matched by eye against the models at noon.

![Far trees as models](../assets/img/fate-128-noon/far-trees-models.jpg)
![The same trees as impostor cards past 150 m](../assets/img/fate-128-noon/far-trees-impostors.jpg)
![World sandbox at night with impostor cards](../assets/img/fate-128-noon/sandbox-night-impostors.jpg)

The pak streams each tree's `<id>.impostor.ron` and colour atlas beside its model (the normal
atlas is not drawn). Sandbox draws about 70 k fewer triangles at noon. The win grows with the
number of far trees: it is small at the sandbox's start and large in the woods.

## 5b: the far refresh over two frames, and coarser far terrain

After 5a, two things set the p99: the far cascade's refresh frame (3.8 to 4.3 ms of shadows, one
frame in four) and the LOD 0 terrain out to 256 m (most of the 1.74 M triangles).

- **The far cascade refreshes over two frames** (`cascades::far_step`, unit-tested). The shadow
  array has a spare layer. While one far map is sampled, the next is drawn into the other layer,
  even casters on one frame and odd ones (over them) on the next, and then the layers swap
  (`Globals::shadow_layers`, a light buffer of its own for the map being drawn). A view or sun
  that outruns the map still gets a whole map at once.
- **Terrain past 128 m draws a coarser level** (`terrain_coarse_m` in `data/graphics.ron`). The
  mesh job adds one more index list over the same vertices (`mesh_queue::coarse_level`,
  unit-tested). The vertices in each cell of twice the voxel size that carry the same material
  pair collapse to the first of them. Vertices within a voxel of the chunk's faces stay put, so
  every edge where chunks meet is kept and nothing cracks. On full chunks this keeps about 40 % of
  the indices. The level is drawn in the view and in the shadow passes. The simulation's chunks,
  residency and colliders are unchanged, so the goldens are too.

Sandbox, M1, Metal, 1080p Medium, two runs of each alternated (load average about 2):

| Scene | GPU p50 | GPU p90 | GPU p99 | Max | Triangles | Worst shadow pass |
| --- | --- | --- | --- | --- | --- | --- |
| noon, 5a | 8.43 ms | 10.58 ms | 12.72 ms | 48.7 ms | 1.74 M | 4.3 ms |
| **noon, 5b** | **7.96 ms** | **9.61 ms** | **11.32 ms** | 12.6 ms | 1.35 M | 2.4 ms |
| night, 5a | 7.44 ms | 9.12 ms | 10.67 ms | 14.8 ms | 1.74 M | (no sun) |
| **night, 5b** | **7.05 ms** | **8.57 ms** | **9.71 ms** | 11.2 ms | 1.35 M | (no sun) |

The same frame (tick 901) differs from 5a in 0.1 % of its pixels by more than 8 levels in 255,
mostly the overlay's GPU time. The draw count rises (1,207 to about 1,700), because coarse and
full chunks no longer share batches and the far cascade can draw while it is reused.

## Re-measured on main, with landmarks and stray items

`main` at `d8cb165`, with the landmarks (PR 352), 5b (PR 358) and the stray items (PR 350). M1,
Metal, 1080p Medium, three runs (5,400 frames per scene), load average about 2:

| Scene | GPU p50 | GPU p90 | GPU p99 | Max | Over 16.7 ms | Triangles | Shadow triangles | Draws |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| sandbox noon | 7.90 ms | 9.51 ms | 11.19 ms | 12.6 ms | 0 | 1.36 M | 0.26 M | 1,264 |
| sandbox night | 7.03 ms | 8.51 ms | 9.58 ms | 15.8 ms | 0 | 1.36 M | 0 | 1,074 |
| brawl | 8.44 ms | 10.50 ms | 11.88 ms | 14.6 ms | 0 | 0.72 M | 0.43 M | 906 |

Noon and night match 5b (11.32 and 9.71 ms p99) and stay under the 14 ms target: the landmarks
and the stray items add about 0.01 M triangles in the sandbox's view. Brawl is heavier than in the
first table (p50 4.31 to 8.44 ms, 0.11 M to 0.72 M triangles), but not because of the stray
items: `ca1eebb`, just before PR 350, measures the same (p50 8.43 ms, p99 12.03 ms, 0.72 M
triangles). That table was taken before the Brawl's yard and drops (PRs 329 and 355) were on the
branch. Brawl is still under 14 ms at p99.

**Web** on the same `main` (`scripts/perf-web.mjs`, WebGPU, 30 s per scene):

| Scene | Interval p50 | Interval p99 | CPU p95 | Frames over 33 ms |
| --- | --- | --- | --- | --- |
| sandbox | 16.7 ms | 16.7 ms | 7.8 ms | 5, all in the first 38 frames (loading) |
| night | 16.7 ms | 16.7 ms | 7.7 ms | 8, all in the first 46 frames |
| brawl | 16.7 ms | 16.7 ms | 7.0 ms | 4, all in the first 6 frames |

## 5c: the Brawl yard's shadow casters

The target was Brawl back under 11 ms GPU p99 with no visible shadow loss. The yard's own props
set its shadow triangles. There are about 38 containers at 3,600 to 11,200 triangles, and shell
stacks, fence sheets and the large pile carry 2,000 to 6,000 each at LOD 1 and 2. They cast at the
view's LOD into every cascade. The far cascade's refresh (290 k caster and 495 k terrain
triangles, half of it on two frames in four) set the shadow pass's p99.

Two changes, both in `data/graphics.ron`:

- **The far refresh takes four frames, not two** (`shadow_far_parts: 4`; `cascades::far_step`
  and `FarPart::Slice`, unit-tested). The next far map is drawn a quarter of its casters a frame
  over all four frames of `shadow_far_every`, so no frame draws more than a quarter. The map is
  sampled from the frame its last quarter lands, as before. In Brawl the view outran the map 11
  times in 1,800 frames, and each of those frames drew it whole.
- **Shadow casters draw the coarsest LOD level within one texel** (`shadow_lod_texels: 1.0`;
  `lod::shadow_level`, unit-tested). Each level's deviation from the full mesh is measured when
  the level is built. A shadow map cannot show a difference smaller than its texel, so a caster
  takes the coarsest level whose deviation, at the instance's scale, is at most one texel of its
  cascade. It is never finer than the view's level and never a structure's far version. The
  first two cascades' texels are 1.3 and 3.5 cm, so this mostly helps the far cascade.

Measured on `main` at `0945547`, after PR 360's rocks and post stack, against the same commit
with these changes. M1, Metal, 1080p Medium, three runs of each alternated (5,400 frames per
scene), load average about 2:

| Scene | GPU p50 | GPU p90 | GPU p99 | Max | Shadow triangles | Shadow pass p50 / p99 |
| --- | --- | --- | --- | --- | --- | --- |
| brawl, main | 8.75 ms | 10.70 ms | 11.97 ms | 15.5 ms | 0.43 M | 1.37 / 2.80 ms |
| **brawl, 5c** | 8.96 ms | **10.48 ms** | **11.82 ms** | 13.7 ms | 0.66 M | 1.71 / **2.02 ms** |
| sandbox noon, main | 8.18 ms | 9.73 ms | 11.53 ms | 13.2 ms | 0.26 M | 0.87 / 2.38 ms |
| **sandbox noon, 5c** | 8.17 ms | **9.66 ms** | **11.39 ms** | 12.6 ms | 0.49 M | 1.37 / **1.71 ms** |
| sandbox night, main | 7.30 ms | 8.82 ms | 10.36 ms | 18.1 ms | 0 | (no sun) |
| sandbox night, 5c | 7.29 ms | 8.90 ms | 10.30 ms | 43.4 ms | 0 | (no sun) |

The shadow pass's p99 falls by 0.7 to 0.8 ms. The frame's p99 falls by only about 0.15 ms
(0.3 ms on `d8cb165`, before PR 360), and Brawl's p50 rises 0.2 ms, because every frame now
draws a quarter. The median shadow triangle count rises for the same reason. Brawl stays above
11 ms.

**Why the casters cannot reach 11 ms.** Switching one thing off at a time on Brawl (`d8cb165`,
two runs each, p50 / p99):

| Switched off | GPU p50 | GPU p99 |
| --- | --- | --- |
| nothing | 8.6 ms | 12.0 to 12.2 ms |
| all sun shadows (no passes, no sampling) | 7.6 ms | 10.2 ms |
| every shadow draw (the passes clear, the scene samples) | 8.8 ms | 11.3 ms |
| the scene's shadow sampling (the passes draw) | 8.1 ms | 11.4 ms |
| the far cascade | 8.8 ms | 11.7 ms |
| casters in the shadow passes (terrain stays) | 8.7 ms | 11.5 ms |
| terrain in the shadow passes (casters stay) | 8.7 ms | 11.45 ms |
| bloom | 8.7 ms | 11.8 ms (11.9 alongside) |

Not drawing a single cascade at all moves the frame by 0.1 to 0.4 ms. The scene pass takes up
the time, because the M1 overlaps the passes and the frame is bound by the GPU's total work.
Dropping every shadow draw (casters and terrain) gains at most 0.8 ms at p99, short of the
1.0 ms needed, and even with no sun shadows at all Brawl's p99 is 10.2 ms. About half of the
shadows' whole cost is the scene's sampling, not the casters.
These made no measurable difference:
- one compare tap instead of four in the outer cascades;
- 16-bit shadow depth;
- skipping the lookup on faces turned from the sun;
- no fragment stage in the shadow pass.

Bloom is not the cost: switching it off moves p99 by about 0.1 ms.

No visible shadow loss. The same frames from `main` and 5c, tick 901 of the sandbox and 1,501
of Brawl: 0.02 to 0.16 % of the pixels differ by more than 8 levels in 255, against 0.01 to
0.03 % between two runs of `main`. The changed pixels are the leaf dapple of trees 30 to 60 m
away and a Brawl barrier's self-shadow speckle, which is there on `main` too (main on the left,
5c on the right, twice size):

![A tree shadow, main and 5c](../assets/img/fate-128-noon/shadow-lod-tree.jpg)
![A Brawl barrier's self-shadow, main and 5c](../assets/img/fate-128-noon/shadow-lod-barrier.jpg)
![Brawl at tick 1,501: the pixels that differ from main by more than 8 levels, in red](../assets/img/fate-128-noon/shadow-lod-diff-brawl.jpg)

## 5d: the yard's triangle budgets and LOD chains, and the terrain's shadow lookups

The target was Brawl at or under 11 ms GPU p99 on `main`, from the two levers 5c left: the yard
props' triangles, and the cost of sampling the shadow cascades in the terrain shader. Neither
gets there. The yard change ships; no terrain shader change does, because none measured.

### Where Brawl's triangles are

One frame in 300 of the Brawl capture, with every draw's mesh, level and count written out (a
diagnostic build, not committed):

| Frame | Triangles in view | Terrain | Yard props (at least) | The rest (vehicles, bots, drops, effects) |
| --- | --- | --- | --- | --- |
| 300 | 0.91 M | 0.56 M | 0.29 M | 0.05 M |
| 600 | 0.88 M | 0.55 M | 0.28 M | 0.05 M |
| 1,200 | 0.71 M | 0.38 M | 0.20 M | 0.12 M |
| 1,800 | 0.69 M | 0.38 M | 0.18 M | 0.13 M |

(The yard column sums the 40 largest draws only.) Terrain is more than half of the view. The
yard props draw mostly at their coarser levels: in frame 600, 38 containers drew 63 k triangles
at levels 2 and 3, and 2 of them drew 22 k at the full mesh.

### The yard props: budgets of their own and finer chains

Two changes in the [mesh optimisation flow](../specs/mesh-optimisation.md#the-brawl-yards-props):

- **A triangle budget per model** (`models` in `data/asset_budgets.ron`, `mesh-opt`): nine props
  get a budget under the prop class's 30,000. Over it, `mesh-opt` fits the full mesh with the
  LOD simplifier, which checks the distance to the imported surface, never farther than 12 mm (a
  pixel at 11 m), and fails when the budget cannot be reached within it. Each budget is what
  12 mm allows. The scrap piles' triangles are real shape: even at 45 mm the large pile keeps
  11,190 of its 14,000, and switching off the simplifier's texture and shading checks changes
  that by under 1 %. So their budgets take only about 100 triangles off each.
- **Levels of their own** (`own` in `data/model_lods.ron`): the class's three stops (2 cm at
  20 m, 5 cm at 50 m, 12 cm at 120 m), with one more between each and one at 200 m, each still a
  pixel at its distance. With three levels a container at 90 m drew its 50 m level (3,450
  triangles). It now draws its 80 m level (2,273). The crane and the three-high shell stack keep
  their imported full mesh: fitted, their 20 m level no longer halved them and was dropped.
  The gantry keeps the class's levels, because its added 35 m level ended no coarser than its
  50 m one.

| Model | Full, before → after | Levels before | Levels after | Mean triangles drawn, 5 to 320 m |
| --- | --- | --- | --- | --- |
| `yard_container` | 12,000 → 9,386 | 7,298 · 3,450 · 1,639 · 441 | 7,261 · 4,621 · 3,307 · 2,273 · 1,612 · 954 · 430 | 3,135 → 2,421 (−23 %) |
| `yard_shell_single` | 8,000 → 4,800 | 4,000 · 1,600 · 617 · 160 | 3,109 · 1,844 · 1,334 · 882 · 593 · 381 · 126 | 1,505 → 996 (−34 %) |
| `yard_shell_stack2` | 10,000 → 8,600 | 7,098 · 3,614 · 1,695 · 271 | 7,076 · 4,838 · 3,613 · 2,404 · 1,701 · 976 · 276 | 3,052 → 2,470 (−19 %) |
| `yard_shell_stack3` | 12,000 | 9,868 · 5,832 · 2,640 · 430 | 9,868 · 7,626 · 5,824 · 3,921 · 2,657 · 1,555 · 448 | 4,478 → 3,738 (−17 %) |
| `yard_pile_large` | 14,000 → 13,900 | 10,674 · 5,310 · 514 | 10,676 · 7,748 · 5,323 · 2,897 · 540 | 7,736 → 6,431 (−17 %) |
| `yard_pile_medium` | 9,997 → 9,900 | 7,840 · 4,506 · 580 | 7,844 · 6,196 · 4,517 · 2,796 · 613 | 6,026 → 5,153 (−14 %) |
| `yard_pile_small` | 6,000 → 5,699 | 3,438 · 1,455 | 4,285 · 3,442 · 2,293 · 1,464 · 700 | 2,579 → 2,029 (−21 %) |
| `yard_barrier` | 4,000 → 2,700 | 2,000 · 895 · 246 | 1,653 · 1,166 · 806 · 411 · 227 · 128 | 977 → 635 (−35 %) |
| `yard_fence_sheet` | 6,000 → 5,700 | 3,706 · 2,238 · 284 | 4,413 · 3,713 · 2,843 · 2,238 · 1,649 · 305 | 3,093 → 2,657 (−14 %) |
| `yard_crane` | 13,999 | 12,341 · 7,215 · 3,752 · 918 | 12,341 · 9,189 · 7,228 · 5,075 · 3,769 · 2,512 · 947 | 5,856 → 5,007 (−14 %) |
| `yard_gantry` | 7,495 → 7,300 | 5,023 · 2,943 · 760 | 5,016 · 2,943 · 767 | 4,124 → 4,023 (−2 %) |

The last column applies the renderer's switch rule (a level draws from its distance, and never
before its measured deviation covers under a pixel) at every metre from 5 to 320 m, on the
Medium preset at 1080 pixels. At no distance does a prop draw more than 2 % over what it drew
before. Every model keeps its nodes, pivots, moving parts (the container's doors, the crane's
cab, boom and magnet), `COL_` hulls, `ANCHOR_` empties, materials and textures byte for byte
(compared with the committed files), and the prompt and credit files are untouched. The sim
collides with the boxes in `data/yard/`, not with these meshes, so no golden can move.

### The terrain's shadow lookups

On the 5c binary, the terrain shader alone was given each of these. Brawl, M1, Metal, 1080p
Medium, three runs of each alternated (5,310 GPU readings each), load average about 2:

| Terrain shadow lookup | GPU p50 | GPU p90 | GPU p99 (runs) |
| --- | --- | --- | --- |
| as on `main` (four bilinear compares in every cascade) | 9.19 ms | 10.64 ms | 11.89 ms (11.98, 11.81, 12.00) |
| the same code, moved into a terrain copy | 9.07 ms | 10.62 ms | 12.20 ms (12.46, 11.91, 11.96) |
| one compare in the two outer cascades | 9.18 ms | 10.66 ms | 11.92 ms (11.83, 11.88, 11.84) |
| one compare in the far cascade only | 9.28 ms | 10.61 ms | 12.00 ms (12.17, 11.85, 11.90) |
| each cascade's light-space position from the vertex shader (no matrix or cascade search per pixel; one run) | 9.23 ms | 10.71 ms | 12.17 ms |
| the lookup first, before the texture samples (one run) | 8.78 ms | 10.71 ms | 12.12 ms |
| **no shadow lookup on terrain at all** (the bound) | 8.68 ms | 10.28 ms | 11.68 ms (11.70, 11.95, 11.28) |

Two runs of the same code differ by up to 0.3 ms at p99. Fewer taps, a cheaper cascade choice
and moving the work to the vertex shader all land inside that. Even taking the terrain's shadow
lookup out entirely gains 0.5 ms at p50 and 0.2 ms at p99, and Brawl stays over 11 ms. The cost
is not the taps, so no terrain shader change ships, and no shadow looks different.

### Where Brawl's p99 is

The slowest 1 % of readings have fewer triangles than the faster half (0.72 M against 0.83 M)
and a shorter scene pass. What grows is every pass together: bloom, volumetric, exposure, tonemap and
present all stretch by the same factor. Frames 1,640 to 1,800 of one run hold the same view and
the same 0.69 M triangles, and their GPU time moves between 7.6 and 14.0 ms from one reading to
the next. 30 of the 53 slowest readings fall in frames 1,700 to 1,800. That is the GPU's
clock or another process on this shared machine (it hosts CI and a VM), not the frame's work.
A p99 under 11 ms on it needs the median frame lower, and the median's largest share is the
terrain's 0.4 to 0.56 M triangles, which 5d does not touch.

### Result

`main` at `d125053` (after PR 363) against this branch, built with the same perf capture. M1,
Metal, 1080p Medium, three runs of each alternated (5,310 GPU readings each), load average 3.4
to 4 (CI was running):

| Scene | GPU p50 | GPU p90 | GPU p99 (runs) | Max | Over 16.7 ms | Triangles | Shadow triangles | Shadow pass p50 / p99 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| brawl, main | 8.51 ms | 10.51 ms | 12.15 ms (12.10, 12.06, 12.36) | 15.8 ms | 0 | 0.75 M | 0.69 M | 1.74 / 2.05 ms |
| **brawl, 5d** | 8.72 ms | 10.59 ms | **11.90 ms** (11.87, 11.86, 12.04) | 13.8 ms | 0 | **0.72 M** | **0.64 M** | 1.67 / 1.99 ms |

The yard draws 30 k fewer triangles in view and 50 k fewer in the shadow passes. Brawl's p99
falls by 0.25 ms, about the spread between runs, and the p50 moves the other way by as much.
**Brawl stays at 11.9 ms p99, over the 11 ms target**, and well inside the 16.7 ms frame.

**No visible change.** The same frame (tick 1,501 of Brawl, 1920 × 928) from one binary with
the old and the new yard models: 0.59 % of the pixels differ by more than 8 levels in 255. Two
runs of one binary with the same models give the same bytes. Two builds that differ only in
code, not models, differ in 8.4 % of the pixels, because the scene streams in on the wall clock
and the view at tick 1,501 sits about a pixel apart, so the diff is taken between models, not
between builds. The changed pixels are the barriers' self-shadow speckle (there on `main` too,
see 5c), the far shell stacks' edges and a few texels of the gantry's lattice (old models on
the left, new on the right, twice size):

![Brawl at tick 1,501 with the new yard models](../assets/img/fate-128-noon/yard-brawl-tick1501.jpg)
![The pixels that differ from the old models by more than 8 levels, in red](../assets/img/fate-128-noon/yard-diff-brawl.jpg)
![A barrier, old and new](../assets/img/fate-128-noon/yard-barrier.jpg)
![Shell stacks at about 90 m, old and new](../assets/img/fate-128-noon/yard-shells.jpg)
![The gantry's lattice, old and new](../assets/img/fate-128-noon/yard-gantry.jpg)

## What is next

- **Bloom**: a dozen passes at 1080p, worth one merged downsample (the post stack's lane).
- **Brawl's terrain**: 0.4 to 0.56 M of its 0.7 to 0.9 M triangles in view are terrain at LOD 0
  inside 128 m, on a yard that is nearly flat. A coarser level nearer in where the ground is
  flat is the lever left for Brawl's median.
- **A quiet machine for p99**: on this shared M1, same-view frames move by 6 ms from one reading
  to the next. A p99 target closer to the median than that needs a capture with the runner and
  the VM paused, as the Phase 2 gate did.
