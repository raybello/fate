# Loot rolls

FATE-44. `fate_meta::loot` holds the file formats, the loader and the
roller. Each store calls the roller from its engine (`report_match_result`,
`claim_solo_rewards`), so it runs inside the server's transaction. Tuning is
in [Design › Loot](../design/loot.md).

```mermaid
flowchart LR
  data["data/loot/*.ron<br/>data/perks/*.ron<br/>data/parts ids<br/>data/materials_items.ron"] --> lib["LootLibrary::load"]
  lib --> gen["fate-tools docs-gen"]
  gen --> bundle["backend/spacetime/content/loot.ron"]
  gen --> pages["docs: odds, pity, perk pools"]
  bundle --> module["SpacetimeDB module<br/>(production build)"]
  lib --> mem["fate-meta-memory<br/>(tests, sandbox, balance)"]
  module & mem --> engine["fate_meta::engine<br/>report_match_result · claim_solo_rewards"]
  engine -->|RollRequest| roll["LootLibrary::roll<br/>Pcg64Mcg(seed)"]
```

## The roller

- **The request.** The engine builds a `RollRequest`: the source, the
  account, a seed of `xxh3(store seed, request or match, account, roll
  index)`, the contribution score, the highest allowed tier (Uncommon for solo
  claims), the account's pity count for the activity, and the origin. The
  client supplies none of these except the source and count of a solo claim,
  which the plausibility checks bound.
- **The roll.** `LootLibrary::roll` seeds `Pcg64Mcg` from the request and
  picks the drops with unbiased weighted choices. The same request gives
  the same drops in every backend and in the balance tool
  (`seeded_rolls_are_reproducible`).
- **Perks.** A tier with $n$ random columns rolls the first $n$ columns of
  the archetype's perk file, one option each. A Legendary from a table with
  `legendary_double_options` rolls two. A perk appears once per item.
- **Pity.** The store increments the counter for each run without a
  Legendary and resets it on one. The conformance case
  `pity_counts_dry_runs_per_activity` checks this on every backend.

## Data checks

`LootLibrary::load` fails on:

- an unknown field;
- a pool that matches no part or material;
- an archetype with no perk file;
- a perk file with fewer than 4 columns;
- an empty column;
- an entry with both or neither of `rarity` and `amount`;
- an Exotic entry with no `exotic_perk`;
- a source used twice.

`every_table_and_perk_file_loads` runs it on the repository's data.

## Budgets (FATE-44)

| Budget | Limit | Measured |
| --- | --- | --- |
| One roll | 20 µs | about 5.6 µs (debug build, 3 drops) |
| 100k rolls against the configured odds | within ±1 point | all tiers within ±0.3 points |
