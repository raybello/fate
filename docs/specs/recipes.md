# Recipes, the workbench and the garage

FATE-35, Plane spec 06b §15. This page covers the recipe format, crafting
at the workbench, part swaps and repair. The systems are described in
[game, Crafting and garage](../architecture/game.md#crafting-and-garage-fate-35).
The materials come from scavenging (see the [item model](item-model.md)).

??? warning "Differences from Plane (spec 06b §15 and FATE-35)"
    - **Recipes have a `count`.** One all-terrain or street tyre craft makes
      a set of four tyres. Plane's bill (6 kg rubber, 1.5 kg steel, 0.5 kg
      polymer) buys the whole set, which is what two wrecks pay for.
      `count` defaults to 1.
    - **Traction and grip are the FATE-33 stats.** FATE-35 first shipped an
      interim average of the tyres' 0–100 numbers. Since FATE-33,
      `garage::stats_of` returns the full [vehicle stats](vehicle-stats.md),
      and `test.craft.fit` compares them with `stats::compare`.
    - **A swap reassembles the whole vehicle.** Plane says to detach the old
      part and assemble the new one. The garage tears the vehicle down and
      assembles the edited definition at the same pose. That keeps the mount
      order valid for any part, and the measured rebuild still fits in 5 ms
      (see [Part swaps](#part-swaps)). A loaded bed must be unloaded first.
    - **Crafted items carry no fixed perk yet.** Dropped Commons carry
      their perk file's stock perk (FATE-44); crafted Commons have an empty
      `perks` list.
    - **The format and the repair formula are shared with the store**
      (`fate_meta::craft`, FATE-45). Refining recipes (`refine_*.ron`) make
      a material, at the smelter or fabricator; the Phase 1 workbench never
      runs them.
    - **Repair needs a recipe.** The material bill is the recipe that makes
      the part, so the pickup's stock panels, which no recipe makes, cannot
      be repaired yet.
    - **The winch is data only**, as Plane says: it can be crafted, but
      there is no winch part to fit.
    - **`spawn_vehicle_in` and `track_in`** are `World` versions of
      `vehicle::spawn_vehicle` and `physics::track`, so that exclusive
      systems (the garage in a scenario, later the UI) can rebuild a vehicle.

## Recipe format

```text
(
    version: 1,
    id: "recipe.tire.all_terrain.common",
    output: "tire.all_terrain",      // a part id (data/parts/)
    count: 4,                        // items per craft (default 1)
    rarity: Common,
    station: Workbench,              // Workbench | Smelter | Fabricator | Foundry
    inputs: [("mat.rubber", 6000), ("mat.scrap_steel", 1500), ("mat.polymer", 500)],
    time_s: 8.0,
    requires_pattern: false,         // patterns are FATE-45
)
```

Loaders reject unknown fields, unknown materials and empty bills. A test
checks that every recipe's output is a part, except the data-only winch.
Generated from `data/recipes/*.ron` and `data/crafting.ron`:

--8<-- "reference/generated/recipes.md"

--8<-- "reference/generated/recipes-chart.md"

## Crafting

`craft::can_craft(inventory, recipe, station)` refuses a craft at the wrong
station, one that needs a pattern, and one the inventory cannot pay for.
`CraftError::Missing` lists every short material with what is needed and
what is held. `craft::craft` spends the inputs and adds `count` items, each
flagged `CRAFTED` at full health. In play, `craft::start_craft` spends the
inputs at once and queues a `CraftJob`. The items arrive `time_s` later
(8 s, 480 ticks).

## Part swaps

```mermaid
sequenceDiagram
  participant P as Player
  participant G as garage::fit
  participant I as Inventory
  participant V as Vehicles
  P->>G: (ANCHOR_wheel_fl, item 1) … (ANCHOR_wheel_rr, item 4)
  G->>G: within 10 m of a Workbench, or FieldToolkit on?
  G->>V: same part kind at each anchor? bed empty?
  G->>V: tear down: remove bodies, despawn entities
  G->>V: spawn_vehicle_in(edited definition, same pose)
  G->>I: remove items 1–4, add the old parts with their health
  G-->>P: SwapReport (removed, fitted, rebuild ms)
```

The new definition replaces the part id at each anchor and is kept on the
vehicle (`Loadout`), so the next swap starts from it. The player, the
driver input and the terrain focus follow the rebuilt bodies. A part can
only replace one of the same kind: a tyre cannot go where a door goes.

`test.craft.fit` crafts all-terrain tyres and fits them in place of the
pickup's street tyres. The [vehicle stats](vehicle-stats.md) change like this
(the tyre parts' own 0–100 numbers, from the parts table, are in brackets):

| Fitted tyres | Traction | Grip |
| --- | --- | --- |
| `tire.street` | 31 (40) | 69 (75) |
| `tire.all_terrain` | 53 (65) | 63 (65) |
| Change | +21 (+25) | −6 (−10) |

The rebuild takes 4.2 ms in a debug build on an M1 Pro, and
0.85 ms in release (budget 5 ms; `test.craft.fit` asserts it in release builds).

## Repair

The cost of bringing a part from health $h$ (0 to 1) back to full is a
fraction $f$ of its recipe's per-item bill, times the missing fraction,
rounded up to whole grams for each material $m$:

$$
c_m = \left\lceil f \cdot (1 - h) \cdot \frac{g_m}{n} \right\rceil
$$

where $g_m$ is the recipe's grams of $m$ and $n$ its `count`.

**Worked example.** An all-terrain tyre at half health: $f = 0.3$,
$1 - h = 0.5$, $n = 4$. Rubber costs
$\lceil 0.3 \times 0.5 \times 6000 / 4 \rceil = \lceil 225 \rceil = 225$ g,
steel $\lceil 56.25 \rceil = 57$ g and polymer $\lceil 18.75 \rceil = 19$ g.
`test.craft.fit` damages the front-left tyre to half health, repairs it and
checks exactly this bill. The script runs `garage::repair_part` on the
fitted part, or `craft::repair_item` on an item in the inventory.

## Where you can work

`Workbench` entities mark the camp's benches (Mission 1 places the first
one, FATE-37). Swaps and repairs need the vehicle's frame within 10 m of one,
measured on the ground plane. The mission-scoped `FieldToolkit` resource lifts
that limit, for Mission 1's roadside tyre change. Missions turn it on and off,
and it is not saved.
