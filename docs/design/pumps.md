# Pump stations and the hold

FATE-52, spec 07a §13: the last stage of Mission 2, "Running Water", is to possess the two old pump
stations, switch them on, and hold them for 90 s against three Hollow waves (FATE-50). A station is
a fixed machine the alien possesses (`crates/game/src/pump.rs`, `data/pump_station.ron`), and a
hold is a mission's timed defence (`holds:` in the mission file, `ObjectiveKind::Hold`, and
`crates/game/src/waves.rs`). Mission 2 wires them up in its own PR; `test.pumps` runs the hold now
from a small embedded mission.

!!! info "Differences from Plane (FATE-52)"
    - **The hold's clock runs only while both stations run.** Switching one off pauses it. The
      first wave comes when the clock starts, not when the objective does.
    - **Kills do not gate the hold.** It completes on time alone, as agreed (decision (a)): the waves
      are data, spawned through a `WaveHook`, so a hold passes with zero drones. With the Hollow
      installed, `HollowSpawner` places real drones (FATE-50's `spawn_drone`).
    - **A station is a tool, like the forklift**: possessed until the alien jumps back, with no
      cooldown, so the two can be switched on one after the other. A running station stays on after
      the alien leaves.

## The station

![The station's moving parts: the lever throws on, then the handwheel turns (Blender, from the glb's nodes)](../assets/img/fate-52/pump-parts.gif){ width="360" }

--8<-- "reference/generated/pump-station.md"

The model is three GenCraft + TRELLIS.2 models (housing, handwheel and lever), assembled by
`tools/blender/assemble_pump_station.py`. The handwheel sits on the housing's axle stub and the
lever on its right side, each pivoted at its hinge, with `ANCHOR_*` empties and a `COL_*` hull per
part. In the game the housing is a fixed body; the handwheel and lever are kinematic, with no
colliders, posed each tick from the station's state. A test checks the glb's pivots and the
housing's box against the data.

Possessed, verb 1 (PumpOn) switches the station on and verb 2 (PumpOff) off. The lever throws over
`lever_s`, and once it is home the handwheel turns.

## The hold

A mission lists its holds:

```ron
holds: [(id: "pump_hold", area: "pumps", duration_s: 90.0, needs_on: ["pump_a", "pump_b"],
         spawn_radius_m: 25.0, waves: [
    (at_s: 0.0,  enemies: [("hollow.skitter", 4)]),
    (at_s: 30.0, enemies: [("hollow.skitter", 3), ("hollow.wasp", 2)]),
    (at_s: 60.0, enemies: [("hollow.skitter", 4), ("hollow.wasp", 3)]),
])]
```

and `Hold("pump_hold")` runs it. Each tick, with $\mathbb{1}_\text{on}$ true while every station in
`needs_on` runs,

$$
t_{k+1} = t_k + \Delta t \cdot \mathbb{1}_\text{on}, \qquad \text{wave } i \text{ spawns when } t \ge t_i, \qquad \text{done when } t \ge T.
$$

Worked example (`test.pumps`): the second station comes on at tick 320 (5.33 s), so the clock
starts then and the 90 s hold ($90 \times 60 = 5400$ ticks) ends at tick $320 + 5400 = 5720$; the
test sees the mission complete at tick 5,719, a tick early because the clock counts the switching
tick itself. The three waves bring $4 + 5 + 7 = 16$ drones, placed evenly around a
25 m ring from an angle each wave's seed picks.

```mermaid
gantt
  title The pump hold (test.pumps), seconds of hold time
  dateFormat s
  axisFormat %S
  section Clock
  Both stations running :active, 0, 90s
  section Waves
  Wave 1: 4 Skitters :milestone, 0, 0s
  Wave 2: 3 Skitters, 2 Wasps :milestone, 30, 0s
  Wave 3: 4 Skitters, 3 Wasps :milestone, 60, 0s
```

The HUD shows "(43 / 90 s, 5 drones)" and, while a station is off, "Possess each pump station and
switch it on (1)"; the waypoint is the hold's area.

![The alien possesses the first station and throws its lever, then the second (native, test.pumps)](../assets/img/fate-52/pumps-switch.gif)

![Both stations running mid-hold, with Skitters and Wasps closing in (native, test.pumps)](../assets/img/fate-52/pumps-hold.jpg)

## The wave hook

```mermaid
flowchart LR
  hold["Hold objective: clock, due waves"] -->|"WaveRequest: hold, wave, enemies, centre, radius, tick, seed"| hook["WaveHook (a WaveSpawner)"]
  hook -->|"NoSpawner"| none["nothing"]
  hook -->|"HollowSpawner"| drones["ai::spawn_drone on the ring"]
  drones --> state["HoldState: alive, spawned, killed"]
  state -->|"a drone is gone"| killed["counted for the HUD"]
  hold -->|"time up"| clear["WaveSpawner::clear"]
```

## Code and tests

| Piece | Where |
| --- | --- |
| The station | `pump::{PumpRules, PumpStation, spawn_in, animate_pumps}`; `possess.pump_station`; `SpawnKind::PumpStation` |
| Holds and waves | `waves::{HoldDef, WaveDef, WaveSpawner, WaveHook, HollowSpawner, HoldState}`; `mission` (`holds`, `Hold`) |
| Scene | `test.pumps` (golden `tests/golden/test_pumps`) |
| Tests | `tests/pumps.rs`: both stations switched on through possession, all three waves (16 drones), complete on time; the model matches the data |
