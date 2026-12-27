# Possession

FATE-36, Plane spec 06b §16. The alien jumps from the machine it inhabits to
a nearby one. A vehicle becomes its new home for good. A machine is
controlled for a short time, after which control goes home and machines
cool down. The systems are described in
[game, Possession](../architecture/game.md#possession-fate-36).

??? warning "Differences from Plane (spec 06b §16 and FATE-36)"
    - **A tool can be climbed into quietly** (owner, FATE-125 playtest). A
      possessable with `effects: false` plays no siphon, spark or gate effects
      and no camera transition, into it or out of it. The mobile crane
      (`possess.crane`, a vehicle) is one: see [Mobile crane](crane.md).
    - **The forklift is a tool** (owner, FATE-37 playtest). A machine with
      `duration_s: 0` is controlled until the alien jumps back, and the
      forklift also has no cooldown, so it can be swapped into and out of
      freely within range. The pump and turret keep 20 s of control and a 30 s
      cooldown. Mission 1's carry assist and crate reset are described in
      [Mission and cutscene format](mission-format.md).
    - **Only static world geometry blocks the line of sight.** The ray ignores
      vehicles, cargo and the host itself, so a truck parked in between does
      not hide a target. A ray that stops within the target's radius counts as
      reaching it.
    - **Phase 1 machines are the forklift, the pump and a turret stub.** The
      pump only switches on and off (Mission 1 reads it). The turret only
      rotates, and gets its weapon in Phase 2. Each is a primitive box.
    - **The forklift is two kinematic bodies** (chassis and forks). They
      collide with cargo and the world but not with vehicles, so the forks can
      reach into a bed without shoving the truck.
    - **Machine verbs use two new buttons.** `BUTTON_VERB_A` and
      `BUTTON_VERB_B` (Weapon 1 and Weapon 2 in the client) mean lift / lower,
      pump on / off or turn left / right. Drive uses throttle and steer. The
      crane adds `BUTTON_VERB_C` and `BUTTON_VERB_D` (keys 3 and 4) to slew.
    - **The highlight outline is left to the renderer.** The game publishes
      the target in `Possession::target`. The HUD's Possess prompt names it
      and shows the cooldown.
    - **The camera follows the new host,** using the chase camera's own
      smoothing. `camera_transition_s` (0.6 s) is in the data for a future
      dedicated blend.
    - **The VFX are three new `VfxKind`s:** `PossessSiphon` (looping while
      charging), `PossessSpark` (the jump) and `PossessGate` (arrival). The
      render worker maps them to effects in `data/vfx_events.ron`.
    - **Leaving a machine early starts its cooldown too.** This happens when
      the alien possesses a vehicle (usually home) before the 20 s run out.
    - **Possession is opt-in per scene** (`possess::install`), like the stats
      system, so existing scenarios and golden replays are unchanged.

## Rules and possessables

Generated from `data/possession.ron` and `data/possessables/*.ron`:

--8<-- "reference/generated/possession.md"

## Targeting

Every tick, each possessable within range of the host whose centre the host
can see gets a score. The lowest score wins:

$$
\text{score} = \frac{d}{r_\text{max}} + w \cdot \frac{\theta}{\pi}
$$

where $d$ is the horizontal distance, $r_\text{max} = 15$ m, $\theta$ is
the angle off the host's forward axis and $w = 1$.

**Worked example.** In `test.possess` the player's pickup faces $-z$ at the
origin, and the abandoned pickup stands at $(5, 0, -8)$. That gives
$d = \sqrt{5^2 + 8^2} = 9.43$ m and
$\theta = \arctan(5/8) = 32.0^\circ = 0.559$ rad, so

$$
\text{score} = \frac{9.43}{15} + \frac{0.559}{\pi} = 0.629 + 0.178 = 0.807
$$

A machine dead ahead at the same distance would score 0.629 and win. One
straight behind at 6 m would score $0.4 + 1 = 1.4$. Targeting 20
candidates takes 0.0008 ms in release (budget 0.1 ms).

## States

```mermaid
stateDiagram-v2
  [*] --> InVehicle
  InVehicle --> Charging: Possess held, target in range
  Charging --> InVehicle: released / target lost (Stop siphon)
  Charging --> InVehicle: 1 s on a vehicle → new home, old one Parked (Spark, Gate)
  Charging --> InMachine: 1 s on a machine, not cooling down (Spark, Gate)
  Charging --> InVehicle: 1 s on a machine while cooling down → Refused
  InMachine --> InVehicle: 20 s up → Released, cooldown 30 s
  InMachine --> Charging: Possess held on a vehicle
  note right of InMachine
    home vehicle Parked
    verbs drive the machine
  end note
```

`PossessionEvent::Possessed`, `Released` and `Refused` go to mission scripts
in `PossessionEvents`. A parked vehicle (`Parked`) has its controller held
at full brake with the handbrake on, every tick. The driver input
(`DriverInput`), the scavenging `Player` and the terrain focus all move to
the new home.

## Acceptance

| Test | Result |
| --- | --- |
| Possess an abandoned pickup, drive it 50 m | The jump lands 1 s after Possess is first held (tick 89); the new pickup drives 227 m; the old one moves 0.000 m |
| The forklift lifts a crate onto the bed | The crate rests on the bed floor, 2.49 m behind the axle midpoint, inside the tailgate, at 1.16 m |
| The cooldown is enforced | Back home at tick 759, refused at 959, allowed again at 2,659 (759 + 30 s) |
| A machine possession times out | Released at tick 1,289 (89 + 20 s) |

![test.possess.forklift: the forklift lifts the crate over the tailgate and sets it on the bed](../assets/img/fate-36-forklift.gif)

![test.possess: the camera follows the possessed pickup as it drives off](../assets/img/fate-36-possessed-pickup.jpg)
