# LOD tiers in single player

Spec [Phase 1 §20](phase1.md#20-lod-tiers-in-single-player): the player's vehicle runs the full
simulation; other vehicles drop to cheaper tiers with distance, and come back without losing their
pose, their velocities or their part health. The code is `crates/game/src/lod.rs`, the numbers are in
`data/lod.ron`, and a scene opts in with `fate_game::lod::install`. Mission 1 has it on.

!!! info "Differences from Plane (spec Phase 1 §20)"
    - **Opt-in per scene**, like the damage model. Mission 1 has it on; its only other vehicle, the
      crane, spawns 32 m from the player and is pinned at tier 1, so its golden did not change.
    - **The reference point is the player's host body**: the vehicle it drives, or the machine it
      possesses (the crane, a pump). There is no on-foot body in the game yet. The player's own
      vehicle stays at tier 1 or better while the player is within 150 m of it.
    - **Tier 2 has no wheel bodies.** Its drivetrain runs on virtual wheels (the speed each would
      roll at, or held by the brakes), so the gear, clutch and engine braking stay its own and carry
      on when it comes back. Phase 1 has no AI drivers, so far vehicles are parked or coasting.
    - **Pins.** A vehicle that tows or is towed, carries cargo, or is the crane stays at tier 1:
      their joints and welded items hang off its part bodies.
    - **Part damage pauses below tier 1.** Health is kept but does not change at tiers 2 and 3. A
      tier 2 chassis still collides through its frame.
    - **Hysteresis and a dwell**, not in the spec: a vehicle on a boundary does not switch back and
      forth, and a vehicle settles on its suspension at tier 1 before it may move down.

## The tiers

| Tier | Who | Simulated | Kept aside |
| --- | --- | --- | --- |
| 0 | A vehicle a player is in | Everything | — |
| 1 | Within 150 m | Everything, exactly as tier 0 (the same state hashes) | — |
| 2 | 150–600 m | One chassis body carrying the whole vehicle on ray-spring corners, with the tyre model's forces, the drivetrain on virtual wheels, and drag | The other part bodies are disabled and follow the frame; their joints are taken out |
| 3 | Beyond 600 m | Nothing: the pose only | Every body disabled; the frame's velocities kept |

--8<-- "reference/generated/lod-rules.md"

--8<-- "reference/generated/lod-chart.md"

```mermaid
stateDiagram-v2
    direction LR
    T1: Tier 1 (full)
    T2: Tier 2 (chassis)
    T3: Tier 3 (pose)
    T1 --> T2: beyond 160 m, after the 1 s dwell
    T2 --> T1: inside 140 m, at once
    T2 --> T3: beyond 610 m, after the dwell
    T3 --> T2: inside 590 m, once ground is under it
```

A teleport crosses both boundaries in one tick, one tier at a time. The tiers are decided at the start
of each tick from simulation state only, in vehicle order, so they are deterministic.

## Switching

Nothing is despawned. Part entities, `PartHealth`, dents and fitted parts stay, and every part body
keeps its handle: a disabled body still answers `body_state`, so nothing that holds a part's body needs
to know about tiers.

- **1 → 2.** `LodRest` keeps each attached part's pose relative to the frame and each wheel's spin.
  Then every alive joint is taken out of the physics world (its `JointDesc` is kept in the assembly),
  the other part bodies are disabled, and the frame takes the attached mass with the whole vehicle's
  centre of mass. Each tyre's load and low-speed bristle carry over to its corner.
- **2 → 1.** Each part goes back to the frame times its kept pose, moving with the frame
  ($v = v_{com} + \omega \times (p - p_{com})$, wheels spinning as they rolled), is enabled, and its
  joints are added again. The frame's own mass and centre of mass come back. A part that broke off
  meanwhile stays debris.
- **2 → 3** keeps the frame's velocities and disables it. **3 → 2** enables it with them.

The parts come back 0.04 mm off their joints (the round-trip test), and the step after a switch
costs about 0.3 ms more than the one after it.

## The tier 2 chassis

Each corner is a ray spring (FATE-113's, from a point on the chassis) starting `ray_lift_m` above the
wheel centre, along the vehicle's down. Its stiffness is the corner spring in series with the tyre's
own, and its free length puts the chassis where it rode at the switch:

$$
k = \frac{k_s\,k_t}{k_s + k_t}, \qquad L = h_0 + \frac{F_z}{k}, \qquad F = k\,(L - h) + d\,\dot{c}
$$

with $k_s$ the corner spring, $k_t$ the tyre's vertical stiffness, $h_0$ the distance from the ray start
to the ground at the switch, $F_z$ the tyre's load then, $h$ the distance now and $d$ the corner
damper.

Worked example, the art pickup's front corner parked on flat ground: $k_s = 28{,}000$ N/m and
$k_t = 250{,}000$ N/m give $k = 25{,}180$ N/m. With $F_z = 4{,}580$ N and
$h_0 = 0.3 + 0.375 = 0.675$ m (lift plus the all-terrain tyre's radius), $L = 0.675 + 0.182 = 0.857$ m:
the spring is 182 mm compressed and pushes 4,580 N, the load the full vehicle had.

At each corner's contact the tyre model acts on a virtual wheel. A free wheel rolls with the ground
(no longitudinal slip); a braked one is locked. The brush model gives the forces, with the model's
dead-beat limits, and below `static_speed_mps` they blend into the model's bristle. The bristle is a
spring on the integrated slip, $k_b = 0.15\,m_c / \Delta t^2$, plus a damper, within $\mu F_z$:

- **Hold on a slope.** The pickup parked on its handbrake on 15° needs
  $m g \sin 15° = 1503 \times 9.81 \times 0.259 = 3{,}816$ N from its two rear corners: 1,908 N each.
  With $m_c = 376$ kg, $k_b = 0.15 \times 376 \times 60^2 = 202{,}900$ N/m, so each bristle holds 9.4 mm
  of slip, well within $\mu F_z \approx 1.02 \times 2{,}930 = 2{,}990$ N.
- **Motion over the tick.** The tyre forces act for a whole tick while the corner springs act every
  substep, so the chassis velocity at the end of the step is not the tick's. The chassis motion
  comes from its change in pose since the last tick instead. Reading the end-of-step velocity made a
  parked chassis creep 0.2 m in 10 s.

The drivetrain steps as at tier 1, on the speed each wheel would roll at (or 0 for a braked one). Each
wheel's torque becomes a force at its corner, within the grip, so the automatic's gear choice, the
clutch and the engine braking are the drivetrain's own (FATE-37 finding 10 changed coasting, and tier 2
followed without a change). Drag acts on the centreline (FATE-104). The drive force and drag are
scaled by $m / (m + \sum J_w / r^2)$, because the full vehicle also spins its wheels up and down.

## Hash impact

Tier 1 is the full simulation: a scene with tiers on and every vehicle within 150 m has the same state
hashes as with tiers off (`tier_1_is_the_full_simulation`). Once a vehicle crosses 150 m, bodies are
disabled and joints removed and re-added, so the hashes change, but deterministically.

`test_m1_autoplay` runs with tiers on and its hashes did not change. In the whole run the player's
pickup and the crane are the only vehicles. The crane spawns 32 m from the pickup when the road beat
ends and is never farther. The only switches are tier 0 ↔ 1 as the player possesses the crane and
comes back, which changes no physics.

## Cost

`cargo run --release -p fate-game --example lod_bench`: the `bench.fleet30` fleet parked from 100 to
800 m from the player's pickup, 600 ticks after a 3 s settle (M1 Pro).

| | p50 step | p99 step |
| --- | --- | --- |
| Tiers off | 6.60 ms | 7.28 ms |
| Tiers on (1 vehicle at tier 0, 3 at 1, 19 at 2, 8 at 3) | 1.10 ms | 1.21 ms |

| One vehicle's switch | Mean | Max |
| --- | --- | --- |
| 1 → 2 (in `decide_tiers`) | 0.016 ms | 0.049 ms |
| 2 → 1 (in `decide_tiers`) | 0.013 ms | 0.019 ms |
| The step after a 1 → 2 | 2.99 ms | 3.69 ms |
| The step after a 2 → 1 | 3.14 ms | 3.73 ms |
| The step after that | 2.70 ms | 3.44 ms |

One early run had a single 19 ms step after a 1 → 2 switch, the first run after a fresh build. It
did not come back in 180 more switches each way (three runs of 60). The worst step after a 1 → 2
was 3.53 ms, after a 2 → 1 3.61 ms, and the worst plain step 3.22 ms. Switching already disables
bodies rather than removing them, so there is no broadphase rebuild to spread over ticks.

## Multiplayer later

The tier of a vehicle depends on one distance: to the nearest player (FATE-157). In a scene
without possession, every vehicle with a driver is a player's, so each of those is tier 0 and the
rest take the minimum over all of them. With possession there is still one player, its host body;
possession per player comes with the rest of FATE-157. The data has no single-player assumption to undo:

- `LodState` is per vehicle;
- `LodRest` is relative to the frame;
- `next_tier` takes a distance.

Clients only see disabled bodies and the tier in `VehicleEntry::lod_tier`.

## Tests

`cargo test --release -p fate-game --test lod_tiers`:

| Test | Checks |
| --- | --- |
| `tier_1_is_the_full_simulation` | Tiers on and off give identical hashes for 1,200 ticks with every vehicle within 150 m |
| `down_the_tiers_and_back_keeps_pose_velocity_and_health` | A damaged pickup with a wheel off goes 1 → 2 → 3 → 2 → 1. Each switch keeps the frame's pose and velocities, tier 3 does not move, the parts come back on their joints, and health, the lost wheel and the attached count are unchanged |
| `a_vehicle_on_a_boundary_does_not_switch` | Held at 150 ± 5 m for 600 ticks, it switches at most once |
| `a_tier_2_chassis_holds_on_its_handbrake_and_coasts_like_the_full_vehicle` | Coasting from 13.6 m/s for 5 s within 0.5 m of the full vehicle (67.21 m against 66.97 m), and parked on its handbrake on 15° within 1 cm of it over 10 s (both under 0.5 mm) |
| `a_tier_2_chassis_parked_without_brakes_stays_put` | Within 1 cm of the full vehicle over 10 s |
| `the_nearest_of_several_players_sets_the_tier` | With two players, a parked pickup stays at tier 1 while either is near, and both players' vehicles stay at tier 0; runs in debug, on every PR |
| `a_possessed_machine_is_the_reference_and_home_stays_near` | Distances from a possessed machine set the tiers; the home vehicle comes back to tier 1 within 150 m of the player |
