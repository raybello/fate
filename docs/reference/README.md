# Reference

The reference pages describe the game's items, parts, perks, rarity, drop
rates and formulas, with worked examples and charts.

!!! info "Generated from `data/*.ron`"
    Tables and charts built from game data are generated from `data/*.ron` by
    `fate-tools docs-gen` into `docs/reference/generated/`, and the pages pull
    them in. Never edit a generated table by hand: change the data file and run
    `cargo run -p fate-tools -- docs-gen`. The docs build generates them on
    every run (they are not committed since FATE-134), so these pages cannot
    drift from the numbers in the game.

!!! warning "Proposal, tunable"
    Until the systems land (Phases 1 and 2), the numbers here are proposals
    copied from Plane specs 06b and 07a. Every value is tunable.

```mermaid
flowchart LR
  data["data/*.ron<br/>versioned, unknown fields rejected"] --> game["game code<br/>(loaders + unit test)"]
  data --> gen["fate-tools docs-gen"]
  gen --> pages["Reference pages<br/>tables + Vega-Lite charts"]
  gen -->|"--check"| ci["CI lint job"]
```

## Pages and their status

| Page | What it covers | Generated from | Status |
| --- | --- | --- | --- |
| [Items](items.md) | The item model: archetype, rarity, perks, Origin, tuning, condition | `data/items/` (planned) | Hand-written proposal |
| [Parts](parts.md) | Part kinds and archetypes, tire archetypes | `data/parts/*.ron` (planned) | Hand-written proposal |
| [Perks](perks.md) | Perk columns, stat modifiers, core chip stats | `data/perks/*.ron` (planned) | Hand-written proposal |
| [Rarity and drop rates](rarity.md) | Tiers, drop weights, the roll algorithm, pity | `data/rarity.ron` | **Tier table and drop chart generated** |
| [Vehicles](vehicles.md) | Every game-ready vehicle: parts, wheels, hulls, anchors, exploded and hull renders | `assets/vehicles/*/*.ron` | **Gallery, table and chart generated** |
| [Vehicle stats](formulas/stats.md) | 0–100 stats from physical values | `data/stats.ron` | **Constants table generated** |
| [Damage and falloff](formulas/damage.md) | Impact damage, weapon damage, range falloff, heat | `data/weapons/*.ron` (planned) | Hand-written proposal |
| [Health and armour](formulas/health-armour.md) | Mitigation, integrity, condition, repair | `data/parts/*.ron` (planned) | Hand-written proposal |

Each formula page has the formula, one worked example and one chart. As each
data file lands, its tables move into `docs-gen` and the status column
changes to generated.
