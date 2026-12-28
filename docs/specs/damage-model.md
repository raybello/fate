# Damage model

FATE-31, Plane spec 06b §10. Every part has health. Hard contacts damage the
parts near them; a part at 0 health falls off or stops working; parts that
fall off lie as debris, then turn into salvage; and a vehicle that loses its
frame or too many vital parts is wrecked. The code is `fate_game::damage`;
every number is in `data/damage.ron`.

![The art pickup hitting a wall at 80 km/h: the hood and the left fender come off (test.pickup.crash, native client)](../assets/img/fate-31/crash.gif)

??? warning "Differences from Plane (spec 06b §10 and FATE-31)"
    - **Damage spreads to nearby parts, and an underbody hit loads the
      running gear.** Plane gives the per-contact formula only. While
      intact, only the frame and the bed touch the world (FATE-101), so
      damage has to reach the other parts by where the hit lands. It also
      tells the two acceptance cases apart. The 80 km/h wall crash is one
      34,718 N·s contact at the nose, and the 30 m drop is 40,281 N·s in two
      contacts under the floor. These are within 16 % of each other, so the
      impulse alone could not wreck one and spare the other.
    - **A landing's damage to the running gear comes from the height the
      vehicle fell from** (FATE-113), once per landing, not from the
      contacts: with tyre springs their impulses split differently with
      every centimetre of offset, and a 30 m drop could keep its tyres. The
      height, not the energy, so every class gets the same 2.5 m before
      damage.
    - **There is no bumper part.** The art pickup's bumper is part of the
      frame mesh, so the crash test checks the hood and a front fender.
    - **Material bills are per kind, in grams per kilogram of part**, in
      `data/damage.ron`. They are not `materials: [(id, grams)]` in each part
      file. That keeps sim's `PartDef` unchanged (the vehicle worker owns
      it), and 180 part files do not need hand-written bills. A per-part
      override can come later.
    - **A dead battery only sets a flag.** `PartEffects::no_ability_energy`
      is the flag, and no ability spends energy yet.
    - **Damage is opt-in per scene** (`damage::install`). It is on in
      `test.pickup.crash`, `test.pickup.drop30` and the `test.possess`
      playtest scene. Other scenes keep the FATE-23 impact rule, which stands
      down wherever damage is installed, so no existing golden replay changed.
    - **The respawn after a wreck needs a `WreckRespawn` from the scene**,
      with a `mode` (FATE-46): `Free` gives a fresh stock vehicle, and
      `Permanent` gives the scrap loaner and leaves the wreck in the garage.
      Missions set it per mission (`wreck_mode`). See [Wrecks](../design/wrecks.md).
    - **The vital parts are the engine, transmission, core chip and battery**
      (FATE-46, 07a §5), with the battery standing in for the power cell
      until FATE-97. Tyres were vital until FATE-46.
    - **Dents are data only.** `DentMap` (8 slots per panel) is the render
      hook; the vertex shader that reads it belongs to the render work.
    - **Radiator steam** comes from a `Cooling` part if the vehicle has one.
      None does yet, so the engine steams.
    - **The wreck uses the heavy impact sound**, because there is no
      explosion sound yet.

## Damage from a contact

For each contact with impulse $J$ (N·s, over one substep) on a vehicle's
collider:

$$
D = k \cdot \max(0,\ J - J_0), \qquad k = 0.02,\ J_0 = 1500\ \text{N·s}
$$

The part whose collider was hit takes $D$. Every other attached part at
distance $d$ from the contact (in vehicle space) takes

$$
D_i = D \cdot \max\!\left(0,\ 1 - \frac{d_i}{r}\right), \qquad r = 2\ \text{m}
$$

When the contact is lower than the wheel centres, the underbody (or a
tyre's rim, FATE-113) has bottomed out: a landing, when it comes at least
`landing_gap_s` (0.1 s) after the last one. The whole running gear took the
load, so once per landing every tyre, suspension part and (since FATE-46)
the frame loses a share of
its health set by the height the vehicle fell from:

$$
h = \frac{v^2}{2g}, \qquad
D_\text{land} = s\,H \max\!\left(0,\ \frac{h - h_0}{h_1 - h_0}\right), \qquad s = 1,\ h_0 = 2.5\ \text{m},\ h_1 = 20\ \text{m}
$$

with $v$ the vehicle's downward speed just before the landing's first
underbody contact and $H$ the part's full health. Counting the height, not
the energy, gives every class the same drop before damage: 2.5 m is
7.0 m/s, for a 1.5 t pickup or a 20 t semi. The contacts of one landing
split between colliders, substeps and the tyre springs differently with
every centimetre of offset, and their sum moved by a factor of two between
drops from the same height; the speed it lands at does not. A tyre's rim
contacts only mark the landing: a tyre striking a kerb takes no direct
damage and spreads none.

**Worked example: the 80 km/h wall crash.** At tick 789 the frame meets the
wall with $J = 34{,}718$ N·s at the front left, $(-0.50, 0.73, -2.26)$ m in
vehicle space. So $D = 0.02 \times 33{,}218 = 664$:

| Part | $d$ (m) | Share | Damage | Health | Result |
| --- | --- | --- | --- | --- | --- |
| Frame (hit) | n/a | 1 | 664 | 4,000 | 3,336 left |
| Hood | 0.87 | 0.565 | 375 | 300 | **falls off** |
| Left fender | 0.82 | 0.590 | 392 | 250 | **falls off** |
| Right fender | 1.56 | 0.220 | 146 | 250 | 104 left |
| Battery | 0.59 | 0.705 | 468 | 400 | destroyed: no ability energy |
| Engine | 0.95 | 0.525 | 349 | 1,500 | 1,152 left |
| Front-left tyre | 0.89 | 0.555 | 369 | 600 | 231 left |

One vital part is damaged and none is destroyed, so the pickup is not wrecked.

**Worked example: the 30 m drop.** The pickup lands on rock at 23.8 m/s
just before the first contact:

- $h = 23.8^2 / 19.62 = 28.6$ m;
- $D_\text{land} = (28.6 - 2.5) / 17.5 = 1.49$ of the health of each tyre,
  suspension part and the frame: the frame reaches 0 and the vehicle is
  wrecked (a frame wreck; FATE-46 made the frame a landing kind when tyres
  stopped being vital).

From 10 m the landing takes 0.43 of the health and the vehicle drives on
with the frame at 57 %; from 0.5 m, nothing. Any drop of 20 m or more
destroys the frame.

--8<-- "reference/generated/damage-landing-chart.md"

`a_30_m_drop_wrecks_however_it_lands_and_10_m_does_not` (`tests/damage.rs`)
sweeps the drop for the pickup and two vehicles ten times its mass (tyre
health left as a share of full health):

| Vehicle | Drop | Disturbance | Wrecked at tick | Landing (of health) | Tyres left |
| --- | --- | --- | --- | --- | --- |
| pickup | 30 m | none, ±2 cm sideways, pitch ±5°, roll ±5°, drag 1 cm off-centre, 4 N sideways | 149 (150 at pitch +5°) | 1.49 | all 0 |
| semi tractor | 30 m | none, roll +5° | 148 | 1.50 | all 0 |
| city bus | 30 m | none, roll +5° | 149 | 1.52 | all 0 |
| pickup | 10 m | none, pitch ±5°, roll ±5° | no | 0.40 to 0.41 | 0.57 to 0.82 |
| semi tractor | 10 m | none, roll +5° | no | 0.41 | 0.69 to 0.76 |
| city bus | 10 m | none, roll +5° | no | 0.40 to 0.41 | 0.73 to 0.74 |
| all three | 0.5 m | as at 10 m | no | 0 | all 1.00 |

It asserts a landing over 1.3 times the health at 30 m, and every tyre above
half its health at 10 m. `the_bump_course_at_90_km_h_does_no_damage` runs
the pickup, the ten fleet vehicles and the crane over the bump course (the
hump, the 10 cm kerb, the washboard and the potholes) at 90 km/h with the
damage model on: no part of any of them loses health.

--8<-- "reference/generated/damage-chart.md"

A direct hit has to pass $J_0 + h/k$ to destroy a part of health $h$: the
hood needs 16,500 N·s and the frame 201,500 N·s.

--8<-- "reference/generated/damage-rules.md"

## At 0 health

| Kind | At 0 health |
| --- | --- |
| Panel, utility, weapon mount on a breakable mount | The joint is removed and the part falls off as debris |
| Engine | No torque (throttle 0 into the drivetrain); fire |
| Transmission | Stuck in its current gear (manual, no shifts) |
| Tyre | Punctured: grip ×0.4 and rolling radius ×0.85 (the tyre model, FATE-25) |
| Battery | No ability energy; fire |
| Frame | The vehicle is wrecked |

**Wrecked** means the frame is at 0, or three vital parts (engine,
transmission, core chip, battery) are destroyed. The vehicle gets a
`Wrecked` component, a `VehicleWrecked` message and a `WreckEvent` with what
each mounted part lost (0 to 1000). It can't be driven, and its husk leaves
the world after 120 s. The alien escapes as a spark; once the spark ends, a
scene with a `WreckRespawn` gives the
player their next vehicle: the scrap loaner where wrecks are permanent, a
fresh stock one where they are free. See [Wrecks](../design/wrecks.md).

## Debris and salvage

A part that falls off is debris for 20 s, then its body is removed and it
becomes salvage pickups, through the same `scavenge::Pickup` path as
scavenged loot. The salvage is 30 % of its material bill:
$g = 0.3 \cdot m \cdot b$, with $m$ in kg and $b$ in grams per kg.

**Worked example.** The 25 kg hood has the panel bill of 850 g steel, 100 g
glass and 50 g polymer per kg. It leaves
$0.3 \times 25 \times 850 = 6{,}375$ g of scrap steel, 750 g of glass and
375 g of polymer.

## Events and effects

```mermaid
flowchart LR
  c["Physics contacts<br/>(frame and bed, J > 1,500)"] --> a["apply_damage"]
  a -->|PartDamaged| hud["HUD silhouette"]
  a -->|"VfxEvent Sparks"| fx["client effects"]
  a -->|"0 health"| e["part_effects<br/>engine, gearbox, tyre, battery"]
  a -->|"0 health, breakable"| d["detach → debris"]
  e -->|"EngineSmoke, RadiatorSteam, Fire"| fx
  d --> g["age_debris"]
  g -->|"PartBroken, VfxEvent PartBreak"| fx
  g -->|"after 20 s"| s["salvage pickups"]
  e --> w["check_wrecks"]
  w -->|"VehicleWrecked, Explosion, Wreck"| fx
  w -->|WreckEvent| gar["garage: Wrecked, part damage"]
  w --> r["spark; next vehicle when it ends<br/>(loaner if permanent)"]
  w --> h["husk despawns after 120 s"]
```

| What | Message | Effect (`VfxKind`) | Sound |
| --- | --- | --- | --- |
| A damaging contact | `PartDamaged` per part | `Sparks` at the contact, intensity $(J - 1500)/10000$ | the contact's impact sound (FATE-39) |
| A part falls off | `PartBroken { detached: true }` | `PartBreak` at the part | `PartBreak` |
| A part stops working | `PartBroken { detached: false }` | engine or battery: `Fire`, attached | `PartBreak` |
| Engine below 60 % (no cooling part) | | `RadiatorSteam`, attached | |
| Engine below 30 % | | `EngineSmoke`, attached, intensity = the damage share | |
| Wrecked | `VehicleWrecked` | `Explosion` and `Wreck` (attached to the frame) | heavy impact |

Looping effects end with a `Stop` when the part is repaired, or when its
entity goes. The messages are written in `FixedPostUpdate` and never read in
the fixed step, so they stay out of the state hash.

## Per-part health

--8<-- "reference/generated/part-health.md"

## Budgets

| Budget | Measured |
| --- | --- |
| ≤ 0.05 ms per vehicle per tick | 0.003 to 0.010 ms over runs: 30 art pickups with a hard frame contact each, every tick (release, M1 Pro; a release-build test asserts the budget) |

## Tests

`cargo test -p fate-game --test damage` runs these checks:

- the 80 km/h crash breaks off the hood and a fender, the frame survives, and the events fire;
- the 30 m drop wrecks the vehicle, with four punctured tyres;
- debris lasts exactly 20 s and leaves its salvage;
- a dead engine gives no torque and a stuck gearbox holds its gear;
- the camp respawn works.

The `pickup_crash` golden replay records `test.pickup.crash` with damage on.
