# Progression: time to a first craft

FATE-45's acceptance asks for a balance simulation showing that the first
Rare craft comes after **2 to 4 hours of play**. `fate-tools balance craft`
models it from `data/progression.ron`, the recipes, the craft rules and the
Phase 1 salvage tables:

```sh
cargo run -p fate-tools -- balance craft --archetype tire.all_terrain --rarity Rare
```

```text
first Rare tire.all_terrain: 2.30 h of play
  stations ready at 2.30 h; materials gathered in 0.47 h (slowest: mat.rubber)
```

## The model

$$
T = \max\left(T_{\text{stations}},\ \max_m \frac{\text{need}_m}{\text{income}_m}\right)
$$

- **Need** is the craft cost, plus the pattern if the craft needs one.
  The pattern costs Common crafts until 3 copies can be dismantled, less
  what the dismantles return. Refined materials are expanded through their
  refining recipes into ore, and each recipe's station counts.
- **Income** per hour is the salvage tables' expected grams times the
  nodes used per hour, plus mining: minutes per hour × the excavator's
  maximum yield (`data/meta.ron`) × an efficiency.
- **Stations** are ready at the hours of story pacing in
  `data/progression.ron`. The fabricator opens at Mission 3, at 2.3 h.

It is a model for tuning, not a rule: nothing in the game reads
`data/progression.ron`. The `first_rare_craft_takes_two_to_four_hours`
test keeps it in the 2–4 h band.

## Results

--8<-- "reference/generated/progression.md"

**What it says.** Story pacing gates the first Rare, at Mission 3. The
materials take under half an hour of the 2.3 h. So tuning Rare costs moves
the time only once a cost needs more than about 2.3 h of income. Legendary
needs superalloy, which nothing yields until Phase 5's content.
