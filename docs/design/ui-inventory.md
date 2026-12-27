# Inventory and garage

The inventory key opens one full screen (FATE-111): I or Tab, or a tap of View on a gamepad. The player's real vehicle stands on a turntable in the middle, with its part slots in two columns around it. Focusing a slot fans out the parts the player owns that fit it. Each part has a tooltip with its stat changes and a detail view with its perks. Equipping rebuilds the vehicle, and the model, the stat block and the driving all change.

The layout is our own and follows the conventions of loadout screens in looter games: the model in the centre, slots in columns, tooltips, a detail view. It uses the FATE-38 look ([UI and HUD](ui-hud.md)). How it is built: [ui architecture](../architecture/ui.md#inventory-and-garage-screen).

??? warning "Differences from Plane (FATE-111)"
    - **References.** The layout follows genre conventions, by the lead's FATE-38 decision; no reference screenshots were used or committed.
    - **The turntable is the vehicle in the world.** The camera circles the player's vehicle where it stands, with the sides of the screen dimmed, rather than drawing a copy into a separate render target. So the model is always the live, part-level vehicle, and swaps show at once.
    - **Empty slots.** No weapons, brakes, cooling or utility parts exist yet, so those slots show as empty mounts. The pickup's `BED H` mount shows its bed mount.
    - **Weapon mounts come from the vehicle** (FATE-109): one slot per mount in its file, labelled as on the HUD (`HOOD L`, `ROOF M`), not a fixed light, medium and heavy trio. A weapon fits an empty mount of its size (the size word in its id); `garage::fit` refuses another size.
    - **Perks, tuning and mods** are Phase 2 (FATE-44). The detail view draws the perk grid from the part's perk columns and the item's rolls, and leaves out tuning and mods until parts have them. Today's parts have no perk columns, so the grid appears with representative data only (`--garage-demo`).
    - **Lineage icon.** It shows the super icon until lineages exist.
    - **The exotic limit** is enforced in `garage::fit` (one exotic part and one exotic weapon), not only in the UI. Since FATE-98 it is one of the rules of `garage::validate_fit`, which the garage ops share ([Garage and vehicle selection](garage.md)).

## Rotating and swapping

![Rotating, choosing mud tyres and fitting them](../assets/img/ui/garage-swap.gif)

The GIF is rendered headless by `fate-client-native --garage-capture docs/assets/img/ui` in `test.craft.fit`, with tyres given to the inventory. It shows four steps:

1. The turntable turns.
2. The Tyres slot fans out the owned tyres.
3. Mud tyres are focused. The tooltip and the stat block show the change: grip −25, traction +31.
4. The mud tyres are fitted. The slot, the model and the stats update, and the turntable turns on.

| Before | Choosing | After |
| --- | --- | --- |
| ![Before](../assets/img/ui/garage-before.jpg) | ![Fan and tooltip](../assets/img/ui/garage-fan.jpg) | ![After](../assets/img/ui/garage-after.jpg) |

## Layout

```text
┌──────────────────────────────────────────────────────────────────────────┐
│ ✦ Utility pickup            [ VEHICLE ] [ INVENTORY ]                     │
│   4×4 pickup · Possessed                                                  │
│ WEAPONS AND CORE                                 DRIVETRAIN AND SYSTEMS    │
│ ┌ BED H       ┐                                  ┌ Engine        ┐        │
│ ┌ HOOD L      ┐            vehicle on a          ┌ Transmission  ┐        │
│                            turntable             ┌ Differential  ┐        │
│ ┌ Core chip   ┐       (drag / right stick,       ┌ Suspension    ┐        │
│                         wheel / triggers)  ▢ ▢ ▢ ┌ Tyres ×4      ┐ ← fan  │
│                    ┌ tooltip ──────┐             ┌ Brakes        ┐        │
│                    │ Mud tyres     │             ┌ Armour        ┐        │
│ ┌ VEHICLE STATS ┐  │ Rare · tire   │             ┌ Power cell    ┐        │
│ │ Top speed ▬▬  │  │ Grip ▬▬  50   │             ┌ Cooling       ┐        │
│ │ Grip ▬▬▬ −25  │  │ vs fitted …   │             ┌ Utility       ┐        │
│ │ Traction +31  │  └───────────────┘                                      │
│ hints                                                                     │
└──────────────────────────────────────────────────────────────────────────┘
```

| Element | What | Conventions it uses |
| --- | --- | --- |
| Centre | The vehicle on a turntable | Model centre stage; it turns slowly by itself after 2 s idle; drag or the right stick turns it, the wheel or the triggers zoom |
| Header | Vehicle name and class, lineage icon; Vehicle and Inventory tabs | Name top-left; tabs top-centre, switched with RB/LB (Shift/Ctrl) or a click |
| Left column | The vehicle's weapon mounts (FATE-109); core chip | Weapons on one side, the rest on the other; empty mounts drawn dashed |
| Right column | Engine, transmission, differential, suspension, tyres, brakes, armour, power cell, cooling, utility | One slot per system; the fitted part's name in its rarity colour; condition bar; "n owned" when spares exist |
| Fan | Owned parts that fit the focused slot | Tiles fan out towards the model; rarity strip along the bottom; ×n for sets |
| Tooltip | The focused part | Rarity-coloured header, archetype, key stat bars, main perk, then the vehicle stat changes against the fitted part in green and red |
| Stat block | The nine stats (FATE-33), 0–100 | Bars with the focused option's change drawn on them; no power level |
| Hints | Buttons for what can be done now | Keyboard and gamepad glyphs together |

**Multi-mount slots.** Tyres cover the four wheel anchors, Suspension the arms and hubs, and Armour the body panels.

- A tyre card stands for a set (×4). Equipping fills as many mounts as there are identical items (same part and rarity), taking mounts that hold something different first.
- An armour sheet replaces one panel at a time.
- A slot of different parts names them all ("Front trailing arm, Hub and knuckle, …").

## Part detail

E or Ⓧ on a part opens its detail view.

| Live part (mud tyres) | With perks (representative data) |
| --- | --- |
| ![Detail](../assets/img/ui/garage-detail.jpg) | ![Detail with perks](../assets/img/ui/garage-detail-design.jpg) |

The view shows:

- the archetype's intrinsic line;
- the perk columns as a grid of hexagons, with the rolled perk filled and named beside the grid;
- tuning and mod sockets (Phase 2);
- the exact numbers as bars: kW, N·m, rpm, grip, traction, radius, mass, health;
- a lore line.

Names, intrinsics and lore come from `data/part_text.ron`; the numbers come from the part files.

## Inventory tab

![Inventory tab](../assets/img/ui/garage-inventory.jpg)

The inventory tab is a grid of everything held. Parts are grouped by part, rarity and perks with a count. Materials show their weight.

- **Filters.** The chips filter by slot and by rarity. On a gamepad, Ⓨ (F) cycles the slot filter and L3 (C) the rarity filter.
- **Cards.** A focused part shows its tooltip, and E or Ⓧ opens its detail.

## Rules

| Rule | Where | Message |
| --- | --- | --- |
| Equip only at a garage or workbench (or with the mission's field toolkit) | `garage::can_work_on`, checked by `garage::fit` | Tooltip footer: "Equip at a garage or workbench"; Ⓐ does nothing |
| One exotic part and one exotic weapon per vehicle | `garage::validate_fit` (FATE-98), for every swap in `garage::fit` | "Can't fit: one exotic part per vehicle" |
| A part keeps its rarity and perks through swaps | `garage::Fitted` on the vehicle | — |
| A part must match the mount's kind; the bed must be empty | `garage::fit` (FATE-35) | "Can't fit: …" |

## Proof that a swap changes the vehicle

`cargo test -p fate-game --test garage_swap` fits Rare mud tyres in place of street tyres at the workbench in `test.craft.fit`, then drives at half throttle for 4 s on asphalt:

| | Street tyres | Mud tyres |
| --- | --- | --- |
| Grip score | 69 | 44 |
| Traction score | 31 | 63 |
| Distance in 4 s, half throttle, asphalt | 9.14 m | 8.66 m |

The test checks that grip falls, traction rises and the street tyres get further (by more than 2 %). Two more tests check the rules:

- `a_fitted_part_keeps_its_rarity_when_it_comes_off`: the mud tyres come back as Rare items when the street tyres go back on.
- `one_exotic_part_per_vehicle`: a second exotic part is refused and stays in the inventory.

## Web

![Garage screen in the browser](../assets/img/ui/garage-web.jpg)

The screen in Orca's Chromium pane at 1280 × 720 (`?scene=test.craft.fit&menu=garage`).

A frame of the garage screen costs:

| Backend | CPU | GPU |
| --- | --- | --- |
| WebGPU | 1.96 ms | 1.51 ms |
| WebGL2 | 2.43 ms | no timestamps |

Without the screen, the same scene costs 1.64 ms CPU. The 60 fps budget is 16.7 ms.

These figures come from the canvas's `data-cpu-ms` and `data-gpu-ms` attributes. They are smoothed costs of our frame callback, so they don't depend on how often the browser schedules frames. The pane was a background window during the measurement and ran at the browser's 12 fps throttle. Each frame then stepped several sim ticks, so at 60 fps a frame costs less.
