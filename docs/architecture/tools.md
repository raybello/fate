# tools

!!! abstract "Status"
    `fate-sim-run` (FATE-16), `docs-gen` (FATE-10) and `asset-check` (FATE-95) work.

**Role:** developer tools: the `fate-sim-run` headless runner, and the `fate-tools` command with `docs-gen`, `asset-check` and `perf-check`.

**Depends on:** see the [dependency rules](overview.md#dependency-rules).

## `fate-tools docs-gen`

Renders the reference tables and charts from `data/*.ron` into
`docs/reference/generated/`. CI runs it with `--check` and fails on stale
output. See [Writing docs](../guides/writing-docs.md#reference-pages-are-generated).

```mermaid
flowchart LR
  ron["data/rarity.ron, data/asset_budgets.ron<br/>assets/vehicles/*/*.ron manifests"] --> gen["fate-tools docs-gen"]
  gen --> md["docs/reference/generated/*.md<br/>tables and Vega-Lite charts"]
  md -->|"--8&lt;-- snippets"| pages["docs/reference/*.md"]
  gen -->|"--check in CI"| ci{"stale?"}
  ci -- yes --> fail["lint job fails"]
```

## `fate-tools asset-check`

`fate-tools asset-check <file.glb> <manifest.ron> [--budgets data/asset_budgets.ron]`
validates a game-ready vehicle against the manifest that
`tools/blender/split_pickup.py` or `split_vehicle.py` writes next to it. It
checks node references and origins, hub-centred wheels, hull parents and
vertex limits, anchor orthonormality and hinge axes, the anchors the
vehicle's kind requires (FATE-108), and the triangle, texture and file-size
budgets. `fate-tools credits-check [--root <repo>]` (FATE-96) checks that every
file under `assets/` is covered by a credits row (the `*.credit.md` files
beside the assets, assembled with `assets/CREDITS.base.md`; FATE-134) or an
`assets/ORIGINAL.md` glob, that no entry is stale, and that no restricted
licence is cleared (see the
[Assets and Blender guide](../guides/assets-and-blender.md#adding-an-asset)).
`asset-check --all [--root <repo>] [--pak-sizes]` checks every manifest under
`assets/vehicles/`, then reviews every model's meshes and LOD chains, fails on
a glb under `assets/` that no model folder holds, and prints the totals:
triangles per level and the size with and without the chains (`--pak-sizes`:
also packed as in `fate.pak`). That is what CI runs.
The module is `asset_check`, and it reads the glb with the `gltf` crate (no
image decoding). It runs in the CI lint job and as unit tests that also feed it
broken copies. See the [asset pipeline spec](../specs/asset-pipeline.md#6-checks-and-budgets)
and the [vehicle assets spec](../specs/vehicle-assets.md#6-checks-and-reproducibility).
`docs-gen` also builds the [vehicle gallery](../reference/vehicles.md) from the
manifests.

## `fate-sim-run`

| Module | Role |
| --- | --- |
| `scenarios` | Re-export of `fate_game::scenarios` (moved in FATE-17 so the clients can draw them): `Scenario` trait and registry (`smoke.drop`, `smoke.pickup1`, `bench.vehicles30`) |
| `physics` | Re-export of `fate_game::physics`. Minimal ECS glue: `Physics` resource and `PhysicsStep` set in `FixedUpdate` (replaced by `sim::ecs` in FATE-22) |
| `runner` | Replays, recording, store draining, timing and `Report` around `fate_game::sim_host::SimHost`, which builds the scene, steps it and hashes it |
| `replay` | `.fatereplay` v1 codec, `Recorder`, `.hashes` parsing and diffing |

See the [headless runner guide](../guides/headless-runner.md) and the
[replay format](../specs/replay-format.md).

## Dependencies of note

- `image` (0.25, MIT OR Apache-2.0, default features off, only `jpeg`). It is used for the JPEG encoder in the import flow's albedo lift (`crates/tools/src/material_bake.rs`, FATE-128), and only by `fate-tools`: the game, the native client and the wasm build never link it (`cargo tree -p fate-client-web -i image` finds nothing). It brings in `byteorder-lite` (Unlicense OR MIT), `moxcms` and `pxfm` (BSD-3-Clause OR Apache-2.0), all used here under MIT or Apache-2.0. `jpeg-encoder` was not used, because its licence adds the IJG terms.
