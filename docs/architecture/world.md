# world

!!! abstract "Status: voxel data layer (FATE-26)"
    `fate-world` now holds the terrain data: 16 m chunks of 32³ cells (0.5 m voxels), a quantised signed distance field with a material per sample, the edit model, chunk residency with three LOD rings, and chunk save records. Meshing still uses the Phase 0 naive surface nets through a debug preview; production meshing is FATE-27, generation FATE-28, edits in play and colliders FATE-29 ([Phase 1 §5–§8](../specs/phase1.md)). `MeshData` (FATE-17) and the FATE-18 threading spike (`sdf`, `surface_nets`, `bench`; see [Threading](threading.md)) are unchanged.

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
  events --> mesh["meshing (FATE-27)"]
  events --> col["colliders (FATE-29)"]
  voxels --> save["serial::encode<br/>RLE + zstd"]
```

![The test terrain in the native client: grass over dirt, the asphalt road, the concrete pad, a crater, a trench and a rock pile](../assets/img/world/fate-26-terrain.jpg)

*`fate-client-native --scene terrain.test` (Metal, M1 Pro). The light lines are cracks between chunks left by the Phase 0 naive mesher, which has no neighbour data; FATE-27 replaces it.*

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

![Close-up: a 5 m crater exposing dirt and a copper vein, a trench of fourteen 1 m shovel digs, and a 3 m rock pile](../assets/img/world/fate-26-crater.jpg)

*`--scene terrain.crater`. Hard material edges and cracks are the debug preview; FATE-27 adds blend weights and seamless meshing.*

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
| `preview.rs` | debug meshes for the `terrain.*` client scenes |
| `examples/terrain_bench.rs`, `examples/residency_map.rs` | the numbers and the map on this page |
