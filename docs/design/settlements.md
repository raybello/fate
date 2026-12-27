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

## Code and tests

| Piece | Where |
| --- | --- |
| Layout, utilities and the craft gate | `crates/game/src/settlement.rs` (`SettlementDef`, `SettlementRecord`, `Settlements`, `CraftAccess`) |
| The record in the save | `SaveFile::settlements`; `mission::save_file` and `resume` carry it |
| The player's world | `terrain::attach_world_store`, `save_world`, `save_world_now`; the clients' `Demo::attach_world_store` |
| Tests | `settlement::tests` (water unlocks the smelter and Uncommon); `tests/settlement.rs` (the utilities survive the save; the player's world keeps its edits across a restart, and a terrain without a store keeps exact edits) |
