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

!!! info "Differences from Plane (FATE-131)"
    - **Neither mission is at 16.7 ms p99 on the web yet.** This item removed the second-long
      frames it targeted. The remaining tail is a separate cause, for the later items.
