# Loot: tiers, tables and tuning

FATE-44, spec 07a §3. Valuable items are rolled **only on the server**. A
client submits a claim ("I killed three Hollow drones") or an activity server
signs a match report; the store rolls the drops with `fate_meta::loot`. No
client code can choose an item, a rarity or a perk.

??? warning "Differences from Plane (spec 07a §3 and FATE-44)"
    - **The roller lives in `fate_meta::loot`, not `fate_game::loot`.**
      The SpacetimeDB module and the web client cannot take fate-game's
      engine dependencies. The roller is pure, so every backend and the
      balance tool share it.
    - **The RNG is seeded from the store seed, the request and the roll
      index (xxh3) in every backend**, including SpacetimeDB, rather than
      from `ctx.rng()`. A roll replays exactly from its request.
    - **Machine guns and rare-tier materials are not in the tables yet.**
      Weapons land with FATE-49 and rare-tier materials with FATE-45. The
      Scrapyard Brawl table rolls tyres, armour and Common materials until
      then.
    - **A perk appears once per item, across all its columns.** That is how
      `trait_1` and `trait_2` can share one list.
    - **Common items carry one fixed perk**, the perk file's `stock` perk,
      in column 0.
    - **Pity numbers are in `data/meta.ron`** (`pity_runs: 8`,
      `pity_legendary_multiplier: 4`).
    - **Solo claims lower the tier, they do not reroll.** A roll above
      Uncommon from a solo source becomes Uncommon (07a §6).

## Tiers

--8<-- "reference/generated/rarity-tiers.md"

## How a drop is rolled

1. **The number of drops:** $n = \min\left(\text{max},\ \text{base} + \left\lfloor \frac{\text{score}}{\text{per\_drop}} \right\rfloor\right)$.
2. For each drop:
    - **Pick an entry** by its weight $w_e$ out of $W = \sum_e w_e$.
    - **An item entry** picks its tier by the entry's tier weights $v_{e,r}$
      out of $V_e = \sum_r v_{e,r}$. It then picks an archetype from its pool,
      and rolls a perk for each random column of that tier.
    - **A material entry** picks a material and a whole amount in
      $[\text{min}, \text{max}]$.
3. **The Origin trait** of the source is added to items.
4. **An Exotic** also carries its entry's fixed unique perk.

So the chance that one drop is an item of tier $r$ is

$$
P(r) = \sum_{e \in \text{items}} \frac{w_e}{W} \cdot \frac{v_{e,r}}{V_e}
$$

**Pity.** After 8 runs of one activity without a Legendary, every
Legendary weight is multiplied by 4 until a Legendary drops. The counter is
per account and activity, so it moves the tier odds but not the entry odds:

$$
P^{\text{pity}}(r) = \sum_{e \in \text{items}} \frac{w_e}{W} \cdot \frac{v_{e,r}\,m_r}{\sum_{r'} v_{e,r'}\,m_{r'}},
\qquad m_{\text{Legendary}} = 4,\ m_{\text{other}} = 1
$$

**Worked example: Scrapyard Brawl.** The entries are tyres (weight 50, with
Legendary 8 out of 100), armour (30, with 10 out of 100) and materials (20):

$$
P_L = \frac{50}{100}\cdot\frac{8}{100} + \frac{30}{100}\cdot\frac{10}{100} = 0.070,
\qquad
P_L^{\text{pity}} = 0.5\cdot\frac{32}{124} + 0.3\cdot\frac{40}{130} \approx 0.221
$$

The chance of at least one Legendary within $k$ runs of $n$ drops each is
$1-(1-P_L)^{nk}$ without pity, and
$1-(1-P_L)^{8n}\,(1-P_L^{\text{pity}})^{n(k-8)}$ once pity applies ($k > 8$).

## Odds per table

Generated from `data/loot/*.ron`. The 100k-roll test
(`simulation_lands_within_one_percent_of_the_configured_odds`) checks the
roller against these numbers, within one percentage point.

--8<-- "reference/generated/loot-odds.md"

## World loot: area drops and caches

In an open world (FATE-128), a Hollow drone killed inside an enemy area
claims its area tier's table (`enemy.hollow_drone.t1` to `t4`), and loot
caches (salvage crates, abandoned vans, supply drops) roll their own
`salvage.*.tN` tables a charge at a time. Their odds are in the table
above; per-tier part chances, expected loot per hour and the cache charges
are on [World enemy areas](world-areas.md#drops).

**Cache refill.** An activity map starts full every run and never refills.
In a player world an emptied cache refills **24 hours** after it was
emptied (`refill_s` in `data/world_areas.ron`), measured by the server's or
the world store's clock, never the client's:

$$
\text{full again at } t_\text{emptied} + \texttt{refill\_s}, \qquad
\text{e.g. emptied at 18:00 on day 1} \Rightarrow \text{full from 18:00 on day 2}
$$

So one crate gives at most one charge a day in a player world: a T3 crate
(three picks, about 10.5 material units and a 52.5 % chance of at least
one part a charge) is worth about 10 units and two thirds of a part a day.

## Legendary within k runs

--8<-- "reference/generated/loot-pity.md"

## Perk pools

--8<-- "reference/generated/perk-pools.md"

## Tuning a table

1. Edit `data/loot/<source>.ron` or `data/perks/<family>.ron`. Every number
   there is tunable. Loaders reject unknown fields, and a pool that matches
   nothing is an error.
2. Run `cargo run -p fate-tools -- docs-gen`. It regenerates this page's
   tables and charts, plus the module's bundle,
   `backend/spacetime/content/loot.ron`.
3. Check the result in simulation:

```sh
cargo run -p fate-tools -- balance loot --table activity.scrapyard_brawl --runs 100000
cargo run -p fate-tools -- balance loot --table activity.scrapyard_brawl --pity --score 800
```

It prints the simulated share of each tier against the configured share, how
often each perk rolled, and the mean material amounts.

```sh
activity.scrapyard_brawl: 100000 runs, 100000 drops (1.00 per run), pity off

tier        simulated configured     diff
Material       20.21%     20.00%   +0.21
Uncommon       46.40%     46.50%   -0.10
Rare           26.40%     26.50%   -0.10
Legendary       6.99%      7.00%   -0.01
```

A table file looks like this (07a §3):

```ron
(
    version: 1,
    source: "activity.scrapyard_brawl",
    origin: Some("origin.scrap_born"),
    drops: (base: 1, per_drop: 400, max: 3),
    entries: [
        (weight: 50, pool: ["tire.all_terrain", "tire.mud"], rarity: Some(Weights({Uncommon: 60, Rare: 32, Legendary: 8}))),
        (weight: 20, pool: ["mat.copper_wire", "mat.polymer"], amount: Some((4, 12))),
    ],
    legendary_double_options: false,
)
```

An entry has a `rarity` (`Fixed(Rare)`, `Weights({...})`, or `Generic` for
`data/rarity.ron`'s weights) or an `amount`, never both. An entry that can
roll Exotic names its `exotic_perk`.
