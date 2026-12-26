# Roadmap

!!! info "Mirrors Plane"
    This page mirrors Plane page "02 · Roadmap and phase gates" as of 2026-12-26. Plane owns planning: open the FATE project there for live items, cycles and gate status. Phase epics are FATE-1 to FATE-7, and each phase has a gate item.

**The active focus is Phases 0 to 3.** Phase 3's gate is the MVP go/no-go: it decides whether the project continues. Phases 4 to 6 are listed for visibility only; their dates are rough and get re-planned after the Phase 3 go/no-go.

## Phases

| Phase | Dates | Goal | Gate (must pass before the next phase) |
| --- | --- | --- | --- |
| Phase 0 · Foundations & physics benchmark (FATE-1) | 2026-12-26 → 2027-01-24 | Prove jointed part-level vehicles; shared workspace, CI, docs, fixed step, headless runner | Benchmark target met and engine chosen (ADR); native and web builds render a stepping sim; headless runner and golden replays in CI; perf budgets in CI; MkDocs live |
| Phase 1 · Single-player vertical slice (FATE-2) | 2027-01-25 → 2027-03-07 | One player, one pickup, one world, one crafted part, Mission 1, before any netcode | Owner playtests in browser and desktop and approves it as fun; perf budgets hold; docs current |
| Phase 2 · Persistence, loot and crafting loop (FATE-3) | 2027-03-08 → 2027-04-18 | Progress that is kept and an economy that cannot be faked | Server-only loot rolls; crafting and wreck breakdown end to end; progress survives sessions; duplication checks pass |
| Phase 3 · Multiplayer MVP (go/no-go) (FATE-4) | 2027-04-19 → 2027-06-13 | Server-authoritative group play, up to 30 players per activity | 30 players at 60 Hz in browser and desktop; fair play; loot flows to persistence; docs complete; owner decides go or no-go |
| Phase 4 · Scale, hosting and voice (FATE-5) *indicative* | 2027-06-14 → 2027-08-08 | Affordable hosting at scale, friends worlds, voice | Cost per player known and acceptable; scaling automatic; friends worlds and voice across regions |
| Phase 5 · Story, settlements and content (FATE-6) *indicative* | 2027-08-09 → 2027-11-14 | Full story ladder and loot sandbox | All missions, classes, weapons, lineages, settlement and Great Projects, all activities |
| Phase 6 · Alpha (FATE-7) *indicative* | 2027-11-15 → 2028-01-30 | Public alpha readiness | Store with payments, onboarding, accessibility; owner approves alpha |

## Cycles (Phases 0 to 3)

| Cycle | Dates | Focus |
| --- | --- | --- |
| C01 · Phase 0 | 2026-12-26 → 2027-01-10 | Workspace, CI, MkDocs, core fixed step, physics wrapper, Rapier benchmark |
| C02 · Phase 0 | 2027-01-11 → 2027-01-24 | Jolt benchmark, engine decision, headless runner, renderer bootstrap, threading, precision, perf budgets, Phase 0 gate |
| C03 · Phase 1 | 2027-01-25 → 2027-02-07 | Vertical slice 1 of 3 |
| C04 · Phase 1 | 2027-02-08 → 2027-02-21 | Vertical slice 2 of 3 |
| C05 · Phase 1 | 2027-02-22 → 2027-03-07 | Vertical slice 3 of 3, Phase 1 gate |
| C06 · Phase 2 | 2027-03-08 → 2027-03-21 | Persistence 1 of 3 |
| C07 · Phase 2 | 2027-03-22 → 2027-04-04 | Persistence 2 of 3 |
| C08 · Phase 2 | 2027-04-05 → 2027-04-18 | Persistence 3 of 3, Phase 2 gate |
| C09 · Phase 3 | 2027-04-19 → 2027-05-02 | Multiplayer 1 of 4 |
| C10 · Phase 3 | 2027-05-03 → 2027-05-16 | Multiplayer 2 of 4 |
| C11 · Phase 3 | 2027-05-17 → 2027-05-30 | Multiplayer 3 of 4 |
| C12 · Phase 3 | 2027-05-31 → 2027-06-13 | Multiplayer 4 of 4, MVP go/no-go |

Phase 0 tasks are already in C01 and C02. Later phases' tasks sit in Backlog under their epic and are pulled into cycles at each phase's planning.


## Phase timeline

```mermaid
gantt
  title Phases 0 to 3 (active focus)
  dateFormat YYYY-MM-DD
  axisFormat %b %Y
  section Phase 0
  Foundations and physics benchmark :p0, 2026-12-26, 2027-01-24
  section Phase 1
  Single-player vertical slice :p1, 2027-01-25, 2027-03-07
  section Phase 2
  Persistence, loot and crafting :p2, 2027-03-08, 2027-04-18
  section Phase 3
  Multiplayer MVP (go/no-go) :crit, p3, 2027-04-19, 2027-06-13
```
