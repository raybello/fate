# game

!!! abstract "Status: scenarios and physics glue"
    `fate-game` holds the Phase 0 scenarios (`smoke.drop`, `smoke.pickup1`, `bench.vehicles30`, `test.longdrive`), the minimal ECS glue to the physics world (`fate_game::physics`: `install`, `PhysicsStep`, `track`) and the floating-origin system (`fate_game::origin`, FATE-19), shared by the [headless runner](../guides/headless-runner.md) and the [clients](clients.md) since FATE-17. Phase 1 adds vehicle stats (FATE-33), damage (FATE-31), crafting (FATE-35) and Mission 1 (FATE-37). The numbers are in [Reference](../reference/README.md).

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
