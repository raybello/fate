# Perks

!!! warning "Proposal, tunable"
    From Plane spec 07a §3, §10 and §12. The tyre and armour pools are
    generated from `data/perks/*.ron` (FATE-44); weapon perks arrive with
    FATE-49 and core chip stats later.

A perk is a list of stat modifiers plus optional tags. An archetype's
`perk_pool` defines its columns, and a drop rolls one option per column (two
for some Legendary drops from top activities). The number of random columns
comes from the [rarity tier](rarity.md).

```mermaid
flowchart LR
  pool["archetype perk_pool<br/>columns: compound, tread, traits"] --> roll["roll per column<br/>(weighted, distinct)"]
  roll --> mods["StatMod list<br/>{stat, op: Add | Mul, value}"]
  base["base stats"] --> apply["apply Adds, then Muls"]
  mods --> apply
  tuning["tuning: +1 per level"] --> apply
  apply --> final["final item stats"]
```

## Applying modifiers

For a stat with base value \(b\), the additive modifiers \(a_i\), the
multiplicative modifiers \(m_j\) and tuning level \(t\):

$$
x = \left(b + t + \sum_i a_i\right) \prod_j m_j
$$

!!! note "Order of operations"
    Adds (including tuning) apply before Muls, as the lead decided for the
    gaps in 07a.

## Perk pools

--8<-- "reference/generated/perk-pools.md"

## Weapon perk columns

Barrel, Feed, Trait 1, Trait 2 and Origin (FATE-49). The data lives in
`data/perks/weapons.ron`; see [Light weapons](../design/weapons.md#perks).

--8<-- "reference/generated/weapons-perks.md"

## Core chip stats

The core chip has four slots: Cortex, Sensor, Conduit and Heart. Each chip
rolls points across six stats. Points add up across the four chips, capped at
100 per stat.

| Rarity | Total points per chip |
| --- | --- |
| Common | 30–36 |
| Uncommon | 40–46 |
| Rare | 50–56 |
| Legendary | 60–68 |
| Exotic | Legendary's range plus a unique perk |

| Stat | Effect |
| --- | --- |
| Resonance | Super charge rate \( = \text{base} \times (1 + R/100) \) |
| Pulse | Pulse cooldown \( = \text{base} \times (1 - 0.5\,P/100) \) |
| Surge | Surge cooldown \( = \text{base} \times (1 - 0.5\,S/100) \) |
| Integrity | Damage resistance \( = 0.25\% \times I \), up to 25% |
| Sync | Steering rate \(+0.15\% \times \text{Sync}\); aim-assist cone \(0.02° \times \text{Sync}\) |
| Overclock | Weapon heat dissipation and reload \(+0.3\% \times O\) |

Worked example: Pulse (EMP burst) has a 30 s base cooldown. With Pulse 70
across the four chips, the cooldown is \(30 \times (1 - 0.5 \times 0.7) = 19.5\) s.

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "Ability cooldown against the core chip stat (proposal, tunable)",
  "width": "container",
  "height": 220,
  "data": {"sequence": {"start": 0, "stop": 101, "step": 5, "as": "stat"}},
  "transform": [
    {"calculate": "30 * (1 - 0.5 * datum.stat / 100)", "as": "Pulse (base 30 s)"},
    {"calculate": "12 * (1 - 0.5 * datum.stat / 100)", "as": "Surge (base 12 s)"},
    {"fold": ["Pulse (base 30 s)", "Surge (base 12 s)"], "as": ["ability", "cooldown"]}
  ],
  "mark": {"type": "line", "point": true, "tooltip": true},
  "encoding": {
    "x": {"field": "stat", "type": "quantitative", "title": "Pulse or Surge stat (summed over chips)"},
    "y": {"field": "cooldown", "type": "quantitative", "title": "Cooldown (s)"},
    "color": {"field": "ability", "type": "nominal", "title": null}
  }
}
```
