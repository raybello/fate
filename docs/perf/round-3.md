# Round 3: the remaining one-off frames

FATE-131's third round. It takes the items [round 1](round-1.md) and [round 2](round-2.md) left,
one PR each, measured as before ([the profiler](index.md)): the median of three runs, alternated
before and after on the same machine, against the 16.7 ms p99 and missed vsyncs.

## 3a: glb preparation on the single-threaded web build

Mission 1 and Mission 2 each had one frame of about a second on the web. Preparing a glb (parse,
texture decode, mip chains) runs on the job pool natively, but the single-threaded web build has
no pool, so the "job" ran inline in the frame that first drew the model.

**Where the time goes** (`crates/render/examples/glb_cost.rs`, natively): the mip chains, not the
decoding. Building them cost about 45 ms a megatexel, for example the excavator 406 ms, the pump
station 222 ms and the source vehicle pack 565 ms. The mip builder converted every channel of every
texel through `powf` (sRGB to linear and back).

The fix has two parts:

- **Exact sRGB lookup tables.** The decode is a 256-entry table of `srgb_to_linear`. The encode
  reproduces `linear_to_srgb` byte for byte from its 255 switching points: the function is
  non-decreasing, so each point is found once by bisecting over the bit patterns of the floats in
  0 to 1, and a binary search then gives the same byte for every input. Mip building is 3 to 4
  times faster, with identical output.
- **A stepped preparation, `GlbPrep`.** It parses the structure and meshes, then decodes one image
  per step, then builds each mip level 32 rows at a time. Its result equals `GlbModel::parse`
  plus `mip_chain`. Natively the job runs it to the end; the single-threaded web build steps it
  for at most 4 ms a frame (`GLB_SLICE_BUDGET_MS`), and the model shows in primer grey until it is
  ready, as it already does while it streams. Headless captures still finish it at once.

Worked example: the excavator's 8.65 megatexels at the measured rate of about 18 ms a megatexel
(native, with the tables) is about 160 ms of mip work. At 4 ms a frame on the web, at roughly 2
times native cost, it is spread over about 80 frames (1.3 s) instead of landing in one.

| Web, WebGPU single thread (median of three) | Before | After |
| --- | --- | --- |
| Mission 1 worst frame | 1,017.8 ms (1,034.6, 999.8, 1,017.8) | **49.2 ms** (45.6, 49.2, 57.0) |
| Mission 1 p99 | 17.6 ms | 16.9 ms |
| Mission 1 frames > 16.7 ms / > 33 ms | 330 / 7 | 153 / 7 |
| Mission 1 missed vsyncs | 41 | 18 |
| Mission 2 worst frame | 1,410.8 ms (1,410.8, 1,415.6, 1,408.3) | **70.4 ms** (227.9, 42.1, 70.4) |
| Mission 2 p99 | 17.0 ms | 17.0 ms |
| Mission 2 frames > 16.7 ms / > 33 ms | 260 / 5 | 246 / 8 |
| Mission 2 missed vsyncs | 40 | 64 |

The one-off frames of over a second are gone. The p99 sits at about 17 ms in both missions,
before and after: the frames just over the line are a separate cause. Mission 2's missed vsyncs
went up in these runs (40 → 64, the runs ranging 47 to 87). The 4 ms of slicing a frame, while a
model prepares, may push frames that were near the line over it, or it may be the machine's load
(load average 11 to 18). The next round profiles the web build with its spans to tell. One
Mission 2 run still had a 228 ms frame: the GPU upload of a large model's prepared textures, which
is not yet sliced.

Also in this PR: the perf job's cargo overhead ratio and Hollow drone cost are the median of three
runs. One slow runner had put the cargo ratio at 14.9 % (budget 10 %) on main, against 4.7 to
6.7 % on the runs around it; locally, before and after round 2b, it is 4.3 % and 4.4 %.

## 3d: digging's on-screen remeshes (item 4)

The question was what a dig costs the frame when the chunks it changes are on screen: the mesh
job, the upload or the collider swap. It is measured on `test.dig.drive`, median of three runs
each, natively and on the web (WebGPU, headless Chromium). `crates/game/examples/dig_frame_cost.rs`
times each part of a dig on one thread, as the single-threaded web build runs it. A CPU profile of
the web page (the Chrome DevTools protocol's sampling profiler, on the wasm build that keeps its
function names) shows where the web's main thread goes.

**What a dig costs.** A shovel near a chunk corner dirties four chunks, because each chunk's mesh
reads its neighbours' edge samples. Each of those is remeshed whole, a 32-cell chunk to change a
few square metres. Single-threaded natively, the four remeshes took 1.76 ms a dig, and the sim's
tick, with the edit and the collider swaps, 0.96 ms. Most of a remesh was not the surface: it was
the skirt pass. Wherever a neighbour face is missing (the unloaded air layer above, the edge of
the rings), it hashed every edge of the mesh to find the open ones, even when the surface never
reached that face.

**Two changes, the same output:**

- **Row masks in `surface_nets`.** Each row of samples along x is packed into a sign mask. A cell
  straddles the surface only where the four rows around it disagree, and an edge crosses it only
  where its two samples' bits differ. So only those cells and edges are visited, in the same order
  as before, and the mesh is the same triangle for triangle.
- **Skirts hash only the border.** An open edge on a missing face has both vertices on that face,
  and so does any triangle sharing it. So only triangles with two vertices on a missing face go
  into the edge set.

A test checks both against the old code, over hills, flat ground and fresh digs, with skirts on and
off. A dig's remeshes now take 0.24 ms single-threaded (1.76 before, 1.08 with the row masks
alone), and the sim's tick 0.75 ms, because terrain colliders mesh through the same code.

```mermaid
xychart-beta
    title "Remeshing a dig's dirty chunks, single thread, native (ms)"
    x-axis ["before", "row masks", "row masks + border skirts"]
    y-axis "ms" 0 --> 2
    bar [1.76, 1.08, 0.24]
```

**The terrain textures.** On the web, the profile of the scene's first 5.5 s had one function far
ahead of the rest: `powf`, 654 ms. Every call came from `terrain_layer_rows`, the terrain
materials' detail textures built a slice at a time, which encoded each channel of each texel to
sRGB with a `powf`. They now use round 3a's exact lookup encoder (the same bytes; a test builds
every layer both ways). `powf` is gone from the profile, and the page's idle time in that window
rose from 2.8 s to 3.9 s.

**What did not move.** The web's dig frames cost what they did:

| Web, `test.dig.drive` | Before | After |
| --- | --- | --- |
| p99 | 13.4, 13.8, 13.5 ms | 13.4, 13.7, 13.6 ms |
| Worst frame | 16.9, 22.2, 16.4 ms | 17.5, 30.3, 17.5 ms |
| Missed vsyncs | 2, 2, 2 | 2, 3, 2 |
| A groove dig's frame against the others (median) | +4.8, +4.7, +4.7 ms | +4.9, +4.8, +4.8 ms |

On the web the render remesh is not in the dig's frame: the single-threaded build meshes within a
time budget, so it spreads over the next frames. What is in the dig's frame is the sim's collider
swap. Most of it is parry's BVH build for each new trimesh collider, `Bvh::rebuild_range_binned`,
about 2.7 ms a dig on wasm. Then the collider's `surface_nets` and `MeshInput::gather` take about
0.8 and 0.9 ms. The scene already meets the target on the web (p99 under 16.7 ms).

Natively the CPU's p99 is 4.6 to 6.9 ms, and 4.9 ms with one job thread. The frames over 16.7 ms
are GPU-bound (16 to 26 ms of GPU against 3 to 6 ms of CPU) and spread evenly through the run,
not at the digs. The machine's load average was 14 to 20 from other workers, so the native p99
(15.5 to 27.3 ms before, 15.1 to 18.8 ms after) measures contention, not this change.

**Known options for the web's dig frame**, not taken here:

- **(a) Build terrain colliders with parry's PLOC BVH strategy** instead of the binned SAH one, if
  the trimesh constructor exposes it. It is faster to build. The tree's shape changes the order in
  which queries find triangles, so contact order and the golden hashes may move. That is a tuning
  change, for Tiny to approve.
- **(b) Merge coplanar quads in collider meshes.** There are fewer triangles, so a faster BVH and
  less memory, and the surface is the same. But triangle ids and contact features change, so the
  goldens very likely move.

!!! info "Differences from Plane (FATE-131)"
    - **Neither mission is at 16.7 ms p99 on the web yet.** This item removed the second-long
      frames it targeted. The remaining tail is a separate cause, for the later items.

## 3e: the sim on its own thread (evaluated, deferred)

Round 3's last item was to run the fixed ticks on their own thread, natively and in the threaded
web build, so they overlap the render. It was evaluated against main `91e1eab` and deferred: the
gain is about 2 ms where it is no longer needed, at the cost of a frame of latency.

**Where the main thread's time goes** (native perf capture, means over steady frames). The
capture waits for the GPU after each frame, so only the CPU columns are used here. The machine was
loaded, so the GPU times were inflated.

| Scene | Fixed ticks ms | Rest of the main thread ms | Ticks' share |
| --- | --- | --- | --- |
| Mission 1 | 0.91 | 2.96 | 24 % |
| Mission 2 | 0.88 | 3.28 | 21 % |
| Camp | 1.28 | 3.76 | 25 % |
| Fleet (30 vehicles) | 10.33 | 1.99 | 84 % |
| Drone fight | 0.46 | 1.44 | 24 % |
| Dig | 0.63 | 1.55 | 29 % |
| Craters | 0.65 | 1.50 | 30 % |

```mermaid
xychart-beta
    title "Main-thread CPU per frame, ms (fixed ticks + the rest)"
    x-axis ["M1", "M2", "Camp", "Fleet", "Drones", "Dig", "Craters"]
    y-axis "ms" 0 --> 14
    bar [3.87, 4.16, 5.04, 12.32, 1.90, 2.18, 2.15]
    bar [0.91, 0.88, 1.28, 10.33, 0.46, 0.63, 0.65]
```

The taller bars are the whole CPU frame; the shorter are the fixed ticks inside it.

**The design that was evaluated.** The draw list and the UI read the world after the ticks, so
any overlap has to run the ticks one frame ahead:

```mermaid
sequenceDiagram
  participant M as Main thread
  participant S as Sim thread
  Note over M: frame N
  M->>M: join the ticks started in frame N-1
  M->>M: draw list and UI (read the world)
  M->>S: move the World; run frame N+1's ticks
  M->>M: encode, submit, present
  S-->>M: World back at the start of frame N+1
```

The accumulator, alpha and interpolation would stay as they are, so replays and goldens would not
change. The cost is one tick of extra input-to-photon latency.

With the sim time $s$ and the rest of the CPU frame $r$, the CPU frame goes from $s + r$ to about
$\max(s, r)$:

$$
t_\text{serial} = s + r, \qquad t_\text{pipelined} \approx \max(s, r), \qquad
\Delta = \min(s, r).
$$

Worked example, the fleet: $s = 10.33$ ms and $r = 1.99$ ms, so the frame goes from 12.32 ms to
about 10.33 ms, $\Delta \approx 2.0$ ms. Every other scene gains under 1.3 ms of a 2 to 5 ms CPU
frame.

**Why it is deferred:**

- **Native is already under 16.7 ms everywhere.** The fleet, the heaviest sim, is 12.3 ms of CPU,
  and its p99 was 11.5 ms after round 2b.
- **The shipping web build is single-threaded** and cannot run a sim thread.
- **An extra frame of latency would buy about 2 ms** that no scene needs. Turning it on only when
  the sim is heavy would make the latency jump mid-play.

**What would bring it back:**

- the threaded web build shipping, where the ticks cost more than natively;
- the Phase 3 server sim, where the ticks run apart from any render.

!!! info "Differences from Plane (FATE-131)"
    - **Item 5 (the sim pipelined on its own thread) was not built.** It was evaluated, as above,
      and deferred, with what would bring it back.
    - **Digging (item 4) meets the target on the web as it was.** The remesh and terrain texture
      work above made those parts cheaper, but the web dig frame's remaining cost is the collider BVH
      build, and options (a) and (b) for it are recorded rather than taken, since both may move the
      goldens.
