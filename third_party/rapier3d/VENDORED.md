# rapier3d 0.36.1, vendored (FATE-131)

This is rapier3d 0.36.1 exactly as published on crates.io (Dimforge,
<https://github.com/dimforge/rapier>), imported unchanged in one commit. Fate's
only change is the next commit on top, so `git log -p third_party/rapier3d`
shows the patch on its own. See `docs/perf/round-2.md` and the ADR 0005
amendment for what it does and why.

- Licence: Apache-2.0 (the package's `license` field). The published crate
  ships no licence file, so `LICENSE` here is the standard Apache License 2.0
  text.
- Used through `[patch.crates-io]` in the workspace `Cargo.toml`. To drop it,
  delete that entry and this folder once a rapier3d release solves multibody
  scenes in per-group substeps, then run the goldens (`scripts/ci/golden.sh`).
