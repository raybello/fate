# game

!!! abstract "Status: scenarios and physics glue"
    `fate-game` holds the Phase 0 scenarios (`smoke.drop`, `smoke.pickup1`) and the minimal ECS glue to the physics world (`fate_game::physics`: `install`, `PhysicsStep`, `track`), shared by the [headless runner](../guides/headless-runner.md) and the [clients](clients.md) since FATE-17. Phase 1 adds vehicle stats (FATE-33), damage (FATE-31), crafting (FATE-35) and Mission 1 (FATE-37). The numbers are in [Reference](../reference/README.md).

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
