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

## What is next

- **Bloom**: a dozen passes at 1080p, worth one merged downsample.
- **Brawl**: its 0.43 M shadow triangles are now more than the sandbox's; the small-caster cull
  and the far cascade cache may be worth checking on the yard.
