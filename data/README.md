# data/

Balance data, in RON, loaded with serde. Subfolders arrive with the systems that
use them: `parts/`, `perks/`, `loot/`, `vehicles/`, `weapons/` and `missions/`.

Rules (conventions page 05):

- Every file starts with `version: N`.
- Loaders reject unknown fields.
- A unit test loads every file.

Files:

- `rarity.ron`: rarity tiers.
- `materials.ron`: the voxel terrain materials (FATE-26).
- `parts/`: one `PartDef` per file (FATE-22). See `docs/specs/part-data-format.md`.
- `vehicles/`: one `VehicleDef` per file: the primitive `pickup_4x4.ron` and the art `pickup_4x4_art.ron`.
- `asset_budgets.ron`: limits checked by `fate-tools asset-check` (FATE-95).
- `tire_model.ron`: tyre-model constants (FATE-25).
- `graphics.ron`: the Low, Medium and High graphics presets (FATE-30). Schema in `fate_core::visual`.
- `lighting.ron`: time-of-day lighting presets, `noon` and `dusk` (FATE-30).
- `materials_items.ron`: crafting materials held in the inventory, with grams per unit and the voxel each is mined from (FATE-34).
- `activities/*.ron`: one activity per file: its scene, player minimum, phase lengths, reconnect grace, scoring and aim-snap logging (FATE-56). See `docs/architecture/server-activity.md`.
- `loot/salvage_*.ron`: salvage loot tables for wrecks, ruins and the gas station (FATE-34).
- `loot/<source>.ron` (the rest): server loot tables by source, rolled by `fate_meta::loot` (FATE-44). See `docs/design/loot.md`.
- `perks/*.ron`: perk pools by archetype family: the stock perk and the random columns (FATE-44).
- `audio.ron`: the mixer (voices, distance roll-off) and the synthesis parameters of every sound (FATE-39).
- `possession.ron` and `possessables/`: possession range, hold time and targeting, and each possessable's kind, verbs, control time and cooldown (FATE-36).
- `missions/`: story missions as beats with triggers, objectives and events, placed by named areas (FATE-37, Mission 1 `m1_first_host.ron`).
- `cutscenes/`: in-engine cutscene timelines: camera spline keys, event keys and subtitles (FATE-37).
- `stats.ron`: the 0–100 stat ranges and estimator constants (FATE-33). See `docs/specs/vehicle-stats.md`.
- `damage.ron`: contact damage, spread and underbody rules, wreck rules, debris life, salvage share and material bills per part kind (FATE-31). See `docs/specs/damage-model.md`.
- `recipes/`: one crafting recipe per file (FATE-35), including the refining recipes `refine_*.ron` whose output is a material (FATE-45). See `docs/specs/recipes.md` and `docs/design/crafting.md`.
- `progression.ron`: the story pacing and income model behind `fate-tools balance craft` (FATE-45). Nothing in the game reads it. See `docs/design/progression.md`.
- `crafting.ron`: the workbench radius and the repair fraction (FATE-35).
- `structures/`: fixed buildings drawn from a glb, with doors: the garage bay and its pad, the parts shelf (FATE-98). A new file must also be added to `fate_game::structure::STRUCTURES` (a test checks this).
- `garage.ron`: garage capacity, the exotic limits, the frame rating, construction machines, needed part kinds and the loaner (FATE-98). See `docs/design/garage.md`.
- `core_chips.ron`: the alien's four chip slots, the six stats, the points per rarity, the cap and the stat effects (FATE-51). See `docs/design/core-chips.md`.
- `lineages/`: one alien lineage per file, with its abilities' numbers; only Conduit is selectable in Phase 2 (FATE-51). See `docs/design/lineages.md`.
- `economy.ron`: economy safety (FATE-48): the daily caps, the plausibility margin and yield table, the claim rate and the rate limit. See `docs/design/economy-safety.md`.
- `matchmaking.ron`: the orchestrator's times: polling, the longest wait, token life and server start (FATE-60). See `docs/architecture/matchmaking.md`.
- `meta.ron`: the meta-game store rules (FATE-42): the starter kit, the daily caps and solo yield table, crafting costs by rarity, tuning, dismantling, wrecks and the Exotic limits. See `docs/architecture/meta.md`.
- `weapons/mg.ron`: weapon mount turn rates and pitch limits, the machine gun archetypes, the stats every machine gun shares (muzzle speed, magazine, heat, falloff, spread) and armour mitigation (FATE-49). See `docs/design/weapons.md`.
- `perks/weapons.ron`: weapon perks by column, with their stat mods and conditional hooks (FATE-49).
- `scavenging.ron`: scavenge hold time and range, pickup radius, the 5 t cap and the 600 kg/min yield guard (FATE-34).
- Engine, gearbox, differential and power-cell stats live in their part files (FATE-24): `parts/engine_*.ron`, `trans_*.ron`, `diff_*.ron`, `battery_*.ron`. Per-surface grip lives in `parts/tire_*.ron`.

A new file under `parts/` or `vehicles/` must also be added to
`crates/game/src/content.rs` (a test checks this).

`fate-tools docs-gen` renders these files into
`docs/reference/generated/`; regenerate after every data change (see
`docs/guides/writing-docs.md`).
