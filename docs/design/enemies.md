# Enemies: the Hollow

FATE-50, spec 07a §11. The Hollow are corrupted drones, the first enemy.
They guard nests, chase vehicles and attack in mission waves. Two kinds
ship in Phase 2: the ground **Skitter** and the flying **Wasp**. Every
number comes from `data/enemies/hollow.ron` and can be tuned there.

??? warning "Differences from Plane (spec 07a §11 and FATE-50), and what is next"
    - **All three parts are in:** the data, the AI, the spawner, the
      scenarios, the models ([Models](#models)) and the Mission 2 waves
      ([Waves](#waves)). The waves come from FATE-52's hold and its
      `HollowSpawner`, under the nest spawn rules.
    - **The corrupted-glow material is not in yet.** The models carry
      TRELLIS's own textures, with the sickly green eye and dome; a shared
      glow material and the audio come with the render and audio work.
    - **The parts move only in the clients.** Rotor spin, arm bank and leg
      gait are drawn from the drone's state; the sim body never turns, so
      the golden replays do not see them.
    - **Hits work both ways (FATE-49's weapons).** A drone's attack lands on
      the vehicle part a straight line from the drone meets first, resolved
      like a round, so armour shields what is behind it, and the armour's
      mitigation applies. Rounds hit drones through their `Hitbox`, and a gun
      kill is credited to the shooter for the solo claim. Chip resistance
      (Integrity) on the target comes with FATE-51 part 2.
    - **Nests are not placed by world generation.** There is no
      `hollow_nest` ruin tag: scenarios and missions add nests to the
      `Nests` resource, and in an open world a seeded pass places nests,
      patrols and hot zones by biome and distance, behind a flag
      ([World enemy areas](world-areas.md), FATE-128).
    - **Noise has a hook but no source.** Gunfire and the Straight Pipe perk
      will write to `HollowNoise` once the weapons and the perk land.
    - **Drone colliders are sensors.** A drone never pushes a vehicle and
      costs the solver nothing. Contact comes from a ray toward the
      vehicle's frame, which finds its hull.
    - **Additions to Plane:** one drone that spots a target wakes its whole
      nest. Wasps hold off at 60 % of their beam range. A quiet nest with no
      player within 360 m goes back to sleep and later spawns whole again
      (it does not remember its survivors). The EMP disable from FATE-51 is
      in place (`DroneHit::disable_ticks`). The EMP on vehicles is an
      `EngineStall` component that zeroes the throttle.
    - **The nav grid builds on the sim thread, not a worker.** One tile
      takes about 0.015 ms, far below the 2 ms budget, so a thread adds
      nothing yet. Terrain edits call `NavGrid::invalidate`; wiring it to
      FATE-29's edit events comes with the first nest on diggable ground.

## The two kinds

--8<-- "reference/generated/hollow-kinds.md"

A Skitter runs at 14 m/s, about 50 km/h. A vehicle driving slower than that
cannot outrun one, and a faster vehicle can. The two chase tests check this
from both sides (see [Tests](#tests)).

## Models

Both drones come from the owner's GenCraft → TRELLIS.2 → Blender pipeline
(`assets/enemies/hollow_*`, prompts and settings in each `*.prompt.md`), at
12k triangles and 1024 px textures, about 1.25 MB each.
`tools/blender/split_hollow.py` cuts the one TRELLIS mesh into its moving
parts, with each part's origin at its hinge.

| Wasp | Skitter |
| --- | --- |
| ![The Wasp: rotors spinning, arms banking](../assets/img/fate-50/hollow_wasp.gif) | ![The Skitter: six legs walking in two tripods](../assets/img/fate-50/hollow_skitter.gif) |

The **Wasp** is a core with four arms. Each arm carries a ducted rotor and
banks about its own length to lean its duct into the flight direction. The
**Skitter** is a body with six legs that walk in two tripods (l1, r2, l3
against r1, l2, r3). Each leg swings about its hip and lifts at the top of
its step, and the gait advances with the ground covered, so a standing
Skitter keeps still. The data says how each part moves:

--8<-- "reference/generated/hollow-parts.md"

A part's angle at time $t$:

$$
\theta_\text{rotor} = 2\pi\,\frac{\text{rpm}}{60}\,t, \qquad
\theta_\text{arm} = \theta_\text{max}\,\operatorname{clamp}\!\left(\frac{\mathbf v\cdot\hat{\mathbf s}}{v_\text{top}}, -1, 1\right), \qquad
\varphi_\text{leg} = 2\pi\,\frac{d}{\text{stride}} + g\,\pi ,
$$

where $\hat{\mathbf s}$ is the horizontal direction across the arm, $d$ is
the ground covered and $g$ is the leg's tripod. A leg swings by
$20° \sin\varphi$ and lifts by $15° \max(0, \cos\varphi)$, both scaled by
how close the Skitter is to 30 % of its top speed.

**Worked example.** A Wasp at full speed (22 m/s) flying straight across its
front-left arm banks that arm the full 25°. Flying at 45° to the arm, it
banks $25° \times \cos 45° = 17.7°$. A Skitter pacing a pickup at
13.4 m/s covers 2.4 m, one stride, in 0.18 s, so its legs cycle 5.6 times
a second. Below 4.2 m/s (30 % of top speed) the steps shrink in proportion.

In the game, at 16 Skitters and 8 Wasps chasing a pickup (`bench.hollow24`,
captured by `fate-client-native --hollow-capture`):

![The pack around the pickup](../assets/img/fate-50/hollow-orbit.gif)

## Behaviour

Each drone runs a small state machine, `HollowBrain`:

```mermaid
stateDiagram-v2
    [*] --> Dormant
    Dormant --> Alert: sees a vehicle within 80 m,<br/>hears gunfire within 150 m,<br/>is hit, or a nest-mate alerts
    Alert --> Chase: after the 0.5 s wind-up
    Chase --> Attack: in reach (melee) or in range with sight (beam)
    Attack --> Chase: target leaves reach
    Chase --> Flee: a Wasp below 20 % HP
    Attack --> Flee: a Wasp below 20 % HP
    Chase --> Return: target unseen for 8 s,<br/>or 120 m away
    Flee --> Return: 120 m from the target
    Return --> Alert: sees a vehicle again
    Return --> Dormant: home
```

Only vehicles driven by a player are targets. A drone looks (casts one
line-of-sight ray) every 0.1 s. Drones take turns, so 24 of them cast about
four rays a tick.

**Skitters** run straight at the intercept point when nothing is in the way.
When terrain blocks that path, they follow a flow field over the nav grid
(see [AI architecture](../architecture/ai.md)). A Skitter coming at a flank
or the rear closes in gently. Within 12 m plus the distance it needs to
match the vehicle's speed, it matches the vehicle's velocity and closes at
4 m/s at most, well under the ram threshold. In reach, it keeps pace beside
the vehicle and hits every 1.5 s. A Skitter within 45° of the vehicle's nose
does not slow down, so **a driver kills Skitters by driving at them** and
shakes off the ones alongside by swerving into them. Skitters closer than their two radii plus 2 m push apart at up to 6 m/s, so a pack spreads around its target. In `test.hollow.chase50`,
8 of the 10 meet the pickup's nose and are rammed, and 2 pace it at the side
and keep hitting.

**Wasps** fly 6 m above the ground. They hold off at 60 % of the beam
range, fire 5 shots a second while they can see the target, and steer
around each other with velocity obstacles.

### Where a drone aims

A drone running at speed $s$ toward a target at relative position
$\mathbf r$, moving at $\mathbf v$, aims at the meeting point after the
smallest $t > 0$ with

$$
\lvert \mathbf r + \mathbf v\,t \rvert = s\,t
\quad\Longleftrightarrow\quad
(\lvert\mathbf v\rvert^2 - s^2)\,t^2 + 2(\mathbf r\cdot\mathbf v)\,t + \lvert\mathbf r\rvert^2 = 0 ,
$$

capped at 3 s ahead. If there is no such $t$, the target is too fast to
catch, and the drone runs at where the target is now.

**Worked example.** A pickup 60 m away comes straight at a Skitter at
16 m/s. Then $\mathbf r\cdot\mathbf v = -960$, and the equation is
$(256 - 196)t^2 - 1920t + 3600 = 0$, so $t = 2$ s. The Skitter meets the
pickup 28 m out. An earlier version led the target by its distance divided
by the drone's speed. Against an oncoming vehicle, that aimed past the
drone, which then ran away down the road, and no ram ever landed.

## Rams

A vehicle that hits a drone at a closing speed $\Delta v$ above 30 km/h
deals

$$
D = \frac{m\,\Delta v}{400},
$$

where $m$ is the vehicle's attached mass in kg and $\Delta v$ is in m/s.
After a ram, a drone cannot be rammed again for 0.5 s.

**Worked example.** A 2,400 kg pickup at a 50 km/h closing speed
($\Delta v = 13.9$ m/s) deals $2400 \times 13.9 / 400 = 83$ damage, which
kills a Skitter (60 HP). At 30 km/h ($\Delta v = 8.33$ m/s) it deals 50,
and the Skitter survives.

--8<-- "reference/generated/hollow-ram.md"

## Spawning and nests

--8<-- "reference/generated/hollow-rules.md"

A nest is asleep until a player comes within 300 m. Then it spawns all its
drones at once, or none. It waits when the 24-drone cap has no room for the
whole nest, or when any spawn point is within 60 m of a player or inside a
camera's view cone. Clients fill `PlayerViews` with their camera; headless
runs have none. A nest draws its size, its kinds and its spawn points from
its own random stream (`seed ^ generation`, the AI stream), so each fill of
a nest is the same on every machine. When its last drone dies, the nest is
cleared. It refills 20 minutes later and wakes again by the same rules.

## Waves

Mission waves (FATE-52's holds, `crate::waves`) spawn through the same
rules as nests (FATE-50 part 3). `HollowSpawner` places each wave's drones
evenly on the hold's ring, from an angle the wave's seed picks:

- **Never close or on screen.** A ring point within 60 m of a player, or
  inside a player's camera cone, moves around the ring to the nearest allowed
  spot (up to a quarter turn each way, in 7.5° steps), then outward in 5 m
  steps. So no drone pops in on screen, and a ring smaller than 60 m around
  the player is pushed out; the mission data can set a larger ring. A player
  is wherever they drive or inhabit: their vehicle, or a possessed machine.
- **The 24-drone cap.** A wave spawns at most the room left under the cap
  near the players. The rest are held and join the next wave of the hold;
  what is still held when the hold ends is dropped.
- **Deterministic.** The ring angles come from `libm` (`cosf`, `sinf`), not
  the platform's maths library, so every platform places the same drones on
  the same bits.

## Drops

A kill by a vehicle counts once in `HollowLedger`, under the kind's loot
source (`enemy.hollow_drone`). The client sends the ledger in its next
`SoloRewardClaim` as `ItemClaim`s, and the server rolls the drop from
`data/loot/hollow_drone.ron` ([Loot tables](loot.md)), within the economy
caps. The client never rolls Hollow loot.

## Tests

| Test | What it checks |
| --- | --- |
| `test.hollow.chase50` | 10 Skitters 45 m off the road catch a pickup passing at 50 km/h: they chase and land hits |
| `test.hollow.chase90` | The same pack never lands a hit at 90 km/h, and every Skitter gives up and heads home |
| `test.hollow.nest` (golden) | A pickup drives through a nest at 60 km/h: the nest wakes, Skitters charge and are rammed, a Wasp holds off and fires. Recorded in `tests/golden/test_hollow_nest` |
| `test.hollow.gunfight` (golden) | 6 Skitters reach a parked pickup and land 4 hits (54 damage after armour, from 60); then its Heavy MG, aimed at the nearest, kills all six with 12 hits, each kill credited to the pickup |
| `test.hollow.respawn` | A nest wiped out at tick 120 refills only after its respawn time (20 s in the test), and never while a camera looks at it |
| `spawns_obey_the_rules_over_10k_random_ticks` | A property test: wandering players and cameras, random deaths, 12 nests. No spawn ever lands within 60 m or in view, the cap is never passed by spawning, and no nest refills early |
| `bench.hollow24` | 24 drones chase a circling pickup: the 0.5 ms budget (see [AI architecture](../architecture/ai.md#budgets)) |
