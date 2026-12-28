# Visual references (FATE-37 follow-up)

One frame per key scene, as the CI `visual` job renders it: 480 × 270,
headless on Mesa's software Vulkan (lavapipe) on `ubuntu-latest`, by
`fate-client-native --visual-smoke`. `fate-tools visual-check` compares a
run's frames with these; see `docs/guides/ci.md`, "Visual check".

To update one after an intended change, take the new frame from the failing
run's `visual` artefact, check it, copy it here and say why in the PR.
Frames from other GPUs (Metal, a desktop Vulkan driver) shade slightly
differently: use the CI frames.

| Frame | Scene | Tick |
| --- | --- | --- |
| `m1-start.png` | `m1.first_host` | 600 |
| `cargo-brake.png` | `test.cargo.brake` | 120 |
| `camp.png` | `test.camp` | 120 |
| `fleet-ambulance.png` | `fleet.ambulance` | 120 |
| `caves.png` | `test.caves` | 120 |
| `ford.png` | `world.ford` | 120 |
