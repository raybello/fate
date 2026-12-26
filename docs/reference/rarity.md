# Rarity and drop rates

!!! warning "Proposal, tunable"
    From Plane spec 07a §3. The tier table and the drop chart are generated
    from `data/rarity.ron`; the rest is hand-written until the loot module lands
    (Phase 2).

## Tiers

--8<-- "reference/generated/rarity-tiers.md"

## Share of drops in a generic table

--8<-- "reference/generated/rarity-drop-share.md"

## How a drop is rolled

Rolls run only on the server, inside the SpacetimeDB reducer, so no client can
fake one. The `fate_game::loot` module is pure and deterministic.

```mermaid
flowchart TD
  seed["seed RNG<br/>ctx.rng() in SpacetimeDB<br/>Pcg64Mcg(blake3(match, account, roll)) in tests"] --> table["choose table<br/>data/loot/&lt;source&gt;.ron"]
  table --> n["number of drops<br/>n = base + ⌊score / per_drop⌋, clamped to max"]
  n --> entry["per drop: pick an entry by weight"]
  entry --> rarity["entry gives archetype pool<br/>and rarity (or rarity weights)"]
  rarity --> perks["per random perk column:<br/>pick options_per_column distinct perks"]
  perks --> origin["add Origin trait if the source has one"]
  origin --> exotic["Exotic: add fixed unique perk"]
  exotic --> pity["apply pity counter"]
  pity --> rows["insert item_instance, perk_roll<br/>and audit rows"]
```

The number of drops per run is

$$
n = \min\!\left(\text{max},\ \text{base} + \left\lfloor \frac{\text{contribution score}}{\text{per\_drop}} \right\rfloor\right)
$$

**Pity:** after 8 runs of one activity without a Legendary, the next roll's
Legendary weight is multiplied by 4 (tunable). The counter is kept per account
and activity.

## Worked example: a Legendary from Scrapyard Brawl

The proposed table `data/loot/scrapyard_brawl.ron` has three entries:

| Entry weight | Pool | Rarity weights |
| --- | --- | --- |
| 50 | machine guns, scatter guns | Uncommon 60, Rare 32, Legendary 8 |
| 30 | tires, armour | Uncommon 55, Rare 35, Legendary 10 |
| 20 | rare materials (4 to 12) | — |

The chance that one drop is Legendary is

$$
P_L = \frac{50}{100}\cdot\frac{8}{100} + \frac{30}{100}\cdot\frac{10}{100} = 0.04 + 0.03 = 0.07
$$

With pity active, the Legendary weights become 32 and 40:

$$
P_L^{\text{pity}} = 0.5\cdot\frac{32}{60+32+32} + 0.3\cdot\frac{40}{55+35+40} \approx 0.129 + 0.092 = 0.221
$$

With one drop per run, the chance of at least one Legendary in \(k\) runs is
\(1 - (1-P_L)^k\) without pity. With pity it is
\(1 - (1-P_L)^{8}(1-P_L^{\text{pity}})^{k-8}\) for \(k > 8\). After 20 runs that is
76.6% without pity and 97.2% with it.

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "Chance of at least one Legendary from Scrapyard Brawl, one drop per run (proposal, tunable)",
  "width": "container",
  "height": 260,
  "data": {"sequence": {"start": 1, "stop": 31, "as": "k"}},
  "transform": [
    {"calculate": "100 * (1 - pow(0.93, datum.k))", "as": "No pity"},
    {"calculate": "100 * (1 - pow(0.93, min(datum.k, 8)) * pow(1 - 0.2213, max(0, datum.k - 8)))", "as": "Pity after 8 dry runs (4x)"},
    {"fold": ["No pity", "Pity after 8 dry runs (4x)"], "as": ["rule", "p"]}
  ],
  "mark": {"type": "line", "point": true, "tooltip": true},
  "encoding": {
    "x": {"field": "k", "type": "quantitative", "title": "Runs"},
    "y": {"field": "p", "type": "quantitative", "title": "P(at least one Legendary) %", "scale": {"domain": [0, 100]}},
    "color": {"field": "rule", "type": "nominal", "title": null}
  }
}
```

## Limits

- At most one Exotic part and one Exotic weapon per vehicle, checked at equip.
- Crafting can never produce two options in one perk column; only random
  drops from top activities can.
