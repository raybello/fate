# Pipe sections

FATE-52, spec 07a §13: the second stage of Mission 2, "Running Water", is to collect six pipe
sections at the depot and haul them in the pickup's bed to the pumps. A pipe section is a cargo
item (`data/cargo/pipe_section.ron`) drawn from its model, the depot's pipes are cargo pickups, and
`ObjectiveKind::Haul` counts what reaches the drop-off (`crates/game/src/haul.rs`). Mission 2 wires
it up in a later PR; `test.pipes` and `test.pipes.crash` exercise it now.

!!! info "Differences from Plane (FATE-52)"
    - **"A broken section" is one thrown out of the bed or hit hard.** A pipe section breaks when a
      contact impulse on it passes `break_impulse_ns` (500 N·s) or when it falls out of the bed. A
      crash rarely breaks one: the truck crumples over about half a second and six pipes fill the
      bed's length, so they cannot slam into the headboard. Falling out is how a load is lost.
      Each broken pipe comes back as a pickup at the depot.
    - **Pipes are collected by driving through them**, the same pickup path as scavenged debris (a
      3 m radius), and they load into the bed at the lowest free spot. There is no crane or forklift
      step.
    - **Several trips are allowed.** Stopping in the drop-off area unloads every pipe in the bed and
      counts it; `Haul` completes at six, however many trips that takes.

## The pipe section

![The pipe section (Blender preview)](../assets/img/fate-52/pipe-section.png){ width="420" }

--8<-- "reference/generated/cargo.md"

It is 1.6 m long and 0.34 m across its flanges, lying along the bed, so six fit in the art
pickup's bed in two layers (`test.pipes` loads all six). A full load is $6 \times 55 = 330$ kg.

A pipe loads at the lowest free spot in the bed, found by sweeping it down at points on a grid. For
round items the grid is 5 cm (crates use 20 cm), so a pipe settles into the groove between two
others rather than on one's crown. Worked example: on two floor pipes $s = 0.35$ m apart, a nested
pipe's centre sits

$$
h = \sqrt{(2r)^2 - (s/2)^2} = \sqrt{0.34^2 - 0.175^2} \approx 0.29 \text{ m}
$$

above theirs, held by both, against $2r = 0.34$ m balanced on a single crown.

![The six pipes in the bed before and after: on the 0.2 m grid the upper pipes balance on the lower ones' crowns, one beside the side wall; on the 5 cm grid they settle into the grooves (native, test.pipes)](../assets/img/fate-52/pipes-bed-before-after.jpg) On the coarser grid a
pipe could only land on a crown, and the ride rolled it over the side: on all-terrain tyres one
rolled out on the way to the pump yard in Mission 2's autoplay.

A pipe breaks when a single contact impulse on it passes $J_\text{break} = 500$ N·s. For a 55 kg
pipe that is a velocity change of

$$
\Delta v = \frac{J_\text{break}}{m} = \frac{500}{55} \approx 9.1 \text{ m/s},
$$

a hit at about 33 km/h relative to what it strikes. A pipe settled in the bed welds to it (FATE-32),
and a hard hit first releases the weld; it breaks on its next tick as a free body.

## The haul

```mermaid
flowchart LR
  depot["Depot: six pipe pickups in a row"] -->|"drive within 3 m"| inv["collected into the inventory"]
  inv -->|"load_collected"| bed["in the bed (lowest free spot)"]
  bed -->|"stop in the drop-off area"| unload["unload: counted, laid fixed at the area"]
  bed -->|"falls out, or a hit over 500 N·s"| broken["broken: CargoBreaks"]
  broken -->|"respawn_broken"| depot
  unload --> done["Haul done at 6"]
```

![The pickup drives through the depot and collects the six pipe sections (native, test.pipes)](../assets/img/fate-52/pipes-haul.gif)

| Six in the bed | Unloaded at the drop-off | Thrown out off the ramp (test.pipes.crash) |
| --- | --- | --- |
| ![In the bed](../assets/img/fate-52/pipes-bed.jpg) | ![Laid at the drop-off](../assets/img/fate-52/pipes-drop.jpg) | ![Off the ramp](../assets/img/fate-52/pipes-crash.jpg) |

| Piece | Does |
| --- | --- |
| `SpawnKind::Pickups(item, count)` | lays `count` pickups of a cargo item in a row at an area, side by side across it |
| `ObjectiveKind::Haul(item, n, to, depot)` | loads collected pipes into the bed, unloads them when the player stops in `to`, lays them there, replaces broken ones at `depot`, and completes at `n`; the HUD shows "(4 / 6 delivered, 2 in the bed)" and points at the depot or the drop-off |
| `cargo::CargoBreaks` | the breaks, for the mission to drain; broken items' bodies go at the start of the next tick |

## Performance

Six loose pipe sections on the cargo off-road drive (`cargo run --release -p fate-game --example
cargo_bench -- --pipes`, the p50 step time against an empty bed, the median of five runs):

| Load | Step-time overhead | Budget (`cargo_overhead_pct`) |
| --- | --- | --- |
| Six loose pipe sections | −0.35 % (noise: settled pipes weld to the bed) | 10 % |
| Ten crates (the budget's own load) | 3.42 % | 10 % |

## Code and tests

| Piece | Where |
| --- | --- |
| The item, the break rule | `data/cargo/pipe_section.ron`; `CargoDef::{model, break_impulse_ns}`; `cargo::update_cargo` |
| Pickups and the haul | `cargo::spawn_pickup_in`; `haul::{load_collected, unload, place_delivered, respawn_broken}`; `mission` (`Pickups`, `Haul`) |
| Scenes | `test.pipes` (golden `tests/golden/test_pipes`), `test.pipes.crash` |
| Tests | `tests/pipes.rs`: six collected at the depot fill the bed and are unloaded and laid at the drop-off; off a ramp at 60 km/h, the pipes thrown out break and each comes back at the depot |
