# rapier3d 0.36.1, vendored (FATE-131)

This is rapier3d 0.36.1 exactly as published on crates.io (Dimforge,
<https://github.com/dimforge/rapier>), imported unchanged in one commit. Fate's
changes are the commits on top, so `git log -p third_party/rapier3d` shows each
patch on its own:

1. **Substeps per solve group in scenes with multibody joints** (FATE-131).
   `docs/perf/round-2.md` and the first ADR 0005 amendment.
2. **Serial joints solved four at a time, bit for bit the same** (FATE-66).
   `src/dynamics/solver/joint_constraint/joint_batch.rs`,
   `docs/perf/phase-3-load.md` and the second ADR 0005 amendment.

- Licence: Apache-2.0 (the package's `license` field). The published crate
  ships no licence file, so `LICENSE` here is the standard Apache License 2.0
  text.
- Used through `[patch.crates-io]` in the workspace `Cargo.toml`. To drop it,
  delete that entry and this folder once a rapier3d release solves multibody
  scenes in per-group substeps (patch 2 only makes it faster; without it no
  golden moves), then run the goldens (`scripts/ci/golden.sh`).
