# Mesh optimisation

FATE-127 makes mesh optimisation a mandatory step of the asset import flow,
reimplementing the concepts of
[meshoptimizer](https://github.com/zeux/meshoptimizer) in Rust with no
library dependency (owner decision, 2026-12-27). This page covers the
algorithms in `crates/meshopt` (`fate-meshopt`, part 1). The import step
(`fate-tools mesh-opt`), the asset review in `asset-check`, and every
committed model re-optimised come in part 2. LOD chains come in part 3.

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

!!! note "Differences from Plane"
    FATE-127 lists quantised positions with normals and UVs. Positions
    stay `f32`: quantising them needs a dequantisation transform, which in
    standard glTF means extra child nodes (breaking the node tree that
    moving parts, pivots and `ANCHOR_*` empties rely on), or a Fate-only
    scale that standard viewers and Blender would not read (Tiny,
    2026-12-29). Part 3 revisits them with numbers. Meshlets and a
    compressed stream also wait for part 3, and only if they pay for
    themselves. The simplifier's attribute term is a weighted per-vertex
    difference rather than meshoptimizer's attribute quadrics: it keeps
    seams and attribute peaks (tested), and is simpler to keep exact.
