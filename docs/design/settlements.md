# Settlements

FATE-52, spec 07a §13: the settlement camp is the player's home, at the world generator's settlement
site, about 1.2 km from the spawn town along the dirt road and over the ford (Mission 1's
destination). Mission 2, "Running Water", gives it water. Its layout is data
(`data/settlements/camp.ron`, read by `fate_game::settlement`), and its state is a record in the save.

!!! info "Differences from Plane (FATE-52, spec 07a §13)"
    - **The camp is a record inside the player's world, not a world of its own** (decided with
      Tiny). The solo map (the spawn town, the roads and the camp) is the player's
      `PlayerWorld`, which persists its terrain edits (FATE-47). `WorldKind::Settlement` is kept
      for hosted settlements later. Mission maps stay `Activity` and reset every run.
    - **The settlement site is the world generator's `Settlement` anchor**, the same one
      Mission 1 uses, not a separate `settlement_site` flag. The camp's offsets match Mission 1's
      areas, so Mission 1 and its golden replay are unchanged.
    - **The grid point is a slot only.** FATE-97 adds its charging logic and binds to the slot.
    - **The garage bay stands beyond the garage pad slot, not on it.** The slot is Mission 1's
      `camp_pad`, where the player arrives and resumes, so the bay stands 6 m further along the
      road with its opening towards the town and the pad in front of it.
    - **The camp's static props are prefabs with box collision, drawn from their models.** Their
      `COL_*` hulls are in the glbs, but making them structures would embed their geometry in the
      web build, which is at its 8 MB budget. The garage bay and its shelf are structures
      (FATE-98), because the door moves.
    - **Project progress, contributions and mission loot go through fate-meta's `MetaStore`**
      (the in-process store in solo), with no local stand-ins. They arrive with Mission 2.

## The player's world and the camp

```mermaid
flowchart TB
  subgraph PW["The player's world: WorldKind::PlayerWorld, edits persist (FATE-47)"]
    town["Spawn town"]
    road["Dirt road and ford, 1.2 km"]
    subgraph camp["The camp: a settlement record (utilities)"]
      wb["Workbench"]
      pad["Garage pad (FATE-98)"]
      grid["Grid point (FATE-97)"]
      seed["Crystal seed"]
      smelt["Smelter (needs water)"]
    end
    town --> road --> camp
  end
  act["Activity maps: WorldKind::Activity, edits reset every run"]
  host["Hosted settlements later: WorldKind::Settlement"]
```

The save names the player's world (`SaveFile::world`). On the solo map both clients attach a world
store after the save loads and before play: files under `save/worlds/` on desktop, IndexedDB on
the web. The terrain rebuilds its loaded chunks from the saved edits, and every edit from then on
is journaled. A save without a world gets a new player world, seeded from the terrain.

## The camp

--8<-- "reference/generated/settlement-camp-slots.md"

A slot that needs a utility appears once the camp has it: the smelter appears with water.

## What the camp builds

Each slot lists its builds in `camp.ron`: prefabs (`data/prefabs`, box collision) or structures
(`data/structures`, `COL_*` hulls and doors). Once Mission 1 has unlocked the camp, and a slot's
needs are met, the camp places its builds when a scene is built or a save resumes, never mid-run
(`settlement::spawn_structures`). The workbench and the seed have none: Mission 1's beats place
them.

--8<-- "reference/generated/settlement-camp-plan.md"

A build at slot offset $(s_r, s_f)$ with its own offset $(o_r, o_f)$ and turn $\psi$ goes at

$$
\mathbf{p} = \mathbf{a} + (s_r + o_r)\,\hat{\mathbf{r}} + (s_f + o_f)\,\hat{\mathbf{f}},
\qquad
q = R_y\!\left(\operatorname{atan2}(-f_x, -f_z)\right) R_y(\psi),
$$

where $\mathbf{a}$ is the settlement anchor, $\hat{\mathbf{f}} = (f_x, 0, f_z)$ is the road's
direction away from the town and $\hat{\mathbf{r}} = (-f_z, 0, f_x)$ is its right. The first turn
points a model's $-Z$ along the road; $\psi = 180°$ points it back at the town. Each build stands on
the ground at its own $(x, z)$.

Worked example: with the road running $+X$ from the town, $\hat{\mathbf{f}} = (1, 0, 0)$ and
$\hat{\mathbf{r}} = (0, 0, 1)$. The garage bay is at slot $(-4, 18)$ plus $(0, 6)$, so it stands
at $x = 24$, $z = -4$. Its turn is $R_y(\operatorname{atan2}(-1, 0)) R_y(180°) = R_y(-90°) R_y(180°)
= R_y(90°)$, which takes the bay's opening ($-Z$) to $-X$, back towards the town. The pad starts
4 m out from the opening, at $x = 20$, and reaches 7 m. A vehicle resumed on the slot, at
$x = 18$, is 2 m from the pad's centre, so the HUD offers Garage, and its nose (2.5 m ahead) is
about 1.9 m short of the bay's front at $x \approx 22.4$ (the bay is 3.24 m deep).

![The camp after Mission 1 with water: the garage bay and shelf beyond the pad, the workbench, tent, seed, grid pylon and smelter (native, test.camp)](../assets/img/fate-52/camp-orbit.gif)

| Native, one side | Native, the other side | Web (WebGPU, headless Chromium) |
| --- | --- | --- |
| ![The camp from one side](../assets/img/fate-52/camp-0.jpg) | ![The camp from the other side](../assets/img/fate-52/camp-2.jpg) | ![The camp in the web client: the pickup on the pad with the Garage prompt](../assets/img/fate-52/camp-web.png) |

`test.camp` is the scene in the captures: Mission 1's map resumed after Mission 1, on the pad,
with water (`?scene=test.camp` on the web, `--camp-capture <dir>` for the native captures).

## The camp's models

Made with the owner's GenCraft and TRELLIS.2 pipeline (prompts in
`assets/props/<id>/<id>.prompt.md`, seed 52), optimised in Blender to 12,000 triangles and
1024 px JPEG textures, then named and given one `COL_<id>` hull each by
`tools/blender/name_camp_props.py`. None of them move. The prefab's pieces stay the collision; the
client draws the glb's `<id>` node in their place once it streams in
(`structure::StructureModel`, the garage bay's path).

| Prop | Node | Size (m, w × d × h) | Triangles | Hull vertices | Placed by |
| --- | --- | --- | --- | --- | --- |
| Workbench | `workbench` | 1.70 × 1.27 × 1.40 | 12,000 | 59 | Mission 1 |
| Camp tent | `camp_tent` | 3.62 × 3.23 × 1.90 | 12,000 | 49 | Mission 1 |
| Crystal seed | `crystal_seed` | 2.35 × 2.37 × 2.70 | 12,000 | 60 | Mission 1 |
| Grid pylon | `grid_pylon` | 1.15 × 1.05 × 3.20 | 12,000 | 59 | the camp (`grid_point`) |
| Smelter | `smelter` | 2.28 × 1.34 × 2.00 | 12,000 | 60 | the camp (`smelter`, with water) |

## Utilities

The camp's record holds its utilities as bits (`SettlementRecord::utilities`), using fate-meta's
`Utility::bit`, the same bits as the account view (`AccountView::utilities`): water is 16, power
is 32. Crafting at the camp is gated by them. The workbench and Common crafting are always there,
and each utility adds what it unlocks:

--8<-- "reference/generated/settlement-camp-utilities.md"

Worked example: before Mission 2 the camp has no utilities, so a Smelter recipe is refused ("the
camp has no Smelter yet"), and so is an Uncommon recipe at the workbench. Once Mission 2 grants
water (bit 16), the smelter appears and Uncommon recipes at it are allowed. Rare recipes are still
refused until a later utility unlocks them.

## Projects

A settlement project is built from contributed materials, and its completion unlocks utilities
(`data/settlements/projects.ron`, loaded by the store, FATE-136). The store owns its progress:
`contribute(project, mats)` takes materials from the account up to what the project still needs,
and the call that completes it sets the project's utilities on the account. The camp has one so
far, from Mission 2:

| Project | Needs (units) | Unlocks |
| --- | --- | --- |
| `project.water_works` | 200 scrap steel, 80 copper wire, 40 polymer | Water, Smelter |

A mission contributes through its `Contribute` objective (see
[Mission 2: the water works](missions/m2-running-water.md#the-water-works)).

## Code and tests

| Piece | Where |
| --- | --- |
| Layout, utilities and the craft gate | `crates/game/src/settlement.rs` (`SettlementDef`, `SettlementRecord`, `Settlements`, `CraftAccess`) |
| The record in the save | `SaveFile::settlements`; `mission::save_file` and `resume` carry it |
| The player's world | `terrain::attach_world_store`, `save_world`, `save_world_now`; the clients' `Demo::attach_world_store` |
| The builds | `settlement::{Build, Placed, CampSite, camp_site, spawn_structures}`; the scene `test.camp` |
| Tests | `settlement::tests` (water unlocks the smelter and Uncommon; every build exists; the bay faces the town); `tests/settlement.rs` (the utilities survive the save; the player's world keeps its edits across a restart, and a terrain without a store keeps exact edits; after Mission 1 the camp places its bay, shelf and pylon, the smelter only with water, the pad covers the slot where the player resumes, and a second resume places nothing twice) |
