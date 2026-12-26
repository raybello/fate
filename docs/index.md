# Fate

Fate is an open-world vehicle game in which you play an alien that can only
live inside machines. You scavenge procedural, deformable worlds, craft parts
that are real simulated bodies, bolt them onto your vehicle, and use vehicles
to rebuild alien civilisation.

It is one Rust codebase. The same simulation crates run in the browser
(WebAssembly), on Windows, macOS and Linux, and on the game servers.

```mermaid
flowchart LR
  subgraph shared["Shared simulation (every build)"]
    core --> sim --> world --> game
  end
  subgraph client["Client only"]
    render
    audio
    ui
  end
  web["client-web<br/>(browser, wasm32)"] --> shared & client
  native["client-native<br/>(desktop)"] --> shared & client
  servers["server-activity<br/>server-world"] --> shared
  net["net"] -.-> web & native & servers
```

## Where to start

<div class="grid cards" markdown>

- **[Design](design/index.md)**: the owner's plan: what the game is and why it is built this way.
- **[Architecture](architecture/overview.md)**: the crate map, dependency rules and one page per crate.
- **[Reference](reference/README.md)**: items, parts, perks, rarity and the formulas behind them, with worked examples and charts.
- **[Specs](specs/index.md)**: the detailed phase specs, mirrored from Plane.
- **[ADRs](adr/index.md)**: engineering decisions and their reasons.
- **[Guides](guides/building.md)**: building, running, CI, assets, contributing and writing docs.

</div>

## Status

Phase 0 (foundations and the physics benchmark) is in progress. See the
[roadmap](roadmap.md) for phases and gates. Planning lives in Plane, in the
FATE project; these docs are canonical for anything that has landed.
