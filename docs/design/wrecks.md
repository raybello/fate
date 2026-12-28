# Permanent wrecks

FATE-46, Plane spec 07a §5. A destroyed vehicle is wrecked for good. Its
husk stays in the world for a while, the player gets the scrap loaner, and
at the garage the wreck breaks down into damaged parts that keep their perk
rolls, while the frame becomes scrap steel.

The code is `fate_game::damage` (the wreck, the husk, the respawn) and
`fate_game::garage::roster` (`record_wreck`, `GarageOp::BreakDown`). The
numbers are in `data/damage.ron` (timing, vital parts, landings) and
`data/meta.ron` (the breakdown rules fate-meta shares).

!!! info "This page grows with FATE-46"
    The first PR is the sim, the garage and persistence. The spark the alien
    escapes as and the garage screen (the wreck list and the Break down
    button with its preview) come in the second.

??? warning "Differences from Plane (spec 07a §5 and FATE-46)"
    - **The power cell is the battery until FATE-97.** The vital parts are
      the engine, transmission, core chip and battery; three destroyed
      wreck the vehicle. Tyres were vital before FATE-46.
    - **The frame takes landing damage.** With tyres no longer vital, a high
      drop would only flatten the tyres. The frame now takes the same
      landing share as the running gear (Tiny, FATE-46), so a drop of 20 m
      or more is a frame wreck, as FATE-113's acceptance asks.
    - **Wrecks are permanent per mission.** `wreck_mode` in each mission file:
      Mission 1, the tutorial, is `Free` (the story pickup joins the garage
      only at `m1_complete`); missions from 2 on and every activity are
      `Permanent`. Flips, a lost wheel and getting stuck always reset for
      free, because nothing was destroyed.
    - **A frame's craft cost is its scrap bill.** No recipe makes a frame,
      so "50 % of its craft cost" would be nothing. A frame's craft cost is
      its `data/damage.ron` bill for frames times its mass, in both the game
      and fate-meta (Tiny, FATE-46). Frames can then be repaired with scrap
      steel like other parts.
    - **Group activities** wreck the player's own vehicle for good at match
      end and return it as parts (the owner's rule); the activity server
      signs `record_wreck`. That path waits for the activity servers.

## The wreck

A vehicle is wrecked when its frame reaches 0 health, or when three of its
vital parts (engine, transmission, core chip, battery) are destroyed. Then:

1. `check_wrecks` gives it the `Wrecked` component and writes
   `VehicleWrecked` and `WreckEvent { vehicle, cause, part_damage, tick }`.
   `part_damage` lists every mounted part by its anchor with the condition
   it lost, $1000\,(1 - H/H_{\max})$.
2. It can't be driven: `read_driver_input` gives a wrecked vehicle no
   input.
3. A garage vehicle (`GarageId`) is recorded as `Wrecked` in the garage,
   with that part damage (`note_wrecks`, then `Garage::record_wreck`).
   Damage only lowers state: a wreck cannot be wrecked again.
4. After `respawn_after_s` (5 s) the player gets their next vehicle at the
   camp or the last checkpoint: the **scrap loaner** where wrecks are
   permanent, a fresh copy where they are free.
5. After `husk_life_s` (120 s) the husk leaves the world. Parts that already
   fell off stay as debris and still turn into salvage.

### Landings and the frame

A landing takes a share of the health of every tyre, suspension part and
the frame, set by the height $h = v^2/2g$ the vehicle fell from:

$$
s = \max\!\left(0,\ \frac{h - 2.5}{20 - 2.5}\right)
$$

so a drop of 20 m or more destroys the frame and wrecks the vehicle. From
10 m, $s = 0.43$ and the frame keeps 57 %.

--8<-- "reference/generated/damage-landing-chart.md"

## Breakdown

At the garage a wrecked vehicle is broken down (`GarageOp::BreakDown`):

- every fitted part comes back to the inventory with its archetype, rarity
  and perks, less $\max(d, 300)$ condition, where $d$ is the condition it
  lost in the wreck (of 1000);
- the frame comes back as scrap steel: half its craft cost;
- the row stays, `BrokenDown`, and no longer takes a garage place.

The frame's craft cost is its scrap bill times its mass,
$C = b \cdot m$, with $b$ = 1,000 g of `mat.scrap_steel` per kg for frames.
Breakdown gives $\lfloor 0.5\,C \rfloor$.

**Worked example: the art pickup hits a wall** (`test.wreck.wall`). On its
fifth 120 km/h lap the frame reaches 0. The hood, both front fenders, the
engine and the battery are destroyed ($d = 1000$), the gearbox lost 371,
and the roof, doors, chip, rear corners and bed nothing.

- The gearbox comes back at $1 - 0.371 = 62.9$ %.
- The roof comes back at $1 - \max(0, 0.300) = 70$ %: every part loses at
  least 300.
- The destroyed parts come back at 0 %, still with their perks, for repair
  (FATE-45).
- The frame weighs 547 kg, so $C = 547$ kg of scrap steel and the breakdown
  gives $\lfloor 0.5 \times 547{,}000 \rfloor$ g = 273.5 kg.

That is 24 parts back from a 25-part vehicle: $N - 1$, the frame being the
steel.

--8<-- "reference/generated/wreck-frame-scrap.md"

## The loaner

The scrap loaner (`data/garage.ron`, `loaner`) is the art pickup with worn
Common parts, no weapons and a rust finish. It is offered whenever no garage
vehicle can go, and given after a permanent wreck. It is never in the
garage, so it can't be wrecked for good or broken down.

## Persistence

The garage is in the solo save (`SaveFile::garage`): a wrecked vehicle stays
wrecked with its part damage through a restart. In fate-meta the same
wreck is `record_wreck` (signed by the activity or world server in
multiplayer) and the breakdown is `break_down`, with the same rules from
`data/meta.ron`.

## Tests

- `cargo test --release -p fate-game --test wrecks`: the 120 km/h wall until
  wrecked; the wreck event, no driving, the loaner, the save and load, the
  breakdown (N − 1 parts, same perks, lower condition, the frame's steel).
- `cargo test --release -p fate-game --test damage`: the 30 m drop is a frame
  wreck; free and permanent respawns; the husk leaves after 120 s.
- fate-meta's conformance suite: `wreck_then_breakdown_keeps_perks` checks
  the frame's scrap is exactly half its craft cost.
