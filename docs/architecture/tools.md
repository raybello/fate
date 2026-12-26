# tools

!!! abstract "Status: skeleton"
    `fate-tools` exists as a crate skeleton (FATE-8). `docs-gen` already works (see below); FATE-16 builds the runner.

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

See the [headless runner guide](../guides/headless-runner.md).
