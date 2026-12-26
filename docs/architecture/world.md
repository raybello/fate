# world

!!! abstract "Status: voxel data, meshing, edits and colliders (FATE-26, FATE-27, FATE-29)"
    `fate-world` holds the terrain data: 16 m chunks of 32³ cells (0.5 m voxels), a quantised signed distance field with a material per sample, the edit model, chunk residency with three LOD rings, and chunk save records (FATE-26). Production surface nets mesh it on the job pool, seamless across chunks, with LOD skirts and material blend data (FATE-27). Edits in play, budgeted trimesh colliders near vehicles and soil clumps arrived in FATE-29. Generation is FATE-28 ([Phase 1 §5–§8](../specs/phase1.md)). `MeshData` (FATE-17) and the FATE-18 threading spike (`sdf`, `surface_nets`, `bench`; see [Threading](threading.md)) are unchanged.

**Role:** chunked smooth-voxel terrain (signed distance field), meshing, procedural generation, edits, chunk streaming, colliders and the floating origin.

**Depends on:** see the [dependency rules](overview.md#dependency-rules).

```mermaid
flowchart LR
  seed["world seed"] --> src["ChunkSource<br/>(TestTerrain now, Generator in FATE-28)"]
  edits[("edit log<br/>WorldData::edits")] --> build
  src --> build["build_chunk<br/>generate, then replay edits"]
  build --> voxels["Chunk<br/>33³ i8 SDF + u8 material"]
  res["Residency<br/>rings 256 / 512 / 1,024 m, cap 3,000"] -->|load / evict| voxels
  apply["WorldData::apply(edit)"] --> voxels
  apply --> events[["ChunkEvents<br/>Loaded · Dirty · Evicted"]]
  res --> events
  events --> mesh["MeshQueue → surface nets<br/>on the job pool"]
  events --> col["colliders (FATE-29)"]
  voxels --> save["serial::encode<br/>RLE + zstd"]
```

![The test terrain in the native client: grass over dirt, the asphalt road, the concrete pad, a crater, a trench and a rock pile](../assets/img/world/fate-27-test.jpg)

*`fate-client-native --scene terrain.test` (Metal, M1 Pro), meshed by the FATE-27 surface nets: no seams between chunks, LOD 1 and 2 in the distance.*

## Data layout

| Item | Value | Where |
| --- | --- | --- |
| Voxel (cell) at LOD 0 | 0.5 m | `voxel::VOXEL` |
| Cells per chunk edge | 32, so a chunk is 16 m (the floating-origin step) | `voxel::CHUNK` |
| Samples per chunk | 33³ = 35,937: the cell corners, with the shared face samples stored in both chunks (the apron) | `voxel::SAMPLES` |
| Distance | `i8`, ±2 cells, negative inside solid | `Chunk::sdf` |
| Material | `u8` id per sample, `Air` where the sample is outside | `Chunk::mat` |
| Memory | 71,874 bytes per chunk (budget 72 KB) | |
| Address | `ChunkCoord { x, y, z: i64, lod: u8 }` | `voxel::ChunkCoord` |
| LOD `k` chunk | `16·2ᵏ` m, cell `0.5·2ᵏ` m, covers `2ᵏ` LOD 0 chunks per axis | |

Sample `(x, y, z)` is at index \( x + 33\,(y + 33z) \), x fastest. Every sample position is computed from its **absolute integer sample index** (`chunk × 32 + i`), never from a chunk's float origin, so a shared apron sample comes out bit-identical in both chunks, and positions stay exact anywhere in an `i64` world.

### Quantisation

$$ q = \operatorname{clamp}\!\left(\operatorname{round}\!\left(\frac{127}{2}\cdot\frac{d}{h}\right),\ -127,\ 127\right), \qquad d' = \frac{2\,q\,h}{127} $$

where \(d\) is the signed distance in metres and \(h\) the chunk's cell size. One step is 1/63.5 of a cell (7.9 mm at LOD 0) and the stored band is ±2 cells (±1 m at LOD 0); beyond it the field saturates, which meshing never needs.

!!! example "Worked example"
    A sample 0.3 m above the ground at LOD 0: \(d/h = 0.6\) cells, \(63.5 \times 0.6 = 38.1\), so \(q = 38\). Reading it back gives \(38 \times 0.5 / 63.5 = 0.2992\) m, 0.8 mm off. At LOD 2 (\(h = 2\) m) the same point stores \(q = 10\) and reads back 0.315 m.

### Materials

`Material` is a `u8` enum: `Air`, then Dirt, Rock, Sand, Asphalt, Concrete, Grass, Mud and the ores. Never renumber it; the ids are in saves. Properties live in `data/materials.ron`, compiled in with `include_str!` so every platform reads the same numbers:

--8<-- "reference/generated/terrain-materials.md"

--8<-- "reference/generated/terrain-material-density.md"

## Edit model

A world is its **seed plus the ordered edit list**. An `Edit` is plain data (it goes into saves and, from FATE-29, replays):

| Field | Meaning |
| --- | --- |
| `brush` | `Sphere`, `Box`, `Capsule` or `Blade { w, h, d }` |
| `size` | radius, half-extents or radius and half-height |
| `pos` | `WorldPos`: `i64` chunk + `f32` offset, the same as the floating origin |
| `rot` | brush orientation |
| `material` | for `Add` and `Paint` |
| `op` | `Add`, `Remove`, `Smooth`, `Paint` |
| `seq` | its place in the log, set by `apply` |

Each operation is a per-sample rule on the stored distance \(d\) and the brush distance \(b\) (negative inside the brush):

| Op | New distance | New material |
| --- | --- | --- |
| Add | \( \min(d, b) \) | the edit's where the brush is the nearer surface |
| Remove | \( \max(d, -b) \) | `Air` where the sample becomes outside |
| Paint | unchanged | the edit's where inside both |
| Smooth | \( d + w\,(\bar d_6 - d) \), \( w = \tfrac12 \operatorname{clamp}(-b/h, 0, 1) \) | kept; new solid takes a solid neighbour's |

`WorldData::apply` changes every loaded chunk the brush can reach, at every LOD, and returns the **dirty set**: the loaded chunks whose meshes must be rebuilt. A chunk's mesh reads one sample past its positive faces (FATE-27), so an edit near a chunk's first sample row also dirties the chunk on its negative side.

```mermaid
flowchart TB
  e["Edit (seq = n)"] --> log["append to WorldData::edits"]
  log --> each{"for each loaded chunk<br/>whose samples 0..=33 overlap<br/>the brush box + 2 cells"}
  each --> rule["per-sample rule<br/>Add / Remove / Smooth / Paint"]
  rule --> q["quantise, bump Chunk::version"]
  each --> dirty["DirtySet + ChunkEvent::Dirty"]
  load["later: load(coord)"] --> gen["source.chunk(coord)"] --> replay["replay edits 0..n in order"]
```

Loading a chunk generates it and replays every edit, so an evicted and reloaded chunk is bit-identical to the live one (a unit test checks this). Applying a 1 m sphere takes **0.016 ms** median, 0.031 ms p99, against a budget of 0.2 ms (`cargo run --release -p fate-world --example terrain_bench`, M1 Pro).

![Close-up: a 5 m crater exposing dirt and a copper vein, a trench of fourteen 1 m shovel digs, and a 3 m rock pile](../assets/img/world/fate-27-crater.jpg)

*`--scene terrain.crater`. The saw-tooth material edges come from the demo drawing each triangle in its dominant material; the blend data is there for the terrain shader (FATE-30).*

### Sampling and mined yield

`WorldData::sample(p)` interpolates the finest loaded chunk containing `p` trilinearly and returns the material of the solid sample nearest the surface among the eight around `p`, which is what a wheel resting on the ground reads.

`WorldData::mined_yield(edit)` says what a `Remove` would dig out, without changing anything:

$$ m_k = \sum_{\text{materials } j} \rho_j \, V_j \, f_{j \to k}, \qquad V_j = \left(\tfrac{h}{4}\right)^3 \cdot \#\{\text{sub-points solid before and inside the brush}\} $$

Each cell is integrated on a 4³ grid of sub-points, with the field interpolated trilinearly; \(\rho_j\) is the density and \(f_{j\to k}\) the yield fraction from `data/materials.ron`. A simpler per-sample estimate overcounted small spheres by \(h^2/4r^2\) (6% at \(r = 1\) m); the sub-point integral is within 2% for radii 1 to 3 m (unit test).

!!! example "Worked example"
    An explosion (sphere, \(r = 2\) m) deep in iron ore: \(V = \tfrac43\pi\,2^3 = 33.51\) m³, so \(m = 33.51 \times 2600 = 87{,}127\) kg of ore rock, which yields 30% iron ore, **26,138 kg**, and 70% rock, **60,989 kg**. In dirt the same hole gives \(33.51 \times 1500 = 50{,}265\) kg.

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json",
 "description": "Mined yield of a spherical Remove edit by radius",
 "width": "container", "height": 220,
 "data": {"values": [{"r": 0.25, "material": "Dirt", "kg": 98}, {"r": 0.25, "material": "Rock", "kg": 170}, {"r": 0.25, "material": "Iron ore (30%)", "kg": 51}, {"r": 0.5, "material": "Dirt", "kg": 785}, {"r": 0.5, "material": "Rock", "kg": 1361}, {"r": 0.5, "material": "Iron ore (30%)", "kg": 408}, {"r": 0.75, "material": "Dirt", "kg": 2651}, {"r": 0.75, "material": "Rock", "kg": 4595}, {"r": 0.75, "material": "Iron ore (30%)", "kg": 1378}, {"r": 1.0, "material": "Dirt", "kg": 6283}, {"r": 1.0, "material": "Rock", "kg": 10891}, {"r": 1.0, "material": "Iron ore (30%)", "kg": 3267}, {"r": 1.25, "material": "Dirt", "kg": 12272}, {"r": 1.25, "material": "Rock", "kg": 21271}, {"r": 1.25, "material": "Iron ore (30%)", "kg": 6381}, {"r": 1.5, "material": "Dirt", "kg": 21206}, {"r": 1.5, "material": "Rock", "kg": 36757}, {"r": 1.5, "material": "Iron ore (30%)", "kg": 11027}, {"r": 1.75, "material": "Dirt", "kg": 33674}, {"r": 1.75, "material": "Rock", "kg": 58368}, {"r": 1.75, "material": "Iron ore (30%)", "kg": 17510}, {"r": 2.0, "material": "Dirt", "kg": 50265}, {"r": 2.0, "material": "Rock", "kg": 87127}, {"r": 2.0, "material": "Iron ore (30%)", "kg": 26138}, {"r": 2.25, "material": "Dirt", "kg": 71569}, {"r": 2.25, "material": "Rock", "kg": 124054}, {"r": 2.25, "material": "Iron ore (30%)", "kg": 37216}, {"r": 2.5, "material": "Dirt", "kg": 98175}, {"r": 2.5, "material": "Rock", "kg": 170170}, {"r": 2.5, "material": "Iron ore (30%)", "kg": 51051}, {"r": 2.75, "material": "Dirt", "kg": 130671}, {"r": 2.75, "material": "Rock", "kg": 226496}, {"r": 2.75, "material": "Iron ore (30%)", "kg": 67949}, {"r": 3.0, "material": "Dirt", "kg": 169646}, {"r": 3.0, "material": "Rock", "kg": 294053}, {"r": 3.0, "material": "Iron ore (30%)", "kg": 88216}]},
 "mark": {"type": "line", "point": true, "tooltip": true},
 "encoding": {
   "x": {"field": "r", "type": "quantitative", "title": "Sphere radius (m)"},
   "y": {"field": "kg", "type": "quantitative", "title": "Yield (kg)", "scale": {"type": "log"}},
   "color": {"field": "material", "type": "nominal", "title": null}}}
```

## Meshing

`mesher::surface_nets(&MeshInput, MeshOptions) -> MeshData` (FATE-27, [Phase 1 §6](../specs/phase1.md)) turns one chunk into a render mesh. A `MeshQueue` runs it on the [job pool](threading.md).

```mermaid
flowchart LR
  ev[["ChunkEvents"]] -->|"Loaded → request<br/>Dirty → request, dirty"| q["MeshQueue<br/>dirty first, then nearest"]
  q -->|"pump: MeshInput::gather<br/>(34³ copy, main thread)"| job["JobPool worker<br/>surface_nets"]
  job -->|"poll (or poll_dirty)"| up["upload new MeshId"]
  up --> swap["free the old MeshId"]
```

### Seams

A chunk stores samples 0 to 32 on each axis, but its mesh reads one more: `MeshInput::gather` copies the chunk and the first sample row of its positive neighbours into a 34³ block. Surface nets places one vertex in every cell with a sign change, at the mean of its edge crossings:

$$ \mathbf v = h\left(\mathbf c + \frac{1}{|E|}\sum_{(a,b)\in E} \Big(\mathbf p_a + t_{ab}(\mathbf p_b - \mathbf p_a)\Big)\right), \qquad t_{ab} = \frac{d_a}{d_a - d_b} $$

where \(\mathbf c\) is the cell, \(E\) its sign-changing edges and \(d\) the corner distances. Every sign-changing sample edge becomes a quad joining the four cells around it, and **each edge belongs to exactly one chunk**: the one where the edge's sample sits at 1 to 32 on the two axes across it and 0 to 31 along it. The cells on a shared face are computed from the same samples on both sides, so neighbouring meshes meet vertex for vertex. Two tests check this: the vertices of a chunk's last cell column equal its neighbour's first, and a welded 2 × 2 × 2 block with a crater across the borders has no open edge inside it.

!!! example "Worked example: who owns an edge"
    The sample edge from world sample \((64, 10, 7)\) to \((64, 11, 7)\) runs along \(y\) at \(x = 64\) samples (32 m). Chunk 1 sees it at local \(x = 32\), inside 1..32, so it owns it. Chunk 2 sees it at local \(x = 0\), so it skips it. Its four cells are local \(x \in \{31, 32\}\) in chunk 1, and cell 32 is chunk 2's cell 0, built from the same samples.

The worked example's corner cell shows why a vertex is the same on both sides: with corner distances \(d_a = -0.4\) and \(d_b = 0.6\) cells on its one crossing \(x\)-edge, \(t = 0.4/1.0 = 0.4\), so the vertex sits 0.4 cells along the edge whichever chunk computes it.

Normals are the gradient of the trilinear field at the vertex. A typical LOD 0 chunk has 2,278 triangles (3,192 at most in the benchmark), well under the 8 k budget.

### LOD and skirts

An LOD \(k\) chunk is generated directly at its coarser spacing (cells of \(0.5 \cdot 2^k\) m) and meshed the same way. Where a same-LOD neighbour is not loaded, because it is drawn at another LOD, `gather` extrapolates its samples linearly, and the mesh gets a **skirt**: every open edge on that face is extended two cells into the ground (against the normal) and one cell outward across the face. The outward step is needed because the coarser chunk's surface starts up to a cell inside its own face, so a vertical curtain alone leaves a gap you can see from above. The skirt test casts 960 rays down across an LOD 0 / LOD 1 border: all hit with skirts, and some fall through without them.

![The residency rings from above, tinted by LOD: blue LOD 0, green LOD 1, orange LOD 2](../assets/img/world/fate-27-lod.jpg)

*`--scene terrain.lod`, with the demo's smaller rings (96 / 192 / 384 m). No gaps at the ring borders.*

### Materials and blend data

Each vertex takes the material of its cell's solid corner nearest the surface (`MeshData::material_ids`), the same rule as `WorldData::sample`. Each triangle then takes its two most common vertex materials \(a\) and \(b\). A triangle whose three vertices agree keeps shared vertices with `blend = [a, a, 0, 0]`. A mixed triangle gets its own three vertices with `blend = [a, b, w, 0]`, where \(w\) is 255 at vertices of material \(b\) and 0 elsewhere. All three vertices of a triangle carry the same pair, so the terrain shader (FATE-30) can interpolate \(w\) and blend two materials smoothly.

### Jobs and edit latency

`MeshQueue` keeps one request per chunk, sorted dirty first and then by horizontal distance to the focus. It never runs two jobs for the same chunk, so a chunk's results arrive in order. A chunk edited while its job runs is queued again. The client uploads a new mesh before freeing the old one, so a chunk never blanks out. Natively, `poll_dirty` waits for the dirty chunks' jobs (about 1 ms on the pool), so an edit reaches the screen in the frame it happens. A single-threaded browser build runs jobs inline, so they are already done.

| Budget (06b §6) | Target | Measured |
| --- | --- | --- |
| Mesh one LOD 0 chunk, native, one core | ≤ 1.0 ms | 0.43 ms median (M1 Pro); the `perf` job enforces `[world] mesh_lod0_ms` |
| The same in wasm | ≤ 2.5 ms | 1.21 ms median (wasm32-wasip1 under Node, no SIMD); `[world] mesh_lod0_wasm_ms` |
| Edit visible on screen | < 50 ms | 1.4 ms median, 13.9 ms max over 66 digs (`--scene terrain.dig`) |
| Triangles per typical LOD 0 chunk | < 8 k | 2,278 median, 3,192 max |

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json",
 "description": "Edit-to-screen latency of shovel digs in terrain.dig, against the 50 ms budget",
 "width": "container", "height": 200,
 "data": {"values": [{"edit": 0, "ms": 0.99},{"edit": 1, "ms": 1.0},{"edit": 2, "ms": 1.0},{"edit": 3, "ms": 1.01},{"edit": 4, "ms": 1.01},{"edit": 5, "ms": 1.03},{"edit": 6, "ms": 1.06},{"edit": 7, "ms": 1.07},{"edit": 8, "ms": 1.09},{"edit": 9, "ms": 1.09},{"edit": 10, "ms": 1.1},{"edit": 11, "ms": 1.11},{"edit": 12, "ms": 1.11},{"edit": 13, "ms": 1.15},{"edit": 14, "ms": 1.21},{"edit": 15, "ms": 1.25},{"edit": 16, "ms": 1.27},{"edit": 17, "ms": 1.28},{"edit": 18, "ms": 1.3},{"edit": 19, "ms": 1.3},{"edit": 20, "ms": 1.32},{"edit": 21, "ms": 1.33},{"edit": 22, "ms": 1.33},{"edit": 23, "ms": 1.34},{"edit": 24, "ms": 1.35},{"edit": 25, "ms": 1.35},{"edit": 26, "ms": 1.36},{"edit": 27, "ms": 1.36},{"edit": 28, "ms": 1.36},{"edit": 29, "ms": 1.36},{"edit": 30, "ms": 1.37},{"edit": 31, "ms": 1.38},{"edit": 32, "ms": 1.4},{"edit": 33, "ms": 1.43},{"edit": 34, "ms": 1.45},{"edit": 35, "ms": 1.46},{"edit": 36, "ms": 1.47},{"edit": 37, "ms": 1.5},{"edit": 38, "ms": 1.51},{"edit": 39, "ms": 1.51},{"edit": 40, "ms": 1.52},{"edit": 41, "ms": 1.55},{"edit": 42, "ms": 1.83},{"edit": 43, "ms": 1.85},{"edit": 44, "ms": 1.87},{"edit": 45, "ms": 1.9},{"edit": 46, "ms": 1.96},{"edit": 47, "ms": 1.96},{"edit": 48, "ms": 1.97},{"edit": 49, "ms": 1.99},{"edit": 50, "ms": 2.11},{"edit": 51, "ms": 2.28},{"edit": 52, "ms": 3.19},{"edit": 53, "ms": 4.4},{"edit": 54, "ms": 5.51},{"edit": 55, "ms": 5.87},{"edit": 56, "ms": 5.96},{"edit": 57, "ms": 6.43},{"edit": 58, "ms": 7.64},{"edit": 59, "ms": 8.44},{"edit": 60, "ms": 8.49},{"edit": 61, "ms": 10.6},{"edit": 62, "ms": 11.31},{"edit": 63, "ms": 11.85},{"edit": 64, "ms": 12.86},{"edit": 65, "ms": 13.89}]},
 "layer": [
   {"mark": {"type": "bar", "tooltip": true}, "encoding": {
     "x": {"field": "edit", "type": "ordinal", "title": "Dig (sorted by latency)", "axis": {"labels": false, "ticks": false}},
     "y": {"field": "ms", "type": "quantitative", "title": "Edit to screen (ms)", "scale": {"domain": [0, 55]}}}},
   {"mark": {"type": "rule", "color": "#d9534f", "strokeDash": [6, 4]}, "encoding": {"y": {"datum": 50}}},
   {"mark": {"type": "text", "color": "#d9534f", "align": "left", "dy": -6}, "encoding": {"y": {"datum": 50}, "x": {"value": 4}, "text": {"value": "budget 50 ms"}}}]}
```

![A trench dug by the terrain.dig scene, one 1 m shovel every 6 frames](../assets/img/world/fate-27-dig.jpg)

Run the benchmark with `cargo bench -p fate-world --bench mesh` (add `-- --out "$PWD/mesh.json"`; the bench runs in `crates/world`). The `perf` CI job runs it natively and as wasm32-wasip1 under Node, then passes both results to `fate-tools perf-check --mesh-json … --mesh-wasm-json …`.

## Edits and colliders

FATE-29 ([Phase 1 §8](../specs/phase1.md)) makes the terrain deformable in play. `fate_game::terrain` runs the pipeline as ECS systems around the physics step. `fate_world::colliders::ColliderManager` keeps trimesh colliders for the terrain near dynamic bodies, within a per-tick budget.

```mermaid
flowchart LR
  src["scripts, players<br/>Terrain::pending"] --> apply["WorldData::apply<br/>(start of tick)"]
  clumps["settled clumps<br/>Add edits"] --> apply
  apply --> dirty[["ChunkEvent::Dirty"]]
  apply -->|"Remove > 0.5 m³"| spawn["spawn soil clumps"]
  dirty --> mq["MeshQueue → render meshes<br/>(clients)"]
  apply --> cm["ColliderManager::update<br/>≤ 2 swaps per tick,<br/>wheels first"]
  cm --> step["physics step"]
  step --> rest["clumps at rest 2 s →<br/>Add edit next tick"]
  rest --> clumps
```

### Brushes

| Brush | Edit | Size |
| --- | --- | --- |
| Shovel (debug tool) | `Edit::shovel(pos)`: sphere Remove | `shovel_radius_m` |
| Explosion | `Edit::explosion(pos)`: sphere Remove | `explosion_radius_m` |
| Bulldozer blade | `Edit::blade(pos, rot, w, h, d, op, material)`: an oriented box whose back face sits at `pos` | the API exists now; the Phase 5 bulldozer uses it |

### Colliders

Every tick, before the physics step, `ColliderManager::update`:

1. finds the **wanted** chunks: loaded LOD 0 chunks with a surface within `radius_m` of a focus body (the vehicle frame, its wheels and every soil clump);
2. frees colliders beyond `radius_m + free_margin_m`;
3. sorts the **stale** wanted chunks, those with no collider or one built from an older mesh input, so that chunks within `wheel_reach_m` of a wheel come first, then the rest by distance;
4. swaps in at most `max_rebuilds_per_frame` new colliders. Each new collider is added and its old one removed in the same call, so the swap is atomic on a tick boundary. Every swap is logged as `(tick, chunk, version)`.

A collider is stale when its chunk's **mesh input version** has moved on. That version is the chunk's own version plus those of the seven positive neighbours its mesh reads (`mesher::input_version`), so a dig across a chunk border rebuilds every collider whose triangles it changes.

The expensive part of a swap is not the mesh but the collider geometry: Rapier builds a bounding-volume tree for each trimesh, 0.4 to 0.7 ms for a 2,000-triangle chunk. Both are built in the job. `fate_sim::PreparedCollider::new` makes the engine shape on the worker, and the main thread only inserts it with `PhysicsWorld::add_prepared_collider`. That cut the main thread's collider work for a two-swap tick from about 1.2 ms to about 0.2 ms.

**Determinism.** Which chunks swap on which tick must not depend on wall time, or the simulation would differ between machines. `SwapMode` picks the rule:

| Mode | Used by | Rule |
| --- | --- | --- |
| `Deterministic` | the headless runner, golden replays, tests | Pick up to two stale chunks at tick *t*; their meshes and BVHs build on the pool; swap them unconditionally at *t + 1*. Time is measured and reported but never decides. |
| `Live` | clients | Background builds, and swaps stop for the tick once `max_ms_per_frame` is used. |
| `Follow(log)` | replays of a live session | Swap exactly the logged `(tick, chunk, version)` records. |

```mermaid
sequenceDiagram
  participant Main as main thread (tick t)
  participant Pool as JobPool
  Main->>Main: swap colliders picked at t−1 (join, add, remove old)
  Main->>Main: sort stale chunks: wheels first, then nearest
  Main->>Pool: build mesh + BVH for the top 2
  Main->>Main: physics step
  Pool-->>Main: ready before tick t+1
```

### Budget

--8<-- "reference/generated/terrain-edits.md"

![Collider work per tick in test.dig.drive: two rebuilds a tick while the groove is dug, all far under the 1.5 ms line](../assets/img/world/fate-29-collider-ms.svg)

| Budget (06b §8) | Target | Measured (M1 Pro, release, `cargo run --release -p fate-game --example dig_bench`) |
| --- | --- | --- |
| Collider rebuilds per tick | ≤ 2 | 2 at most; 479 rebuilds on 249 of 720 ticks |
| Collider work per tick (main thread) | ≤ 1.5 ms | 0.20 ms p50, 0.24 ms p95, **0.28 ms max** |
| p99 step-time spike while digging, over the same drive without digging | ≤ 4 ms | **0.24 ms** (1.10 ms vs 0.86 ms) |

The `perf` CI job runs the same benchmark and checks `[world] collider_ms_max` and `dig_spike_p99_ms`.

!!! note "Waiting for jobs is reported separately"
    Deterministic mode joins the build jobs it started one tick earlier. In the game a tick is 16.7 ms of real time, far longer than a build (about 1 ms), so the join returns at once. The benchmark and the headless runner step ticks back to back, about 0.2 ms apart, so there the join really waits, up to 1.5 ms. `TickStats::wait_ms` reports that wait (the light bars in the chart) and `TickStats::ms` the main thread's own work, which is what the budget measures.

### Soil clumps

A Remove that takes out more than `min_removed_m3` throws the soil out around the hole as clumps: small dynamic boxes that settle and turn back into terrain.

$$ n = \min\!\left(n_{\max},\ \left\lceil \frac{V}{v_{\max}} \right\rceil\right), \qquad v = \min\!\left(\frac{V}{n},\ v_{\max}\right), \qquad r = \sqrt[3]{\frac{3v}{4\pi}} $$

where \(V\) is the removed volume (`WorldData::removed_volumes`), \(n_{\max}\) is `max_count` and \(v_{\max}\) is `volume_per_clump_m3`. Each clump is a box of half-size \(0.806\,r\), which has the volume of a ball of radius \(r\) but doesn't roll, so clumps come to rest on slopes. They spawn on a ring just outside the brush at seeded positions (`rng::TERRAIN_FX`, keyed by the edit's sequence number, so a replay throws the same clumps). A clump below `rest_speed` and `rest_spin` for `rest_s` is removed, and an Add sphere of radius \(r\) is applied where it lay at the start of the next tick. Past `max_live` clumps, the oldest settle where they are.

!!! example "Worked example: an explosion"
    A 2 m explosion centred on flat dirt removes a hemisphere, \(V = \tfrac23\pi\,2^3 = 16.8\) m³. Then \(n = \min(12, \lceil 16.8 / 0.15 \rceil) = 12\) and \(v = \min(1.40, 0.15) = 0.15\) m³, so \(r = 0.33\) m (box half-size 0.27 m) and each clump weighs \(0.15 \times 1500 \times 0.6 = 135\) kg. Twelve clumps carry 1.8 m³. The rest of the soil is scattered: an explosion's crater is not refilled. A shovel dig that takes out a 0.25 m deep cap (0.18 m³) throws no clumps.

### test.dig.drive

`test.dig.drive` is the headless acceptance scene. A primitive pickup (the same body layout as `smoke.pickup1`, built inside the scenario; it was written while FATE-23 was in review, and switching to that pickup is a follow-up) drives at about 7.5 m/s over grass on dirt:

- from tick 30, a trench across the road (nine shovels);
- from tick 120, a groove dug 2.5 m ahead of the right front wheel, one shovel every 4 ticks for 60 digs, so the wheel keeps driving into ground dug a moment before;
- at tick 240, an explosion beside the road, whose 12 clumps settle and re-voxelise.

![test.dig.drive in the native client at tick 250: the explosion's clumps in the air, the trench ahead and the groove behind the pickup; the blue-green tint marks chunks with a live collider](../assets/img/world/fate-29-dig-250.jpg)

![Tick 330: the pickup has crossed the trench, its right wheels in the groove](../assets/img/world/fate-29-dig-330.jpg)

`crates/game/tests/dig_drive.rs` checks:

- the pickup gets past the trench and the whole groove;
- no wheel centre ever enters the ground (the closest it comes is 0.05 m, when a wheel's side face rubs a trench wall);
- the frame never drops below its ride height;
- there are never more than two rebuilds in a tick;
- all 12 clumps settle and re-voxelise;
- two runs give the same physics hash, terrain hash and swap log.

`crates/tools/tests/dig_replay.rs` records a run, writes and reads the replay, and plays it back with the scenario's own digging off: every hash matches. The golden `tests/golden/test_dig_drive` does the same in CI.

### Edits in replays

Edits from outside the simulation (scripts, players) are logged with their tick and written to the replay as `TerrainEvent::Edit`. Collider swaps are written as `TerrainEvent::ColliderSwap`. Playback feeds the edits back in on their ticks and, if swaps were recorded, switches the colliders to `Follow`. Edits made by the simulation itself (clumps re-voxelising) are not recorded; playback makes them again. See [Replay format, version 2](../specs/replay-format.md).

## Residency

`Residency::update(world, focus)` keeps the chunks around the focus loaded. The wanted set is a quadtree over chunk columns: start from LOD 2 columns (64 m) within 1,024 m, split a column into four LOD 1 children while its nearest point is within 512 m, and those into LOD 0 children within 256 m. Distance is horizontal. The result tiles the ground with no gaps or overlaps (unit test). Each column loads only the layers that `ChunkSource::surface_layers` says can hold the surface.

![Residency wanted set around the origin: LOD 0 inside 256 m, LOD 1 to 512 m, LOD 2 beyond](../assets/img/world/fate-26-residency.svg)

- Missing chunks load nearest first, at most `loads_per_update` (64) per call. FATE-27 and FATE-28 move generation onto the job pool through `WorldData::build` and `insert`.
- Chunks that leave the wanted set stay cached. When more than 3,000 are resident, the least recently wanted are evicted (LRU).
- Every change goes to the world's event stream, drained with `WorldData::drain_events`: `Loaded`, `Dirty` and `Evicted`.

!!! warning "The cap wins over the outer ring"
    On the test terrain, whose ground straddles \(y = 0\), most columns need two layers, and the full rings want 3,794 chunks. The wanted set is cut to the nearest 3,000, so the LOD 2 ring ends near 750 m instead of 1,024 m (the map above). 3,000 chunks are 216 MB of samples. Raising the cap, or storing uniform chunks compactly, is a decision for FATE-28 once real terrain is in.

## Saves

`serial::encode` writes one chunk as a record for Phase 2 saves:

```text
"FCHK" | format u8 = 1 | x, y, z i64 LE | lod u8 | version u32 LE | zstd(RLE(P(sdf) ‖ P(mat)))
```

`P` walks the samples column by column (y fastest) and stores each minus the same sample in the previous column. Terrain is mostly a height field, so neighbouring columns are nearly equal and the prediction leaves long runs of zeros for the run-length pass. zstd is `ruzstd`, pure Rust, so the wasm build needs no C toolchain and the bytes are identical everywhere. Only its fastest level exists, which is why the prediction step matters: plain zstd of the raw arrays gave 19.6 KB for a hilly chunk; the predicted form gives 3.9 KB.

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json",
 "description": "Encoded size of the 328 surface chunks in a 256 m square of test terrain",
 "width": "container", "height": 200,
 "data": {"values": [
   {"kb": "0–1", "chunks": 17}, {"kb": "1–2", "chunks": 32}, {"kb": "2–3", "chunks": 41},
   {"kb": "3–4", "chunks": 165}, {"kb": "4–5", "chunks": 54}, {"kb": "5–6", "chunks": 3},
   {"kb": "6–7", "chunks": 6}, {"kb": "7–8", "chunks": 2}, {"kb": "8–9", "chunks": 8}]},
 "layer": [
   {"mark": {"type": "bar", "tooltip": true},
    "encoding": {"x": {"field": "kb", "type": "ordinal", "title": "Encoded size (KB)", "axis": {"labelAngle": 0}},
                 "y": {"field": "chunks", "type": "quantitative", "title": "Chunks"},
                 "color": {"condition": {"test": "datum.kb == '8–9'", "value": "#d9534f"}, "value": "#2a78d6"}}}]}
```

Median 3.5 KB, p95 5.6 KB; 8 of 328 surface chunks (2.4%, steep chunks with ore veins) are just over the 8 KB budget for typical terrain. Uniform chunks are under 250 bytes.

## Determinism

Generation and edits use only `+ − × ÷`, `floor` and `sqrt`, all exact in IEEE 754, so chunks are bit-identical on every platform. `crates/world/tests/cross_platform.rs` hashes a 64-chunk region (4 × 4 × 4, seed 42, after a dig and a pile) and one save record. CI runs it natively and in Node on wasm32 (the `wasm` job), against the same constants.

## Files

| File | What |
| --- | --- |
| `voxel.rs` | `VOXEL`, `CHUNK`, `ChunkCoord`, `Chunk`, `Material`, quantisation |
| `materials.rs` | `MaterialTable` from `data/materials.ron` |
| `edit.rs` | `Edit`, `Brush`, `EditOp`, brush distances |
| `world_data.rs` | `WorldData` (`apply`, `sample`, `mined_yield`, `load`, `evict`), `ChunkSource`, `ChunkEvent` |
| `residency.rs` | `Residency`, `ResidencyConfig` |
| `serial.rs` | chunk records |
| `source.rs` | `FlatSource`, `TestTerrain` (placeholder until FATE-28) |
| `mesher.rs` | `MeshInput`, `surface_nets`, skirts, blend data |
| `mesh_queue.rs` | `MeshQueue`: meshing jobs on the job pool |
| `benches/mesh.rs` | the meshing benchmark behind the `[world]` perf budgets |
| `client-web/src/terrain_view.rs` | the clients' `terrain.*` scenes and `GameTerrainView`: residency, queue, mesh swaps, collider tint |
| `colliders.rs` | `ColliderManager`, `SwapMode`, `SwapRecord` |
| `tuning.rs` | `EditTuning` from `data/terrain_edits.ron` |
| `game/src/terrain.rs` | the `Terrain` resource and systems: edits, colliders, clumps, replay events |
| `game/src/scenarios/dig_drive.rs` | `test.dig.drive` |
| `game/examples/dig_bench.rs` | the collider and dig-spike numbers on this page |
| `examples/terrain_bench.rs`, `examples/residency_map.rs` | the numbers and the map on this page |
