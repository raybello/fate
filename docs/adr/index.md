# Architecture decision records

An ADR records one engineering decision: the context, the options, what was
chosen and what it costs. ADRs are numbered in order and never renumbered; a
later ADR can supersede an earlier one.

Product and design decisions go in the Plane decision log (mirrored in
[Design › Decision log](../design/decisions.md)). Engineering decisions also
get an ADR here, linked from their Plane decision item.

| ADR | Title | Status |
| --- | --- | --- |
| [0001](0001-technical-conventions.md) | Technical conventions | Accepted |
| [0002](0002-physics-engine.md) | Physics engine: Rapier ships, Jolt is the fallback (FATE-15) | Accepted |
| [0003](0003-web-threads.md) | Web threads and SIMD (FATE-18) | Accepted |
| [0004](0004-large-world-precision.md) | Large-world precision: f32 with a floating origin (FATE-19) | Accepted |
| [0005](0005-impact-solver-boost.md) | Impact solver boost (FATE-106) | Accepted |
| [0010](0010-spacetimedb-hosting.md) | SpacetimeDB licence and hosting (FATE-41) | Accepted |
| [0012](0012-wire-protocol.md) | Wire protocol for Phase 3 multiplayer (FATE-54) | Proposed |
| [0013](0013-prediction-world.md) | A prediction world for your own vehicle (FATE-57) | Proposed |
| [0014](0014-web-hosting.md) | Web hosting and cross-origin isolation (FATE-65) | Proposed |
| [0015](0015-terra-concepts.md) | What Fate takes from terra: concepts for large worlds (FATE-128) | Proposed |
| [0016](0016-sign-in.md) | Sign-in and account recovery (FATE-99) | Proposed |
| [0017](0017-match-replays.md) | Match replays check themselves: replay format version 4 (FATE-64) | Proposed |
| [0018](0018-playtest-public-access.md) | Public access for hosted playtests: a Cloudflare Tunnel and WSS (FATE-67) | Proposed |
| [0019](0019-irradiance-probes.md) | Local irradiance probes (FATE-128) | Proposed |

To write one, copy [the template](0000-template.md) to `NNNN-short-title.md`
and add it to the table. The nav picks it up by itself (`docs/adr/.pages`
orders the folder; FATE-134).

```mermaid
stateDiagram-v2
  direction LR
  [*] --> Proposed
  Proposed --> Accepted: lead approves
  Proposed --> Rejected
  Accepted --> Superseded: later ADR replaces it
```

!!! note "Numbering"
    Spec 06a names the physics ADR `0001-physics-engine.md`. The lead
    reassigned 0001 to the technical conventions on 2026-12-26, so the
    physics decision is 0002. The later ADRs in 06a move up by one.
    Plane fixes the hosting ADR at 0010, so 0006 to 0009 are unused for now.
