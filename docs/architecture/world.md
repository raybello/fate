# world

!!! abstract "Status: voxel data, meshing, edits, colliders and generation (FATE-26 to FATE-29)"
    `fate-world` holds the terrain data: 16 m chunks of 32³ cells (0.5 m voxels), a quantised signed distance field with a material per sample, the edit model, chunk residency with three LOD rings, and chunk save records (FATE-26). Production surface nets mesh it on the job pool, seamless across chunks, with LOD skirts and material blend data (FATE-27). Edits in play, budgeted trimesh colliders near vehicles and soil clumps arrived in FATE-29. The procedural world, with continents, mountains, rivers, biomes, ores, the Dead Town and the settlement road, arrived in FATE-28 ([Phase 1 §5–§8](../specs/phase1.md)). `MeshData` (FATE-17) and the FATE-18 threading spike (`sdf`, `surface_nets`, `bench`; see [Threading](threading.md)) are unchanged.

**Role:** chunked smooth-voxel terrain (signed distance field), meshing, procedural generation, edits, chunk streaming, colliders and the floating origin.

**Depends on:** see the [dependency rules](overview.md#dependency-rules).

```mermaid
flowchart LR
  seed["world seed"] --> src["ChunkSource<br/>(worldgen::Generator)"]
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

![The generated world in the native client: the Dead Town's asphalt grid, houses, gas station and wrecks on the plains, rocky hills behind](../assets/img/world/fate-28-terrain.test-2.jpg)

*`fate-client-native --scene terrain.test --seed 2` (Metal, M1 Pro). The world comes from the FATE-28 generator and is meshed by the FATE-27 surface nets.*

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

**The simulation reads the authoritative field (FATE-128).** What `sample` returns depends on which chunks are loaded, and that depends on where the players and cameras are: a server, each client and each view load different sets. So simulation code reads with `WorldData::sample_exact(p)` instead. It interpolates the LOD 0 chunk the same way: the loaded one when residency has it, else the one `WorldData::build` makes (the generator plus every edit), kept in a 16-chunk cache until an edit touches it (`lod0_chunks`). A spawn height 500 m from every player (`mission::ground_y`), a parked excavator's footing (`excavator::ground_y`), a blast's depth, a channel's progress, a quarry face and a tyre's surface all read it. `tests/sample_exact.rs` checks that the same queries give the same answers with nothing loaded, with the game's rings loaded, and with every LOD 0 chunk loaded, before and after a dig. `sample` stays for the renderer and tools.

| Query | Reads | Same on every machine |
| --- | --- | --- |
| `sample` | the finest loaded chunk (LOD 0, 1, 2…) | only where LOD 0 is loaded |
| `sample_exact` | LOD 0: loaded, else built on demand | always |

A miss costs one chunk build. In the worst case, a cave district (`--example sample_exact_bench`, seed 1, 48 chunks on an empty world): **native 1.09 ms median and 1.20 ms max; wasm32 under Node WASI 1.99 ms median and 2.90 ms max**. A hit costs under 1 µs. Misses happen only for queries far from every player (spawns, a parked excavator), once per chunk until an edit touches it.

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

### Terrain deformation at a glance (FATE-133)

FATE-133 made the terrain fully deformable, in six parts:

| Part | What | Where |
| --- | --- | --- |
| 1 | Cone and stroke brushes, material hardness against tool strength, the record's new brush bits and strength byte | [Brushes](#brushes), [the edit record](world-persistence.md#the-edit-record) |
| 2 | Urgent collider swaps: chunks an edit touches under a wheel swap in the edit's own tick, with interim heightfields | [Urgent swaps](#urgent-swaps-fate-133) |
| 3 | Explosion craters: cube-root radius, a spherical-cap bowl with a rim, buried cavities | [Explosion craters](#explosion-craters-fate-133) |
| 4 | Detached islands: ground cut loose is found, removed with island records and dropped as debris | [Detached islands and bridges](#detached-islands-and-bridges-fate-133) |
| 5 | Caves and tunnels in generator version 2; older worlds keep their ground | [Caves](#caves-fate-133) |
| 6 | Cave layers only near the player and outside the cap; nav tiles dropped on collider swaps; craters and islands through a save | [Caves](#caves-fate-133), [nav grid](ai.md#nav-grid-and-flow-fields), [persistence tests](world-persistence.md#tests) |

```mermaid
flowchart LR
  T["tool, blast, script"] --> E["edits<br/>(brushes, craters)"]
  E --> W["WorldData::apply"]
  W --> I["detached islands<br/>→ island records + debris"]
  W --> C["colliders<br/>(urgent near wheels)"]
  C --> N["nav tiles dropped"]
  W --> S["save: 16-byte records<br/>per chunk"]
  G["generator v2<br/>caves"] --> W
```

**A tunnel through a hill, and a crater** (`test.tunnel.drive`). A script digs a tunnel through an 8 m dirt hill in 2 m segments. Each segment is a box with a flat floor on the ground (3.2 m wide) and a stroke along its top for an arched roof (3.8 m at the crown). Then the pickup drives through, and a 20 MJ blast leaves a crater beside the exit. `tests/tunnel_drive.rs` is the acceptance test. The pickup comes out the far side, no wheel centre goes into the ground, the frame never drops below the floor, and no wheel stands on a stale collider.

| Digging the tunnel | Driving through | The crater |
| --- | --- | --- |
| ![The tunnel dug segment by segment into the hill](../assets/img/world/fate-133-tunnel-dig.gif) | ![The pickup driving into the tunnel](../assets/img/world/fate-133-tunnel-drive.gif) | ![A 20 MJ blast beside the exit throws soil clumps and leaves a crater](../assets/img/world/fate-133-crater.gif) |

![Looking down the finished tunnel: flat floor, arched roof, daylight at the far end](../assets/img/world/fate-133-tunnel.jpg)

*`fate-client-native --terrain-capture <dir>`, Metal, re-encoded at 560 px with a 96-colour palette.*

### Brushes

| Brush | Edit | Size |
| --- | --- | --- |
| Shovel (debug tool) | `Edit::shovel(pos)`: sphere Remove | `shovel_radius_m` |
| Explosion | `Edit::explosion(pos)`: sphere Remove | `explosion_radius_m` |
| Bulldozer blade | `Edit::blade(pos, rot, w, h, d, op, material)`: an oriented box whose back face sits at `pos` | the API exists now; the Phase 5 bulldozer uses it |
| Cone (FATE-133) | `Edit::cone(pos, rot, r, h, op, material)`: apex at `pos`, opening along `rot · +Y` to radius `r` at height `h` | a crater funnel, or turned over, a drill bit |
| Tool stroke (FATE-133) | `Edit::stroke(from, to, r, op, material)`: a capsule of radius `r` around the segment `from → to` | one bucket or drill stroke; a tool path is a run of strokes |

**Exact CSG (FATE-133).** Every brush has an analytic signed distance $b(\mathbf p)$, negative inside. An edit combines it with the stored field $d$ at each sample:

$$
d' = \begin{cases} \max(d,\,-b) & \text{Remove} \\ \min(d,\,b) & \text{Add} \end{cases}
$$

The stroke from $\mathbf a$ to $\mathbf b$ is the distance to the segment less the radius, with $t = \operatorname{clamp}\!\big(\tfrac{(\mathbf p-\mathbf a)\cdot(\mathbf b-\mathbf a)}{\lVert \mathbf b-\mathbf a\rVert^2}, 0, 1\big)$:

$$
b_{\text{stroke}}(\mathbf p) = \lVert \mathbf p - \mathbf a - t(\mathbf b-\mathbf a) \rVert - r
$$

The cone uses Quilez's exact capped-cone distance, with radius 0 at the apex. Because both terms are exact distances, the stored field is the true CSG of the ground and the brush wherever it lies inside the stored band of ±2 cells. Surface nets then places the surface at sub-voxel accuracy, and the colliders are built from the same mesh.

!!! example "Worked example: a stroke into flat ground"
    Take ground at $y = 8$ m and a stroke from $(4, 8.2, 8)$ to $(11, 7.1, 9.5)$ with $r = 1.3$ m. A sample at $(7.5, 7.5, 8.5)$ is 0.5 m below the ground, so $d = -0.5$. The closest point on the segment is at $t \approx 0.50$, 0.29 m away, so $b \approx 0.29 - 1.3 = -1.01$ and $d' = \max(-0.5, 1.01) = 1.01$: air, 1.01 m from the new wall. `tests/brushes.rs` checks every sample in the band against this formula for a stroke and two cones. The worst error is half a quantisation step (1/127 m), which is the storage precision.

**Tool strength and hardness.** A Remove carries a strength from 0 to 255. A sample whose material is harder than the strength stays, so a light tool scrapes soil off rock. Strength 255 removes everything, as every edit before FATE-133 did. The hardness of each material comes from `data/terrain_edits.ron`:

--8<-- "reference/generated/terrain-hardness.md"

```mermaid
xychart-beta
    title "Material hardness (tool strength needed to dig)"
    x-axis ["Sand", "Mud", "Grass", "Dirt", "Asphalt", "Rock", "Bauxite", "Copper", "Iron", "Rare earth", "Concrete"]
    y-axis "hardness" 0 --> 255
    bar [20, 25, 35, 40, 120, 150, 150, 160, 170, 170, 190]
```

The 16-byte edit record stores the new brushes in the spare high bits of byte 9 and the strength in byte 15, which held 255 in every record before FATE-133. Old saves load unchanged.

??? warning "Differences from Plane (FATE-133)"
    - **Strength and hardness share one byte scale (0 to 255)**, not a physical unit, so the record holds the strength exactly and the test is a plain comparison. A tool's strength comes from its data; real dig forces can map onto it later.
    - **A sample is kept or removed whole.** A tool cannot half-dig a rock sample; a stronger tool removes it.

### Explosion craters (FATE-133)

`fate_game::terrain::blast(world, pos, energy_kj)` turns a blast into terrain edits with `fate_world::edit::crater`. It also plays the explosion effect (`VfxKind::Explosion`, with intensity growing with the radius). The radius follows the cube root of the energy:

$$
r = \operatorname{clamp}\big(k\,E^{1/3},\ r_{\min},\ r_{\max}\big)
$$

On the surface, the bowl is a spherical cap of chord radius $r$ and depth $h = \text{depth\_ratio}\cdot r$: a sphere of radius

$$
R = \frac{r^2 + h^2}{2h}
$$

centred $R - h$ above the blast is removed, and `rim_count` mounds of radius `rim_ratio`·$r$ are added on the edge. A blast buried deeper than `cavity_depth_ratio`·$r$ removes a closed sphere of radius $r$ and leaves the surface alone. The depth is measured by stepping up from the blast to the first air, because the stored field only holds distances within a metre of the surface. The edits are the simulation's own, like settled clumps, so a replay makes them again. The soil they take out is thrown as clumps under the usual caps (12 per edit, 36 alive).

!!! example "Worked example: 40 MJ"
    $E$ = 40,000 kJ and $k$ = 0.093: $r = 0.093 \times 40000^{1/3} = 0.093 \times 34.2 = 3.18$ m. With depth_ratio 0.5, $h$ = 1.59 m and $R = (3.18^2 + 1.59^2) / (2 \times 1.59) = 3.98$ m, centred 2.39 m above the blast. One kilogram of TNT (4,184 kJ) makes a 1.5 m crater. `tests/craters.rs` checks the collider of a 4 m crater against the cap $y = 11 - \sqrt{25 - d^2}$ to within one voxel, between the rim mounds.

**Worst case.** A big crater beside vehicles throws clumps and dirties many chunks at once. `examples/crater_bench.rs` stands eight pickups in a ring of radius 9 m and blasts the middle:

```mermaid
xychart-beta
    title "Step time after a blast among eight pickups, ms (median of three runs)"
    x-axis ["none", "6 m crater", "12 m crater"]
    y-axis "ms" 0 --> 17
    bar [2.07, 4.19, 7.11]
    bar [2.27, 4.30, 7.80]
    line [8, 8, 8]
```

*Bars: p99 and worst step over the 360 ticks after the blast. Line: the fleet30 budget (8 ms; the frame is 16.7 ms).*

| Blast | Crater r | Step p50 | Step p99 | Worst step | Clumps alive (peak) |
| --- | --- | --- | --- | --- | --- |
| none | | 1.87 ms | 2.07 ms | 2.27 ms | 0 |
| 6 m crater | 6.0 m | 2.02 ms | 4.19 ms | 4.30 ms | 12 |
| 12 m crater (the largest) | 12.0 m | 4.79 ms | 7.11 ms | 7.80 ms | 12 |

*Release, M1 Pro, medians of three runs.*

Before this PR, the 12 m blast's tick reached 15 ms: measuring the soil a 15 m sphere removes took 6.5 ms on its own. `WorldData::removed_volumes` now counts a cell that lies wholly inside the brush (centre deeper than 0.87 voxel) without its 64 sub-samples, and skips the per-sub-sample brush test for one that is partly solid. It gives the same counts (the brush distances are exact), so the goldens do not move, and that pass now takes 3.4 ms.

??? warning "Differences from Plane (FATE-133)"
    - **Debris is the existing soil clumps**, at their caps, not a new debris kind. The FATE-31 salvage path already takes scavengeable volume from Remove edits made by players. Blast edits are the simulation's, so they yield clumps but no inventory.
    - **The rim is a ring of mounds** (8 by default), not a continuous lip. It reads as a raised edge and costs 8 small Add edits.

### Detached islands and bridges (FATE-133)

A Remove can cut ground loose: the middle of a bridge deck blown through at both ends, or the roof of a cave dug away beneath it. Nothing floats. After every Remove, `WorldData::detached_islands` looks for solid ground that the cut left joined to nothing, and the game drops what it finds.

**The rule.** The search region is the edit's box plus `margin_m` on every side. Per axis, with the edit's half-extent $e$ in samples, 2 samples of apron and a margin of $m$ samples:

$$
\text{region} = \text{centre} \pm (e + 2 + m)
$$

A flood fill over solid samples starts from the solid samples in a thin shell just outside the brush, $-\tfrac12 h \le b(\mathbf p) \le \tfrac32 h$; only ground the cut touches can have been cut loose. A component that reaches the region's edge, an unloaded chunk, or ground already known to be held, is held. Anything else is an island. A sample exactly on the surface (distance 0) counts as solid, so a pillar standing on flat ground, whose base meets the ground on a sample plane, is joined to it as the mesh joins them.

**The limit.** Ground that reaches the region's edge counts as held, even when the cut has freed it. A piece longer than the region in every direction therefore stays up. Worked example: a 1.8 m cut has $e = 3.6$ samples, and the 6 m margin is $m = 12$ samples, so the region reaches $3.6 + 2 + 12 = 17.6$ samples, 8.8 m, from the cut's centre. A freed piece that runs further than that is not dropped. `tests/islands.rs` checks this on both sides of the limit.

**Removal.** An island is removed with `Brush::Island` edits, record brush id 6. Each record clears the solid samples connected to a seed sample, within a box of half-extents `size` around it, in each LOD 0 chunk that holds the seed. The detector writes one record per connected piece in every chunk the island touches. It is stored in the log of every chunk that holds the seed (up to 8, since shared faces are stored twice). So a persistent world, which replays each chunk's log on its own as the chunk loads, clears exactly what the live world cleared. A piece whose box would need more than 15.9 m is split into several records. Island edits are made only by the simulation: no tool brush makes one, and a server must refuse one from a client. Coarser LODs are not cleared; a far view of the piece stays until its chunk is rebuilt.

**Debris.** An island up to `clump_max_m3` (2 m³) falls as soil clumps. A larger one splits into up to `max_pieces` (6) slabs across its longest axis. Each slab becomes a dynamic convex-hull body with the mass of its samples, and settles and re-voxelises like a clump.

```mermaid
flowchart LR
  R["Remove applied"] --> S["seeds: solid samples<br/>in a shell outside the brush"]
  S --> F["flood fill each component"]
  F -->|"reaches the region's edge,<br/>an unloaded chunk or held ground"| H["held: stays"]
  F -->|"closed"| I["island"]
  I --> E["Island records per chunk piece<br/>(persisted, replayable per chunk)"]
  I --> D["debris: clumps (≤ 2 m³)<br/>or up to 6 rigid slabs"]
```

**Cost.** Detection runs after every Remove, so a dig in open ground must stay cheap:

| Remove | Islands found | Detection (before) | Detection (after) |
| --- | --- | --- | --- |
| sphere r = 1 m in open ground | 0 | 0.75 ms | 0.10 ms |
| sphere r = 4 m in open ground | 0 | 2.09 ms | 0.24 ms |
| sphere r = 8 m in open ground | 0 | 7.93 ms | 0.74 ms |
| sphere r = 12 m in open ground | 0 | 20.81 ms | 1.76 ms |
| the cut that frees a 16 m bridge deck | 1 | 0.69 ms | 0.16 ms |

```mermaid
xychart-beta
    title "Island detection after a Remove in open ground (ms)"
    x-axis "dig radius (m)" ["1", "4", "8", "12"]
    y-axis "ms" 0 --> 22
    bar [0.75, 2.09, 7.93, 20.81]
    bar [0.10, 0.24, 0.74, 1.76]
```

*`examples/island_cost.rs`, release, M1 Pro, medians of 9. "Before" seeded a fill from every solid sample in the edit's box and kept hash sets. "After" seeds from the shell only, keeps dense arrays over the region, and caches the last chunk looked up. In the chart, the tall bars are before and the short bars after.*

`tests/bridge.rs` is the acceptance test. A 16 m concrete deck on two rock pillars carries the pickup. Two 40 MJ blasts beside the pillars cut through it, the middle is found as an island and removed, and the pickup falls more than 2 m.

??? warning "Differences from Plane (FATE-133)"
    - **Islands are dropped, never left floating.** Plane left the choice open. A floating rock reads as a bug, and the bounded search keeps the cost predictable.
    - **A piece longer than the search region stays up** (the limit above). Searching the whole world after every dig is out of budget.
    - **Large debris is a few slabs**, not a fracture into fragments, and it re-voxelises as a ball of the same volume once it settles.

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

`test.dig.drive` is the headless acceptance scene. The FATE-23 pickup (`vehicle.pickup_4x4_art`, moved from a primitive pickup in FATE-28) drives at half throttle, reaching about 15 m/s, over grass on dirt:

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

### Urgent swaps (FATE-133)

With the normal budget, a chunk an edit changes is picked one tick and swapped the next. A wheel standing on it meets the old surface for a tick or two: it rides over a hole that is already drawn, or sinks into a pile that is already gone. Urgent swaps close that gap.

In `ColliderManager::update`, before the normal work, the stale chunks within `urgent_reach_m` of a wheel are sorted by distance to the nearest wheel. Up to `urgent_per_tick` of them get an **interim collider** at once, before this tick's physics step. The interim collider is a 33 × 33 heightfield of the surface under the wheels. Each column takes the first crossing from solid to air at or below 1 m above the highest nearby wheel, interpolated between samples, so a wheel in a tunnel gets the tunnel floor, not the hill above. Building it is a scan of the samples, with no triangle tree. The chunk stays on the normal queue, and its exact surface-nets mesh replaces the heightfield within the normal budget, on the next tick when it is near a wheel.

Interim swaps are logged as ordinary `SwapRecord`s with the version's top bit set (`colliders::INTERIM`, which no chunk version reaches). The record keeps its layout, and a `Follow` replay rebuilds the same heightfield on the same tick. The rule only counts chunks and never looks at the clock, so every machine swaps the same chunks.

```mermaid
sequenceDiagram
  participant E as edit (tick t)
  participant C as ColliderManager::update (tick t)
  participant P as physics step (tick t)
  participant N as update (tick t+1)
  E->>C: chunks under the wheels go stale
  Note over C: urgent: ≤ 4 nearest the wheels get<br/>an interim heightfield now
  Note over C: exact meshes picked now<br/>(built on the job pool)
  C->>P: wheels on the new surface
  P->>N: exact meshes replace the heightfields
```

**Cost.** The first version meshed the urgent chunks exactly in the edit's tick, and cost up to 6.4 ms. The interim heightfield costs about 0.1 ms over a tick without urgent swaps:

```mermaid
xychart-beta
    title "Worst collider tick next to a crater, ms (1 to 8 m craters beside a pickup)"
    x-axis ["mid-chunk", "chunk corner", "corner + layer boundary"]
    y-axis "ms" 0 --> 7
    bar [1.74, 2.71, 6.44]
    bar [0.79, 0.84, 0.94]
    line [0.68, 0.76, 0.84]
```

*First bar: exact meshes in the urgent tick (before). Second bar: interim heightfields (after). Line: urgent swaps off.*

| Placement | Urgent swaps | Exact meshes in the urgent tick (before) | Interim heightfields (after) | Off | Wheels on the new surface | Exact mesh |
| --- | --- | --- | --- | --- | --- | --- |
| mid-chunk | 1 | 1.61 to 1.74 ms | 0.68 to 0.79 ms | 0.65 to 0.68 ms | tick 1 | tick 2 |
| chunk corner | 4 | 2.48 to 2.71 ms | 0.77 to 0.84 ms | 0.70 to 0.76 ms | tick 1 | tick 3 |
| corner and layer boundary | 4 | 2.34 to 6.44 ms | 0.87 to 0.94 ms | 0.81 to 0.84 ms | tick 1 | tick 3 |

*`examples/urgent_colliders.rs`, release, M1 Pro. "After" and "off" are medians of three runs on a loaded machine. Tick 1 is the edit's own tick. With urgent swaps off, the wheels stand on the old surface until tick 2 or 3.*

A wheel only reaches the chunks within 3 m of it, and chunks above the ground hold no surface, so even an 8 m crater beside a pickup on a chunk corner needs only 4 urgent swaps: the cap was never exceeded. If it were, the chunks past the cap would wait for the normal rebuild, and a wheel over one would meet the surface from before the edit until then. `TickStats::urgent_over` counts them. A dig under the wheels every tick for 120 ticks costs 0.11 ms on average (p99 0.34 ms), and no wheel is ever on stale geometry; with urgent swaps off, wheels are on stale geometry in 20 of the 120 ticks.

Urgent swaps are on (`urgent_per_tick: 4`). Every golden matches with them on: `test_dig_drive`, which digs right in front of the wheels, records each collider swap and replays them in `Follow` mode, which does not apply the urgent rule. `TickStats::rebuilds` counts the normal budget's swaps; `urgent` counts the urgent ones.

??? warning "Differences from Plane (FATE-133)"
    - **For one tick, the surface under the wheels is a heightfield, not the exact mesh.** It matches the mesh to within a voxel (both follow the same samples), but it has no roofs: a tunnel's ceiling is missing for that tick. Plane asked that the colliders come from the same mesh as the render. The exact mesh follows on the next tick near a wheel, and a mesh built in the urgent tick cost up to 6.4 ms.
    - **Only wheels make a chunk urgent**, not the whole vehicle body. Wheels are what meet the surface; a body corner over a fresh crater gets its exact mesh within the normal budget.

### Edits in replays

Edits from outside the simulation (scripts, players) are logged with their tick and written to the replay as `TerrainEvent::Edit`. Collider swaps are written as `TerrainEvent::ColliderSwap`. Playback feeds the edits back in on their ticks and, if swaps were recorded, switches the colliders to `Follow`. Edits made by the simulation itself (clumps re-voxelising) are not recorded; playback makes them again. See [Replay format, version 2](../specs/replay-format.md).

## Generation

`worldgen::Generator` (FATE-28, [Phase 1 §7](../specs/phase1.md)) turns a seed into the world. `Generator::chunk(coord)` is a pure function of `(seed, ChunkCoord)`. It implements `ChunkSource`, so `WorldData` and the residency manager use it directly. Every number comes from `data/worldgen.ron`.

```mermaid
flowchart TB
  seed["seed"] --> rng["rng::stream(seed, WORLDGEN)<br/>noise seeds, settlement bearing, town layout"]
  rng --> L1["1 · Continents<br/>fBm, 4 octaves, 4 km<br/>(spawn kept on land)"]
  rng --> L4["4 · Biomes<br/>temperature − moisture<br/>→ plains or rocky hills"]
  L4 --> L2["2 · Mountains<br/>ridged, 1 km, 120 m × hills"]
  L1 --> H["column height"]
  L2 --> H
  rng --> L3["3 · Rivers<br/>noise zero lines, 3 m deep<br/>+ placed river with a ford"]
  L3 --> H
  rng --> L6["6 · Dead Town + settlement<br/>flatten, asphalt grid, dirt road, pad"]
  L6 --> H
  H --> SDF["SDF samples<br/>(y − h) / √(1 + |∇h|²)"]
  H --> MAT["materials by depth<br/>surface · dirt · rock"]
  rng --> L5["5 · Ore veins<br/>3D noise, below 4 m"]
  L5 --> MAT
  rng --> L7["7 · Caves (version 2)<br/>worms + caverns, 3.5 to 10 m down<br/>away from the route, LOD 0"]
  L7 --> SDF
  rng --> L8["8 · Open-world shaping (FATE-128)<br/>eroded uplands, valleys, mesas<br/>open worlds only"]
  L8 --> H
  L8 --> RD["Roads and tunnels (FATE-128)<br/>A* between sites, cut and fill,<br/>tunnels carved, portals"]
  RD --> H
  RD --> SDF
  RD --> PF
  L6 --> PF[["PrefabPlacement<br/>houses, gas station, wrecks"]]
```

![A 12 km top-down map of seed 1: continents and seas, rocky hills (grey-brown) and plains (green), rivers, and at the centre the Dead Town (white) with the dirt road to the settlement (red ring)](../assets/img/world/fate-28-biomes-12km.jpg)

*`cargo run --release -p fate-world --example worldgen_map -- 1 map.png 12000 900`. Plains are green and rocky hills grey-brown, both shaded by slope. Blue is sea and rivers, sand is beaches. White dots are the town's prefabs, and the red ring is the settlement site.*

### Height

For a column at \((x, z)\) the height is built in layers:

$$ h = \underbrace{o + a_c\,C}_{\text{continent}} + \underbrace{a_m\,R\,H\,K\,\Lambda}_{\text{mountains}} + \underbrace{a_d\,D}_{\text{detail}} - \underbrace{d_r\,W}_{\text{rivers}} $$

where \(C\) is the continent fBm (raised near spawn by a smooth maximum), \(R\) the ridged noise, \(H \in [0,1]\) the rocky-hills weight from \(\operatorname{smoothstep}(T - M)\), \(K\) the route clearance (0 near the town, road and settlement, 1 far away), \(\Lambda\) a land mask, \(D\) small detail noise, and \(W\) the river channel. Then the town, the settlement pad and the road blend the height to their own grades, and the placed river cuts across the road.

!!! example "Worked example: a hillside column"
    With continent value \(C = 0.4\), the base is \(8 + 45 \times 0.4 = 26\) m. In full rocky hills (\(H = 1\)), far from the route (\(K = 1\)) on land (\(\Lambda = 1\)), a ridged value \(R = 0.5\) adds \(120 \times 0.5 = 60\) m. Detail adds \(2.5 \times 0.4 = 1\) m, and no river runs there (\(W = 0\)). So \(h = 87\) m. If a wild river's zero line runs through instead (\(W = 1\)), the channel is cut to 84 m, with banks over the next few metres. At the town centre every term is replaced by the town's own grade.

Distances are vertical distances scaled toward the true distance, \((y - h)/\sqrt{1 + |\nabla h|^2}\), with the slope from neighbouring columns. That keeps steep hills meshing cleanly inside the ±2-cell quantisation band.

### Biomes and materials

| Biome | Where | Surface |
| --- | --- | --- |
| Temperate plains | \(T - M\) below `hills_from` | grass over dirt, rock from 3 m |
| Rocky hills | \(T - M\) above `hills_full` | as plains, but bare rock on slopes steeper than `rock_slope` |
| Beaches | within 1.2 m of sea level | sand |
| River beds | in a channel | mud; the ford is rock |
| Roads | the town grid, the settlement road | asphalt (tyre surface `Asphalt`), dirt |

The tyre model reads these surfaces from the voxels. When a wheel's ray hits a terrain collider, `apply_vehicle_controls` samples the material just under the hit point and maps it through `data/materials.ron`. `crates/game/tests/worldgen_road.rs` checks that the FATE-23 pickup's tyres report `Asphalt` on the town road and `Dirt` on grass.

Layer depths scale with the chunk's cell size, so a coarse LOD, whose solid samples can sit a whole cell below the surface, still shows the surface layer.

**Ore veins** sit only below 4 m. A sample is ore where a 3D noise field (9 m wavelength) passes the vein threshold, and a second, larger field picks which ore by share. Iron and copper make up 78% of veins; bauxite, silica sand, rare earth and lithium brine are defined but rare.

### The Dead Town and the settlement

The world origin is spawn, and the **Dead Town** is there for every seed. The ground is kept on land and flattened within 150 m. A grid of 12 m asphalt roads runs every 40 m. The town gets one gas station, on the block nearest the settlement road, 6 to 10 houses on shuffled blocks, and 8 car wrecks on the roads as salvage nodes. All of it is rule-placed from the seed's `WORLDGEN` stream. `Generator::placements()` lists them, and `placements_in(min, max)` gives those in a range of chunk columns. Prefabs are boxes made of breakable pieces until the art arrives:

--8<-- "reference/generated/prefabs.md"

The **settlement site** is 1.2 km away on a seeded bearing, on a flat pad. A 7 m dirt road runs straight to it, cut and filled to a constant grade. A placed river, 3 m deep and meandering, crosses the road 55% of the way along at a **ford** 0.5 m deep with a rock bed. Mountains and wild rivers keep at least 80 m from the whole route. `Generator::spawn()`, `settlement()` and `ford()` give the positions Mission 1 needs.

| Seed 1 | Seed 2 | Seed 3 |
| --- | --- | --- |
| ![seed 1 map](../assets/img/world/fate-28-biomes-seed1.jpg) | ![seed 2 map](../assets/img/world/fate-28-biomes-seed2.jpg) | ![seed 3 map](../assets/img/world/fate-28-biomes-seed3.jpg) |
| ![seed 1 town](../assets/img/world/fate-28-world.spawn-1.jpg) | ![seed 2 town](../assets/img/world/fate-28-world.spawn-2.jpg) | ![seed 3 town](../assets/img/world/fate-28-world.spawn-3.jpg) |

*Top: 4 km around spawn. Bottom: the Dead Town in the native client (`--scene world.spawn --seed N`).*

![The ford: the dirt road crossing the placed river's mud channel on a rock bed](../assets/img/world/fate-28-world.ford-1.jpg)

*`--scene world.ford --seed 1`, before FATE-137. The channel is 3 m deep, and the ford in the road is 0.5 m. [Water](water.md) now fills both.*

### Caves (FATE-133)

Generator version 2 carves caves out of the ground: **worm tunnels** that wind for hundreds of metres, and **caverns** where they widen. Now and then the roof thins to nothing and a cave opens to the sky. Every number is in `data/worldgen.ron` `caves`.

![The pickup on the rim of a cave opening: a cavern whose roof thinned to nothing, with dirt and rock walls](../assets/img/world/fate-133-caves-1.jpg)

*`test.caves`, seed 1, as the CI visual check frames it (`tests/visual/caves.png`). The pickup parks on the lower rim of the widest opening within 640 m of spawn (else within 1.2 km).*

**The field.** At a point $\mathbf p$ with depth $\delta$ below its column's ground, the cave field (metres, below 0 inside a cave) is

$$
\begin{aligned}
w(\mathbf p) &= \Big(\sqrt{a^2 + b^2} - w_0\Big)\,\frac{\lambda_w}{1.5} && \text{worms: } a, b = \text{value noise at } (x,\ s\,y,\ z)/\lambda_w \\
v(\mathbf p) &= \big(\tau - c\big)\,\frac{\lambda_c}{1.5} && \text{caverns: } c = \text{value noise at } \mathbf p/\lambda_c \\
\kappa(\mathbf p) &= \max\Big(\min(w, v) + 4\,(1 - S),\ \ \rho - \delta,\ \ \delta - \phi\Big)
\end{aligned}
$$

A worm is where both noise fields $a$ and $b$ are near zero at once: two thin sheets crossing make a tube. $w_0$ = `worm_width` sets its width, and $s$ = `worm_squash` keeps it flatter than tall. A cavern is where a third field passes $\tau$ = `cavern_threshold`. The factor $\lambda/1.5$ turns a noise margin into metres, since value noise changes by at most about 1.5 per wavelength. The last two terms keep caves between the roof $\rho$ (3.5 m, thinning to 0 at entrances) and the floor $\phi$ (10 m). $S \in [0, 1]$ is the column's cave strength. It is 0 within `clear_outer_m` (300 m) of the route, so caves never touch the missions' ground. It rises over `fade_m` beyond that, and only in cave districts (a 700 m field above `district_threshold`). A weak column shrinks its caves to nothing. The ground's own distance $d$ becomes $\max(d, -\kappa)$.

!!! example "Worked example: a sample 6 m down"
    Take full strength ($S = 1$) and no entrance, so $\rho = 3.5$ m and $\phi = 10$ m. With $a = 0.05$ and $b = 0.08$, $\sqrt{a^2 + b^2} = 0.094$, so $w = (0.094 - 0.15) \times 48 / 1.5 = -1.8$ m: inside a tunnel. With $c = 0.3$, $v = (0.66 - 0.3) \times 22 / 1.5 = 5.3$ m: no cavern. The band terms are $3.5 - 6 = -2.5$ and $6 - 10 = -4$. So $\kappa = \max(-1.8, -2.5, -4) = -1.8$. The ground's distance is $-6$ m (6 m into solid ground), so the sample becomes $\max(-6, 1.8) = 1.8$ m: air, stored as the band's +1 m.

**Cost.** The three noise fields are sampled on a 1 m lattice (every other LOD 0 sample) and interpolated between. That is an eighth of the noise calls. The lattice sits on even global samples, so neighbouring chunks agree on their shared faces. Caves are carved in **LOD 0 chunks only**: a 2 to 4 m tunnel does not show in 1 m or 2 m voxels, and the far rings stay as they were.

**Loaded layers.** Residency loads only the chunk layers that may hold the surface (`ChunkSource::surface_layers`). Under a cave column, a tunnel would run out of the lowest loaded chunk into one that is never loaded, so `deep_layers` adds the layers down to `floor_m`. Residency asks for them only for LOD 0 columns within `sync_m` (96 m) of the player, where the player can dig and drive into a cave, and they load **on top of the cap**: the far rings stay exactly as they would be without caves (part 6, after Tiny's review of part 5).

```mermaid
xychart-beta
    title "Chunks wanted in a cave district (seed 1)"
    x-axis ["version 1", "caves, part 5: deeper everywhere", "caves, part 6: deeper within 96 m"]
    y-axis "chunks" 0 --> 4000
    bar [3416, 3802, 3508]
    line [3000, 3000, 3000]
```

*The line is the cap. In part 5, the 386 extra chunks counted towards it and pushed the farthest LOD 2 chunks out. In part 6, the 92 cave chunks under the player come on top of the cap, and the 3,000 surface chunks are version 1's. `cargo run --release -p fate-world --example cave_stats -- <seed>` with the cap lifted; M1 Pro.*

| Seed | Columns with caves | Cave band that is air | Gen median, v1 → v2 | Gen p95, v1 → v2 | Chunks wanted: v1, part 5, part 6 | Nearest entrance |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | 22.6 % | 3.8 % | 0.52 → 0.95 ms | 0.98 → 1.25 ms | 3,416, 3,802 (+386), 3,508 (+92) | 501 m |
| 2 | 24.8 % | 3.8 % | 0.58 → 0.96 ms | 0.91 → 1.24 ms | 3,391, 3,807 (+416), 3,495 (+104) | 480 m |
| 3 | 25.7 % | 3.2 % | 0.60 → 0.93 ms | 0.95 → 1.24 ms | 3,497, 3,779 (+282), 3,601 (+104) | 936 m |

*Generation is per LOD 0 chunk (surface and cave layers) of a 256 m square in the nearest full-strength cave district, against a 2 ms budget. "Chunks wanted" is residency's full set at the game's rings, centred there. At most about 110 cave chunks load (the LOD 0 columns within 96 m), about 8 MB of samples. They are mostly solid, so few of them mesh. `tests/caves.rs` checks two things. Every extra chunk is an LOD 0 cave layer within `sync_m`. At the game's cap, every chunk version 1 wants is still wanted.*

**Digging.** Caves leave a dig's cost where it was. Over a tunnel 5 m down at seed 1 (medians of 9):

| Dig | Apply, v1 → v2 | Island check, v1 → v2 | Islands |
| --- | --- | --- | --- |
| shovel, r = 1 m | 0.018 → 0.018 ms | 0.098 → 0.105 ms | 0 |
| into the tunnel, r = 4 m, 3 m down | 0.145 → 0.144 ms | 0.269 → 0.232 ms | 0 |
| crater, r = 8 m | 0.634 → 0.638 ms | 0.793 → 0.784 ms | 0 |

**Old worlds.** A world keeps the generator version it was made with (`WorldMeta::gen_version`). `SavedWorld::open` opens any world up to this build's `GEN_VERSION` (2), and `WorldData::persistent` and `attach_save` set the source to that version with `ChunkSource::set_gen_version`. A version 1 world goes on generating, and replaying its edits on, the ground it was made with, without caves, so no saved dig lands on different ground. Only a world from a newer generator is refused. Residency caches each column's layers (FATE-131), so `attach_world_store` calls `Residency::forget_layers` after attaching, and the next refresh asks the version 1 generator. `tests/caves.rs` checks this:

- a version 1 save reopens and replays exactly as version 1 made it, which is not what version 2 makes;
- a version 2 save replays with its caves;
- attaching a version 1 save to a live world rebuilds its loaded chunks without caves, and residency then wants what version 1 wants;
- caves stay clear of the route for seeds 1 to 3, and the chunks there are as version 1 made them;
- chunks agree on shared faces;
- no cave reaches the layer below the loaded ones.

`tests/cross_platform.rs` pins the hash of 16 cave chunks, natively and on wasm32.

**Open worlds (FATE-128).** A world also records which terrain its seed makes: `WorldMeta::profile` is `Mission` (`Generator::new`) or `OpenWorld` (`Generator::open_world`). `create_world` takes it, and `attach_world_store` passes the live terrain's `ChunkSource::profile`. `WorldMeta::generator` builds the right generator at the saved version. A header saved before profiles were recorded has no `profile` and reads as `Mission`. The fate-meta store keeps the profile in the world's `settings_ron`: empty for a mission world, as before, and `(profile:OpenWorld)` for an open world. A scene given a saved world of another profile makes a new world of its own, because the saved edits were made on other ground. Two tests check this: `a_world_keeps_its_profile_and_older_saves_are_missions` (world `tests/persist.rs`) and `the_store_keeps_the_profile_and_a_mission_skips_an_open_world` (game `tests/world_meta.rs`).

```mermaid
flowchart LR
  O["open world"] --> V{"saved gen_version"}
  V -->|"1"| G1["source.set_gen_version(1)<br/>no caves"]
  V -->|"2"| G2["version 2<br/>caves"]
  V -->|"above 2"| X["refused: update the game"]
  G1 --> R["chunks: generator, then saved edits"]
  G2 --> R
```

??? warning "Differences from Plane (FATE-133)"
    - **Caves are LOD 0 only.** Plane did not say. A tunnel is narrower than a far voxel, so it pops in at the LOD 0 ring (256 m), and an opening shows from there.
    - **Cave layers load only within 96 m of the player, on top of the cap.** Plane did not say. Beyond 96 m a tunnel can run below the loaded chunks, so looking into an opening from farther away can show a gap at its floor. Memory matters more than that, especially on the web (Tiny, part 5 review).
    - **Old worlds keep their ground.** Plane asked for version gating. A version 1 world never gets caves, even in chunks it never touched, so its saved edits always land where they were made.

### Open-world shaping (FATE-128)

The open world needs more than the missions' rolling plains and ridged hills: hills you climb in low gear, valleys the rivers run down, and mesas with cliffs to drive around. Layer 8 adds them on top of the natural height, before the town, road and settlement blends. It is on only for a generator made with `Generator::open_world(seed)`, which the [`world.sandbox`](#the-sandbox-scene) scene uses. Mission worlds (`Generator::new`) never run it, so their chunks, goldens and visual references stay as they were. Every number is in `data/worldgen.ron` `open_world`.

```mermaid
flowchart LR
  N["natural height h<br/>(layers 1 to 4)"] --> U["+ eroded uplands<br/>derivative-damped fBm"]
  U --> V["− valleys<br/>along the river field"]
  V --> M["mesa regions:<br/>+ plateaus on cliffs,<br/>then terraces"]
  M --> B["town, road, settlement blends<br/>(unchanged)"]
  K["route mask K · land mask Λ"] -.-> U
  K -.-> V
  K -.-> M
```

**Eroded uplands.** Plain fBm puts the same detail everywhere, which reads as noise. Erosion-like fBm damps each octave by the slope the coarser octaves have already built:

$$
E(x,z) = \frac{\sum_{i=0}^{n-1} a_i\, \dfrac{N_i}{1 + \varepsilon\,\lvert \mathbf g_i \rvert^2}}{\sum_i a_i},
\qquad \mathbf g_i = \sum_{j \le i} a_j \nabla N_j,
\qquad a_i = 2^{-i}
$$

where $N_i$ is gradient noise at frequency $2^i/\lambda$ and $\nabla N_i$ its analytic gradient (`noise::perlin2_d`). Steep flanks stay smooth and detail gathers on crests and gentle ground, as on land worn by water. The upland height is $u = A\,\big(\tfrac{E+1}{2}\big)^2\,\big(s_p + (1 - s_p)\,H\big)\,K\,\Lambda$: squared so peaks are rarer than lowland, full height $A$ in rocky hills ($H = 1$), a share $s_p$ of it on plains.

**Valleys.** Rivers follow the zero lines of the river field $r$ (layer 3). A valley is a broad trough along the same lines, so rivers run down valley floors: $v = \big(1 - \operatorname{smoothstep}(0, w_v, r)\big)\,\min\!\big(d_v,\ \sigma\,(u + m)\big)$, where $m$ is the mountain height. A valley never cuts more than a share $\sigma$ of the hills around it, so it does not dig the plains into the sea.

**Mesas.** A 3 km region field picks mesa country (biome `Mesa`: dry dirt over rock, bare rock on slopes). There, a plateau rises $h_p$ where an outline field $q$ passes its threshold $\tau$, over a narrow band $c$ that becomes the cliff, and then the ground steps in terraces of height $t$, each flat for $1 - \rho$ of its rise:

$$
h' = h + h_p\,\operatorname{smoothstep}(\tau, \tau + c, q),
\qquad
T(h') = t\Big(\big\lfloor h'/t \big\rfloor + \operatorname{smoothstep}\big(1 - \rho,\ 1,\ \operatorname{frac}(h'/t)\big)\Big)
$$

blended in by the region weight. $T$ is continuous, so the ground meshes without cracks, and the signed distance's slope correction $(y - h)/\sqrt{1 + |\nabla h|^2}$ keeps the risers inside the quantisation band.

!!! example "Worked example: a mesa column"
    Take a column in full mesa country ($K = \Lambda = 1$, region weight 1) on plains ($H = 0$), natural height $h = 30$ m, eroded value $E = 0.2$, river field $r = 0.3$ (no valley, since $0.3 > w_v = 0.08$), outline $q = 0.2$.

    - Uplands: $u = 70 \times 0.6^2 \times 0.35 = 8.8$ m, so the ground is at 38.8 m.
    - Plateau: $q$ is past $\tau + c = 0.15$, so it rises the full $h_p = 30$ m, to 68.8 m.
    - Terraces of 6 m: $68.8 / 6 = 11.47$, so 11 whole steps and a fraction of 0.47. That is below $1 - \rho = 0.7$, so the column sits on a flat tread at $6 \times 11 = 66$ m.

    The cliff is where $q$ crosses 0.1 to 0.15: over about 15 m of ground ($c\,\lambda_q / 1.5 \approx 0.05 \times 500 / 1.5$), it climbs 30 m, a slope of 2.

**Where it applies.** Everything in layer 8 is multiplied by the route clearance $K$ and the land mask $\Lambda$, as mountains are. On the town, the road and the settlement pad the ground is bit-identical to a mission world's (`tests/open_world.rs`), and so are the spawn, the settlement and the prefabs.

| Seed | Mission ground | Open-world ground |
| --- | --- | --- |
| 1 | ![seed 1, mission generator](../assets/img/world/fate-128-map-mission-1.jpg) | ![seed 1, open world: ochre mesa country with terraces and cliffs east of the town](../assets/img/world/fate-128-map-open-1.jpg) |
| 2 | | ![seed 2, open world](../assets/img/world/fate-128-map-open-2.jpg) |
| 3 | | ![seed 3, open world](../assets/img/world/fate-128-map-open-3.jpg) |
| 26 (the sandbox) | | ![the sandbox seed, open world](../assets/img/world/fate-128-map-open-sandbox.jpg) |

*8 km around spawn, 10 m a pixel: `cargo run --release -p fate-world --example worldgen_map -- <seed> map.png 8000 800 open`. Ochre is mesa country, with dark lines along its cliffs; grey is bare rock on steep slopes.*

**How the ground changes.** Over 8 km around spawn, sampled every 10 m (`--example worldgen_heights -- <seed>`):

| Seed | Land | Mean height, mission → open | Highest | Steep ground | Cliffs |
| --- | --- | --- | --- | --- | --- |
| 1 | 90 % | 39.2 → 47.6 m | 146 → 171 m | 0.04 → 1.51 % | 0.00 → 0.59 % |
| 2 | 86 % | 30.4 → 37.6 m | 145 → 174 m | 0.05 → 1.73 % | 0.00 → 0.64 % |
| 3 | 86 % | 34.5 → 41.5 m | 145 → 176 m | 0.14 → 2.01 % | 0.00 → 0.68 % |
| 26 | 82 % | 36.7 → 44.8 m | 147 → 179 m | 0.05 → 2.03 % | 0.00 → 0.75 % |

```vegalite
{
 "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
 "description": "Share of land per 10 m height band, seed 1, mission against open world",
 "width": "container",
 "height": 200,
 "data": {
  "values": [
   {
    "band_m": 0,
    "share": 20.77,
    "generator": "mission"
   },
   {
    "band_m": 10,
    "share": 22.61,
    "generator": "mission"
   },
   {
    "band_m": 20,
    "share": 14.28,
    "generator": "mission"
   },
   {
    "band_m": 30,
    "share": 5.31,
    "generator": "mission"
   },
   {
    "band_m": 40,
    "share": 4.34,
    "generator": "mission"
   },
   {
    "band_m": 50,
    "share": 4.21,
    "generator": "mission"
   },
   {
    "band_m": 60,
    "share": 4.68,
    "generator": "mission"
   },
   {
    "band_m": 70,
    "share": 5.06,
    "generator": "mission"
   },
   {
    "band_m": 80,
    "share": 5.62,
    "generator": "mission"
   },
   {
    "band_m": 90,
    "share": 5.44,
    "generator": "mission"
   },
   {
    "band_m": 100,
    "share": 4.29,
    "generator": "mission"
   },
   {
    "band_m": 110,
    "share": 2.39,
    "generator": "mission"
   },
   {
    "band_m": 120,
    "share": 0.87,
    "generator": "mission"
   },
   {
    "band_m": 130,
    "share": 0.11,
    "generator": "mission"
   },
   {
    "band_m": 140,
    "share": 0.0,
    "generator": "mission"
   },
   {
    "band_m": 150,
    "share": 0.0,
    "generator": "mission"
   },
   {
    "band_m": 160,
    "share": 0.0,
    "generator": "mission"
   },
   {
    "band_m": 170,
    "share": 0.0,
    "generator": "mission"
   },
   {
    "band_m": 180,
    "share": 0.0,
    "generator": "mission"
   },
   {
    "band_m": 190,
    "share": 0.0,
    "generator": "mission"
   },
   {
    "band_m": 0,
    "share": 15.8,
    "generator": "open"
   },
   {
    "band_m": 10,
    "share": 18.08,
    "generator": "open"
   },
   {
    "band_m": 20,
    "share": 14.32,
    "generator": "open"
   },
   {
    "band_m": 30,
    "share": 8.48,
    "generator": "open"
   },
   {
    "band_m": 40,
    "share": 5.98,
    "generator": "open"
   },
   {
    "band_m": 50,
    "share": 4.58,
    "generator": "open"
   },
   {
    "band_m": 60,
    "share": 3.81,
    "generator": "open"
   },
   {
    "band_m": 70,
    "share": 3.95,
    "generator": "open"
   },
   {
    "band_m": 80,
    "share": 4.47,
    "generator": "open"
   },
   {
    "band_m": 90,
    "share": 4.81,
    "generator": "open"
   },
   {
    "band_m": 100,
    "share": 4.91,
    "generator": "open"
   },
   {
    "band_m": 110,
    "share": 4.59,
    "generator": "open"
   },
   {
    "band_m": 120,
    "share": 3.42,
    "generator": "open"
   },
   {
    "band_m": 130,
    "share": 1.87,
    "generator": "open"
   },
   {
    "band_m": 140,
    "share": 0.78,
    "generator": "open"
   },
   {
    "band_m": 150,
    "share": 0.16,
    "generator": "open"
   },
   {
    "band_m": 160,
    "share": 0.01,
    "generator": "open"
   },
   {
    "band_m": 170,
    "share": 0.0,
    "generator": "open"
   },
   {
    "band_m": 180,
    "share": 0.0,
    "generator": "open"
   },
   {
    "band_m": 190,
    "share": 0.0,
    "generator": "open"
   }
  ]
 },
 "mark": "bar",
 "encoding": {
  "x": {
   "field": "band_m",
   "type": "ordinal",
   "title": "height above sea, m (10 m bands)"
  },
  "xOffset": {
   "field": "generator"
  },
  "y": {
   "field": "share",
   "type": "quantitative",
   "title": "share of land, %"
  },
  "color": {
   "field": "generator",
   "type": "nominal",
   "title": "generator"
  }
 }
}
```

*Share of land in each 10 m height band, seed 1. Steep is a slope over `rock_slope` (0.8), where the ground shows rock; a cliff is a slope over 1.5. Slopes are measured over 2 m.*

**Cost.** Layer 8 costs little: per LOD 0 surface chunk of a 256 m square on the first mesa column north-east of spawn, one thread, medians of three alternating runs (`cargo run --release -p fate-world --example open_world_bench -- <seed>`, M-series Mac shared with other builds):

| Seed | Median, mission → open | p95, mission → open | Surface chunks in the square | Chunks residency wants there (cap lifted) |
| --- | --- | --- | --- | --- |
| 26 | 0.68 → 0.83 ms | 1.10 → 1.39 ms | 293 → 469 | 2,764 → 3,474 |
| 1 | 0.62 → 0.67 ms | 0.68 → 0.86 ms | 256 → 257 | 2,321 → 3,013 |
| 2 | 0.73 → 0.71 ms | 0.94 → 1.22 ms | 451 → 383 | 3,212 → 3,123 |
| 3 | 0.74 → 0.98 ms | 1.25 → 1.45 ms | 477 → 496 | 4,019 → 4,000 |

All within the 2 ms budget. More relief means more chunk layers per column, so residency wants more chunks in shaped ground, up to about 3,500 against the 3,000 cap. Mission hill country already goes over it (seed 3: 4,019 without shaping), and the least recently wanted far chunks are evicted as before. The fourth terrain level (4 m cells from about 700 m, the next FATE-128 PR) is what brings the far rings back under it.

#### The sandbox scene

`world.sandbox` is the open world to play in: the open-world generator for the seed in `data/world_sandbox.ron` (the runners' default `--seed 1` plays it; any other `--seed N` plays world seed N). The pickup starts on the settlement pad facing away from the town and, in the scripted run, drives off the pad into open ground with a slow weave. The golden `world_sandbox` replays 1,800 ticks of it.

![The pickup drives off the settlement pad over rolling uplands towards terraced mesa country](../assets/img/world/fate-128-sandbox-drive.gif)

*`fate-client-native --scene world.sandbox --frames 1500 --record sandbox.mp4`, seconds 10 to 22, Medium, noon. No foliage yet: trees, grass and rocks come in the foliage PR.*

| Terraced mesa, rock risers | Rolling uplands, terraces on the horizon |
| --- | --- |
| ![A terraced mesa beyond a grassy rise, with bare rock on its risers](../assets/img/world/fate-128-sandbox-terraces.jpg) | ![The pickup at 73 km/h on rolling grassland, mesa terraces on the horizon](../assets/img/world/fate-128-sandbox-uplands.jpg) |

![3 km around spawn for the sandbox seed: the town in the middle, the settlement in mesa country to the north-east](../assets/img/world/fate-128-map-sandbox-3km.jpg)

*The sandbox seed, 3 km across, 4 m a pixel. The pickup starts at the red ring and heads away from the town (the white dots).*

??? warning "Differences from Plane (FATE-128)"
    - **Shaping is a flag, not a new generator version.** Raising `GEN_VERSION` would change every new mission world, and their goldens. Layer 8 is chosen by the world (`Generator::open_world`). Saved player worlds do not record it yet: a world save keeps only the generator version, so open-world saves need a `profile` in `WorldMeta` before player worlds use this generator.
    - **No hydraulic erosion or simulated rivers.** Erosion is the derivative-damped noise above, a pure function of the position, so a chunk is still generated alone, in under the 2 ms budget, the same on every machine. Rivers stay the noise-line rivers of layer 3; valleys follow them.
    - **Mesas use the existing materials** (dirt over rock). A dry ochre rock material comes with the biome palettes in the foliage PR.

### Roads and tunnels (FATE-128)

The open world (`Generator::open_world`) has a road network made from the seed: asphalt roads between points of interest, cut into hills and filled across valleys, and tunnels where a cut would be too deep. Everything is voxels: a road is the ground shaped to its profile, and a tunnel is carved out of the hill, so both can still be dug, widened, blasted or filled. Mission worlds have no network. Every number is in `data/worldgen.ron` `open_world.roads`, and the code is in `crates/world/src/roads.rs`.

```mermaid
flowchart LR
  S["seed"] --> P["points of interest<br/>town, settlement + 5 sites<br/>900 to 2,600 m out, on dry land"]
  P --> L["links: pairs nearest first,<br/>kept while they join the network<br/>(+1 for a loop)"]
  L --> A["A* on a 32 m grid<br/>step = length × (1 + 60·grade²)<br/>× 12 if grade > 0.22, × 5 in water"]
  A --> C["Chaikin ×3,<br/>points every 8 m"]
  C --> F["profile: 64 m average,<br/>≤ 9 % grade per chord,<br/>ends pinned"]
  F --> T{"cut > 9 m<br/>for ≥ 40 m?"}
  T -->|"yes, ≤ 360 m"| TU["tunnel: road straightened<br/>across each mouth,<br/>portal in the cut"]
  T -->|"no"| CF["cut and fill"]
  T -->|"tunnel > 360 m"| X["link dropped,<br/>next pair tried"]
  TU --> V["voxels"]
  CF --> V
```

**Where roads go.** A* searches a 32 m grid of ground heights around the two ends. A step costs its length times $1 + k\,g^2$, where $g$ is its grade and $k$ is `slope_cost` (60). A step steeper than `steep_grade` (0.22) costs `steep_cost` (12) times more again, and a step through water costs `water_cost` (4) times more. So roads follow valleys and contour round hills, and they cross a river only where they must. A link that cannot be built (its ends too far apart in height for the grade, or a tunnel longer than 360 m) is dropped, and the next nearest pair is tried until every site is joined.

**The profile.** The ground heights along the road, every 8 m, are averaged over 64 m, kept within what the grade allows from both pinned ends, and then clamped point to point to `max_grade` (9 %) over each pair's own straight distance. A road never climbs more than 9 % anywhere, and it meets the town edge and the settlement pad at their heights. The column carve then sets the ground to the road's height over the 8 m of asphalt and the 1.5 m shoulders (dirt), and blends back to the natural ground over 16 m. Water stops at the road, as if through a culvert, and caves stay 16 m clear of it, so no cave roof gives way under the asphalt.

!!! example "Worked example: one step of the profile"
    Two road points 8 m apart along a bend are 7.8 m apart in a straight line. The grade allows $0.09 \times 7.8 = 0.70$ m between them. If the averaged ground puts the second point 1.1 m higher, the forward pass lowers it to 0.70 m above the first, and the road is cut 0.4 m into the slope there. If the ground over the next 60 m stays more than 9 m above the road, those points become a tunnel.

**Tunnels.** Where the cut is deeper than `tunnel_depth_m` (9 m) for at least 40 m, the road goes through the hill. The ground above stays, and each chunk carves the tunnel out of its voxels: a cross-section 9 m wide, walls 3.5 m high, an elliptic arch to 6.5 m, and asphalt on the floor. Open gaps under 40 m between two tunnels join them. The road is made straight across each mouth (3 points either side, easing back to the curve over 3 more), and a **tunnel portal** stands in the open cut there: a weathered concrete section 17.5 m long with a 9.4 m arch, its lamp face looking out. Residency loads the chunk layers down to a tunnel's floor under every column it passes.

| Tunnel portal | In the world |
| --- | --- |
| ![The tunnel portal model: a weathered concrete arch section with sodium lamp housings and hazard stripes](../assets/img/world/fate-128-tunnel-portal.jpg) | ![The portal at the head of an open cut, the pickup on the asphalt](../assets/img/world/fate-128-roads-portal.jpg) |

*`assets/props/tunnel_portal/`: Codex concept → TRELLIS.2 → Blender (12,000 triangles, 1024 px textures, three `COL_` hulls) → `fate-tools mesh-opt` (LOD levels of 8,486 and 4,342 triangles). The lamp housings have their own emissive material, `lamp_sodium`, for the night lighting.*

![The pickup drives down the open cut, under the tunnel portal and into the tunnel](../assets/img/world/fate-128-roads-tunnel.gif)

*`fate-client-native --scene test.roads.drive --frames 1800 --record roads.mp4`, seconds 7 to 20, Medium, noon. The tunnel's walls are lit by the sky as the open ground is. Shading inside it comes with the lighting work.*

![Inside the tunnel: rock walls, an arched roof and the asphalt floor](../assets/img/world/fate-128-roads-inside.jpg)

| Seed 26 (the sandbox) | Seed 1 | Seed 2 |
| --- | --- | --- |
| ![Seed 26's road network: dark asphalt lines between yellow sites, a short tunnel in magenta](../assets/img/world/fate-128-roads-map-26.jpg) | ![Seed 1's road network](../assets/img/world/fate-128-roads-map-1.jpg) | ![Seed 2's road network](../assets/img/world/fate-128-roads-map-2.jpg) |

*6 km around spawn: `worldgen_map <seed> map.png 6000 1000 open`. Roads are dark grey, tunnels magenta, and the seeded sites yellow.*

| Seed | Build | Sites | Roads | Length | Steepest | Deepest open cut | Highest fill | Tunnels | Portals |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 26 | 29 ms | 7 | 6 | 13.1 km | 9.0 % | 8.9 m | 13.9 m | 64 m | 2 |
| 1 | 7 ms | 7 | 6 | 8.2 km | 9.0 % | 11.4 m | 25.4 m | none | 0 |
| 2 | 6 ms | 7 | 6 | 8.3 km | 9.0 % | 8.4 m | 10.0 m | none | 0 |
| 3 | 13 ms | 7 | 6 | 10.9 km | 9.0 % | 10.0 m | 9.4 m | 48 m, 32 m, 200 m, 336 m, 120 m, 48 m | 11 |

*`cargo run --release -p fate-world --example road_stats`. Build is `Generator::open_world`, roads included, on one thread of an M1 Pro shared with other builds. A deep cut shorter than 40 m stays open, so the deepest open cut can pass 9 m. A tunnel's length counts from its first tunnel point to its last.*

**Cost.** Chunk generation in mesa country with the roads (`open_world_bench`, one thread): seed 26 **0.93 ms** median and 1.47 ms p95 (0.83 and 1.39 ms without roads), seed 3 1.08 and 1.55 ms, all within the 2 ms budget. Each column asks the road lookup (a 64 m grid of segments) for the nearest road.


**Tests.** `crates/world/tests/roads.rs` checks, for seeds 26, 1 and 2:

- every road's points are at most 8 m apart and no pair is steeper than 9 %;
- no tunnel is longer than 360 m;
- at least three quarters of the sites are joined;
- the ground is asphalt at the road's height away from the town;
- inside a tunnel the voxels are air at 0.5 to 5.5 m, paved asphalt on the floor and rock above the arch;
- after a 4 m crater dug into a tunnel wall and a 3 m one in its roof, the floor is still there and the way across the lane is still open;
- residency loads down to the tunnel floor.

`crates/game/tests/roads.rs` drives the pickup down every road of the sandbox seed, 13 km in all, with a pure-pursuit autopilot (16 m look-ahead at 15 m/s; 10 m at 10 m/s within 40 m of a tunnel). On every road it reaches the far end, never strays 8 m from the centre line, never rolls past `up.y` 0.5, and no wheel centre goes into the ground. `test.roads.drive` (and its golden) drives the first tunnel road from 200 m before the tunnel. `tests/cross_platform.rs` pins the network and the tunnel chunks natively and on wasm32.

??? warning "Differences from Plane (FATE-128)"
    - **No bridges.** A river crossing is a fill with the water stopped at the road (a culvert). Real bridges would be structures (prefabs), not voxels; they come later if the owner wants them.
    - **Grip comes from the surface table**, as on the town's roads: asphalt is `TireSurface::Asphalt` in `data/materials.ron`. There is no separate road grip.
    - **Tunnel lighting** is the portal's emissive lamps. Light inside the tunnel belongs to the day and night lighting work (fate-128-light).
    - **One road class.** Every road is two-lane asphalt; dirt tracks and highways are a later step.

### Foliage and props (FATE-128)

The open world is planted: birch woods on the plains, pines in the hills, junipers, dead trees and sandstone slabs in mesa country, willows here and there, boulders and scrub everywhere. Mission worlds have none. Every number is in `data/foliage.ron`, and the code is `fate_world::foliage` (placement), `fate_game::foliage` (colliders and digging) and the client's `foliage_view` (drawing).

![Driving through the sandbox's woods: pines, junipers, dead trees, boulders and scrub, swaying in the wind](../assets/img/world/fate-128-foliage-drive.gif)

*`world.sandbox`, Medium, noon.*

```mermaid
flowchart LR
  S["seed + cell (32 m)"] --> R["the cell's own stream"]
  R --> C["per species: per_ha × area × forest field<br/>candidates at uniform points"]
  C --> T{"biome, slope, dry land,<br/>clear of roads and the route?"}
  T -->|yes| I["instance: species, base, yaw, scale"]
  I --> SIM["sim: static collider<br/>within 56 m of a vehicle<br/>(trees and rocks)"]
  I --> DRAW["client: instanced, LOD chain,<br/>wind in the vertex shader,<br/>out to the preset's distance"]
  E["edit log"] -->|"a dig reaches the base"| X["removed, on every machine"]
  X --> SIM
  X --> DRAW
```

**Placement** is a pure function of the seed and the cell: each 32 m cell draws from its own stream, so a cell never depends on its neighbours or on the order cells are made in, and the server and every client place the same plants. Each species tries $n = \lfloor E \rfloor + [u < E - \lfloor E \rfloor]$ candidates, with

$$ E = \rho\,A\,\big(1 - f + f\,W(x, z)\big) $$

where $\rho$ is `per_ha`, $A$ the cell's area in hectares (0.1024), $f$ the species' `forest` share and $W$ the forest field (fBm of 420 m, none below −0.15 and full at 0.25). Trees gather into woods and leave clearings between them. A candidate stays only on its species' biomes, on a slope under `max_slope`, on dry land (not sand, mud, asphalt or water), at least `road_clear_m` from a road and 12 m from the mission route.

!!! example "Worked example: birches in a cell"
    A plains cell inside a wood ($W = 1$): $E = 14 \times 0.1024 \times (1 - 0.85 + 0.85) = 1.43$, so one birch, and a second with a 43 % chance. In a clearing ($W = 0$) $E = 14 \times 0.1024 \times 0.15 = 0.22$: a birch in about one cell in five.

**Variant areas.** A biome is one family of plants, but its areas should not all look alike. Species can share a **variant group** (`group` in `data/foliage.ron`). A group's field (fBm of `group_scale_m`, 1.6 km, stretched to spread evenly over 0 to 1) is cut into one band per species, with soft edges (`group_edge`), and each species grows only in its band. So one valley is birch woods and the next oak woods, with a mixed fringe between them. The groups are `plains_broadleaf` (birch, oak), `hill_conifer` (pine, spruce), `mesa_tree` (juniper, pinyon, low juniper), `hill_rock` (boulder, granite pile), `mesa_rock` (sandstone slab, hoodoo) and `scrub` (scrub, meadow shrub). Species in no group grow everywhere their rules allow (willow, young birch, dead tree, mossy rock, heather, sage).

![The sandbox seed, 4 km: each 32 m cell coloured by its commonest tree, birch yellow, oak orange, pine dark green, spruce light green, juniper teal, pinyon pale, low juniper navy, dead tree brown](../assets/img/world/fate-128-foliage-variants-map.png)

*`cargo run --release -p fate-world --example foliage_map -- 26 map.png 4096`.* The client also tints every plant a little (brightness ±12 %, slightly towards yellow or green, from a hash of its cell and index), so no two trees of a species look the same. `variants_keep_to_their_own_areas` checks that most 512 m blocks are mostly one variant.

**Cost of the variants.** With all 19 species, the web sandbox runs at 10.0 ms main-thread p50 and 18.0 ms p99, with 1 missed vsync in 1,770 frames and an interval p99 of 16.7 ms. That is against 9.4 ms and 15.9 ms with the first 8 species. The frames over 16.7 ms are terrain streaming in this open-world drive (`terrain::terrain_pre` 14 ms and client terrain 5 ms on those frames, natively), not foliage. The client places at most two new foliage cells a frame, nearest first, and rebuilds a cell's transforms from its cached placement when the origin shifts or a dig removes something.

**Colliders.** Trees get an upright capsule (their trunk), boulders a ball, slabs a box turned with the model; bushes have none. The simulation keeps them only for cells within 56 m of a focus body (the terrain collider reach and its margin), so the physics world holds a few hundred static colliders at a time, wherever the player goes.

**Digging removes the plants it reaches.** A removing edit that reaches a plant's base (`root_m`, 0.4 m under it) removes it, on every machine, because every machine applies the same edits in the same order. Filling does not. A removed plant stays removed when its cell leaves and comes back.

**Drawing.** The client places the cells within the preset's distance with the same function, leaves out the dug ones, and draws each species instanced (`Frame::draw_foliage`), with the model's LOD chain choosing the level by distance. The trees, bushes and grass bend and flutter in one global wind in the vertex shader (gusts, lean, flutter and the parameters in [The world in motion](../design/world-motion.md)): a vertex $y$ m above the base bends by about $s\,(y/10)^2$ in the reference wind, with $s$ the species' `sway_m`, phased by where the plant stands, so a wood does not sway in step. Nothing is split into moving parts.

| Tier | Trees and rocks drawn to | Bushes drawn to | Share of bushes | Grass drawn to | Share of grass |
| --- | --- | --- | --- | --- | --- |
| Low | 170 m | 50 m | 40 % | off | |
| Medium (web default) | 260 m | 90 m | 70 % | 40 m | 50 % |
| High | 400 m | 140 m | 100 % | 75 m | 100 % |

*Trees and rocks collide, so they are the same on every tier; tiers change only how far they are drawn, never under the 56 m their colliders reach. Bushes have no collider, so tiers thin them.*

| Low | Medium | High |
| --- | --- | --- |
| ![Low tier](../assets/img/world/fate-128-foliage-low.jpg) | ![Medium tier](../assets/img/world/fate-128-foliage-medium.jpg) | ![High tier](../assets/img/world/fate-128-foliage-high.jpg) |

**Frame time** in `world.sandbox`, driving through the woods:

| | p50 | p99 | Frames over 16.7 ms | Missed vsync |
| --- | --- | --- | --- | --- |
| Web, Medium (`perf-web.mjs`, WebGPU, main thread, median of 3) | 7.7 ms | 11.6 ms | 1 of 1,770 | 0 |
| Native, Low (`--perf-capture`, Metal) | 4.39 ms | 15.23 ms | 9 of 1,770 | |
| Native, Medium | 5.76 ms | 15.45 ms | 11 of 1,770 | |
| Native, High | 7.19 ms | 15.75 ms | 11 of 1,770 | |

*Without foliage the web sandbox ran at 7.7 to 8.0 ms p50 (PRs 285 and 296), so it costs little on the web's main thread. Natively, Medium goes from 5.05 to 5.76 ms p50. The machine was shared with other workers' builds.*

**Grass** is the client's alone: no colliders, nothing in the simulation. `fate_world::foliage::grass_cell` places tufts on a jittered 1 m grid in 16 m cells, on grass ground (and dry tufts on half the mesa's dirt), on slopes under 0.8, at least 6 m from a road. It samples the generator once per lattice point, then takes each tuft's height by bilinear interpolation and its slope from the lattice. A tuft is nine thin blades, 0.35 to 0.7 m tall, leaning out from a small clump. It is a procedural mesh with both faces and normals up, so it lights like the ground under it; there is no model file. It is coloured by biome (`grass` in `data/foliage.ron`) and sways in the wind through `draw_foliage`. The client builds one cell per frame (about 300 generator samples). A cell an edit touches is placed again without the tufts the dig reached. Tufts shrink away over the last 30 % of the preset's distance.

![Driving over grass between the trees](../assets/img/world/fate-128-grass-drive.gif)

| | Web main thread p50 | p99 | Worst | Missed vsync |
| --- | --- | --- | --- | --- |
| Foliage, no grass | 7.7 ms | 11.6 ms | 26.5 ms | 0 |
| Foliage and grass (Medium: 40 m, 50 %) | 9.4 ms | 15.9 ms | 28.6 ms | 1 of 1,770 |

*`perf-web.mjs`, `world.sandbox`, WebGPU, median of three. Grass costs about 1.7 ms of main-thread time a frame on the web, mostly gathering and submitting about 3,000 tuft instances. The frame interval holds at 16.7 ms.*

**The models** (19 species) come from the asset-3d pipeline: GenCraft concepts (Codex was out of quota for both batches), TRELLIS.2, Blender (512 px textures, a `COL_` hull where they collide), then `fate-tools mesh-opt` with LOD chains. They live in `assets/props/<id>/`, with prompts and credits.

![The eight concepts: birch, pine, dead tree, juniper, willow, boulder, sandstone slab, scrub](../assets/img/world/fate-128-foliage-concepts.jpg)

| Model | Height | Triangles (LODs) | Collider |
| --- | --- | --- | --- |
| `tree_birch` | 11 m | 3,490 / 2,527 / 288 | trunk 0.22 × 6 m |
| `tree_pine` | 14 m | 3,495 / 3,495 / 2,292 | trunk 0.3 × 8 m |
| `tree_willow` | 10 m | 7,869 / 5,073 / 2,753 | trunk 0.4 × 4 m |
| `tree_juniper` | 5 m | 8,480 / 7,035 / 4,762 / 2,147 | trunk 0.3 × 2.5 m |
| `tree_dead` | 8 m | 3,000 / 2,134 / 1,175 | trunk 0.25 × 5 m |
| `rock_boulder` | 2.5 m | 1,500 / 1,269 / 796 / 306 | ball 1.1 m |
| `rock_slab` | 1.4 m | 1,500 / 1,252 / 856 / 434 | box 6.6 × 1.3 × 3.8 m |
| `bush_scrub` | 1.2 m | 11,219 / 5,609 / 2,243 / 673 | none |
| `tree_oak` | 12 m | 12,508 / 7,644 | trunk 0.45 × 4.5 m |
| `tree_birch_young` | 7 m | 2,994 / 1,900 / 279 | trunk 0.12 × 4 m |
| `tree_spruce` | 16 m | 3,499 / 2,534 | trunk 0.3 × 8 m |
| `tree_pinyon` | 6 m | 11,072 / 6,545 / 1,462 | trunk 0.25 × 3 m |
| `tree_juniper_low` | 3 m | 9,383 / 6,175 / 3,029 | trunk 0.35 × 1.5 m |
| `bush_meadow` | 1 m | 2,476 / 1,166 / 232 | none |
| `bush_heather` | 0.7 m | 4,710 / 1,884 / 565 | none |
| `bush_sage` | 1.1 m | 2,424 / 969 / 290 | none |
| `rock_mossy` | 1.4 m | 1,116 / 421 / 129 | ball 0.7 m |
| `rock_granite_pile` | 2.4 m | 1,153 / 653 / 250 | ball 1.0 m |
| `rock_hoodoo` | 6 m | 1,500 / 1,256 / 820 | trunk 1.4 × 5.5 m |

**Tests.** `crates/world/tests/foliage.rs`: every instance in 1.2 km follows its rules (biome, dry land, on the ground, clear of roads, its scale range) and all three kinds appear; trees gather into woods (the variance of trees per 128 m block is over three times the mean); a crater at a tree's foot removes it, a shovel beside it and a fill do not. Unit tests: mission worlds have no foliage, and cells are pure. `crates/game/tests/world_sandbox.rs`: the trees and rocks around the pickup have colliders.

??? warning "Differences from Plane (FATE-128)"
    - **Impostors past the shadow distance.** A tree species with a baked atlas (`<id>.impostor.ron`, every tree today) draws as one camera-facing card past the preset's `impostor_m` (Low 60 m, Medium 150 m, High 220 m), dithered across the switch on the same screen-door pixels as a model LOD switch. See [the noon perf round](../perf/round-5.md#far-trees-as-impostor-cards). The draw distance is unchanged.
    - **Roadside props** (signs, fences, wrecks) come with grass. The tunnel portals are already in.

### Roadside props and ambient life (FATE-128)

The roads carry the signs of the people who lived along them. Power lines run from the town to the settlement and out to the outposts, guard rails line the sharp bends, and signs, wrecks and wooden fences stand beside the road. Abandoned outposts sit at the points of interest. Above it, the client adds life of its own: dust and leaves on the wind, birds over the hills by day, and fireflies and glowing spores by night.

![The pickup driving a road beside a power line at the end of the afternoon](../assets/img/world/fate-128-alive-drive.gif)

*`fate-client-native --world-capture`: `world.sandbox`, Medium, 16:30.*

| | Day | Night |
| --- | --- | --- |
| An outpost | ![Outpost by day](../assets/img/world/fate-128-alive-outpost-day.jpg) | ![Outpost by night](../assets/img/world/fate-128-alive-outpost-night.jpg) |
| A power line | ![Power line by day](../assets/img/world/fate-128-alive-power-day.jpg) | ![Power line by night](../assets/img/world/fate-128-alive-power-night.jpg) |
| Guard rails on a bend | ![Rails by day](../assets/img/world/fate-128-alive-rails-day.jpg) | ![Rails by night](../assets/img/world/fate-128-alive-rails-night.jpg) |
| A roadside wreck | ![Wreck by day](../assets/img/world/fate-128-alive-wreck-day.jpg) | ![Wreck by night, with fireflies](../assets/img/world/fate-128-alive-wreck-night.jpg) |

**Props from the seed.** `fate_world::roadside` lays the props along the road network, as a pure function of the seed (`data/roadside.ron`):

- **Power lines.** A line of `power_pylon`s runs along the mission road from the town to the settlement, which has the design's grid point ([Power](../design/power.md#grid-points)). More lines run along each road from the settlement out to an outpost. There is a pylon every 58 m along the road, 17 m to one side. Lines skip ground steeper than 0.55 and never cross a tunnel. A line that reaches its outpost ends at a `grid_pylon` terminal.
- **Guard rails.** 4 m `guard_rail` segments line the outside of a bend that turns more than 45° within 48 m, and any fill more than 5 m above the ground beside it.
- **Signs.** A `road_sign` stands 45 m from each end of a road, and one more every 650 m. It is on the right shoulder and faces the traffic.
- **Wrecks.** `wreck_roadside`s are pushed off the road, 1.4 per kilometre, 8 to 10 m from the centre line.
- **Fences.** Wooden `fence_wood` runs of 24 to 72 m follow roads through the plains, 1.4 per kilometre, 10.5 m out.
- **Outposts.** Each seeded point of interest gets a `shack_abandoned` and an `outpost_tower` beside the road's end, with three `yard_fence_chain` panels behind them. A dead end also gets two `concrete_barrier`s just past its asphalt. No tree or rock grows within 26 m.

The layout is made once per world, in 3 to 7 ms (`cargo run --release -p fate-world --example roadside_stats`). On the sandbox seed that is 361 props: 33 pylons in 3 lines, 157 rail segments, 23 signs, 17 wrecks, 102 fence segments and 5 outposts.

**They are foliage.** Every prop is a foliage species of kind `Prop` in `data/foliage.ron`, which gives its model and its collider (a box from the model's `COL_` hull; the pylon's covers only its legs, since its arms are 8.5 m up). Props are listed after the plants and are never scattered. `scatter_cell` appends the props whose base is in a cell to that cell's instances, after the plants, so every plant keeps its draws. Plants keep clear of the ground the props stand on. So the props collide within 56 m of a vehicle, stream with their cells and are dug away like rocks, the same on the server, every client and every tier, with no new machinery in the simulation. The client draws them out to the preset's `prop_distance_m` (260, 420 and 650 m), farther than plants, because pylons stand 18 m tall.

**No prop on a road.** Every prop is checked before it is placed. The edges of its collider's footprint, sampled every half metre, must all lie outside every road's asphalt and shoulder (4 m and 1.5 m each side of the centre line). Otherwise the prop is left out. `tests/roadside.rs` checks this on four seeds. The bot drive (`crates/game/tests/roads.rs`) still drives every road end to end with the props in place.

**Landmarks.** Hand-authored set pieces (a crashed airliner, half-collapsed apartment blocks) are placed last, from their own streams, so no roadside prop moves with them (`fate_world::landmarks`, `data/landmarks.ron`). Each part is a `Prop` species laid out in the landmark's frame; the sites are kept in the layout for the loot caches and the client's lighting moments. See [World landmarks](../design/world-landmarks.md) for every landmark, where it spawns and a map of one seed.

**Cables.** The wires are the client's alone (`roadside_view.rs`). Each span hangs as a parabola that sags 3.5 % of its length, with one wire each side of the pylon per arm: three arms, at 8.7, 11.6 and 14 m. They are drawn as thin boxes in one instanced draw, with 8 segments per span near the camera and 3 beyond 160 m.

**Ambient life** is the client's alone too (`ambient_view.rs`, `data/ambient.ron`). Dust, leaves and the night glow are bursts into the renderer's particle pools, and the birds are one procedural mesh in three wing poses, instanced. It is scaled by the preset's `ambient_density` (0.35, 0.7, 1). Draws come from a counter, so captures are the same every run. The [VFX catalogue](../reference/vfx.md#ambient-life-fate-128) has each effect's GIF and numbers.

??? note "New models"
    `shack_abandoned` (6,000 triangles, 5 m), `outpost_tower` (5,000, 7 m) and `fence_wood` (1,500, a 4 m segment with end anchors) went through the asset pipeline: Codex concepts, TRELLIS.2, Blender, `tools/blender/split_yard.py` and `fate-tools mesh-opt` LOD chains. They are in [World props](../design/world-props.md#outposts-and-fences-fate-128). None has a moving part.

**Frame time.** Main (`005b415f`) against this branch merged with it. Each figure is the median of three runs on an M1 Pro, at Medium: `fate-client-native --perf-capture` natively (the larger of CPU and GPU), and `scripts/perf-web.mjs` on the web (headless Chromium, WebGPU, main-thread time). It is the p99 frame, with frames over 16.7 ms in brackets.

| Scene | Native before | Native after | Web before | Web after |
| --- | --- | --- | --- | --- |
| Sandbox drive (`world.sandbox`) | 21.48 ms (33) | 22.36 ms (36) | 15.80 ms (4) | 15.90 ms (6) |
| Mission 1 (`m1`) | 14.98 ms (45) | 15.42 ms (58) | 11.60 ms (4) | 11.60 ms (5) |

The web holds 60 fps in both scenes. Native Mission 1 runs none of this (it has no foliage), so its change is load on the shared machine. The native sandbox misses 60 fps on main as much as here: its slow frames are terrain streaming, which the stream budget (PR 315) fixes. With PR 315 merged in, this branch's native sandbox p99 is 13.56 ms with no frame over 16.7 ms, and Mission 1's is 11.75 ms. The web build is 6.92 MB gzip, measured locally on the merged tree without wasm-opt as CI does (6.88 MB on main before grass), against the 7.0 MB budget.

### Parameters

--8<-- "reference/generated/worldgen.md"

### Budgets and determinism

| Budget (06b §7) | Target | Measured (M1 Pro, `cargo run --release -p fate-world --example worldgen_bench`) |
| --- | --- | --- |
| Generate one LOD 0 chunk, native, one thread | ≤ 2 ms | 0.46 ms median, 0.51 ms p95 |
| Generate one LOD 0 chunk in a cave district (FATE-133) | ≤ 2 ms | 0.95 ms median, 1.27 ms p95 (`cave_stats`) |
| Generate the spawn region (512 m radius) on the job pool | ≤ 3 s | 0.16 s for 1,736 chunks on 10 threads |
| 64-chunk hash, native = wasm | equal | equal (`tests/cross_platform.rs`, seeds 1 to 3) |

The `perf` CI job checks `[world] gen_chunk_ms` and `spawn_region_s`. The generator uses only `+ − × ÷`, `floor`, `sqrt` and `libm` on `f32`, with hand-rolled noise (`noise.rs`: 2D gradient noise, fBm, ridged fBm, 3D value noise) rather than the `noise` crate. `tests/cross_platform.rs` holds the golden hashes of a 4 × 4 × 4 block at spawn for three seeds, and of 16 cave chunks (FATE-133), checked natively and in Node on wasm32.

## Residency

`Residency::update(world, focus)` keeps the chunks around the focus loaded. The wanted set is a quadtree over chunk columns: start from LOD 3 columns (128 m, 4 m cells) within 1,024 m, split a column into four LOD 2 children while its nearest point is within 704 m, those into LOD 1 children within 512 m, and those into LOD 0 children within 256 m. Every number is in `data/residency.ron`. Distance is horizontal. The result tiles the ground with no gaps or overlaps (unit test). Each column loads only the layers that `ChunkSource::surface_layers` says can hold the surface. LOD 0 columns within `sync_m` also load the cave layers under them (`ChunkSource::deep_layers`, [Caves](#caves-fate-133)), outside the cap.

![Residency wanted set around the origin: LOD 0 inside 256 m, LOD 1 to 512 m, LOD 2 beyond](../assets/img/world/fate-26-residency.svg)

*The wanted set as FATE-26 drew it, before the fourth level: since FATE-128 the far ring is LOD 3 beyond 704 m.*

**The fourth level (FATE-128).** The far ring used to be drawn as LOD 2 (2 m cells) out to 1,024 m. Through the fog, 2 m cells past about 700 m are finer than the view can show ([ADR 0015](../adr/0015-terra-concepts.md)), so `lod3_from_m` splits the far ring **for drawing**: LOD 2 inside 704 m, LOD 3 beyond. One LOD 3 column replaces four LOD 2 columns, with a quarter of their triangles.

Residency keeps two sets. The **wanted set** is what the simulation loads, counts towards the cap and evicts: LOD 2 out to the far ring, exactly as before the split. The **draw set** (`Residency::drawn`) is the same with the split. Its LOD 3 chunks load as extras once the wanted set is all in, on top of the cap, and residency evicts them itself when they leave the draw set. `WorldData::sample` reads LOD 0 to 2 only (`SIM_MAX_LOD`). So nothing the simulation reads, and no chunk it loads or evicts, depends on the split, and every golden replays as it did (`the_split_leaves_the_simulations_chunks_alone` walks a focus across the world with a small cap and compares the loaded LOD 0 to 2 chunks update by update). The split applies only when `lod3_from_m` lies between the middle and the far ring, so scenes that shrink the rings (`[64, 64, 64]` in the tests) are as they were. Skirts close the seams between levels as they do between the others, and the client's stand-in (`standing_in`) covers a chunk changing level with its coarser parent or finer children until the new mesh is ready.

| Around spawn, cap lifted, drawn | LOD 2 to 1,024 m | LOD 3 from 704 m | Change |
| --- | --- | --- | --- |
| Chunks drawn, seeds 1 / 2 / 3 | 2,691 / 2,665 / 2,775 | 2,317 / 2,334 / 2,434 | −14 %, −12 %, −12 % |
| Far-ring chunks (LOD 2 + 3), seed 1 | 812 | 324 + 114 | −46 % |
| Far-ring triangles, seed 1 | 1.52 M | 0.63 M + 0.27 M | −41 % |
| Chunks drawn at the settlement, seed 3 (the hilliest) | 3,689 | 3,219 | −13 % |

*`cargo run --release -p fate-world --example far_lod_stats`. The columns compare what is drawn with and without the split. Triangles are of every drawn chunk's render mesh, not only those in view; the numbers in view are in [ADR 0015](../adr/0015-terra-concepts.md#the-fourth-level-fate-128). Memory goes up a little rather than down: the wanted set still holds its LOD 2 chunks for the simulation, and the LOD 3 extras (about 110 to 180 chunks, 72 KB each) come on top.*

- **The synchronous ring** (FATE-124): every wanted chunk whose column is within `sync_m` (96 m) of the focus loads on every call, whatever the budget. That ring covers everything physics reads: the collider radius (48 m), its free margin (8 m), the neighbour chunks the collider meshes need (32 m) and the refresh distance (4 m), 92 m in all. So the simulation never depends on how fast the rest loads. `tests/terrain_stream.rs` drives flat out with every chunk loaded and with nothing beyond the ring, and gets the same hashes. A probe moving at 140 km/h always has a live collider under it.
- **The rest** loads within a time budget on the clients (FATE-128): `client_budget_ms` in `data/residency.ron`, 3 ms natively and 2 ms on the web (where it also shares the frame's streaming deadline), and at most `loads_per_update` (64) per call. Far chunks are built on the job pool, a batch the pool's size at a time, while the clock allows; nearest first, with chunks in the camera's view ahead of those behind it (`Residency::view_dir`, a distance key of $d\,(1 - 0.4\,\max(0, \hat v \cdot \hat t))$). These chunks only feed rendering. Headless runs and servers set no budget and load as before. `update_sync` loads the ring alone; scenes prime with it, so the first frame does not wait for the 1 km set.
- **The wanted set's refresh is budgeted too.** A new column's layers come from sampling the generator, which costs much more in the open world (roads, shaping). With a budget, a refresh works out the layers of new columns beyond the synchronous ring only within the budget (`LayerSlice`: only the generator's time counts, not the walk over cached columns). The rest wait in a list, which later updates work through within their budgets without walking the set again. Once they are all in, the set is refreshed once more, where the refresh that left them was, so no new columns come into range. A column left for later counts as one surface chunk towards the cap, so the walk stops about where it will when it is in. The ring's layers are always worked out at once, so physics never waits.
- **The draw set's layers stay cached.** The wanted set never asks for the LOD 3 columns, or for the LOD 2 ones past its cap, so the draw set keeps the layers of the columns it draws from one refresh to the next. Asking the generator for all of them again had cost the web client 13 ms every 4 m.
- The wanted set is recomputed only when the focus has moved more than 4 m since the last time, or the cap is exceeded. While loads are pending, the same list is worked through. Re-scanning the 1 km set every update while a budgeted loader caught up had cost the web client most of each frame.
- Chunks that leave the wanted set stay cached. When more than 3,000 (`cap`) are resident, plus the cave layers wanted under the focus (`Residency::limit`), the least recently wanted are evicted (LRU).
- Every change goes to the world's event stream, drained with `WorldData::drain_events`: `Loaded`, `Dirty` and `Evicted`.

### Streaming within a frame (FATE-128)

Driving across the open world loads a row of chunks every few metres. Before the budget, one update could build the synchronous ring and 64 far chunks at once, work out the layers of every new column, and load the LOD 3 extras. That made 13 to 22 ms of `terrain_pre` in the worst frames, and the sandbox drive ran at a p99 of 17 to 18 ms of main-thread time on the web.

Each update now loads the ring, then far chunks only within the budget, and the refresh works out new columns within it too. The table compares main (`731656a9`) with this branch, each the median of three runs of `fate-client-native --perf-capture` and `scripts/perf-web.mjs` (headless Chromium, WebGPU) on an M1 Pro. Each figure is the p99 frame (native: the larger of CPU and GPU time; web: main-thread time), with frames over 16.7 ms in brackets.

| Scene | Native before | Native after | Web before | Web after |
| --- | --- | --- | --- | --- |
| Sandbox drive (`world.sandbox`) | 24.47 ms (64) | 13.57 ms (0) | 17.30 ms (26) | 11.50 ms (0) |
| Mission 1 (`m1`) | 14.93 ms (40) | 11.72 ms (1) | 11.60 ms (3) | 10.50 ms (2) |

In a `--features perf` web run, the sandbox drive went from 1,171 refreshes in 30 s (when the retry walked the whole set at the moving focus) to 68, about one per 4 m. Mission 1 replays exactly as before: headless runs set no budget, so no golden moves. Its p99 goes down with the rest.

### Bodies outside the collider ring (FATE-139)

Terrain colliders exist only around the focus bodies, so before FATE-139 a loose dynamic body
anywhere else (a crate, broken-off debris, a salvage pickup, a parked vehicle that LOD does not
manage) fell through the ground. Mission 2's pipe depot, 480 m from the player, found it.

Now `terrain_pre` ends by holding them (`terrain::Held`): a dynamic body with no live LOD 0
collider in its chunk column, at or below it, is put to sleep at the pose it had when first held, a
world position, so the floating origin does not drift it. If anything wakes it while it is still
unsupported (a vehicle's controller pushes its parts every tick), it goes back to that pose. Once a
collider is live under it (the player came near, so residency and colliders followed), it is let
go. Soil clumps are left out: they re-voxelise at their lifetime cap anyway.

```mermaid
flowchart LR
  tick["terrain_pre: edits, residency, collider swaps"] --> check{"a live collider in the body's column, at or below it?"}
  check -->|"no"| hold["held: asleep at its first pose (a world position)"]
  check -->|"yes, and it was held"| go["let go: woken where it is"]
  check -->|"yes"| free["simulated as usual"]
  hold -->|"woken (a push)"| back["back to the held pose"]
```

`tests/hold_unsupported.rs` places a crate, a debris chunk and a parked pickup 500 m from the
player. After 10 minutes (36,000 ticks):

| Body | Height at the start | After 10 minutes | When the player arrives |
| --- | --- | --- | --- |
| Crate (0.6 m) | 4.550 m | 4.550 m | 4.550 m, resting |
| Debris chunk (0.3 m) | 4.400 m | 4.400 m | 4.400 m, resting |
| Parked pickup frame | 5.237 m | 5.237 m (within one tick's push, under 1 mm) | 5.164 m, settled on its springs |

The hold is a step of `terrain_pre`, not a system of its own: adding a system to the fixed
schedule reordered systems that have no order between them and changed `test_dig_drive`'s hashes,
although no body was held there. As a step, every golden replay is unchanged.

### The cap: 3,000 chunks (decided in FATE-28)

FATE-26 found that its placeholder terrain wanted 3,794 chunks, more than the cap. On the generated world the full rings want **2,665 to 2,829 chunks** (seeds 1 to 5, `cargo run --release -p fate-world --example residency_memory`), because LOD 1 and 2 columns mostly fit in one layer. So the cap stays at **3,000**, which holds the full rings with 6% to spare. When a rugged world wants more, the farthest chunks are dropped first.

![Resident terrain memory at caps from 1,000 to 5,000: at 3,000 about 400 MB, under the 512 MB target](../assets/img/world/fate-28-memory.svg)

| Per chunk | Size | Measured how |
| --- | --- | --- |
| Samples (two 33³ arrays) | 70 KB | exact |
| Render mesh (GPU: 32-byte vertices, 4-byte indices) | 53 to 56 KB | meshing every wanted chunk |
| Collider (only within 48 m of a body) | about 165 KB | 82 bytes per triangle, an estimate (Rapier does not report memory) |

At the cap, samples and meshes take \(3000 \times (70 + 56)\) KB = 369 MB, and 200 collider chunks (a busy scene) add 33 MB: about **400 MB**. That is under the target of half the 1 GB memory budget (`[mem] runner_rss_mb`), and far under the 4 GB wasm32 limit. About 10% of wanted chunks are uniform (no surface). Storing those compactly would save about 25 MB; it isn't worth doing yet.

## Saves

Solo world saves (FATE-47) are on their own page, [World persistence](world-persistence.md): per-chunk edit logs of 16-byte records, compacted into these snapshots.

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
| `persist.rs` | world saves: edit records, `WorldStore`, the memory and file stores, journal and loading (FATE-47) |
| `source.rs` | `FlatSource`, `LayeredFlatSource`, `TestTerrain`: simple sources for tests |
| `worldgen.rs` | `Generator`, `WorldgenParams`, `PrefabPlacement`, `Biome` |
| `noise.rs` | hand-rolled 2D gradient noise, fBm, ridged fBm, 3D value noise |
| `prefab.rs` | `PrefabDef` from `data/prefabs/*.ron` |
| `examples/worldgen_bench.rs`, `worldgen_map.rs`, `residency_memory.rs` | the generation numbers, maps and memory chart on this page |
| `mesher.rs` | `MeshInput`, `surface_nets`, skirts, blend data |
| `mesh_queue.rs` | `MeshQueue`: meshing jobs on the job pool |
| `benches/mesh.rs` | the meshing benchmark behind the `[world]` perf budgets |
| `client/src/terrain_view.rs` | the clients' `terrain.*` scenes and `GameTerrainView`: residency, queue, mesh swaps, collider tint |
| `colliders.rs` | `ColliderManager`, `SwapMode`, `SwapRecord` |
| `tuning.rs` | `EditTuning` from `data/terrain_edits.ron` |
| `game/src/terrain.rs` | the `Terrain` resource and systems: edits, colliders, clumps, replay events |
| `game/src/scenarios/dig_drive.rs` | `test.dig.drive` |
| `game/examples/dig_bench.rs` | the collider and dig-spike numbers on this page |
| `examples/terrain_bench.rs`, `examples/residency_map.rs` | the numbers and the map on this page |
