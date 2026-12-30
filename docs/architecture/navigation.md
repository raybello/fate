# Navigation: the navmesh

Enemy swarms walk on a **navmesh**: convex polygons laid over the ground, built from the voxel terrain. It is a Rust reimplementation of the ideas in Recast (build) and Detour (queries, crowd), with no C++ dependency, so native, the servers and wasm run the same code and get the same bits (FATE-126, owner decision of 2026-12-27).

| Part | Where | State |
| --- | --- | --- |
| Tiled build from the terrain | `fate_world::nav` | [Below](#the-build) |
| Path queries | `nav::NavMesh`, `nav::NavQuery` | [Below](#path-queries) |
| Dynamic tiles | `nav::NavTiles` | [Below](#dynamic-tiles) |
| Structures and doors | `nav::Obstacle`, `fate_game::structure` | [Below](#structures-and-doors) |
| Crowd | `nav::Crowd` | [Below](#crowd) |
| The Hollow on the navmesh | `fate_game::ai::swarm` | [Below](#the-hollow-on-the-navmesh), on since 2026-12-29. A flag puts them back on the [flow-field grid](ai.md#nav-grid-and-flow-fields) |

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

## Path queries

`NavMesh` holds the loaded tiles and links them. Where two polygons open onto the same tile side, they are linked over the stretch they share if their heights are within `max_climb_m` at either end of it. Replacing a tile relinks it and its four neighbours, nothing else.

A `PolyRef` names a polygon by slot, salt and index. The salt changes whenever the slot is refilled, so a reference into a rebuilt tile is refused instead of naming the wrong polygon.

```mermaid
flowchart LR
  p["two positions"] -->|"nearest"| n["NavPoints"]
  n -->|"NavQuery::find_path<br/>A* over polygons"| c["corridor:<br/>polygons to cross"]
  c -->|"straight_path<br/>string pulling"| k["corners to walk to"]
  n -->|"raycast"| r["clear, or the wall<br/>and its normal"]
```

![A corridor and the string pulled through it](../assets/img/world/fate-126-path.svg)

*`cargo run --release -p fate-world --example nav_path_svg`. The search looked at 104 polygons.*

- **Search.** A* enters each polygon at the middle of the first portal that reaches it. The estimate is the straight distance × 0.999. If the goal is out of reach, or the node limit runs out, the path leads to the reached polygon nearest the goal and `complete` is false. Equal costs are settled by node number, so the answer is the same on every machine.
- **String pulling.** The funnel algorithm: walk the corridor's portals, narrowing a left and a right side from the last corner, and turn where one crosses the other. The result is the shortest line *inside the corridor*, which can bend at a tile side when a slightly different corridor would be straighter. The [crowd](#crowd) smooths those out.
- **Ray.** Follows a straight line from polygon to polygon and stops at the first wall. It is how an agent asks "can I go straight there?".
- **No off-mesh links.** Ramps up to 40° are ordinary polygons, and doors are [areas](#structures-and-doors), so nothing needs one yet.

!!! example "Worked example"
    An agent 10 m from each side of a 2 m thick wall whose end is 10 m along it (`tests/nav_query.rs`). Brushing the wall's corners would take \(2\sqrt{9^2 + 10^2} + 2 = 28.9\) m; turning square 1 m clear of them takes \(2\sqrt{8^2 + 11^2} + 4 = 31.2\) m. The path is 30.5 m.

Positions are metres from the chunk given to `NavMesh::set_origin`, the sim's floating origin. Moving it changes no tile.

## Dynamic tiles

`NavTiles` keeps the tiles around the players current while the ground changes. Its owner passes it the world's `ChunkEvent`s and calls `tick` once per sim tick.

```mermaid
sequenceDiagram
  participant W as WorldData
  participant N as NavTiles (sim thread)
  participant J as job pool
  W->>N: ChunkEvent: loaded, dirty or evicted
  Note over N: queue the 3 × 3 tiles that read the chunk
  N->>N: tick T: copy the nearest changed tile's samples, hash them
  alt same hash as its last build
    N->>N: skip it
  else changed
    N->>J: build
    J-->>N: done, whenever
    N->>N: tick T + 4: swap the tile in, relink its neighbours
  end
```

- **Fixed latency.** A tile joins the mesh exactly `latency_ticks` after its samples were taken, and `tick` waits for it if it must. The mesh on any tick therefore depends only on the terrain, not on how fast the workers are.
- **Only what changed.** A chunk event names a whole chunk, but most digs move no sample that a neighbour reads. The hash check drops those, so a hole in the middle of a tile rebuilds one tile and a hole on its side rebuilds two (`tests/nav_stream.rs`).
- **Time slicing.** At most `per_tick` builds start per tick (one), and at most twice that many are checked. Changed tiles come before new ones, and near before far. An edit that lands during a build queues the tile again, so steady digging merges into fewer builds.
- **Following.** Tiles within `radius_m` (80 m) of any player are kept. Those in the next `margin_m` stay if they were already there, so standing on a boundary does not rebuild anything.
- **Stale paths.** `tick` returns the tiles that changed. References into them are refused from then on, so an agent notices and asks for a new path.
- **Threads.** In the single-threaded web build the job pool runs a build inside the tick that starts it. The result still joins on the same tick as everywhere else.

`prime` builds everything at once, for scene starts.

## Structures and doors

Walls, ramps, fences and garages are not voxels. The navmesh reads their convex hulls: `NavTiles::place` puts a structure in, `lift` takes it out, and both queue the tiles it touches, as a dig does. From there everything is the same: the hash check, one build a tick, four ticks until it counts.

![Open ground, a yard with its door shut, and with it open](../assets/img/world/fate-126-structures.svg)

*`cargo run --release -p fate-world --example nav_structures_svg`. Grey: structures. Blue: level ground. Green: polygons that rise off it, here onto the ramp and its platform. Red area: a shut door. Red line: the way from west to east.*

```mermaid
flowchart LR
  P["structure::spawn,<br/>spawn_shapes, remove"] --> E["Structure entity<br/>and its hulls"]
  E -->|"new or gone"| N["NavTiles::place, lift"]
  N -->|"queue the tiles it touches"| B["tile build"]
  D["Door.open"] -->|"every tick"| S["NavMesh::set_door"]
  S -->|"no rebuild"| M["NavMesh"]
  B -->|"4 ticks later"| M
```

- **Into the floors, not the SDF.** A fence 5 cm thick would fall between samples 0.5 m apart. Instead, every cell a hull reaches into gets the hull's own height range in that cell, cut out of the air above the terrain's floors, as Recast does with triangles. Anything thinner than a cell therefore still blocks it.
- **Tops are floors.** The hull's top becomes a floor with the same rules as ground: at most 40°, with headroom, and 1 m from its edges. That is all a ramp needs. Under a roof the ground stays walkable if there is headroom.
- **Doors are areas.** The floor under a shut door, and 0.6 m around it, gets polygons of its own that carry the door's id. `set_door` flips them: while it is shut no path, ray or step leads in, and its edge counts as a wall. Nothing is rebuilt, so a door costs nothing to move. One standing in it can still walk out.
- **In the game**, `ai::swarm` follows every `Structure` entity. A door is a way through only while it is fully open, because a swinging one still hits what is under it.

!!! example "Worked example"
    A wall 0.2 m thick at x = 8.0 to 8.2 lies in the cells from 8.0 to 8.5. The mesh stops 1.0 m from those cells, so at x = 7.0 and 9.5: 2.5 m for a 0.2 m wall. A doorway needs to be 2 m wide plus up to a cell on each side to keep a strip of mesh in it. The garage bay's does.

## Crowd

`nav::Crowd` walks many agents at once, after Detour's `dtCrowd`. The owner gives each agent a `Goal` (a point, a velocity or nothing) and calls `update` once per sim tick.

![Two groups of 30 changing sides through a gap](../assets/img/world/fate-126-swarm.svg)

*`cargo run --release -p fate-world --example nav_swarm_svg`: two groups of 30 change sides through a 6 m gap and past five pits.*

```mermaid
flowchart LR
  r["recover<br/>stale polygons"] --> p["plan<br/>8 searches a tick,<br/>first come first served"]
  p --> s["steer<br/>next corner,<br/>push from the crowd"]
  s --> a["avoid<br/>29 candidate velocities,<br/>lowest cost wins"]
  a --> m["advance<br/>part overlaps,<br/>slide along the mesh"]
```

- **Corridor.** Each agent keeps the polygons between it and its goal, and updates the front as it crosses them, so it searches again only when the goal has moved `repath_m`, the path went stale or was partial, or it was shoved out of its corridor and the way back is a detour. Every `optimise_ticks` it tries a ray to the corner after next and cuts the corridor short if that is clear.
- **Avoidance.** An agent looks at its nearest `neighbours` within 7 m. Candidates are the wanted velocity, nine headings within 90° of its way at three speeds, and a stop; never backwards, or oncoming traffic would herd it along. Two walkers each take half of a dodge, and one standing still takes none.
- **Contact.** Three rounds push overlapping agents apart, then each slides along the mesh, so nobody leaves it.

A candidate \(v\) costs

$$ w_{want} \frac{\lVert v - v_{want} \rVert}{s} + w_{keep} \frac{\lVert v - v_{now} \rVert}{v_{max}} + w_{hit} \left( \frac{1}{0.1 + t} - \frac{1}{0.1 + h} \right) $$

where \(t\) is the time to the first collision, at most the horizon \(h\), and \(s\) is the wanted speed, at least a fifth of \(v_{max}\).

!!! example "Worked example"
    A Skitter (\(v_{max} = 14\) m/s, \(h = 0.8\) s) runs at full speed at something it will hit in 0.3 s. Carrying on costs \(0.35 \times (1/0.4 - 1/0.9) = 0.49\). Turning 22.5° is a change of \(2 \sin 11.25° = 0.39\) of its speed, and costs \(2.0 \times 0.39 + 0.6 \times 0.39 = 1.01\) even if it clears the obstacle, so it carries on. At 0.15 s carrying on costs \(0.35 \times (1/0.25 - 1/0.9) = 1.01\), and from there it turns.

An agent that shares its goal with many others stops where the crowd around the goal lets it, up to a few metres short.

## The Hollow on the navmesh

`nav.navmesh` in `data/enemies/hollow.ron` moves the Skitters from the flow-field grid to the navmesh. It is **on**: the owner approved it, with the golden replays it moves, on 2026-12-29. Brains, senses, attacks and spawns are the same either way; Wasps fly and do not use it.

![60 Skitters walking around pits to a parked pickup](../assets/img/world/fate-126-navmesh-swarm.gif)

*`fate-client-native --nav-capture <dir>`: 60 Skitters on the Mission 2 map, with five pits dug in their way.*

```mermaid
flowchart LR
  T["terrain_pre<br/>Terrain::changed"] -->|chunk events| N["NavTiles<br/>around chased players"]
  B["hollow_tick: brains"] -->|"chase, return: a point<br/>pace, close in: a velocity"| S["ai::swarm"]
  N --> S
  S -->|Goal| C["Crowd::update"]
  C -->|position, velocity| D["Drone and its body"]
```

- **Tiles** stream only around players with a Skitter within `give_up_m`, so a world with no fight builds nothing. If no worker has started on a tile by the tick it is due, the sim builds it itself, so a pool busy streaming terrain cannot stall a tick.
- **Goals.** A Skitter chases its intercept point when the way there is clear, else the vehicle. Pacing beside a vehicle, it gives the crowd a velocity instead.
- **Off the mesh** (beyond the 80 m of tiles, on ground too steep, or before its tile is built) a Skitter moves straight, as without the navmesh, and joins the crowd when it is back on it.
- **Scenes without voxel terrain** (the flat test tracks) build their tiles from rays onto the ground colliders.
- **Floating origin.** When it shifts, the mesh, the crowd and the drones shift with it.
- **Web.** The navmesh adds 0.089 MB gzipped (0.234 MB raw) to the web client, flag on or off.

### Golden replays it moved

Turning it on moved 3 of the 22 replays, re-recorded with it. Hashes are taken every 60 ticks, so the first difference is somewhere in the 60 ticks up to the one listed.

| Replay | First hash that differs |
| --- | --- |
| `test_abilities_storm_host` | tick 60 |
| `test_hollow_gunfight` | tick 60 |
| `test_hollow_nest` | tick 420 |

### Known limits

- Only `Structure`s are in the mesh on voxel terrain. Other colliders that are not voxels (prefabs, cargo, parked vehicles) are not. The grid reads them, because it casts rays.
- On the flat test tracks, whose tiles come from rays, a structure is only in the tiles built after it went up, and its doors do not count.
- A path does not get shorter when a door opens or a wall goes: a walker with a complete path keeps it until its goal moves 2 m. One without a way in looks again every 15 ticks.
- There is no building mode yet. `structure::spawn_shapes` and `remove` are what it will call.
- A route may not leave the streamed tiles, so a wall that can only be passed more than 80 m from the player stops the pack.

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
| `stream.radius_m`, `margin_m` | 80, 24 | Tiles kept around a player |
| `stream.per_tick`, `latency_ticks` | 1, 4 | Builds started per tick, ticks until used |
| `crowd.paths_per_tick`, `path_nodes` | 8, 1024 | Searches per tick, polygons each may look at |
| `crowd.repath_m`, `repath_ticks` | 2, 15 | Goal movement that needs a new path, ticks between an agent's searches |
| `crowd.optimise_ticks` | 10 | Ticks between tries at a shorter corridor |
| `crowd.neighbours`, `horizon_s` | 6, 0.8 | Whom to avoid, how far ahead |
| `crowd.w_want`, `w_keep`, `w_hit` | 2.0, 0.6, 0.35 | Avoidance costs |
| `crowd.gap_m`, `push_mps` | 0.6, 4 | Space agents keep, the most it pushes |

![Polygons around a crater](../assets/img/world/fate-126-navmesh-crater.jpg)

*The 40° rule at work: a crater's walls are too steep, so the mesh stops at its rim, and the flat floor is a patch of its own.*

## Determinism

The build up to the polygons is integer maths, apart from the slope and wall-error tests; those and the detail mesh use only `+ − × ÷`, `sqrt` and `ceil`. Loops are bounded, ties break on indices, and there are no hash maps. `tests/cross_platform.rs` holds golden hashes of four tiles, of the paths across them and of 240 ticks of a crowd on them, checked natively and in wasm.

`TileInput` owns its samples, so tiles build on workers and are swapped in on a fixed tick ([above](#dynamic-tiles)).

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

The same bench asks for 200 routes of 100 to 200 m across 256 × 256 m of hills with 169 steep pits (2,087 polygons). The median search looks at 237 polygons.

| Query | Native | wasm | CI budget (native / wasm) |
| --- | --- | --- | --- |
| Route, median | 0.020 ms | 0.034 ms | 0.08 / 0.15 ms |
| Route, slowest | 0.22 ms | 0.31 ms | 1.0 / 1.5 ms |
| `nearest` | 0.14 µs | 0.21 µs | |
| `raycast`, 20 m | 0.36 µs | 0.64 µs | |

Digging without a pause costs the sim's thread this much per tick, tile swaps and sample copies included (600 ticks, a 1.5 m bite every 4th, moving at 6 m/s, 310 tiles built):

| `NavTiles::tick` | Native (builds on workers) | wasm (builds in the tick) | CI budget |
| --- | --- | --- | --- |
| Median | 0.24 ms | 0.51 ms | |
| Longest | 0.33 ms | 0.77 ms | 1.5 / 3.0 ms |

A crowd chasing one target that runs at 12 m/s around a 60 m square costs this much per tick (1,200 ticks, one core):

| `Crowd::update` | Native, mean / p99 | wasm, mean / p99 | CI budget, mean (native / wasm) |
| --- | --- | --- | --- |
| 24 agents | 0.07 / 0.11 ms | 0.12 / 0.16 ms | 0.3 / 0.5 ms |
| 200 agents, before the savings listed below | 1.12 / 1.22 ms | 1.53 / 1.68 ms | 4.0 / 5.0 ms |

A yard like the one [above](#structures-and-doors), five hulls and a door over four tiles, takes a tile's build from 0.33 to 0.47 ms (median, native).

The acceptance test runs on the **activity server** (`ActivityServer`, so `SimHost::headless`), with one player connected, inputs coming in and snapshots going out. 200 Skitters on the Mission 2 map, starting 50 to 78 m around the pickup, add this much to a server tick (`cargo run --release -p fate-server-activity --example swarm_bench`; each tick's fastest of three runs). It counts the snapshots with 200 drones in them too:

| 200 Skitters, whole AI | Mean | p99 | CI budget, mean | Whole server tick, mean |
| --- | --- | --- | --- | --- |
| Pickup parked | 1.06 ms | 2.58 ms | | 1.31 ms |
| Pickup driving in a circle | 1.11 ms | 1.75 ms | **3.0 ms** | 1.40 ms |

All 200 walk the navmesh to the end, and all reach the parked pickup (within 12 m of it). Offline, before the benchmark moved to the server, the navmesh took 0.96 and 1.00 ms and the flow-field grid 0.45 and 0.51 ms, but on the grid only 175 reached it.

Offline, the navmesh took 1.74 and 1.69 ms before these changes, which alter no result (all golden replays and the crowd's hash stayed the same):

- **Reach rays.** A Skitter asks whether the vehicle is in reach every tick. It now casts the ray only if the ray's box touches the box around one of the vehicle's parts.
- **Avoidance.** A candidate velocity is dropped as soon as it costs more than the best so far. Neighbours are looked for within 3.3 m first, and farther out only if that finds fewer than `neighbours`. Agents on the same polygon share its walls.
- **Crowding.** Skitters in the crowd skip the grid's own push, which compared every pair and whose result was not used.
- **Tile copies.** The generated layers of a chunk column are kept. Asking the generator again for nine columns took about 1.4 ms, on the ticks that copied a tile.

Path searches are about 3% of the time, so spreading them over ticks or sharing them would save little.

CI's `perf` step runs the bench natively and as wasm32-wasip1 under Node, and checks both against `[world] nav_*` in `perf-budgets.toml`.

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
