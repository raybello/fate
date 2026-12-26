# Item model, inventory and scavenging

FATE-34, Plane spec 06b §14. This page describes the shapes of materials,
items and the local inventory, how salvage is rolled, and the save format.
The systems themselves are described in
[game, Inventory and scavenging](../architecture/game.md#inventory-and-scavenging-fate-34).

??? warning "Differences from Plane (spec 06b §14 and FATE-34)"
    - **Loot counts units, and each material sets the grams in a unit**
      (`unit_g` in `data/materials_items.ron`: 1 kg for scrap steel, rubber
      and glass, 0.5 kg for copper wire, polymer and cloth). The table
      "8 to 15 scrap steel" means 8 to 15 kg.
    - **A wreck also gives 1 to 2 polymer.** Plane's example wreck has none,
      but the FATE-35 tyre recipe needs 500 g of polymer. With it, two
      wrecks pay for the tyres 81 % of the time (see the worked example).
    - **Ruins are salvage nodes too.** The houses now name `loot.ruin`, and
      the gas station has its own table, `loot.gas_station`.
    - **The scavenge range is measured from the node's footprint**, not its
      centre: 4 m from a circle around the prefab's boxes (2.3 m for a car
      wreck). From the centre, a driver beside a 4.2 m wreck would be out of
      range.
    - **Cargo that falls out of a bed is a pickup too.** FATE-32's fall-out
      uses the same `Pickup` component and collection system as debris. It
      waits 5 s (`cargo_pickup_delay_s`), so the vehicle that lost it can drive
      off, and is collected as an `ItemInstance` with the cargo id as its
      archetype and the `CARGO` flag.
    - **Pickups are collected by a distance test.** Each pickup has a sensor
      ball of the pickup radius, as Plane asks, but `PhysicsWorld` reports no
      sensor overlaps, so the game compares the player's distance with the
      radius. For a ball the two are the same test.
    - **The plausibility guard is a token bucket per material.** It holds
      600 kg, refills at 10 kg/s and applies to every source (scavenging,
      pickups and mining). One large explosion can reach it: what it turns
      away is reported as a `Refused` event.
    - **Every external Remove edit yields materials**, not only the shovel and
      explosion brushes. Edits carry no tool tag, and today those are the
      only Remove edits that players and scripts make.
    - **Material ids are strings** (`mat.scrap_steel`), and the inventory
      keeps a `BTreeMap<String, u32>` of grams.
    - **Prefabs are placed as one fixed body** made of their boxes. Breaking
      pieces off comes with the damage work.
    - **The HUD receives events but draws no bar yet.** The client overlay
      shows the inventory total (`INV … KG`). Clients run scripted scenarios
      until the player controller lands, so no key is bound to Interact yet.
    - **The web save was checked in a browser, not in CI.** CI's wasm job has
      no browser. The check is described in [Saves](#saves).

## Materials

Generated from `data/materials_items.ron`. Mining turns each voxel
material's yield (`data/materials.ron`) into the item that names it in
`from_voxel`:

--8<-- "reference/generated/materials-items.md"

## Items

```rust
pub struct ItemInstance {
    pub instance_id: u64,      // unique within the save; Inventory::add_item assigns it
    pub archetype: String,     // part archetype, e.g. "tire.all_terrain"
    pub rarity: Rarity,        // Common, Uncommon, Rare, Legendary, Exotic (data/rarity.ron)
    pub perks: Vec<PerkRoll>,  // empty in Phase 1; Phase 2 rolls them server-side (FATE-44)
    pub health: f32,           // condition, 0 to 1
    pub flags: u32,            // item_flags: EQUIPPED, LOCKED, CRAFTED, CARGO
}

pub struct PerkRoll {
    pub column: u8,            // perk column, from 0
    pub perk_id: String,       // a perk in data/perks/ (planned)
}
```

```mermaid
classDiagram
  class Inventory {
    materials: BTreeMap~String, u32~ grams
    items: Vec~ItemInstance~
    next_instance: u64
  }
  class ItemInstance {
    instance_id: u64
    archetype: String
    rarity: Rarity
    perks: Vec~PerkRoll~
    health: f32
    flags: u32
  }
  class PerkRoll {
    column: u8
    perk_id: String
  }
  class MaterialDef {
    id: String
    name: String
    tier: Rarity
    unit_g: u32
    from_voxel: Option~Material~
    icon: String
  }
  Inventory "1" o-- "*" ItemInstance
  ItemInstance "1" o-- "*" PerkRoll
  Inventory ..> MaterialDef : keys are ids
```

## Salvage loot

A salvage node rolls its table once per charge. Each line pays out with
probability $p$, and then gives a whole number of units $n$, drawn
uniformly from $[n_\min, n_\max]$. Each line always takes two draws from
the local loot stream (one for the chance, one for the count), so one
line's result never shifts the next. The stream is seeded from the node's
seed and the charge number.

--8<-- "reference/generated/loot-tables.md"

--8<-- "reference/generated/loot-chart.md"

The expected grams from one line, and the chance that two rolls of the
same line reach a target, are:

$$
E[g] = p \cdot \frac{n_\min + n_\max}{2} \cdot u, \qquad
P(n_1 + n_2 \ge k) = \frac{\#\{(n_1, n_2) : n_1 + n_2 \ge k\}}{(n_\max - n_\min + 1)^2}
$$

**Worked example: two wrecks for a set of tyres.** The FATE-35 all-terrain
tyre recipe needs 6 kg of rubber, 1.5 kg of scrap steel and 0.5 kg of
polymer. One wreck gives $E[g] = 1 \cdot \frac{2+5}{2} \cdot 1\ \text{kg} = 3.5\ \text{kg}$
of rubber, 11.5 kg of steel and 0.75 kg of polymer. Steel and polymer are
always enough: at least 16 kg of steel and 1 kg of polymer from two wrecks.
Rubber needs $n_1 + n_2 \ge 6$ with $n \in \{2, 3, 4, 5\}$. Of the 16
pairs, 13 qualify (every pair except (2, 2), (2, 3) and (3, 2)), so

$$
P = \frac{13}{16} = 81\ \%
$$

`test.scavenge` checks that both wrecks' totals fall inside the table's
ranges. With seed 1 it gets 24 kg of steel, 4 kg of rubber, 1.5 kg of copper
wire and 1.5 kg of polymer. With seed 2 it gets 6 kg of rubber.

## Rules and limits

--8<-- "reference/generated/scavenging.md"

The guard keeps a bucket per material that starts full at
$B = 600\ \text{kg}$ and refills at $r = B / 60\ \text{s} = 10\ \text{kg/s}$.
A yield $y$ at time $t$ is allowed up to what is left:

$$
\text{left}(t) = \min\left(B,\ \text{left}(t_0) + r\,(t - t_0)\right), \qquad
\text{added} = \min(y,\ \text{left}(t))
$$

**Worked example.** A 700 kg dig on a full bucket adds 600 kg and refuses
100 kg. Thirty seconds later the bucket holds $30 \times 10 = 300$ kg, so a
400 kg dig adds 300 kg. The unit test `the_guard_allows_600_kg_a_minute`
runs exactly this. Grams that the 5 t cap refuses go back into the bucket.

## Saves

A save is RON text: a `SaveFile` with a version and the inventory.

```text
(
    version: 1,
    inventory: (
        materials: {
            "mat.copper_wire": 1500,
            "mat.dirt": 262500,
            "mat.polymer": 1500,
            "mat.rubber": 4000,
            "mat.scrap_steel": 24000,
        },
        items: [],
        next_instance: 0,
    ),
)
```

| Platform | Store | Where |
| --- | --- | --- |
| Native | `FileStore` | `save/slot0.ron` (written to a temporary file, then renamed) |
| Web | `IdbStore` | IndexedDB database `fate`, object store `saves`, key `slot0` |
| Tests | `MemoryStore` | memory |

Phase 2 replaces these with fate-meta (FATE-43). The clients load slot 0
when a scene with an inventory starts, and save at most once a second while
it changes (and on exit, natively). Screenshot and benchmark runs never
touch the save.

**Web reload check.** Open `?scene=test.scavenge&seed=1` and let it run.
The canvas carries `data-inventory-g=293500` (31 kg of loot plus 262.5 kg
of dirt). After a reload, `data-save` reads `loaded` and the overlay shows
293.5 kg from the first frame. The run then adds the same loot again, to
587.0 kg:

| After reload (tick 75) | End of the second run |
| --- | --- |
| ![Reloaded: INV 293.5 KG at tick 75](../assets/img/fate-34/web-reload-loaded.jpg) | ![Second run done: INV 587.0 KG](../assets/img/fate-34/web-after-second-run.jpg) |
