# Design overview

!!! info "Source"
    Carried over from the owner's design plan in Plane, pages "01a · Architecture and design plan (part 1: tech)" and "01b · Architecture and design plan (part 2: backend, loot, story)", as of 2026-12-26. The text is unchanged; only heading levels and page splits differ. Numbers here are proposals, not measurements.

The plan is split across these pages: [Architecture](architecture.md), [Physics and vehicles](physics-and-vehicles.md), [World](world.md), [Multiplayer](multiplayer.md), [Loot sandbox](loot-sandbox.md), [Story and loop](story-and-loop.md) and [Risks](risks.md). Decisions taken since the plan was written are in the [decision log](decisions.md).

*The owner's design plan, Dec 26, 2026 (@ray), copied faithfully. Part 1 of 2: summary, architecture, rendering, physics and vehicles, world. Part 2 is "01b · Architecture and design plan (part 2: backend, loot, story)".*

*The owner's design plan, Dec 26, 2026 (@ray), copied faithfully. Part 2 of 2: multiplayer and backend, voice, desktop, loot economy, phased plan, AI agents, loot sandbox, lineages, story, open questions, risks and sources. Part 1 is "01a · Architecture and design plan (part 1: tech)".*

## Fate: Alien vehicle open world game: architecture and design plan

### Summary
Build the game as one Rust codebase that compiles to WebAssembly for the browser and to native binaries for Windows, macOS, Linux and the game servers. Real-time play runs on native activity servers that simulate every vehicle part; SpacetimeDB holds the persistent side: accounts, inventory, loot rolls, crafting, settlements and world edits.

The game itself: humans are gone, aliens who can only live inside machines have arrived, and the player is one of them, inhabiting a vehicle. You scavenge materials in procedural, deformable worlds, craft parts that are real simulated bodies, bolt them onto your vehicle, and use the vehicles to rebuild alien civilization: water, power, fabrication, roads and a signal home.

| Area | Recommendation | Main reason |
| --- | --- | --- |
| Language | Rust, built for wasm32 and native | One codebase for client, servers and tools; the compiler catches many mistakes AI agents make |
| Graphics | Small hand-rolled renderer on wgpu | WebGPU in browsers, WebGL2 where WebGPU is missing (Linux browsers), Vulkan, Metal and DX12 natively |
| Physics | Rapier first, Jolt as the fallback, picked by a Phase 0 benchmark | Rapier is pure Rust and deterministic across browsers; Jolt is the most proven for big jointed scenes |
| Vehicles | Every part a rigid body near the player, simpler models farther away | Keeps hundreds of players affordable |
| World | Smooth voxel terrain (signed distance field), 32 m chunks, surface nets meshing | Vehicles drive badly on Minecraft-style blocks |
| Real-time play | Server-authoritative activity servers at 60 Hz, client predicts its own vehicle | Fair PVP and a protected loot economy |
| Transport | WebTransport datagrams, WebSocket fallback | Unreliable, low-latency packets now work in every major browser |
| Persistence | SpacetimeDB for the meta-game only | Ideal for inventory and crafting; a poor host for 60 Hz physics |
| Voice | Self-hosted LiveKit | Open-source WebRTC server with a browser SDK |
| Desktop | Native builds of the same code, not Electron | Better performance and real threads for free |
| Loot safety | Valuable items are only ever rolled on the server | Anything rolled on a client can be faked |

### Phased build plan
Play the vertical slice before writing any netcode: one player, one pickup, one world, one crafted part and the first story mission. If that is not fun, multiplayer will not fix it.

*[Diagram not included: the phased build plan diagram did not come through. The phases used in Plane are defined on page "02 · Roadmap and phase gates".]*

Each phase ends on a gate; do not start the next phase until its gate passes.

#### Working with AI agents
- Give each agent one crate with a clear interface and its own tests, so agents rarely edit the same files.
- Build the headless simulation runner in Phase 0. Agents can then run physics, netcode and balance changes without a screen and compare results.
- Record replays (inputs plus seed) and keep a set of golden replays; any change that alters them must be reviewed by you.
- Put performance budgets in continuous integration: step time, memory and download size fail the build when exceeded.
- Keep balance numbers (stats, perks, loot tables) in data files, so tuning never needs code changes.
