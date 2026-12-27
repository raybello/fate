# Enemies: the Hollow

FATE-50, spec 07a §11. The Hollow are corrupted drones, the first enemy.
They guard nests, chase vehicles and attack in mission waves. Two kinds
ship in Phase 2: the ground **Skitter** and the flying **Wasp**. Every
number comes from `data/enemies/hollow.ron` and can be tuned there.

??? warning "Differences from Plane (spec 07a §11 and FATE-50), and what is next"
    - **This is part 1: the data, the AI, the spawner and the scenarios.**
      Part 2 adds the drone models through the asset pipeline (rotors, arms
      and core as separate parts, with pivots). Part 3 fills the Mission 2
      wave hook (FATE-52) with `fate_game::ai::spawn_group`.
    - **Drone hits on vehicles do not apply damage yet.** Drones write a
      `DroneAttack` message. The vehicle worker turns it into a `HitEvent`
      with the armour mitigation once PR 90 lands. Weapons hitting drones
      also arrive with PR 90, through `HollowHits`. Until then, **rams are
      the only way a vehicle kills a drone.**
    - **Nests are not placed by world generation yet.** There is no
      `hollow_nest` ruin tag, so scenarios and missions add nests to the
      `Nests` resource.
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
shakes off the ones alongside by swerving into them. In `test.hollow.chase50`,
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
| `test.hollow.respawn` | A nest wiped out at tick 120 refills only after its respawn time (20 s in the test), and never while a camera looks at it |
| `spawns_obey_the_rules_over_10k_random_ticks` | A property test: wandering players and cameras, random deaths, 12 nests. No spawn ever lands within 60 m or in view, the cap is never passed by spawning, and no nest refills early |
| `bench.hollow24` | 24 drones chase a circling pickup: the 0.5 ms budget (see [AI architecture](../architecture/ai.md#budgets)) |
