# Mesh optimisation

FATE-127 makes mesh optimisation a mandatory step of the asset import flow,
reimplementing the concepts of
[meshoptimizer](https://github.com/zeux/meshoptimizer) in Rust with no
library dependency (owner decision, 2026-12-27). The algorithms are in
`crates/meshopt` (`fate-meshopt`, part 1). The import step is
`fate-tools mesh-opt`, reviewed by `asset-check`, and every committed model
has been through it (part 2, [below](#the-import-flow)). LOD chains come in
part 3.

```mermaid
flowchart LR
  G[glb node, one primitive] --> R["remap: drop duplicate vertices"]
  R --> S["simplify: quadric collapses to the class budget"]
  S --> C["vcache: triangle order for the post-transform cache"]
  C --> O["overdraw: outward clusters first"]
  O --> F["vfetch: vertices in first-use order"]
  F --> Q["quantize: normals i8, UVs u16 (KHR_mesh_quantization)"]
  Q --> W[glb node, same name, pivot and children]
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
  a 2 % error limit. No committed model is over budget, so none was
  simplified.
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
the triangle order differs.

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
Uploading the compact formats directly is a part 3 candidate, with
positions and LOD chains.

!!! note "Differences from Plane"
    FATE-127 lists quantised positions with normals and UVs. Positions
    stay `f32`: quantising them needs a dequantisation transform, which in
    standard glTF means extra child nodes (breaking the node tree that
    moving parts, pivots and `ANCHOR_*` empties rely on), or a Fate-only
    scale that standard viewers and Blender would not read (Tiny,
    2026-12-29). Part 3 revisits them with numbers. Meshlets and a
    compressed stream also wait for part 3, and only if they pay for
    themselves. `KHR_mesh_quantization` is in `extensionsUsed` only, not
    `extensionsRequired` as glTF asks, because the `gltf` crate the engine
    uses refuses files that require it. The simplifier's attribute term is a weighted per-vertex
    difference rather than meshoptimizer's attribute quadrics: it keeps
    seams and attribute peaks (tested), and is simpler to keep exact.
