# Rarity and drop rates

!!! warning "Proposal, tunable"
    From Plane spec 07a §3. The tier table and the drop chart are generated
    from `data/rarity.ron`, and the per-table odds from `data/loot/*.ron`
    (FATE-44).

## Tiers

--8<-- "reference/generated/rarity-tiers.md"

## Share of drops in a generic table

--8<-- "reference/generated/rarity-drop-share.md"

## How a drop is rolled

Rolls run only on the server, inside the SpacetimeDB reducer, so no client can
fake one. The `fate_meta::loot` module is pure and deterministic ([architecture](../architecture/loot.md)).

```mermaid
flowchart TD
  seed["seed RNG<br/>Pcg64Mcg(xxh3(store seed, request, account, roll))"] --> table["choose table<br/>data/loot/&lt;source&gt;.ron"]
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

## Odds per table

Generated from `data/loot/*.ron`. The formulas, the worked example and
tuning are in [Design › Loot](../design/loot.md).

--8<-- "reference/generated/loot-odds.md"

--8<-- "reference/generated/loot-pity.md"

## Limits

- At most one Exotic part and one Exotic weapon per vehicle, checked at equip.
- Crafting can never produce two options in one perk column; only random
  drops from top activities can.
