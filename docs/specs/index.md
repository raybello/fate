# Specs

Detailed specs mirror the Plane spec pages. Plane owns planning; once a
feature lands, the repo page is canonical, and any difference from Plane is
listed at the top of the page so the lead can update Plane.

| Page | Plane source | Covers |
| --- | --- | --- |
| [Technical conventions](conventions.md) | 05 · Technical conventions | Workspace, units, time, determinism, data, replays, CI, docs |
| [Phase 0](phase0.md) | 06a · Spec: Phase 0 | FATE-8 to FATE-21: workspace, core, physics wrapper and benchmark, runner, renderer bootstrap, threads, precision, CI, docs |
| [Physics benchmark](physics-benchmark.md) | FATE-13 results | `bench.vehicles30` on Rapier: step time, stability, determinism hashes, tuning experiments, cost centres |
| [Phase 1](phase1.md) | 06b · Spec: Phase 1 | FATE-22 to FATE-40: parts and assembly, drivetrain, tires, terrain, damage, cargo, stats, crafting, Mission 1 |
| [Phase 2](phase-2.md) | 07a · Spec: Phase 2 | FATE-41 to FATE-53, FATE-97 and FATE-98: the store and the SpacetimeDB module, loot, crafting, wrecks, economy safety, world saves, power, the garage, weapons, the Hollow, Conduit, Mission 2 |
| [Phase 3](phase-3.md) | 07b · Spec: Phase 3 | FATE-54 onwards: the netcode architecture, wire protocol and bandwidth budget; servers and activities as they land |
| [Replay format](replay-format.md) | 06a §6 | The `.fatereplay` v1 layout and `.hashes` files |
| [Power cell](power-cell.md) | FATE-24 | Energy drain, limp mode at 35% power |
| [Part data format](part-data-format.md) | 06b §1, FATE-22 | `data/parts` and `data/vehicles` formats, assembly rules, `detach`, `test.assembly` |
| [Asset pack](asset-pack.md) | 07b §11, FATE-65 | `fate.pak`: the format, web volumes, range requests, sizes |
| [Asset pipeline](asset-pipeline.md) | 06b §13, FATE-95 | Pack inventory, splitting the pickup into parts, hulls, anchors, `asset-check` and budgets |
| [Possession](possession.md) | 06b §16, FATE-36 | Targeting, hold-to-jump, vehicles and timed machines, cooldown, the forklift, tools without effects, events and VFX |
| [Mobile crane](crane.md) | FATE-125 (owner request) | The K-51 crane and its magnet: the rig, controls, PD boom control, the pendulum, the magnet, Mission 1 |
| [Mission and cutscene format](mission-format.md) | 06b §17, FATE-37 | Mission beats, objectives, events and areas; cutscene timelines and the camera spline; saves and resume |
| [Vehicle stats](vehicle-stats.md) | 06b §12, FATE-33 | The nine 0–100 stats from parts: estimators, constants, a worked example and every vehicle's stats |
| [Damage model](damage-model.md) | 06b §10, FATE-31 | Part health and damage from contacts, part loss, debris and salvage, wrecks, the events and effects; worked examples and every part's health |
| [Recipes](recipes.md) | 06b §15, FATE-35 | Recipe format, workbench crafting, part swaps in the garage, repair costs |
| [Item model](item-model.md) | 06b §14, FATE-34 | Materials, items and perk shapes, the inventory, salvage loot rolls, the yield guard and saves |
| [Vehicle assets](vehicle-assets.md) | FATE-108 | Splitting all 16 other pack meshes: config-driven `split_vehicle.py`, axles, panels, hulls, anchors, hitch and kingpin |

Phase 2 (07a) and Phase 3 (07b) are added when their phases start. Their
proposed numbers already feed the [Reference](../reference/README.md) pages.
