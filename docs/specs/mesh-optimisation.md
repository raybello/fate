# Mesh optimisation

FATE-127 makes mesh optimisation a mandatory step of the asset import flow,
reimplementing the concepts of
[meshoptimizer](https://github.com/zeux/meshoptimizer) in Rust with no
library dependency (owner decision, 2026-12-27). The algorithms are in
`crates/meshopt` (`fate-meshopt`, part 1). The import step is
`fate-tools mesh-opt`, reviewed by `asset-check`, and every committed model
has been through it (part 2, [below](#the-import-flow)). Every model also
carries LOD chains, which the renderer switches by distance (part 3,
[below](#lod-chains)).

```mermaid
flowchart LR
  G[glb node, one primitive] --> R["remap: drop duplicate vertices"]
  R --> S["simplify: quadric collapses to the class budget"]
  S --> C["vcache: triangle order for the post-transform cache"]
  C --> O["overdraw: outward clusters first"]
  O --> F["vfetch: vertices in first-use order"]
  F --> Q["quantize: normals i8, UVs u16 (KHR_mesh_quantization)"]
  Q --> L["lod: three coarser index lists over the same vertices"]
  L --> W[glb node, same name, pivot and children]
```

The flow runs once per glTF node and never merges nodes, so every moving
part keeps its own mesh, pivot and children. `COL_*` hulls and `ANCHOR_*`
empties are copied as they are. Every step is deterministic (no hashing
with random state, no threads), so an import gives the same bytes on every
machine.

## Duplicate vertices (`remap`)

A remap table numbers vertices in first-use order, merging any two whose
attribute bytes are equal (−0 counts as +0) and dropping vertices no
triangle uses. Exporters often write a vertex per triangle corner;
merging them is what lets the cache below hit.

## Simplification (`simplify`)

Garland and Heckbert's quadric error metric, with meshoptimizer's vertex
classes. Each triangle with unit normal $\mathbf n$ through point
$\mathbf p$ adds its plane $\mathbf q = (\mathbf n, -\mathbf n\cdot\mathbf p)$
to the quadric of each of its corners, weighted by its area $A$:

$$
Q = \sum_t A_t\,\mathbf q_t\mathbf q_t^{\mathsf T}, \qquad
E(\mathbf x) = \frac{\tilde{\mathbf x}^{\mathsf T} Q\,\tilde{\mathbf x}}{\sum_t A_t},
\quad \tilde{\mathbf x} = (x, y, z, 1)
$$

so $E$ is the weighted mean squared distance from the planes. An open
(border) edge also adds a plane through it, perpendicular to its
triangle, with weight $10\,\lVert e\rVert^2$, so a border keeps its shape.
Moving vertex $u$ onto neighbour $v$ costs

$$
\text{cost}(u \to v) = \frac{E_u(\mathbf v)}{L^2} + \sum_k w_k\,(a_{u,k} - a_{v,k})^2
$$

where $L$ is the mesh's extent (its bounding box's largest side) and
$a_{\cdot,k}$ the attributes (normal, UV) with weights $w_k$. Collapses go
cheapest first, in passes, until the index count reaches the target or the
next cost passes the error limit squared. The result reuses the input
vertices. A collapse that would flip a triangle is skipped. The classes:

| Class | Where | May move |
| --- | --- | --- |
| Manifold | inside a surface, one set of attributes | onto any neighbour |
| Border | on an open edge | only along the border |
| Seam | on a UV split (two vertices share the position) | only along the seam, both sides together |
| Locked | corners, complex seams, every border with `lock_border` | never |

**Worked example.** A flat 16 × 16 grid (512 triangles) with an error
limit of 0.1 %: every interior collapse costs 0 (the planes are all
$y = 0$), and border vertices slide along their edges at no cost. Each
corner would leave the line of one of its edges. Moving a corner 1 m
inward costs that edge plane's weight 10 over a total weight of about 21,
so $E \approx 0.48\ \text{m}^2$. Relative to $L = 16$ m that is
$\sqrt{0.48}/16 \approx 4.3\,\%$, far over the limit. The grid falls to
under a tenth of its triangles with zero error, and its four corners and
its area (256 m²) stay exactly (`a_flat_grid_collapses_without_error_and_keeps_its_outline`).

## Vertex cache order (`vcache`)

Tom Forsyth's greedy order, which meshoptimizer's `optimizeVertexCache`
grew from. A simulated 16-entry LRU cache scores each vertex:

$$
s(v) = \underbrace{\begin{cases} 0.75 & p < 3 \\ \left(1 - \frac{p - 3}{13}\right)^{1.5} & 3 \le p < 16 \\ 0 & \text{not cached} \end{cases}}_{\text{cache position } p}
\; + \; 2\,n_v^{-1/2}
$$

where $n_v$ counts the triangles still to draw that use $v$. The next
triangle is the best-scoring one touching the cache, or the next one in
input order when none does. The metric is the **ACMR**, vertex shader runs
per triangle with a 16-entry FIFO cache: 3.0 is the worst, about 0.5 the
best a regular grid can do. **ATVR** divides the same runs by the
vertices used (1.0 is the best).

## Overdraw order (`overdraw`)

After the cache order, the triangles are cut into clusters: wherever the
cache order restarts (three misses in one triangle), and inside those,
wherever a cluster has paid back its cold start to within the threshold
(1.05: at most about 5 % more cache misses) of its own miss ratio. Clusters
are then drawn in descending order of

$$
k = (\mathbf c_i - \mathbf c) \cdot \hat{\mathbf n}_i
$$

with $\mathbf c_i$ the cluster's area-weighted centroid,
$\hat{\mathbf n}_i$ its mean normal and $\mathbf c$ the mesh's centroid:
surfaces facing outward from far out draw first and fill the depth buffer
before what they hide (Sander, Nehab and Barczak, 2007). The analyser
rasterises the mesh from the six axis directions, with back faces culled,
and reports fragments shaded per pixel covered (1.0 is the best).

## Vertex fetch order (`vfetch`)

Vertices are renumbered in the order the final triangle list first uses
them, so the GPU reads the vertex buffer mostly front to back. The
analyser counts 64-byte memory lines through a 16-line LRU and reports
bytes read over the bytes of the vertices used.

## Quantisation (`quantize`)

For glTF's `KHR_mesh_quantization`: normals as normalised signed bytes
(three components and a padding byte, as glTF's 4-byte alignment needs),
UVs as normalised unsigned shorts when they all lie in 0..1, and indices as
`u16` when every index fits. Decoding follows glTF:
$\max(b/127, -1)$ and $s/65535$. A vertex drops from 32 bytes
(`f32` position, normal and UV) to 20, a 37.5 % cut.

## Results on committed models

`crates/meshopt/tests/real_assets.rs` runs the whole flow (dedup,
simplify to half with a 5 % error limit, the three orders) on every render
primitive of two models as they are committed today:

| Model | Triangles in | Out (target: half) | ACMR in | ACMR out |
| --- | --- | --- | --- | --- |
| `pump_station` (TRELLIS.2 prop) | 13,000 | 9,726 | 2.64 | 1.64 |
| `pickup` (hand-split vehicle) | 3,219 | 2,960 | 1.32 | 1.26 |

```mermaid
xychart-beta
    title "Vertex shader runs per triangle (ACMR), before and after"
    x-axis ["pump_station in", "pump_station out", "pickup in", "pickup out"]
    y-axis "ACMR" 0 --> 3
    bar [2.64, 1.64, 1.32, 1.26]
```

Neither model reaches half within 5 %. TRELLIS.2 models are cut into many
UV charts, so most of their vertices sit on seams, and the pickup's parts
are small and mostly border. Seams and borders only collapse along
themselves, and every model is already inside its class budget, so in
part 2 simplification only runs where a model is over budget. The
pump station's ACMR of 1.64 is near its floor: it has 1.6 vertices per
triangle after the UV splits, and ATVR is close to 1.


## The import flow

`fate-tools mesh-opt (--all | <file.glb>...)` runs the steps above on every
render mesh of a model, in place:

- **Per node, never merged.** Each mesh is optimised on its own. The
  output's `nodes` and `scenes` are checked equal to the input's, so every
  moving part keeps its node, pivot and children (the owner's
  moving-parts rule). Meshes drawn by `COL_*` nodes (collision hulls),
  `ANCHOR_*` empties, materials and textures are copied byte for byte.
- **Simplify only over budget.** A model over its class's triangle budget
  (`data/asset_budgets.ron`: vehicle and prop 30,000, enemy 12,000,
  weapon 8,000) has each render primitive simplified to its share, within
  a 2 % error limit. No committed model is over its class's budget, so
  none was simplified that way.
- **A model's own budget** (FATE-128 5d). `models` in
  `data/asset_budgets.ron` gives a few models a triangle budget under their
  class's, with an `error_m`. Over it, every render mesh is fitted with
  [the LOD simplifier](#simplifying-for-far-away-lod), which checks the
  distance to the imported surface, the texture and the shading, and never
  lets a vertex of the imported mesh end up farther than `error_m` away. A
  part that cannot reach its share within that distance leaves the model
  over, so the others aim lower, a few times; if the model is still over,
  `mesh-opt` fails and says so. The stamp keeps the imported numbers. The
  Brawl yard's props are the first ([below](#the-brawl-yards-props)).
- **Order and compact.** Dedup, vertex cache order, overdraw order
  (threshold 1.05), first-use vertex order; normals as normalised bytes,
  UVs as normalised shorts when they lie in 0..1 (otherwise `f32`, as the
  pickup's tiled UVs), `u16` indices when they fit.
- **Stamped.** Each optimised mesh carries
  `extras.fate_meshopt = { version, triangles, vertices, acmr }` (before
  and after). A file whose render meshes all carry the current version is
  left as it is, so the step is idempotent.

**The review.** `asset-check --all` (CI) fails on any render mesh without
the current stamp, or a model over its class's triangle or size budget,
and prints each model's triangles, vertices and ACMR before and after,
its size, and its node tree (render meshes, `COL_` hulls, `ANCHOR_`
empties).

**What the sim reads.** The sim reads each model's node tree, `COL_`
hulls and anchors, and its render meshes' vertex positions (sorted and
deduplicated, for bounds and box colliders) and triangles (the drawable
shapes that hit boxes and dent projection use). The flow keeps every
node's set of positions and its triangle count exactly (checked on every
committed model), so bounds, colliders and hit boxes are unchanged. Only
the triangle order differs. A model fitted to [its own budget](#the-import-flow)
has fewer triangles, so it must be one the sim does not read: the yard's
props collide with the boxes in their `data/yard/` prefabs, and the sim
never loads their glbs.

**Loaders.** `KHR_mesh_quantization` is listed in `extensionsUsed`. The
`gltf` crate (1.4) the engine loads models with rejects files that list it
in `extensionsRequired`, but reads the quantised accessors by their
component types. `fate_render::glb` decodes byte normals by glTF's rule
and renormalises them. UVs and indices go through the crate's own
readers. The web build runs the same code (`optimised_models_decode_their_quantised_normals_and_uvs`).
Blender 5.3 imports the optimised files with the same meshes, empties,
render triangles and UV layers as before, and unit normals.

### Results: every committed model

| Model | Class | Triangles | Vertices | ACMR | Vertex data, KB | File, KB |
| --- | --- | --- | --- | --- | --- | --- |
| `hollow_skitter` | enemy | 12,000 | 17,694 → 17,694 | 2.69 → 1.48 | 552 → 394 | 1,235 → 1,077 |
| `hollow_wasp` | enemy | 11,999 | 17,328 → 17,328 | 2.61 → 1.45 | 541 → 380 | 1,217 → 1,058 |
| `camp_tent` | prop | 12,000 | 15,407 → 15,407 | 2.83 → 1.32 | 481 → 361 | 996 → 876 |
| `crystal_seed` | prop | 12,000 | 14,307 → 14,307 | 2.65 → 1.23 | 447 → 335 | 990 → 878 |
| `excavator` | prop | 24,289 | 33,606 → 33,604 | 2.36 → 1.40 | 1,050 → 717 | 2,792 → 2,481 |
| `garage_bay` | prop | 10,500 | 14,358 → 14,358 | 2.49 → 1.38 | 448 → 328 | 1,281 → 1,161 |
| `grid_pylon` | prop | 12,000 | 17,935 → 17,935 | 2.43 → 1.50 | 560 → 420 | 1,171 → 1,031 |
| `parts_shelf` | prop | 7,999 | 11,655 → 11,655 | 2.75 → 1.47 | 364 → 273 | 843 → 752 |
| `pipe_section` | prop | 5,000 | 5,971 → 5,971 | 2.27 → 1.25 | 186 → 139 | 291 → 244 |
| `pump_station` | prop | 13,000 | 21,408 → 21,398 | 2.64 → 1.66 | 669 → 482 | 1,313 → 1,127 |
| `smelter` | prop | 12,000 | 16,577 → 16,567 | 2.65 → 1.41 | 518 → 388 | 947 → 818 |
| `workbench` | prop | 12,000 | 16,418 → 16,413 | 2.47 → 1.39 | 513 → 384 | 1,023 → 895 |
| `ambulance` | vehicle | 5,069 | 6,272 → 6,272 | 1.48 → 1.26 | 196 → 122 | 1,002 → 933 |
| `armoured_car` | vehicle | 4,053 | 9,610 → 8,755 | 2.39 → 2.16 | 300 → 170 | 1,220 → 1,095 |
| `armoured_van` | vehicle | 9,096 | 11,791 → 11,791 | 1.41 → 1.34 | 368 → 230 | 1,011 → 877 |
| `box_body` | vehicle | 3,714 | 3,652 → 3,652 | 1.02 → 1.02 | 114 → 71 | 809 → 767 |
| `box_truck` | vehicle | 6,891 | 6,523 → 6,523 | 1.14 → 1.00 | 203 → 130 | 1,052 → 982 |
| `bus_chassis` | vehicle | 6,525 | 7,078 → 7,078 | 1.28 → 1.13 | 221 → 138 | 743 → 660 |
| `cab_truck` | vehicle | 5,395 | 6,694 → 6,646 | 1.40 → 1.29 | 209 → 129 | 1,029 → 953 |
| `city_bus` | vehicle | 2,411 | 2,397 → 2,397 | 1.19 → 1.04 | 74 → 46 | 1,249 → 1,224 |
| `crane_k51` | vehicle | 21,000 | 34,439 → 34,419 | 2.15 → 1.65 | 1,253 → 858 | 5,684 → 5,292 |
| `loco_bogies` | vehicle | 1,240 | 1,610 → 1,610 | 1.37 → 1.30 | 50 → 31 | 689 → 672 |
| `locomotive` | vehicle | 4,310 | 5,945 → 5,945 | 1.45 → 1.38 | 185 → 130 | 2,311 → 2,257 |
| `panel_van` | vehicle | 4,987 | 5,406 → 5,406 | 1.26 → 1.14 | 168 → 105 | 407 → 347 |
| `pickup` | vehicle | 3,219 | 3,797 → 3,797 | 1.32 → 1.21 | 118 → 75 | 405 → 366 |
| `police_sedan` | vehicle | 5,587 | 5,930 → 5,930 | 1.17 → 1.10 | 185 → 137 | 1,417 → 1,373 |
| `sedan` | vehicle | 4,280 | 4,444 → 4,444 | 1.26 → 1.10 | 138 → 86 | 375 → 327 |
| `semi_tractor` | vehicle | 9,119 | 9,823 → 9,823 | 1.26 → 1.13 | 306 → 191 | 1,064 → 954 |
| `trailer` | vehicle | 3,574 | 3,477 → 3,477 | 1.17 → 1.02 | 108 → 79 | 512 → 486 |
| `wreck_shell` | vehicle | 340 | 324 → 324 | 1.03 → 0.98 | 10 → 6 | 62 → 59 |
| `mg_balanced` | weapon | 6,999 | 9,148 → 9,148 | 2.21 → 1.33 | 285 → 210 | 772 → 697 |
| `mg_heavy` | weapon | 7,000 | 11,952 → 11,941 | 2.54 → 1.71 | 373 → 278 | 862 → 768 |
| `mg_rapid` | weapon | 7,000 | 9,353 → 9,352 | 2.50 → 1.35 | 292 → 182 | 702 → 593 |


```mermaid
xychart-beta
    title "Vertex shader runs per triangle (ACMR) by class, before and after"
    x-axis ["vehicle", "prop", "enemy", "weapon"]
    y-axis "ACMR" 0 --> 3
    bar [1.51, 2.55, 2.65, 2.42]
    bar [1.31, 1.41, 1.47, 1.46]
```

```mermaid
xychart-beta
    title "Vertex data by class, KB, before and after"
    x-axis ["vehicle", "prop", "enemy", "weapon"]
    y-axis "KB" 0 --> 5500
    bar [4214, 5238, 1094, 951]
    bar [2744, 3831, 774, 671]
```

Vertex data falls from 11.23 MB to 7.84 MB (−30 %), and the files from
36.6 MB to 33.3 MB: their textures are most of their bytes. The web
build's 30 streamed models fall from 34.33 MB to 31.29 MB (−8.9 %), and
from 30.55 MB to 28.28 MB gzipped (−7.5 %).

### Render time

Five interleaved pairs on the native client (`--perf-capture`, scenes
`camp` and `fleet`, 1,800 frames each, the first 60 skipped), the original
and the optimised models swapped between runs of one release build, on a
shared M1 Pro (Metal) with other workers building:

| Scene | GPU per frame, original (median) | Optimised | Paired difference (median) | Pairs |
| --- | --- | --- | --- | --- |
| `camp` (the TRELLIS.2 props, 657k triangles drawn) | 5.52 ms | 5.36 ms | −0.16 ms | +0.40, −0.16, −1.23, −0.59, −0.07 |
| `fleet` (30 vehicles, 105k triangles drawn) | 3.30 ms | 3.29 ms | +0.01 ms | +0.30, +0.01, −0.01, −0.18, +0.40 |

```mermaid
xychart-beta
    title "GPU per frame, ms (median of 5 runs): original, then optimised"
    x-axis ["camp", "fleet"]
    y-axis "ms" 0 --> 6
    bar [5.52, 3.30]
    bar [5.36, 3.29]
```

The difference is inside the noise of the shared machine, as is CPU time
per frame (the flow does not touch per-frame CPU work). Two reasons the
GPU gain is small here: Apple's tile-based GPUs depend less on the
post-transform cache order than desktop GPUs do, and the loaders still
expand the quantised attributes to `f32` before upload, so the GPU reads
the same vertex formats. The cuts are in download size and in vertex
shader runs (ACMR), which matter most on desktop and integrated GPUs.
Part 3 looked at uploading the compact formats directly
([below](#compact-gpu-formats)).

## LOD chains

A part far from the camera covers few pixels, so most of its triangles are
wasted. `mesh-opt` gives every render primitive up to three coarser levels,
and the renderer draws the coarsest one that still looks the same.

```mermaid
flowchart LR
  subgraph import["fate-tools mesh-opt, once"]
    M["full mesh"] --> C["simplify_chain: one run,<br/>three stops"]
    C --> E["index lists and measured deviation<br/>in extras.fate_lods"]
  end
  E --> G["one vertex buffer,<br/>one index buffer, four ranges"]
  subgraph frame["each draw, each frame"]
    D["distance to the bounding sphere"] --> S["select: distance, pixel limit,<br/>hysteresis"]
    S --> I["instanced with the draws<br/>at the same level"]
  end
  G --> I
```

### What a level is

A level is **an index list over the full mesh's vertices**, not another mesh.
It sits in the primitive's `extras.fate_lods`:

| Field | Meaning |
| --- | --- |
| `key` | the rules it was built from; `asset-check` fails when `data/model_lods.ron` has moved on |
| `extra` | accessor of the extra vertices, three vertex numbers each: where the position, the UV and the normal come from |
| `levels[].level` | its number in the class's list, from 1 |
| `levels[].indices` | accessor of the index list |
| `levels[].deviation_m` | the farthest a vertex of the full mesh is from the level's surface, measured |

The node tree has no part in it. Every node keeps its name, pivot and
children, so each moving part has its own chain and turns about the same
pivot at every level, and all levels share the one set of `COL_*` hulls and
`ANCHOR_*` empties. Standard glTF readers skip `extras`. So does the sim:
its models are built from `POSITION` and `indices` only, so no collider, hit
box or golden can depend on a LOD.

### Simplifying for far away (`lod`)

The simplifier above keeps every UV seam, and stops early on models cut
into many charts. `simplify_chain` uses the same quadrics with other rules:

- **Vertices are classed by position.** A UV seam does not hold a vertex. An
  open border still does: its vertices only slide along it.
- **A collapse is costed by geometry.** The target vertex brings its own
  normal and UV, which are right where it is.
- **A chart keeps its own texture.** When $u$ moves to $v$ and $v$ has no
  vertex in one of $u$'s charts, that corner keeps $u$'s UV at $v$'s
  position: an extra vertex. The texture slides by $\lVert u - v\rVert$,
  which is costed at a tenth of its square.
- **A corner may keep its normal.** When the target's normal points more
  than 18° away, as across a box's bevel, the corner keeps its own, so the
  flat side stays flat: also an extra vertex.
- **The distance is checked, not averaged.** A quadric is a mean over area,
  and lets a long thin part vanish: the crane's cable collapsed from end to
  end, 9.7 m off, because only its tiny end caps objected. So each vertex
  keeps the original points merged into it, and a collapse that would leave
  one of them farther than the level's `error_m` from the new triangles
  round it is refused.
- **So is the look.** At those points, and in the middle of every original
  triangle at least $2\,$`error_m` high, the texture may slide by at most
  $2\,$`error_m`, and in those middles the light may turn by at most 18°.
  Without this, tiled textures stretch and large panels change shade at a
  switch.

One run makes the whole chain, stopping at each level's target in turn.

### When a level draws

`data/model_lods.ron` sets, per asset class, each level's target and its
switch distance:

--8<-- "reference/generated/model-lods.md"

With $d$ the distance from the camera to the mesh's bounding sphere, $s$ the
preset's `lod_distance_scale`, $H$ the view's height in pixels and $\theta$
its vertical field of view, a metre at a metre covers
$P = H / (2\tan(\theta/2))$ pixels, and level $i$ may draw when

$$
d \ge \max\left(s\,k\,D_i,\; \frac{\delta_i}{p}\,P\right),
\qquad k = \operatorname{clamp}\left(\frac{P}{P_0},\, 0.5,\, 2\right)
$$

where $D_i$ is its `distance_m`, $\delta_i$ its measured deviation,
$p$ = `max_error_px` = 1 and $P_0$ = `reference_px_per_m` = 935, the view
the distances are written for (1080 pixels, 60°).

- **$k$ makes the switch one of size on screen.** A mesh $r$ metres across
  covers $rP/d$ pixels, so on a view with twice the pixels per metre it
  looks the same at twice the distance. A 720-pixel canvas switches at two
  thirds of the distance, a 4K window at twice; `screen_scale` keeps $k$
  inside 0.5 to 2 (FATE-127 part 3).
- **The second term is what stops a pop:** whatever the data says, a level
  waits until its deviation covers less than a pixel, also in a 4K window
  or a zoomed view.

**Worked example.** At 1080 pixels and 60°, $H / (2\tan 30°) = 935$, so a
metre covers $935/d$ pixels. A level that strays 25 mm waits until
$0.025 \cdot 935 = 23$ m, inside its 25 m switch distance. One that strays
200 mm waits until 187 m, whatever its distance says.

A mesh on a boundary must not flicker, so going back to a finer level takes
10 % more than leaving it (`hysteresis`): out at 25 m, back at 22.5 m. The
renderer remembers each draw's level by its mesh and its turn among that
mesh's draws. When draws come and go, a turn can inherit another's level,
which only matters inside that band.

**A switch fades.** When a draw's level changes, both levels draw for
`fade_s` (0.25 s), sharing the pixels by the screen-door dither of the
[far switch](#far-versions-of-placed-structures): the level going out keeps
the pixels whose noise is at least the fade's progress $t$, the one coming
in those under it, so every pixel draws exactly once and the depth stays
exact. A switch back during a fade runs the same fade backwards from where
it is, so a mesh on the hysteresis band never jumps. A draw seen for the
first time starts at its level without one. The shadow passes draw the
level going out until the fade ends, so a mesh never shadows itself twice.
A draw that is already dithered (a structure at its far switch, which
fades its own way), a model still priming its fade-in, and the see-through
own vehicle, whose pipeline has no dither, switch at once.

```mermaid
flowchart LR
  P["select: size on screen,<br/>pixel limit, hysteresis"] -->|level changed| F["fade 0 → 1<br/>over fade_s"]
  F --> O["old level, Dither::Out(t)"]
  F --> N["new level, Dither::In(t)"]
  P -->|same level| S["one draw, solid"]
```

Beyond the preset's `part_lod_distance` a whole vehicle already draws as one
merged mesh per texture ([instancing and LOD](../architecture/render.md#instancing-and-lod)).
That mesh gets a chain too, joined from its parts' levels. A dented part
draws its dent mesh, without LODs, until the vehicle merges.

### Far versions of placed structures

The ground draws out to 1,024 m ([render](../architecture/render.md#terrain)),
and placed structures had nothing to match it: every one drew its usual
levels at any distance, with a hard switch between them, and kept drawing
past the end of the ground, where nothing stands under it. FATE-128 gives
the camp, the garage, the pump stations, the settlement buildings, the
tunnel portals and the large props (`far_models` in `data/model_lods.ron`)
a far version, and a draw distance.

- **The far version is one more level from `mesh-opt`**, after the prop
  levels: 2 % of the triangles, or wherever it would stray 0.5 m, whichever
  comes first (the `far` row in the table above). It is built, stamped and
  checked like the others; `asset-check` fails a listed model without it.
  The 18 models gained 1 to 8 KB each.
- **It switches at the preset's `structure_far_m`** (`data/graphics.ron`:
  Low 220 m, Medium 320 m, High 450 m), never before its deviation covers
  under a pixel, the same rule as every level. A far version that strays
  1.26 m (the power pylon's lattice) waits until 1,176 m at 1080 pixels,
  past the draw distance, so the pylon keeps its usual level.
- **Structures stop at the preset's `structure_draw_m`**: Medium and High
  1,000 m, where the far ground ends; Low 700 m.
- **No pops: both switches are dithered.** Across 10 % of the switch
  distance (`structure_fade`), centred on it, both versions draw with a
  screen-door dither that splits the pixels between them, and across the
  10 % before the draw distance the far version dithers out. The dither is
  interleaved gradient noise on the pixel grid; the two versions use
  complementary thresholds, so every pixel draws exactly once. The amount
  rides in the instance's `emissive.w` (−1 − a going out, −2 − a coming in),
  so the instance stays 112 bytes. Only the version going out casts a
  shadow.
- **Instanced as before.** The far version is a range of the same index
  buffer, so instances of a structure at the same level batch into one
  draw.

```mermaid
flowchart LR
  N["usual levels<br/>(prop chain)"] -->|"structure_far_m ± 5 %<br/>dither"| F["far version"]
  F -->|"structure_draw_m − 10 %<br/>dither out"| G["not drawn"]
```

`fate-client-native --structures-capture <dir>` stands 30 m over a hill in
the world sandbox and looks back over the valley, with one of each listed
structure on the ground from 150 m to 950 m away. It alternates the far
versions off and on every frame, so load falls on both alike.

| Far versions off | On |
| --- | --- |
| ![Structures with their usual levels](../assets/img/world/fate-128-structures-off.jpg) | ![Structures with their far versions](../assets/img/world/fate-128-structures-on.jpg) |

| `--structures-capture`, release, Metal, Medium, 1280 × 720, 60 frames each way | Off | On |
| --- | ---: | ---: |
| GPU (median) | 6.44 ms | 6.61 ms |
| Frame build (median) | 1.39 ms | 1.41 ms |
| Draw calls | 3,122 | 3,122 |
| Triangles | 4.438 M | 4.406 M |

In this view the far versions save 32,000 triangles of 4.4 million (the
foliage is most of the rest) and no draws, since the structures were
already instanced; the GPU times are within the noise of a shared machine.
What changes is what shows: no structure past the far ground, and no pop at
either switch. The two pictures match, which is the point of the far
version. Mission 1 and the world sandbox hold 60 fps on the web and
natively, before and after (the PR has the numbers).

### Results: LOD chains

All 33 models have a chain of three levels. Triangles summed per class (how
far each model gets is in its `mesh-opt` row, and `asset-check` prints it):

| Class | Models | Full | Level 1 | Level 2 | Level 3 |
| --- | --- | --- | --- | --- | --- |
| vehicle | 18 | 100,810 | 62,201 | 33,910 | 17,935 |
| prop | 10 | 120,788 | 63,048 | 26,592 | 10,207 |
| enemy | 2 | 23,999 | 11,996 | 4,790 | 1,442 |
| weapon | 3 | 20,999 | 10,564 | 4,200 | 1,276 |

Vehicles stop short of their targets because they are many small parts:
parts under 64 triangles stay as they are, and the error limit holds the
rest. The chains add 1.95 MB to the glbs (34.92 → 36.87 MB, +5.6 %).

**No visible pop.** `fate-client-native --lod-capture <dir>` draws every
model just past each switch distance, with and without its LOD, and
compares the change with what turning the camera by one pixel does to the
same picture. In 98 of the 99 switches the LOD changes less (on average
0.46 times as much). The exception is the box truck's level 3 at 147 m,
1.7 times as much: the inside of its open box is shaded differently, on a
truck 40 pixels wide.

![The semi tractor at 30 m: full mesh, 9,119 triangles, then level 1, 4,925](../assets/img/fate-127/semi_tractor-1.png)

The fleet at the same tick, full meshes above and LODs below, cropped at
full resolution. The frame draws 89,984 triangles without LODs and 49,452
with them, and the shadow maps 159,808 and 91,766:

![The fleet without LODs, then with](../assets/img/fate-127/fleet-crop.jpg)

**Triangles and time, native.** `--perf-capture` on the M1 Pro (Metal,
1080p, `medium`) with and without `--no-model-lods`, on a machine shared
with CI and other builds. GPU time is the median frame:

| Scene | Pairs | Triangles, view | Triangles, shadows | GPU, ms | Paired GPU difference |
| --- | --- | --- | --- | --- | --- |
| Fleet (30 vehicles) | 3 | 98,653 → 33,969 (−66 %) | 148,389 → 59,580 (−60 %) | 4.40 → 4.12 | −0.20, −0.32, −0.23 |
| Mission 1 autoplay | 2 | 609,730 → 608,281 (−0.2 %) | 1,128,551 → 1,125,778 (−0.2 %) | 9.29 → 9.39 | +0.14, +0.07 |
| Camp | 1 | 656,081 → 649,211 (−1.0 %) | 1,448,345 → 1,426,994 (−1.5 %) | 10.64 → 10.63 | −0.00 |

```mermaid
xychart-beta
    title "Fleet, native: thousand triangles in view, without LODs (bars) and with (line)"
    x-axis "seconds" [2.5, 5, 7.5, 10, 12.5, 15, 17.5, 20, 22.5, 25, 27.5, 30]
    y-axis "thousand triangles" 0 --> 120
    bar [37.6, 62.8, 90.0, 94.8, 101.4, 103.7, 104.7, 107.1, 113.8, 113.8, 113.8, 113.8]
    line [28.2, 37.7, 48.5, 51.4, 45.4, 40.5, 32.4, 26.4, 24.8, 23.0, 22.9, 22.9]
```

```mermaid
xychart-beta
    title "Median GPU frame, ms: without LODs (bars) and with (line)"
    x-axis ["fleet", "Mission 1", "camp"]
    y-axis "ms" 0 --> 12
    bar [4.40, 9.29, 10.64]
    line [4.12, 9.39, 10.63]
```

CPU time per frame moved by more between runs of the same build than
between the two settings, so these runs cannot show a CPU cost.

Mission 1 hardly changes, and cannot: the pickup is its only imported
model, and the rest is terrain, which has its own LODs, and simple
buildings. Its frames at tick 2400 with and without
LODs are identical byte for byte. The 0.1 ms is about 1 % of the frame, close
to what the shared machine varies by. The
camp's props mostly stand inside their first switch distance. The gain
grows with the number of imported models in view.

**Web.** `scripts/perf-web.mjs`, headless Chromium with WebGPU on the same
machine, with and without `?lods=off`. The browser gives no GPU time, so
the time here is the main thread's:

| Scene, first 40 s, 2 pairs | Triangles, both passes | Main thread, median ms | Main thread, p99 ms | Frame interval |
| --- | --- | --- | --- | --- |
| Fleet | 228,651 → 80,803 (−65 %) | 8.05 → 8.05 | 14.5 → 14.4 | 16.7 → 16.7 |
| Mission 1 | 1,545,125 → 1,541,969 (−0.2 %) | 2.50 → 2.35 | 11.4 → 11.4 | 16.7 → 16.7 |

```mermaid
xychart-beta
    title "Web: thousand triangles per frame, both passes, without LODs (bars) and with (line)"
    x-axis ["fleet", "Mission 1"]
    y-axis "thousand triangles" 0 --> 1600
    bar [229, 1545]
    line [81, 1542]
```

Both settings hold 60 fps, the browser's cap, so on this machine the web
build gains headroom, not frames. The web client is 6.57 MB of gzipped
wasm (budget 6.8).

### Results: the cross-fade and the open world

FATE-127 part 3 finished on 31 December 2026, for an open world filled with
landmarks, rocks, trees and props at 60 fps.

**The cross-fade.** `--lod-capture` now also writes `fade-<model>.png`: the
semi tractor brought from 8 m to just past its first switch, with renderer
time moving a quarter of `fade_s` per frame. For the 0.25 s of the fade it
draws both levels (13,684 triangles), then only level 1 (4,925):

![The semi tractor crossing to level 1: the start of the fade, a quarter, half, three quarters, done (twice the size, no filtering)](../assets/img/fate-127/fade-semi_tractor.png)

At 1080 pixels and 60° the switch distances are the same as before ($k = 1$),
so the 99 switches of the capture are unchanged.

**Frame time.** `--perf-capture` with and without `--no-model-lods`, and
`scripts/perf-web.mjs` with and without `?lods=off`, two alternating pairs,
1920 × 1080, preset medium, on the Mac mini (Apple M1, Metal) the CI runner
shares. `night` is `world.sandbox` at midnight with its clock stopped, `brawl`
is `test.brawl.bots12`; both are new reference scenes. Native frame cost is
$\max(t_\text{CPU}, t_\text{GPU})$; the first 30 frames are left out.

| Web scene | Triangles, both passes | Main thread, median ms (runs) | Main thread, p99 ms (runs) | Frame interval, median | Missed vsyncs |
| --- | --- | --- | --- | --- | --- |
| sandbox, noon | 4,431,000 → 4,067,000 (−8.2 %) | 8.95, 9.3 → 9.0, 9.0 | 12.9, 14.3 → 13.3, 12.6 | 16.7 → 16.7 | 0 → 0 |
| sandbox, night | 1,714,000 → 1,480,000 (−13.6 %) | 8.2, 8.1 → 8.2, 8.2 | 12.6, 12.3 → 12.7, 12.7 | 16.7 → 16.7 | 0 → 0 |
| brawl | 117,000 → 60,000 (−48 %, mean of the runs) | 3.9, 3.8 → 3.9, 3.8 | 10.2, 5.6 → 5.7, 7.6 | 16.7 → 16.7 | 0 → 0 |

The browser gives no GPU time, so the web column is the main thread's, which
the LODs do not touch: every web scene holds 60 fps either way on this
machine. The brawl's bots drive differently from run to run, so its
triangles moved by half between runs of the same setting.

| Native scene | Triangles, view | Triangles, shadows | Median frame, ms (runs) | p99, ms | Frames over 16.7 ms of 1,770 |
| --- | --- | --- | --- | --- | --- |
| sandbox, noon | 2,342,000 → 2,119,000 (−9.5 %) | 2,704,000 → 2,557,000 (−5.4 %) | 16.80, 16.81 → 16.36, 16.34 | 17.54 → 17.15 | 920 → 270 |
| sandbox, night | 2,342,000 → 2,121,000 (−9.4 %) | none (no sun) | 10.95, 10.96 → 10.65, 10.71 | 14.65 → 12.69 | 3 → 0 |
| brawl | 127,776 → 115,638 (−9.5 %) | 282,278 → 260,729 (−7.6 %) | 5.45, 5.37 → 5.46, 5.36 | 7.36 → 7.23 | 0 → 0 |

```mermaid
xychart-beta
    title "Native median frame, ms, M1: without LODs (bars) and with (line); 16.7 ms is 60 fps"
    x-axis ["sandbox noon", "sandbox night", "brawl"]
    y-axis "ms" 0 --> 18
    bar [16.80, 10.95, 5.41]
    line [16.35, 10.68, 5.41]
```

**What this shows.**

- **The LODs take 0.45 ms off the sandbox's GPU frame, and it is still at
  the limit.** At noon the M1's GPU needs 16.3 ms a frame; 270 of 1,770
  frames miss 60 fps, against 920 without LODs. Imported models are only
  about a tenth of its 2.3 million triangles; the rest is ground, foliage
  and grass, which have their own LODs. At night there is no sun shadow
  pass and the frame is 10.7 ms: most of the 5.6 ms more at noon is the
  sun's shadow cascades (2.6 million triangles).
- **Brawl gains nothing measurable natively.** At 5.4 ms it has three
  times the headroom it needs; on the web its triangles halve.
- **The fade costs nothing measurable.** A fade doubles a draw for 15 frames
  at 60 fps. With LODs the frames have 3 (night) to 26 (brawl) more draw
  calls, from fades and from copies of a mesh at different levels no longer
  sharing one instanced draw; the time does not show it.

Making the open world hold 60 fps on an M1 at noon needs more than mesh
LODs: the shadow cascades and the ground and foliage triangles are where the
time is. The M1 Pro of the [Phase 2 gate](../perf/index.md#phase-2-gate-results) has twice its GPU.

### The Brawl yard's props

FATE-128 5d. The Scrapyard Brawl stands dozens of containers, shell stacks
and scrap piles in one view, from a few metres out to the far fence. Two
settings give them fewer triangles with no visible change:

- **Budgets of their own** (`models` in `data/asset_budgets.ron`). Nine
  props are fitted [through the flow](#the-import-flow), never farther than
  12 mm from the imported mesh, a pixel at 11 m. The container goes from
  12,000 to 9,386 triangles, the single shell from 8,000 to 4,800 and the
  barrier from 4,000 to 2,700. The scrap piles move by under 1 %: their
  triangles are real shape. Even at 45 mm the large pile keeps 11,190 of
  14,000, and switching off the texture and shading checks changes that by
  under 1 %.
- **Levels of their own** (`own` in `data/model_lods.ron`). These are the
  prop class's three stops with one between each and one at 200 m, each a
  pixel at its distance:

| Level | Target share | `error_m` | From, m (Medium, 1080 pixels) |
| --- | --- | --- | --- |
| 1 | 0.5 | 0.02 | 20 |
| 2 | 0.32 | 0.035 | 35 |
| 3 | 0.2 | 0.05 | 50 |
| 4 | 0.12 | 0.08 | 80 |
| 5 | 0.06 | 0.12 | 120 |
| 6 | 0.03 | 0.2 | 200 |
| far | 0.02 | 0.5 | `structure_far_m` (320) |

The class's stops are kept, so in no band does a prop draw more than before
(checked metre by metre from 5 to 320 m with the renderer's switch rule).
The crane and the three-high shell stack keep their imported full mesh,
and the gantry keeps the class's levels: there, fitting or the extra stops
would have drawn more in some band than before. The numbers per model, and Brawl's
frame time before and after, are in
[perf round 5d](../perf/round-5.md#5d-the-yards-triangle-budgets-and-lod-chains-and-the-terrains-shadow-lookups).

```mermaid
xychart-beta
    title "Mean triangles drawn from 5 to 320 m, before (bars) and after (line)"
    x-axis ["container", "shell", "stack2", "stack3", "pile L", "pile M", "pile S", "barrier", "fence", "crane", "gantry"]
    y-axis "triangles" 0 --> 8000
    bar [3135, 1505, 3052, 4478, 7736, 6026, 2579, 977, 3093, 5856, 4124]
    line [2421, 996, 2470, 3738, 6431, 5153, 2029, 635, 2657, 5007, 4023]
```

### Compact GPU formats

A mesh vertex is 36 bytes on the GPU: position 12, normal 12, UV 8, colour
4. An octahedral normal and 16-bit UVs would make it 24. That was to be
built only if it paid for itself, and the fleet says it does not. LODs
took away about 60 % of the geometry there, vertex fetch, vertex shading
and triangle setup together, and the GPU's median frame got 0.23 ms
shorter. A third off the fetch alone, with a normal to decode in every
vertex shader, can only be worth a fraction of that. It would save memory:
a third of the vertex buffers, which are small next to the textures. The
answer may differ on a desktop GPU with slow memory, which nobody has
measured.

!!! note "Differences from Plane"
    FATE-127 lists quantised positions with normals and UVs. Positions
    stay `f32`: quantising them needs a dequantisation transform, which in
    standard glTF means extra child nodes (breaking the node tree that
    moving parts, pivots and `ANCHOR_*` empties rely on), or a Fate-only
    scale that standard viewers and Blender would not read (Tiny,
    2026-12-29). Meshlets, a compressed stream and compact GPU
    formats are not built: [the numbers](#compact-gpu-formats) do not ask
    for them. `KHR_mesh_quantization` is in `extensionsUsed` only, not
    `extensionsRequired` as glTF asks, because the `gltf` crate the engine
    uses refuses files that require it. The simplifier's attribute term is a weighted per-vertex
    difference rather than meshoptimizer's attribute quadrics: it keeps
    seams and attribute peaks (tested), and is simpler to keep exact.
