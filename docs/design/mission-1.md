# Mission 1, "First Host"

FATE-37, Plane spec 06b §17 and design plan 01b. The first story mission
and the Phase 1 playtest. A spark falls into the Dead Town and wakes inside
a rusted pickup. The player learns to drive, scavenges rubber, crafts and
fits a set of all-terrain tyres with the field toolkit, and drives 1.2 km
through the river ford to the settlement site. There a crystal seed waits.
The player possesses a forklift to load the camp's first crate and delivers
it. The mission unlocks the camp, the workbench and Possession.

The formats are in [Mission and cutscene format](../specs/mission-format.md).
Everything below is generated from `data/missions/m1_first_host.ron` and
`data/cutscenes/*.ron`, except the captures and the timings.

![The opening cutscene](../assets/missions/first-host-intro.gif){ width="640" }

*The opening cutscene, "Spark fall" (25 s, captured with
`fate-tools mission-capture`). The spark falls at 4.2 s (meteor-strike, scaled
down and recoloured), the impact flash lands at 9 s, and the pickup wakes at
14 s. Subtitles sit in the letterbox, and holding E skips the scene.*

![A playthrough](../assets/missions/first-host-playthrough.gif){ width="640" }

*The rest of the mission at 7.5× speed, played by the autopilot of
`test.m1.autoplay`: scavenging at the gas station, the field-toolkit craft
and fit, the dirt road and the ford, the seed, the forklift and the delivery.*

## Play it

```sh
cargo run --release -p fate-client-native -- --scene m1.first_host --play
```

In the browser, open the web client with `?scene=m1.first_host&play=1`.
The mission saves at
every checkpoint to `save/slot0.ron` (IndexedDB on the web), and starting
again resumes at the last one. Delete the file to start over. W / S drives,
A / D steers and Space is the handbrake. Hold E to scavenge, craft, fit or
skip a cutscene. Hold F to possess; 1 and 2 raise and lower the forks.

## Beats

--8<-- "reference/generated/mission-m1_first_host-diagram.md"

--8<-- "reference/generated/mission-m1_first_host-beats.md"

## Objectives

--8<-- "reference/generated/mission-m1_first_host-objectives.md"

## As played by the autopilot

`test.m1.autoplay` is the acceptance test: a closed-loop player that reads
the mission and the world after every tick and picks its next input. It
completes every beat in order with no respawns, and the run is a golden
replay (`tests/golden/test_m1_autoplay`). Seed 1, beat end times:

| Beat | Ends at | Took |
| --- | --- | --- |
| Spark fall | 25.0 s | 25.0 s (the whole cutscene) |
| Wake up | 34.0 s | 9.0 s |
| Find tyres | 50.2 s | 16.2 s (two gas-station scavenges) |
| Craft tyres | 59.0 s | 8.8 s (0.8 s hold, 8 s craft) |
| Fit tyres | 59.8 s | 0.8 s |
| The road out | 156.6 s | 96.8 s (1.2 km, the ford at 55 %) |
| The seed | 164.6 s | 8.0 s |
| Possession | 186.4 s | 21.8 s (park, possess, lift, drive, lower) |
| Deliver | 196.1 s | 9.7 s |
| First Host | 196.1 s | complete |

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "Mission 1 beat durations as played by the autopilot",
  "width": "container",
  "height": 60,
  "data": {"values": [
    {"beat": "1 Spark fall", "s": 25.0}, {"beat": "2 Wake up", "s": 9.0},
    {"beat": "3 Find tyres", "s": 16.2}, {"beat": "4 Craft", "s": 8.8},
    {"beat": "5 Fit", "s": 0.8}, {"beat": "6 The road out", "s": 96.8},
    {"beat": "7 The seed", "s": 8.0}, {"beat": "8 Possession", "s": 21.8},
    {"beat": "9 Deliver", "s": 9.7}
  ]},
  "mark": {"type": "bar", "tooltip": true},
  "encoding": {
    "x": {"field": "s", "type": "quantitative", "stack": "zero", "title": "seconds"},
    "color": {"field": "beat", "type": "nominal", "title": null, "sort": null},
    "order": {"field": "beat"}
  }
}
```

A person takes longer: they explore, read the prompts, scavenge more than
twice and line up the forklift by eye. The owner's playtest judges the
15–20 minute target in Plane.

| | |
| --- | --- |
| ![The impact flash](../assets/missions/first-host-spark-impact.png) | ![Waking](../assets/missions/first-host-wake.png) |
| *Spark fall, 9 s: the impact flash, in the letterbox* | *Wake up: the objective, the subtitle and the driving hint* |
| ![Find tyres](../assets/missions/first-host-find_tires.png) | ![Craft](../assets/missions/first-host-craft_tires.png) |
| *Find tyres: the waypoint points at the gas station* | *Craft tyres with the field toolkit* |
| ![The road out](../assets/missions/first-host-the_road.png) | ![The seed](../assets/missions/first-host-crystal_seed.png) |
| *The road out on all-terrain tyres* | *The seed cutscene* |
| ![Possession](../assets/missions/first-host-possess.png) | ![Deliver](../assets/missions/first-host-deliver.png) |
| *Possession: park in the loading bay beside the forklift* | *Back in the truck with the crate in the bed* |

## Cutscenes

Both cutscenes are in-engine: a camera spline and timed cues over the live
scene. The player's truck waits with its brakes on. Scrub one with
`fate-tools cutscene-preview m1_intro` (Left / Right step, Space plays).

### Spark fall (`m1_intro`)

--8<-- "reference/generated/cutscene-m1_intro.md"

--8<-- "reference/generated/cutscene-m1_intro-chart.md"

### The seed (`m1_seed`)

--8<-- "reference/generated/cutscene-m1_seed.md"

## Effects and audio hooks

| Moment | `VfxKind` | Effect (`data/vfx_events.ron`) |
| --- | --- | --- |
| The spark falls | `SparkFall` | meteor-strike, scaled down, recoloured cyan |
| The impact flash | `SparkImpact` | impact-frame, shockwave, energy-burst |
| The spark wakes in the pickup | `SparkWake` | astral-gate + energy-vortex, standing in for astral-convergence until it is ported |
| Dead Town fog | `GroundFog` | none yet: ground-fog is not ported |
| The crystal seed | `CrystalSeed` | energy-vortex |
| Possession | `PossessSiphon`, `PossessSpark`, `PossessGate` | FATE-36 |

Audio (FATE-39) gets an `AudioCue` message per cue, with a stable name to map to a sound. Until those sounds exist, the music cues also send FATE-39's generic `Stinger` `AudioEvent`. Mission 1
sends `m1.music.intro`, `m1.music.explore`, `m1.music.drive` and
`m1.music.complete` (not positional). It sends `m1.objective.done`. The
cutscene cues are positional: `m1.intro.wind`, `m1.spark.whistle`,
`m1.spark.impact`, `m1.pickup.headlights`, `m1.pickup.engine_start` and
`m1.seed.hum`.

## Tuning and areas

--8<-- "reference/generated/mission-m1_first_host-rules.md"

## Fail and retry

The pickup counts as wrecked when a wheel comes off, or when it lies on its
roof or side for 4 s. The player then respawns at the last checkpoint, at
full health, with the parts they had fitted. The checkpoints are:

- the spawn;
- the gas station, once for the craft and once for the road;
- the settlement site;
- the camp pad.

A crate that falls out of the bed becomes a pickup (FATE-32). Driving over
it puts it back in the bed, so the delivery can still finish.

The mission also saves at each checkpoint. Quitting and starting again
resumes at the last one, with the inventory and the fitted tyres; the
acceptance test resumes at the site and finishes the mission.
