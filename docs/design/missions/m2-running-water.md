# Mission 2: Running Water

FATE-52, spec 07a §13; the plan's story table: *the settlement's crystal seed is overheating and
needs water. Dig a channel with an excavator, haul pipe in the pickup bed, and possess the old pumps
while Hollow drones attack.* It unlocks the camp's Water utility (so the smelter and Uncommon
crafting), the smelter and light weapon mounts.

The mission is data: `data/missions/m2_running_water.ron`, run by Mission 1's framework (FATE-37)
with three objective kinds added for it: `DigChannel` (the excavator), `Haul` (the pipe sections)
and `Hold` (the pump stations). It runs on the solo map after Mission 1 (`m2.running_water`), and
`test.m2.autoplay` plays it start to finish.

!!! info "Differences from Plane (FATE-52)"
    - **The pipe depot is on the settlement road, 60 m short of the ford**, not by the old gas
      station. The gas station sits among the Dead Town's wrecks and buildings, where the haul
      would be a slalom through debris with a full bed. On the road, the run is one direction: camp,
      depot, pump yard.
    - **The contribution is a fourth beat, right after the hold**, wherever the player is: the
      salvage goes into the camp's water works through the store, without a drive back to the seed.
    - **The mission loot is the project's materials**, store-rolled: three loot sources, one per
      material, because a table draws its entries with replacement. For now the reward covers the
      whole project; cutting it back so the player tops it up from scavenging is a data change.
    - **The clients play it through the store** (store mode on since FATE-136 part 3b): the beat
      waits for the store to report the project done, and the store unlocks Water and the smelter
      on the account. The headless scenes and goldens keep the store mode off: there the
      objective is met at once, and the beat's `GrantUtility(Water)` and flags stand in.
    - **Checkpoints are the save's mission checkpoints** (one at each stage's start). Mission 2
      resumes at its last stage, as Mission 1 does. The project's progress is the store's
      (`project_progress`); the save keeps only the calls in flight, to resend them.
    - **From a tool machine, Possess recalls the alien to its pickup from anywhere** when nothing
      is in reach. The excavator ends its channel about 45 m from where the pickup was left, out of
      possession range.

## The mission

--8<-- "reference/generated/mission-m2_running_water-diagram.md"

--8<-- "reference/generated/mission-m2_running_water-beats.md"

--8<-- "reference/generated/mission-m2_running_water-objectives.md"

The stages, with the machines' own pages:

| Stage | What the player does | Pages |
| --- | --- | --- |
| Dig the channel | possess the excavator by the camp and dig 60 m towards the town to 70 % | [The excavator and channels](../excavator.md) |
| Haul the pipe | drive to the depot, collect the six pipe sections by driving over them, unload them at the pump yard by the ford | [Pipe sections](../pipes.md) |
| Hold the pumps | possess both pump stations, switch them on, and hold 90 s against three Hollow waves | [Pump stations and the hold](../pumps.md) |

## The map

The areas are placed off the world generator's anchors, as Mission 1's are: the camp and the
excavator off the settlement, and the depot and the pump yard off the ford, as (right of the
settlement road, along it towards the camp). The depot is 60 m short of the ford and the pump yard
20 m short of it, so a full haul from the camp is about

$$
d \approx L_\text{road}\,(1 - f_\text{ford}) - 60 \text{ m},
$$

where $L_\text{road}$ is the settlement road's length and $f_\text{ford}$ the fraction of it where
the ford is (`ford_at`, 0.55). Worked example (seed 1): the autoplay's pickup leaves the camp
478 m from the depot. At the autopilot's 14 m/s cruise that is about 34 s, then the crawl through
the depot at 4 to 6 m/s, and 40 m on to the pump yard.

## The water works

The fourth beat gives the salvage to the camp's water works project
(`data/settlements/projects.ron`: 200 scrap steel, 80 copper wire and 40 polymer, unlocking Water
and the smelter). The store owns the project; the sim sends calls through the bridge (FATE-136) and
reads the replies by request id (`crates/game/src/project.rs`):

```mermaid
stateDiagram-v2
  [*] --> Claim: the beat starts (store mode on)
  Claim --> Claim: the claim window is too short
  Claim --> Contribute: Grant (the reward is in the store)
  Contribute --> Done: Progress, done
  Contribute --> Contribute: refused, again after 5 s
  Done --> [*]: the outro, Water
```

The reward rides the scavenge claims (`inventory_store::claim_items`), so claim windows never
overlap. The store accepts $n$ loot-source claims over a window of $T$ seconds only if

$$
n \le \frac{T}{60}\, r\, m
\quad\Longrightarrow\quad
T \ge \frac{60\, n}{r\, m},
$$

with $r$ = `solo_item_claims_per_min` and $m$ = `plausibility_margin` (`data/economy.ron`).
Worked example: the three reward sources with $r = 6$ and $m = 1.25$ need
$T \ge 60 \cdot 3 / 7.5 = 24$ s since the last claim. The hold alone is 90 s, so the claim
goes on the beat's first tick unless a scavenge claim landed in the last 24 s.

The project counts units of each material; the store holds grams, $g = u \cdot u_g$ with $u_g$
the material's `unit_g`:

| Material | Units | `unit_g` | Grams |
| --- | --- | --- | --- |
| Scrap steel | 200 | 1,000 | 200,000 |
| Copper wire | 80 | 500 | 40,000 |
| Polymer | 40 | 500 | 20,000 |

```vegalite
{"$schema":"https://vega.github.io/schema/vega-lite/v5.json","title":"Water works: what goes in, kg","width":360,"height":110,"data":{"values":[{"m":"Scrap steel","kg":200},{"m":"Copper wire","kg":40},{"m":"Polymer","kg":20}]},"mark":{"type":"bar","color":"#4c78a8"},"encoding":{"y":{"field":"m","type":"nominal","title":null,"sort":"-x"},"x":{"field":"kg","type":"quantitative","title":"kg contributed"}}}
```

The HUD line reads, for example, *Give the salvage to the water works (scrap steel 200 / 200,
copper wire 80 / 80, polymer 40 / 40)*. The save keeps the claim and the contribution that were
sent; a resume resends them unchanged, and the store replays its answers rather than granting or
taking twice (`crates/game/tests/water_works.rs`).

## The cutscenes

--8<-- "reference/generated/cutscene-m2_intro-chart.md"

--8<-- "reference/generated/cutscene-m2_outro-chart.md"

## The autoplay

`test.m2.autoplay` plays the mission with a closed-loop autopilot (`crates/game/src/scenarios/m2.rs`).
It skips the cutscenes; drives behind the excavator and possesses it; digs with strokes; recalls;
drives the road to the depot (the route is kept in world positions, so the floating origin can move
under it); crawls through the pipes; stops in the pump yard; possesses pump A from the pickup and
pump B from A; and waits out the hold. It drives the pickup as Mission 1 leaves it, on all-terrain
tyres. With seed 1 it completes at tick 19,076 (318 s):

```mermaid
gantt
  title test.m2.autoplay (seed 1), seconds of game time, approximate
  dateFormat s
  axisFormat %S
  section Dig
  Intro, to the excavator, possess :0, 20s
  Dig the channel to 70 %          :20, 150s
  section Haul
  Recall, drive to the depot, collect :170, 50s
  To the pump yard, unload            :220, 10s
  section Hold
  Possess and switch on both pumps :230, 3s
  The 90 s hold                    :233, 90s
```

Its golden replay is `tests/golden/test_m2_autoplay` (21,000 ticks). The acceptance test
(`tests/m2_autoplay.rs`) checks that the camp has Water after it (the smelter's slot appears and
Uncommon crafting is allowed), that the save carries it, and that a save from the pipes stage
resumes there in a fresh session.

![The excavator digging the channel (native, test.m2.autoplay)](../../assets/img/fate-52/m2-dig.gif)

| The channel | Leaving the depot with six pipe sections | The hold | Done |
| --- | --- | --- | --- |
| ![Dig](../../assets/img/fate-52/m2-dig.jpg) | ![Pipes](../../assets/img/fate-52/m2-pipes.jpg) | ![Hold](../../assets/img/fate-52/m2-hold.jpg) | ![Done](../../assets/img/fate-52/m2-done.jpg) |

## Rules

--8<-- "reference/generated/mission-m2_running_water-rules.md"
