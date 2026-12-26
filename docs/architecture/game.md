# game

!!! abstract "Status: scenarios and physics glue"
    `fate-game` holds the scenarios (`smoke.drop`, `smoke.pickup1`, `bench.vehicles30`, `test.longdrive`, and from FATE-22 `test.assembly` and `smoke.pickup_art`), the minimal ECS glue to the physics world (`fate_game::physics`: `install`, `PhysicsStep`, `track`), vehicles assembled from part data (`fate_game::vehicle`, `fate_game::content`, FATE-22) and the floating-origin system (`fate_game::origin`, FATE-19), shared by the [headless runner](../guides/headless-runner.md) and the [clients](clients.md) since FATE-17. Phase 1 adds vehicle stats (FATE-33), damage (FATE-31), crafting (FATE-35) and Mission 1 (FATE-37). The numbers are in [Reference](../reference/README.md).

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

## Vehicles from part data (FATE-22)

`fate_game::content` compiles every `data/parts/*.ron`, every
`data/vehicles/*.ron` and the pickup glb into the binary. The web client and
the headless runner then load identical data without file access, and a test
checks that the lists match the directories. `fate_game::vehicle::spawn_vehicle`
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

`fate_game::terrain` holds the `Terrain` resource: the voxel `WorldData`, the `ColliderManager`, residency, soil clumps and the edit log. Its systems run around the physics step: edits and collider swaps before it (`TerrainPre`), clump settling after it. `terrain::install` adds the systems and `terrain::prime` builds the first colliders. Scenarios queue edits in `Terrain::pending` from systems that run `.before(TerrainPre)`. `test.dig.drive` is the first scenario to use it. Details are in [world, Edits and colliders](world.md#edits-and-colliders).
