# 0001: Technical conventions

- **Status:** Accepted
- **Date:** 2026-12-26
- **Deciders:** Tiny (lead), on behalf of the owner
- **Plane:** page "05 · Technical conventions"; mirrored in [Specs › Technical conventions](../specs/conventions.md)

## Context

Several agents work on Fate in parallel, each in its own crate. They need one
set of rules for the workspace, units, time, determinism, data, replays,
testing and docs, decided before code exists so that every crate fits
together and the simulation stays deterministic across browser, desktop and
server.

## Options

| Area | Chosen | Main alternative | Why |
| --- | --- | --- | --- |
| Build | One Cargo workspace, `crates/*`, resolver 3, pinned stable toolchain | Several repos or a nightly toolchain | One `cargo` command builds and tests everything; pinned stable keeps CI reproducible |
| Space | SI units, right-handed, Y-up, forward −Z | Z-up like Blender | Matches glTF, so assets need no axis conversion |
| Math and precision | glam, f32 with a floating origin every 1 km | f64 everywhere | f32 is faster and smaller on the wire; FATE-19 confirms or replaces it |
| Time | Fixed 60 Hz step, 4 physics substeps, interpolated rendering | Variable step | Determinism, replays and server authority need a fixed step |
| Determinism | Rapier `enhanced-determinism`, ordered maps in sim, seeded `Pcg64Mcg` streams, no fast-math | Best effort | Golden replays and client prediction need identical results on every platform |
| ECS | `bevy_ecs` alone | Full Bevy, or hand-rolled | Proven scheduling without Bevy's renderer and app model |
| Data | RON + serde under `data/`, versioned, unknown fields rejected | JSON or code constants | Readable, diffable, and tunable without code changes |
| Docs | MkDocs Material in the repo, deployed to GitHub Pages | Wiki or Plane only | Docs land in the same PR as the code and are reviewed with it |

## Decision

Adopt the conventions on page 05 as written. They apply to every crate and
spec, and change only through a later ADR.

## Consequences

- Crate boundaries and the dependency direction (`core ← sim ← world ← game`)
  are enforced by a test in `fate-tools` (see [Architecture overview](../architecture/overview.md)).
- Sim code may not iterate hash maps, and all randomness goes through
  `core::rng`, which reviewers check.
- Every PR in Phases 0 to 3 updates its docs pages and shows visuals
  (Plane page "08 · Documentation and visual standards").
- Numbering note: this ADR takes 0001, so the physics engine decision in
  FATE-15 is 0002.

## Evidence

The rules come from the design plan's architecture section
([Design › Architecture](../design/architecture.md)) and the risks table
([Design › Risks](../design/risks.md)).
