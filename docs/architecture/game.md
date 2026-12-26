# game

!!! abstract "Status: skeleton"
    `fate-game` exists as a crate skeleton (FATE-8). Phase 1 adds vehicle stats (FATE-33), damage (FATE-31), crafting (FATE-35) and Mission 1 (FATE-37). The numbers are in [Reference](../reference/README.md).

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
