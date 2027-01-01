# Architecture overview

Fate is one Cargo workspace (`members = ["crates/*"]`, resolver 3) on a pinned
stable toolchain. Every package is named `fate-<crate>` and lives in
`crates/<crate>/`.

## Crate map

| Crate | Kind | Role |
| --- | --- | --- |
| `fate-core` | lib | Fixed 60 Hz step, ECS app shell (bevy_ecs), math (glam), seeded RNG streams, state hashing |
| `fate-sim` | lib | Engine-agnostic physics wrapper (Rapier first); owned by the physics work (FATE-12) |
| `fate-world` | lib | Chunked terrain, streaming, floating origin |
| `fate-game` | lib | Game rules: vehicles, parts, damage, perks, loot, missions |
| `fate-net` | lib | Protocol, snapshots, input replication |
| `fate-replay` | lib | The [`.fatereplay` format](../specs/replay-format.md), for servers, tools and the native replay viewer |
| `fate-render` | lib | wgpu renderer (WebGPU, WebGL2, Vulkan, Metal, DX12) |
| `fate-audio` | lib | Audio engine |
| `fate-ui` | lib | In-game UI and HUD |
| `fate-client` | lib | The game client both clients share: the demo scene, its cameras, HUD, drawing, screens and persistence (FATE-157) |
| `fate-client-web` | cdylib + rlib | Browser client, built for `wasm32-unknown-unknown` |
| `fate-lobby-web` | cdylib | The browser's online lobby (the SpacetimeDB SDK), a wasm module of its own that the page loads only for online play ([matchmaking](matchmaking.md#the-browsers-lobby-module)) |
| `fate-client-native` | bin | Desktop client |
| `fate-server-activity` | bin | Dedicated server for instanced activities |
| `fate-server-world` | bin | Dedicated server for the shared open world |
| `fate-tools` | lib + bin | `fate-sim-run` headless runner and dev tools |
| `fate-meta` | lib | Persistence interface: domain types, the `MetaStore` trait, rules and the conformance suite ([meta](meta.md)) |
| `fate-meta-memory` | lib | In-memory, deterministic `MetaStore` for tests, sandbox mode and the balance simulator |
| `fate-meshopt` | lib | Mesh optimisation for the asset import flow: simplification, vertex cache, overdraw and fetch order, quantisation ([mesh optimisation](../specs/mesh-optimisation.md)) |
| `fate-pak` | lib + bin | The [asset pack](../specs/asset-pack.md), `fate.pak`: its format and reader for the clients, its builder for the tools |
| `fate-meta-spacetime` | lib | `MetaStore` over the SpacetimeDB module in `backend/spacetime/` ([persistence](persistence.md)) |

The SpacetimeDB module (FATE-43) lives at `backend/spacetime/`, outside the
workspace, and runs the same `fate_meta::engine` as the memory store.

## Dependency rules

The core chain is `core ← sim ← world ← game`: a crate may depend only on
crates to its left.

- `net` depends on `core`, `sim` and `game`.
- `replay` depends on `core`, `world` and `game`. Servers, `tools` and the
  native client's replay viewer (FATE-64) use it; the web client does not,
  which keeps its zstd out of the wasm build.
- `transport` depends on `core` and `net`: sockets for the protocol, used by
  clients and servers (FATE-55).
- `render` depends on `core` and on mesh data from `world`.
- `ui` and `audio` depend on `core`.
- `meta` depends on nothing internal, and each `meta-*` adapter only on
  `meta`. `game` and `net` may use `meta`; clients, servers and `tools` may
  use `meta` and `meta-memory`.
- Clients may depend on every client-side crate. `client` is the shared game
  client: client-side like `render`, `audio` and `ui`, so no server or tool
  may reach it.
- `lobby-web` depends on `meta` and `meta-spacetime` only. Nothing depends on it:
  the page loads it next to `client-web`.
- Servers and `tools` depend on `core`, `sim`, `world`, `game` and `net`, and
  never on `render`, `audio` or `ui`, not even transitively.

```mermaid
graph RL
  sim --> core
  world --> core
  world --> sim
  game --> world
  game --> sim
  game --> core
  net --> game
  net --> sim
  net --> core
  replay --> game
  replay --> world
  replay --> core
  render --> world
  render --> core
  audio --> core
  ui --> core
  meta-memory --> meta
  meta-spacetime --> meta
  lobby-web --> meta-spacetime & meta
  game -.-> meta
  client --> render & audio & ui & net & game & pak
  client-web --> client
  client-native --> client & replay
  server-activity --> net & replay & game
  server-world --> net & replay & game
  tools --> net & replay & game & pak
```

`crates/tools/tests/dependency_rules.rs` enforces these rules with
`cargo metadata`: it fails if a crate gains an internal dependency its rule does
not allow, or if a headless crate reaches `client`, `render`, `audio` or `ui`. Each crate
also lists its internal dependencies in an `INTERNAL_DEPS` constant.

`fate-sim` landed in FATE-12, which added the `world → sim`, `game → sim` and
`net → sim` edges. See [sim](sim.md) for the physics wrapper, and
[Client and server split](client-server.md) for what runs where.

## Shared conventions

- Libraries use `thiserror`, binaries use `anyhow`, logging goes through
  `tracing`. `unsafe` is denied workspace-wide; FFI crates opt out locally.
- Shared dependency versions are pinned once in `[workspace.dependencies]`;
  crates use `dep.workspace = true`.
- Units are SI; space is right-handed and Y-up, vehicle forward is −Z.
