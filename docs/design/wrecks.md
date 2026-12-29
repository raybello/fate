# Permanent wrecks

FATE-46, Plane spec 07a §5. A destroyed vehicle is wrecked for good. Its
husk stays in the world for a while, the player gets the scrap loaner, and
at the garage the wreck breaks down into damaged parts that keep their perk
rolls, while the frame becomes scrap steel.

The code is `fate_game::damage` (the wreck, the husk, the respawn),
`fate_game::spark` (the spark the alien escapes as) and
`fate_game::garage::roster` (`record_wreck`, `GarageOp::BreakDown`,
`breakdown_preview`); the garage screen is `fate_ui::roster`. The numbers
are in `data/damage.ron` (timing, the spark, vital parts, landings) and
`data/meta.ron` (the breakdown rules fate-meta shares).

!!! success "Owner-approved core mechanic, 2026-12-27: the loaner comes after the spark"
    When the player's vehicle is wrecked the alien escapes as a spark, and
    the scrap loaner comes **only once the spark ends**: it times out after
    `spark_max_s` (15 s), the player gives up, or a possession the spark
    started ends. The loaner then arrives at the last checkpoint or the
    camp. This replaces the earlier fixed 5 s (`loaner_mode: AfterSpark` in
    `data/damage.ron`; `Fixed` with `loaner_after_s` is kept as an option).

??? warning "Differences from Plane (spec 07a §5 and FATE-46)"
    - **The power cell is the `Battery` part** (FATE-97). The vital parts
      are the engine, transmission, core chip and power cell; three
      destroyed wreck the vehicle. Tyres were vital before FATE-46.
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
    - **The spark highlights within 40 m without line of sight**, and the
      nearest is the target; normal possession (15 m) needs line of sight
      and weighs the angle.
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
4. The alien escapes the player's wreck as a **spark** (below). Once the
   spark ends, the player gets their next vehicle at the last checkpoint or
   the camp: the **scrap loaner** where wrecks are permanent, a fresh copy
   where they are free (Mission 1).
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

## The spark

The spark appears 1.5 m above the wreck the tick after it is wrecked. It
has no body: it is a point the player steers and the camera follows.

- **Flying:** it moves along the aim (the camera's direction, up and down
  included) at $12\,\text{m/s} \times$ the throttle (`spark_speed_mps`).
- **Highlight:** every possessable machine or vehicle within 40 m
  (`spark_range_m`) is highlighted, nearest first; wrecks are not. The HUD's
  possession prompt names the nearest.
- **Possess:** holding Possess on the nearest for the possession hold time
  (1 s, `data/possession.ron`) takes it over, as a normal possession does:
  a vehicle becomes the player's; a machine is controlled for its duration
  (the pump and turret 20 s). Machine cooldowns still apply.
- **Giving up:** holding Interact ends the spark at once.
- **Timeout:** after 15 s (`spark_max_s`) it ends.

**Worked example.** A pickup is wrecked 20 m from a pump. The spark
appears, the pump is highlighted, and the player holds Possess for 1 s: the
spark ends and the player runs the pump. The loaner waits; 20 s later the
pump lets go, control returns to the wreck, and the loaner arrives at the
checkpoint. Had nothing been in range, the loaner would have come 15 s
after the spark appeared.

Possession stands down while a spark flies (the spark does its own
targeting), and a vehicle the spark takes over needs no loaner.

## The garage screen

Wrecked vehicles are listed last, under a WRECKS heading. A wreck's detail
panel shows what breaking it down gives back: each part with its condition
now and after, and the frame's scrap steel (`garage::breakdown_preview`, the
same arithmetic as the op). Enter or Ⓐ on a wreck asks again, and a second
press breaks it down; Esc or Ⓑ keeps it. Repair waits for FATE-45.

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
- `cargo test --release -p fate-game --test spark`: the spark flies 12 m/s
  along the aim and the loaner waits for its timeout; possessing a pump
  ends it and the loaner comes when the pump lets go; giving up brings the
  loaner at once.
- `cargo test -p fate-ui roster` and `-p fate-client-web garage_roster`: the
  two-press Break down, the preview and the wreck order.
- fate-meta's conformance suite: `wreck_then_breakdown_keeps_perks` checks
  the frame's scrap is exactly half its craft cost.
