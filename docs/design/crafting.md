# Crafting, dismantling, patterns and tuning

FATE-45, spec 07a §4. Crafting is the progression loop that keeps a
well-rolled Rare useful. The rules live once, in the store engine
(`fate_meta::engine`) and `fate_meta::craft`. The game's Mission 1
workbench uses the same recipe format and the same repair formula, so a
repair costs the same grams offline and online.

??? warning "Differences from Plane (spec 07a §4 and FATE-45)"
    - **Stores hold grams.** Phase 1's inventory and recipes are in grams
      (06b §14), so the store keeps grams too. 07a's unit amounts (the
      tier materials in a craft cost, tuning costs, loot amounts, daily caps,
      yields and the starter kit) are converted with each material's
      `unit_g`. The conformance fixtures use `unit_g = 1`.
    - **Costs come from the recipes.** A Common craft costs its
      `data/recipes` inputs. 07a's "Common all-terrain tyres cost 12 rubber,
      4 scrap steel and 2 polymer" is replaced by the FATE-35 recipe: 6 kg of
      rubber, 1.5 kg of steel and 0.5 kg of polymer for a set of four.
    - **One craft makes the recipe's `count`.** `craft` returns every new
      item.
    - **Salvage never pays more than the part costs** (FATE-136). Salvaging
      an own part gives `salvage_fraction` (0.3) of one item's bill, rounded
      down. That is below its craft cost. It is at most a repair from empty,
      which costs `repair_fraction` (also 0.3) of the bill, rounded up, and
      it is often exactly equal. The equal case makes nothing: a
      repair-then-salvage loop ends with no more of any material than it
      began with, and it uses up the item, which exists once (crafted,
      dropped or imported). `salvage_never_pays_more_than_the_part_costs`
      checks all three, strictly below the craft, at most the repair and a
      loop that never gains, for every archetype at every rarity.
      `fate_meta::craft::salvage_grams` holds the rounding, shared by the
      store and the test.
    - **Repair needs a bill, not a recipe** (FATE-136). Parts with no recipe
      are priced from FATE-31's material bill for their kind and mass, so
      every vehicle part can be repaired. Crafting still needs a recipe and
      its pattern.
    - **A Common recipe with `requires_pattern: false` needs no pattern.**
      Mission 1's tyres are like this. Every higher tier needs the pattern.
    - **The tier materials are one per tier** (`tier_materials` in
      `data/meta.ron`): aluminium, salvaged microchips, superalloy and
      resonant crystal. Per-family tier materials can come later.
    - **Crafted Commons carry no stock perk yet.** A dropped Common carries
      its perk file's stock perk.
    - **Dismantling is not on the workbench screen.** It stays on the
      garage roster's breakdown and the store garage (FATE-98). The
      workbench crafts, tunes and repairs.
    - **One perk per column, all distinct.** The store accepts any unlocked
      perk in any column. The screen offers each column the pattern's perks
      that its perk file puts in that column, and never the same perk twice.

## Stations

The rarity a settlement can craft depends on its utilities. Refining uses
the same stations.

| Rarity | Station | Unlocked by |
| --- | --- | --- |
| Common | Workbench | Mission 1 |
| Uncommon | Smelter | Mission 2 (Water works) |
| Rare | Fabricator | Mission 3 |
| Legendary | Foundry | Mission 4 |
| Exotic | never crafted | named sources only |

## Costs

A craft of tier $r$ costs the Common recipe's grams $g_m$ (for `count`
items) times the tier factor $f_r$, plus $e_{r,t}$ units of tier $t$'s
material at $u_t$ grams a unit:

$$
\text{cost}_m(r) = \lceil f_r\, g_m \rceil, \qquad
\text{cost}_{t}(r) = e_{r,t}\, u_t
$$

with $f$ = 1, 1.5, 2.5 and 4 for Common, Uncommon, Rare and Legendary.

**Worked example: Rare all-terrain tyres.** The recipe is 6 kg of rubber,
1.5 kg of steel and 0.5 kg of polymer for four tyres. At Rare,
$f = 2.5$, plus 6 units of salvaged microchips at 50 g each:

$$
15\ \text{kg rubber} + 3.75\ \text{kg steel} + 1.25\ \text{kg polymer} + 6 \times 50\ \text{g} = 300\ \text{g of microchips}
$$

**Dismantling** one item returns 40 % of its share of the craft cost,
scaled by condition $c$ (per-mille), rounded down:

$$
\text{back}_m = \left\lfloor 0.4 \cdot \frac{\text{cost}_m}{\text{count}} \cdot \frac{c}{1000} \right\rfloor
$$

**Repair** from condition $c$ to 1000 costs, rounded up:

$$
\text{repair}_m = \left\lceil \frac{1000 - c}{1000} \cdot 0.3 \cdot \frac{\text{cost}_m}{\text{count}} \right\rceil
$$

The cost is the part's recipe when it has one. A part with no recipe (an
engine, a body panel, almost every vehicle part) is priced from its
**material bill** instead (FATE-136): `data/damage.ron`'s bill for its kind,
in grams per kilogram, times its mass, with $\text{count} = 1$. This is the
bill FATE-31's salvage comes from, and the rarity's cost applies as for a
craft. An archetype with neither a recipe nor a bill (the core chips) cannot
be repaired (`Locked`). `fate_meta::craft::repair_bill` holds the rule. The
store and the garage card (FATE-98) both call it.

*Worked example.* The panel van's engine weighs 230 kg, and an Engine's bill
is 900 g of scrap steel, 60 g of copper wire and 40 g of rubber per
kilogram. So its bill is 207 kg of steel, 13.8 kg of wire and 9.2 kg of
rubber. At half condition ($c = 500$) a repair costs
$\lceil 0.5 \times 0.3 \times 207\,000 \rceil = 31\,050$ g of steel, 2,070 g of
wire and 1,380 g of rubber.

**Tuning** level $k$ costs $k \times$ the tier's tune cost, in units of the
item's tier material. The tier's cap is 0, 2, 5 or 10.

--8<-- "reference/generated/craft-costs.md"

## Patterns

- An archetype's pattern unlocks after **3 dismantles** of it, at any
  rarity. Each dismantle merges that copy's perks into `unlocked_perks`.
- A crafted item takes one perk per random column, chosen from
  `unlocked_perks`. It never has two options in a column; only drops can.

**At the workbench (FATE-136).** In store mode the game reads the account's
patterns and utilities from the store after every refresh
(`craft::StorePatterns`). Each unlocked pattern with a Common recipe is
offered (`craft::pattern_offers`) at every rarity whose station the account
has (`craft_gate`: the Smelter for Uncommon). The offer carries the store's
cost and the pattern's perks. `craft::start_pattern_craft_in` sends the
store's `craft` with one chosen perk per column. The store checks the
pattern, the station and the perks, and debits the materials. The items
arrive at the recipe's delivery tick, at the crafted rarity.

*Worked example: Uncommon armour sheet.* The Common recipe is 12 kg of
scrap steel and 0.5 kg of copper wire. At Uncommon, $f = 1.5$, plus 4 units
of aluminium at 1 kg each:

$$
18\ \text{kg steel} + 0.75\ \text{kg copper wire} + 4\ \text{kg aluminium}
$$

with one perk from the pattern's `unlocked_perks`. Tuning it to level 1
then costs $1 \times 2$ units of aluminium.

```mermaid
flowchart LR
  A[scavenge wrecks] --> B[kill drones: 3 Uncommon copies]
  B --> C[dismantle 3: pattern + perks]
  C --> D[Water Works: Smelter]
  D --> E[mine bauxite, refine aluminium]
  E --> F[craft Uncommon, chosen perk]
  F --> G[tune]
  G --> H[repair a worn tyre]
```

`the_pattern_session_scavenges_unlocks_crafts_tunes_and_repairs`
(`crates/game/tests/inventory_store.rs`) plays that session in store mode.
Every step goes through the store, and the dupe scan is clean.

## The workbench screen

FATE-136. The player crafts at the camp workbench. Interact opens the
screen within `workbench_radius_m` of it. The garage screen's Inventory tab
also opens it (AbilitySurge, R or D-pad right) wherever parts can be worked
on. `fate_ui::workbench` draws it from a plain `WorkbenchView`.
`crates/client-web/src/workbench_view.rs` builds that view from the game and
the store, for both clients, and carries out the screen's events.

![The workbench: the Uncommon armour sheet's pattern offer, its perk and cost](../assets/img/fate-136/workbench-offer.png)

**Craft tab.** The list is grouped by kind (Parts, Weapons, Materials). It
keeps what cannot be made yet, greyed, with the reason:

| Row | Comes from | Locked when | Reason shown |
| --- | --- | --- | --- |
| Common recipe, refinement | `craft::recipes` (only what the store can make, in store mode) | the camp lacks the recipe's station | Needs the Smelter |
| Pattern offer | `craft::pattern_offers` | never: it is only offered at the account's stations | — |
| A pattern's next rarity | an unlocked pattern, the first rarity above its offers | its station is missing (`craft_gate`) | Needs the Fabricator |
| A locked pattern | `StorePatterns`, at Uncommon | fewer than `pattern_dismantles` (3) dismantled | Needs a pattern: dismantle 1 more copy |
| Any row | its cost against the inventory | a material falls short | Not enough materials |

The detail panel shows the result at its rarity and station, its stats (the
part's numbers), the change to the vehicle's stats against the fitted part
of its kind (`garage_view::craft_preview`, the garage's preview), and the
cost as have and need per material, with the shortfall in the danger
colour. A pattern craft has one perk picker per column, with each perk's
effect from its perk file (`Hardened: Durability ×1.15`). The Craft button
opens a confirm box. Its Craft sends exactly one store call.

**Parts tab.** The spare parts (held, not fitted), with their condition,
tuning level and cap, and the costs of the next tune and of a repair to
full. Tune (Interact) and Repair (AbilitySurge) ask on the first press and
go through `StoreGarage::tune` and `StoreGarage::repair` on the second.

**Results.** The message line shows "Crafting 1 × Uncommon Armour sheet
(Hardened): ready in 8 s", then "Made …" when the items are delivered. A
refusal shows in the danger colour, in plain words: before the call
("Can't craft: Not enough Aluminium (have 0 g, need 4.0 kg)"), or from the
store's answer ("The store refused the craft: you do not have enough
materials").

**Input.** Keyboard, mouse and gamepad. The prompts come from the player's
bindings (`workbench::Prompts`): the first key bound to each action, or the
first pad button while the pad is in use. Rebinding Accept to Space shows
"Space Craft". The mouse clicks rows, tabs, the perk arrows and every
button.

```mermaid
flowchart TD
  A[At the camp workbench: Interact] --> W
  G[Garage screen, Inventory tab: R / D-pad right] --> W
  W[Workbench, Craft tab] -->|up/down, click| S[Select a row]
  S --> L{Locked or short?}
  L -->|yes| R[Greyed: the reason, Craft disabled]
  L -->|no| P[Pick a perk per column]
  P --> C[Craft: confirm box]
  C -->|Back| S
  C -->|Accept| K[One store craft with the chosen perks]
  K -->|store refuses| X[Message: the refusal in plain words]
  K -->|items delivered| M[Message: Made 1 × Uncommon Armour sheet]
  W -->|ShiftUp| T[Parts tab]
  T --> U[Tune: press twice] --> SG[StoreGarage::tune]
  T --> V[Repair: press twice] --> SR[StoreGarage::repair]
```

The tests: `offers_and_locks_follow_the_account` (no Smelter, then with it;
nothing held, then enough), `confirming_sends_one_store_craft_with_the_chosen_perk`
and `a_refusal_shows_its_reason` (`workbench_view.rs`), and the screen's own
tests in `crates/ui/src/workbench.rs`. `fate-client-native
--workbench-capture <dir>` records a full craft natively;

![Native: the pattern offer chosen, its perk changed from Composite to Hardened, the confirm box, the craft through the store, "Made 1 × Uncommon Armour sheet (Hardened)", then the Parts tab with the new sheet](../assets/img/fate-136/workbench-craft.gif)


`scripts/workbench-web.mjs` records the same on the web
(`?scene=test.craft.fit&account=workbench&menu=workbench`):

![Web: the same craft in the browser client, ending on "Made 1 × Uncommon Armour sheet (Hardened)"](../assets/img/fate-136/workbench-web.gif)

## Refining

Refining recipes turn ore into the tier materials (plan 01b's chains). They
are `data/recipes/refine_*.ron`, gated by station, and run with
`MetaStore::refine`.

--8<-- "reference/generated/refining.md"

See [Progression](progression.md) for how long all this takes.
