# core

!!! abstract "Status: skeleton"
    `fate-core` exists as a crate skeleton (FATE-8). FATE-11 fills it in ([Phase 0 §2](../specs/phase0.md)) and replaces this page with the loop diagram, schedules and determinism rules.

**Role:** the fixed 60 Hz step with its accumulator and interpolation alpha, `Tick`, the ECS app shell on bevy_ecs, math re-exports, seeded RNG streams and stable state hashing.

**Depends on:** see the [dependency rules](overview.md#dependency-rules).
