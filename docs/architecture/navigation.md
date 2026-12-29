# Navigation: the navmesh

Enemy swarms walk on a **navmesh**: convex polygons laid over the ground, built from the voxel terrain. It is a Rust reimplementation of the ideas in Recast (build) and Detour (queries, crowd), with no C++ dependency, so native, the servers and wasm run the same code and get the same bits (FATE-126, owner decision of 2026-12-27).

| Part | Where | State |
| --- | --- | --- |
| Tiled build from the terrain | `fate_world::nav` | This page |
| Path queries, dynamic tiles, crowd | | Next PRs of FATE-126 |
| The Hollow on the navmesh | `fate_game::ai` | Last PR, behind a flag. Until then they use the [flow-field grid](ai.md#nav-grid-and-flow-fields) |

![The navmesh following a tunnel as it is dug](../assets/img/world/fate-126-navmesh-dig.gif)

*`fate-client-native --nav-capture <dir>`: tiles rebuild as the tunnel is dug. Cyan lines are edges between polygons and tiles, orange lines are walls and drops. `fate-client-native --nav --scene <scene>` shows the overlay in any scene with voxel terrain.*

## Tiles

One tile is one **chunk column**: 16 × 16 m, every loaded layer. An edit therefore touches the tile it is in, plus any neighbour whose border it reaches.

```mermaid
flowchart LR
  subgraph around["what one tile reads"]
    direction TB
    n["3 × 3 chunk columns,<br/>all layers"] --> b["its own 32 × 32 cells<br/>+ 5 border cells per side"]
  end
  around --> t["NavTile<br/>polygons + detail mesh"]
  t --> e["edges on the tile's side<br/>are portals: PORTAL | side"]
```

The border is the agent radius in cells, rounded up, plus 3. Both sides of a tile boundary compute the same floors there from the same samples, so walls line up across it. A neighbour that is not loaded counts as no ground, and the tile is built again when it arrives.

Positions in a tile are integers: x and z in cells (0.5 m, one voxel), y in 1/16 m from the tile's lowest layer. `NavTile::origin` is a `WorldPos`, so tiles are exact anywhere in the world and ignore the floating origin.

## The build

```mermaid
flowchart LR
  sdf["TileInput<br/>SDF columns"] --> field["Field<br/>floors, clearance, slope,<br/>connections"]
  field --> erode["erode<br/>by the agent radius"]
  erode --> reg["regions<br/>monotone partition"]
  reg --> con["contours<br/>walk, simplify"]
  con --> poly["polygons<br/>triangulate, merge, link"]
  poly --> det["detail mesh<br/>heights within 0.15 m"]
```

| Stage | What it does | Against Recast |
| --- | --- | --- |
| **Floors** (`nav::field`) | A cell's column is the mean of its four corner columns. Solid to air is a floor, at the interpolated zero | Recast rasterises triangles into spans. The SDF already is a voxelisation, so heights are exact and no mesh is needed |
| **Filters** | A floor is walkable if its slope and headroom allow it; two cells connect if the step is at most `max_climb_m` and there is room to pass | The same rules, without the ledge filter, which corrects for span rounding |
| **Erosion** | Clears floors closer to a wall or drop than the agent radius, by a two-pass chamfer distance | `rcErodeWalkableArea`, which starts only from straight neighbours and so passes corners closer |
| **Regions** (`nav::regions`) | Row by row, a run of cells joins the region above only if each touches nothing else | `rcBuildRegionsMonotone`. No holes and no overlaps, so contours need no hole merging. Small regions are dropped, never merged |
| **Contours** (`nav::contour`) | Walks each region's outline and keeps the corners where the region across changes, then the wall corners that stray over `edge_error_m` | `rcBuildContours`. Corner heights are the mean of the floors that meet there, not the highest |
| **Polygons** (`nav::poly`) | Cuts ears shortest first, merges across the longest shared edge while the result is convex with at most 6 vertices, then links shared edges | `rcBuildPolyMesh`. Extra vertices on tile sides stay |
| **Detail** (`nav::detail`) | Splits edges, then adds the worst interior sample until none is off by more than `detail_error_m` | `rcBuildPolyMeshDetail`, with edge flips for the Delaunay step |

### Slope

The surface normal is the SDF's gradient \(\nabla d\) at the floor. The floor is walkable when

$$ \frac{\partial_y d}{\lVert \nabla d \rVert} \ge n_{\min}, \qquad n_{\min} = 0.766 = \cos 40^\circ. $$

!!! example "Worked example"
    Ground rising 0.8 m per metre: \(\nabla d \propto (-0.8, 1, 0)\), so the ratio is \(1/\sqrt{1 + 0.64} = 0.781\), and it is walkable (38.7°). At 0.9 m per metre it is \(1/\sqrt{1.81} = 0.743\), and it is a wall (42°). `tests/nav.rs` checks both.

### Erosion

Distances count 2 per straight step and 3 per diagonal, starting at 0 in every cell that touches a wall or a drop, corners included. Floors under \(\lceil 2r / c \rceil\) are cleared, for radius \(r\) and cell \(c\). With \(r = 0.6\) m and \(c = 0.5\) m that is \(\lceil 2.4 \rceil = 3\): two rings of cells go, so the mesh starts 1.0 m from the wall. Simplifying a wall may move it by up to `edge_error_m` = 0.4 m, which leaves the agent's 0.6 m clear everywhere along an edge.

## Settings

`data/nav.ron`, compiled in. There is one agent size: the Skitter, the only ground drone.

| Field | Value | Meaning |
| --- | --- | --- |
| `agent_radius_m` | 0.6 | Kept from walls and drops |
| `agent_height_m` | 1.2 | Headroom |
| `max_climb_m` | 0.5 | Step between neighbouring cells |
| `min_normal_y` | 0.766 | cos 40°, as the flow-field grid |
| `min_area_m2` | 4 | Smaller closed patches are dropped |
| `edge_error_m` | 0.4 | How far a simplified wall may stray |
| `detail_step_m`, `detail_error_m` | 1.0, 0.15 | Detail sampling |

![Polygons around a crater](../assets/img/world/fate-126-navmesh-crater.jpg)

*The 40° rule at work: a crater's walls are too steep, so the mesh stops at its rim, and the flat floor is a patch of its own.*

## Determinism

The build up to the polygons is integer maths, apart from the slope and wall-error tests; those and the detail mesh use only `+ − × ÷`, `sqrt` and `ceil`. Loops are bounded, ties break on indices, and there are no hash maps. `tests/cross_platform.rs` holds a golden hash of four tiles, checked natively and in wasm.

`TileInput` owns its samples, so a tile can be built on a worker and committed later at a fixed tick.

## Cost

`cargo bench -p fate-world --bench nav` builds 89 tiles: 64 of hills with craters and 25 over caves. A tile's time includes copying its samples.

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json",
 "description": "Time to build one navmesh tile, measured and budget",
 "width": "container", "height": 180,
 "data": {"values": [
  {"run": "native, median", "ms": 0.48, "kind": "measured"}, {"run": "native, median", "ms": 1.5, "kind": "CI budget"},
  {"run": "native, slowest", "ms": 0.72, "kind": "measured"}, {"run": "native, slowest", "ms": 3.0, "kind": "CI budget"},
  {"run": "wasm, median", "ms": 0.58, "kind": "measured"}, {"run": "wasm, median", "ms": 2.0, "kind": "CI budget"},
  {"run": "wasm, slowest", "ms": 0.97, "kind": "measured"}, {"run": "wasm, slowest", "ms": 4.0, "kind": "CI budget"}]},
 "mark": {"type": "bar", "tooltip": true},
 "encoding": {
   "y": {"field": "run", "type": "nominal", "title": null, "sort": null},
   "yOffset": {"field": "kind"},
   "x": {"field": "ms", "type": "quantitative", "title": "ms per tile (Apple M-series)"},
   "color": {"field": "kind", "type": "nominal", "title": null}}}
```

CI's `perf` step runs the bench natively and as wasm32-wasip1 under Node, and checks both against `[world] nav_build_*` in `perf-budgets.toml`.

## Credits

The pipeline, and the structure of the contour, triangulation and merge steps, follow [recastnavigation](https://github.com/recastnavigation/recastnavigation) by Mikko Mononen. Fate's code is a rewrite in Rust, altered for SDF terrain; it is not the original software. The original's licence (zlib):

> Copyright (c) 2009 Mikko Mononen memon@inside.org
>
> This software is provided 'as-is', without any express or implied warranty. In no event will the authors be held liable for any damages arising from the use of this software.
>
> Permission is granted to anyone to use this software for any purpose, including commercial applications, and to alter it and redistribute it freely, subject to the following restrictions:
>
> 1. The origin of this software must not be misrepresented; you must not claim that you wrote the original software. If you use this software in a product, an acknowledgment in the product documentation would be appreciated but is not required.
> 2. Altered source versions must be plainly marked as such, and must not be misrepresented as being the original software.
> 3. This notice may not be removed or altered from any source distribution.
