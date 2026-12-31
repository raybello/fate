# Phase 3 client: 60 fps in a 30-player networked match

FATE-57 and FATE-58 require a client in a 30-player match (`activity.yard_skirmish` / `server.yard30`,
29 bots + 1 capture client) to hold **60 fps** (**p99 ≤ 16.7 ms**, **no frame over 33 ms** in
steady play) on native and web while predicting its own vehicle, interpolating 29 remote vehicles,
applying server damage/part state, and drawing.

Before this pass, `NetPlay` left all 35 remote/parked vehicles as full dynamic tier-0 physics
bodies and bincode-serialized the entire 468-body `RapierWorld` on every predicted tick. Native
client CPU p99 was **757 ms** (max **1,035 ms**). After two commits implementing ADR 0013's
remote-proxy model and strided rewind snapshots, **steady play holds 60 fps with wide headroom on
both native Metal and single-thread WebGPU WASM**, and **zero golden replays move**.

## Results (steady play, 30 players, 1920 × 1080, medium preset)

| Platform & build (`activity.yard_skirmish`, 29 bots + 1 client) | CPU p50 | CPU p99 | Worst CPU frame | GPU / interval p99 | Missed vsyncs (steady) | Target |
| --- | --- | --- | --- | --- | --- | --- |
| Native Metal (Apple M1 Pro), **Before** (`fate-57-damage`) | 15.88 ms | 757.09 ms | 1,034.95 ms | 5.29 ms GPU | 39.0% > 16.7 ms (11 > 33 ms) | p99 ≤ 16.7 ms, 0 > 33 ms |
| Native Metal (Apple M1 Pro), **After Pass 1** (freeze remotes) | 5.22 ms | 11.36 ms | 31.39 ms | 6.61 ms GPU | 0.4% > 16.7 ms (0 > 33 ms) | p99 ≤ 16.7 ms, 0 > 33 ms |
| Native Metal (Apple M1 Pro), **After Pass 2** (strip child bodies + stride 4) | **2.03 ms** | **4.40 ms** | **7.05 ms** | **5.53 ms GPU** | **0 / 540 (0.0%)** | p99 ≤ 16.7 ms, 0 > 33 ms |
| Web WebGPU, single-thread WASM (headless Chromium, M1 Pro), **After Pass 2** | **1.80 ms** | **3.80 ms** | **6.10 ms** | **16.70 ms interval** | **0 / 600 (0.0%)** | p99 ≤ 16.7 ms, 0 > 33 ms |

> **Note on threaded WASM:** per [ADR 0003](../adr/0003-web-threads.md) and
> `scripts/web-build-bench.sh`, the full browser app currently ships single-threaded WASM (`threads`
> is wired only to the `threads.html` spike). With single-thread WASM already at **1.80 ms p50 /
> 3.80 ms p99** main-thread CPU (0 missed vsyncs in 600 steady-play frames), single-thread web meets
> the 60 fps budget with >4× headroom.

## Where the frame time went (native Metal, steady play)

| Span | Before (mean / p99) | Pass 1 (mean / p99) | Pass 2 (mean / p99) |
| --- | --- | --- | --- |
| `physics rapier step` | 26.40 / 480.43 ms | 0.43 / 0.95 ms | **0.34 / 0.57 ms** |
| `net rewind save` | 14.62 / 239.55 ms | 3.21 / 6.29 ms | **0.22 / 1.24 ms** |
| `render encode+submit` | 1.47 / 3.34 ms | 1.33 / 3.80 ms | **1.15 / 2.01 ms** |
| `client draw_list` | 0.45 / 4.16 ms | 0.21 / 0.45 ms | **0.18 / 0.30 ms** |
| `net pose remotes` | 0.17 / 3.19 ms | 0.06 / 0.17 ms | **0.02 / 0.03 ms** |
| `net interp` (29 remotes + wobble) | < 0.04 ms | 0.03 / 0.09 ms | **0.02 / 0.06 ms** (budget ≤ 0.5 ms) |

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "Steady-play client CPU frame time (p50, p99, max) across commits on native Metal and single-thread WebGPU WASM",
  "width": "container",
  "height": 260,
  "data": {"values": [
    {"build": "Native before", "metric": "p50", "ms": 15.88},
    {"build": "Native before", "metric": "p99", "ms": 757.09},
    {"build": "Native pass 1", "metric": "p50", "ms": 5.22},
    {"build": "Native pass 1", "metric": "p99", "ms": 11.36},
    {"build": "Native pass 2", "metric": "p50", "ms": 2.03},
    {"build": "Native pass 2", "metric": "p99", "ms": 4.40},
    {"build": "Web ST pass 2", "metric": "p50", "ms": 1.80},
    {"build": "Web ST pass 2", "metric": "p99", "ms": 3.80}
  ]},
  "mark": {"type": "bar", "tooltip": true},
  "encoding": {
    "x": {"field": "build", "type": "nominal", "sort": null, "title": null, "axis": {"labelAngle": 0}},
    "xOffset": {"field": "metric", "sort": null},
    "y": {"field": "ms", "type": "quantitative", "scale": {"type": "symlog", "constant": 10}, "title": "CPU frame time, ms (symlog)"},
    "color": {"field": "metric", "type": "nominal", "sort": null, "title": null}
  }
}
```

## What changed

```mermaid
flowchart LR
  join["JoinAccepted<br/>(ServerAuthority)"] --> freeze["freeze_remote_vehicles:<br/>remove joints & 420 child bodies,<br/>cache chassis-local offsets"]
  freeze --> step["Predicted tick:<br/>1 own vehicle + nearby chassis proxies<br/>(0.34 ms physics)"]
  step --> snap["Rewind snapshot<br/>every 4th tick<br/>(0.22 ms mean)"]
  step --> pose["pose_remotes once/frame:<br/>direct ECS Transform updates<br/>(0.02 ms)"]
```

1. **Freeze remote vehicles on networked clients (ADR 0013)** (`crates/game/src/rewind.rs`,
   `crates/game/src/lod.rs`, `crates/game/src/vehicle/impacts.rs`, `crates/net/src/netplay.rs`):
   - On `JoinAccepted` (and after late-join world load), mark remote vehicles LOD tier 3, remove
     their physics joints, and disable their bodies; re-enable only a remote vehicle's chassis root
     while within `contact_radius_m`.
   - Skip `lod::decide_tiers` and remote `impact_boost` look-ahead when `ServerAuthority` is
     present, and save `VehicleDyn` only for `full_sim()` vehicles.
   - Move `pose_remotes` outside the per-tick prediction loop so remote render poses update once
     per rendered frame.
2. **Strip remote child bodies & stride rewind snapshots** (`crates/game/src/rewind.rs`,
   `crates/game/src/damage.rs`, `crates/net/src/netplay.rs`):
   - Remove the 420 remote child part bodies from client `RapierWorld` (468 → 49 bodies) and cache
     their chassis-relative offsets so `move_remote` updates part ECS `Transform`s directly.
   - Guard `damage::set_part_state` and `damage::part_effects` when a remote child body is absent.
   - Save a full `RewindState` every 4 ticks (`REWIND_SNAPSHOT_STRIDE = 4`, per ADR 0013); on
     reconciliation, load the nearest snapshot at or before `own.tick` and step the 0–3 intermediate
     ticks before applying the server state.

All changes are gated on `ServerAuthority` / `NetPlay`, so offline scenarios, servers, and all 23
golden replays are untouched.

## Quarry Rush networked client (in-memory `RapierRewind`)

In Quarry Rush (`activity.quarry_rush`, deformable voxel terrain with hundreds of `TriMesh`
colliders), `rewind::save` previously called `RapierWorld::snapshot()`, which bincode-serialised
every `ColliderSet` entry including all terrain `TriMesh` vertices, indices, and BVHs (~700 ms per
snapshot), causing a catch-up spiral to ~0.13 fps (frame 4 at **25,610 ms**).

Switching `rewind::save` / `rewind::load` to an in-memory `RapierRewind` snapshot
(`crates/sim/src/rapier_world.rs`, `crates/game/src/rewind.rs`) clones the dynamic simulation state
and handle tables directly in RAM while sharing immutable `SharedShape` / terrain `TriMesh` BVHs by
`Arc` (leaving `capture_world` / `load_world` on bincode for late-joiners). Together with
`freeze_remote_vehicles` (copying attached child colliders and full mass onto remote proxy roots
and filtering removed child bodies in `ai::Hull::new`) and `REWIND_SNAPSHOT_STRIDE = 4`:

| `activity.quarry_rush` (11 bots + 1 client, 1920×1080 medium, Apple M1 Pro) | Stage | CPU p50 | CPU p99 (≤16.7 ms) | CPU max (≤33.3 ms) | > 16.7 ms | > 33.3 ms | GPU p99 | Missed vsyncs |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Native Metal | Before (`bincode` `snapshot()`) | 2,111.5 ms | 25,609.5 ms | 25,609.5 ms | 4 / 5 | 4 / 5 | 7.5 ms | 4 / 5 |
| Native Metal | + `RapierRewind` alone (`Running`, 540 fr) | 6.74 ms | 12.14 ms | 18.53 ms | 2 | 0 | 10.84 ms | 8 |
| Native Metal | **+ remote freeze + `RapierRewind` (`Running`, 540 fr)** | **3.38 ms** | **4.47 ms** | **5.26 ms** | **0** | **0** | **10.45 ms** | **4** |
| Web WebGPU WASM (single-thread) | **+ remote freeze + `RapierRewind` (steady, 900 fr)** | **2.00 ms** | **7.70 ms** | **8.40 ms** | **0** | **0** | — | **0** |

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "Networked Quarry Rush client CPU frame times before and after in-memory RapierRewind",
  "width": "container",
  "height": 240,
  "data": {"values": [
    {"build": "Native before (bincode)", "metric": "p50", "ms": 2111.5},
    {"build": "Native before (bincode)", "metric": "p99", "ms": 25609.5},
    {"build": "Native RapierRewind", "metric": "p50", "ms": 6.74},
    {"build": "Native RapierRewind", "metric": "p99", "ms": 12.14},
    {"build": "Native freeze + RapierRewind", "metric": "p50", "ms": 3.38},
    {"build": "Native freeze + RapierRewind", "metric": "p99", "ms": 4.47},
    {"build": "Web ST freeze + RapierRewind", "metric": "p50", "ms": 2.00},
    {"build": "Web ST freeze + RapierRewind", "metric": "p99", "ms": 7.70}
  ]},
  "mark": {"type": "bar", "tooltip": true},
  "encoding": {
    "x": {"field": "build", "type": "nominal", "sort": null, "title": null, "axis": {"labelAngle": -10}},
    "xOffset": {"field": "metric", "sort": null},
    "y": {"field": "ms", "type": "quantitative", "scale": {"type": "symlog", "constant": 10}, "title": "CPU frame time, ms (symlog)"},
    "color": {"field": "metric", "type": "nominal", "sort": null, "title": null}
  }
}
```

**Checked:** `a_rewound_drive_reruns_bit_for_bit` passes bit-identically, and all three `netplay`
agreement tests (including `touching_vehicles_need_few_corrections`) pass.

## How to reproduce

```sh
# 1. Start a local 29-bot server hosting activity.yard_skirmish (30 slots)
fate-server-activity --activity activity.yard_skirmish --listen 127.0.0.1:4441 --bots 29 --ticks 7200

# 2. Native perf capture (1,200 frames = 10 s countdown + 10 s active play)
fate-client-native --perf-capture out/native --perf-frames 1200 \
  --join 127.0.0.1:4441 --join-hash <CERT_SHA256> --join-token cap0

# 3. Web single-thread capture (serve dist/web with scripts/devserve.py)
scripts/web-build.sh --dev
python3 scripts/devserve.py --dir dist/web --port 8089
node scripts/perf-web.mjs out/web --url http://127.0.0.1:8089/ \
  --join 127.0.0.1:4441 --join-hash <CERT_SHA256> --seconds 25
```

## Networked Quarry Rush startup

The 60 fps gate applies during steady play. The full capture also includes
client startup, joining, and the server countdown. The longest CPU frame in
each capture was among the first seven rendered frames, before the server
entered Running.

| Build | Peak startup CPU frame | Frame from first render | Steady sample | Worst steady CPU frame | Worst steady frame interval |
| --- | ---: | ---: | ---: | ---: | ---: |
| Single-threaded | 274.2 ms | 7 | 999 frames | 3.5 ms | 16.7 ms |
| Six Rayon workers | 230.1 ms | 6 | 984 frames | 4.0 ms | 16.7 ms |

Both WebGPU captures used WebSocket fallback on the same local activity
setup. Frame positions are one-based. The steady samples begin 13 seconds
into the frame log, after the Running transition in both server logs.
Neither sample contains a frame interval over 33 ms.

The frame log records main-thread cost and intervals. It identifies the
startup window and leaves the cause of the longest frame unresolved.
`fate-65-smooth-start` slices offline scene construction and rehearses the
scene on a worker. Re-measure the network join path once smooth-start and
the client stack are both on main.

See [Threading](../architecture/threading.md#networked-quarry-rush) for the
full capture results and setup.
