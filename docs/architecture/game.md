# game

!!! abstract "Status: scenarios and physics glue"
    `fate-game` holds the scenarios (`smoke.drop`, `smoke.pickup1`, `bench.vehicles30`, `test.longdrive`, and from FATE-22 `test.assembly` and `smoke.pickup_art`), the minimal ECS glue to the physics world (`fate_game::physics`: `install`, `PhysicsStep`, `track`), vehicles assembled from part data (`fate_game::vehicle`, `fate_game::content`, FATE-22), scavenging and the local inventory (`fate_game::items`, `loot`, `scavenge`, `save`, FATE-34), crafting and the garage (`fate_game::craft`, `garage`, FATE-35) and the floating-origin system (`fate_game::origin`, FATE-19), shared by the [headless runner](../guides/headless-runner.md) and the [clients](clients.md) since FATE-17. Phase 1 adds vehicle stats (FATE-33), damage (FATE-31), crafting (FATE-35) and Mission 1 (FATE-37). The numbers are in [Reference](../reference/README.md).

**Role:** game rules: vehicle stats from parts, damage and part loss, perks, loot, crafting, missions and abilities.

**Depends on:** see the [dependency rules](overview.md#dependency-rules).

```mermaid
flowchart LR
  parts["installed parts<br/>+ perk rolls + tuning"] --> stats["game::stats::compute<br/>0–100 stats"]
  hits["contacts and weapon hits"] --> damage["damage model<br/>armour, integrity"]
  damage --> health["part health"]
  health -->|0 health| loss["part stops working<br/>or breaks off"]
  loss --> wreck{"wrecked?"}
```

## System order in the fixed step (FATE-140)

`FixedUpdate` runs in named stages, in a fixed order: `fate_game::physics::PreStep`, then `PhysicsStep`, then `PostStep`. `physics::configure_order` chains them, and `physics::install` calls it. A fixed-step system goes in the stage it belongs to, with `.in_set(PreStep::Vehicles)` for example. Two systems in the same stage that share data need a `.before` or `.after` between them.

```mermaid
flowchart LR
  subgraph pre["PreStep"]
    direction TB
    p1["Spark"] --> p2["World<br/>scavenge, doors, cargo pick-up"] --> p3["Possess<br/>mission input, possession"] --> p4["Input<br/>LOD tiers, driver input"] --> p5["Override<br/>holds, ability casts"] --> p6["Script<br/>scenario governors"] --> p7["Vehicles<br/>controls, chassis forces"] --> p8["Machines<br/>possessed machines, crane, excavator, pumps"] --> p9["Terrain<br/>edits, collider streaming"]
  end
  step["PhysicsStep"]
  subgraph post["PostStep"]
    direction TB
    q1["Sync"] --> q2["Terrain"] --> q3["Cargo"] --> q4["Impacts"] --> q5["Props"] --> q6["Scavenge"] --> q7["Meta<br/>craft, stats"] --> q8["Weapons<br/>then ability meters"] --> q9["Hollow"] --> q10["Mission"] --> q11["Follow<br/>LOD frames, sound"] --> q12["Observe<br/>scenario probes"]
  end
  pre --> step --> post
```

**Why.** The fixed schedule runs on bevy's single-threaded executor. Two systems with no edge between them run in whatever order the topological sort's ties break, and that depends on every other system installed. Adding one unrelated system to the fixed step once reordered `test.dig.drive`'s systems and moved its golden (FATE-97). Before FATE-140, the 77 registered scenarios had 270 such pairs, and 65 of them ran in opposite orders in different golden scenes.

**The test.** `the_fixed_step_has_no_ambiguous_systems` (`crates/game/tests/schedule_order.rs`) builds every registered scenario, which covers every install function and each scene's own systems. It then asks bevy's ambiguity detection for pairs of systems that share data with no order between them. Any pair fails the test, with both names and the data they share. bevy_ecs's `debug` feature is on for fate-game's tests only, to get the names.

**Worked example: adding a system.** A new `tow_hooks` system pulls a towed vehicle before the step.

1. Put it in its stage: `tow_hooks.in_set(PreStep::Vehicles)`. It now runs after driver input and the holds, and before the machines and the step.
2. Run `cargo test --release -p fate-game --test schedule_order`. If `apply_vehicle_controls` also writes `Physics`, the test names the pair, and you add `.after(vehicle::apply_vehicle_controls)` to say which goes first.
3. No other system's order changes, so existing goldens hold unless the new system itself changes the physics.

!!! note "Differences from Plane"
    There is no Plane spec for this. FATE-140 is an engineering item from the FATE-97 review.
    Fixing one order moved one golden, `test_m2_autoplay`, with the owner's approval. `mission_post` now runs after the Hollow, so the mission sees this tick's Hollow results. Before, `test.pumps` ran the Hollow first and `test.m2.autoplay` ran it last, so either order moved one of the two.

## Vehicles from part data (FATE-22)

`fate_game::content` compiles every `data/parts/*.ron`, every
`data/vehicles/*.ron` and a geometry-only copy of every vehicle glb into the
binary (`MODELS`, and `PROP_MODELS` for the props). The web client and the
headless runner then load identical data
without file access, and a test checks that the lists match the directories.
`build.rs` strips the glbs' textures, normals and UVs (FATE-119) and keeps the
node tree, positions and triangles, so hulls, anchors and render shapes are
the source's; a test checks that every stripped model loads the same `Model`.
The clients load the full glb for drawing ([clients](clients.md#vehicle-models)). `fate_game::vehicle::spawn_vehicle`
assembles a `VehicleDef` through `fate_sim::vehicle::assemble` and spawns:

- a `Vehicle` entity;
- an entity per part with `PartOf(vehicle)`, `PartHealth`, `PartSlot` and the
  tracked `SimBody`, `BodyShapes`, `Transform` and `PrevTransform`.

`detach_broken_parts` runs after the physics step. For each `JointBroken` event
it detaches the part, repoints its entity at the debris body and swaps
`PartOf` for `DebrisOf`. The formats and rules are in the
[part data format spec](../specs/part-data-format.md).

| Scenario | What it does |
| --- | --- |
| `test.assembly` | The primitive 25-body pickup, dropped 1 m. `AssemblyProbe` records the settled joint error (0.93 mm, limit 10 mm) |
| `smoke.pickup_art` | The FATE-95 art pickup on a temporary wheel-motor drive. It covers 224 m in 20 s |
| `test.pickup.straight`, `.slalom`, `.jump`, `.crash` | FATE-23: the spec 06b §2 tests, driven through `VehicleController`. `PickupProbe` records them; the assertions are in `crates/game/tests/pickup.rs` |

FATE-23 adds the controller systems. `read_driver_input` copies a player's
`InputFrame` into the vehicle's `VehicleController` (throttle, brake, steer,
and handbrake on bit 0 of `buttons`). `apply_vehicle_controls` then turns the
controls into steering motors, temporary-drive torques and anti-roll torques
before the physics step. After the step, `impact_breakage` runs before
`detach_broken_parts`. See [Tuning vehicles](../guides/tuning-vehicles.md).

## Floating origin

`fate_game::origin` keeps the simulation precise far from the start ([ADR 0004](../adr/0004-large-world-precision.md)).
`origin::install` adds the `WorldOrigin`, `FloatingOrigin` and `LastShift` resources.
Inserting `Focus(body)` turns the system on.

After the physics step, in `FixedPostUpdate`, the system checks the focus body. Past
1,024 m from the origin it does four things:

1. calls `PhysicsWorld::shift_origin` with an offset of whole 16 m chunks;
2. subtracts the same offset from every `Transform` and `PrevTransform`;
3. advances `WorldOrigin`;
4. records the shift in `LastShift`.

```mermaid
sequenceDiagram
  participant P as physics step (FixedUpdate)
  participant O as floating_origin (FixedPostUpdate)
  participant W as PhysicsWorld
  participant E as ECS poses
  P->>O: focus at z = −1,030 m
  O->>O: shift_for() = (0, 0, −64) chunks
  O->>W: shift_origin((0, 0, −1,024))
  O->>E: Transform.pos and PrevTransform.pos += 1,024 m on z
  O->>O: WorldOrigin += (0, 0, −64), LastShift = tick, offset
```

Systems that keep sim-space positions of their own, such as cameras and chunk transforms,
subtract `LastShift.offset` on the tick it changes. `test.longdrive` exercises all of
this over 20 km.

## Terrain in play (FATE-29)

`fate_game::terrain` holds the `Terrain` resource: the voxel `WorldData`, the `ColliderManager`, residency, soil clumps and the edit log. Its systems run around the physics step: edits and collider swaps before it (`TerrainPre`), clump settling after it. `terrain::install` adds the systems and `terrain::prime` builds the first colliders (`prime_sliced` in steps, for [the web's start](clients.md#no-long-frame-from-the-menu-into-play)). Scenarios queue edits in `Terrain::pending` from systems that run `.before(TerrainPre)`. `test.dig.drive` is the first scenario to use it. Details are in [world, Edits and colliders](world.md#edits-and-colliders).

## Inventory and scavenging (FATE-34)

Three modules, all inside the fixed tick and all deterministic:

- `fate_game::items`: the material list (`data/materials_items.ron`), the
  rules (`data/scavenging.ron`), the item shapes (`ItemInstance`, `PerkRoll`,
  `Rarity`, see the [item model](../specs/item-model.md)) and the `Inventory`
  resource: grams per material in a `BTreeMap`, and a `Vec<ItemInstance>`.
  Every gram goes through `items::credit`: first the per-material
  plausibility guard (`YieldGuard`, 600 kg/min), then the 5 t cap.
- `fate_game::loot`: the salvage tables (`data/loot/salvage_*.ron`), rolled
  on the local loot stream (`rng::LOOT_LOCAL`) from the node's seed and the
  charge number, so a node gives the same loot on every platform and in every
  replay.
- `fate_game::scavenge`: the systems. `scavenge::install` adds them, with the
  inventory to start from. `spawn_prefab` places a `data/prefabs/` structure
  as a fixed body, and a prefab with a loot table gets a `SalvageNode`.
  `drop_pickup` throws a `Pickup` on the ground. `Player` names the body that
  scavenges and collects. `Pickup` is the one pickup path: its contents are
  either material (scavenged debris, dropped material) or a cargo item that
  fell out of a bed (FATE-32, `Pickup::cargo`, which waits 5 s before it can
  be collected). Collected cargo becomes an `ItemInstance` with the cargo id
  as its archetype and the `CARGO` flag.

```mermaid
flowchart LR
  subgraph pre["before PhysicsStep"]
    tp["terrain_pre<br/>Remove edits → Terrain::mined (kg)"]
    sp["scavenge_pre<br/>remove collected pickup bodies"]
  end
  step["PhysicsStep"]
  subgraph post["after PhysicsStep (ScavengePost)"]
    mine["mined kg → items via from_voxel"]
    hold["Interact held 2.5 s within 4 m<br/>of a SalvageNode → loot roll"]
    deb["last charge → debris pickups"]
    pick["pickups within 3 m → collected"]
  end
  credit["items::credit<br/>guard 600 kg/min, cap 5 t"]
  inv[("Inventory")]
  hud["ScavengeEvents<br/>(progress bar, loot lines)"]
  tp --> step --> mine
  sp --> step --> hold --> deb
  step --> pick
  mine & hold & pick --> credit --> inv
  hold & pick & mine --> hud
```

Interact is `InputFrame::buttons` bit 5 (`scavenge::BUTTON_INTERACT`). The
hold must stay on the same node: moving out of range or onto another node
cancels it, and after a scavenge Interact must be released before the next
one starts. `ScavengeEvents` carries a `Progress` event every held tick for
the HUD's bar, then `Looted`, `Collected`, `Mined` and `Refused` (what the
guard or the cap turned away). The list is cleared each tick unless a client
sets `keep` and drains it.

`fate_game::save` writes the inventory as a RON `SaveFile` behind the
`SaveStore` trait: `FileStore` (native, `save/slot0.ron`) and `MemoryStore`
(tests). The web client adds an IndexedDB store with an in-memory cache
(`client-web/src/idb.rs`). The clients attach a store to scenes that have an
inventory, load slot 0 at start and save at most once a second while the
inventory changes (and on exit, natively). `test.scavenge` drives the pickup
past two wrecks, scavenges both and digs once.

## Crafting and garage (FATE-35)

- `fate_game::craft`: recipes (`data/recipes/*.ron`), the `Station` enum,
  `can_craft`, `craft` and `start_craft` over the `Inventory`, the timed
  `CraftQueue` (its delivery system runs after the physics step), and the
  repair bill (`repair_cost`, `repair_item`). The rules are in
  `data/crafting.ron`.
- `fate_game::garage`: `Workbench` entities and the mission-scoped
  `FieldToolkit`, `fit` (part swaps) and `repair_part` on a live vehicle, and
  `stats_of` (the vehicle's FATE-33 stats with current part health).
- `fate_game::stats` (FATE-33): `compute` turns the parts into the nine 0–100
  stats, `preview` does it for a definition without a live vehicle,
  `compare` gives the garage's diff, and a system keeps `StatsOf` on every
  vehicle current. See [Vehicle stats](../specs/vehicle-stats.md).

`fit` checks everything first: that the vehicle is at a workbench, that each
item exists and passes `garage::validate_fit` (FATE-98: the same kind as the
part at its anchor, a weapon of the mount's size, the exotic limits and the
frame rating), and that the bed is empty. Then it tears the vehicle down and reassembles the
edited definition at the same pose with `vehicle::spawn_vehicle_in`, keeping
its index in `Vehicles`. The old parts go back to the inventory as items with
their health. The garage functions take `&mut World`, so a scenario's
exclusive system or the UI can call them. `test.craft.fit` runs the whole
loop. Formats, the repair formula and the differences from Plane are in
[Recipes](../specs/recipes.md).

## Garage and vehicle selection (FATE-98)

- `fate_game::garage::fitting`: `GarageRules` (`data/garage.ron`), the plain
  `Loadout` (vehicle file, fitted items by anchor, empty anchors) and the pure
  `validate_fit`.
- `fate_game::garage::roster`: the serialisable `Garage` of owned vehicles
  with their state, the `GarageOp`s and `apply` (shaped like the FATE-43
  reducers), the `GarageStore` seam with `SoloGarage` over the solo save,
  the run lock and the loaner, and `note_wrecks`, which marks a garage
  vehicle wrecked from `damage::Wrecked`.

- `fate_game::structure`: fixed buildings from `data/structures/` with
  their glb hulls, kinematic doors that `drive_doors` turns about their
  hinges near the player, and the garage pad (`on_garage_pad`).
  `spawn_shapes` puts up a piece of plain shapes and `remove` takes any
  structure down. The Hollow's navmesh
  [follows both](navigation.md#structures-and-doors).

The component that keeps a live vehicle's last definition is
`garage::Assembled` (it was `Loadout` before FATE-98). See
[Garage and vehicle selection](../design/garage.md).

## Where the vehicle code is

`fate_game::vehicle` keeps its public names. Its code is split by job
(FATE-157):

| File | Holds |
| --- | --- |
| `vehicle.rs` | components, resources, controller input and `install` |
| `vehicle/assemble.rs` | spawning a vehicle from its definition, and despawning it |
| `vehicle/drive.rs` | controls, drivetrain, brakes, suspension and tyre forces |
| `vehicle/impacts.rs` | the impact solver boost, breakage and parts coming off |

## Possession (FATE-36)

`fate_game::possess` gives the alien its core ability. `possess::install(app,
home)` starts it with the player in vehicle `home`. `make_possessable_vehicle`,
`spawn_forklift` and `spawn_machine_stub` (the pump and the turret) add
targets. A possessable with `effects: false` (the crane) is entered without
the possession effects. `Possession::slot` is the player whose input counts
(FATE-157): it comes from the home vehicle's `DriverInput`, and each vehicle
the alien takes gets the same slot. More players are covered in
[Several players](#several-players-fate-157). Three systems run in the fixed step:

- `possess`, before the driver input is read: targeting, hold-to-jump, the
  machine timer and the hand-over of `DriverInput`;
- `hold_parked`, between reading the input and applying it: it keeps every
  `Parked` vehicle at full brake with the handbrake on;
- `drive_machines`, before the physics step: the possessed machine's verbs
  move the forklift's kinematic bodies, or switch the pump or turn the turret.

The buttons are `BUTTON_POSSESS` (bit 6), `BUTTON_VERB_A` (7) and
`BUTTON_VERB_B` (8). The client maps them from the Possess, Weapon 1 and
Weapon 2 actions. Missions read `PossessionEvents`. The rules, the targeting
formula, the state diagram and the differences from Plane are in
[Possession](../specs/possession.md).

## Several players (FATE-157)

A world can hold several players, told apart by their input slot. The first
player is the one the story, the save and the client follow. The existing
resources still mean that player, so single-player code did not have to change.

| State | First player | Every player | Adding one |
| --- | --- | --- | --- |
| Possession | `Possession` dereferences to it | `Possession::players`, `of(slot)` | `possess::install(app, home)` again |
| Spark | `SparkState` dereferences to slot 0 | `SparkState::of(slot)` | By itself, when a player's vehicle is wrecked |
| Scavenging, inventory, yield guard | `Player`, `ScavengeState`, `Inventory`, `YieldGuard` | plus `MoreScavengers`, by slot | Insert a `Scavenger` |

Players act in order: the first, then by slot. That settles ties the same way in
every run:

- Nobody can possess a vehicle or machine another player drives, inhabits or
  calls home. If two finish a hold on the same tick, the first in order gets it.
- A pickup goes to the nearest player in reach.
- Only its own player steers or ends a spark, and the loaner goes to them.

!!! note "Still for the first player only"
    - **Mined material.** The terrain does not record who dug.
    - **Store claims**, and the salvage and debris pickups the store prices.
      Other players roll loot locally; granting it is FATE-60.
    - **Terrain streaming** centres on the first player's vehicle.
    - **Missions**, by design.

## Mobile crane (FATE-125)

`fate_game::crane` drives the K-51 crane's rig: three parts of its vehicle
data (turntable, boom, hook with the magnet) on a slew hinge, a luff hinge and
a ball joint. `crane::install(app)` adds `crane_control`, which runs after the
driver input is read and before the physics step. For the crane holding the
`DriverInput`, verbs A and B (1 / 2) luff the boom and verbs C and D
(`BUTTON_VERB_C`, bit 9, and `BUTTON_VERB_D`, bit 10; keys 3 / 4) slew it.
Each moves a ramped target angle that a PD torque follows, and a drag force
damps the hook's swing. Interact works the magnet: a press fixes the item
from `magnet_target` to the magnet face, and a hold drops it. Cargo comes out
of a bed with `cargo::take_item`. `MagnetEvents` reports what the magnet did,
and `crane::overlays` gives the client the rope and the target marker. The
formulas, tuning and differences from Plane are in
[Mobile crane](../specs/crane.md).

## Damage and part loss (FATE-31)

`fate_game::damage::install(app)` switches the damage model on for a scene,
after `vehicle::install`. Its systems run in the `DamagePost` set, inside
`FixedPostUpdate` and before the floating-origin shift, in this order:

1. `apply_damage` turns the frame and bed contacts over 1,500 N·s into part
   damage (the hit part, the parts within 2 m, and the running gear on an
   underbody hit). It records dents, writes `PartDamaged` and `Sparks`, and
   detaches panels at 0 health through `vehicle::detach_part`, the same
   path joint breaks take.
2. `part_effects` sets each vehicle's `PartEffects`: a dead engine, a stuck
   gearbox, or a battery with no ability energy. `step_drivetrain` reads
   them, and the tyre is punctured in `apply_damage`. It also starts and stops the
   looping steam, smoke and fire effects.
3. `check_wrecks` adds `Wrecked` and writes `VehicleWrecked`.
4. `age_debris` sends `PartBroken` for new debris. After 20 s it turns the
   debris into salvage `Pickup`s.
5. `respawn_wrecked` (with a `WreckRespawn`) gives the player a fresh
   vehicle at camp.

### Dents on the skin

FATE-122. A dent goes into a panel's `DentMap` at the point of the struck
part's render surface nearest the contact, not at the contact. The contact
$\mathbf c$, in vehicle space, is moved into the part's frame and projected
onto its triangles:

$$
\mathbf d = \underset{\mathbf q \,\in\, \text{skin}}{\arg\min} \lVert \mathbf q - R_p^{-1}(\mathbf c - \mathbf t_p) \rVert
$$

where $(R_p, \mathbf t_p)$ is the part's rest pose and the skin is its
`render_shapes` (for art parts the glb node's triangle mesh, the mirror
included on a door). Each triangle's nearest point follows Ericson's
*Real-Time Collision Detection* (5.1.5).

!!! example "Worked example: the 80 km/h crash (`test.pickup.crash`)"
    The crash leaves three dents. The struck fender's came from a spread hit
    recorded 1.337 m from its skin; the hood's and the second fender's, both
    on panels that broke off, 0.238 m and 0.362 m. Projected, all three sit
    0.000 m from the skin (the acceptance bound is 0.02 m), at depths of
    0.047, 0.080 and 0.080 m.

| Crash dent | Before (at the contact) | After (projected) | On debris |
| --- | --- | --- | --- |
| `panel.pickup_fender`, spread hit | 1.337 m | 0.000 m | no |
| `panel.pickup_hood` | 0.238 m | 0.000 m | yes |
| `panel.pickup_fender` | 0.362 m | 0.000 m | yes |

Before, the client snapped attached panels' dents but not debris's (it
looked the part up through `PartOf`), so the broken-off panels showed none.

![The crash's front, before and after](../assets/img/fate-122/crash-front.jpg)

![Wider, with the fender that broke off, before and after](../assets/img/fate-122/crash-debris.jpg)

![The hood's edge at 4×, before and after: the projected dent notches it](../assets/img/fate-122/hood-zoom.jpg)

*`fate-client-native --crash-capture <dir>`: the crash run to its end, then
the turntable camera at the front. Left before, right after.*

??? warning "Differences from Plane (FATE-122)"
    - **The door hulls are unchanged.** Dents now project onto the render
      mesh, not the collision hull, so the mirror in the hull no longer
      lifts them off the skin; a tighter hull would change the physics and
      the golden hashes for no visual gain.
    - **Debris needed no change:** a detached panel keeps its entity and its
      `DentMap`. A test now checks that the crash's broken-off panels carry
      their dents.

With damage installed, `vehicle::impact_breakage` (the FATE-23 rule) does
nothing. Formulas, worked examples and tables are in
[Damage model](../specs/damage-model.md).

## Sound events (FATE-39)

`fate_game::sound::install` adds one system after the physics step. It turns
contacts (by impulse), broken joints, scavenging, pickups and possession
jumps into `fate_core::audio::AudioEvent`s. The clients install it when they
attach audio; headless runs never do. See [audio](audio.md).

## Missions and cutscenes (FATE-37)

`fate_game::mission` runs the story missions from `data/missions/*.ron`;
`fate_game::cutscene` holds the camera and timeline files
(`data/cutscenes/*.ron`) and samples their spline. `mission::install(app,
def, anchors)` starts a mission whose areas are placed off world-generation
anchors. Two systems run in the fixed step:

- `mission_input`, before possession and the driver input: it holds the
  truck during a cutscene and reads the skip, gates Possession, and turns a
  held Interact into a mission action (craft, fit);
- `mission_post`, after scavenging and crafting: it fires the cutscene's
  event keys (`VfxEvent`, `AudioCue`), runs actions, respawns a wreck at the
  checkpoint, and advances objectives and beats, firing their events
  (spawns, unlocks, checkpoints, the field toolkit).

The client reads `mission::hud` and `mission::cutscene_shot`, and saves
`mission::save_file` at each checkpoint. `mission::resume` restores a save
at its checkpoint. `garage::rebuild` (a part swap, a respawn, a resume) now
keeps possession, the floating-origin focus and the terrain focus on the new
bodies. `physics::Tint` gives prefabs, the forklift and crates their debug
colours in the clients.

| Scenario | What it does |
| --- | --- |
| `m1.first_host` | Mission 1 in the generated Dead Town, to play with `--play` (the autopilot drives otherwise) |
| `test.m1.autoplay` | The same, played start to finish by a closed-loop autopilot; a golden replay. `crates/game/tests/m1_autoplay.rs` checks every beat, the unlock flags and a checkpoint resume (release only); `m1_rules.rs` checks the skip, the Possession gate and the flip respawn |

The formats, the runtime diagram and the differences from Plane are in
[Mission and cutscene format](../specs/mission-format.md).

