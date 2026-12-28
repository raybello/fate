# Mission and cutscene format

FATE-37, Plane spec 06b §17. A story mission is a data file of **beats**;
an in-engine cutscene is a **camera and timeline file**. The runner
(`fate_game::mission`) and the cutscene player (`fate_game::cutscene`) live in
the fixed step, so a mission replays exactly and its golden replay
(`test.m1.autoplay`) guards it. Mission 1 as built is described in
[Mission 1, "First Host"](../design/mission-1.md).

??? warning "Differences from Plane (FATE-37 and spec 06b §17)"
    - **Beat order.** It follows 06b §17: drive, scavenge, fit tyres, reach the
      site, the seed cutscene, then the Possession tutorial. A short
      **Deliver** leg at the site (crate to the camp pad) follows the crane,
      so the cargo physics (FATE-32) still matters (agreed with Tiny).
    - **Two extra objective types.** `Craft(recipe)` crafts with the field
      toolkit, and `Load(tag)` gets a tagged crate into the bed. The tyres come
      from a craft, not a drop: the brief says *collect enough material for a
      first set of tyres, craft them and fit them*. The starting pickup has
      worn Common street tyres (45 % health).
    - **Three extra event types.** `FieldToolkit(on)` allows part swaps away
      from a workbench. `Audio(cue)` is a hook for FATE-39 (audio). `Spawn` also
      places a parked vehicle (the crane), the forklift, a crate (optionally on
      the forklift's forks) and the camp workbench.
    - **Positions are areas,** named circles placed off anchors from world
      generation (spawn, gas station, ford, settlement) in the road frame. The
      layout then follows the road for any seed.
    - **Mission actions use Interact.** Holding E crafts or fits when the
      mission offers it; otherwise Interact scavenges as before. Holding E also
      skips a cutscene (0.6 s).
    - **Possession is gated.** It works from the Possession beat on, and the
      `possession` unlock keeps it on afterwards.
    - **Wreck and stuck rules.** The player respawns at the last checkpoint,
      with the parts they had fitted, in any of these cases:
        - a wheel comes off;
        - the vehicle lies on its roof or side for 4 s;
        - damage wrecks it (FATE-31, after damage's respawn delay);
        - the throttle is held for 8 s without moving (playtest QA).
      `WreckRespawn` is inserted too, with its camp kept on the current
      checkpoint, as a fallback.
    - **The cutscene's headlights flicker is a cue only.** There is no
      headlight rendering yet. `m1.pickup.headlights` plays the sound, and the
      SparkWake effect lights the cab.
    - **Effects.** `SparkImpact` is astral-convergence plus the impact
      flash, `SparkWake` is astral-convergence, and `GroundFog` is ground-fog.
      The fog is placed in the world at the spawn, not attached, so it stays
      in the town after the intro.
    - **The crane replaces the forklift in Mission 1** (owner, FATE-125). The
      crane is a vehicle the alien climbs into, so `Possess` also takes a spawn
      tag, and while the alien drives the crane the mission's truck is still
      the player's vehicle: `ReachArea`, `Load` and `Deliver` check the truck,
      and the wreck and stuck rules skip the crane. See
      [Mobile crane](crane.md).
    - **The forklift is a tool** (owner, playtest QA). It has no control
      limit and no cooldown, unlike FATE-36's 20 s and 30 s. A crate resting
      on its forks moves with them, and holding E in the forklift puts a
      fallen crate back on the forks (a mission action, `reload`). Mission 1
      no longer uses it.
    - **The HUD waypoint goes round buildings** (playtest finding 15). It
      points at a spot beside the first prefab between the truck and the
      target, like the autopilot does, so the road checkpoint no longer points
      through the gas station.
    - **Each scene saves to its own slot** (playtest finding 16). Missions keep
      `slot0`; other scenes with an inventory use `scene.<id>`, so a test scene
      no longer overwrites or loads the mission's save.
    - **Menus pause the scene in play mode**, so the intro waits behind the
      title menu.
    - **`cutscene-preview` scrubs the camera and subtitles over a frozen
      scene.** Effects fire only when the scene plays, in the mission itself.
    - **Completion time.** The autopilot finishes in 3 min 26 s. A person
      exploring, scavenging more and driving at their own pace takes longer;
      the 15–20 minute target is for the owner's playtest to judge.

## Files

| File | What |
| --- | --- |
| `data/missions/<id>.ron` | A mission: rules, start vehicle, areas, beats |
| `data/cutscenes/<id>.ron` | A cutscene timeline: camera keys, event keys, subtitles |

Both are compiled into the binary (`mission::MISSION_FILES`,
`cutscene::CUTSCENE_FILES`); a test checks the lists against the
directories. `MissionDef::parse` rejects a file that names an unknown area,
tag, recipe, possessable, prefab, vehicle or cutscene. The tables on the
Mission 1 page are generated from these files by `fate-tools docs-gen`.

## Mission file

```ron
(
    version: 1,
    id: "m1_first_host",
    name: "First Host",
    wreck_mode: Free,
    rules: (action_hold_s: 0.8, skip_hold_s: 0.6, flip_respawn_s: 4.0, flip_up_y: 0.3,
            load_settle_s: 0.75, load_rest_mps: 0.25, deliver_max_mps: 1.5, area_height_m: 12.0),
    start: (vehicle: "vehicle.pickup_4x4_art", tires: "tire.street", tire_health: 0.45, area: "spawn"),
    areas: [
        (id: "gas_station", anchor: GasStation, offset: (0.0, 0.0), radius_m: 16.0, facing: Toward("ford")),
        // ...
    ],
    beats: [
        (
            id: "wake", title: "Wake up", trigger: Previous,
            events: [Checkpoint("spawn"), Waypoint(Some("gas_station"))],
            objectives: [(kind: DriveDistance(50.0), text: "Drive 50 m", hint: Some("W / S: throttle and brake"))],
            done: [Audio("m1.objective.done")],
        ),
        // ...
    ],
)
```

### Wrecks

`wreck_mode` (FATE-46; `Free` when absent) is what a damage wreck costs in
the mission. `Free` rebuilds the vehicle from its loadout at the last
checkpoint, as before. `Permanent` leaves it wrecked in the garage and gives
the scrap loaner at the last checkpoint once the spark the alien escapes as
has ended (the owner's rule). Mission 1 is `Free`;
missions from 2 on are `Permanent`. A flip, a lost wheel or getting stuck
always rebuilds the vehicle for free. See [Wrecks](../design/wrecks.md).

### Beats

A beat starts when its **trigger** fires (`Start` for the first beat,
`Previous` once the previous beat ends, or `EnterArea(area)` once it has
ended and the player is in the area). It then fires its `events`, waits for
any cutscene they started, and works through its `objectives` **in order**.
When the last one is met it fires `done` and the next beat may start.
Several beats may pass on one tick.

### Objectives

| Kind | Met when |
| --- | --- |
| `ReachArea(area)` | the player's truck (not a machine or the crane) is inside the area |
| `DriveDistance(m)` | the vehicle has moved `m` metres horizontally since the objective started (jumps over 2 m in a tick, from an origin shift or a respawn, do not count) |
| `Scavenge(n)` | `n` scavenges have finished since the objective started |
| `Craft(recipe)` | the recipe's output is in the inventory (or already fitted on all four wheels); while materials are short the HUD says what is missing and points at the nearest node that drops it |
| `EquipPart(part, n)` | `n` of the part are mounted on the player's vehicle |
| `Possess(id)` | the alien inhabits a machine of that possessable kind, or the vehicle spawned with that tag (the crane) |
| `Load(tag)` | the tagged loose crate has rested inside the bed's cargo volume for `load_settle_s`, moving slower than `load_rest_mps` relative to the bed; it then becomes a cargo item at the same pose (FATE-32) |
| `Deliver(tag, area)` | the tagged item is in the bed's manifest, the player drives their own truck, and it is in the area at most `deliver_max_mps`; an item lifted back out of the bed by the crane loads again once it rests in the bed (the `Load` rule) |

Each objective has the HUD's `text` and an optional contextual `hint`.

### Events

| Event | Does |
| --- | --- |
| `Cutscene(id)` | plays `data/cutscenes/<id>.ron`; the beat waits |
| `Spawn((what, at, tag))` | spawns a `Prefab(id)`, a parked, possessable `Vehicle(id)`, the `Forklift`, a `Crate((item, on_forks))` or the `Workbench` at an area's centre, on the voxel surface, facing its way |
| `Subtitle((text, secs))` | shows a line |
| `Waypoint(Some(area))` / `Waypoint(None)` | points the HUD waypoint, or clears it (objectives that name an area point at it themselves) |
| `Unlock(flag)` | sets a profile flag (`camp`, `workbench`, `possession`, `m1_complete`) |
| `Checkpoint(area)` | the mission resumes here, and a wreck respawns the player here; the client saves at once |
| `FieldToolkit(on)` | part swaps away from a workbench on or off |
| `Audio(cue)` | an `AudioCue` message (a named cue for FATE-39 to map); `*.music.*` cues also send FATE-39's generic `AudioEvent` stinger |

### Areas

An area is a circle of `radius_m`, reaching `area_height_m` up and down. Its
centre is an **anchor** that world generation places (`Spawn`,
`GasStation`, `Ford`, `Settlement`) plus an `offset` (right, along) in the
**road frame**: along points down the settlement road from town to site.
`facing` is a road-frame direction or `Toward(area)`; spawns and respawns
face it.

### Mission actions and input

`mission_input` runs before possession and the driver input:

- During a cutscene, the player's input becomes full brake and handbrake
  (the truck waits), and Interact held for `skip_hold_s`, after a release,
  skips the scene.
- Possess is stripped until a beat with a `Possess` objective has started,
  or `possession` is unlocked.
- While the current objective offers an action, Interact belongs to the
  mission. `craft` is offered when the materials are there and nothing is
  queued. `fit` is offered when four parts are in the inventory. Both need
  the vehicle stopped (under 1 m/s) and the player in it. Holding Interact
  for `action_hold_s` runs the action in `mission_post`.

## Cutscene file

```ron
(
    version: 1,
    id: "m1_intro",
    duration_s: 25.0,
    anchor: "spawn",
    cameras: [
        (t: 9.0,  pos: (-16.0, 6.0, -12.0), look_at: (0.0, 1.0, 0.0), fov_deg: 52.0),
        // ...
    ],
    events: [
        (t: 9.0,  cue: Vfx((kind: "SparkImpact", at: (0.0, 0.4, 0.0), intensity: 0.5, attach: World))),
        (t: 14.0, cue: Headlights(true)),
        (t: 14.0, cue: Audio("m1.pickup.headlights")),
        (t: 24.5, cue: StopVfx(Host)),
    ],
    subtitles: [(t: 1.5, until: 5.5, text: "A spark falls on a dead world.")],
)
```

Positions are metres in the frame of the `anchor` area: +z the way it
faces, +x to its right, +y up from the ground there. Keys are in time order;
camera keys at least two, at distinct times. Effect `kind`s are `VfxKind`
names; `attach` is `World` (no attachment), `Host` (the player's frame part)
or `Tag(t)` (a mission spawn).

The mission plays a timeline from the tick after the event, and its event
keys fire on the first tick whose end is past their time. The client samples
the camera at the interpolated time, `(tick − start + α) / 60`, so the
camera moves smoothly between ticks.

### Camera spline

Between keys $i$ and $i+1$, with $u = (t - t_i)/(t_{i+1} - t_i)$, the
position and the look-at point follow a uniform Catmull-Rom spline through
the neighbouring keys. At the ends the end key is repeated.

$$
\mathbf{p}(u) = \tfrac12\Big(2\mathbf{p}_i + (\mathbf{p}_{i+1}-\mathbf{p}_{i-1})\,u
+ (2\mathbf{p}_{i-1} - 5\mathbf{p}_i + 4\mathbf{p}_{i+1} - \mathbf{p}_{i+2})\,u^2
+ (3\mathbf{p}_i - \mathbf{p}_{i-1} - 3\mathbf{p}_{i+1} + \mathbf{p}_{i+2})\,u^3\Big)
$$

The field of view is linear: $\text{fov} = \text{fov}_i + (\text{fov}_{i+1} - \text{fov}_i)\,u$.

**Worked example.** In `m1_intro` at $t = 10.5$ s the camera is between the
keys at 9 s and 12 s, so $u = 0.5$. The four keys are
$\mathbf{p}_{i-1} = (-26, 13, -18)$ (6.5 s),
$\mathbf{p}_i = (-16, 6, -12)$, $\mathbf{p}_{i+1} = (-7.5, 2.6, -6)$ and
$\mathbf{p}_{i+2} = (-4, 1.6, 5.5)$ (15 s). For $y$:

$$
\tfrac12\big(12 + (2.6-13)(0.5) + (26 - 30 + 10.4 - 1.6)(0.25) + (18 - 13 - 7.8 + 1.6)(0.125)\big) = 3.93
$$

so the camera is at $(-11.34, 3.93, -9.34)$ m with a $49^\circ$ field of view,
easing down towards the pickup. The spline passes through every key, which a
unit test checks.

The intro's camera, sampled every 0.25 s from the data:

--8<-- "reference/generated/cutscene-m1_intro-chart.md"

## Runtime

```mermaid
sequenceDiagram
  participant I as runner / client input
  participant MI as mission_input
  participant P as possession, driver input, physics
  participant S as scavenge, craft
  participant MP as mission_post
  participant C as client
  I->>MI: CurrentInputs[0]
  MI->>MI: cutscene hold and skip,<br/>Possession gate,<br/>Interact → action hold
  MI->>P: filtered input
  P->>S: step
  S->>MP: ScavengeStats, CraftQueue
  MP->>MP: cutscene keys (VfxEvent, AudioCue),<br/>action, wreck check,<br/>objectives → beats → events
  MP-->>C: MissionRun, MissionEvents
  C->>C: mission::hud, cutscene_shot,<br/>letterbox, subtitles, save on checkpoint
```

`MissionRun` holds the state: the beat and objective, counters, unlocks,
the checkpoint, tags of spawned things, the playing cutscene and the action
hold. `MissionEvents` (cleared each tick unless `keep`) carries beat,
objective, cutscene, unlock, checkpoint, action, respawn and completion
events. The client reads `mission::hud` (objective line, hint, waypoint,
action progress, subtitle, letterbox, skip) and `mission::cutscene_shot` (the
camera).

## Saves

`SaveFile` (version 1) gains two fields. Files without them still load:

```ron
(
    version: 1,
    inventory: (materials: {"mat.rubber": 3000}, items: [...]),
    unlocks: ["camp", "m1_complete", "possession", "workbench"],
    missions: {
        "m1_first_host": (
            checkpoint_beat: 7,
            checkpoint_area: "site",
            loadout: [("ANCHOR_wheel_fl", "tire.all_terrain"), ...],
            complete: false,
        ),
    },
)
```

`mission::save_file` writes the inventory, the flags and the last checkpoint
with the vehicle's parts. `mission::resume` does five things:

1. restores the inventory;
2. replays the state events of the beats before the checkpoint (spawns, the
   toolkit, unlocks; not cutscenes, subtitles or audio);
3. rebuilds the vehicle in the checkpoint area with its saved parts;
4. primes the terrain there;
5. restarts the checkpoint beat.

The clients save when a checkpoint changes, while the inventory changes (at
most once a second), and on exit.

A craft that is still running when the game quits is lost, with its
materials. The craft takes 8 s, and the next checkpoint follows the fit.

## Tools

| Command | Does |
| --- | --- |
| `fate-sim-run --scenario test.m1.autoplay` | plays Mission 1 headless with the autopilot (12,000 ticks) |
| `fate-client-native --scene m1.first_host --play` | plays Mission 1 |
| `fate-tools cutscene-preview <id> [--at <s>] [--screenshot <png>]` | opens the native client at the beat that plays the timeline and scrubs it: Left / Right ±0.5 s, Space plays and pauses, Home restarts |
| `fate-tools mission-capture [--out <dir>]` | writes the Mission 1 GIFs and stills (`docs/assets/missions/`) |
