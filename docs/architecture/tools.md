# tools

!!! abstract "Status"
    `fate-sim-run` (FATE-16) and `docs-gen` (FATE-10) work.

**Role:** developer tools: the `fate-sim-run` headless runner, and the `fate-tools` command with `docs-gen`.

**Depends on:** see the [dependency rules](overview.md#dependency-rules).

## `fate-tools docs-gen`

Renders the reference tables and charts from `data/*.ron` into
`docs/reference/generated/`. CI runs it with `--check` and fails on stale
output. See [Writing docs](../guides/writing-docs.md#reference-pages-are-generated).

```mermaid
flowchart LR
  ron["data/rarity.ron<br/>(more files later)"] --> gen["fate-tools docs-gen"]
  gen --> md["docs/reference/generated/*.md<br/>tables and Vega-Lite charts"]
  md -->|"--8&lt;-- snippets"| pages["docs/reference/*.md"]
  gen -->|"--check in CI"| ci{"stale?"}
  ci -- yes --> fail["lint job fails"]
```

## `fate-sim-run`

| Module | Role |
| --- | --- |
| `scenarios` | Re-export of `fate_game::scenarios` (moved in FATE-17 so the clients can draw them): `Scenario` trait and registry (`smoke.drop`, `smoke.pickup1`, `bench.vehicles30`) |
| `physics` | Re-export of `fate_game::physics`. Minimal ECS glue: `Physics` resource and `PhysicsStep` set in `FixedUpdate` (replaced by `sim::ecs` in FATE-22) |
| `runner` | Run loop, tick hash, timing and `Report` |
| `replay` | `.fatereplay` v1 codec, `Recorder`, `.hashes` parsing and diffing |

See the [headless runner guide](../guides/headless-runner.md) and the
[replay format](../specs/replay-format.md).
