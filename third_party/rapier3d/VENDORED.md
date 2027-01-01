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
3. **Ancestor-sparse multibody dynamics, in-place LU, and four-wide generic joints** (FATE-66).
   `src/dynamics/joint/multibody_joint/multibody.rs`,
   `src/dynamics/joint/multibody_joint/multibody_workspace.rs`,
   `src/dynamics/solver/joint_constraint/generic_joint_batch.rs`,
   `src/dynamics/solver/joint_constraint/joint_batch.rs`, and
   `docs/perf/phase-3-load.md`. Every golden replay stays byte-identical.
4. **A snapshot keeps the joint sets' pending island events** (FATE-62).
   `ImpulseJointSet::island_events`, `modified_joints`, `all_joints_modified`
   and `MultibodyJointSet::island_chain_events` were `serde(skip)`, while the
   persistent islands they update are serialized. A world saved between
   removing jointed bodies and the next step (a late joiner's world, captured
   on the tick a husk was cleared away) lost the unlinks, and its islands kept
   links to joints and bodies that were gone. A snapshot is now a few bytes
   longer (the four fields, empty after a step); a world restored with no
   events pending steps as it did before.
   `snapshot_after_removals` in `crates/sim/tests/conformance.rs`.

- Licence: Apache-2.0 (the package's `license` field). The published crate
  ships no licence file, so `LICENSE` here is the standard Apache License 2.0
  text.
- Used through `[patch.crates-io]` in the workspace `Cargo.toml`. To drop it,
  delete that entry and this folder once a rapier3d release solves multibody
  scenes in per-group substeps (patch 2 only makes it faster; without it no
  golden moves), then run the goldens (`scripts/ci/golden.sh`).
