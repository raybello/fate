# Technical conventions

!!! info "Mirrors Plane"
    This page mirrors Plane page "05 · Technical conventions" as of 2026-12-26. The text below is unchanged apart from heading levels. Where the repo differs, the difference is listed here so Plane can be updated.

??? success "Differences from Plane: applied to Plane on 2026-12-26 (FATE-21)"
    These were copied into Plane page 05 at the Phase 0 gate and are kept here as the change record.

    - **Docs tooling:** current pipx refuses `pipx install mkdocs-material` because the package has no entry point. The shared install is `pipx install mkdocs` and then `pipx inject mkdocs mkdocs-material mkdocs-charts-plugin` (see [Writing docs](../guides/writing-docs.md)).
    - **ADR numbering:** this record is ADR [0001](../adr/0001-technical-conventions.md).
    - **Toolchain:** pinned to `1.100.1` in `rust-toolchain.toml`. glam is pinned to 0.33 to match rapier 0.36, with its `libm` feature.
    - **Determinism (FATE-13):** code under `sim` and the scenarios never calls `std`'s transcendental functions (`sin`, `cos`, `atan2`, …). Those come from the platform's maths library and differ between macOS, Linux and wasm. Use the `libm` crate; glam's `libm` feature covers quaternion constructors. Since FATE-50 clippy enforces it: `crates/sim`, `crates/world` and `crates/game` each have a `clippy.toml` whose `disallowed-methods` ban the `f32` and `f64` transcendental methods (`sin`, `cos`, `tan`, `atan2`, `exp`, `ln`, `powf`, `hypot` and the like) with a pointer to the `libm` equivalent. Client-only code may opt out with `#[allow(clippy::disallowed_methods)]` and a comment saying why.
    - **Large worlds (FATE-19, [ADR 0004](../adr/0004-large-world-precision.md)):** f32 with a floating origin is confirmed. It re-centres when the focus is more than 1,024 m out, by whole 16 m chunks, after the physics step.
    - **Physics engine:** Rapier ships ([ADR 0002](../adr/0002-physics-engine.md)). Jolt is the fallback behind the `jolt` feature. Web threads are [ADR 0003](../adr/0003-web-threads.md).
    - **CI:**
        - The macOS tests run inside `native (macos-latest)`, so there is one macOS runner per run.
        - `physics-bench` checks `bench.vehicles30` hashes on Linux and wasm32. `golden` replays four golden files.
        - The perf budgets are all enforced, including `bench.vehicles30` p99 8 ms since FATE-101.
        - The Jolt fallback (`jolt.yml`) and the f64 comparison (`precision.yml`) run weekly and on demand, not on PRs.
        - The docs site deploys with `actions/deploy-pages`.

??? warning "Differences from Plane: macOS CI (not yet in Plane)"
    - **macOS no longer runs on pull requests.** `native (macos-latest)` moved to `.github/workflows/macos.yml`: it runs on every push to `main`, nightly at 04:00 UTC and on demand, and it is not a required check. Queued macOS runners were the main delay on every PR. Workers build and test on macOS locally before opening a PR. See [CI, macOS](../guides/ci.md#macos).

*Lead decisions made 2026-12-26. They apply to every crate and spec. Change them only through an ADR in `docs/adr/`.*

## Workspace
- A Cargo workspace sits at the repo root, with `members = ["crates/*"]` and resolver 3. It uses Rust stable, pinned in `rust-toolchain.toml` with the `wasm32-unknown-unknown` target.
- Package names are `fate-<crate>`: fate-core, fate-sim, fate-world, fate-net, fate-game, fate-render, fate-audio, fate-ui, fate-client-web, fate-client-native, fate-server-activity, fate-server-world and fate-tools. Phase 2 adds fate-meta (the persistence interface). The SpacetimeDB module lives at `backend/spacetime/`, outside the workspace.
- Dependency direction: core ← sim ← world ← game, where a crate may depend only on crates to its left.
    - net depends on core, sim and game types.
    - render depends on core and on mesh data from world.
    - ui and audio depend on core.
    - Clients depend on all the client-side crates.
    - Servers depend on core, sim, world, game and net, never on render, audio or ui.
- Libraries use `thiserror` and binaries use `anyhow`. Logging goes through `tracing`. No `unsafe` outside FFI.

## Units and space
- SI units internally: metres, kilograms, seconds, radians and newtons. The UI converts to km/h and other display units.
- Right-handed and Y-up, the same as glTF. Vehicle forward is −Z and right is +X.
- Math uses `glam`. The sim runs in f32 with a floating origin that re-centres every 1 km; FATE-19 confirms or replaces this. World positions in saves and on the network are i64 chunk coordinates plus an f32 local offset.

## Time and determinism
- The sim steps at a fixed 60 Hz (dt = 1/60 s) with 4 physics substeps. `Tick` is a u32 counter that wraps after about 2.2 years, which is acceptable.
- Rendering interpolates between the last two sim states using the accumulator alpha.
- Determinism rules:
    - Rapier's `enhanced-determinism` feature is on, with the same crate versions everywhere.
    - Entities are created and inserted in a stable order.
    - Code under sim never iterates a HashMap or HashSet; use BTreeMap or IndexMap.
    - All randomness comes from a seeded `rand_pcg::Pcg64Mcg` derived from (world seed, stream id).
    - No fast-math or SIMD intrinsics in gameplay logic.
    - Every fixed-step system that shares data with another has an explicit order: its `PreStep` or `PostStep` stage, plus a `.before` or `.after` inside a stage. The test `the_fixed_step_has_no_ambiguous_systems` enforces this (FATE-140, [system order](../architecture/game.md#system-order-in-the-fixed-step-fate-140)).
- The ECS is `bevy_ecs` on its own, without the rest of Bevy. `FixedPreUpdate` reads input, `FixedUpdate` runs game rules then physics, and `FixedPostUpdate` handles damage and events. Render and audio systems run outside the fixed loop, at frame rate.

## Data files
- Balance data is RON with serde, under `data/`: `parts/`, `perks/`, `loot/`, `vehicles/`, `weapons/` and `missions/`. Every file starts with `version: N`. Loaders reject unknown fields, and a unit test loads every file.
- Assets live under `assets/` (the owner's rule), as glTF 2.0 .glb:
    - Collision hulls are convex meshes named `COL_<part>[_n]`.
    - Joint anchors are empties named `ANCHOR_<joint>`, with local X as the hinge axis.
    - Wheels are centred on the hub.
    - Credits go in a `<name>.credit.md` row file beside each asset (assembled into `assets/CREDITS.md`, FATE-134) and originals in `assets/source/`.
    - Blender 5.3 is used headless.

## Replays
- A `.fatereplay` file holds a magic number, a format version (u16), the build hash, the world seed (u64), a scenario id string and per-tick input frames. It is encoded with bincode 2 and compressed with zstd.
- Golden replays are stored in `tests/golden/*.fatereplay`, with the expected state hash every 60 ticks next to each one. A changed hash fails CI and needs the owner's review.

## Testing and CI
- Every crate has unit tests. Integration tests run through the headless runner, the `fate-sim-run` binary in `fate-tools`.
- CI runs fmt, clippy with `-D warnings`, the tests, a wasm32 build of client-web, native builds for macOS, Linux and Windows, the golden replays and the perf budgets.
- Starting perf budgets, which tighten as the project goes on:
    - The benchmark scene steps in 8 ms or less on one CI core (the Phase 0 target).
    - The client-web .wasm is 20 MB or less after gzip.
    - The headless runner's resident memory is 1 GB or less.

## Docs
- MkDocs Material lives at `docs/`, with `mkdocs.yml` at the repo root, and deploys to GitHub Pages from main.
- Pages:
    - `docs/index.md`
    - `docs/design/`: the plan.
    - `docs/architecture/<crate>.md`
    - `docs/adr/NNNN-<title>.md`: decision records.
    - `docs/guides/`: building, running, contributing and agent workflow.
    - `docs/specs/`: detailed specs, mirroring Plane.
- Every PR in Phases 0 to 3 updates the docs pages it affects, or it fails review.

## Git and work
- Branches are named `fate-<N>-<slug>` and PR titles start with `[FATE-N]`. Commits and PRs carry no AI attribution.
- Workers run on Claude Opus 5.5 at medium effort. Antigravity Neon is used only for targeted optimisation of an existing system. At most 2 workers run at once.
- Workers use the shared toolchains: rustup, the cargo registry, Blender, and a global pipx mkdocs. Each worker runs `cargo clean` and removes its scratch files when it finishes. Tiny removes the worktree after merge and checks that it is gone.
