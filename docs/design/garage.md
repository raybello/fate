# Garage and vehicle selection

FATE-98, Plane spec 07a §9 (owner-approved, FATE-89). The player keeps their
vehicles in a garage at the settlement. Before an activity they pick exactly
one vehicle that can drive, and it is locked for the run. Mount contents,
weapons included, are swapped only at a garage. Possession is temporary and
never changes a garage vehicle.

The code is `fate_game::garage` and every number is in `data/garage.ron`:

- `fitting` holds the rules and [`validate_fit`](#fitting-rules).
- `roster` holds the garage itself and its ops.

!!! info "FATE-98 in parts"
    The model (the garage, the fitting rules, the ops, the solo save), the
    scrap loaner, the garage screen with the pick before a run, and the
    garage pad (the workshop bay with its up-and-over door and the parts
    shelf, made with GenCraft and TRELLIS.2).

??? warning "Differences from Plane (spec 07a §9 and FATE-98)"
    - **The garage is the store's** (FATE-43, FATE-136). Every change goes
      through one `GarageOp` (`equip`, `unequip`, `rename_vehicle`, plus
      `assemble`, `select` and `release`) behind the `GarageStore` trait. In
      store mode (both clients) `StoreGarage` sends each op to fate-meta
      (the SpacetimeDB `vehicle` table and `my_garage` view, or the
      in-process solo store), and the client's `Garage` is a projection of
      the store's rows. A save from before the store imports once,
      crash-safely. `SoloGarage` (the save's `SaveFile::garage`) remains for
      headless scenes and the golden replays, which run with the store off.
      "Enforced by the reducer" is tested on `roster::apply`, which both
      paths call, with no UI in the way.
    - **"Frame rating" is defined here.** Plane says total mass stays within
      the frame rating but gives no number. The rating is
      `frame_rating` (1.25) times the mass of the vehicle file's stock
      parts, so each class gets 25 % headroom without a per-frame table. See
      [the formula](#frame-rating).
    - **The loaner is a scrap art pickup** (owner decision, FATE-100):
      `vehicle.pickup_4x4_art` named "Scrap loaner", from `garage.ron`'s
      `loaner`. It has street tyres in place of all-terrain ones, every part
      at 35–50 % condition (each part its own, fixed by its anchor), no
      weapons, and a rust finish. Plane calls it a "Common pickup" in §5.
      FATE-46 uses the same definition after a wreck in an activity, so
      there is one loaner. It is never a garage row, so it cannot be broken
      down.
    - **Construction machines are listed by id** (`construction`, today the
      K-51 crane). A vehicle class has no "construction" flag: the crane is a
      `Truck` with no weapon mounts. A listed machine takes no weapon even if
      its file gained a mount, and it never enters a garage.
    - **Needed parts.** Plane says Assemble "checks that the vital parts are
      present". Here every mount of a `needs` kind must be filled: engine,
      gearbox, power cell, core chip, suspension, tyres and the bed. The
      list is longer than the damage model's three vital kinds because a
      vehicle without arms or hubs cannot hold its wheels. Panels and
      weapons can start empty. The same parts can be swapped but never
      taken off.
    - **The pad holds one live vehicle.** Focusing a vehicle on the roster
      swaps it in where the player's vehicle stands, so the existing parts
      screen (FATE-111) fits parts on it unchanged and every rule still
      runs through `validate_fit`. Each swap writes the outgoing vehicle
      back to its garage record. Plane does not say how the 3D car is
      shown; this keeps one physics vehicle at the pad.
    - **The pick is a mission flag.** `start.choose_vehicle` in a mission
      file opens the pick before the run. Mission 1 keeps its story pickup
      (false). When it completes, that pickup becomes the first garage
      vehicle, so Mission 2 and later can ask for the pick. Until FATE-60's
      matchmaking, the solo mission start is the only activity.
    - **The garage bay stands at the camp once Mission 1 is done** (FATE-52),
      beyond the camp's `garage_pad` slot (`data/settlements/camp.ron`), with
      the pylon and later the smelter
      (`after_mission_1_the_camp_places_its_bay_pylon_and_with_water_its_smelter`).
      `test.garage` and `test.garage.drive` still stand it alone for the
      captures. `structure::spawn` places it wherever a scene or a mission
      spawn asks for it.
    - **The door is up-and-over, not a roll-up shutter.** A shutter sliding
      straight up would stand above the 3.4 m roof. The door turns 90° about a
      hinge at the top of the opening and lies flat under the roof.
    - **Repair is one action for the whole vehicle.** Plane lists repair
      (FATE-45) among the garage screen's actions; a repair is per part.
      The roster's Repair restores every damaged fitted part that can be
      repaired, for one bill shown first (see [Repair](#repair)).
      Break down is in the model (FATE-46): the sim marks a garage vehicle
      wrecked with each part's damage (`roster::note_wrecks`, on
      `damage::WreckEvent`), and `GarageOp::BreakDown` turns it into parts
      and scrap steel (see [Wrecks](wrecks.md)).
    - **Every part with a material bill can be repaired** (FATE-136 part 4).
      A part with no recipe is priced from FATE-31's bill for its kind and
      mass, so engines and frames are repaired too. The card asks the same
      rule as the store.

## The model

```mermaid
flowchart LR
    UI[Garage screen<br/>and mission pick] -->|GarageOp| Store{{GarageStore}}
    Store -->|today| Solo[SoloGarage<br/>SaveFile.garage + inventory]
    Store -.->|FATE-43| Meta[fate-meta adapter<br/>SpacetimeDB reducers]
    Solo --> Apply[roster::apply]
    Meta -.-> Apply
    Apply --> Fit[validate_fit]
    World[garage::fit<br/>workbench swaps in the world] --> Fit
```

- **`Garage`**: the vehicles, the next id, and the run lock.
- **`GarageVehicle`**: an id, a name, a state (`Ok`, `Wrecked` or
  `BrokenDown`) and a `Loadout`.
- **`Loadout`**: the vehicle file it is built on and the item at each mount
  anchor. Every fitted part is an item, stock parts too: a granted or loaner
  vehicle gets a Common item of the file's part at every mount
  (`Loadout::stock`), so a breakdown (FATE-46) can return every part with its
  perks. A mount with no item is empty. `Loadout::def` gives the definition
  to assemble. This matches fate-meta (FATE-42 and FATE-43), where each fitted
  part is an `item_instance` row with `equipped_vehicle` and `equipped_slot`.
  The slot is `MountSlot::of(anchor)`, a hash of the anchor string, so the
  conversion at the seam is one hash per row. Condition converts as
  round(health × 1000) per mille.

A broken-down row stays for the record and takes no place.

```mermaid
stateDiagram-v2
    [*] --> Ok: assemble or grant
    Ok --> Ok: equip, unequip, rename
    Ok --> Locked: select
    Locked --> Ok: release
    Ok --> Wrecked: frame or vitals at 0
    Locked --> Wrecked: wrecked on the run
    Wrecked --> BrokenDown: break down (FATE-46)
```

## The ops

Each op checks everything first and changes nothing on an error.

| Op | What it does | Refused when |
| --- | --- | --- |
| `Equip { vehicle, anchor, item }` | Fits an inventory item. The item that was there goes back to the inventory. | The vehicle is not `Ok` or is locked; any [fitting rule](#fitting-rules) fails |
| `Unequip { vehicle, anchor }` | Takes a part or weapon off into the inventory | A `needs` kind (swap it instead); nothing there; locked |
| `Rename { vehicle, name }` | Trims and sets the name | Empty, over 24 characters, or control characters |
| `Assemble { frame, parts, name }` | Builds a new vehicle from a frame item and parts. Each part is checked in turn; the mounts not given start empty. | The garage is full; the frame is not a garageable vehicle's; a needed mount is missing |
| `Select(Vehicle(id))` | Locks one `Ok` vehicle for the run | It is wrecked or broken down; a run is already selected |
| `Select(Loaner)` | Locks the loaner | Some vehicle can go |
| `Release` | Ends the run's lock | — |

## The garage screen

At the garage pad the roster lists every vehicle with its state, its
condition and its class. The focused vehicle turns on the pad in the middle,
and its numbers, weapon mounts and actions are on the right. It is the
original Fate look of the parts screen (FATE-111): dark side panels, a cyan
focus rule and state stripes.

![The roster: the focus moves from the pickup to the sedan (the pad swaps it in), past the wrecked van, then the pick before a run takes the pickup](../assets/img/fate-98/garage-roster.gif)

*`fate-client-native --roster-capture docs/assets/img/fate-98` in
`test.garage`: a pickup, a sedan and a wrecked van.*

| Garage | Focus on the sedan | The pick before a run |
| --- | --- | --- |
| ![Roster](../assets/img/fate-98/garage-roster.jpg) | ![Sedan on the pad](../assets/img/fate-98/garage-roster-sedan.jpg) | ![Pick](../assets/img/fate-98/garage-pick.jpg) |

| Input | Garage | Pick before a run |
| --- | --- | --- |
| ↑↓ or D-pad | Focus a vehicle; the pad swaps it in (a wreck stays off the pad) | The same |
| Enter or Ⓐ | Open its parts (the parts screen, on the pad's vehicle) | Take it: `Select`, locked for the run |
| E or Ⓧ | Rename (type, Enter saves, Esc cancels) | — |
| F or Ⓨ | Assemble a new vehicle from a frame in the inventory | — |
| R or D-pad → | Repair: once shows the parts and the bill, again repairs | — |
| Drag, right stick, wheel | Turn and zoom the turntable | The same |
| Esc or Ⓑ | Close | Back |

Break down is on for a wreck, and Repair for a vehicle that can go (see
[Repair](#repair)). In the pick, a wrecked vehicle shows
"wrecked: can't go", and the scrap loaner appears at the end of the list
only when no vehicle can go.

```mermaid
sequenceDiagram
    participant P as Player
    participant R as Roster screen
    participant C as Client (garage_roster)
    participant G as Garage ops
    participant W as World (pad)
    P->>R: ↓ (focus the sedan)
    R->>C: Focus(Owned 2)
    C->>W: sync_to_garage(pad vehicle), swap_in(sedan)
    P->>R: Enter (pick)
    R->>C: Pick(Owned 2)
    C->>G: Select(Vehicle 2), locked
    C->>W: swap_in(sedan): the run starts in it
```

Missions with `start.choose_vehicle: true` open the pick when they start.
Mission 1 starts in its story pickup, and on `m1_complete` that pickup, as
the player left it, becomes the first garage vehicle ("Utility pickup").
The garage rides in the solo save, and a garage change saves like an
inventory change.

## Repair

Repair (R or D-pad →) on a ready vehicle's card restores every damaged fitted
part that can be repaired, for one bill. The first press lists the parts,
the damaged parts that cannot be repaired, and the bill. The second press
repairs; Esc cancels.

| The card | R once: the parts and the bill | R again: repaired |
| --- | --- | --- |
| ![Repair on the card](../assets/img/fate-98/garage-repair.jpg) | ![The bill](../assets/img/fate-98/garage-repair-confirm.jpg) | ![Repaired](../assets/img/fate-98/garage-repaired.jpg) |

*`fate-client-native --repair-capture docs/assets/img/fate-98` in
`test.garage`: the pickup's tyres and engine worn to 45%.*

Each part's bill is the store's repair formula
(`fate_meta::craft::repair_cost`): the repair fraction $f$ of its share of
a craft, times the missing condition, rounded up to whole grams. For a
part at condition $c$ (0 to 1) whose recipe makes $n$ items from $g_m$
grams of material $m$:

$$
\text{bill}_m = \sum_{\text{parts}} \left\lceil f \cdot (1 - c) \cdot \frac{g_m}{n} \right\rceil,
\qquad f = 0.3 \ (\texttt{data/crafting.ron})
$$

**Worked example.** The street tyre recipe makes 4 tyres from 5000 g of
rubber, 1500 g of scrap steel and 500 g of polymer. One tyre at 45% is
missing 0.55:

- rubber: $\lceil 0.3 \times 0.55 \times 5000 / 4 \rceil = \lceil 206.25 \rceil = 207$ g;
- scrap steel: $\lceil 61.875 \rceil = 62$ g;
- polymer: $\lceil 20.625 \rceil = 21$ g.

Four of them cost 828 g of rubber, 248 g of scrap steel and 84 g of
polymer, as in the capture above.

The card shows why Repair is off: "nothing to repair", "not repairable:
no repair bill" (every damaged part is locked) or "needs 600 g Rubber" (the
inventory is short). Each locked part's line says why, too: "no repair
bill" (the part has no repair bill or recipe in its data, like the core
chip and the rusted engine) or "not in the parts catalogue" (FATE-53
playtest QA, finding 6).

```mermaid
flowchart LR
  card["card: damaged fitted parts"] --> rule{"repair_bill<br/>(the store's rule)"}
  rule -->|bill| parts["parts to repair, summed bill"]
  rule -->|Locked| locked["not repairable: why"]
  parts --> press1["R: the bill"] --> press2["R again"]
  press2 -->|store mode| store["StoreGarage::repair per part<br/>then load_condition (pad)"]
  press2 -->|headless| bench["garage::repair_part per part<br/>then sync_to_garage"]
```

**One rule for the card and the store.** `fate_meta::craft::repair_bill`
decides whether a part can be repaired and what it costs. The store's
`repair` calls it, and so does the card, through
`garage::store::repair_bill` on the embedded solo data. In store mode (both
clients) each part goes through `StoreGarage::repair`, and then the pad's
vehicle takes the record's condition (`garage::load_condition`). In a
headless scene, with store mode off, the workbench's
`garage::repair_part` repairs the pad's vehicle with the same formula.

## The garage pad

The settlement's garage is a one-car workshop bay with an up-and-over door
and a parts shelf beside it. Both are made with the owner's GenCraft →
TRELLIS.2 → Blender pipeline. `tools/blender/assemble_garage_bay.py` fits
the separately generated door into the bay's opening as its own node.

![The pickup drives up to the bay: the door swings open about its hinge and the pickup stops on the pad, where the HUD offers the garage](../assets/img/fate-98/garage-pad.gif)

*`fate-client-native --pad-capture docs/assets/img/fate-98` in `test.garage.drive`.*

| Door shut | Door open | On the pad |
| --- | --- | --- |
| ![Shut](../assets/img/fate-98/garage-bay-shut.jpg) | ![Open](../assets/img/fate-98/garage-bay-open.jpg) | ![Prompt](../assets/img/fate-98/garage-pad-prompt.jpg) |

| Bay (`assets/props/garage_bay/garage_bay.glb`) | Shelf (`assets/props/parts_shelf/parts_shelf.glb`) |
| --- | --- |
| ![Bay preview](../assets/img/fate-98/garage-bay-preview.png) | ![Shelf preview](../assets/img/fate-98/parts-shelf-preview.png) |

**Moving parts.**

| Part | glTF node | Pivot (model space, m) | Axis | Limits | Collision |
| --- | --- | --- | --- | --- | --- |
| Bay | `bay` | origin, on the ground at the centre | fixed | — | `COL_bay_left`, `COL_bay_right`, `COL_bay_back`, `COL_bay_roof` |
| Door | `door` | (0, 2.50, −1.56): the hinge at the top of the opening, `ANCHOR_door` | local X (across the opening); the bottom swings into the bay | 0° (shut) to 90° (open, flat under the roof) | `COL_door`, moving with it |
| Shelf | `shelf` | origin | fixed | — | `COL_shelf` |

**Budgets** (asset-3d: a prop is 8–12k triangles and at most 2 MB):

| Model | Triangles | Texture | GLB |
| --- | --- | --- | --- |
| `garage_bay.glb` (bay + door) | 10,500 (9,000 + 1,500) | base colour, 512 px PNG, ×2 | 1.31 MB |
| `parts_shelf.glb` | 8,000 | base colour, 512 px PNG | 0.86 MB |

The renderer draws albedo only and decodes PNG (FATE-52 adds JPEG), so the
assembly keeps the base colour textures and drops the normal and
metal-roughness maps. The raw TRELLIS.2 output (33–46 MB each) stays out of
the repo. Prompts, GenCraft asset ids and settings are in
`assets/props/*/*.prompt.md`.

**In the game.** `data/structures/garage_bay.ron` and `parts_shelf.ron`
describe each structure: its glb, its fixed node and hulls, its doors (node,
hulls, open angle, open time, trigger distance) and, for a garage, the pad's
reach. `structure::spawn` builds a fixed body from the hulls and a kinematic
body for each door, at the hinge. `structure::drive_doors` turns a door open
while the player, on foot or in the vehicle they drive, is within
`trigger_m` (7 m) of the hinge, and shut otherwise, taking `open_s` (1.6 s)
from shut to open:

$$
\theta(t) = \theta_{\max}\,\operatorname{clamp}\!\left(\theta(t - \Delta t) / \theta_{\max} \pm \frac{\Delta t}{t_{\text{open}}},\ 0,\ 1\right)
$$

With $\theta_{\max} = 90°$, $t_{\text{open}} = 1.6$ s and $\Delta t = 1/60$ s, the
door turns 0.94° a tick and is open after 96 ticks. On the pad (within
`pad_m`, 7 m, of the front) the HUD shows "Garage", and a tap of Interact
opens the roster. Clients draw each structure's glb node on its bodies; until
the glb has streamed in on the web, the collision boxes show.

## Fitting rules

`validate_fit(rules, lib, base, loadout, anchor, item)` is pure. The garage
screen, the garage ops and `garage::fit` (the workbench swap in the world,
FATE-35) all call it, so a client that skips the screen gets the same answer.
In order:

1. The item is a part, and the anchor is a mount or a weapon mount of the
   vehicle.
2. On a weapon mount, the weapon is of the mount's size (the size word in its
   id; the vehicle file sets the mounts by class, FATE-109), and the vehicle
   is not a construction machine. Anywhere else, the part is the same kind
   as the stock part there.
3. After the fit there are at most `max_exotic_parts` exotic parts and
   `max_exotic_weapons` exotic weapons.
4. After the fit the carried mass is within the frame rating.

### Frame rating

The frame carries every part except itself. With $m_i$ the mass of the part
at mount $i$ after the fit, $m^{\text{stock}}_i$ that of the vehicle file's
stock part, and $f$ = `frame_rating`:

$$
M = \sum_i m_i \;\le\; R = f \sum_i m^{\text{stock}}_i
$$

**Worked example: the sedan.** Its stock parts weigh 604 kg (1,400 kg less
the 796 kg frame), so $R = 1.25 \times 604 = 755$ kg.

- Swapping the 150 kg sedan engine for the semi tractor's 1,100 kg engine
  gives $M = 604 - 150 + 1100 = 1554$ kg. That is over 755 kg, so it is
  refused: "too heavy for the frame: 1554 kg of a 755 kg rating".
- A 30 kg heavy mount weapon would add 30 kg ($M = 634$ kg) and fit, but
  the sedan's only mount is light (`HOOD L`), so rule 2 refuses it first.

--8<-- "reference/generated/garage-rating-chart.md"

--8<-- "reference/generated/garage-ratings.md"

## Capacity and the loaner

A garage holds $6 + 2t$ vehicles at settlement tier $t$. The loaner is
offered only when no garage vehicle can go: none, or all wrecked or broken
down.

The loaner is scrap. `LoanerDef::loadout` builds it from the art pickup's
file:

- lower-tier parts swapped in (street tyres);
- every part at a condition in `condition` (35–50 %): a hash of the
  part's anchor picks the point, so every loaner is worn the same way;
- the weapon mounts left empty;
- Common items with no perks.

`garage::spawn_loadout` puts it in the world with each part's health from its
item and the loaner's `Finish`. The client then draws the art with each
material's albedo mixed toward the rust tint, and its roughness raised:

$$
c' = c + a\,(t - c), \qquad r' = \max(r, r_{\min})
$$

With the loaner's $t = (0.55, 0.25, 0.10)$ and $a = 0.7$, the art pickup's
white paint ($c = 1$) becomes $(0.69, 0.48, 0.37)$, a rust tan, and the
texture's detail still multiplies through.

![The scrap loaner (left) beside the stock art pickup (right), test.garage.loaner](../assets/img/fate-98/loaner.jpg)

*`fate-client-native --scene test.garage.loaner --hud off`: the scrap loaner
on the left, the stock art pickup on the right.*

--8<-- "reference/generated/garage-rules.md"

## Performance

Plane asks that the garage screen opens in 200 ms or less with 20 vehicles
and 500 items. The owner's 60 fps rule also holds while it is open. Both
are CI budgets (`[ui]` in `perf-budgets.toml`), measured by
`cargo run --release -p fate-client-web --example garage_open_bench`. The
bench runs headless with 20 vehicles and 500 items in store mode and takes
the median of three runs.
- **Opening** is the first frame: the roster's view, its egui pass and
  tessellation, and the focus swap that puts the first vehicle on the pad.
  The renderer's model upload is not counted.
- **A frame** is one with the screen open, with the sim stepping between
  frames.

| | Before | After | Budget |
| --- | --- | --- | --- |
| Open (ms) | 432 | 30 | 200 |
| A frame with it open (ms) | 426 | 0.1 | 16.7 |

```mermaid
xychart-beta
    title "Garage screen, 20 vehicles and 500 items, ms (budget: 200 open, 16.7 a frame)"
    x-axis ["open, before", "open, after", "frame, before", "frame, after"]
    y-axis "ms" 0 --> 450
    bar [432, 30, 426, 0.1]
```

**Why it was slow.** The roster checks whether any inventory item is a
vehicle frame, so the Assemble action can light up. The check,
`roster::vehicle_for_frame`, parsed all 17 vehicle files for every item it
asked about. With 500 items that is about 8,500 RON parses. The view was
also rebuilt every frame, so every frame paid for it.

**The fix.** There are two parts:
- The vehicle files are parsed once into a list
  (`roster::vehicle_defs`, a `OnceLock`). The files are compiled into the
  binary, so the list cannot go stale.
- The client rebuilds the view only when the garage, the inventory, store
  mode, the screen's mode or its message changed
  (`garage_roster::build_cached`).
  - The garage is checked through its change tick.
  - The inventory is checked through a fingerprint: its item count, its
    next item id and its material grams. Scavenging marks the inventory
    changed every tick, so its change tick would rebuild the view every
    frame.

## Tests

`cargo test -p fate-game --test garage_roster` drives every rule through
`roster::apply`, the call the reducer makes:

- Each fitting rule is refused, and nothing changes: kind, size, a part on a
  weapon mount, no mount, the exotic part and weapon limits, and the frame
  rating.
- A construction machine takes no weapon even with a mount in its file.
- Equip and unequip move items and keep their rarity. A granted vehicle's
  stock parts are numbered Common items.
- Needed parts can be swapped but not taken off.
- Assemble refuses a missing tyre and builds from a frame and its needed
  parts.
- Capacity is 6, then 8 at tier 1, and a broken-down row frees a place.
- Selection: a wreck can't go, there is no loaner while a vehicle can go,
  the lock refuses a second pick and swaps, and the loaner is offered when
  the last vehicle is wrecked.
- The loaner is worn (every part in range, varied, the same every time),
  has its street tyres, carries no weapon, and spawns with its wear and
  finish. A garage vehicle spawns with its `GarageId`.
- A sim wreck marks the garage vehicle `Wrecked`.
- The garage rides in the save, and old saves load with an empty garage.
- Every garageable vehicle assembles bare (needed parts only) and armed (a
  weapon on every mount), and every stock vehicle is within its rating.

The existing `garage_swap` and `weapon_mounts` tests run through
`validate_fit` now, unchanged.

The UI flow, scripted through the real screens with no GPU
(`cargo test -p fate-client-web garage_roster`, in `test.garage`):

1. On the parts screen, focus Tyres, step the fan to the mud tyres and
   accept. The equip goes through `garage::fit`, and Traction rises.
2. On the pick, Enter on the wrecked van picks nothing. Enter on the pickup
   selects it: the garage locks it, its record has the mud tyres, and the
   pad holds it.
3. With every vehicle wrecked, the loaner is offered (worn, unarmed) and
   comes out with its scrap finish.
4. Focus swaps the pad and writes the last vehicle back. Rename goes
   through the op, and an empty name is refused.
5. Repair (FATE-98): with an empty inventory the card says what it needs
   and R does nothing. With the materials, R once shows the bill, R again
   repairs the worn tyres and pays exactly the bill, and the engine stays
   listed as not repairable. In store mode, when the store refuses the
   second of several parts, the first stays repaired and charged once, on
   the pad and in the record (a later sync keeps it), and the message says
   how many were repaired before the refusal.

`cargo test -p fate-game --test garage_store
the_card_bill_is_what_the_store_charges` checks that the card's bill is
exactly what the store charges, and that a part the store refuses is
`Locked` in the card's rule too.
5. Assemble picks parts from the inventory and builds a sedan.

`cargo test -p fate-game --test structure` covers the pad:

- Every structure parses, its model, nodes and hulls load, and every file is
  compiled in.
- The door's foot swings inward (+Z) and lies flat at the hinge's height
  when open.
- It opens near the player in `open_s`, its body follows, and it shuts
  again away from them.
- The pad is in front of the bay only.
- In `test.garage.drive` the pickup drives up, the door is open, and it
  stops on the pad, short of the bay.

`fate-ui`'s `roster` tests cover the screen alone: focus, rename, the wreck
refusing Parts, the pick refusing a wreck and taking the loaner, and
headless drawing.
