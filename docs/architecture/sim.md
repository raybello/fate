# fate-sim

`fate-sim` owns the simulation below the game rules: the engine-agnostic
physics wrapper from spec 06a §3 (FATE-12), and vehicle assembly from part
data (FATE-22, [below](#vehicle-assembly)). Damage and the ECS glue systems
come later and build on this API.

Dependencies:
- **Internal:** `fate-core` only.
- **Always:** `glam`, `serde`, `bincode`, `libm`, `rand_pcg`, `xxhash-rust`, and for vehicle assembly `ron`, `thiserror` and `gltf` (no default features: no image decoding or file import).
- **`rapier` feature (default):** `rapier3d` 0.36 with `enhanced-determinism`.
- **`jolt` feature (off by default, FATE-14):** `joltphysics-rs` 0.3.3, which builds Jolt 5.7 from vendored C++ in cross-platform-deterministic mode and needs a C++17 compiler.

## Physics wrapper

Game code talks to physics only through the `PhysicsWorld` trait and the
plain-data descriptions in `fate_sim::types`. No engine type crosses the seam,
so the FATE-13 benchmark scene and every later system run unchanged on Rapier
today and on Jolt in FATE-14.

```mermaid
classDiagram
  direction LR
  class PhysicsWorld {
    <<trait>>
    +add_body(&BodyDesc) BodyHandle
    +add_collider(BodyHandle, &ColliderDesc) ColliderHandle
    +add_joint(&JointDesc) JointHandle
    +remove_body(BodyHandle)
    +remove_joint(JointHandle)
    +body_exists(BodyHandle) bool
    +joint_exists(JointHandle) bool
    +set_motor(JointHandle, target_vel, max_torque)
    +apply_force_at(BodyHandle, f, point)
    +apply_torque(BodyHandle, t)
    +set_spring(JointHandle, rest, stiffness, damping)
    +remove_collider(ColliderHandle)
    +set_body_mass(BodyHandle, mass)
    +set_extra_solver_iterations(BodyHandle, n)
    +body_state(BodyHandle) BodyState
    +set_body_state(BodyHandle, &BodyState)
    +step(&StepConfig, &mut Vec~PhysicsEvent~)
    +raycast(origin, dir, max, QueryFilter) Option~RayHit~
    +body_bounds(BodyHandle) Option~Vec3 pair~
    +shape_cast(&Shape, pos, rot, dir, max, QueryFilter) Option~ShapeHit~
    +snapshot() Vec~u8~
    +restore(&[u8])
    +state_hash() u64
  }
  class RapierWorld {
    feature "rapier" (default)
    -w: rapier3d PhysicsWorld
    -t: Tables (handle slots)
    -opts: RapierOptions
  }
  class JoltWorld {
    feature "jolt" (FATE-14, off by default)
    -world: jolt World (lazy)
    -log: structural ops (for restore)
    -layers: CollisionGroups per object layer
  }
  PhysicsWorld <|.. RapierWorld
  PhysicsWorld <|.. JoltWorld

  class BodyDesc {
    kind: BodyKind
    pos, rot, lin_vel, ang_vel
    mass: Option~f32~
    inertia_scale: f32
    ccd: bool
    user: u64
  }
  class ColliderDesc {
    shape: Shape
    offset, rot
    friction, restitution, density
    groups: CollisionGroups
    sensor: bool
    contact_event_impulse: Option~f32~
  }
  class JointDesc {
    a, b: BodyHandle
    anchor_a, anchor_b: Isometry
    kind: JointKind
    motor: Option~Motor~
    break_impulse: Option~f32~
    multibody: bool
  }
  class PhysicsEvent {
    <<enum>>
    JointBroken(joint, impulse)
    Contact(a, b, impulse, point)
  }
  PhysicsWorld ..> BodyDesc
  PhysicsWorld ..> ColliderDesc
  PhysicsWorld ..> JointDesc
  PhysicsWorld ..> PhysicsEvent
```

### Types

| Type | What it is |
| --- | --- |
| `BodyHandle`, `ColliderHandle`, `JointHandle` | Dense `u32` indices in insertion order, never reused |
| `BodyKind` | `Dynamic`, `Fixed` or `Kinematic` (moved by `set_body_state`) |
| `BodyDesc` | Pose, velocities, optional total mass, `inertia_scale`, CCD, a `user` tag |
| `Shape` | `Ball`, `Cuboid` (half-extents), `Capsule` and `Cylinder` (along Y), `ConvexHull`, `TriMesh`, `HeightField` (Rapier fixes its internal edges, so wheels roll smoothly across flat cells; FATE-107) |
| `ColliderDesc` | Shape, local offset, material, `CollisionGroups`, sensor flag, optional contact-event threshold |
| `CollisionGroups` | `memberships` and `filter` bit masks over `groups::{TERRAIN, VEHICLE, CARGO, DEBRIS, SENSOR, PROJECTILE}` |
| `JointDesc` | Two bodies, an anchor frame on each, a `JointKind`, an optional `Motor`, `break_impulse`, `multibody` |
| `StepConfig` | `dt` (1/60 s), `substeps` (4), `gravity` (0, −9.81, 0) |
| `BodyState` | Position, rotation, linear and angular velocity, sleeping |
| `QueryFilter`, `RayHit`, `ShapeHit` | Scene query filter and results |
| `PhysicsEvent` | `JointBroken` and `Contact` |

### Joint types

The joint axis is given in each anchor's frame. Backends rotate the anchor frames
so their own principal axis (X in Rapier) lines up with it.

| `JointKind` | Free degrees of freedom | Limits | Motor | Rapier mapping | Jolt mapping | Used for (06a §4) |
| --- | --- | --- | --- | --- | --- | --- |
| `Fixed` | none | – | – | all axes locked | `FixedConstraint` | panels, engine, battery, bed, rear hubs |
| `Revolute { axis, limits }` | rotation about `axis` | angle, rad | velocity on the hinge | `LOCKED_REVOLUTE_AXES`, `AngX` | `HingeConstraint` (no limits: ±π) | control arms, steering, wheel spin |
| `Prismatic { axis, limits }` | translation along `axis` | position, m | velocity on the slide | `LOCKED_PRISMATIC_AXES`, `LinX` | `SliderConstraint` | dampers, cranes |
| `Spring { rest, stiffness, damping }` | all six; distance is sprung | – | – | coupled linear axes, force-based position motor on `LinX` | `DistanceConstraint`, min = max = rest, soft limit (stiffness, damping) | suspension springs |
| `Spherical` | rotation | – | – | `LOCKED_SPHERICAL_AXES` | `PointConstraint` | tow hitches, ragdoll debris |
| `Distance { min, max }` | all six; distance kept in range | distance, m | – | coupled linear axes, `LinX` limits | `DistanceConstraint` | cargo straps, ropes |

Any joint can request `multibody: true` for Rapier's reduced-coordinate solver
(suspension chains). A breakable joint always uses the impulse (maximal
coordinate) solver, because only that solver reports per-joint impulses; a
multibody joint that would close a loop also falls back to an impulse joint.

### Stepping and breakable joints

`step` advances one tick of $\Delta t$ in $n$ substeps. By default (since
FATE-101) `RapierWorld` splits the 4 substeps into 2 outer pipeline steps of
$h = \Delta t / 2$ each with 2 internal solver substeps (`outer_substeps = 2`),
joint warm-starting enabled (`warmstart_joints = true`), 6 internal PGS velocity
iterations (`pgs_iterations = 6`) and 3 internal stabilization iterations
(`stabilization_iterations = 3`), checking breakable joints after each outer
step. A joint $j$ with threshold $I_{\text{break}}$ breaks when the linear
impulse its solver applied in that outer step exceeds it:

$$
\left\lVert \mathbf{I}_j^{\text{lin}} \right\rVert \;=\; \sqrt{I_x^2 + I_y^2 + I_z^2} \;>\; I_{\text{break}}
$$

The joint is then removed and `JointBroken { joint, impulse }` is emitted. A
steady load $F$ costs $F h$ per outer step. Only impacts break parts.

`RapierOptions { internal_substeps: true, .. }` runs one pipeline step per tick
with $n$ internal solver substeps instead; `outer_substeps = 0` runs all $n$ as
full pipeline steps. `RapierWorld` skips automatic CCD sweeps when no live body
sets `ccd: true`, skips the `ContactCollector` mutex when no live collider sets
`contact_event_impulse`, and scans only indexed breakable joints.

Forces from `apply_force_at` and `apply_torque` act on every substep of the next
tick and are then cleared. Contact events are opt-in per collider
(`contact_event_impulse`), since reporting every contact is expensive.

Scene queries see the world as of the last step: bodies added or moved with
`set_body_state` show up in queries after the next step. (An earlier
`update_queries` that refreshed them in place was removed in FATE-13. Rapier's
`detect_collisions` handles the pending body changes without the island manager,
so bodies created before it were never simulated.)

### Determinism

- Rapier runs with `enhanced-determinism` (it forces `libm` for transcendental
  functions so results do not depend on the platform's maths library), from the
  single workspace pin.
- Code in `fate-sim` never calls `std`'s transcendental functions (`sin`,
  `cos`, `atan2`, ...): those come from the platform maths library and differ
  between macOS, Linux and wasm. Use the `libm` crate instead. The workspace
  turns on glam's `libm` feature for the same reason, so quaternion
  constructors agree too. FATE-13 found this: the benchmark terrain used
  `f32::sin`, and macOS and wasm32 diverged before tick 60. `sqrt`, `+`, `*` and
  `/` are IEEE-exact and safe.
- Handles live in insertion-ordered `Vec`s; there is no `HashMap` or `HashSet`
  anywhere in the crate. Breakable joints are checked and removed in handle order,
  and forced bodies are cleared in first-use order.
- `state_hash` is xxh3-64 over the little-endian bit patterns of every live
  body's handle, position, rotation and velocities, in handle order
  (`fate_sim::hash::StateHasher`, which feeds `fate_core::hash::StateHasher`).
- Benchmark and test randomness comes from `fate_core::rng::stream(seed, id)`.
- `snapshot` serialises the whole rapier `PhysicsWorld` (bodies, colliders,
  joints, broad and narrow phase, solver caches) plus the wrapper's handle tables
  with bincode 2. Restoring reproduces the hash exactly and keeps stepping
  bit-identically, which is what rewind and reconciliation need.

Tests in `crates/sim/tests/conformance.rs` cover each rule: free fall of
4.905 m ±1% in 1 s, revolute limits (impulse and multibody), a fixed joint that
holds under its threshold and breaks above it, contact events, snapshot and
restore, two runs with identical hashes, ray and shape casts, body removal and
inertia scaling. Cross-platform hashes (macOS, Linux, wasm32) are checked by the
FATE-13 benchmark.

### Precision and the floating origin

The simulation stays in f32, re-centred around the player
([ADR 0004](../adr/0004-large-world-precision.md), FATE-19).
`PhysicsWorld::shift_origin(offset)` moves every body, fixed ones included, by `-offset`,
in handle order. Velocities, sleep state, joints and contacts are untouched. Rapier moves
each body's pose (and a kinematic body's next pose too); Jolt moves each created body and
the description of any body not yet created.

The game-side system in `fate_game::origin` calls it after the physics step whenever the
focus body is more than 1,024 m out, always by whole 16 m chunks. That keeps
chunk-aligned fixed geometry bit-exact, and keeps every position within 1,024 m, where
the f32 spacing is 0.06 mm.

- **Cost:** about 0.01 ms for the call plus about 0.45 ms of broad-phase refit on the next
  step, for 1,051 bodies.
- **Accuracy:** over the 20 km `test.longdrive`, joint error in the last kilometre is
  0.82 mm, against 1.98 mm without shifts.
- **Determinism:** shifted runs are deterministic, and a conformance test checks that a
  shifted run matches an unshifted one within rounding.

Large static geometry must come in chunk-sized pieces. A single collider whose own local
coordinates reach kilometres loses precision wherever the origin is.

## Vehicle assembly

`fate_sim::vehicle` (FATE-22, spec 06b §1) builds vehicles from data, using
only the `PhysicsWorld` trait. The file formats, placement rules and
generated tables are in the [part data format spec](../specs/part-data-format.md).

```mermaid
classDiagram
  direction LR
  class PartDef {
    id, kind: PartKind
    mesh: "path.glb#node" | "prim:..."
    prims, hulls: COL_*
    mass, inertia_scale, health
    anchors: AnchorDef[]
    attach, stats, perk_slots
  }
  class AnchorDef {
    name: ANCHOR_* ({s} suffix)
    joint: Option~JointTemplate~
    pos, axis (part-local)
  }
  class VehicleDef {
    id, class, model: Option~glb~
    frame, frame_at
    mounts: MountDef[]
    links: LinkDef[]
  }
  class PartLibrary {
    parts: BTreeMap~id, PartDef~
    models: BTreeMap~path, Model~
    load_dir(root)
  }
  class VehicleAssembly {
    root: BodyHandle
    parts: AssembledPart[]
    joints: AssembledJoint[]
    wheels: [WheelRef; 4]
    max_mass_ratio
    joint_error(world)
  }
  PartDef *-- AnchorDef
  PartLibrary o-- PartDef
  VehicleDef ..> PartLibrary : assemble()
  PartLibrary ..> VehicleAssembly : assemble()
  VehicleAssembly ..> VehicleAssembly : detach() → Debris
```

- **Bodies.** One body per part. `BodyDesc::mass` comes from the part data and
  `inertia_scale` is applied, so collider density only spreads the mass. The
  centre of mass still follows the colliders: the trait has no override.
- **Colliders.** These come from the part's `COL_*` hulls (convex hulls of
  the glb mesh points, deduplicated to 0.1 mm), its primitives, a wheel
  cylinder sized from the tyre stats, or, failing those, a box around the
  node's mesh.
- **Collision groups by kind**, following FATE-101:
  - frame and bed meet terrain and other vehicles;
  - panels, utilities and weapon mounts skip terrain and vehicle bodies while
    attached;
  - wheels meet terrain, cargo and debris;
  - hidden parts (engine, gearbox, battery, chip, arms, hubs) carry mass
    only;
  - debris (`groups_debris`) meets everything.
- **Joints.** Each mount uses its anchor's `JointTemplate`, about the
  anchor's local X. Breakable joints carry `break_impulse`; wheel spin and
  steering carry a zero-torque motor for the controller. Links add springs
  between two anchors.
- **Determinism.** Parts, models and nodes live in `BTreeMap`s. glb points are
  sorted, and assembly follows the mount order. No transcendental functions
  are called: rotations come from `Quat::from_rotation_arc` and matrix
  decomposition, which use only `sqrt`.
- **Cost.** Assembling the 25-body pickup takes 0.50 ms and loading every part
  7.1 ms (M1 Pro, release), against budgets of 2 ms and 100 ms.

## Tyre model

FATE-25 (spec 06b §4). `fate_sim::tire` computes grip at each contact patch.
Wheel colliders have zero friction (`FrictionCombine::Min`), so they only
hold the wheel up. Once per tick, for each wheel:

1. **Contact.** A ray from the wheel centre along the frame's −up, of length
   $r + 0.05$ m, finds the ground point, normal and body. The game maps the
   body to a surface: `GroundSurfaces` holds flat test ground, and voxel
   terrain maps materials through `surface_from_world` and
   `data/materials.ron`.
2. **Load.** A tyre with a spring ([tyre springs](#tyre-springs-fate-113))
   takes $F_z$ from that spring's force on the last step. Otherwise $F_z$ is the
   corner spring and end-stop force, plus the
   anti-roll bar's share ([suspension feel](#suspension-feel-fate-107)),
   plus the unsprung weight, clamped at 0; it is 0 without contact.
3. **Slip.** $v_x$ and $v_y$ are the contact velocity along the wheel's
   heading and side, and $\omega r$ the tread speed. The heading lies on the
   ground square to the wheel's spin axis, so steering and static toe both
   turn it. Camber thrust (FATE-107) enters as a slip offset: a wheel leaning
   by $\gamma$ toward its right slips as if $v_y$ were $v_y - k_\gamma\,\gamma\,|v_x|$,
   with $k_\gamma$ = `camber_slip_per_rad` (0.1, about 1% of $F_z$ per degree):

$$
\kappa = \frac{\omega r - v_x}{\max(|v_x|, v_\text{min})}, \qquad
\tan\alpha = \frac{v_y}{|v_x| + v_\text{min}}
$$

4. **Brush model with combined slip:**

$$
\sigma_x = \frac{\kappa}{1+\kappa},\quad \sigma_y = \frac{\tan\alpha}{1+\kappa},\quad
\sigma = \sqrt{\sigma_x^2 + \sigma_y^2},\quad
\theta = \frac{C}{3\mu F_z},\quad
F = \mu F_z\, f(\theta\sigma)
$$

$$
f(s) = \begin{cases} 3s - 3s^2 + s^3 & s < 1 \\ 1 & s \ge 1 \end{cases}
\qquad
F_x = F\frac{\sigma_x}{\sigma},\quad F_y = -F\frac{\sigma_y}{\sigma}
$$

   $C$ blends the longitudinal and cornering stiffnesses `cs` and `ca` by slip
   direction. $\mu$ falls from `mu_peak` to `mu_slide` as the slide speed
   $v_s$ rises, and with load:

$$
\mu = \Big(\mu_s + \frac{\mu_p - \mu_s}{1 + v_s / v_\text{ref}}\Big)\Big(1 - \lambda\big(\tfrac{F_z}{F_{z0}} - 1\big)\Big)
$$

5. **Stability.** The forces last a whole tick, so each component is
   limited to what would stop its own slip within the tick, $m\,|v_\text{slip}|/\Delta t$
   (a dead-beat damper). This keeps a 60 Hz update stable at every speed.
6. **Low speed.** Below 1 m/s the force blends into a bristle: a spring on
   the integrated slip displacement plus a damper, capped at $\mu F_z$. A
   braked wheel anchors its patch to the ground rather than to the creeping
   tread, so a parked truck holds on a slope.
7. **Self-aligning torque.** $M_z = (t_p + t_c)\,F_y$ acts on the hub, with
   pneumatic trail $t_p = t_0\,(1-s)^3/(1 - s + s^2/3)$, where $s = \theta\sigma$,
   plus the front hubs' caster trail $t_c$.

$F_x$ acts on the wheel body at the patch, so it also drives or brakes the
wheel's spin. $F_y$ and $M_z$ act on the hub. A punctured tyre (spec 06b §10)
has ×0.4 grip and a ×0.85 rolling radius. Each wheel's telemetry ($F_z$,
$\kappa$, $\tan\alpha$, $F_x$, $F_y$, $M_z$, $\mu$, surface) is kept in
`VehicleEntry::tires` for a later debug overlay.

*Worked example:* a street tyre on asphalt ($\mu_p = 1.05$, $c_s = 90{,}000$ N)
at the nominal load $F_z = 3{,}700$ N, with a 4% drive slip at 20 m/s:

- $\sigma_x = 0.04/1.04 = 0.0385$;
- the slide speed is 0.8 m/s, so $\mu = 0.89 + 0.16/1.08 = 1.04$;
- $\theta = 90{,}000 / (3 \times 1.04 \times 3{,}700) = 7.80$, so
  $s = \theta\sigma = 0.30$;
- $f(0.30) = 0.90 - 0.27 + 0.027 = 0.657$;
- $F_x = 1.04 \times 3{,}700 \times 0.657 = 2{,}530$ N, which is 0.68 of the load.

--8<-- "reference/generated/tire-model-constants.md"

### Grip against slip

Generated by `fate-tools docs-gen` through `fate_sim::tire::brush_force`, so the
curves are exactly what the game computes:

--8<-- "reference/generated/tire-grip-surfaces.md"

--8<-- "reference/generated/tire-grip-archetypes.md"

### Acceptance tests (spec 06b §4)

| Test | Requirement | Result |
| --- | --- | --- |
| `test.tire.skidpad` | 0.8–0.95 g, street tyres on asphalt | **0.84 g** at 55 km/h (1 s average of the acceleration perpendicular to the velocity; FATE-107 suspension) |
| `test.tire.braking` | 100–0 km/h in 38–45 m on asphalt | **43.4 m** in 3.5 s (the foot brake works like ABS, FATE-121) |
| `test.tire.mud_hill_*` | Mud tyres climb the mud hill where street tyres fail | 25° mud slope, 21 m high: mud tyres reach the top (22.7 m); street tyres stall at 5.2 m |
| `test.tire.parked` | A parked truck on 20° creeps < 1 cm in 60 s | **0.05 mm** |
| Cost | ≤ 4 µs per wheel per substep | **0.21 µs** per wheel per tick (release, M1 Pro) |

The tests are in `crates/game/tests/tires.rs`; the scenarios are registered
for `fate-sim-run`.

??? warning "Differences from Plane (spec 06b §4, FATE-25)"
    - **Once per tick, not per substep.** Forces from `apply_force_at` last a
      whole tick in `PhysicsWorld`, so the model runs at 60 Hz, kept stable
      by the dead-beat limits.
    - **Load** comes from the corner spring and the unsprung weight, because
      the trait exposes no contact impulses.
    - **Self-aligning torque and caster trail** are added, with a soft
      centred steering hold at speed. They replace FATE-23's driver aids.
    - **Surfaces on flat test ground** come from a body-to-surface map
      (`GroundSurfaces`), since `ColliderDesc` has no user data.
    - **The skidpad uses half lock** (a circle of about 16 m at the limit). At
      full lock the fronts slide past their peak and the truck reads 0.80 g.

### Locked wheels, brakes and the tyre load (FATE-121)

A locked tyre slides, so its friction circle points along the slide and
leaves only $\mu F_z \sin\alpha$ to the side, against nearly $\mu F_z$ when
rolling at the same slip angle. The brush model always did this (a unit
test now checks it); the chart is `brush_force` braking towards a lock:

--8<-- "reference/generated/tire-combined-slip.md"

Locked rear wheels still held the pickup on its line, and an over-braked
trailer dragged straight. Three things were wrong.

**1. Brake jacking counted as tyre load.** The tyre load is the corner
spring's force plus the anti-roll share and the unsprung weight. A brake
holds the wheel to its hub, so the tyre's braking force $F_x$ acts on the
arm at the contact patch, below the arm's pivot. Its moment about the pivot
pushes the arm into or out of the spring, exactly as a change in load would
(anti-dive and anti-lift). The spring reads $N + j F_x$, so the tyre model
now takes it out:

$$
N = F_\text{spring} + F_\text{arb} + m_u g - j\,F_x,\qquad
j = \frac{(\mathbf d \times \hat h)\cdot\hat x}{(\mathbf d \times \hat u)\cdot\hat x}
$$

with $\mathbf d$ from the pivot to the patch, $\hat x$ the pivot axis, $\hat h$
the heading, $\hat u$ up, and $F_x$ from the previous tick. It applies to
braked wheels only. *Worked example:* the pickup's rear arm pivots 0.5 m
ahead of the axle at about the axle's height, so a patch 0.375 m below
gives $j \approx -0.375/0.5 = -0.75$. The handbrake's locked rear tyre
brakes with $F_x \approx -4{,}000$ N, so its spring read about 3,000 N too
much, on a corner whose static load is 2,500 N. With only the rears braked, the four loads summed to 1.35 × m·g.
With all four braked, the front (pivot behind the wheel) and rear errors
cancelled in the sum but not the split, and braking moved load *backwards*.

| Front axle's share of the load | Cruise | Hard braking, before | Hard braking, after | $W_f + m a h / L$ at 1 g |
| --- | --- | --- | --- | --- |
| Pickup (live axle) | 0.63 | 0.50 | **0.85** | 0.86 |
| Sedan (independent) | 0.57 | 0.42 | **0.77** | about 0.80 |

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "Summed tyre load over the vehicle's weight, per manoeuvre, after FATE-121 (the handbrake case before and after)", "width": "container", "height": 240,
 "data": {"values": [
  {"case": "cruise", "vehicle": "pickup (live axle)", "r": 1.023}, {"case": "cruise", "vehicle": "sedan (independent)", "r": 1.030},
  {"case": "launch", "vehicle": "pickup (live axle)", "r": 0.998}, {"case": "launch", "vehicle": "sedan (independent)", "r": 1.015},
  {"case": "hard braking", "vehicle": "pickup (live axle)", "r": 1.035}, {"case": "hard braking", "vehicle": "sedan (independent)", "r": 1.062},
  {"case": "turn", "vehicle": "pickup (live axle)", "r": 0.935}, {"case": "turn", "vehicle": "sedan (independent)", "r": 0.943},
  {"case": "bump course", "vehicle": "pickup (live axle)", "r": 1.007}, {"case": "bump course", "vehicle": "sedan (independent)", "r": 1.011},
  {"case": "handbrake, before", "vehicle": "pickup (live axle)", "r": 1.35}, {"case": "handbrake, after", "vehicle": "pickup (live axle)", "r": 1.00}
 ]},
 "layer": [
  {"mark": {"type": "bar", "tooltip": true}, "encoding": {"x": {"field": "case", "type": "nominal", "title": null, "sort": null, "axis": {"labelAngle": -30}}, "xOffset": {"field": "vehicle"}, "y": {"field": "r", "type": "quantitative", "title": "Σ Fz / m g", "scale": {"domain": [0.8, 1.4]}}, "color": {"field": "vehicle", "type": "nominal", "title": null}}},
  {"mark": {"type": "rule", "strokeDash": [4, 3]}, "encoding": {"y": {"datum": 1.0}}}
 ]}
```

The means include pitch and roll transients, and the anti-roll share is an
approximation: a turn reads about 0.94 with no braking at all.
`crates/game/tests/tyre_load.rs` keeps every case within ±8 % and checks that
braking moves load forward.

**2. A braked wheel's force fell with speed.** The tyre model caps each
force at what would stop the slip within the tick (the dead-beat limit),
using the wheel's spin inertia. A brake holds the spin in the solver, so for
a braked wheel the cap now uses the corner mass. Before, a wheel held near
peak slip lost force in proportion to its speed.

**3. The foot brake works like ABS.** With true loads, equal brake torque
on every wheel locks the light rear first: the pickup spun on the foot
brake and stopped in 58 m. A slip controller per wheel holds the slip ratio
near `abs_slip` (−0.12, `data/tire_model.ron`). The torque is

$$
T = |F_x|\,r + G\,(\kappa - \kappa^*),\qquad G = \frac{I\,v}{r \cdot 6\,\Delta t}
$$

capped by the pedal's torque, so a slip error closes in 6 ticks. Below
3 m/s the pedal acts directly, so a parked vehicle holds. Each wheel's force
then follows its own load. The pickup's brake torque rose from 1,500 to
3,000 N·m: its front axle can take about 2,360 N·m per wheel in a 1 g stop,
and its old 39 m stop came from the phantom rear load. Vehicles without ABS
would lock their wheels; a no-ABS option can come later. **The handbrake
still locks the rear wheels**, for slides.

| Test | Result |
| --- | --- |
| Handbrake in a 50 km/h turn (`tires.rs`, `lock_spin.rs`) | body slip **64.8°** (before: 8.5°), the rear comes round |
| Full foot brake in a 50 km/h turn (`tires.rs`) | body slip **6.4°**, loaded front κ ≥ −0.22: it keeps steering |
| `test.tire.braking` | 100–0 in **43.4 m** |
| `test.rig.jackknife` (`rig.rs`): 70 km/h, tractor handbrake, trailer unbraked | folds **76°** |
| `test.rig.brake` (balanced stop in a curve) | folds 4.8°, joint error 0.94 mm |

??? warning "Differences from Plane (FATE-121)"
    - **The tyre model was right about lateral grip at lock.** The fault was
      the load fed to it, plus a dead-beat limit for braked wheels. Both are
      fixed, and nothing in the brush model changed.
    - **The foot brake works like ABS** and never locks at speed; the
      handbrake locks the rears. Plane's "locked front wheels lose steering"
      happens only on a vehicle without ABS, which is a possible later
      option.
    - **The jackknife test enters at 70 km/h on the tractor's handbrake.** At
      60 km/h the locked tandem stopped the rig before it folded 15°. The
      foot brake no longer locks the tractor.
    - **The pickup's brakes went from 1,500 to 3,000 N·m.** The fleet's brake
      data is unchanged.
    - **Follow-up: live-axle drive jacking.** A live axle's drive torque also
      reacts on the arm, so the pickup's spring misreads its load under
      power. Correcting that moved the pickup's skidpad to 0.951 g (limit
      0.95), and its tests are calibrated without it, so it is left for a
      follow-up item.

### Tyre springs (FATE-113)

A rigid sphere tyre striking the 10 cm kerb at 90 km/h left the ground, so
the kerb-side wheels kept only about 94% contact on the bump course. A tyre
with `vertical` in its stats is now a spring between the wheel and the
ground, with the sphere kept as the rim's backstop.

- **The spring.** A ray from the wheel centre along the frame's −up, of
  length $L = r + F_{z0}/k$, finds the ground. With the compression
  $c = L - d$ (where $d$ is the hit distance) and the closing speed $v$ along
  the ground normal, the wheel is pushed up the normal by
  $F = \max(0,\ k\,c + d_t\,v)$ through its centre of mass.
- **The preload** $F_{z0}/k$ uses the tyre's `nominal_load_n` (or the tyre
  model's): under its nominal load the wheel centre sits at $r$, as a rigid
  tyre's did, so ride height and ground clearance do not change.
- **The backstop** is the sphere collider, `travel_m` smaller than $r$. Past
  that the rim takes the load. Its hard contacts are reported, so a tyre
  that bottoms counts as an underbody contact, and a landing's damage to the
  running gear comes from the height fallen, v² / 2g, once per landing
  ([damage model](../specs/damage-model.md)): a 30 m drop destroys all four
  tyres however it lands, and a 10 m drop does not. A flat tyre has no spring: it rides on the
  rim.
- **The tyre load is the spring's force** (FATE-123 folded in): $F_z$ for
  the tyre model is $k\,c + d_t\,v$ from the last substep of the previous
  step, half a tick old, with no estimate and so no feedback from the
  tyre's own $F_x$. Squashed onto its rim the backstop carries the rest, so
  there $F_z$ is the larger of the spring force and the corner-spring
  estimate (main's, with no drive jacking), and the estimate may add at most
  the spring's own force at the rim, $k\,(F_{z0}/k + \text{travel})$: it holds
  the suspension's end-stop force, which on a 2 m drop read 60 kN against
  12.7 kN from the spring. Rigid tyres, Jolt and the first tick keep the
  estimate. The contact ray still reaches $r + 0.05$ m.

**Why each substep.** `RapierWorld::step` runs two outer substeps per tick,
and casts every spring again before each one, adding the force and taking
it off after it (`set_ray_springs`). A force held for the whole tick is an
explicit (symplectic Euler) step of the unsprung mass $m_u$ on the tyre,
which is stable only while

$$
\omega h < 2\left(\sqrt{1+\zeta^2} - \zeta\right), \qquad \omega = \sqrt{k/m_u}, \quad \zeta = \frac{d_t}{2\sqrt{k\,m_u}}
$$

*Worked example:* the pickup's tyres, $k = 250{,}000$ N/m and
$d_t = 2{,}300$ N·s/m, on $m_u = 22 + 14 + 10 = 46$ kg (tyre, hub and half
the arm):

- $\omega = \sqrt{250{,}000/46} = 73.7$ rad/s (11.7 Hz), and
  $\zeta = 2{,}300 / (2\sqrt{250{,}000 \times 46}) = 0.34$;
- the limit is $2(\sqrt{1.116} - 0.34) = 1.43$;
- once per tick, $h = 1/60$ s gives $\omega h = 1.23$: inside the limit, but
  with little margin, and the jointed hub and arm make the effective mass
  smaller. Held for a tick, the semi and trailer's coupling broke with the
  springs ringing;
- at each outer substep, $h = 1/120$ s gives $\omega h = 0.61$.

The fleet's tyres all sit near the same $\omega$, because the generator sets
$k$ from an 18 mm sag at the nominal load ($k = F_{z0}/0.018$) and $d_t$ at
0.3 of critical on the corner's unsprung mass:

--8<-- "reference/generated/parts-tire-springs-chart.md"

**The semi tractor's drive axles** are rated for the trailer's kingpin load
(35% of 7 t, over four drive tyres): their tyres and springs are stiffer
($k$ 824 kN/m and 137 kN/m), so the coupled rig sits at design height.
Before, the rear squatted about 7 cm under the trailer, and the frame's
mud flaps, 9 cm off the road, struck it in the full-lock turn (now 7 cm
clear at the worst point of that turn).

**Contact on the bump course at 90 km/h**, the worst kerb-side wheel
(`fleet.rs` and `steering_suspension.rs`, measured):

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "Worst kerb-side wheel contact on the 90 km/h bump course, rigid sphere tyres against tyre springs; the bar is 95%",
  "width": "container",
  "height": 300,
  "data": {"values": [
    {"vehicle": "pickup", "tyres": "rigid", "contact": 94.0}, {"vehicle": "pickup", "tyres": "spring", "contact": 96.9},
    {"vehicle": "sedan", "tyres": "rigid", "contact": 93.6}, {"vehicle": "sedan", "tyres": "spring", "contact": 95.9},
    {"vehicle": "police sedan", "tyres": "rigid", "contact": 95.8}, {"vehicle": "police sedan", "tyres": "spring", "contact": 98.3},
    {"vehicle": "panel van", "tyres": "rigid", "contact": 94.3}, {"vehicle": "panel van", "tyres": "spring", "contact": 98.5},
    {"vehicle": "ambulance", "tyres": "rigid", "contact": 93.9}, {"vehicle": "ambulance", "tyres": "spring", "contact": 98.6},
    {"vehicle": "armoured van", "tyres": "rigid", "contact": 94.4}, {"vehicle": "armoured van", "tyres": "spring", "contact": 97.0},
    {"vehicle": "armoured car", "tyres": "rigid", "contact": 96.3}, {"vehicle": "armoured car", "tyres": "spring", "contact": 98.9},
    {"vehicle": "cab truck", "tyres": "rigid", "contact": 96.8}, {"vehicle": "cab truck", "tyres": "spring", "contact": 97.8},
    {"vehicle": "box truck", "tyres": "rigid", "contact": 96.8}, {"vehicle": "box truck", "tyres": "spring", "contact": 97.5},
    {"vehicle": "city bus", "tyres": "rigid", "contact": 98.5}, {"vehicle": "city bus", "tyres": "spring", "contact": 99.0},
    {"vehicle": "semi tractor", "tyres": "rigid", "contact": 94.8}, {"vehicle": "semi tractor", "tyres": "spring", "contact": 97.1}
  ]},
  "layer": [
    {"mark": {"type": "bar"},
     "encoding": {"x": {"field": "vehicle", "type": "nominal", "sort": null, "title": null},
                  "xOffset": {"field": "tyres"},
                  "y": {"field": "contact", "type": "quantitative", "title": "Contact (%)", "scale": {"domain": [90, 100]}},
                  "color": {"field": "tyres", "type": "nominal", "title": "Tyres"}}},
    {"data": {"values": [{"bar": 95}]}, "mark": {"type": "rule", "strokeDash": [4, 3]},
     "encoding": {"y": {"field": "bar", "type": "quantitative"}}}
  ]
}
```

The semi's tandem holds 98.4% and 97.1% (mid axle, left and right) and
99.2% and 97.7% (rear), against 95.0% and 95.3%, 95.6% and 94.8% on rigid
tyres. The contact bar is now 95% on every wheel. The K-51 crane (FATE-125) runs on
the cab truck's tyre springs (885.6 kN/m) and keeps 99.4% or more on every
wheel, flat out through the course: from its standing start it reaches
69 km/h at the hump, 76 at the kerb and 85 at the last pothole (its top
speed is about 112 km/h, `fleet.rs` `crane_bumps_flat_out`).

**The load the tyre model sees** (`tests/tyre_load.rs`, means over each
manoeuvre) sums to the vehicle's weight within 1.1% everywhere, and moves
the right way: rearward at launch (the pickup's front share falls from 0.581
cruising to 0.525; the spring estimate with FATE-123's drive jacking read
0.537, and main's without it 0.666), forward under braking.

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "Summed tyre load over m g and the front axle's share, pickup and sedan, from the tyre springs",
  "data": {"values": [{"vehicle": "pickup", "case": "cruise", "ratio": 1.0, "front": 0.581}, {"vehicle": "pickup", "case": "launch", "ratio": 0.999, "front": 0.525}, {"vehicle": "pickup", "case": "hard braking", "ratio": 0.989, "front": 0.886}, {"vehicle": "pickup", "case": "turn", "ratio": 1.0, "front": 0.607}, {"vehicle": "pickup", "case": "bump course", "ratio": 0.999, "front": 0.598}, {"vehicle": "sedan", "case": "cruise", "ratio": 1.0, "front": 0.566}, {"vehicle": "sedan", "case": "launch", "ratio": 0.999, "front": 0.523}, {"vehicle": "sedan", "case": "hard braking", "ratio": 0.996, "front": 0.782}, {"vehicle": "sedan", "case": "turn", "ratio": 1.0, "front": 0.585}, {"vehicle": "sedan", "case": "bump course", "ratio": 0.996, "front": 0.583}]},
  "hconcat": [
    {"width": 300, "height": 220, "mark": "bar",
     "encoding": {"x": {"field": "case", "type": "nominal", "sort": null, "title": null},
                  "xOffset": {"field": "vehicle"},
                  "y": {"field": "ratio", "type": "quantitative", "title": "Σ Fz / m g", "scale": {"domain": [0.9, 1.05]}},
                  "color": {"field": "vehicle", "type": "nominal"}}},
    {"width": 300, "height": 220, "mark": "bar",
     "encoding": {"x": {"field": "case", "type": "nominal", "sort": null, "title": null},
                  "xOffset": {"field": "vehicle"},
                  "y": {"field": "front", "type": "quantitative", "title": "Front axle share", "scale": {"domain": [0.4, 0.95]}},
                  "color": {"field": "vehicle", "type": "nominal"}}}
  ]
}
```

**At the rim** the switch is smooth. On `test.pickup.jump` (2 m) all four
tyres bottom; the fronts reach the rim twice. On the second (0.70 s) the
suspension hits its bump stop too, and $F_z$ steps up by 12.45 kN, the cap,
for two ticks, then follows the spring off the rim; it never flips in and
out:

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "test.pickup.jump landing: front-left and rear-left Fz to the tyre model against the tyre spring force",
  "width": "container",
  "height": 260,
  "data": {"values": [{"t": 0.583, "wheel": "fl", "what": "Fz to the tyre model", "kN": 0.0}, {"t": 0.583, "wheel": "fl", "what": "spring force", "kN": 0.0}, {"t": 0.583, "wheel": "rl", "what": "Fz to the tyre model", "kN": 0.0}, {"t": 0.583, "wheel": "rl", "what": "spring force", "kN": 0.0}, {"t": 0.6, "wheel": "fl", "what": "Fz to the tyre model", "kN": 0.0}, {"t": 0.6, "wheel": "fl", "what": "spring force", "kN": 0.0}, {"t": 0.6, "wheel": "rl", "what": "Fz to the tyre model", "kN": 0.0}, {"t": 0.6, "wheel": "rl", "what": "spring force", "kN": 0.0}, {"t": 0.617, "wheel": "fl", "what": "Fz to the tyre model", "kN": 0.0}, {"t": 0.617, "wheel": "fl", "what": "spring force", "kN": 0.0}, {"t": 0.617, "wheel": "rl", "what": "Fz to the tyre model", "kN": 0.0}, {"t": 0.617, "wheel": "rl", "what": "spring force", "kN": 0.0}, {"t": 0.633, "wheel": "fl", "what": "Fz to the tyre model", "kN": 18.76}, {"t": 0.633, "wheel": "fl", "what": "spring force", "kN": 18.76}, {"t": 0.633, "wheel": "rl", "what": "Fz to the tyre model", "kN": 0.0}, {"t": 0.633, "wheel": "rl", "what": "spring force", "kN": 0.0}, {"t": 0.65, "wheel": "fl", "what": "Fz to the tyre model", "kN": 12.48}, {"t": 0.65, "wheel": "fl", "what": "spring force", "kN": 12.48}, {"t": 0.65, "wheel": "rl", "what": "Fz to the tyre model", "kN": 13.89}, {"t": 0.65, "wheel": "rl", "what": "spring force", "kN": 13.89}, {"t": 0.667, "wheel": "fl", "what": "Fz to the tyre model", "kN": 10.93}, {"t": 0.667, "wheel": "fl", "what": "spring force", "kN": 10.93}, {"t": 0.667, "wheel": "rl", "what": "Fz to the tyre model", "kN": 8.61}, {"t": 0.667, "wheel": "rl", "what": "spring force", "kN": 8.61}, {"t": 0.683, "wheel": "fl", "what": "Fz to the tyre model", "kN": 11.41}, {"t": 0.683, "wheel": "fl", "what": "spring force", "kN": 11.41}, {"t": 0.683, "wheel": "rl", "what": "Fz to the tyre model", "kN": 4.54}, {"t": 0.683, "wheel": "rl", "what": "spring force", "kN": 4.54}, {"t": 0.7, "wheel": "fl", "what": "Fz to the tyre model", "kN": 25.11}, {"t": 0.7, "wheel": "fl", "what": "spring force", "kN": 12.66}, {"t": 0.7, "wheel": "rl", "what": "Fz to the tyre model", "kN": 5.85}, {"t": 0.7, "wheel": "rl", "what": "spring force", "kN": 5.85}, {"t": 0.717, "wheel": "fl", "what": "Fz to the tyre model", "kN": 17.97}, {"t": 0.717, "wheel": "fl", "what": "spring force", "kN": 12.26}, {"t": 0.717, "wheel": "rl", "what": "Fz to the tyre model", "kN": 14.09}, {"t": 0.717, "wheel": "rl", "what": "spring force", "kN": 14.09}, {"t": 0.733, "wheel": "fl", "what": "Fz to the tyre model", "kN": 6.07}, {"t": 0.733, "wheel": "fl", "what": "spring force", "kN": 6.07}, {"t": 0.733, "wheel": "rl", "what": "Fz to the tyre model", "kN": 11.67}, {"t": 0.733, "wheel": "rl", "what": "spring force", "kN": 11.67}, {"t": 0.75, "wheel": "fl", "what": "Fz to the tyre model", "kN": 2.54}, {"t": 0.75, "wheel": "fl", "what": "spring force", "kN": 2.54}, {"t": 0.75, "wheel": "rl", "what": "Fz to the tyre model", "kN": 8.58}, {"t": 0.75, "wheel": "rl", "what": "spring force", "kN": 8.58}, {"t": 0.767, "wheel": "fl", "what": "Fz to the tyre model", "kN": 2.13}, {"t": 0.767, "wheel": "fl", "what": "spring force", "kN": 2.13}, {"t": 0.767, "wheel": "rl", "what": "Fz to the tyre model", "kN": 4.05}, {"t": 0.767, "wheel": "rl", "what": "spring force", "kN": 4.05}, {"t": 0.783, "wheel": "fl", "what": "Fz to the tyre model", "kN": 2.84}, {"t": 0.783, "wheel": "fl", "what": "spring force", "kN": 2.84}, {"t": 0.783, "wheel": "rl", "what": "Fz to the tyre model", "kN": 0.79}, {"t": 0.783, "wheel": "rl", "what": "spring force", "kN": 0.79}, {"t": 0.8, "wheel": "fl", "what": "Fz to the tyre model", "kN": 3.1}, {"t": 0.8, "wheel": "fl", "what": "spring force", "kN": 3.1}, {"t": 0.8, "wheel": "rl", "what": "Fz to the tyre model", "kN": 0.48}, {"t": 0.8, "wheel": "rl", "what": "spring force", "kN": 0.48}, {"t": 0.817, "wheel": "fl", "what": "Fz to the tyre model", "kN": 2.55}, {"t": 0.817, "wheel": "fl", "what": "spring force", "kN": 2.55}, {"t": 0.817, "wheel": "rl", "what": "Fz to the tyre model", "kN": 1.77}, {"t": 0.817, "wheel": "rl", "what": "spring force", "kN": 1.77}, {"t": 0.833, "wheel": "fl", "what": "Fz to the tyre model", "kN": 1.61}, {"t": 0.833, "wheel": "fl", "what": "spring force", "kN": 1.61}, {"t": 0.833, "wheel": "rl", "what": "Fz to the tyre model", "kN": 2.76}, {"t": 0.833, "wheel": "rl", "what": "spring force", "kN": 2.76}, {"t": 0.85, "wheel": "fl", "what": "Fz to the tyre model", "kN": 0.82}, {"t": 0.85, "wheel": "fl", "what": "spring force", "kN": 0.82}, {"t": 0.85, "wheel": "rl", "what": "Fz to the tyre model", "kN": 2.57}, {"t": 0.85, "wheel": "rl", "what": "spring force", "kN": 2.57}, {"t": 0.867, "wheel": "fl", "what": "Fz to the tyre model", "kN": 0.42}, {"t": 0.867, "wheel": "fl", "what": "spring force", "kN": 0.42}, {"t": 0.867, "wheel": "rl", "what": "Fz to the tyre model", "kN": 1.58}, {"t": 0.867, "wheel": "rl", "what": "spring force", "kN": 1.58}, {"t": 0.883, "wheel": "fl", "what": "Fz to the tyre model", "kN": 0.34}, {"t": 0.883, "wheel": "fl", "what": "spring force", "kN": 0.34}, {"t": 0.883, "wheel": "rl", "what": "Fz to the tyre model", "kN": 0.6}, {"t": 0.883, "wheel": "rl", "what": "spring force", "kN": 0.6}, {"t": 0.9, "wheel": "fl", "what": "Fz to the tyre model", "kN": 0.42}, {"t": 0.9, "wheel": "fl", "what": "spring force", "kN": 0.42}, {"t": 0.9, "wheel": "rl", "what": "Fz to the tyre model", "kN": 0.13}, {"t": 0.9, "wheel": "rl", "what": "spring force", "kN": 0.13}, {"t": 0.917, "wheel": "fl", "what": "Fz to the tyre model", "kN": 0.55}, {"t": 0.917, "wheel": "fl", "what": "spring force", "kN": 0.55}, {"t": 0.917, "wheel": "rl", "what": "Fz to the tyre model", "kN": 0.17}, {"t": 0.917, "wheel": "rl", "what": "spring force", "kN": 0.17}, {"t": 0.933, "wheel": "fl", "what": "Fz to the tyre model", "kN": 0.67}, {"t": 0.933, "wheel": "fl", "what": "spring force", "kN": 0.67}, {"t": 0.933, "wheel": "rl", "what": "Fz to the tyre model", "kN": 0.44}, {"t": 0.933, "wheel": "rl", "what": "spring force", "kN": 0.44}, {"t": 0.95, "wheel": "fl", "what": "Fz to the tyre model", "kN": 0.8}, {"t": 0.95, "wheel": "fl", "what": "spring force", "kN": 0.8}, {"t": 0.95, "wheel": "rl", "what": "Fz to the tyre model", "kN": 0.65}, {"t": 0.95, "wheel": "rl", "what": "spring force", "kN": 0.65}]},
  "mark": {"type": "line", "point": true},
  "encoding": {"x": {"field": "t", "type": "quantitative", "title": "Time (s)"},
               "y": {"field": "kN", "type": "quantitative", "title": "Force (kN)"},
               "color": {"field": "what", "type": "nominal", "title": null},
               "strokeDash": {"field": "wheel", "type": "nominal", "title": "Wheel"}}
}
```

**Other changes that came with it.**

- Rolling resistance fades in below 0.1 m/s instead of switching off
  there: a free-rolling prop (the bus chassis) on springs no longer has a
  sphere sunk into the ground to stop its last creep.
- **Throttle against the travel brakes** (playtest finding 11): above 1 m/s
  backwards, W puts the gearbox in first and brakes to a stop (and reverse
  likewise going forward). Before, W kept reverse and sped the truck up
  backwards. `tests/direction_change.rs` reverses for 3 s, then holds W:
  from −10.1 m/s it is in first at once, stops in 1.2 s and does 16.9 m/s
  at 9.75 s. The mission autoplay's three-point turns hit exactly this.
- The mission autoplay's driver judges speed by ground speed, and keeps a
  skirting waypoint until it passes it: in a slide the forward component
  read low and full throttle spun the truck. Reaching the loading bay's
  approach point facing away (after backing off an obstacle) it goes round
  to come in again, where it used to stop there for good.
- The skidpad has a 400 m pad: at the limit the circle widens, and on the
  old road it ran off the edge and fell, which read as a breakaway.
- The flip-respawn test turns the truck end over end, since rolled about its
  long axis it could land on a slope of the voxel ground and roll back.

--8<-- "reference/generated/parts-tire-springs.md"

??? warning "Differences from Plane: tyre compliance (FATE-113)"
    - **The springs are cast at each outer substep** (two per tick) inside
      the physics step, not as a force held for the tick: held, the stiff
      coupled rig broke its hitch. Backends without substep hooks (Jolt, the
      f64 bench) apply them once per step.
    - **The spring is preloaded** so a tyre at its nominal load sits at its
      radius: ride height and clearance match the rigid tyres.
    - **Stiffness per tyre:** the pickup's tyres are 250 kN/m (within Plane's
      200 to 300 kN/m), the solid industrial tyre 600 kN/m, and the fleet's
      from an 18 mm sag, about 150 kN/m (sedan rear) to 2 MN/m (bus rear).
    - **The backstop reports contacts:** bottoming on the rim damages the
      tyres, as the underbody rule did for rigid tyres.
    - **The pickup's travel to the rim is 35 mm**, the fleet's 50 mm.
    - **The tyre model's load is the tyre spring's force**, which replaces
      the corner-spring estimate (and FATE-123's drive jacking, which made it
      run away) wherever a tyre has a spring.
    - **The pickup gets a rear anti-roll bar** (2,000 N·m/rad front and 1,000
      rear, from 3,000 at the front only), so the skidpad holds 0.83 g on the
      physical load.
    - **Throttle against the travel brakes** (playtest finding 11, in the
      same code): W while rolling backwards takes first and stops the
      truck.
    - **The semi's drive axles are rated for the kingpin load.**

## Drivetrain

FATE-24 (spec 06b §3). `fate_sim::drivetrain` is a one-dimensional model of
the engine, clutch, gearbox, differentials and power cell. Nothing in it is a
rigid body. Once per tick, `Drivetrain::step(def, dt, wheel_omegas, &input)`
turns the four wheel spin rates and the driver's input into four wheel
torques. The game applies them through the spin joints' motors: a target
beyond any speed in the torque's direction, with the torque as the limit.

```mermaid
flowchart LR
  in["DriveInput<br/>throttle, reverse,<br/>manual shift, low range"] --> eng["engine<br/>T_e = curve(rpm)·u − b·(1−u)·rpm/redline"]
  cell["power cell<br/>empty → P ≤ 35% rated"] --> eng
  eng --> clutch["clutch<br/>locked or slipping ≤ T_max·c"]
  clutch --> box["gearbox<br/>T_out = T_c·ratio·final·η"]
  box --> centre["centre diff<br/>(locked in low range)"]
  centre --> fd["front diff"] --> fw["fl, fr"]
  centre --> rd["rear diff (LSD)"] --> rw["rl, rr"]
  w["wheel ω from physics"] --> clutch
  w --> shift["auto shift<br/>up at 0.30 to 0.92 redline, by throttle"] --> box
```

**Engine.** At throttle $u$:

$$
T_e = \mathrm{curve}(\mathrm{rpm})\,u - b\,(1-u)\,\frac{\mathrm{rpm}}{\mathrm{rpm}_\text{red}}
$$

The curve is interpolated linearly between its points. At or above redline
the throttle is cut (rev limiter), and an idle governor holds idle while the
clutch is open.

**Clutch.** It carries at most $T_\text{max}\,c$, where $c$ is the engagement.
While that is enough, the engine is **locked** to the driveshaft
($\omega_e = \bar\omega_\text{wheels}\,G$, with $G$ the overall ratio) and passes
$T_e$ straight through. Otherwise it **slips**:

$$
T_c = \min\!\big(T_\text{max} c,\ T_\text{sync}\big)\,\mathrm{sgn}(\omega_e - \bar\omega G), \qquad
T_\text{sync} = 0.8\,\frac{|\omega_e - \bar\omega G|}{\Delta t\,\big(1/I_e + G^2\eta / 4 I_w\big)}
$$

The engine then spins on its own inertia. $T_\text{sync}$ is a dead-beat
limit: the slip cannot reverse within a tick, which keeps the 60 Hz step
stable. Below the launch speed the auto-clutch carries only what holds the
engine there. With the throttle shut that is `launch_rpm` in any gear, so
the clutch lets go when the wheels lock. Under throttle it applies only when
pulling away (first or reverse), at $1.2\,\text{idle} + (\texttt{launch\_rpm} - 1.2\,\text{idle})\,u$,
as a torque converter's stall speed follows the throttle; in the higher
gears the clutch closes. It is open below $1.2\times$ idle with no throttle,
open during a shift, and closes over `clutch_engage_s`.

**Gearbox.** $T_\text{out} = T_c \cdot \text{ratio} \cdot \text{final} \cdot \eta$,
times `low_range` in low range. The auto box shifts up when the engine
speed in the current gear passes a point that follows the throttle $u$, as
an automatic's does (playtest finding 10):

$$
\mathrm{rpm}_\text{up} = \mathrm{rpm}_\text{red}\,\big(s_\text{light} + (s_\text{full} - s_\text{light})\,u\big)
$$

with `upshift_light` $s_\text{light} = 0.30$ and `upshift_full`
$s_\text{full} = 0.92$ on the gearbox. It shifts down when the lower gear
would run below $0.75\,\mathrm{rpm}_\text{up}$, so the gear it lands in is
not one it would leave again at once, or when the engine would lug below
$1.1\times$ idle; never into a gear above $0.92\times$ redline. It reads the
slowest wheel, so a spinning wheel does not shift it, and it holds a gear
for at least 1 s. In manual mode the shift buttons move one gear per press.
The pedal held decides the direction at any speed: the throttle means first,
the reverse pedal means reverse. While the vehicle rolls against the pedal
faster than 1 m/s, the brakes help. The box used to wait for the wheels to
slow down. Pinned against a wall with its wheels spinning, a truck kept first
and the reverse pedal drove it into the wall. Rolled back on a 20° slope at
full throttle, it hunted between reverse and first and crept down at 1 m/s;
now it goes uphill after 1.5 s (`tests/direction_change.rs`). The S key is one
pedal for both: the client sends it as the brake, or as reverse below 0.8 m/s
when W is not held ([UI](ui.md)).

*Worked example:* the pickup (redline 6,500 rpm) at 20% throttle shifts up
at $6{,}500\,(0.30 + 0.62 \times 0.2) = 2{,}756$ rpm. First gear reaches that
at about 25 km/h; it used to need 5,980 rpm at any throttle, which a light
throttle never reached, so the truck held first to 50 km/h at 5,200 rpm.
After the shift into second ($\times 2.1/3.6$) the engine turns 1,610 rpm,
and it would go back down only below $0.75 \times 2{,}756 = 2{,}067$ rpm in
first, 1,206 rpm in second.

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "The art pickup on a flat road at 20% throttle (tests/auto_shift.rs), before and after playtest finding 10: engine speed and gear",
  "data": {"values": [{"t": 1, "kmh": 0.0, "gear": 1, "rpm": 1238, "run": "before"}, {"t": 6, "kmh": 3.3, "gear": 1, "rpm": 3500, "run": "before"}, {"t": 11, "kmh": 9.7, "gear": 1, "rpm": 3500, "run": "before"}, {"t": 16, "kmh": 15.9, "gear": 1, "rpm": 3500, "run": "before"}, {"t": 21, "kmh": 22.0, "gear": 1, "rpm": 3500, "run": "before"}, {"t": 26, "kmh": 27.8, "gear": 1, "rpm": 3500, "run": "before"}, {"t": 31, "kmh": 33.3, "gear": 1, "rpm": 3524, "run": "before"}, {"t": 36, "kmh": 38.3, "gear": 1, "rpm": 4036, "run": "before"}, {"t": 41, "kmh": 42.0, "gear": 1, "rpm": 4415, "run": "before"}, {"t": 46, "kmh": 44.4, "gear": 1, "rpm": 4669, "run": "before"}, {"t": 51, "kmh": 46.1, "gear": 1, "rpm": 4837, "run": "before"}, {"t": 56, "kmh": 47.1, "gear": 1, "rpm": 4948, "run": "before"}, {"t": 61, "kmh": 47.9, "gear": 1, "rpm": 5021, "run": "before"}, {"t": 66, "kmh": 48.3, "gear": 1, "rpm": 5070, "run": "before"}, {"t": 71, "kmh": 48.6, "gear": 1, "rpm": 5101, "run": "before"}, {"t": 76, "kmh": 48.8, "gear": 1, "rpm": 5123, "run": "before"}, {"t": 81, "kmh": 49.0, "gear": 1, "rpm": 5137, "run": "before"}, {"t": 86, "kmh": 49.1, "gear": 1, "rpm": 5145, "run": "before"}, {"t": 91, "kmh": 49.1, "gear": 1, "rpm": 5151, "run": "before"}, {"t": 96, "kmh": 49.2, "gear": 1, "rpm": 5156, "run": "before"}, {"t": 101, "kmh": 49.2, "gear": 1, "rpm": 5159, "run": "before"}, {"t": 106, "kmh": 49.2, "gear": 1, "rpm": 5161, "run": "before"}, {"t": 111, "kmh": 49.2, "gear": 1, "rpm": 5167, "run": "before"}, {"t": 116, "kmh": 49.2, "gear": 1, "rpm": 5162, "run": "before"}, {"t": 1, "kmh": 0.0, "gear": 1, "rpm": 1238, "run": "after"}, {"t": 6, "kmh": 6.4, "gear": 1, "rpm": 1460, "run": "after"}, {"t": 11, "kmh": 12.9, "gear": 1, "rpm": 1393, "run": "after"}, {"t": 16, "kmh": 19.5, "gear": 1, "rpm": 2080, "run": "after"}, {"t": 21, "kmh": 25.7, "gear": 2, "rpm": 2973, "run": "after"}, {"t": 26, "kmh": 29.0, "gear": 2, "rpm": 1782, "run": "after"}, {"t": 31, "kmh": 31.1, "gear": 2, "rpm": 1909, "run": "after"}, {"t": 36, "kmh": 33.1, "gear": 2, "rpm": 2032, "run": "after"}, {"t": 41, "kmh": 35.1, "gear": 2, "rpm": 2152, "run": "after"}, {"t": 46, "kmh": 36.9, "gear": 2, "rpm": 2266, "run": "after"}, {"t": 51, "kmh": 38.7, "gear": 2, "rpm": 2377, "run": "after"}, {"t": 56, "kmh": 40.5, "gear": 2, "rpm": 2482, "run": "after"}, {"t": 61, "kmh": 42.1, "gear": 2, "rpm": 2581, "run": "after"}, {"t": 66, "kmh": 43.6, "gear": 2, "rpm": 2669, "run": "after"}, {"t": 71, "kmh": 44.7, "gear": 3, "rpm": 2678, "run": "after"}, {"t": 76, "kmh": 44.5, "gear": 3, "rpm": 1812, "run": "after"}, {"t": 81, "kmh": 43.8, "gear": 3, "rpm": 1786, "run": "after"}, {"t": 86, "kmh": 43.2, "gear": 3, "rpm": 1761, "run": "after"}, {"t": 91, "kmh": 42.6, "gear": 3, "rpm": 1737, "run": "after"}, {"t": 96, "kmh": 42.1, "gear": 3, "rpm": 1715, "run": "after"}, {"t": 101, "kmh": 41.6, "gear": 3, "rpm": 1695, "run": "after"}, {"t": 106, "kmh": 41.1, "gear": 3, "rpm": 1676, "run": "after"}, {"t": 111, "kmh": 40.6, "gear": 3, "rpm": 1656, "run": "after"}, {"t": 116, "kmh": 40.2, "gear": 3, "rpm": 1638, "run": "after"}]},
  "vconcat": [
    {"width": "container", "height": 180, "mark": {"type": "line", "point": true},
     "encoding": {"x": {"field": "t", "type": "quantitative", "title": "Time (s)"},
                  "y": {"field": "rpm", "type": "quantitative", "title": "Engine (rpm)"},
                  "color": {"field": "run", "type": "nominal", "title": null}}},
    {"width": "container", "height": 120, "mark": {"type": "line", "interpolate": "step-after"},
     "encoding": {"x": {"field": "t", "type": "quantitative", "title": "Time (s)"},
                  "y": {"field": "gear", "type": "quantitative", "title": "Gear", "scale": {"domain": [0, 4]}},
                  "color": {"field": "run", "type": "nominal", "title": null}}}
  ]
}
```

The semi tractor shifts like every other vehicle: its coupling breaks on a
windowed impulse and its mud flaps are out of the hull
([couplings](towing.md)), so the jackknife and the wall crash no longer
depend on the gear it is in.

**Differentials.** Each splits its input $T$ between sides $a$ and $b$:

$$
\text{open: } T_a = T_b = \tfrac{T}{2} \qquad
\text{LSD: } T_{a,b} = \tfrac{T}{2} \mp \mathrm{clamp}\!\Big(\frac{I(\omega_a - \omega_b)}{2\Delta t},\ \pm(T_p + k|T|)\Big) \qquad
\text{locking: } T_{a,b} = \tfrac{T}{2} \mp \frac{I(\omega_a - \omega_b)}{2\Delta t}
$$

The LSD moves torque toward the slower side, up to preload $T_p$ plus
$k|T|$. The locking diff cancels the speed difference each tick. The 4x4's
centre diff is open, and locking in low range.

**Power cell and heat.** Engine power $P = T_e\,\omega_e$ drains the cell,
$E \leftarrow E - P\,\Delta t$. Heat comes from the output and goes to the
cooling (playtest finding 10; it used to only add up, so the HUD bar went red
after a few minutes of any driving):

$$
H \leftarrow H + \Big(P\,h - \frac{H}{\tau}\Big)\Delta t, \qquad
H_\text{share} = \frac{H}{P_\text{rated}\,h\,\tau}
$$

with $h$ = `heat_per_kw` and $\tau$ = `cool_s` (60 s). $H$ settles at
$P\,h\,\tau$, so the share is 1 at sustained rated power, for any engine.
The HUD shows the share and turns red above 0.8. *Worked example:* the pickup
cruising at 20 kW settles at $20/106 = 0.19$; flat out at 106 kW it passes
0.8 after $-60\,\ln(1 - 0.8) = 97$ s. `tests/auto_shift.rs` reads at most
0.22 in two minutes at 40% throttle, and 0.6 after 70 s flat out.

An empty cell caps power at `limp_power_frac` (35%) of rated, so the vehicle
limps on and is never stranded. See [Power cell](../specs/power-cell.md).

*Worked example:* first gear at peak torque gives a wheel torque of
$210 \times 3.6 \times 4.1 \times 0.9 = 2{,}790$ N·m over four wheels. On
0.375 m tyres that is 7,440 N, about 5.0 m/s² on the 1,503 kg truck before
drag.

--8<-- "reference/generated/drivetrain-engines.md"

--8<-- "reference/generated/drivetrain-gearboxes.md"

--8<-- "reference/generated/drivetrain-diffs-cells.md"

**Drag** acts on the frame: $F = \tfrac12\rho\,C_dA\,v^2 + C_{rr}\,m g$
(`aero` in the vehicle file: $C_dA$ 1.45 m², $C_{rr}$ 0.015). Top speed is
where drag and rolling resistance absorb the engine's power. At 156 km/h
that is $0.6 \times 1.45 \times 43.4^3 + 0.015 \times 14{,}745 \times 43.4 \approx 79$ kW
at the wheels.

`test.pickup.accel`, the art pickup at full throttle on a 3 km road:

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "test.pickup.accel: speed, gear and engine speed",
  "width": "container",
  "height": 240,
  "data": {"values": [
{"t": 0.5, "kmh": 0.2, "rpm": 797, "gear": 1, "kw": 0.0, "charge": 20.000},
{"t": 1.0, "kmh": 1.2, "rpm": 3500, "gear": 1, "kw": 74.5, "charge": 19.994},
{"t": 1.5, "kmh": 8.7, "rpm": 3500, "gear": 1, "kw": 74.5, "charge": 19.983},
{"t": 2.0, "kmh": 16.3, "rpm": 3500, "gear": 1, "kw": 74.5, "charge": 19.973},
{"t": 2.5, "kmh": 23.9, "rpm": 3500, "gear": 1, "kw": 74.5, "charge": 19.963},
{"t": 3.0, "kmh": 30.4, "rpm": 4025, "gear": 1, "kw": 88.5, "charge": 19.951},
{"t": 3.5, "kmh": 36.3, "rpm": 4586, "gear": 1, "kw": 96.3, "charge": 19.939},
{"t": 4.0, "kmh": 41.9, "rpm": 5126, "gear": 1, "kw": 102.8, "charge": 19.925},
{"t": 4.5, "kmh": 47.3, "rpm": 5658, "gear": 1, "kw": 106.8, "charge": 19.910},
{"t": 5.0, "kmh": 52.3, "rpm": 6132, "gear": 1, "kw": 105.0, "charge": 19.895},
{"t": 5.5, "kmh": 54.9, "rpm": 6508, "gear": 2, "kw": 0.0, "charge": 19.885},
{"t": 6.0, "kmh": 58.0, "rpm": 5024, "gear": 2, "kw": 100.3, "charge": 19.875},
{"t": 6.5, "kmh": 62.7, "rpm": 3967, "gear": 2, "kw": 87.0, "charge": 19.863},
{"t": 7.0, "kmh": 66.8, "rpm": 4180, "gear": 2, "kw": 90.7, "charge": 19.851},
{"t": 7.5, "kmh": 70.6, "rpm": 4442, "gear": 2, "kw": 94.3, "charge": 19.838},
{"t": 8.0, "kmh": 74.5, "rpm": 4652, "gear": 2, "kw": 97.0, "charge": 19.824},
{"t": 8.5, "kmh": 78.1, "rpm": 4886, "gear": 2, "kw": 100.0, "charge": 19.811},
{"t": 9.0, "kmh": 81.7, "rpm": 5092, "gear": 2, "kw": 102.3, "charge": 19.797},
{"t": 9.5, "kmh": 85.1, "rpm": 5309, "gear": 2, "kw": 104.7, "charge": 19.782},
{"t": 10.0, "kmh": 88.5, "rpm": 5496, "gear": 2, "kw": 106.5, "charge": 19.768},
{"t": 10.5, "kmh": 91.6, "rpm": 5705, "gear": 2, "kw": 106.4, "charge": 19.753},
{"t": 11.0, "kmh": 94.6, "rpm": 5859, "gear": 2, "kw": 105.9, "charge": 19.738},
{"t": 11.5, "kmh": 96.6, "rpm": 6541, "gear": 3, "kw": 0.0, "charge": 19.724},
{"t": 12.0, "kmh": 97.0, "rpm": 5727, "gear": 3, "kw": 103.4, "charge": 19.716},
{"t": 12.5, "kmh": 100.2, "rpm": 4121, "gear": 3, "kw": 89.8, "charge": 19.703},
{"t": 13.0, "kmh": 102.2, "rpm": 4217, "gear": 3, "kw": 91.2, "charge": 19.691},
{"t": 13.5, "kmh": 104.2, "rpm": 4287, "gear": 3, "kw": 92.2, "charge": 19.678},
{"t": 14.0, "kmh": 106.2, "rpm": 4362, "gear": 3, "kw": 93.2, "charge": 19.665},
{"t": 14.5, "kmh": 108.0, "rpm": 4451, "gear": 3, "kw": 94.4, "charge": 19.652},
{"t": 15.0, "kmh": 109.8, "rpm": 4517, "gear": 3, "kw": 95.3, "charge": 19.639},
{"t": 15.5, "kmh": 111.7, "rpm": 4583, "gear": 3, "kw": 96.1, "charge": 19.626},
{"t": 16.0, "kmh": 113.4, "rpm": 4665, "gear": 3, "kw": 97.2, "charge": 19.612},
{"t": 16.5, "kmh": 115.0, "rpm": 4732, "gear": 3, "kw": 98.1, "charge": 19.599},
{"t": 17.0, "kmh": 116.7, "rpm": 4788, "gear": 3, "kw": 98.7, "charge": 19.585},
{"t": 17.5, "kmh": 118.3, "rpm": 4860, "gear": 3, "kw": 99.6, "charge": 19.571},
{"t": 18.0, "kmh": 119.8, "rpm": 4930, "gear": 3, "kw": 100.4, "charge": 19.557},
{"t": 18.5, "kmh": 121.4, "rpm": 4980, "gear": 3, "kw": 101.0, "charge": 19.543},
{"t": 19.0, "kmh": 122.9, "rpm": 5039, "gear": 3, "kw": 101.7, "charge": 19.529},
{"t": 19.5, "kmh": 124.3, "rpm": 5106, "gear": 3, "kw": 102.4, "charge": 19.515},
{"t": 20.0, "kmh": 125.6, "rpm": 5164, "gear": 3, "kw": 103.1, "charge": 19.501},
{"t": 20.5, "kmh": 127.0, "rpm": 5209, "gear": 3, "kw": 103.6, "charge": 19.487},
{"t": 21.0, "kmh": 128.4, "rpm": 5263, "gear": 3, "kw": 104.1, "charge": 19.472},
{"t": 21.5, "kmh": 129.7, "rpm": 5322, "gear": 3, "kw": 104.8, "charge": 19.458},
{"t": 22.0, "kmh": 130.9, "rpm": 5375, "gear": 3, "kw": 105.3, "charge": 19.443},
{"t": 22.5, "kmh": 132.1, "rpm": 5419, "gear": 3, "kw": 105.8, "charge": 19.428},
{"t": 23.0, "kmh": 133.4, "rpm": 5464, "gear": 3, "kw": 106.2, "charge": 19.414},
{"t": 23.5, "kmh": 134.5, "rpm": 5515, "gear": 3, "kw": 106.6, "charge": 19.399},
{"t": 24.0, "kmh": 135.6, "rpm": 5563, "gear": 3, "kw": 106.5, "charge": 19.384},
{"t": 24.5, "kmh": 136.7, "rpm": 5606, "gear": 3, "kw": 106.5, "charge": 19.369},
{"t": 25.0, "kmh": 137.7, "rpm": 5645, "gear": 3, "kw": 106.4, "charge": 19.354},
{"t": 25.5, "kmh": 138.7, "rpm": 5683, "gear": 3, "kw": 106.3, "charge": 19.340},
{"t": 26.0, "kmh": 139.7, "rpm": 5722, "gear": 3, "kw": 106.2, "charge": 19.325},
{"t": 26.5, "kmh": 140.6, "rpm": 5759, "gear": 3, "kw": 106.1, "charge": 19.310},
{"t": 27.0, "kmh": 141.4, "rpm": 5796, "gear": 3, "kw": 106.0, "charge": 19.295},
{"t": 27.5, "kmh": 142.3, "rpm": 5829, "gear": 3, "kw": 105.9, "charge": 19.281},
{"t": 28.0, "kmh": 143.1, "rpm": 5860, "gear": 3, "kw": 105.8, "charge": 19.266},
{"t": 28.5, "kmh": 143.8, "rpm": 5891, "gear": 3, "kw": 105.7, "charge": 19.251},
{"t": 29.0, "kmh": 144.6, "rpm": 5920, "gear": 3, "kw": 105.6, "charge": 19.237},
{"t": 29.5, "kmh": 145.3, "rpm": 5949, "gear": 3, "kw": 105.5, "charge": 19.222},
{"t": 30.0, "kmh": 145.9, "rpm": 5976, "gear": 3, "kw": 105.4, "charge": 19.207},
{"t": 30.5, "kmh": 144.7, "rpm": 6475, "gear": 4, "kw": 0.0, "charge": 19.200},
{"t": 31.0, "kmh": 145.7, "rpm": 4256, "gear": 4, "kw": 91.7, "charge": 19.186},
{"t": 31.5, "kmh": 146.0, "rpm": 4266, "gear": 4, "kw": 91.8, "charge": 19.173},
{"t": 32.0, "kmh": 146.3, "rpm": 4277, "gear": 4, "kw": 92.0, "charge": 19.161},
{"t": 32.5, "kmh": 146.6, "rpm": 4286, "gear": 4, "kw": 92.1, "charge": 19.148},
{"t": 33.0, "kmh": 146.9, "rpm": 4295, "gear": 4, "kw": 92.2, "charge": 19.135},
{"t": 33.5, "kmh": 147.2, "rpm": 4302, "gear": 4, "kw": 92.3, "charge": 19.122},
{"t": 34.0, "kmh": 147.5, "rpm": 4309, "gear": 4, "kw": 92.4, "charge": 19.109},
{"t": 34.5, "kmh": 147.8, "rpm": 4317, "gear": 4, "kw": 92.6, "charge": 19.097},
{"t": 35.0, "kmh": 148.1, "rpm": 4326, "gear": 4, "kw": 92.7, "charge": 19.084},
{"t": 35.5, "kmh": 148.3, "rpm": 4334, "gear": 4, "kw": 92.8, "charge": 19.071},
{"t": 36.0, "kmh": 148.6, "rpm": 4341, "gear": 4, "kw": 92.9, "charge": 19.058},
{"t": 36.5, "kmh": 148.8, "rpm": 4349, "gear": 4, "kw": 93.0, "charge": 19.045},
{"t": 37.0, "kmh": 149.1, "rpm": 4355, "gear": 4, "kw": 93.1, "charge": 19.032},
{"t": 37.5, "kmh": 149.3, "rpm": 4361, "gear": 4, "kw": 93.2, "charge": 19.019},
{"t": 38.0, "kmh": 149.5, "rpm": 4369, "gear": 4, "kw": 93.3, "charge": 19.006},
{"t": 38.5, "kmh": 149.8, "rpm": 4376, "gear": 4, "kw": 93.4, "charge": 18.993},
{"t": 39.0, "kmh": 150.0, "rpm": 4381, "gear": 4, "kw": 93.4, "charge": 18.980},
{"t": 39.5, "kmh": 150.2, "rpm": 4388, "gear": 4, "kw": 93.5, "charge": 18.967},
{"t": 40.0, "kmh": 150.4, "rpm": 4394, "gear": 4, "kw": 93.6, "charge": 18.954},
{"t": 40.5, "kmh": 150.6, "rpm": 4399, "gear": 4, "kw": 93.7, "charge": 18.941},
{"t": 41.0, "kmh": 150.8, "rpm": 4405, "gear": 4, "kw": 93.8, "charge": 18.928},
{"t": 41.5, "kmh": 151.0, "rpm": 4410, "gear": 4, "kw": 93.8, "charge": 18.915},
{"t": 42.0, "kmh": 151.2, "rpm": 4415, "gear": 4, "kw": 93.9, "charge": 18.902},
{"t": 42.5, "kmh": 151.3, "rpm": 4422, "gear": 4, "kw": 94.0, "charge": 18.889},
{"t": 43.0, "kmh": 151.5, "rpm": 4425, "gear": 4, "kw": 94.0, "charge": 18.876},
{"t": 43.5, "kmh": 151.7, "rpm": 4431, "gear": 4, "kw": 94.1, "charge": 18.863},
{"t": 44.0, "kmh": 151.9, "rpm": 4436, "gear": 4, "kw": 94.2, "charge": 18.850},
{"t": 44.5, "kmh": 152.0, "rpm": 4439, "gear": 4, "kw": 94.2, "charge": 18.837},
{"t": 45.0, "kmh": 152.2, "rpm": 4444, "gear": 4, "kw": 94.3, "charge": 18.824},
{"t": 45.5, "kmh": 152.3, "rpm": 4449, "gear": 4, "kw": 94.4, "charge": 18.811},
{"t": 46.0, "kmh": 152.5, "rpm": 4453, "gear": 4, "kw": 94.4, "charge": 18.798},
{"t": 46.5, "kmh": 152.6, "rpm": 4458, "gear": 4, "kw": 94.5, "charge": 18.785},
{"t": 47.0, "kmh": 152.7, "rpm": 4461, "gear": 4, "kw": 94.5, "charge": 18.771},
{"t": 47.5, "kmh": 152.9, "rpm": 4465, "gear": 4, "kw": 94.6, "charge": 18.758},
{"t": 48.0, "kmh": 153.0, "rpm": 4469, "gear": 4, "kw": 94.6, "charge": 18.745},
{"t": 48.5, "kmh": 153.1, "rpm": 4473, "gear": 4, "kw": 94.7, "charge": 18.732},
{"t": 49.0, "kmh": 153.3, "rpm": 4476, "gear": 4, "kw": 94.7, "charge": 18.719},
{"t": 49.5, "kmh": 153.4, "rpm": 4480, "gear": 4, "kw": 94.8, "charge": 18.706},
{"t": 50.0, "kmh": 153.5, "rpm": 4484, "gear": 4, "kw": 94.8, "charge": 18.692},
{"t": 50.5, "kmh": 153.6, "rpm": 4486, "gear": 4, "kw": 94.9, "charge": 18.679},
{"t": 51.0, "kmh": 153.7, "rpm": 4489, "gear": 4, "kw": 94.9, "charge": 18.666},
{"t": 51.5, "kmh": 153.8, "rpm": 4493, "gear": 4, "kw": 94.9, "charge": 18.653},
{"t": 52.0, "kmh": 153.9, "rpm": 4496, "gear": 4, "kw": 95.0, "charge": 18.640},
{"t": 52.5, "kmh": 154.0, "rpm": 4499, "gear": 4, "kw": 95.0, "charge": 18.627},
{"t": 53.0, "kmh": 154.1, "rpm": 4501, "gear": 4, "kw": 95.0, "charge": 18.613},
{"t": 53.5, "kmh": 154.2, "rpm": 4504, "gear": 4, "kw": 95.1, "charge": 18.600},
{"t": 54.0, "kmh": 154.3, "rpm": 4507, "gear": 4, "kw": 95.1, "charge": 18.587},
{"t": 54.5, "kmh": 154.4, "rpm": 4509, "gear": 4, "kw": 95.2, "charge": 18.574},
{"t": 55.0, "kmh": 154.5, "rpm": 4512, "gear": 4, "kw": 95.2, "charge": 18.561},
{"t": 55.5, "kmh": 154.6, "rpm": 4514, "gear": 4, "kw": 95.2, "charge": 18.547},
{"t": 56.0, "kmh": 154.6, "rpm": 4517, "gear": 4, "kw": 95.3, "charge": 18.534},
{"t": 56.5, "kmh": 154.7, "rpm": 4519, "gear": 4, "kw": 95.3, "charge": 18.521},
{"t": 57.0, "kmh": 154.8, "rpm": 4521, "gear": 4, "kw": 95.3, "charge": 18.508},
{"t": 57.5, "kmh": 154.9, "rpm": 4524, "gear": 4, "kw": 95.4, "charge": 18.494},
{"t": 58.0, "kmh": 155.0, "rpm": 4525, "gear": 4, "kw": 95.4, "charge": 18.481},
{"t": 58.5, "kmh": 155.0, "rpm": 4528, "gear": 4, "kw": 95.4, "charge": 18.468},
{"t": 59.0, "kmh": 155.1, "rpm": 4529, "gear": 4, "kw": 95.4, "charge": 18.455},
{"t": 59.5, "kmh": 155.2, "rpm": 4531, "gear": 4, "kw": 95.5, "charge": 18.441},
{"t": 60.0, "kmh": 155.2, "rpm": 4534, "gear": 4, "kw": 95.5, "charge": 18.428},
{"t": 60.5, "kmh": 155.3, "rpm": 4534, "gear": 4, "kw": 95.5, "charge": 18.415},
{"t": 61.0, "kmh": 155.4, "rpm": 4537, "gear": 4, "kw": 95.5, "charge": 18.402},
{"t": 61.5, "kmh": 155.4, "rpm": 4539, "gear": 4, "kw": 95.6, "charge": 18.388},
{"t": 62.0, "kmh": 155.5, "rpm": 4540, "gear": 4, "kw": 95.6, "charge": 18.375},
{"t": 62.5, "kmh": 155.5, "rpm": 4542, "gear": 4, "kw": 95.6, "charge": 18.362},
{"t": 63.0, "kmh": 155.6, "rpm": 4544, "gear": 4, "kw": 95.6, "charge": 18.348},
{"t": 63.5, "kmh": 155.6, "rpm": 4546, "gear": 4, "kw": 95.6, "charge": 18.335},
{"t": 64.0, "kmh": 155.7, "rpm": 4546, "gear": 4, "kw": 95.6, "charge": 18.322},
{"t": 64.5, "kmh": 155.7, "rpm": 4549, "gear": 4, "kw": 95.7, "charge": 18.309},
{"t": 65.0, "kmh": 155.8, "rpm": 4548, "gear": 4, "kw": 95.7, "charge": 18.295},
{"t": 65.5, "kmh": 155.8, "rpm": 4552, "gear": 4, "kw": 95.7, "charge": 18.282},
{"t": 66.0, "kmh": 155.9, "rpm": 4552, "gear": 4, "kw": 95.7, "charge": 18.269},
{"t": 66.5, "kmh": 155.9, "rpm": 4554, "gear": 4, "kw": 95.8, "charge": 18.256},
{"t": 67.0, "kmh": 156.0, "rpm": 4555, "gear": 4, "kw": 95.8, "charge": 18.242},
{"t": 67.5, "kmh": 156.0, "rpm": 4556, "gear": 4, "kw": 95.8, "charge": 18.229},
{"t": 68.0, "kmh": 156.0, "rpm": 4557, "gear": 4, "kw": 95.8, "charge": 18.216},
{"t": 68.5, "kmh": 156.1, "rpm": 4558, "gear": 4, "kw": 95.8, "charge": 18.202},
{"t": 69.0, "kmh": 156.1, "rpm": 4559, "gear": 4, "kw": 95.8, "charge": 18.189},
{"t": 69.5, "kmh": 156.2, "rpm": 4560, "gear": 4, "kw": 95.8, "charge": 18.176},
{"t": 70.0, "kmh": 156.2, "rpm": 4563, "gear": 4, "kw": 95.9, "charge": 18.162}
  ]},
  "layer": [
    {"mark": {"type": "line", "color": "#2f6db5", "tooltip": true},
     "encoding": {"x": {"field": "t", "type": "quantitative", "title": "Time (s)"},
                  "y": {"field": "kmh", "type": "quantitative", "title": "Speed (km/h)"}}},
    {"mark": {"type": "line", "color": "#d9822b", "interpolate": "step-after", "tooltip": true},
     "encoding": {"x": {"field": "t", "type": "quantitative"},
                  "y": {"field": "gear", "type": "quantitative", "title": "Gear"}}}
  ],
  "resolve": {"scale": {"y": "independent"}}
}
```

| Check (FATE-24) | Requirement | Result |
| --- | --- | --- |
| 0–100 km/h, stock pickup | 10–12 s | **11.95 s** |
| Top speed | 150–165 km/h | **156 km/h** (4th gear, drag-limited) |
| Drivetrain step cost | ≤ 5 µs per vehicle | **0.12 µs** (release, M1 Pro) |
| Unit tests | curve, shift points, open split, LSD lock, locking ω within 1%, drained cell ≤ 35% | all pass (`fate-sim` `drivetrain::tests`) |

??? warning "Differences from Plane (spec 06b §3, FATE-24)"
    - **Once per tick, not per substep.** The clutch is locked or slipping
      with a dead-beat limit (06b's clamp with an infinitely stiff $k_c$),
      which keeps a 60 Hz step stable.
    - **The auto-clutch holds a launch speed** while it slips, so the truck
      pulls away instead of bogging down: `launch_rpm` (3,500) with the
      throttle shut, and from just over idle to `launch_rpm` with the
      throttle under power, when pulling away only.
    - **Auto shifting** reads the slowest wheel, holds a gear for 1 s, and
      shifts up at a point that follows the throttle (`upshift_light` 0.30
      to `upshift_full` 0.92 of the redline); down only into a gear it would
      not leave again at once.
    - **The engine cools** (`cool_s`, 60 s), and the HUD shows heat as a
      share of where sustained rated power settles.
    - **Gearbox fields** `clutch_max_nm`, `clutch_engage_s`, `low_range` and
      `launch_rpm` are added.
    - **Drag** (`aero`) is added: without it, top speed would be the
      redline speed in 5th (280 km/h).
    - **Rated power** comes from the curve: 106 kW (06b: about 95 kW).
    - **The cell file** is `battery_lead_acid.ron` (Plane: `battery_leadacid.ron`),
      which predates this item.
    - **The scenarios** hold their target speed with a `SpeedGovernor`,
      because throttle no longer caps speed. The mud hill uses low range.

## Suspension and stability

FATE-23 (spec 06b §2) makes the pickup drivable. The tuning numbers and
their formulas are in the [tuning guide](../guides/tuning-vehicles.md).

```mermaid
flowchart LR
  in["InputFrame (player 0)"] --> vc["VehicleController<br/>throttle, brake, steer, handbrake"]
  vc --> st["steering: rate limit,<br/>speed-sensitive lock,<br/>PI hold per front hub,<br/>soft hold when centred"]
  vc --> dr["temporary drive: motor torque,<br/>speed-cap fade,<br/>brake and handbrake"]
  tm["tyre model (FATE-25)<br/>Fx, Fy, Mz per wheel"] --> step
  ar["anti-roll bars:<br/>τ = k(θl − θr)"] --> step
  st --> step["PhysicsWorld::step<br/>(2 × 2 substeps)"]
  dr --> step
  step --> ib["impact_breakage<br/>(frame or bed contact → panels off)"]
  ib --> dbp["detach_broken_parts → debris"]
```

The 25 bodies and 28 joints from FATE-22 make up the suspension:

- each corner has a trailing arm on a revolute joint and a spring link from
  the frame to the arm's hub end;
- the front hubs steer on revolute joints with a motor;
- each wheel spins on a revolute joint with a motor.

The game side (`fate_game::vehicle`) adds the controller, anti-roll torques
and impact breakage. The stability rules are applied as data:

- **Mass conditioning (FATE-101, FATE-107).** Arms are 20 kg and hubs 14 kg,
  and the frame carries the rest of the 1,503 kg total. Hubs, arms and wheels
  have inertia ×4. The largest joint mass ratio is 46:1. FATE-101 used
  40 kg and 30 kg; with the impact solver boost the lighter corners keep the
  crash sweep under 1 mm, and they keep the wheels on the ground over bumps.
- **Multibody.** The hub → wheel spin joint is reduced-coordinate. Making the
  whole chain multibody halves the jump error again, but costs 0.35 ms a step
  against the 0.25 ms budget.
- **Wheels collide as spheres** of the tyre radius and draw as tread
  cylinders. Rapier's cylinder-on-box contact made cylinder wheels hop above
  about 20 m/s; spheres roll smoothly to top speed. Since FATE-25 the
  spheres have zero friction (`FrictionCombine::Min`), so they only hold the
  wheel up, and the [tyre model](#tyre-model) supplies all grip.
- **Collision filtering.** Attached panels ignore terrain and vehicle bodies.
  Hidden parts are mass-only.
- **Impact solver boost** ([ADR 0005](../adr/0005-impact-solver-boost.md),
  FATE-106). A look-ahead box cast, a hard contact or a sudden Δv raises the
  vehicle's joints to 2 extra solver iterations for 30 ticks, through
  `PhysicsWorld::set_extra_solver_iterations`. The 80 km/h crash then stays
  at or under 1.4 mm across a ten-variant tuning sweep; before, it was
  bimodal at 1–59 mm. Steady driving costs the same.
- **Cost.** One pickup steps in 0.246 ms (p50, M1 Pro, release, including the
  ground and ECS systems), against a 0.25 ms budget. The FATE-107 suspension
  and steering add nothing measurable on flat ground.

### Steering geometry (FATE-107)

Each front hub has its own steering target, so the two wheels can follow
Ackermann geometry. The commanded mean angle $\delta$ (after the rate limit
and the speed-sensitive lock) is turned into an inner and an outer angle that
put both wheels square to radii from one centre on the rear axle line:

$$
\cot\delta_o - \cot\delta_i = \frac{T}{L},\qquad
R = \frac{L}{\tan\delta},\quad
\delta_i = \arctan\frac{L}{R - T/2},\quad
\delta_o = \arctan\frac{L}{R + T/2}
$$

$L$ is the wheelbase from the steering axes to the rear wheel centres and $T$
the kingpin track; both are measured at assembly. `ackermann_pct` blends from
parallel steering (0%, both wheels at $\delta$) toward full Ackermann (100%):
$\delta_{i,o}' = \delta + p\,(\delta_{i,o} - \delta)$. Negative values give
anti-Ackermann.

*Worked example:* the art pickup has $L = 3.081$ m and $T = 1.297$ m. At full
lock when stopped, $\delta = 0.6$ rad:

- $R = 3.081 / \tan 0.6 = 4.512$ m;
- $\delta_i = \arctan(3.081 / 3.864) = 38.6°$ and $\delta_o = \arctan(3.081 / 5.161) = 30.8°$;
- check: $\cot 30.8° - \cot 38.6° = 1.675 - 1.254 = 0.421 = T/L$.

The steering hinges allow ±0.75 rad (43°), so the inner wheel never reaches
its stop.

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "Front wheel angles against the mean steering angle, full Ackermann and parallel, L 3.081 m, T 1.297 m", "width": "container", "height": 240, "data": {"values": [{"mean_deg": 0.0, "wheel": "inner (100%)", "deg": 0.0}, {"mean_deg": 0.0, "wheel": "outer (100%)", "deg": 0.0}, {"mean_deg": 0.0, "wheel": "both (0%, parallel)", "deg": 0.0}, {"mean_deg": 2.86, "wheel": "inner (100%)", "deg": 2.9}, {"mean_deg": 2.86, "wheel": "outer (100%)", "deg": 2.83}, {"mean_deg": 2.86, "wheel": "both (0%, parallel)", "deg": 2.86}, {"mean_deg": 5.73, "wheel": "inner (100%)", "deg": 5.85}, {"mean_deg": 5.73, "wheel": "outer (100%)", "deg": 5.61}, {"mean_deg": 5.73, "wheel": "both (0%, parallel)", "deg": 5.73}, {"mean_deg": 8.59, "wheel": "inner (100%)", "deg": 8.87}, {"mean_deg": 8.59, "wheel": "outer (100%)", "deg": 8.33}, {"mean_deg": 8.59, "wheel": "both (0%, parallel)", "deg": 8.59}, {"mean_deg": 11.46, "wheel": "inner (100%)", "deg": 11.96}, {"mean_deg": 11.46, "wheel": "outer (100%)", "deg": 11.0}, {"mean_deg": 11.46, "wheel": "both (0%, parallel)", "deg": 11.46}, {"mean_deg": 14.32, "wheel": "inner (100%)", "deg": 15.1}, {"mean_deg": 14.32, "wheel": "outer (100%)", "deg": 13.62}, {"mean_deg": 14.32, "wheel": "both (0%, parallel)", "deg": 14.32}, {"mean_deg": 17.19, "wheel": "inner (100%)", "deg": 18.31}, {"mean_deg": 17.19, "wheel": "outer (100%)", "deg": 16.19}, {"mean_deg": 17.19, "wheel": "both (0%, parallel)", "deg": 17.19}, {"mean_deg": 20.05, "wheel": "inner (100%)", "deg": 21.57}, {"mean_deg": 20.05, "wheel": "outer (100%)", "deg": 18.73}, {"mean_deg": 20.05, "wheel": "both (0%, parallel)", "deg": 20.05}, {"mean_deg": 22.92, "wheel": "inner (100%)", "deg": 24.9}, {"mean_deg": 22.92, "wheel": "outer (100%)", "deg": 21.22}, {"mean_deg": 22.92, "wheel": "both (0%, parallel)", "deg": 22.92}, {"mean_deg": 25.78, "wheel": "inner (100%)", "deg": 28.27}, {"mean_deg": 25.78, "wheel": "outer (100%)", "deg": 23.68}, {"mean_deg": 25.78, "wheel": "both (0%, parallel)", "deg": 25.78}, {"mean_deg": 28.65, "wheel": "inner (100%)", "deg": 31.69}, {"mean_deg": 28.65, "wheel": "outer (100%)", "deg": 26.1}, {"mean_deg": 28.65, "wheel": "both (0%, parallel)", "deg": 28.65}, {"mean_deg": 31.51, "wheel": "inner (100%)", "deg": 35.14}, {"mean_deg": 31.51, "wheel": "outer (100%)", "deg": 28.5}, {"mean_deg": 31.51, "wheel": "both (0%, parallel)", "deg": 31.51}, {"mean_deg": 34.38, "wheel": "inner (100%)", "deg": 38.63}, {"mean_deg": 34.38, "wheel": "outer (100%)", "deg": 30.88}, {"mean_deg": 34.38, "wheel": "both (0%, parallel)", "deg": 34.38}]}, "mark": {"type": "line", "point": true, "tooltip": true}, "encoding": {"x": {"field": "mean_deg", "type": "quantitative", "title": "Mean steering angle δ (°)"}, "y": {"field": "deg", "type": "quantitative", "title": "Wheel angle (°)"}, "color": {"field": "wheel", "type": "nominal", "title": null}}}
```

**Alignment** (`VehicleDef::alignment`) is applied when the vehicle is assembled:

- **Toe and camber** turn each wheel's spin axis (and the wheel body, about
  its hub anchor): toe about the vertical, then camber about the forward axis.
  The pickup has 0.1° toe-in and −0.5° camber at the front, and 0.15° toe-in
  at the rear.
- **Caster and kingpin inclination** tilt the steering hinges at the
  `ANCHOR_steer_*` anchors: the axis is
  $\hat a = \operatorname{norm}(-s\tan\sigma,\ 1,\ \tan\nu)$ in vehicle space, with
  $s = +1$ on the right. Steering about a tilted axis also leans the wheel, so
  an outer wheel gains negative camber in a turn. The steering loop measures
  each hub's angle as the twist of its rotation about that axis,
  $\theta = 2\,\operatorname{atan2}(\mathbf q_{xyz}\cdot\hat a,\ q_w)$.
- **Ride height.** Each spring link's rest length includes the compression
  that carries the static corner load, $k\,c\,(1 + p\,c) = W$, so the arms
  sit level at ride height and caster is what the data says. The art body
  sits at its modelled height instead of sagging 8 cm.

**Bump steer** adds `bump_steer_rad_per_m` × wheel travel from ride height to
each front wheel's target, steering a compressed wheel outward (0.02 rad/m:
0.1° at 9 cm of bump).

**Steering damper.** A torque $-c\,\omega_\text{rel}$ about each steering axis
(`damper_nms_rad`, 200 N·m·s/rad) acts between hub and arm. With the hold
eased off around centre, the front wheels otherwise shimmied ±2.4° at about
4 Hz at 90 km/h: the hold torque saturates against the drive force at the
0.23 m scrub radius, which leaves a limit cycle. The art model's steering
axis sits well inboard of the wheel, hence the large scrub radius.

**Self-aligning trail.** `caster_trail_m` is the total mechanical trail. 8° of
caster at the 0.4 m wheel centre gives $r\tan\nu = 0.056$ m; a kingpin offset
makes up the rest of 0.13 m, chosen so that the hands-off straight test
drifts 0.19 m over 500 m (limit 0.5 m).

**Turn circle** (`test.pickup.turn_circle`, full lock left at 2.5 m/s). With
full Ackermann both front tyres roll with 0.6° of slip; parallel steering
makes them fight at 2.0° and 3.7°. The frame's path is 10.6 m across.

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "test.pickup.turn_circle: mean front slip angle at full lock and 2.5 m/s against the Ackermann percentage", "width": "container", "height": 240, "data": {"values": [{"pct": -50.0, "wheel": "front left (inner)", "deg": 2.646}, {"pct": -50.0, "wheel": "front right (outer)", "deg": 5.656}, {"pct": 0.0, "wheel": "front left (inner)", "deg": 2.005}, {"pct": 0.0, "wheel": "front right (outer)", "deg": 3.701}, {"pct": 25.0, "wheel": "front left (inner)", "deg": 1.547}, {"pct": 25.0, "wheel": "front right (outer)", "deg": 2.814}, {"pct": 50.0, "wheel": "front left (inner)", "deg": 0.858}, {"pct": 50.0, "wheel": "front right (outer)", "deg": 2.076}, {"pct": 75.0, "wheel": "front left (inner)", "deg": 0.135}, {"pct": 75.0, "wheel": "front right (outer)", "deg": 1.351}, {"pct": 100.0, "wheel": "front left (inner)", "deg": 0.599}, {"pct": 100.0, "wheel": "front right (outer)", "deg": 0.631}, {"pct": 125.0, "wheel": "front left (inner)", "deg": 1.342}, {"pct": 125.0, "wheel": "front right (outer)", "deg": 0.083}]}, "layer": [{"mark": {"type": "line", "point": true, "tooltip": true}, "encoding": {"x": {"field": "pct", "type": "quantitative", "title": "Ackermann (%)"}, "y": {"field": "deg", "type": "quantitative", "title": "Front slip angle (°)"}, "color": {"field": "wheel", "type": "nominal", "title": null}}}, {"mark": {"type": "rule", "strokeDash": [4, 4], "color": "#c0392b"}, "encoding": {"y": {"datum": 1}}}]}
```

![Full-lock turn, test.pickup.turn_circle, native client](../assets/img/fate-107/turn.gif)

### Suspension feel (FATE-107)

Each corner's spring link stays a solver joint, so it stays implicit and
stable at any rate. Once per tick, before the tyres, the game measures the
link's compression $c$ (from its rest length) and compression speed $v$, and
re-linearises the joint through `PhysicsWorld::set_spring`:

$$
F_s(c) = k\,c\,(1 + p\,c^+) + k_b\,\big((c - c_b)^+\big)^2 - k_d\,\big((-c - d)^+\big)^2,
\qquad x^+ = \max(x, 0)
$$

$$
k_t = \frac{dF_s}{dc},\qquad
\text{rest}' = L + \frac{F_s}{k_t},\qquad
c_\text{eff} = \frac{F_d(v)}{v}
$$

so the joint's force $k_t\,(\text{rest}' - L) - c_\text{eff}\,\dot L$ equals the
progressive spring, the bump stop ($c_b$, `bump_stop_at_m`), the droop stop
($d$, `droop_at_m`) and the damper at this length, with the slope right for
the substeps. The damper has two rates each way:

$$
F_d(v) = \operatorname{sign}(v)\begin{cases}
c_\text{low}\,|v| & |v| \le v_\text{knee}\\
c_\text{low}\,v_\text{knee} + c_\text{high}\,(|v| - v_\text{knee}) & |v| > v_\text{knee}
\end{cases}
$$

with the bump rates for $v > 0$ and the rebound rates for $v < 0$.

*Worked example (front corner):* $k = 28$ kN/m, $p = 1$ /m, ride at
$c = 0.119$ m, the bump stop touching at $c_b = 0.254$ m with
$k_b = 2.5 \times 10^7$ N/m². At $c = 0.270$ m, 1.6 cm into the stop:

- spring: $28{,}000 \times 0.270 \times 1.270 = 9{,}601$ N;
- bump stop: $2.5\times10^7 \times 0.016^2 = 6{,}400$ N, so $F_s = 16.0$ kN;
- $k_t = 28{,}000 \times 1.54 + 2 \times 2.5\times10^7 \times 0.016 = 843$ kN/m;
- in bump at 0.3 m/s the damper adds $3{,}000 \times 0.15 + 1{,}500 \times 0.15 = 675$ N,
  so $c_\text{eff} = 2{,}250$ N·s/m.

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "Damper force against compression speed (bump positive), front and rear", "width": "container", "height": 240, "data": {"values": [{"v": -1.0, "axle": "front", "n": -2800}, {"v": -1.0, "axle": "rear", "n": -1895}, {"v": -0.95, "axle": "front", "n": -2675}, {"v": -0.95, "axle": "rear", "n": -1810}, {"v": -0.9, "axle": "front", "n": -2550}, {"v": -0.9, "axle": "rear", "n": -1725}, {"v": -0.85, "axle": "front", "n": -2425}, {"v": -0.85, "axle": "rear", "n": -1640}, {"v": -0.8, "axle": "front", "n": -2300}, {"v": -0.8, "axle": "rear", "n": -1555}, {"v": -0.75, "axle": "front", "n": -2175}, {"v": -0.75, "axle": "rear", "n": -1470}, {"v": -0.7, "axle": "front", "n": -2050}, {"v": -0.7, "axle": "rear", "n": -1385}, {"v": -0.65, "axle": "front", "n": -1925}, {"v": -0.65, "axle": "rear", "n": -1300}, {"v": -0.6, "axle": "front", "n": -1800}, {"v": -0.6, "axle": "rear", "n": -1215}, {"v": -0.55, "axle": "front", "n": -1675}, {"v": -0.55, "axle": "rear", "n": -1130}, {"v": -0.5, "axle": "front", "n": -1550}, {"v": -0.5, "axle": "rear", "n": -1045}, {"v": -0.45, "axle": "front", "n": -1425}, {"v": -0.45, "axle": "rear", "n": -960}, {"v": -0.4, "axle": "front", "n": -1300}, {"v": -0.4, "axle": "rear", "n": -875}, {"v": -0.35, "axle": "front", "n": -1175}, {"v": -0.35, "axle": "rear", "n": -790}, {"v": -0.3, "axle": "front", "n": -1050}, {"v": -0.3, "axle": "rear", "n": -705}, {"v": -0.25, "axle": "front", "n": -925}, {"v": -0.25, "axle": "rear", "n": -620}, {"v": -0.2, "axle": "front", "n": -800}, {"v": -0.2, "axle": "rear", "n": -535}, {"v": -0.15, "axle": "front", "n": -675}, {"v": -0.15, "axle": "rear", "n": -450}, {"v": -0.1, "axle": "front", "n": -450}, {"v": -0.1, "axle": "rear", "n": -300}, {"v": -0.05, "axle": "front", "n": -225}, {"v": -0.05, "axle": "rear", "n": -150}, {"v": 0.0, "axle": "front", "n": 0}, {"v": 0.0, "axle": "rear", "n": 0}, {"v": 0.05, "axle": "front", "n": 150}, {"v": 0.05, "axle": "rear", "n": 100}, {"v": 0.1, "axle": "front", "n": 300}, {"v": 0.1, "axle": "rear", "n": 200}, {"v": 0.15, "axle": "front", "n": 450}, {"v": 0.15, "axle": "rear", "n": 300}, {"v": 0.2, "axle": "front", "n": 525}, {"v": 0.2, "axle": "rear", "n": 350}, {"v": 0.25, "axle": "front", "n": 600}, {"v": 0.25, "axle": "rear", "n": 400}, {"v": 0.3, "axle": "front", "n": 675}, {"v": 0.3, "axle": "rear", "n": 450}, {"v": 0.35, "axle": "front", "n": 750}, {"v": 0.35, "axle": "rear", "n": 500}, {"v": 0.4, "axle": "front", "n": 825}, {"v": 0.4, "axle": "rear", "n": 550}, {"v": 0.45, "axle": "front", "n": 900}, {"v": 0.45, "axle": "rear", "n": 600}, {"v": 0.5, "axle": "front", "n": 975}, {"v": 0.5, "axle": "rear", "n": 650}, {"v": 0.55, "axle": "front", "n": 1050}, {"v": 0.55, "axle": "rear", "n": 700}, {"v": 0.6, "axle": "front", "n": 1125}, {"v": 0.6, "axle": "rear", "n": 750}, {"v": 0.65, "axle": "front", "n": 1200}, {"v": 0.65, "axle": "rear", "n": 800}, {"v": 0.7, "axle": "front", "n": 1275}, {"v": 0.7, "axle": "rear", "n": 850}, {"v": 0.75, "axle": "front", "n": 1350}, {"v": 0.75, "axle": "rear", "n": 900}, {"v": 0.8, "axle": "front", "n": 1425}, {"v": 0.8, "axle": "rear", "n": 950}, {"v": 0.85, "axle": "front", "n": 1500}, {"v": 0.85, "axle": "rear", "n": 1000}, {"v": 0.9, "axle": "front", "n": 1575}, {"v": 0.9, "axle": "rear", "n": 1050}, {"v": 0.95, "axle": "front", "n": 1650}, {"v": 0.95, "axle": "rear", "n": 1100}, {"v": 1.0, "axle": "front", "n": 1725}, {"v": 1.0, "axle": "rear", "n": 1150}]}, "mark": {"type": "line", "tooltip": true}, "encoding": {"x": {"field": "v", "type": "quantitative", "title": "Compression speed (m/s, bump +)"}, "y": {"field": "n", "type": "quantitative", "title": "Damper force (N)"}, "color": {"field": "axle", "type": "nominal", "title": null}}}
```
```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "Spring and end-stop force against compression from the spring's rest length; ride at 0.119 m front, 0.094 m rear", "width": "container", "height": 240, "data": {"values": [{"c": -0.065, "axle": "front (k 28 kN/m)", "kn": -40.43}, {"c": -0.065, "axle": "rear (k 22 kN/m)", "kn": -6.19}, {"c": -0.0585, "axle": "front (k 28 kN/m)", "kn": -28.53}, {"c": -0.0585, "axle": "rear (k 22 kN/m)", "kn": -2.62}, {"c": -0.052, "axle": "front (k 28 kN/m)", "kn": -18.75}, {"c": -0.052, "axle": "rear (k 22 kN/m)", "kn": -1.16}, {"c": -0.0455, "axle": "front (k 28 kN/m)", "kn": -11.08}, {"c": -0.0455, "axle": "rear (k 22 kN/m)", "kn": -1.0}, {"c": -0.039, "axle": "front (k 28 kN/m)", "kn": -5.51}, {"c": -0.039, "axle": "rear (k 22 kN/m)", "kn": -0.86}, {"c": -0.0325, "axle": "front (k 28 kN/m)", "kn": -2.07}, {"c": -0.0325, "axle": "rear (k 22 kN/m)", "kn": -0.71}, {"c": -0.026, "axle": "front (k 28 kN/m)", "kn": -0.73}, {"c": -0.026, "axle": "rear (k 22 kN/m)", "kn": -0.57}, {"c": -0.0195, "axle": "front (k 28 kN/m)", "kn": -0.55}, {"c": -0.0195, "axle": "rear (k 22 kN/m)", "kn": -0.43}, {"c": -0.013, "axle": "front (k 28 kN/m)", "kn": -0.36}, {"c": -0.013, "axle": "rear (k 22 kN/m)", "kn": -0.29}, {"c": -0.0065, "axle": "front (k 28 kN/m)", "kn": -0.18}, {"c": -0.0065, "axle": "rear (k 22 kN/m)", "kn": -0.14}, {"c": 0.0, "axle": "front (k 28 kN/m)", "kn": 0.0}, {"c": 0.0, "axle": "rear (k 22 kN/m)", "kn": 0.0}, {"c": 0.0065, "axle": "front (k 28 kN/m)", "kn": 0.18}, {"c": 0.0065, "axle": "rear (k 22 kN/m)", "kn": 0.14}, {"c": 0.013, "axle": "front (k 28 kN/m)", "kn": 0.37}, {"c": 0.013, "axle": "rear (k 22 kN/m)", "kn": 0.29}, {"c": 0.0195, "axle": "front (k 28 kN/m)", "kn": 0.56}, {"c": 0.0195, "axle": "rear (k 22 kN/m)", "kn": 0.44}, {"c": 0.026, "axle": "front (k 28 kN/m)", "kn": 0.75}, {"c": 0.026, "axle": "rear (k 22 kN/m)", "kn": 0.59}, {"c": 0.0325, "axle": "front (k 28 kN/m)", "kn": 0.94}, {"c": 0.0325, "axle": "rear (k 22 kN/m)", "kn": 0.74}, {"c": 0.039, "axle": "front (k 28 kN/m)", "kn": 1.13}, {"c": 0.039, "axle": "rear (k 22 kN/m)", "kn": 0.89}, {"c": 0.0455, "axle": "front (k 28 kN/m)", "kn": 1.33}, {"c": 0.0455, "axle": "rear (k 22 kN/m)", "kn": 1.05}, {"c": 0.052, "axle": "front (k 28 kN/m)", "kn": 1.53}, {"c": 0.052, "axle": "rear (k 22 kN/m)", "kn": 1.2}, {"c": 0.0585, "axle": "front (k 28 kN/m)", "kn": 1.73}, {"c": 0.0585, "axle": "rear (k 22 kN/m)", "kn": 1.36}, {"c": 0.065, "axle": "front (k 28 kN/m)", "kn": 1.94}, {"c": 0.065, "axle": "rear (k 22 kN/m)", "kn": 1.52}, {"c": 0.0715, "axle": "front (k 28 kN/m)", "kn": 2.15}, {"c": 0.0715, "axle": "rear (k 22 kN/m)", "kn": 1.69}, {"c": 0.078, "axle": "front (k 28 kN/m)", "kn": 2.35}, {"c": 0.078, "axle": "rear (k 22 kN/m)", "kn": 1.85}, {"c": 0.0845, "axle": "front (k 28 kN/m)", "kn": 2.57}, {"c": 0.0845, "axle": "rear (k 22 kN/m)", "kn": 2.02}, {"c": 0.091, "axle": "front (k 28 kN/m)", "kn": 2.78}, {"c": 0.091, "axle": "rear (k 22 kN/m)", "kn": 2.18}, {"c": 0.0975, "axle": "front (k 28 kN/m)", "kn": 3.0}, {"c": 0.0975, "axle": "rear (k 22 kN/m)", "kn": 2.35}, {"c": 0.104, "axle": "front (k 28 kN/m)", "kn": 3.21}, {"c": 0.104, "axle": "rear (k 22 kN/m)", "kn": 2.53}, {"c": 0.1105, "axle": "front (k 28 kN/m)", "kn": 3.44}, {"c": 0.1105, "axle": "rear (k 22 kN/m)", "kn": 2.7}, {"c": 0.117, "axle": "front (k 28 kN/m)", "kn": 3.66}, {"c": 0.117, "axle": "rear (k 22 kN/m)", "kn": 2.88}, {"c": 0.1235, "axle": "front (k 28 kN/m)", "kn": 3.89}, {"c": 0.1235, "axle": "rear (k 22 kN/m)", "kn": 3.05}, {"c": 0.13, "axle": "front (k 28 kN/m)", "kn": 4.11}, {"c": 0.13, "axle": "rear (k 22 kN/m)", "kn": 3.23}, {"c": 0.1365, "axle": "front (k 28 kN/m)", "kn": 4.34}, {"c": 0.1365, "axle": "rear (k 22 kN/m)", "kn": 3.41}, {"c": 0.143, "axle": "front (k 28 kN/m)", "kn": 4.58}, {"c": 0.143, "axle": "rear (k 22 kN/m)", "kn": 3.6}, {"c": 0.1495, "axle": "front (k 28 kN/m)", "kn": 4.81}, {"c": 0.1495, "axle": "rear (k 22 kN/m)", "kn": 3.78}, {"c": 0.156, "axle": "front (k 28 kN/m)", "kn": 5.05}, {"c": 0.156, "axle": "rear (k 22 kN/m)", "kn": 3.97}, {"c": 0.1625, "axle": "front (k 28 kN/m)", "kn": 5.29}, {"c": 0.1625, "axle": "rear (k 22 kN/m)", "kn": 4.16}, {"c": 0.169, "axle": "front (k 28 kN/m)", "kn": 5.53}, {"c": 0.169, "axle": "rear (k 22 kN/m)", "kn": 4.35}, {"c": 0.1755, "axle": "front (k 28 kN/m)", "kn": 5.78}, {"c": 0.1755, "axle": "rear (k 22 kN/m)", "kn": 4.54}, {"c": 0.182, "axle": "front (k 28 kN/m)", "kn": 6.02}, {"c": 0.182, "axle": "rear (k 22 kN/m)", "kn": 4.73}, {"c": 0.1885, "axle": "front (k 28 kN/m)", "kn": 6.27}, {"c": 0.1885, "axle": "rear (k 22 kN/m)", "kn": 4.93}, {"c": 0.195, "axle": "front (k 28 kN/m)", "kn": 6.52}, {"c": 0.195, "axle": "rear (k 22 kN/m)", "kn": 5.13}, {"c": 0.2015, "axle": "front (k 28 kN/m)", "kn": 6.78}, {"c": 0.2015, "axle": "rear (k 22 kN/m)", "kn": 5.33}, {"c": 0.208, "axle": "front (k 28 kN/m)", "kn": 7.04}, {"c": 0.208, "axle": "rear (k 22 kN/m)", "kn": 5.53}, {"c": 0.2145, "axle": "front (k 28 kN/m)", "kn": 7.29}, {"c": 0.2145, "axle": "rear (k 22 kN/m)", "kn": 5.73}, {"c": 0.221, "axle": "front (k 28 kN/m)", "kn": 7.56}, {"c": 0.221, "axle": "rear (k 22 kN/m)", "kn": 5.94}, {"c": 0.2275, "axle": "front (k 28 kN/m)", "kn": 7.82}, {"c": 0.2275, "axle": "rear (k 22 kN/m)", "kn": 6.14}, {"c": 0.234, "axle": "front (k 28 kN/m)", "kn": 8.09}, {"c": 0.234, "axle": "rear (k 22 kN/m)", "kn": 7.03}, {"c": 0.2405, "axle": "front (k 28 kN/m)", "kn": 8.35}, {"c": 0.2405, "axle": "rear (k 22 kN/m)", "kn": 9.99}, {"c": 0.247, "axle": "front (k 28 kN/m)", "kn": 8.62}, {"c": 0.247, "axle": "rear (k 22 kN/m)", "kn": 15.06}, {"c": 0.2535, "axle": "front (k 28 kN/m)", "kn": 8.9}, {"c": 0.2535, "axle": "rear (k 22 kN/m)", "kn": 22.24}, {"c": 0.26, "axle": "front (k 28 kN/m)", "kn": 9.99}, {"c": 0.26, "axle": "rear (k 22 kN/m)", "kn": 31.54}, {"c": 0.2665, "axle": "front (k 28 kN/m)", "kn": 13.17}, {"c": 0.2665, "axle": "rear (k 22 kN/m)", "kn": 42.96}, {"c": 0.273, "axle": "front (k 28 kN/m)", "kn": 18.47}, {"c": 0.273, "axle": "rear (k 22 kN/m)", "kn": 56.49}, {"c": 0.2795, "axle": "front (k 28 kN/m)", "kn": 25.89}, {"c": 0.2795, "axle": "rear (k 22 kN/m)", "kn": 72.13}, {"c": 0.286, "axle": "front (k 28 kN/m)", "kn": 35.42}, {"c": 0.286, "axle": "rear (k 22 kN/m)", "kn": 89.89}, {"c": 0.2925, "axle": "front (k 28 kN/m)", "kn": 47.07}, {"c": 0.2925, "axle": "rear (k 22 kN/m)", "kn": 109.76}]}, "layer": [{"mark": {"type": "line", "tooltip": true}, "encoding": {"x": {"field": "c", "type": "quantitative", "title": "Compression from rest length (m)"}, "y": {"field": "kn", "type": "quantitative", "title": "Force (kN)", "scale": {"domain": [-6, 16], "clamp": true}}, "color": {"field": "axle", "type": "nominal", "title": null}}}]}
```

**Anti-roll bar share of the tyre load.** The bar is a torque between the two
arms, so the springs never see it. Its share of the load transfer reaches
the tyres as a wheel rate $k_w = k_\text{bar} / \ell^2$ (lever $\ell$ from
pivot to spring, 0.5 m): the more compressed wheel carries
$k_w\,(c_i - c_j)$ more. Without it the tyres saw only 47% of the lateral
load transfer, and the rear (35% of the load, 44% of the roll stiffness)
lifted its inside wheel and spun.

**Roll stiffness and load transfer.** With wheel rate $k$, bar wheel rate
$k_w$ and track $t$, an axle resists roll with $K_\phi = \tfrac12 k t^2 + k_w t^2$.
The pickup has springs of 28 kN/m (front) and 22 kN/m (rear), and a front bar
only (3,000 N·m/rad, so $k_w = 12$ kN/m). That gives:

- front: $K_\phi = \tfrac12 \cdot 28{,}000 \cdot 1.757^2 + 12{,}000 \cdot 1.757^2 = 80.3$ kN·m/rad (68%);
- rear: $\tfrac12 \cdot 22{,}000 \cdot 1.849^2 = 37.6$ kN·m/rad;
- roll per g, with the roll centre near the ground, is
  $m g h / \Sigma K_\phi = 1{,}487 \cdot 9.81 \cdot 0.79 / 117{,}900 = 0.098$ rad, or 5.6°/g.

The skidpad measures 4.3°/g up to the limit. The lateral load transfer is
$\Delta F_z = m\,a_y\,h / T$, 3.2 kN at 0.5 g. The tyres see 0.93 of that,
the rest going through the sphere contacts. The front-biased roll stiffness
makes the pickup understeer: the front slips 1.0° more than the rear at
0.36 g and 3.9° more at 0.65 g.

!!! note "FATE-113: the bars split evenly"
    Once the tyre load is the tyre spring's own force
    ([tyre springs](#tyre-springs-fate-113)), the tyres see all of the lateral
    load transfer, including the part that goes through the arms. With the
    whole bar at the front, the outer front tyre carried 7.8 of the axle's
    8.7 kN and the front saturated at 0.73 g on the skidpad. The pickup now
    has a 2,000 N·m/rad bar at the front and 1,000 at the rear ($k_w$ 8 and
    4 kN/m):

    - front: $\tfrac12 \cdot 28{,}000 \cdot 1.757^2 + 8{,}000 \cdot 1.757^2 = 67.9$ kN·m/rad (57%);
    - rear: $\tfrac12 \cdot 22{,}000 \cdot 1.849^2 + 4{,}000 \cdot 1.849^2 = 51.3$ kN·m/rad;
    - roll per g: $1{,}487 \cdot 9.81 \cdot 0.79 / 119{,}200 = 0.097$ rad, or 5.5°/g
      (`steady_cornering` measures 5.5°/g).

    The skidpad holds 0.83 g, and the understeer gradient is 4.5°/g (8.3°/g
    before). An even split (1,500 each) held 0.85 g but turned the 80 km/h
    wall crash into a wedge against the wall that destroyed the frame. The
    chart below is from before the change.

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "test.tire.skidpad up to the limit: body roll and understeer angle against lateral acceleration", "width": "container", "height": 240, "data": {"values": [{"ay": 0.193, "what": "body roll (°)", "deg": 1.86}, {"ay": 0.193, "what": "understeer: front − rear slip (°)", "deg": 0.285}, {"ay": 0.25, "what": "body roll (°)", "deg": 2.244}, {"ay": 0.25, "what": "understeer: front − rear slip (°)", "deg": 0.293}, {"ay": 0.271, "what": "body roll (°)", "deg": 2.824}, {"ay": 0.271, "what": "understeer: front − rear slip (°)", "deg": 1.304}, {"ay": 0.299, "what": "body roll (°)", "deg": 2.792}, {"ay": 0.299, "what": "understeer: front − rear slip (°)", "deg": 1.278}, {"ay": 0.322, "what": "body roll (°)", "deg": 2.779}, {"ay": 0.322, "what": "understeer: front − rear slip (°)", "deg": 1.122}, {"ay": 0.339, "what": "body roll (°)", "deg": 2.856}, {"ay": 0.339, "what": "understeer: front − rear slip (°)", "deg": 1.031}, {"ay": 0.351, "what": "body roll (°)", "deg": 2.927}, {"ay": 0.351, "what": "understeer: front − rear slip (°)", "deg": 1.001}, {"ay": 0.362, "what": "body roll (°)", "deg": 2.979}, {"ay": 0.362, "what": "understeer: front − rear slip (°)", "deg": 1.003}, {"ay": 0.371, "what": "body roll (°)", "deg": 3.022}, {"ay": 0.371, "what": "understeer: front − rear slip (°)", "deg": 1.022}, {"ay": 0.379, "what": "body roll (°)", "deg": 3.063}, {"ay": 0.379, "what": "understeer: front − rear slip (°)", "deg": 1.043}, {"ay": 0.386, "what": "body roll (°)", "deg": 3.101}, {"ay": 0.386, "what": "understeer: front − rear slip (°)", "deg": 1.073}, {"ay": 0.394, "what": "body roll (°)", "deg": 3.136}, {"ay": 0.394, "what": "understeer: front − rear slip (°)", "deg": 1.105}, {"ay": 0.401, "what": "body roll (°)", "deg": 3.169}, {"ay": 0.401, "what": "understeer: front − rear slip (°)", "deg": 1.137}, {"ay": 0.408, "what": "body roll (°)", "deg": 3.202}, {"ay": 0.408, "what": "understeer: front − rear slip (°)", "deg": 1.174}, {"ay": 0.415, "what": "body roll (°)", "deg": 3.234}, {"ay": 0.415, "what": "understeer: front − rear slip (°)", "deg": 1.213}, {"ay": 0.422, "what": "body roll (°)", "deg": 3.265}, {"ay": 0.422, "what": "understeer: front − rear slip (°)", "deg": 1.257}, {"ay": 0.429, "what": "body roll (°)", "deg": 3.296}, {"ay": 0.429, "what": "understeer: front − rear slip (°)", "deg": 1.298}, {"ay": 0.436, "what": "body roll (°)", "deg": 3.325}, {"ay": 0.436, "what": "understeer: front − rear slip (°)", "deg": 1.346}, {"ay": 0.442, "what": "body roll (°)", "deg": 3.354}, {"ay": 0.442, "what": "understeer: front − rear slip (°)", "deg": 1.397}, {"ay": 0.449, "what": "body roll (°)", "deg": 3.383}, {"ay": 0.449, "what": "understeer: front − rear slip (°)", "deg": 1.451}, {"ay": 0.455, "what": "body roll (°)", "deg": 3.41}, {"ay": 0.455, "what": "understeer: front − rear slip (°)", "deg": 1.506}, {"ay": 0.461, "what": "body roll (°)", "deg": 3.437}, {"ay": 0.461, "what": "understeer: front − rear slip (°)", "deg": 1.559}, {"ay": 0.467, "what": "body roll (°)", "deg": 3.463}, {"ay": 0.467, "what": "understeer: front − rear slip (°)", "deg": 1.616}, {"ay": 0.473, "what": "body roll (°)", "deg": 3.489}, {"ay": 0.473, "what": "understeer: front − rear slip (°)", "deg": 1.684}, {"ay": 0.479, "what": "body roll (°)", "deg": 3.513}, {"ay": 0.479, "what": "understeer: front − rear slip (°)", "deg": 1.742}, {"ay": 0.485, "what": "body roll (°)", "deg": 3.537}, {"ay": 0.485, "what": "understeer: front − rear slip (°)", "deg": 1.806}, {"ay": 0.491, "what": "body roll (°)", "deg": 3.561}, {"ay": 0.491, "what": "understeer: front − rear slip (°)", "deg": 1.874}, {"ay": 0.496, "what": "body roll (°)", "deg": 3.583}, {"ay": 0.496, "what": "understeer: front − rear slip (°)", "deg": 1.941}, {"ay": 0.502, "what": "body roll (°)", "deg": 3.605}, {"ay": 0.502, "what": "understeer: front − rear slip (°)", "deg": 2.009}, {"ay": 0.508, "what": "body roll (°)", "deg": 3.627}, {"ay": 0.508, "what": "understeer: front − rear slip (°)", "deg": 2.078}, {"ay": 0.513, "what": "body roll (°)", "deg": 3.648}, {"ay": 0.513, "what": "understeer: front − rear slip (°)", "deg": 2.144}, {"ay": 0.518, "what": "body roll (°)", "deg": 3.669}, {"ay": 0.518, "what": "understeer: front − rear slip (°)", "deg": 2.217}, {"ay": 0.524, "what": "body roll (°)", "deg": 3.689}, {"ay": 0.524, "what": "understeer: front − rear slip (°)", "deg": 2.279}, {"ay": 0.529, "what": "body roll (°)", "deg": 3.709}, {"ay": 0.529, "what": "understeer: front − rear slip (°)", "deg": 2.352}, {"ay": 0.534, "what": "body roll (°)", "deg": 3.728}, {"ay": 0.534, "what": "understeer: front − rear slip (°)", "deg": 2.419}, {"ay": 0.539, "what": "body roll (°)", "deg": 3.747}, {"ay": 0.539, "what": "understeer: front − rear slip (°)", "deg": 2.489}, {"ay": 0.544, "what": "body roll (°)", "deg": 3.766}, {"ay": 0.544, "what": "understeer: front − rear slip (°)", "deg": 2.558}, {"ay": 0.549, "what": "body roll (°)", "deg": 3.784}, {"ay": 0.549, "what": "understeer: front − rear slip (°)", "deg": 2.627}, {"ay": 0.553, "what": "body roll (°)", "deg": 3.802}, {"ay": 0.553, "what": "understeer: front − rear slip (°)", "deg": 2.694}, {"ay": 0.558, "what": "body roll (°)", "deg": 3.819}, {"ay": 0.558, "what": "understeer: front − rear slip (°)", "deg": 2.761}, {"ay": 0.563, "what": "body roll (°)", "deg": 3.836}, {"ay": 0.563, "what": "understeer: front − rear slip (°)", "deg": 2.835}, {"ay": 0.567, "what": "body roll (°)", "deg": 3.853}, {"ay": 0.567, "what": "understeer: front − rear slip (°)", "deg": 2.904}, {"ay": 0.572, "what": "body roll (°)", "deg": 3.87}, {"ay": 0.572, "what": "understeer: front − rear slip (°)", "deg": 2.978}, {"ay": 0.576, "what": "body roll (°)", "deg": 3.887}, {"ay": 0.576, "what": "understeer: front − rear slip (°)", "deg": 3.042}, {"ay": 0.581, "what": "body roll (°)", "deg": 3.903}, {"ay": 0.581, "what": "understeer: front − rear slip (°)", "deg": 3.114}, {"ay": 0.585, "what": "body roll (°)", "deg": 3.918}, {"ay": 0.585, "what": "understeer: front − rear slip (°)", "deg": 3.18}, {"ay": 0.589, "what": "body roll (°)", "deg": 3.933}, {"ay": 0.589, "what": "understeer: front − rear slip (°)", "deg": 3.248}, {"ay": 0.594, "what": "body roll (°)", "deg": 3.944}, {"ay": 0.594, "what": "understeer: front − rear slip (°)", "deg": 3.304}, {"ay": 0.599, "what": "body roll (°)", "deg": 3.956}, {"ay": 0.599, "what": "understeer: front − rear slip (°)", "deg": 3.353}, {"ay": 0.605, "what": "body roll (°)", "deg": 3.969}, {"ay": 0.605, "what": "understeer: front − rear slip (°)", "deg": 3.4}, {"ay": 0.61, "what": "body roll (°)", "deg": 3.981}, {"ay": 0.61, "what": "understeer: front − rear slip (°)", "deg": 3.45}, {"ay": 0.615, "what": "body roll (°)", "deg": 3.993}, {"ay": 0.615, "what": "understeer: front − rear slip (°)", "deg": 3.5}, {"ay": 0.62, "what": "body roll (°)", "deg": 4.005}, {"ay": 0.62, "what": "understeer: front − rear slip (°)", "deg": 3.549}, {"ay": 0.624, "what": "body roll (°)", "deg": 4.017}, {"ay": 0.624, "what": "understeer: front − rear slip (°)", "deg": 3.599}, {"ay": 0.629, "what": "body roll (°)", "deg": 4.028}, {"ay": 0.629, "what": "understeer: front − rear slip (°)", "deg": 3.648}, {"ay": 0.634, "what": "body roll (°)", "deg": 4.038}, {"ay": 0.634, "what": "understeer: front − rear slip (°)", "deg": 3.702}, {"ay": 0.638, "what": "body roll (°)", "deg": 4.049}, {"ay": 0.638, "what": "understeer: front − rear slip (°)", "deg": 3.757}, {"ay": 0.642, "what": "body roll (°)", "deg": 4.058}, {"ay": 0.642, "what": "understeer: front − rear slip (°)", "deg": 3.814}, {"ay": 0.646, "what": "body roll (°)", "deg": 4.066}, {"ay": 0.646, "what": "understeer: front − rear slip (°)", "deg": 3.866}, {"ay": 0.65, "what": "body roll (°)", "deg": 4.075}, {"ay": 0.65, "what": "understeer: front − rear slip (°)", "deg": 3.919}, {"ay": 0.584, "what": "body roll (°)", "deg": 4.501}, {"ay": 0.584, "what": "understeer: front − rear slip (°)", "deg": 7.811}]}, "mark": {"type": "point", "filled": true, "size": 18, "tooltip": true}, "encoding": {"x": {"field": "ay", "type": "quantitative", "title": "Lateral acceleration (g)"}, "y": {"field": "deg", "type": "quantitative", "title": "Angle (°)"}, "color": {"field": "what", "type": "nominal", "title": null}}}
```

### Bump course (FATE-107)

`test.pickup.bumps_30`, `_60` and `_90` drive a 12 m asphalt heightfield road
at 30, 60 and 90 km/h. A lateral-position controller keeps the pickup in the
middle (ωn 0.8 rad/s, ζ 0.8, as a steering angle $\delta = -a L / v^2$).

| Feature | Distance | Shape |
| --- | --- | --- |
| Hump | 250 m | 6 cm cosine over 1.2 m, full width |
| Kerb | 320–330 m | 10 cm step under the right wheels (one 0.1 m row, so a 45° face) |
| Washboard | 400–440 m | ±1.5 cm sine, 0.75 m wavelength |
| Potholes | 520 m (left), 560 m (right) | 6 cm cosine dip over 0.8 m |

| Speed | Wheel contact on the course (FL, FR, RL, RR) | Settle after a feature | Joint error | End stops |
| --- | --- | --- | --- | --- |
| 30 km/h | 100.0, 99.8, 100.0, 99.6% | 0.00 s | 5.4 mm | 2 stop ticks, no hard-limit hits |
| 60 km/h | 99.8, 98.6, 99.1, 97.3% | ≤ 0.48 s | 1.1 mm | 10 stop ticks, no hard-limit hits |
| 90 km/h | 99.5, **94.5, 96.6, 94.1%** | ≤ 0.53 s | 13.1 mm | 6 stop ticks, no hard-limit hits |

Settling is measured on the body's pitch and roll rates (over 0.1 s, below
3°/s) after the rear axle clears a feature. "Bottoming" means an arm at its
0.35 rad limit with no end stop touching, and it never happens.

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "test.pickup.bumps_60: wheel travel from ride height along the course (hump 250 m, kerb on the right 320-330 m, washboard 400-440 m, potholes 520 and 560 m)", "width": "container", "height": 220, "data": {"values": [{"d": 240.7, "wheel": "front left", "m": 0.0135}, {"d": 240.7, "wheel": "rear right", "m": 0.0039}, {"d": 241.6, "wheel": "front left", "m": 0.0135}, {"d": 241.6, "wheel": "rear right", "m": 0.0039}, {"d": 242.4, "wheel": "front left", "m": 0.0135}, {"d": 242.4, "wheel": "rear right", "m": 0.0039}, {"d": 243.2, "wheel": "front left", "m": 0.0135}, {"d": 243.2, "wheel": "rear right", "m": 0.0039}, {"d": 244.0, "wheel": "front left", "m": 0.0135}, {"d": 244.0, "wheel": "rear right", "m": 0.0039}, {"d": 244.8, "wheel": "front left", "m": 0.0135}, {"d": 244.8, "wheel": "rear right", "m": 0.0039}, {"d": 245.6, "wheel": "front left", "m": 0.0135}, {"d": 245.6, "wheel": "rear right", "m": 0.0039}, {"d": 246.4, "wheel": "front left", "m": 0.0135}, {"d": 246.4, "wheel": "rear right", "m": 0.0039}, {"d": 247.2, "wheel": "front left", "m": 0.0135}, {"d": 247.2, "wheel": "rear right", "m": 0.0039}, {"d": 248.1, "wheel": "front left", "m": 0.0135}, {"d": 248.1, "wheel": "rear right", "m": 0.0039}, {"d": 248.9, "wheel": "front left", "m": 0.018}, {"d": 248.9, "wheel": "rear right", "m": 0.0039}, {"d": 249.7, "wheel": "front left", "m": 0.0671}, {"d": 249.7, "wheel": "rear right", "m": 0.0048}, {"d": 250.5, "wheel": "front left", "m": 0.0097}, {"d": 250.5, "wheel": "rear right", "m": 0.006}, {"d": 251.3, "wheel": "front left", "m": -0.0154}, {"d": 251.3, "wheel": "rear right", "m": 0.0033}, {"d": 252.1, "wheel": "front left", "m": -0.0071}, {"d": 252.1, "wheel": "rear right", "m": 0.0257}, {"d": 252.9, "wheel": "front left", "m": 0.0052}, {"d": 252.9, "wheel": "rear right", "m": 0.0546}, {"d": 253.7, "wheel": "front left", "m": 0.0154}, {"d": 253.7, "wheel": "rear right", "m": 0.0082}, {"d": 254.5, "wheel": "front left", "m": 0.0201}, {"d": 254.5, "wheel": "rear right", "m": -0.0447}, {"d": 255.3, "wheel": "front left", "m": 0.0195}, {"d": 255.3, "wheel": "rear right", "m": -0.0609}, {"d": 256.2, "wheel": "front left", "m": 0.0175}, {"d": 256.2, "wheel": "rear right", "m": -0.0328}, {"d": 257.0, "wheel": "front left", "m": 0.0158}, {"d": 257.0, "wheel": "rear right", "m": -0.0043}, {"d": 257.8, "wheel": "front left", "m": 0.0151}, {"d": 257.8, "wheel": "rear right", "m": 0.0181}, {"d": 258.6, "wheel": "front left", "m": 0.0154}, {"d": 258.6, "wheel": "rear right", "m": 0.0304}, {"d": 259.4, "wheel": "front left", "m": 0.0162}, {"d": 259.4, "wheel": "rear right", "m": 0.0327}, {"d": 260.2, "wheel": "front left", "m": 0.0168}, {"d": 260.2, "wheel": "rear right", "m": 0.0283}, {"d": 261.0, "wheel": "front left", "m": 0.0169}, {"d": 261.0, "wheel": "rear right", "m": 0.0211}, {"d": 261.8, "wheel": "front left", "m": 0.0164}, {"d": 261.8, "wheel": "rear right", "m": 0.0136}, {"d": 262.6, "wheel": "front left", "m": 0.0156}, {"d": 262.6, "wheel": "rear right", "m": 0.0074}, {"d": 263.4, "wheel": "front left", "m": 0.0146}, {"d": 263.4, "wheel": "rear right", "m": 0.0033}, {"d": 264.3, "wheel": "front left", "m": 0.0137}, {"d": 264.3, "wheel": "rear right", "m": 0.0012}, {"d": 265.1, "wheel": "front left", "m": 0.013}, {"d": 265.1, "wheel": "rear right", "m": 0.0005}, {"d": 265.9, "wheel": "front left", "m": 0.0126}, {"d": 265.9, "wheel": "rear right", "m": 0.0007}, {"d": 266.7, "wheel": "front left", "m": 0.0125}, {"d": 266.7, "wheel": "rear right", "m": 0.0014}, {"d": 267.5, "wheel": "front left", "m": 0.0125}, {"d": 267.5, "wheel": "rear right", "m": 0.0022}, {"d": 268.3, "wheel": "front left", "m": 0.0127}, {"d": 268.3, "wheel": "rear right", "m": 0.0029}, {"d": 269.1, "wheel": "front left", "m": 0.0129}, {"d": 269.1, "wheel": "rear right", "m": 0.0035}, {"d": 269.9, "wheel": "front left", "m": 0.0132}, {"d": 269.9, "wheel": "rear right", "m": 0.0038}, {"d": 270.8, "wheel": "front left", "m": 0.0134}, {"d": 270.8, "wheel": "rear right", "m": 0.004}, {"d": 271.6, "wheel": "front left", "m": 0.0135}, {"d": 271.6, "wheel": "rear right", "m": 0.0041}, {"d": 272.4, "wheel": "front left", "m": 0.0136}, {"d": 272.4, "wheel": "rear right", "m": 0.0042}, {"d": 273.2, "wheel": "front left", "m": 0.0136}, {"d": 273.2, "wheel": "rear right", "m": 0.0041}, {"d": 274.0, "wheel": "front left", "m": 0.0136}, {"d": 274.0, "wheel": "rear right", "m": 0.004}, {"d": 274.8, "wheel": "front left", "m": 0.0136}, {"d": 274.8, "wheel": "rear right", "m": 0.0039}, {"d": 275.6, "wheel": "front left", "m": 0.0136}, {"d": 275.6, "wheel": "rear right", "m": 0.0039}, {"d": 276.4, "wheel": "front left", "m": 0.0135}, {"d": 276.4, "wheel": "rear right", "m": 0.0038}, {"d": 277.3, "wheel": "front left", "m": 0.0135}, {"d": 277.3, "wheel": "rear right", "m": 0.0038}, {"d": 278.1, "wheel": "front left", "m": 0.0135}, {"d": 278.1, "wheel": "rear right", "m": 0.0038}, {"d": 278.9, "wheel": "front left", "m": 0.0135}, {"d": 278.9, "wheel": "rear right", "m": 0.0038}, {"d": 279.7, "wheel": "front left", "m": 0.0135}, {"d": 279.7, "wheel": "rear right", "m": 0.0038}, {"d": 280.5, "wheel": "front left", "m": 0.0135}, {"d": 280.5, "wheel": "rear right", "m": 0.0038}, {"d": 281.3, "wheel": "front left", "m": 0.0135}, {"d": 281.3, "wheel": "rear right", "m": 0.0038}, {"d": 282.1, "wheel": "front left", "m": 0.0135}, {"d": 282.1, "wheel": "rear right", "m": 0.0038}, {"d": 282.9, "wheel": "front left", "m": 0.0135}, {"d": 282.9, "wheel": "rear right", "m": 0.0038}, {"d": 283.8, "wheel": "front left", "m": 0.0135}, {"d": 283.8, "wheel": "rear right", "m": 0.0038}, {"d": 284.6, "wheel": "front left", "m": 0.0135}, {"d": 284.6, "wheel": "rear right", "m": 0.0038}, {"d": 285.4, "wheel": "front left", "m": 0.0135}, {"d": 285.4, "wheel": "rear right", "m": 0.0038}, {"d": 286.2, "wheel": "front left", "m": 0.0135}, {"d": 286.2, "wheel": "rear right", "m": 0.0038}, {"d": 287.0, "wheel": "front left", "m": 0.0135}, {"d": 287.0, "wheel": "rear right", "m": 0.0038}, {"d": 287.8, "wheel": "front left", "m": 0.0135}, {"d": 287.8, "wheel": "rear right", "m": 0.0038}, {"d": 288.6, "wheel": "front left", "m": 0.0135}, {"d": 288.6, "wheel": "rear right", "m": 0.0038}, {"d": 289.4, "wheel": "front left", "m": 0.0135}, {"d": 289.4, "wheel": "rear right", "m": 0.0038}, {"d": 290.3, "wheel": "front left", "m": 0.0135}, {"d": 290.3, "wheel": "rear right", "m": 0.0038}, {"d": 291.1, "wheel": "front left", "m": 0.0135}, {"d": 291.1, "wheel": "rear right", "m": 0.0038}, {"d": 291.9, "wheel": "front left", "m": 0.0135}, {"d": 291.9, "wheel": "rear right", "m": 0.0038}, {"d": 292.7, "wheel": "front left", "m": 0.0135}, {"d": 292.7, "wheel": "rear right", "m": 0.0038}, {"d": 293.5, "wheel": "front left", "m": 0.0135}, {"d": 293.5, "wheel": "rear right", "m": 0.0038}, {"d": 294.3, "wheel": "front left", "m": 0.0135}, {"d": 294.3, "wheel": "rear right", "m": 0.0038}, {"d": 295.1, "wheel": "front left", "m": 0.0135}, {"d": 295.1, "wheel": "rear right", "m": 0.0038}, {"d": 296.0, "wheel": "front left", "m": 0.0135}, {"d": 296.0, "wheel": "rear right", "m": 0.0038}, {"d": 296.8, "wheel": "front left", "m": 0.0135}, {"d": 296.8, "wheel": "rear right", "m": 0.0038}, {"d": 297.6, "wheel": "front left", "m": 0.0135}, {"d": 297.6, "wheel": "rear right", "m": 0.0038}, {"d": 298.4, "wheel": "front left", "m": 0.0135}, {"d": 298.4, "wheel": "rear right", "m": 0.0038}, {"d": 299.2, "wheel": "front left", "m": 0.0135}, {"d": 299.2, "wheel": "rear right", "m": 0.0038}, {"d": 300.0, "wheel": "front left", "m": 0.0135}, {"d": 300.0, "wheel": "rear right", "m": 0.0038}, {"d": 300.8, "wheel": "front left", "m": 0.0135}, {"d": 300.8, "wheel": "rear right", "m": 0.0038}, {"d": 301.6, "wheel": "front left", "m": 0.0135}, {"d": 301.6, "wheel": "rear right", "m": 0.0038}, {"d": 302.5, "wheel": "front left", "m": 0.0135}, {"d": 302.5, "wheel": "rear right", "m": 0.0038}, {"d": 303.3, "wheel": "front left", "m": 0.0135}, {"d": 303.3, "wheel": "rear right", "m": 0.0038}, {"d": 304.1, "wheel": "front left", "m": 0.0135}, {"d": 304.1, "wheel": "rear right", "m": 0.0038}, {"d": 304.9, "wheel": "front left", "m": 0.0135}, {"d": 304.9, "wheel": "rear right", "m": 0.0038}, {"d": 305.7, "wheel": "front left", "m": 0.0135}, {"d": 305.7, "wheel": "rear right", "m": 0.0038}, {"d": 306.5, "wheel": "front left", "m": 0.0135}, {"d": 306.5, "wheel": "rear right", "m": 0.0038}, {"d": 307.3, "wheel": "front left", "m": 0.0135}, {"d": 307.3, "wheel": "rear right", "m": 0.0038}, {"d": 308.1, "wheel": "front left", "m": 0.0135}, {"d": 308.1, "wheel": "rear right", "m": 0.0038}, {"d": 309.0, "wheel": "front left", "m": 0.0135}, {"d": 309.0, "wheel": "rear right", "m": 0.0038}, {"d": 309.8, "wheel": "front left", "m": 0.0135}, {"d": 309.8, "wheel": "rear right", "m": 0.0038}, {"d": 310.6, "wheel": "front left", "m": 0.0135}, {"d": 310.6, "wheel": "rear right", "m": 0.0038}, {"d": 311.4, "wheel": "front left", "m": 0.0135}, {"d": 311.4, "wheel": "rear right", "m": 0.0038}, {"d": 312.2, "wheel": "front left", "m": 0.0135}, {"d": 312.2, "wheel": "rear right", "m": 0.0038}, {"d": 313.0, "wheel": "front left", "m": 0.0135}, {"d": 313.0, "wheel": "rear right", "m": 0.0038}, {"d": 313.8, "wheel": "front left", "m": 0.0135}, {"d": 313.8, "wheel": "rear right", "m": 0.0038}, {"d": 314.7, "wheel": "front left", "m": 0.0135}, {"d": 314.7, "wheel": "rear right", "m": 0.0038}, {"d": 315.5, "wheel": "front left", "m": 0.0135}, {"d": 315.5, "wheel": "rear right", "m": 0.0038}, {"d": 316.3, "wheel": "front left", "m": 0.0135}, {"d": 316.3, "wheel": "rear right", "m": 0.0038}, {"d": 317.1, "wheel": "front left", "m": 0.0135}, {"d": 317.1, "wheel": "rear right", "m": 0.0038}, {"d": 317.9, "wheel": "front left", "m": 0.0135}, {"d": 317.9, "wheel": "rear right", "m": 0.0039}, {"d": 318.7, "wheel": "front left", "m": 0.0144}, {"d": 318.7, "wheel": "rear right", "m": -0.0054}, {"d": 319.5, "wheel": "front left", "m": 0.01}, {"d": 319.5, "wheel": "rear right", "m": -0.0502}, {"d": 320.2, "wheel": "front left", "m": 0.0092}, {"d": 320.2, "wheel": "rear right", "m": -0.0939}, {"d": 321.0, "wheel": "front left", "m": 0.0131}, {"d": 321.0, "wheel": "rear right", "m": -0.1198}, {"d": 321.8, "wheel": "front left", "m": 0.0223}, {"d": 321.8, "wheel": "rear right", "m": -0.0051}, {"d": 322.6, "wheel": "front left", "m": 0.0595}, {"d": 322.6, "wheel": "rear right", "m": 0.1611}, {"d": 323.3, "wheel": "front left", "m": 0.0915}, {"d": 323.3, "wheel": "rear right", "m": 0.0906}, {"d": 324.1, "wheel": "front left", "m": 0.102}, {"d": 324.1, "wheel": "rear right", "m": 0.0047}, {"d": 324.8, "wheel": "front left", "m": 0.0928}, {"d": 324.8, "wheel": "rear right", "m": -0.0613}, {"d": 325.6, "wheel": "front left", "m": 0.0713}, {"d": 325.6, "wheel": "rear right", "m": -0.098}, {"d": 326.3, "wheel": "front left", "m": 0.0451}, {"d": 326.3, "wheel": "rear right", "m": -0.1129}, {"d": 327.1, "wheel": "front left", "m": 0.0225}, {"d": 327.1, "wheel": "rear right", "m": -0.0982}, {"d": 327.9, "wheel": "front left", "m": 0.0173}, {"d": 327.9, "wheel": "rear right", "m": -0.0235}, {"d": 328.6, "wheel": "front left", "m": 0.0255}, {"d": 328.6, "wheel": "rear right", "m": 0.0282}, {"d": 329.4, "wheel": "front left", "m": 0.0448}, {"d": 329.4, "wheel": "rear right", "m": 0.0487}, {"d": 330.2, "wheel": "front left", "m": 0.0719}, {"d": 330.2, "wheel": "rear right", "m": 0.0371}, {"d": 331.0, "wheel": "front left", "m": 0.0957}, {"d": 331.0, "wheel": "rear right", "m": 0.002}, {"d": 331.7, "wheel": "front left", "m": 0.1056}, {"d": 331.7, "wheel": "rear right", "m": -0.0339}, {"d": 332.5, "wheel": "front left", "m": 0.0966}, {"d": 332.5, "wheel": "rear right", "m": -0.06}, {"d": 333.3, "wheel": "front left", "m": 0.0705}, {"d": 333.3, "wheel": "rear right", "m": -0.0782}, {"d": 334.0, "wheel": "front left", "m": 0.036}, {"d": 334.0, "wheel": "rear right", "m": -0.0874}, {"d": 334.8, "wheel": "front left", "m": 0.0058}, {"d": 334.8, "wheel": "rear right", "m": -0.0417}, {"d": 335.6, "wheel": "front left", "m": -0.0183}, {"d": 335.6, "wheel": "rear right", "m": 0.009}, {"d": 336.4, "wheel": "front left", "m": -0.034}, {"d": 336.4, "wheel": "rear right", "m": 0.0522}, {"d": 337.1, "wheel": "front left", "m": -0.04}, {"d": 337.1, "wheel": "rear right", "m": 0.0795}, {"d": 337.9, "wheel": "front left", "m": -0.038}, {"d": 337.9, "wheel": "rear right", "m": 0.0881}, {"d": 338.7, "wheel": "front left", "m": -0.0317}, {"d": 338.7, "wheel": "rear right", "m": 0.0821}, {"d": 339.5, "wheel": "front left", "m": -0.0247}, {"d": 339.5, "wheel": "rear right", "m": 0.0687}, {"d": 340.3, "wheel": "front left", "m": -0.0192}, {"d": 340.3, "wheel": "rear right", "m": 0.0532}, {"d": 341.1, "wheel": "front left", "m": -0.0159}, {"d": 341.1, "wheel": "rear right", "m": 0.0395}, {"d": 341.9, "wheel": "front left", "m": -0.0144}, {"d": 341.9, "wheel": "rear right", "m": 0.0294}, {"d": 342.7, "wheel": "front left", "m": -0.0141}, {"d": 342.7, "wheel": "rear right", "m": 0.0235}, {"d": 343.5, "wheel": "front left", "m": -0.0142}, {"d": 343.5, "wheel": "rear right", "m": 0.0212}, {"d": 344.3, "wheel": "front left", "m": -0.014}, {"d": 344.3, "wheel": "rear right", "m": 0.0212}, {"d": 345.1, "wheel": "front left", "m": -0.0136}, {"d": 345.1, "wheel": "rear right", "m": 0.0223}, {"d": 345.9, "wheel": "front left", "m": -0.0129}, {"d": 345.9, "wheel": "rear right", "m": 0.0237}, {"d": 346.7, "wheel": "front left", "m": -0.012}, {"d": 346.7, "wheel": "rear right", "m": 0.025}, {"d": 347.5, "wheel": "front left", "m": -0.0109}, {"d": 347.5, "wheel": "rear right", "m": 0.0258}, {"d": 348.3, "wheel": "front left", "m": -0.0097}, {"d": 348.3, "wheel": "rear right", "m": 0.0261}, {"d": 349.1, "wheel": "front left", "m": -0.0086}, {"d": 349.1, "wheel": "rear right", "m": 0.0259}, {"d": 349.9, "wheel": "front left", "m": -0.0076}, {"d": 349.9, "wheel": "rear right", "m": 0.0254}, {"d": 350.7, "wheel": "front left", "m": -0.0066}, {"d": 350.7, "wheel": "rear right", "m": 0.0247}, {"d": 351.5, "wheel": "front left", "m": -0.0058}, {"d": 351.5, "wheel": "rear right", "m": 0.0238}, {"d": 352.3, "wheel": "front left", "m": -0.005}, {"d": 352.3, "wheel": "rear right", "m": 0.0228}, {"d": 353.1, "wheel": "front left", "m": -0.0042}, {"d": 353.1, "wheel": "rear right", "m": 0.0219}, {"d": 353.9, "wheel": "front left", "m": -0.0035}, {"d": 353.9, "wheel": "rear right", "m": 0.0211}, {"d": 354.7, "wheel": "front left", "m": -0.0028}, {"d": 354.7, "wheel": "rear right", "m": 0.0203}, {"d": 355.5, "wheel": "front left", "m": -0.0021}, {"d": 355.5, "wheel": "rear right", "m": 0.0195}, {"d": 356.3, "wheel": "front left", "m": -0.0014}, {"d": 356.3, "wheel": "rear right", "m": 0.0188}, {"d": 357.1, "wheel": "front left", "m": -0.0007}, {"d": 357.1, "wheel": "rear right", "m": 0.0182}, {"d": 358.0, "wheel": "front left", "m": -0.0}, {"d": 358.0, "wheel": "rear right", "m": 0.0175}, {"d": 358.8, "wheel": "front left", "m": 0.0006}, {"d": 358.8, "wheel": "rear right", "m": 0.0169}, {"d": 359.6, "wheel": "front left", "m": 0.0013}, {"d": 359.6, "wheel": "rear right", "m": 0.0163}, {"d": 360.4, "wheel": "front left", "m": 0.0019}, {"d": 360.4, "wheel": "rear right", "m": 0.0158}, {"d": 361.2, "wheel": "front left", "m": 0.0025}, {"d": 361.2, "wheel": "rear right", "m": 0.0152}, {"d": 362.0, "wheel": "front left", "m": 0.0031}, {"d": 362.0, "wheel": "rear right", "m": 0.0146}, {"d": 362.8, "wheel": "front left", "m": 0.0037}, {"d": 362.8, "wheel": "rear right", "m": 0.014}, {"d": 363.6, "wheel": "front left", "m": 0.0043}, {"d": 363.6, "wheel": "rear right", "m": 0.0135}, {"d": 364.4, "wheel": "front left", "m": 0.0049}, {"d": 364.4, "wheel": "rear right", "m": 0.0129}, {"d": 365.2, "wheel": "front left", "m": 0.0054}, {"d": 365.2, "wheel": "rear right", "m": 0.0124}, {"d": 366.1, "wheel": "front left", "m": 0.0059}, {"d": 366.1, "wheel": "rear right", "m": 0.0118}, {"d": 366.9, "wheel": "front left", "m": 0.0064}, {"d": 366.9, "wheel": "rear right", "m": 0.0113}, {"d": 367.7, "wheel": "front left", "m": 0.0069}, {"d": 367.7, "wheel": "rear right", "m": 0.0108}, {"d": 368.5, "wheel": "front left", "m": 0.0074}, {"d": 368.5, "wheel": "rear right", "m": 0.0103}, {"d": 369.3, "wheel": "front left", "m": 0.0079}, {"d": 369.3, "wheel": "rear right", "m": 0.0098}, {"d": 370.1, "wheel": "front left", "m": 0.0083}, {"d": 370.1, "wheel": "rear right", "m": 0.0094}, {"d": 370.9, "wheel": "front left", "m": 0.0088}, {"d": 370.9, "wheel": "rear right", "m": 0.0089}, {"d": 371.7, "wheel": "front left", "m": 0.0092}, {"d": 371.7, "wheel": "rear right", "m": 0.0085}, {"d": 372.6, "wheel": "front left", "m": 0.0096}, {"d": 372.6, "wheel": "rear right", "m": 0.008}, {"d": 373.4, "wheel": "front left", "m": 0.01}, {"d": 373.4, "wheel": "rear right", "m": 0.0076}, {"d": 374.2, "wheel": "front left", "m": 0.0104}, {"d": 374.2, "wheel": "rear right", "m": 0.0072}, {"d": 375.0, "wheel": "front left", "m": 0.0107}, {"d": 375.0, "wheel": "rear right", "m": 0.0068}, {"d": 375.8, "wheel": "front left", "m": 0.0111}, {"d": 375.8, "wheel": "rear right", "m": 0.0065}, {"d": 376.6, "wheel": "front left", "m": 0.0114}, {"d": 376.6, "wheel": "rear right", "m": 0.0061}, {"d": 377.4, "wheel": "front left", "m": 0.0117}, {"d": 377.4, "wheel": "rear right", "m": 0.0058}, {"d": 378.2, "wheel": "front left", "m": 0.012}, {"d": 378.2, "wheel": "rear right", "m": 0.0054}, {"d": 379.0, "wheel": "front left", "m": 0.0123}, {"d": 379.0, "wheel": "rear right", "m": 0.0051}, {"d": 379.8, "wheel": "front left", "m": 0.0126}, {"d": 379.8, "wheel": "rear right", "m": 0.0048}, {"d": 380.6, "wheel": "front left", "m": 0.0129}, {"d": 380.6, "wheel": "rear right", "m": 0.0045}, {"d": 381.5, "wheel": "front left", "m": 0.0131}, {"d": 381.5, "wheel": "rear right", "m": 0.0042}, {"d": 382.3, "wheel": "front left", "m": 0.0133}, {"d": 382.3, "wheel": "rear right", "m": 0.004}, {"d": 383.1, "wheel": "front left", "m": 0.0136}, {"d": 383.1, "wheel": "rear right", "m": 0.0037}, {"d": 383.9, "wheel": "front left", "m": 0.0138}, {"d": 383.9, "wheel": "rear right", "m": 0.0035}, {"d": 384.7, "wheel": "front left", "m": 0.014}, {"d": 384.7, "wheel": "rear right", "m": 0.0032}, {"d": 385.5, "wheel": "front left", "m": 0.0142}, {"d": 385.5, "wheel": "rear right", "m": 0.003}, {"d": 386.3, "wheel": "front left", "m": 0.0144}, {"d": 386.3, "wheel": "rear right", "m": 0.0027}, {"d": 387.1, "wheel": "front left", "m": 0.0146}, {"d": 387.1, "wheel": "rear right", "m": 0.0025}, {"d": 387.9, "wheel": "front left", "m": 0.0148}, {"d": 387.9, "wheel": "rear right", "m": 0.0023}, {"d": 388.8, "wheel": "front left", "m": 0.015}, {"d": 388.8, "wheel": "rear right", "m": 0.0022}, {"d": 389.6, "wheel": "front left", "m": 0.0151}, {"d": 389.6, "wheel": "rear right", "m": 0.002}, {"d": 390.4, "wheel": "front left", "m": 0.0152}, {"d": 390.4, "wheel": "rear right", "m": 0.0018}, {"d": 391.2, "wheel": "front left", "m": 0.0154}, {"d": 391.2, "wheel": "rear right", "m": 0.0017}, {"d": 392.0, "wheel": "front left", "m": 0.0155}, {"d": 392.0, "wheel": "rear right", "m": 0.0016}, {"d": 392.8, "wheel": "front left", "m": 0.0156}, {"d": 392.8, "wheel": "rear right", "m": 0.0014}, {"d": 393.6, "wheel": "front left", "m": 0.0157}, {"d": 393.6, "wheel": "rear right", "m": 0.0013}, {"d": 394.4, "wheel": "front left", "m": 0.0158}, {"d": 394.4, "wheel": "rear right", "m": 0.0012}, {"d": 395.2, "wheel": "front left", "m": 0.0159}, {"d": 395.2, "wheel": "rear right", "m": 0.0011}, {"d": 396.1, "wheel": "front left", "m": 0.016}, {"d": 396.1, "wheel": "rear right", "m": 0.001}, {"d": 396.9, "wheel": "front left", "m": 0.016}, {"d": 396.9, "wheel": "rear right", "m": 0.0009}, {"d": 397.7, "wheel": "front left", "m": 0.0161}, {"d": 397.7, "wheel": "rear right", "m": 0.0008}, {"d": 398.5, "wheel": "front left", "m": 0.0162}, {"d": 398.5, "wheel": "rear right", "m": 0.0008}, {"d": 399.3, "wheel": "front left", "m": 0.039}, {"d": 399.3, "wheel": "rear right", "m": 0.0032}, {"d": 400.1, "wheel": "front left", "m": 0.0057}, {"d": 400.1, "wheel": "rear right", "m": 0.0011}, {"d": 400.9, "wheel": "front left", "m": 0.0308}, {"d": 400.9, "wheel": "rear right", "m": 0.0037}, {"d": 401.7, "wheel": "front left", "m": -0.0106}, {"d": 401.7, "wheel": "rear right", "m": -0.004}, {"d": 402.5, "wheel": "front left", "m": 0.0221}, {"d": 402.5, "wheel": "rear right", "m": 0.0241}, {"d": 403.4, "wheel": "front left", "m": 0.0101}, {"d": 403.4, "wheel": "rear right", "m": -0.0126}, {"d": 404.1, "wheel": "front left", "m": 0.0229}, {"d": 404.1, "wheel": "rear right", "m": -0.0205}, {"d": 404.9, "wheel": "front left", "m": 0.0275}, {"d": 404.9, "wheel": "rear right", "m": 0.01}, {"d": 405.8, "wheel": "front left", "m": 0.027}, {"d": 405.8, "wheel": "rear right", "m": -0.0168}, {"d": 406.6, "wheel": "front left", "m": 0.0339}, {"d": 406.6, "wheel": "rear right", "m": -0.0071}, {"d": 407.4, "wheel": "front left", "m": 0.0237}, {"d": 407.4, "wheel": "rear right", "m": 0.012}, {"d": 408.1, "wheel": "front left", "m": 0.0371}, {"d": 408.1, "wheel": "rear right", "m": -0.0173}, {"d": 408.9, "wheel": "front left", "m": 0.0198}, {"d": 408.9, "wheel": "rear right", "m": 0.0058}, {"d": 409.7, "wheel": "front left", "m": 0.0376}, {"d": 409.7, "wheel": "rear right", "m": -0.003}, {"d": 410.5, "wheel": "front left", "m": 0.0342}, {"d": 410.5, "wheel": "rear right", "m": 0.0268}, {"d": 411.3, "wheel": "front left", "m": 0.0285}, {"d": 411.3, "wheel": "rear right", "m": 0.0126}, {"d": 412.1, "wheel": "front left", "m": 0.0293}, {"d": 412.1, "wheel": "rear right", "m": -0.0084}, {"d": 412.9, "wheel": "front left", "m": 0.0119}, {"d": 412.9, "wheel": "rear right", "m": -0.0075}, {"d": 413.7, "wheel": "front left", "m": 0.0287}, {"d": 413.7, "wheel": "rear right", "m": -0.0097}, {"d": 414.5, "wheel": "front left", "m": 0.0135}, {"d": 414.5, "wheel": "rear right", "m": 0.0069}, {"d": 415.3, "wheel": "front left", "m": 0.0253}, {"d": 415.3, "wheel": "rear right", "m": -0.0205}, {"d": 416.1, "wheel": "front left", "m": 0.0149}, {"d": 416.1, "wheel": "rear right", "m": 0.0162}, {"d": 416.8, "wheel": "front left", "m": 0.0217}, {"d": 416.8, "wheel": "rear right", "m": -0.0116}, {"d": 417.6, "wheel": "front left", "m": 0.0222}, {"d": 417.6, "wheel": "rear right", "m": -0.0148}, {"d": 418.4, "wheel": "front left", "m": 0.0355}, {"d": 418.4, "wheel": "rear right", "m": 0.0007}, {"d": 419.2, "wheel": "front left", "m": 0.0271}, {"d": 419.2, "wheel": "rear right", "m": -0.0057}, {"d": 420.0, "wheel": "front left", "m": 0.0223}, {"d": 420.0, "wheel": "rear right", "m": -0.0043}, {"d": 420.8, "wheel": "front left", "m": 0.0337}, {"d": 420.8, "wheel": "rear right", "m": 0.0049}, {"d": 421.6, "wheel": "front left", "m": 0.0352}, {"d": 421.6, "wheel": "rear right", "m": 0.0124}, {"d": 422.3, "wheel": "front left", "m": 0.0397}, {"d": 422.3, "wheel": "rear right", "m": -0.0155}, {"d": 423.1, "wheel": "front left", "m": 0.0267}, {"d": 423.1, "wheel": "rear right", "m": -0.0075}, {"d": 423.9, "wheel": "front left", "m": 0.0377}, {"d": 423.9, "wheel": "rear right", "m": -0.0012}, {"d": 424.7, "wheel": "front left", "m": 0.0313}, {"d": 424.7, "wheel": "rear right", "m": -0.0104}, {"d": 425.5, "wheel": "front left", "m": 0.0329}, {"d": 425.5, "wheel": "rear right", "m": 0.0037}, {"d": 426.3, "wheel": "front left", "m": 0.0168}, {"d": 426.3, "wheel": "rear right", "m": -0.0135}, {"d": 427.0, "wheel": "front left", "m": 0.03}, {"d": 427.0, "wheel": "rear right", "m": 0.0151}, {"d": 427.8, "wheel": "front left", "m": 0.0261}, {"d": 427.8, "wheel": "rear right", "m": 0.0017}, {"d": 428.6, "wheel": "front left", "m": 0.0279}, {"d": 428.6, "wheel": "rear right", "m": -0.0196}, {"d": 429.4, "wheel": "front left", "m": 0.0145}, {"d": 429.4, "wheel": "rear right", "m": -0.004}, {"d": 430.2, "wheel": "front left", "m": 0.0288}, {"d": 430.2, "wheel": "rear right", "m": 0.0008}, {"d": 430.9, "wheel": "front left", "m": 0.0175}, {"d": 430.9, "wheel": "rear right", "m": -0.0155}, {"d": 431.7, "wheel": "front left", "m": 0.0244}, {"d": 431.7, "wheel": "rear right", "m": 0.006}, {"d": 432.5, "wheel": "front left", "m": 0.0092}, {"d": 432.5, "wheel": "rear right", "m": -0.0162}, {"d": 433.3, "wheel": "front left", "m": 0.0227}, {"d": 433.3, "wheel": "rear right", "m": 0.0238}, {"d": 434.1, "wheel": "front left", "m": 0.0223}, {"d": 434.1, "wheel": "rear right", "m": -0.0054}, {"d": 434.9, "wheel": "front left", "m": 0.0183}, {"d": 434.9, "wheel": "rear right", "m": -0.0146}, {"d": 435.6, "wheel": "front left", "m": 0.0192}, {"d": 435.6, "wheel": "rear right", "m": 0.0038}, {"d": 436.4, "wheel": "front left", "m": 0.0252}, {"d": 436.4, "wheel": "rear right", "m": -0.0078}, {"d": 437.2, "wheel": "front left", "m": 0.0307}, {"d": 437.2, "wheel": "rear right", "m": 0.0191}, {"d": 438.0, "wheel": "front left", "m": 0.0218}, {"d": 438.0, "wheel": "rear right", "m": -0.0051}, {"d": 438.8, "wheel": "front left", "m": 0.0262}, {"d": 438.8, "wheel": "rear right", "m": -0.0057}, {"d": 439.6, "wheel": "front left", "m": 0.0087}, {"d": 439.6, "wheel": "rear right", "m": 0.0048}, {"d": 440.3, "wheel": "front left", "m": 0.0133}, {"d": 440.3, "wheel": "rear right", "m": 0.0146}, {"d": 441.1, "wheel": "front left", "m": 0.0162}, {"d": 441.1, "wheel": "rear right", "m": 0.0043}, {"d": 441.9, "wheel": "front left", "m": 0.0196}, {"d": 441.9, "wheel": "rear right", "m": -0.0036}, {"d": 442.7, "wheel": "front left", "m": 0.0196}, {"d": 442.7, "wheel": "rear right", "m": -0.0142}, {"d": 443.5, "wheel": "front left", "m": 0.0201}, {"d": 443.5, "wheel": "rear right", "m": -0.0051}, {"d": 444.3, "wheel": "front left", "m": 0.0196}, {"d": 444.3, "wheel": "rear right", "m": 0.0016}, {"d": 445.1, "wheel": "front left", "m": 0.019}, {"d": 445.1, "wheel": "rear right", "m": 0.0055}, {"d": 445.9, "wheel": "front left", "m": 0.0185}, {"d": 445.9, "wheel": "rear right", "m": 0.0067}, {"d": 446.7, "wheel": "front left", "m": 0.0179}, {"d": 446.7, "wheel": "rear right", "m": 0.0062}, {"d": 447.4, "wheel": "front left", "m": 0.0173}, {"d": 447.4, "wheel": "rear right", "m": 0.0049}, {"d": 448.2, "wheel": "front left", "m": 0.0168}, {"d": 448.2, "wheel": "rear right", "m": 0.0034}, {"d": 449.1, "wheel": "front left", "m": 0.0162}, {"d": 449.1, "wheel": "rear right", "m": 0.0021}, {"d": 449.9, "wheel": "front left", "m": 0.0157}, {"d": 449.9, "wheel": "rear right", "m": 0.0013}, {"d": 450.6, "wheel": "front left", "m": 0.0154}, {"d": 450.6, "wheel": "rear right", "m": 0.0008}, {"d": 451.4, "wheel": "front left", "m": 0.0151}, {"d": 451.4, "wheel": "rear right", "m": 0.0006}, {"d": 452.3, "wheel": "front left", "m": 0.015}, {"d": 452.3, "wheel": "rear right", "m": 0.0007}, {"d": 453.1, "wheel": "front left", "m": 0.0149}, {"d": 453.1, "wheel": "rear right", "m": 0.001}, {"d": 453.9, "wheel": "front left", "m": 0.0149}, {"d": 453.9, "wheel": "rear right", "m": 0.0012}, {"d": 454.7, "wheel": "front left", "m": 0.0149}, {"d": 454.7, "wheel": "rear right", "m": 0.0015}, {"d": 455.5, "wheel": "front left", "m": 0.0149}, {"d": 455.5, "wheel": "rear right", "m": 0.0018}, {"d": 456.3, "wheel": "front left", "m": 0.0148}, {"d": 456.3, "wheel": "rear right", "m": 0.002}, {"d": 457.1, "wheel": "front left", "m": 0.0148}, {"d": 457.1, "wheel": "rear right", "m": 0.0022}, {"d": 457.9, "wheel": "front left", "m": 0.0148}, {"d": 457.9, "wheel": "rear right", "m": 0.0023}, {"d": 458.7, "wheel": "front left", "m": 0.0147}, {"d": 458.7, "wheel": "rear right", "m": 0.0024}, {"d": 459.5, "wheel": "front left", "m": 0.0147}, {"d": 459.5, "wheel": "rear right", "m": 0.0025}, {"d": 460.3, "wheel": "front left", "m": 0.0146}, {"d": 460.3, "wheel": "rear right", "m": 0.0025}, {"d": 461.1, "wheel": "front left", "m": 0.0145}, {"d": 461.1, "wheel": "rear right", "m": 0.0026}, {"d": 461.9, "wheel": "front left", "m": 0.0145}, {"d": 461.9, "wheel": "rear right", "m": 0.0027}, {"d": 462.8, "wheel": "front left", "m": 0.0144}, {"d": 462.8, "wheel": "rear right", "m": 0.0027}, {"d": 463.6, "wheel": "front left", "m": 0.0143}, {"d": 463.6, "wheel": "rear right", "m": 0.0028}, {"d": 464.4, "wheel": "front left", "m": 0.0143}, {"d": 464.4, "wheel": "rear right", "m": 0.0029}, {"d": 465.2, "wheel": "front left", "m": 0.0142}, {"d": 465.2, "wheel": "rear right", "m": 0.0029}, {"d": 466.0, "wheel": "front left", "m": 0.0142}, {"d": 466.0, "wheel": "rear right", "m": 0.003}, {"d": 466.8, "wheel": "front left", "m": 0.0141}, {"d": 466.8, "wheel": "rear right", "m": 0.003}, {"d": 467.6, "wheel": "front left", "m": 0.0141}, {"d": 467.6, "wheel": "rear right", "m": 0.0031}, {"d": 468.4, "wheel": "front left", "m": 0.0141}, {"d": 468.4, "wheel": "rear right", "m": 0.0031}, {"d": 469.2, "wheel": "front left", "m": 0.014}, {"d": 469.2, "wheel": "rear right", "m": 0.0032}, {"d": 470.0, "wheel": "front left", "m": 0.014}, {"d": 470.0, "wheel": "rear right", "m": 0.0032}, {"d": 470.9, "wheel": "front left", "m": 0.0139}, {"d": 470.9, "wheel": "rear right", "m": 0.0033}, {"d": 471.7, "wheel": "front left", "m": 0.0139}, {"d": 471.7, "wheel": "rear right", "m": 0.0033}, {"d": 472.5, "wheel": "front left", "m": 0.0139}, {"d": 472.5, "wheel": "rear right", "m": 0.0034}, {"d": 473.3, "wheel": "front left", "m": 0.0139}, {"d": 473.3, "wheel": "rear right", "m": 0.0034}, {"d": 474.1, "wheel": "front left", "m": 0.0138}, {"d": 474.1, "wheel": "rear right", "m": 0.0034}, {"d": 474.9, "wheel": "front left", "m": 0.0138}, {"d": 474.9, "wheel": "rear right", "m": 0.0035}, {"d": 475.7, "wheel": "front left", "m": 0.0138}, {"d": 475.7, "wheel": "rear right", "m": 0.0035}, {"d": 476.5, "wheel": "front left", "m": 0.0137}, {"d": 476.5, "wheel": "rear right", "m": 0.0035}, {"d": 477.4, "wheel": "front left", "m": 0.0137}, {"d": 477.4, "wheel": "rear right", "m": 0.0036}, {"d": 478.2, "wheel": "front left", "m": 0.0137}, {"d": 478.2, "wheel": "rear right", "m": 0.0036}, {"d": 479.0, "wheel": "front left", "m": 0.0137}, {"d": 479.0, "wheel": "rear right", "m": 0.0036}, {"d": 479.8, "wheel": "front left", "m": 0.0136}, {"d": 479.8, "wheel": "rear right", "m": 0.0037}, {"d": 480.6, "wheel": "front left", "m": 0.0136}, {"d": 480.6, "wheel": "rear right", "m": 0.0037}, {"d": 481.4, "wheel": "front left", "m": 0.0136}, {"d": 481.4, "wheel": "rear right", "m": 0.0037}, {"d": 482.2, "wheel": "front left", "m": 0.0136}, {"d": 482.2, "wheel": "rear right", "m": 0.0037}, {"d": 483.0, "wheel": "front left", "m": 0.0136}, {"d": 483.0, "wheel": "rear right", "m": 0.0037}, {"d": 483.9, "wheel": "front left", "m": 0.0136}, {"d": 483.9, "wheel": "rear right", "m": 0.0037}, {"d": 484.7, "wheel": "front left", "m": 0.0136}, {"d": 484.7, "wheel": "rear right", "m": 0.0038}, {"d": 485.5, "wheel": "front left", "m": 0.0136}, {"d": 485.5, "wheel": "rear right", "m": 0.0038}, {"d": 486.3, "wheel": "front left", "m": 0.0135}, {"d": 486.3, "wheel": "rear right", "m": 0.0038}, {"d": 487.1, "wheel": "front left", "m": 0.0135}, {"d": 487.1, "wheel": "rear right", "m": 0.0038}, {"d": 487.9, "wheel": "front left", "m": 0.0135}, {"d": 487.9, "wheel": "rear right", "m": 0.0038}, {"d": 488.7, "wheel": "front left", "m": 0.0135}, {"d": 488.7, "wheel": "rear right", "m": 0.0038}, {"d": 489.5, "wheel": "front left", "m": 0.0135}, {"d": 489.5, "wheel": "rear right", "m": 0.0038}, {"d": 490.4, "wheel": "front left", "m": 0.0135}, {"d": 490.4, "wheel": "rear right", "m": 0.0038}, {"d": 491.2, "wheel": "front left", "m": 0.0135}, {"d": 491.2, "wheel": "rear right", "m": 0.0038}, {"d": 492.0, "wheel": "front left", "m": 0.0135}, {"d": 492.0, "wheel": "rear right", "m": 0.0038}, {"d": 492.8, "wheel": "front left", "m": 0.0135}, {"d": 492.8, "wheel": "rear right", "m": 0.0039}, {"d": 493.6, "wheel": "front left", "m": 0.0135}, {"d": 493.6, "wheel": "rear right", "m": 0.0039}, {"d": 494.4, "wheel": "front left", "m": 0.0134}, {"d": 494.4, "wheel": "rear right", "m": 0.0039}, {"d": 495.2, "wheel": "front left", "m": 0.0134}, {"d": 495.2, "wheel": "rear right", "m": 0.0039}, {"d": 496.0, "wheel": "front left", "m": 0.0134}, {"d": 496.0, "wheel": "rear right", "m": 0.004}, {"d": 496.9, "wheel": "front left", "m": 0.0134}, {"d": 496.9, "wheel": "rear right", "m": 0.004}, {"d": 497.7, "wheel": "front left", "m": 0.0134}, {"d": 497.7, "wheel": "rear right", "m": 0.004}, {"d": 498.5, "wheel": "front left", "m": 0.0134}, {"d": 498.5, "wheel": "rear right", "m": 0.004}, {"d": 499.3, "wheel": "front left", "m": 0.0133}, {"d": 499.3, "wheel": "rear right", "m": 0.004}, {"d": 500.1, "wheel": "front left", "m": 0.0133}, {"d": 500.1, "wheel": "rear right", "m": 0.004}, {"d": 500.9, "wheel": "front left", "m": 0.0133}, {"d": 500.9, "wheel": "rear right", "m": 0.004}, {"d": 501.7, "wheel": "front left", "m": 0.0133}, {"d": 501.7, "wheel": "rear right", "m": 0.004}, {"d": 502.5, "wheel": "front left", "m": 0.0133}, {"d": 502.5, "wheel": "rear right", "m": 0.004}, {"d": 503.4, "wheel": "front left", "m": 0.0133}, {"d": 503.4, "wheel": "rear right", "m": 0.004}, {"d": 504.2, "wheel": "front left", "m": 0.0133}, {"d": 504.2, "wheel": "rear right", "m": 0.004}, {"d": 505.0, "wheel": "front left", "m": 0.0133}, {"d": 505.0, "wheel": "rear right", "m": 0.004}, {"d": 505.8, "wheel": "front left", "m": 0.0133}, {"d": 505.8, "wheel": "rear right", "m": 0.004}, {"d": 506.6, "wheel": "front left", "m": 0.0133}, {"d": 506.6, "wheel": "rear right", "m": 0.004}, {"d": 507.4, "wheel": "front left", "m": 0.0133}, {"d": 507.4, "wheel": "rear right", "m": 0.004}, {"d": 508.2, "wheel": "front left", "m": 0.0133}, {"d": 508.2, "wheel": "rear right", "m": 0.004}, {"d": 509.1, "wheel": "front left", "m": 0.0133}, {"d": 509.1, "wheel": "rear right", "m": 0.004}, {"d": 509.9, "wheel": "front left", "m": 0.0133}, {"d": 509.9, "wheel": "rear right", "m": 0.004}, {"d": 510.7, "wheel": "front left", "m": 0.0133}, {"d": 510.7, "wheel": "rear right", "m": 0.004}, {"d": 511.5, "wheel": "front left", "m": 0.0134}, {"d": 511.5, "wheel": "rear right", "m": 0.004}, {"d": 512.3, "wheel": "front left", "m": 0.0134}, {"d": 512.3, "wheel": "rear right", "m": 0.004}, {"d": 513.1, "wheel": "front left", "m": 0.0134}, {"d": 513.1, "wheel": "rear right", "m": 0.004}, {"d": 513.9, "wheel": "front left", "m": 0.0134}, {"d": 513.9, "wheel": "rear right", "m": 0.004}, {"d": 514.7, "wheel": "front left", "m": 0.0134}, {"d": 514.7, "wheel": "rear right", "m": 0.004}, {"d": 515.5, "wheel": "front left", "m": 0.0134}, {"d": 515.5, "wheel": "rear right", "m": 0.004}, {"d": 516.4, "wheel": "front left", "m": 0.0134}, {"d": 516.4, "wheel": "rear right", "m": 0.004}, {"d": 517.2, "wheel": "front left", "m": 0.0134}, {"d": 517.2, "wheel": "rear right", "m": 0.004}, {"d": 518.0, "wheel": "front left", "m": 0.0134}, {"d": 518.0, "wheel": "rear right", "m": 0.004}, {"d": 518.8, "wheel": "front left", "m": 0.0134}, {"d": 518.8, "wheel": "rear right", "m": 0.004}, {"d": 519.6, "wheel": "front left", "m": 0.042}, {"d": 519.6, "wheel": "rear right", "m": 0.004}, {"d": 520.4, "wheel": "front left", "m": 0.0521}, {"d": 520.4, "wheel": "rear right", "m": 0.0114}, {"d": 521.2, "wheel": "front left", "m": -0.0044}, {"d": 521.2, "wheel": "rear right", "m": 0.012}, {"d": 522.0, "wheel": "front left", "m": -0.0023}, {"d": 522.0, "wheel": "rear right", "m": 0.0111}, {"d": 522.9, "wheel": "front left", "m": -0.0004}, {"d": 522.9, "wheel": "rear right", "m": 0.0068}, {"d": 523.7, "wheel": "front left", "m": 0.0008}, {"d": 523.7, "wheel": "rear right", "m": -0.0042}, {"d": 524.5, "wheel": "front left", "m": 0.0051}, {"d": 524.5, "wheel": "rear right", "m": -0.0096}, {"d": 525.3, "wheel": "front left", "m": 0.0096}, {"d": 525.3, "wheel": "rear right", "m": -0.0072}, {"d": 526.1, "wheel": "front left", "m": 0.0122}, {"d": 526.1, "wheel": "rear right", "m": -0.0039}, {"d": 526.9, "wheel": "front left", "m": 0.0143}, {"d": 526.9, "wheel": "rear right", "m": -0.0003}, {"d": 527.7, "wheel": "front left", "m": 0.0158}, {"d": 527.7, "wheel": "rear right", "m": 0.0026}, {"d": 528.5, "wheel": "front left", "m": 0.0167}, {"d": 528.5, "wheel": "rear right", "m": 0.0042}, {"d": 529.3, "wheel": "front left", "m": 0.017}, {"d": 529.3, "wheel": "rear right", "m": 0.0048}, {"d": 530.1, "wheel": "front left", "m": 0.0169}, {"d": 530.1, "wheel": "rear right", "m": 0.0047}, {"d": 531.0, "wheel": "front left", "m": 0.0164}, {"d": 531.0, "wheel": "rear right", "m": 0.0042}, {"d": 531.8, "wheel": "front left", "m": 0.0158}, {"d": 531.8, "wheel": "rear right", "m": 0.0038}, {"d": 532.6, "wheel": "front left", "m": 0.0151}, {"d": 532.6, "wheel": "rear right", "m": 0.0034}, {"d": 533.4, "wheel": "front left", "m": 0.0145}, {"d": 533.4, "wheel": "rear right", "m": 0.0032}, {"d": 534.2, "wheel": "front left", "m": 0.014}, {"d": 534.2, "wheel": "rear right", "m": 0.0031}, {"d": 535.0, "wheel": "front left", "m": 0.0137}, {"d": 535.0, "wheel": "rear right", "m": 0.0031}, {"d": 535.8, "wheel": "front left", "m": 0.0135}, {"d": 535.8, "wheel": "rear right", "m": 0.0032}, {"d": 536.6, "wheel": "front left", "m": 0.0134}, {"d": 536.6, "wheel": "rear right", "m": 0.0033}, {"d": 537.4, "wheel": "front left", "m": 0.0134}, {"d": 537.4, "wheel": "rear right", "m": 0.0034}, {"d": 538.2, "wheel": "front left", "m": 0.0135}, {"d": 538.2, "wheel": "rear right", "m": 0.0035}, {"d": 539.1, "wheel": "front left", "m": 0.0136}, {"d": 539.1, "wheel": "rear right", "m": 0.0035}, {"d": 539.9, "wheel": "front left", "m": 0.0136}, {"d": 539.9, "wheel": "rear right", "m": 0.0036}, {"d": 540.7, "wheel": "front left", "m": 0.0137}, {"d": 540.7, "wheel": "rear right", "m": 0.0036}, {"d": 541.5, "wheel": "front left", "m": 0.0137}, {"d": 541.5, "wheel": "rear right", "m": 0.0037}, {"d": 542.3, "wheel": "front left", "m": 0.0137}, {"d": 542.3, "wheel": "rear right", "m": 0.0037}, {"d": 543.1, "wheel": "front left", "m": 0.0137}, {"d": 543.1, "wheel": "rear right", "m": 0.0037}, {"d": 543.9, "wheel": "front left", "m": 0.0136}, {"d": 543.9, "wheel": "rear right", "m": 0.0037}, {"d": 544.8, "wheel": "front left", "m": 0.0136}, {"d": 544.8, "wheel": "rear right", "m": 0.0037}, {"d": 545.6, "wheel": "front left", "m": 0.0136}, {"d": 545.6, "wheel": "rear right", "m": 0.0037}, {"d": 546.4, "wheel": "front left", "m": 0.0136}, {"d": 546.4, "wheel": "rear right", "m": 0.0037}, {"d": 547.2, "wheel": "front left", "m": 0.0136}, {"d": 547.2, "wheel": "rear right", "m": 0.0037}, {"d": 548.0, "wheel": "front left", "m": 0.0136}, {"d": 548.0, "wheel": "rear right", "m": 0.0037}, {"d": 548.8, "wheel": "front left", "m": 0.0136}, {"d": 548.8, "wheel": "rear right", "m": 0.0037}, {"d": 549.6, "wheel": "front left", "m": 0.0136}, {"d": 549.6, "wheel": "rear right", "m": 0.0037}, {"d": 550.4, "wheel": "front left", "m": 0.0136}, {"d": 550.4, "wheel": "rear right", "m": 0.0037}, {"d": 551.2, "wheel": "front left", "m": 0.0136}, {"d": 551.2, "wheel": "rear right", "m": 0.0037}, {"d": 552.1, "wheel": "front left", "m": 0.0136}, {"d": 552.1, "wheel": "rear right", "m": 0.0037}, {"d": 552.9, "wheel": "front left", "m": 0.0136}, {"d": 552.9, "wheel": "rear right", "m": 0.0037}, {"d": 553.7, "wheel": "front left", "m": 0.0136}, {"d": 553.7, "wheel": "rear right", "m": 0.0038}, {"d": 554.5, "wheel": "front left", "m": 0.0136}, {"d": 554.5, "wheel": "rear right", "m": 0.0038}, {"d": 555.3, "wheel": "front left", "m": 0.0136}, {"d": 555.3, "wheel": "rear right", "m": 0.0038}, {"d": 556.1, "wheel": "front left", "m": 0.0135}, {"d": 556.1, "wheel": "rear right", "m": 0.0039}, {"d": 556.9, "wheel": "front left", "m": 0.0135}, {"d": 556.9, "wheel": "rear right", "m": 0.0039}, {"d": 557.8, "wheel": "front left", "m": 0.0135}, {"d": 557.8, "wheel": "rear right", "m": 0.0039}, {"d": 558.6, "wheel": "front left", "m": 0.0135}, {"d": 558.6, "wheel": "rear right", "m": 0.0039}, {"d": 559.4, "wheel": "front left", "m": 0.0141}, {"d": 559.4, "wheel": "rear right", "m": 0.0055}, {"d": 560.2, "wheel": "front left", "m": 0.0133}, {"d": 560.2, "wheel": "rear right", "m": 0.0008}, {"d": 561.0, "wheel": "front left", "m": 0.0137}, {"d": 561.0, "wheel": "rear right", "m": 0.0006}, {"d": 561.8, "wheel": "front left", "m": 0.0144}, {"d": 561.8, "wheel": "rear right", "m": 0.0002}, {"d": 562.6, "wheel": "front left", "m": 0.0142}, {"d": 562.6, "wheel": "rear right", "m": 0.0054}, {"d": 563.4, "wheel": "front left", "m": 0.0161}, {"d": 563.4, "wheel": "rear right", "m": 0.0133}, {"d": 564.2, "wheel": "front left", "m": 0.0155}, {"d": 564.2, "wheel": "rear right", "m": 0.0004}, {"d": 565.1, "wheel": "front left", "m": 0.0152}, {"d": 565.1, "wheel": "rear right", "m": 0.0012}, {"d": 565.9, "wheel": "front left", "m": 0.0147}, {"d": 565.9, "wheel": "rear right", "m": 0.0026}, {"d": 566.7, "wheel": "front left", "m": 0.0143}, {"d": 566.7, "wheel": "rear right", "m": 0.0035}, {"d": 567.5, "wheel": "front left", "m": 0.0139}, {"d": 567.5, "wheel": "rear right", "m": 0.0041}, {"d": 568.3, "wheel": "front left", "m": 0.0136}, {"d": 568.3, "wheel": "rear right", "m": 0.0044}, {"d": 569.1, "wheel": "front left", "m": 0.0134}, {"d": 569.1, "wheel": "rear right", "m": 0.0045}, {"d": 569.9, "wheel": "front left", "m": 0.0133}, {"d": 569.9, "wheel": "rear right", "m": 0.0044}, {"d": 570.7, "wheel": "front left", "m": 0.0132}, {"d": 570.7, "wheel": "rear right", "m": 0.0043}, {"d": 571.5, "wheel": "front left", "m": 0.0132}, {"d": 571.5, "wheel": "rear right", "m": 0.0042}, {"d": 572.4, "wheel": "front left", "m": 0.0132}, {"d": 572.4, "wheel": "rear right", "m": 0.0041}, {"d": 573.2, "wheel": "front left", "m": 0.0132}, {"d": 573.2, "wheel": "rear right", "m": 0.004}, {"d": 574.0, "wheel": "front left", "m": 0.0133}, {"d": 574.0, "wheel": "rear right", "m": 0.0039}, {"d": 574.8, "wheel": "front left", "m": 0.0133}, {"d": 574.8, "wheel": "rear right", "m": 0.0039}, {"d": 575.6, "wheel": "front left", "m": 0.0133}, {"d": 575.6, "wheel": "rear right", "m": 0.0039}, {"d": 576.4, "wheel": "front left", "m": 0.0134}, {"d": 576.4, "wheel": "rear right", "m": 0.0039}, {"d": 577.2, "wheel": "front left", "m": 0.0134}, {"d": 577.2, "wheel": "rear right", "m": 0.0039}, {"d": 578.0, "wheel": "front left", "m": 0.0134}, {"d": 578.0, "wheel": "rear right", "m": 0.0039}, {"d": 578.9, "wheel": "front left", "m": 0.0134}, {"d": 578.9, "wheel": "rear right", "m": 0.004}, {"d": 579.7, "wheel": "front left", "m": 0.0134}, {"d": 579.7, "wheel": "rear right", "m": 0.0039}, {"d": 580.5, "wheel": "front left", "m": 0.0134}, {"d": 580.5, "wheel": "rear right", "m": 0.0039}, {"d": 581.3, "wheel": "front left", "m": 0.0134}, {"d": 581.3, "wheel": "rear right", "m": 0.0039}, {"d": 582.1, "wheel": "front left", "m": 0.0134}, {"d": 582.1, "wheel": "rear right", "m": 0.0039}, {"d": 582.9, "wheel": "front left", "m": 0.0134}, {"d": 582.9, "wheel": "rear right", "m": 0.0039}, {"d": 583.7, "wheel": "front left", "m": 0.0134}, {"d": 583.7, "wheel": "rear right", "m": 0.0039}, {"d": 584.5, "wheel": "front left", "m": 0.0134}, {"d": 584.5, "wheel": "rear right", "m": 0.0039}, {"d": 585.4, "wheel": "front left", "m": 0.0134}, {"d": 585.4, "wheel": "rear right", "m": 0.0039}, {"d": 586.2, "wheel": "front left", "m": 0.0135}, {"d": 586.2, "wheel": "rear right", "m": 0.0039}, {"d": 587.0, "wheel": "front left", "m": 0.0135}, {"d": 587.0, "wheel": "rear right", "m": 0.0039}, {"d": 587.8, "wheel": "front left", "m": 0.0135}, {"d": 587.8, "wheel": "rear right", "m": 0.0039}, {"d": 588.6, "wheel": "front left", "m": 0.0135}, {"d": 588.6, "wheel": "rear right", "m": 0.0039}, {"d": 589.4, "wheel": "front left", "m": 0.0135}, {"d": 589.4, "wheel": "rear right", "m": 0.0039}, {"d": 590.2, "wheel": "front left", "m": 0.0135}, {"d": 590.2, "wheel": "rear right", "m": 0.0039}, {"d": 591.0, "wheel": "front left", "m": 0.0134}, {"d": 591.0, "wheel": "rear right", "m": 0.0039}, {"d": 591.9, "wheel": "front left", "m": 0.0134}, {"d": 591.9, "wheel": "rear right", "m": 0.004}, {"d": 592.7, "wheel": "front left", "m": 0.0134}, {"d": 592.7, "wheel": "rear right", "m": 0.004}, {"d": 593.5, "wheel": "front left", "m": 0.0134}, {"d": 593.5, "wheel": "rear right", "m": 0.0039}, {"d": 594.3, "wheel": "front left", "m": 0.0134}, {"d": 594.3, "wheel": "rear right", "m": 0.0039}, {"d": 595.1, "wheel": "front left", "m": 0.0134}, {"d": 595.1, "wheel": "rear right", "m": 0.0039}, {"d": 595.9, "wheel": "front left", "m": 0.0134}, {"d": 595.9, "wheel": "rear right", "m": 0.0039}, {"d": 596.7, "wheel": "front left", "m": 0.0134}, {"d": 596.7, "wheel": "rear right", "m": 0.0039}, {"d": 597.5, "wheel": "front left", "m": 0.0134}, {"d": 597.5, "wheel": "rear right", "m": 0.0039}, {"d": 598.4, "wheel": "front left", "m": 0.0135}, {"d": 598.4, "wheel": "rear right", "m": 0.0039}, {"d": 599.2, "wheel": "front left", "m": 0.0135}, {"d": 599.2, "wheel": "rear right", "m": 0.0039}, {"d": 600.0, "wheel": "front left", "m": 0.0135}, {"d": 600.0, "wheel": "rear right", "m": 0.0039}]}, "mark": {"type": "line", "strokeWidth": 1, "tooltip": true}, "encoding": {"x": {"field": "d", "type": "quantitative", "title": "Distance (m)"}, "y": {"field": "m", "type": "quantitative", "title": "Wheel travel (m, bump +)"}, "color": {"field": "wheel", "type": "nominal", "title": null}}}
```
```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "test.pickup.bumps_60: body vertical acceleration along the course", "width": "container", "height": 160, "data": {"values": [{"d": 240.7, "g": 0.0}, {"d": 241.6, "g": -0.0}, {"d": 242.4, "g": 0.0}, {"d": 243.2, "g": -0.0}, {"d": 244.0, "g": 0.0}, {"d": 244.8, "g": -0.0}, {"d": 245.6, "g": -0.0}, {"d": 246.4, "g": -0.0}, {"d": 247.2, "g": 0.0}, {"d": 248.1, "g": 0.0}, {"d": 248.9, "g": 0.746}, {"d": 249.7, "g": -0.517}, {"d": 250.5, "g": -0.229}, {"d": 251.3, "g": -0.09}, {"d": 252.1, "g": -0.033}, {"d": 252.9, "g": -0.11}, {"d": 253.7, "g": -0.156}, {"d": 254.5, "g": -0.14}, {"d": 255.3, "g": -0.038}, {"d": 256.2, "g": 0.001}, {"d": 257.0, "g": 0.053}, {"d": 257.8, "g": 0.091}, {"d": 258.6, "g": 0.098}, {"d": 259.4, "g": 0.069}, {"d": 260.2, "g": 0.038}, {"d": 261.0, "g": 0.011}, {"d": 261.8, "g": -0.01}, {"d": 262.6, "g": -0.022}, {"d": 263.4, "g": -0.025}, {"d": 264.3, "g": -0.022}, {"d": 265.1, "g": -0.017}, {"d": 265.9, "g": -0.011}, {"d": 266.7, "g": -0.006}, {"d": 267.5, "g": -0.002}, {"d": 268.3, "g": 0.001}, {"d": 269.1, "g": 0.003}, {"d": 269.9, "g": 0.004}, {"d": 270.8, "g": 0.003}, {"d": 271.6, "g": 0.003}, {"d": 272.4, "g": 0.001}, {"d": 273.2, "g": 0.001}, {"d": 274.0, "g": 0.0}, {"d": 274.8, "g": -0.0}, {"d": 275.6, "g": -0.0}, {"d": 276.4, "g": -0.0}, {"d": 277.3, "g": -0.0}, {"d": 278.1, "g": -0.0}, {"d": 278.9, "g": -0.0}, {"d": 279.7, "g": -0.0}, {"d": 280.5, "g": 0.0}, {"d": 281.3, "g": 0.0}, {"d": 282.1, "g": -0.0}, {"d": 282.9, "g": -0.0}, {"d": 283.8, "g": -0.0}, {"d": 284.6, "g": 0.0}, {"d": 285.4, "g": -0.0}, {"d": 286.2, "g": 0.0}, {"d": 287.0, "g": 0.0}, {"d": 287.8, "g": -0.0}, {"d": 288.6, "g": 0.0}, {"d": 289.4, "g": 0.0}, {"d": 290.3, "g": 0.0}, {"d": 291.1, "g": 0.0}, {"d": 291.9, "g": -0.0}, {"d": 292.7, "g": -0.0}, {"d": 293.5, "g": -0.0}, {"d": 294.3, "g": -0.0}, {"d": 295.1, "g": 0.0}, {"d": 296.0, "g": 0.0}, {"d": 296.8, "g": -0.0}, {"d": 297.6, "g": -0.0}, {"d": 298.4, "g": 0.0}, {"d": 299.2, "g": 0.0}, {"d": 300.0, "g": 0.0}, {"d": 300.8, "g": -0.0}, {"d": 301.6, "g": -0.0}, {"d": 302.5, "g": 0.0}, {"d": 303.3, "g": 0.0}, {"d": 304.1, "g": -0.0}, {"d": 304.9, "g": -0.0}, {"d": 305.7, "g": 0.0}, {"d": 306.5, "g": -0.0}, {"d": 307.3, "g": 0.0}, {"d": 308.1, "g": 0.0}, {"d": 309.0, "g": -0.0}, {"d": 309.8, "g": 0.0}, {"d": 310.6, "g": -0.0}, {"d": 311.4, "g": 0.0}, {"d": 312.2, "g": -0.0}, {"d": 313.0, "g": 0.0}, {"d": 313.8, "g": 0.0}, {"d": 314.7, "g": -0.0}, {"d": 315.5, "g": -0.0}, {"d": 316.3, "g": 0.0}, {"d": 317.1, "g": -0.0}, {"d": 317.9, "g": 0.0}, {"d": 318.7, "g": 0.138}, {"d": 319.5, "g": -0.469}, {"d": 320.2, "g": -0.434}, {"d": 321.0, "g": -0.327}, {"d": 321.8, "g": -0.063}, {"d": 322.6, "g": -0.12}, {"d": 323.3, "g": -0.142}, {"d": 324.1, "g": -0.254}, {"d": 324.8, "g": -0.246}, {"d": 325.6, "g": -0.31}, {"d": 326.3, "g": -0.194}, {"d": 327.1, "g": -0.022}, {"d": 327.9, "g": 0.132}, {"d": 328.6, "g": 0.112}, {"d": 329.4, "g": 0.176}, {"d": 330.2, "g": 0.325}, {"d": 331.0, "g": 0.226}, {"d": 331.7, "g": 0.055}, {"d": 332.5, "g": -0.195}, {"d": 333.3, "g": -0.417}, {"d": 334.0, "g": -0.095}, {"d": 334.8, "g": -0.129}, {"d": 335.6, "g": 0.001}, {"d": 336.4, "g": 0.122}, {"d": 337.1, "g": 0.204}, {"d": 337.9, "g": 0.164}, {"d": 338.7, "g": 0.107}, {"d": 339.5, "g": 0.053}, {"d": 340.3, "g": 0.002}, {"d": 341.1, "g": -0.034}, {"d": 341.9, "g": -0.057}, {"d": 342.7, "g": -0.058}, {"d": 343.5, "g": -0.043}, {"d": 344.3, "g": -0.026}, {"d": 345.1, "g": -0.012}, {"d": 345.9, "g": -0.001}, {"d": 346.7, "g": 0.005}, {"d": 347.5, "g": 0.009}, {"d": 348.3, "g": 0.009}, {"d": 349.1, "g": 0.008}, {"d": 349.9, "g": 0.006}, {"d": 350.7, "g": 0.004}, {"d": 351.5, "g": 0.002}, {"d": 352.3, "g": 0.001}, {"d": 353.1, "g": -0.001}, {"d": 353.9, "g": -0.0}, {"d": 354.7, "g": -0.001}, {"d": 355.5, "g": -0.001}, {"d": 356.3, "g": -0.001}, {"d": 357.1, "g": -0.001}, {"d": 358.0, "g": -0.0}, {"d": 358.8, "g": -0.0}, {"d": 359.6, "g": 0.0}, {"d": 360.4, "g": 0.0}, {"d": 361.2, "g": -0.0}, {"d": 362.0, "g": 0.0}, {"d": 362.8, "g": 0.0}, {"d": 363.6, "g": 0.0}, {"d": 364.4, "g": 0.0}, {"d": 365.2, "g": 0.0}, {"d": 366.1, "g": -0.0}, {"d": 366.9, "g": -0.0}, {"d": 367.7, "g": -0.0}, {"d": 368.5, "g": -0.0}, {"d": 369.3, "g": -0.0}, {"d": 370.1, "g": 0.0}, {"d": 370.9, "g": -0.0}, {"d": 371.7, "g": 0.0}, {"d": 372.6, "g": 0.0}, {"d": 373.4, "g": 0.0}, {"d": 374.2, "g": -0.0}, {"d": 375.0, "g": 0.0}, {"d": 375.8, "g": -0.0}, {"d": 376.6, "g": 0.0}, {"d": 377.4, "g": -0.0}, {"d": 378.2, "g": 0.0}, {"d": 379.0, "g": -0.0}, {"d": 379.8, "g": 0.0}, {"d": 380.6, "g": 0.0}, {"d": 381.5, "g": 0.0}, {"d": 382.3, "g": -0.0}, {"d": 383.1, "g": 0.0}, {"d": 383.9, "g": -0.0}, {"d": 384.7, "g": -0.0}, {"d": 385.5, "g": 0.0}, {"d": 386.3, "g": 0.0}, {"d": 387.1, "g": 0.0}, {"d": 387.9, "g": 0.0}, {"d": 388.8, "g": 0.0}, {"d": 389.6, "g": -0.0}, {"d": 390.4, "g": 0.0}, {"d": 391.2, "g": 0.0}, {"d": 392.0, "g": 0.0}, {"d": 392.8, "g": -0.0}, {"d": 393.6, "g": 0.0}, {"d": 394.4, "g": 0.0}, {"d": 395.2, "g": 0.0}, {"d": 396.1, "g": -0.0}, {"d": 396.9, "g": -0.0}, {"d": 397.7, "g": 0.0}, {"d": 398.5, "g": 0.503}, {"d": 399.3, "g": 0.046}, {"d": 400.1, "g": 0.073}, {"d": 400.9, "g": 0.062}, {"d": 401.7, "g": 0.329}, {"d": 402.5, "g": -0.489}, {"d": 403.4, "g": -0.544}, {"d": 404.1, "g": -0.306}, {"d": 404.9, "g": -0.462}, {"d": 405.8, "g": -0.107}, {"d": 406.6, "g": -0.076}, {"d": 407.4, "g": -0.133}, {"d": 408.1, "g": 0.561}, {"d": 408.9, "g": 0.058}, {"d": 409.7, "g": 0.637}, {"d": 410.5, "g": -0.091}, {"d": 411.3, "g": 0.651}, {"d": 412.1, "g": -0.297}, {"d": 412.9, "g": 0.693}, {"d": 413.7, "g": -0.158}, {"d": 414.5, "g": 0.1}, {"d": 415.3, "g": 0.401}, {"d": 416.1, "g": -0.154}, {"d": 416.8, "g": -0.068}, {"d": 417.6, "g": -0.281}, {"d": 418.4, "g": -0.441}, {"d": 419.2, "g": -0.331}, {"d": 420.0, "g": 0.243}, {"d": 420.8, "g": -0.481}, {"d": 421.6, "g": 0.24}, {"d": 422.3, "g": -0.338}, {"d": 423.1, "g": 0.347}, {"d": 423.9, "g": -0.248}, {"d": 424.7, "g": 0.843}, {"d": 425.5, "g": -0.396}, {"d": 426.3, "g": 0.922}, {"d": 427.0, "g": -0.388}, {"d": 427.8, "g": 0.752}, {"d": 428.6, "g": -0.276}, {"d": 429.4, "g": 0.704}, {"d": 430.2, "g": -0.088}, {"d": 430.9, "g": 0.806}, {"d": 431.7, "g": -0.154}, {"d": 432.5, "g": 0.724}, {"d": 433.3, "g": -0.128}, {"d": 434.1, "g": 0.036}, {"d": 434.9, "g": -0.538}, {"d": 435.6, "g": -0.477}, {"d": 436.4, "g": -0.635}, {"d": 437.2, "g": -0.574}, {"d": 438.0, "g": -0.577}, {"d": 438.8, "g": -0.594}, {"d": 439.6, "g": 0.14}, {"d": 440.3, "g": -0.142}, {"d": 441.1, "g": -0.025}, {"d": 441.9, "g": -0.042}, {"d": 442.7, "g": 0.08}, {"d": 443.5, "g": 0.037}, {"d": 444.3, "g": 0.034}, {"d": 445.1, "g": 0.029}, {"d": 445.9, "g": 0.017}, {"d": 446.7, "g": 0.007}, {"d": 447.4, "g": -0.001}, {"d": 448.2, "g": -0.006}, {"d": 449.1, "g": -0.008}, {"d": 449.9, "g": -0.008}, {"d": 450.6, "g": -0.006}, {"d": 451.4, "g": -0.005}, {"d": 452.3, "g": -0.003}, {"d": 453.1, "g": -0.002}, {"d": 453.9, "g": -0.001}, {"d": 454.7, "g": 0.0}, {"d": 455.5, "g": 0.001}, {"d": 456.3, "g": 0.001}, {"d": 457.1, "g": 0.001}, {"d": 457.9, "g": 0.001}, {"d": 458.7, "g": 0.001}, {"d": 459.5, "g": 0.0}, {"d": 460.3, "g": 0.0}, {"d": 461.1, "g": 0.0}, {"d": 461.9, "g": -0.0}, {"d": 462.8, "g": 0.0}, {"d": 463.6, "g": -0.001}, {"d": 464.4, "g": -0.0}, {"d": 465.2, "g": 0.0}, {"d": 466.0, "g": 0.0}, {"d": 466.8, "g": 0.0}, {"d": 467.6, "g": -0.0}, {"d": 468.4, "g": -0.0}, {"d": 469.2, "g": -0.0}, {"d": 470.0, "g": 0.0}, {"d": 470.9, "g": -0.0}, {"d": 471.7, "g": -0.0}, {"d": 472.5, "g": 0.0}, {"d": 473.3, "g": 0.0}, {"d": 474.1, "g": -0.0}, {"d": 474.9, "g": 0.0}, {"d": 475.7, "g": -0.0}, {"d": 476.5, "g": 0.0}, {"d": 477.4, "g": -0.0}, {"d": 478.2, "g": 0.0}, {"d": 479.0, "g": 0.0}, {"d": 479.8, "g": -0.0}, {"d": 480.6, "g": 0.0}, {"d": 481.4, "g": 0.0}, {"d": 482.2, "g": 0.0}, {"d": 483.0, "g": -0.0}, {"d": 483.9, "g": 0.0}, {"d": 484.7, "g": 0.0}, {"d": 485.5, "g": -0.0}, {"d": 486.3, "g": 0.0}, {"d": 487.1, "g": -0.0}, {"d": 487.9, "g": -0.0}, {"d": 488.7, "g": 0.0}, {"d": 489.5, "g": -0.0}, {"d": 490.4, "g": 0.0}, {"d": 491.2, "g": 0.0}, {"d": 492.0, "g": 0.0}, {"d": 492.8, "g": -0.0}, {"d": 493.6, "g": -0.0}, {"d": 494.4, "g": -0.0}, {"d": 495.2, "g": 0.0}, {"d": 496.0, "g": 0.0}, {"d": 496.9, "g": -0.0}, {"d": 497.7, "g": -0.0}, {"d": 498.5, "g": 0.0}, {"d": 499.3, "g": 0.0}, {"d": 500.1, "g": 0.0}, {"d": 500.9, "g": 0.0}, {"d": 501.7, "g": -0.0}, {"d": 502.5, "g": -0.0}, {"d": 503.4, "g": -0.0}, {"d": 504.2, "g": 0.0}, {"d": 505.0, "g": -0.0}, {"d": 505.8, "g": -0.0}, {"d": 506.6, "g": 0.0}, {"d": 507.4, "g": 0.0}, {"d": 508.2, "g": -0.0}, {"d": 509.1, "g": 0.0}, {"d": 509.9, "g": 0.0}, {"d": 510.7, "g": 0.0}, {"d": 511.5, "g": -0.0}, {"d": 512.3, "g": -0.0}, {"d": 513.1, "g": 0.0}, {"d": 513.9, "g": 0.0}, {"d": 514.7, "g": 0.0}, {"d": 515.5, "g": 0.0}, {"d": 516.4, "g": 0.0}, {"d": 517.2, "g": 0.0}, {"d": 518.0, "g": -0.0}, {"d": 518.8, "g": -0.28}, {"d": 519.6, "g": -0.1}, {"d": 520.4, "g": -0.354}, {"d": 521.2, "g": -0.054}, {"d": 522.0, "g": 0.24}, {"d": 522.9, "g": -0.043}, {"d": 523.7, "g": -0.083}, {"d": 524.5, "g": 0.008}, {"d": 525.3, "g": 0.001}, {"d": 526.1, "g": 0.009}, {"d": 526.9, "g": 0.016}, {"d": 527.7, "g": 0.019}, {"d": 528.5, "g": 0.019}, {"d": 529.3, "g": 0.012}, {"d": 530.1, "g": 0.006}, {"d": 531.0, "g": 0.002}, {"d": 531.8, "g": -0.001}, {"d": 532.6, "g": -0.003}, {"d": 533.4, "g": -0.005}, {"d": 534.2, "g": -0.004}, {"d": 535.0, "g": -0.003}, {"d": 535.8, "g": -0.002}, {"d": 536.6, "g": -0.002}, {"d": 537.4, "g": 0.0}, {"d": 538.2, "g": 0.0}, {"d": 539.1, "g": 0.0}, {"d": 539.9, "g": 0.001}, {"d": 540.7, "g": 0.001}, {"d": 541.5, "g": 0.0}, {"d": 542.3, "g": 0.0}, {"d": 543.1, "g": 0.0}, {"d": 543.9, "g": 0.0}, {"d": 544.8, "g": -0.0}, {"d": 545.6, "g": -0.0}, {"d": 546.4, "g": -0.0}, {"d": 547.2, "g": 0.0}, {"d": 548.0, "g": -0.0}, {"d": 548.8, "g": -0.001}, {"d": 549.6, "g": 0.0}, {"d": 550.4, "g": -0.0}, {"d": 551.2, "g": -0.0}, {"d": 552.1, "g": -0.0}, {"d": 552.9, "g": 0.0}, {"d": 553.7, "g": 0.0}, {"d": 554.5, "g": -0.0}, {"d": 555.3, "g": 0.001}, {"d": 556.1, "g": -0.0}, {"d": 556.9, "g": -0.0}, {"d": 557.8, "g": -0.0}, {"d": 558.6, "g": -0.134}, {"d": 559.4, "g": 0.52}, {"d": 560.2, "g": -0.264}, {"d": 561.0, "g": -0.009}, {"d": 561.8, "g": -0.07}, {"d": 562.6, "g": -0.066}, {"d": 563.4, "g": -0.0}, {"d": 564.2, "g": 0.01}, {"d": 565.1, "g": 0.006}, {"d": 565.9, "g": 0.005}, {"d": 566.7, "g": 0.004}, {"d": 567.5, "g": 0.002}, {"d": 568.3, "g": 0.001}, {"d": 569.1, "g": 0.0}, {"d": 569.9, "g": -0.001}, {"d": 570.7, "g": -0.001}, {"d": 571.5, "g": -0.001}, {"d": 572.4, "g": -0.001}, {"d": 573.2, "g": -0.001}, {"d": 574.0, "g": 0.0}, {"d": 574.8, "g": -0.001}, {"d": 575.6, "g": 0.0}, {"d": 576.4, "g": 0.0}, {"d": 577.2, "g": 0.0}, {"d": 578.0, "g": 0.0}, {"d": 578.9, "g": 0.0}, {"d": 579.7, "g": 0.0}, {"d": 580.5, "g": -0.0}, {"d": 581.3, "g": -0.001}, {"d": 582.1, "g": 0.0}, {"d": 582.9, "g": 0.0}, {"d": 583.7, "g": -0.0}, {"d": 584.5, "g": 0.001}, {"d": 585.4, "g": 0.0}, {"d": 586.2, "g": -0.001}, {"d": 587.0, "g": 0.0}, {"d": 587.8, "g": -0.0}, {"d": 588.6, "g": 0.0}, {"d": 589.4, "g": 0.001}, {"d": 590.2, "g": 0.0}, {"d": 591.0, "g": -0.0}, {"d": 591.9, "g": -0.0}, {"d": 592.7, "g": 0.0}, {"d": 593.5, "g": -0.0}, {"d": 594.3, "g": -0.0}, {"d": 595.1, "g": 0.0}, {"d": 595.9, "g": -0.0}, {"d": 596.7, "g": 0.0}, {"d": 597.5, "g": -0.0}, {"d": 598.4, "g": -0.0}, {"d": 599.2, "g": -0.0}, {"d": 600.0, "g": -0.0}]}, "mark": {"type": "line", "strokeWidth": 1, "tooltip": true}, "encoding": {"x": {"field": "d", "type": "quantitative", "title": "Distance (m)"}, "y": {"field": "g", "type": "quantitative", "title": "Vertical acceleration (g)"}}}
```

![The pickup over the hump and the kerb at 60 km/h, test.pickup.bumps_60, native client](../assets/img/fate-107/bumps.gif)

??? warning "Differences from Plane (FATE-107)"
    - **Wheel contact at 90 km/h.** The target is 95% contact, except for the
      kerb-side wheels on the 90 km/h kerb strike, which need 93% (decided
      on FATE-107). A rigid sphere tyre striking a sharp 10 cm kerb at 25 m/s
      is thrown up, as a real pickup briefly is. Nearly all of the loss is
      that strike: the front-right is airborne for 40 of the 61 ticks over
      the kerb. Tyre vertical compliance (a ray-based tyre spring with the
      sphere as a backstop) is a follow-up to evaluate in FATE-109.

    ```vegalite
    {"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "test.pickup.bumps_90: ticks each wheel spends off the ground at each feature (1 tick = 1/60 s)", "width": "container", "height": 200, "data": {"values": [{"feature": "hump", "wheel": "FL", "ticks": 5}, {"feature": "hump", "wheel": "FR", "ticks": 5}, {"feature": "hump", "wheel": "RL", "ticks": 11}, {"feature": "hump", "wheel": "RR", "ticks": 11}, {"feature": "kerb", "wheel": "FL", "ticks": 0}, {"feature": "kerb", "wheel": "FR", "ticks": 40}, {"feature": "kerb", "wheel": "RL", "ticks": 0}, {"feature": "kerb", "wheel": "RR", "ticks": 35}, {"feature": "washboard", "wheel": "FL", "ticks": 0}, {"feature": "washboard", "wheel": "FR", "ticks": 7}, {"feature": "washboard", "wheel": "RL", "ticks": 18}, {"feature": "washboard", "wheel": "RR", "ticks": 11}, {"feature": "pothole L", "wheel": "FL", "ticks": 0}, {"feature": "pothole L", "wheel": "FR", "ticks": 0}, {"feature": "pothole L", "wheel": "RL", "ticks": 6}, {"feature": "pothole L", "wheel": "RR", "ticks": 0}, {"feature": "pothole R", "wheel": "FL", "ticks": 0}, {"feature": "pothole R", "wheel": "FR", "ticks": 4}, {"feature": "pothole R", "wheel": "RL", "ticks": 0}, {"feature": "pothole R", "wheel": "RR", "ticks": 3}]}, "mark": {"type": "bar", "tooltip": true}, "encoding": {"x": {"field": "feature", "type": "nominal", "sort": null, "title": null}, "xOffset": {"field": "wheel"}, "y": {"field": "ticks", "type": "quantitative", "title": "Airborne ticks"}, "color": {"field": "wheel", "type": "nominal", "title": null}}}
    ```

    - **Unsprung mass.** Arms and hubs are lighter than FATE-101 (20 and
      14 kg against 40 and 30). That took the kerb-side contact at 90 km/h
      from 85.7% to 94.1%.
    - **Caster trail is a data value (0.13 m)**, larger than the 8° caster
      angle alone gives. It keeps the hands-off straight test within 0.5 m,
      and it is documented as caster plus kingpin offset.
    - **A steering damper** (200 N·m·s/rad) is added. It is not in the scope,
      but without it the softer hold around centre shimmies.
    - **Bump steer** is a data coefficient on wheel travel, not derived from
      tie-rod geometry; the pickup has no tie rods (each hub has a motor).
    - **The anti-roll bar's share** of the load transfer is added to the tyre
      load, and the rear bar is removed to keep the light rear planted.
    - **The understeer gradient is charted, not asserted.** The scope asks for
      a chart only. It rises from about 3°/g near 0.4 g to 10°/g toward the limit.



### Benchmark scenes

`fate_sim::bench` builds scenario `bench.vehicles30` (spec 06a §4) through the
trait only: `bench::vehicles30(&mut world, &SceneParams::default())`, plus
`build_pickup` for the 25-body pickup and `high_speed_impact` for the 160 km/h
test. `Scene::drive` applies the seeded scripted inputs and `Scene::probe` runs
the stability checks. Results and method are in
[the physics benchmark spec](../specs/physics-benchmark.md).

### Engine choice

**Rapier ships** ([ADR 0002](../adr/0002-physics-engine.md), FATE-15). `RapierWorld` is
the default backend everywhere: native, servers and the wasm32 browser client. Jolt is
the recorded fallback: the `jolt` feature is off by default, is not built in PR CI,
and is built and checked weekly by `.github/workflows/jolt.yml`. Game code depends only
on `PhysicsWorld`, so switching engines stays a backend change.

### The Jolt backend

`JoltWorld` (feature `jolt`) passes the same conformance tests as `RapierWorld`,
except contact events. Its module docs describe the mapping; the points that
differ from Rapier are:

- **Bodies:** a Jolt body has one shape, fixed at creation. Bodies are therefore
  created lazily, in handle order, the first time a joint, step, force or query needs
  them, and several colliders become one static compound. Friction, restitution and
  the sensor flag are per body in Jolt, taken from the first collider. Collider
  `density` is ignored: Jolt uses its shape default (1,000 kg/m³) unless the body
  sets `mass`. `inertia_scale` applies to single-primitive bodies only.
- **Bodies with no collider** (the vehicle arms and hubs since FATE-101) take
  the shared `fate_sim::colliderless_inertia`, the same value Rapier uses (see
  [below](#collider-less-bodies-fate-114)), times `inertia_scale`.
- **Collision groups:** each distinct `CollisionGroups` value is one Jolt object layer
  (at most 64). The layer pair table allows exactly the interacting pairs. If a group
  first appears after the world exists, the world rebuilds itself through
  snapshot and restore.
- **Snapshots:** Jolt only restores state into an identical world, so a snapshot is the
  log of structural operations plus Jolt's state bytes, and `restore` replays the
  log first. The bytes come from Jolt's `StateRecorder` through the raw bindings;
  that is the only `unsafe` in the crate.
- **Breakable joints:** checked once per tick, after the update, against the linear
  impulse of the last collision step.
- **Contact events:** not reported, because Jolt has no post-solve contact impulse.
- **`multibody`:** ignored. Jolt has no reduced-coordinate joints for this use; its ragdoll skeletons are a different API.
- **Solver effort:** Jolt's defaults are 10 velocity and 2 position iterations per
  collision step, against Rapier's 1 iteration per substep here. `JoltOptions` changes
  them. See [the benchmark](../specs/physics-benchmark.md#jolt-comparison-fate-14).
- **No wasm32-unknown-unknown build.** See the benchmark page.

### Collider-less bodies (FATE-114)

A dynamic body with a `mass` and no collider has no volume to spread its mass
over. Both backends then give it the inertia of a solid sphere 1 m across,
from `fate_sim::colliderless_inertia`, times `inertia_scale`:

$$
I = s \cdot \tfrac{2}{5}\, m\, r^2, \qquad r = 0.5\ \text{m}
$$

**Worked example.** A front trailing arm is 40 kg with $s = 4$, so
$I = 4 \times 0.4 \times 40 \times 0.25 = 16$ kg·m². Before FATE-114, Jolt
gave the same body the 1 cm placeholder sphere it uses as a shape, and ignored
the scale: $0.4 \times 40 \times 0.01^2 = 0.0016$ kg·m², 10,000 times less.
The arm, hub and wheel chain then diverged within about a second of driving,
and every body in the pickup went NaN. A conformance test
(`colliderless_inertia`) now checks the value on every backend.

| `bench.vehicles30` on Jolt (macOS arm64) | Before | After |
| --- | --- | --- |
| NaN body-ticks | 1,695,491 | 0 |
| Fastest body | 10,000 m/s (the clamp) | 16.5 m/s |
| Largest joint drift | 346 m | 5.6 cm |
| 160 km/h impact | fails (NaN) | passes |
| Step p99 | 359 ms | 6.0 ms (unloaded machine) |

??? warning "Differences from Plane (FATE-114)"
    - **The tests are fixed, not skipped.** Plane allowed skipping each failing
      Jolt test with a reason. The cause was a backend bug, so both bench
      scene tests now pass on Jolt.
    - **The bug dates from FATE-101, not FATE-107.** FATE-107 found it, but the
      collider-less arms and hubs arrived in FATE-101. Nothing caught it
      because the Jolt workflow had never run.
    - **`vehicles30-jolt.hashes` was re-recorded.** The FATE-14 file predates
      FATE-101, 19, 107 and 32, which all changed the scene, so main could not
      match it. Rapier's `vehicles30.hashes` and the game golden replays are
      unchanged.

### Adding an engine

1. Add an optional dependency and a feature (for example `jolt`) to
   `crates/sim/Cargo.toml`, off by default.
2. Implement `PhysicsWorld` in `src/<engine>_world.rs`, following the rules in
   the trait's doc comment: dense never-reused handles, removal cascades, forces
   lasting one step, breaks checked per substep in handle order.
3. Hash with `StateHasher` in handle order so reports line up across engines.
4. Add one line to the `backends!` macro at the bottom of
   `tests/conformance.rs`; every conformance test then runs on the new engine.
5. Run the FATE-13 bench scene through it; the scene builder only uses the trait.

Changing the trait's signatures needs an ADR (`docs/adr/`).

## Cargo in the bed (FATE-32)

Spec 06b §11. Crates and salvage ride in a vehicle's cargo area as rigid
bodies (`fate_game::cargo`, data in `data/cargo/`), optionally strapped to
the bed's tie-down anchors, and weld to the bed once they settle so a loaded
truck costs almost nothing to step.

```mermaid
stateDiagram-v2
  [*] --> Body: load (CargoQueue)
  Body --> Welded: still relative to the bed for 0.5 s
  Welded --> Body: apparent gravity past atan μ, or n below 0.25 g,<br/>a contact over 400 N·s, or a crash
  Body --> Pickup: outside the load volume, no strap left
  Body --> Stowed: parked 30 s, or far from the focus
  Welded --> Stowed: parked 30 s, or far from the focus
  Stowed --> Welded: the vehicle moves again
  Pickup --> [*]
```

**Cargo area.** `VehicleDef::cargo` names the part that carries the load,
the load surfaces added to its body (they meet only cargo, and they are
massless), the load volume, and the `ANCHOR_tie_*` anchors. The art bed's own
hull floor is partial, so its area adds a floor, a headboard and a 0.4 m
tailgate; the primitive tub's prims hold the load as they are. Truck and van
cargo areas (FATE-109) are the same data.

**Straps.** A strapped item gets four distance joints: from the two
tie-downs on each side that bracket it along the bed, over its top edges,
each at most its strapped length plus 5 cm of slack. They break above
3,000 N·s, and keep contacts on, so the item still rests on the bed.

**Settle-weld.** An item whose velocity relative to the bed stays under
0.05 m/s (and 0.1 rad/s) for 0.5 s welds: its body goes away, its collider
joins the bed's body, and the bed's mass grows by the item's. Its entity
follows the bed (`CargoFollow`). That is what saves the CPU: Rapier's fixed
and multibody joints cost more than an item resting on its own.

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "Step time added by 10 crates in the bed while cruising off-road, by how settled crates are held (p50, M1 Pro); the budget is 10%", "width": "container", "height": 180, "data": {"values": [{"how": "multibody fixed joint", "pct": 44.0}, {"how": "impulse fixed joint (spec 06b)", "pct": 34.0}, {"how": "no weld, strapped", "pct": 24.0}, {"how": "no weld, unstrapped", "pct": 14.0}, {"how": "compound weld (shipping)", "pct": 1.9}]}, "layer": [{"mark": {"type": "bar", "tooltip": true}, "encoding": {"y": {"field": "how", "type": "nominal", "sort": null, "title": null}, "x": {"field": "pct", "type": "quantitative", "title": "Step time over an empty bed (%)"}}}, {"mark": {"type": "rule", "strokeDash": [4, 4], "color": "#c0392b"}, "encoding": {"x": {"datum": 10}}}]}
```

**Release.** Static friction holds an item while the bed's apparent gravity
$\mathbf g_a = \mathbf g - \mathbf a_\text{bed}$ presses it into the floor
hard enough. With $n = -\mathbf g_a\cdot\hat{\mathbf u}$ along the floor
normal and $t = \lVert \mathbf g_a + n\,\hat{\mathbf u}\rVert$ along the floor,
the weld lets go when

$$
t > \mu\,n \qquad\text{or}\qquad n < 0.25\,g
$$

or on a contact over 400 N·s on the item or the bed, or a vehicle velocity
change over 3 m/s in one tick. On a still bed the first test is the spec's
tilt rule, $\theta > \arctan\mu$ (31° for μ 0.6); moving, it covers braking,
turns and bumps. $\mathbf a_\text{bed}$ is the bed body's velocity change per
tick, smoothed over 0.05 s so single-tick solver spikes do not count.

*Worked examples (μ 0.6):*

- **Braking at 0.8 g** on level ground: $n = 9.81$, $t = 7.85$, so
  $t/n = 0.80 > 0.6$ and the weld lets go. The crate keeps
  $0.8g - 0.6g = 1.96$ m/s² of relative deceleration and slides forward:
  0.62 m to the headboard in `test.cargo.brake`.
- **Parked at 31.5°:** $n = g\cos\theta = 8.37$, $t = g\sin\theta = 5.12$,
  $t/n = \tan\theta = 0.61 > 0.6$. In `test.cargo.tilt` the loose crates start
  sliding at 31.6° to 32.9° and leave the open bed after 33°; the strapped
  ones take up their slack (7 cm) and stay.

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "test.cargo.tilt: a loose and a strapped crate's position along the bed as the parked pickup tilts nose-up (tailgate off); the loose crate leaves the bed after 33°", "width": "container", "height": 220, "data": {"values": [{"tilt": 0.0, "crate": "loose", "z": 0.81}, {"tilt": 0.0, "crate": "strapped", "z": -0.35}, {"tilt": 0.0, "crate": "loose", "z": 0.81}, {"tilt": 0.0, "crate": "strapped", "z": -0.35}, {"tilt": 0.0, "crate": "loose", "z": 0.81}, {"tilt": 0.0, "crate": "strapped", "z": -0.35}, {"tilt": 1.0, "crate": "loose", "z": 0.81}, {"tilt": 1.0, "crate": "strapped", "z": -0.35}, {"tilt": 2.0, "crate": "loose", "z": 0.81}, {"tilt": 2.0, "crate": "strapped", "z": -0.35}, {"tilt": 3.0, "crate": "loose", "z": 0.81}, {"tilt": 3.0, "crate": "strapped", "z": -0.35}, {"tilt": 4.0, "crate": "loose", "z": 0.81}, {"tilt": 4.0, "crate": "strapped", "z": -0.35}, {"tilt": 5.0, "crate": "loose", "z": 0.81}, {"tilt": 5.0, "crate": "strapped", "z": -0.35}, {"tilt": 6.0, "crate": "loose", "z": 0.81}, {"tilt": 6.0, "crate": "strapped", "z": -0.35}, {"tilt": 7.0, "crate": "loose", "z": 0.81}, {"tilt": 7.0, "crate": "strapped", "z": -0.35}, {"tilt": 8.0, "crate": "loose", "z": 0.81}, {"tilt": 8.0, "crate": "strapped", "z": -0.35}, {"tilt": 9.0, "crate": "loose", "z": 0.81}, {"tilt": 9.0, "crate": "strapped", "z": -0.35}, {"tilt": 10.0, "crate": "loose", "z": 0.81}, {"tilt": 10.0, "crate": "strapped", "z": -0.35}, {"tilt": 11.0, "crate": "loose", "z": 0.81}, {"tilt": 11.0, "crate": "strapped", "z": -0.35}, {"tilt": 12.0, "crate": "loose", "z": 0.81}, {"tilt": 12.0, "crate": "strapped", "z": -0.35}, {"tilt": 13.0, "crate": "loose", "z": 0.81}, {"tilt": 13.0, "crate": "strapped", "z": -0.35}, {"tilt": 14.0, "crate": "loose", "z": 0.81}, {"tilt": 14.0, "crate": "strapped", "z": -0.35}, {"tilt": 15.0, "crate": "loose", "z": 0.81}, {"tilt": 15.0, "crate": "strapped", "z": -0.35}, {"tilt": 16.0, "crate": "loose", "z": 0.81}, {"tilt": 16.0, "crate": "strapped", "z": -0.35}, {"tilt": 17.0, "crate": "loose", "z": 0.81}, {"tilt": 17.0, "crate": "strapped", "z": -0.35}, {"tilt": 18.0, "crate": "loose", "z": 0.81}, {"tilt": 18.0, "crate": "strapped", "z": -0.35}, {"tilt": 19.0, "crate": "loose", "z": 0.81}, {"tilt": 19.0, "crate": "strapped", "z": -0.35}, {"tilt": 20.0, "crate": "loose", "z": 0.81}, {"tilt": 20.0, "crate": "strapped", "z": -0.35}, {"tilt": 21.0, "crate": "loose", "z": 0.81}, {"tilt": 21.0, "crate": "strapped", "z": -0.35}, {"tilt": 22.0, "crate": "loose", "z": 0.81}, {"tilt": 22.0, "crate": "strapped", "z": -0.35}, {"tilt": 23.0, "crate": "loose", "z": 0.81}, {"tilt": 23.0, "crate": "strapped", "z": -0.35}, {"tilt": 24.0, "crate": "loose", "z": 0.81}, {"tilt": 24.0, "crate": "strapped", "z": -0.35}, {"tilt": 25.0, "crate": "loose", "z": 0.81}, {"tilt": 25.0, "crate": "strapped", "z": -0.35}, {"tilt": 26.0, "crate": "loose", "z": 0.81}, {"tilt": 26.0, "crate": "strapped", "z": -0.35}, {"tilt": 27.0, "crate": "loose", "z": 0.81}, {"tilt": 27.0, "crate": "strapped", "z": -0.35}, {"tilt": 28.0, "crate": "loose", "z": 0.81}, {"tilt": 28.0, "crate": "strapped", "z": -0.35}, {"tilt": 29.0, "crate": "loose", "z": 0.81}, {"tilt": 29.0, "crate": "strapped", "z": -0.35}, {"tilt": 30.0, "crate": "loose", "z": 0.81}, {"tilt": 30.0, "crate": "strapped", "z": -0.35}, {"tilt": 31.0, "crate": "loose", "z": 0.811}, {"tilt": 31.0, "crate": "strapped", "z": -0.349}, {"tilt": 32.0, "crate": "loose", "z": 0.82}, {"tilt": 32.0, "crate": "strapped", "z": -0.305}, {"tilt": 33.0, "crate": "loose", "z": 0.832}, {"tilt": 33.0, "crate": "strapped", "z": -0.281}, {"tilt": 34.0, "crate": "loose", "z": 0.849}, {"tilt": 34.0, "crate": "strapped", "z": -0.281}, {"tilt": 35.0, "crate": "loose", "z": 0.951}, {"tilt": 35.0, "crate": "strapped", "z": -0.281}]}, "layer": [{"mark": {"type": "line", "tooltip": true}, "encoding": {"x": {"field": "tilt", "type": "quantitative", "title": "Tilt (°)"}, "y": {"field": "z", "type": "quantitative", "title": "Position along the bed (m, rear +)"}, "color": {"field": "crate", "type": "nominal", "title": null}}}, {"mark": {"type": "rule", "strokeDash": [4, 4], "color": "#c0392b"}, "encoding": {"x": {"datum": 30.96}}}]}
```
```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "test.cargo.brake: full brake at 12 s from 58 km/h; the loose crate slides forward until it meets the headboard", "width": "container", "height": 220, "data": {"values": [{"t": 10.0, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 10.0, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 10.1, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 10.1, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 10.2, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 10.2, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 10.3, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 10.3, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 10.4, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 10.4, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 10.5, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 10.5, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 10.6, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 10.6, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 10.7, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 10.7, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 10.8, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 10.8, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 10.9, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 10.9, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 11.0, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 11.0, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 11.1, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 11.1, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 11.2, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 11.2, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 11.3, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 11.3, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 11.4, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 11.4, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 11.5, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 11.5, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 11.6, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 11.6, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 11.7, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 11.7, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 11.8, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 11.8, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 11.9, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 11.9, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 12.0, "what": "front-left crate along the bed (m)", "v": -0.35}, {"t": 12.0, "what": "speed (km/h ÷ 100)", "v": 0.585}, {"t": 12.1, "what": "front-left crate along the bed (m)", "v": -0.355}, {"t": 12.1, "what": "speed (km/h ÷ 100)", "v": 0.5529999999999999}, {"t": 12.2, "what": "front-left crate along the bed (m)", "v": -0.387}, {"t": 12.2, "what": "speed (km/h ÷ 100)", "v": 0.517}, {"t": 12.3, "what": "front-left crate along the bed (m)", "v": -0.446}, {"t": 12.3, "what": "speed (km/h ÷ 100)", "v": 0.484}, {"t": 12.4, "what": "front-left crate along the bed (m)", "v": -0.532}, {"t": 12.4, "what": "speed (km/h ÷ 100)", "v": 0.451}, {"t": 12.5, "what": "front-left crate along the bed (m)", "v": -0.646}, {"t": 12.5, "what": "speed (km/h ÷ 100)", "v": 0.419}, {"t": 12.6, "what": "front-left crate along the bed (m)", "v": -0.788}, {"t": 12.6, "what": "speed (km/h ÷ 100)", "v": 0.387}, {"t": 12.7, "what": "front-left crate along the bed (m)", "v": -0.955}, {"t": 12.7, "what": "speed (km/h ÷ 100)", "v": 0.355}, {"t": 12.8, "what": "front-left crate along the bed (m)", "v": -0.969}, {"t": 12.8, "what": "speed (km/h ÷ 100)", "v": 0.327}, {"t": 12.9, "what": "front-left crate along the bed (m)", "v": -0.969}, {"t": 12.9, "what": "speed (km/h ÷ 100)", "v": 0.294}, {"t": 13.0, "what": "front-left crate along the bed (m)", "v": -0.969}, {"t": 13.0, "what": "speed (km/h ÷ 100)", "v": 0.261}, {"t": 13.1, "what": "front-left crate along the bed (m)", "v": -0.969}, {"t": 13.1, "what": "speed (km/h ÷ 100)", "v": 0.228}, {"t": 13.2, "what": "front-left crate along the bed (m)", "v": -0.969}, {"t": 13.2, "what": "speed (km/h ÷ 100)", "v": 0.19699999999999998}, {"t": 13.3, "what": "front-left crate along the bed (m)", "v": -0.969}, {"t": 13.3, "what": "speed (km/h ÷ 100)", "v": 0.16399999999999998}, {"t": 13.4, "what": "front-left crate along the bed (m)", "v": -0.969}, {"t": 13.4, "what": "speed (km/h ÷ 100)", "v": 0.129}, {"t": 13.5, "what": "front-left crate along the bed (m)", "v": -0.969}, {"t": 13.5, "what": "speed (km/h ÷ 100)", "v": 0.094}, {"t": 13.6, "what": "front-left crate along the bed (m)", "v": -0.969}, {"t": 13.6, "what": "speed (km/h ÷ 100)", "v": 0.063}, {"t": 13.7, "what": "front-left crate along the bed (m)", "v": -0.968}, {"t": 13.7, "what": "speed (km/h ÷ 100)", "v": 0.042}, {"t": 13.8, "what": "front-left crate along the bed (m)", "v": -0.968}, {"t": 13.8, "what": "speed (km/h ÷ 100)", "v": 0.027000000000000003}, {"t": 13.9, "what": "front-left crate along the bed (m)", "v": -0.968}, {"t": 13.9, "what": "speed (km/h ÷ 100)", "v": 0.013999999999999999}, {"t": 14.0, "what": "front-left crate along the bed (m)", "v": -0.968}, {"t": 14.0, "what": "speed (km/h ÷ 100)", "v": 0.004}, {"t": 14.1, "what": "front-left crate along the bed (m)", "v": -0.968}, {"t": 14.1, "what": "speed (km/h ÷ 100)", "v": 0.015}, {"t": 14.2, "what": "front-left crate along the bed (m)", "v": -0.968}, {"t": 14.2, "what": "speed (km/h ÷ 100)", "v": 0.016}, {"t": 14.3, "what": "front-left crate along the bed (m)", "v": -0.968}, {"t": 14.3, "what": "speed (km/h ÷ 100)", "v": 0.013999999999999999}, {"t": 14.4, "what": "front-left crate along the bed (m)", "v": -0.968}, {"t": 14.4, "what": "speed (km/h ÷ 100)", "v": 0.009000000000000001}, {"t": 14.5, "what": "front-left crate along the bed (m)", "v": -0.968}, {"t": 14.5, "what": "speed (km/h ÷ 100)", "v": 0.002}]}, "mark": {"type": "line", "tooltip": true}, "encoding": {"x": {"field": "t", "type": "quantitative", "title": "Time (s)"}, "y": {"field": "v", "type": "quantitative", "title": null}, "color": {"field": "what", "type": "nominal", "title": null}}}
```

**Manifest.** `Manifest { entries: Vec<CargoEntry { item_id, local_pos,
local_rot, strapped }> }` (serializable, for Phase 3 net) is kept current
every tick in the cargo part's frame. After 30 s parked, or farther than
250 m from the `CargoFocus`, the vehicle stows its items into it; when it
moves again they respawn from it, welded. The round trip in
`test.cargo.stow` moves no item at all (0.00 mm). An item that leaves the
load volume by 0.3 m with no strap left drops out of the manifest and becomes
a `fate_game::scavenge::Pickup`, the same pickup as scavenged debris: after
5 s it is collected within 3 m into the inventory as an item (FATE-34, see
[game, Inventory and scavenging](game.md#inventory-and-scavenging-fate-34)).

**Loading.** `CargoQueue` takes load requests: tests and scenarios place items
at exact poses; without a pose the item is swept down onto the lowest free
spot in the load volume (so loads fill the floor, then stack). In the native
client, `L` loads the next prefab loose and `K` strapped.

--8<-- "reference/generated/cargo.md"

### Cargo tests

| Test | What happens | Result |
| --- | --- | --- |
| `test.cargo.offroad` (06b §11) | 10 small crates, 6 strapped, 2 minutes at 40 km/h on rolling dirt | Strapped 6 of 6 stay; welded 100% of item-ticks while cruising (≥ 80%); +1.9% step time (≤ 10%) |
| `test.cargo.brake` | 4 loose crates, full brake from 58 km/h | Front pair slides 0.62 m into the headboard, back pair 0.70 m |
| `test.cargo.turn` | 2 loose crates, full lock at 50 km/h | Both slide 0.53 m sideways |
| `test.cargo.bump` | 4 loose crates over the 6 cm hump at 60 km/h | They leave the floor by 1–4 cm and settle and weld again |
| `test.cargo.tilt` | Tailgate off, tilted nose-up at 1°/s | Loose crates slide at 31.6–32.9° and fall out; strapped stay |
| `test.cargo.stow` | Parked 32 s, then driving off | Stowed at 37.3 s, respawned at 40.5 s, 0.00 mm moved |

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "test.cargo.offroad: welded crates of 10 over the 2-minute drive at 40 km/h", "width": "container", "height": 160, "data": {"values": [{"t": 0.0, "welded": 0}, {"t": 0.5, "welded": 0}, {"t": 1.0, "welded": 10}, {"t": 1.5, "welded": 10}, {"t": 2.0, "welded": 10}, {"t": 2.5, "welded": 10}, {"t": 3.0, "welded": 10}, {"t": 3.5, "welded": 10}, {"t": 4.0, "welded": 10}, {"t": 4.5, "welded": 10}, {"t": 5.0, "welded": 10}, {"t": 5.5, "welded": 10}, {"t": 6.0, "welded": 10}, {"t": 6.5, "welded": 10}, {"t": 7.0, "welded": 10}, {"t": 7.5, "welded": 10}, {"t": 8.0, "welded": 10}, {"t": 8.5, "welded": 10}, {"t": 9.0, "welded": 10}, {"t": 9.5, "welded": 10}, {"t": 10.0, "welded": 10}, {"t": 10.5, "welded": 10}, {"t": 11.0, "welded": 10}, {"t": 11.5, "welded": 10}, {"t": 12.0, "welded": 10}, {"t": 12.5, "welded": 10}, {"t": 13.0, "welded": 10}, {"t": 13.5, "welded": 10}, {"t": 14.0, "welded": 10}, {"t": 14.5, "welded": 10}, {"t": 15.0, "welded": 10}, {"t": 15.5, "welded": 10}, {"t": 16.0, "welded": 10}, {"t": 16.5, "welded": 10}, {"t": 17.0, "welded": 10}, {"t": 17.5, "welded": 10}, {"t": 18.0, "welded": 10}, {"t": 18.5, "welded": 10}, {"t": 19.0, "welded": 10}, {"t": 19.5, "welded": 10}, {"t": 20.0, "welded": 10}, {"t": 20.5, "welded": 10}, {"t": 21.0, "welded": 10}, {"t": 21.5, "welded": 10}, {"t": 22.0, "welded": 10}, {"t": 22.5, "welded": 10}, {"t": 23.0, "welded": 10}, {"t": 23.5, "welded": 10}, {"t": 24.0, "welded": 10}, {"t": 24.5, "welded": 10}, {"t": 25.0, "welded": 10}, {"t": 25.5, "welded": 10}, {"t": 26.0, "welded": 10}, {"t": 26.5, "welded": 10}, {"t": 27.0, "welded": 10}, {"t": 27.5, "welded": 10}, {"t": 28.0, "welded": 10}, {"t": 28.5, "welded": 10}, {"t": 29.0, "welded": 10}, {"t": 29.5, "welded": 10}, {"t": 30.0, "welded": 10}, {"t": 30.5, "welded": 10}, {"t": 31.0, "welded": 10}, {"t": 31.5, "welded": 10}, {"t": 32.0, "welded": 10}, {"t": 32.5, "welded": 10}, {"t": 33.0, "welded": 10}, {"t": 33.5, "welded": 10}, {"t": 34.0, "welded": 10}, {"t": 34.5, "welded": 10}, {"t": 35.0, "welded": 10}, {"t": 35.5, "welded": 10}, {"t": 36.0, "welded": 10}, {"t": 36.5, "welded": 10}, {"t": 37.0, "welded": 10}, {"t": 37.5, "welded": 10}, {"t": 38.0, "welded": 10}, {"t": 38.5, "welded": 10}, {"t": 39.0, "welded": 10}, {"t": 39.5, "welded": 10}, {"t": 40.0, "welded": 10}, {"t": 40.5, "welded": 10}, {"t": 41.0, "welded": 10}, {"t": 41.5, "welded": 10}, {"t": 42.0, "welded": 10}, {"t": 42.5, "welded": 10}, {"t": 43.0, "welded": 10}, {"t": 43.5, "welded": 10}, {"t": 44.0, "welded": 10}, {"t": 44.5, "welded": 10}, {"t": 45.0, "welded": 10}, {"t": 45.5, "welded": 10}, {"t": 46.0, "welded": 10}, {"t": 46.5, "welded": 10}, {"t": 47.0, "welded": 10}, {"t": 47.5, "welded": 10}, {"t": 48.0, "welded": 10}, {"t": 48.5, "welded": 10}, {"t": 49.0, "welded": 10}, {"t": 49.5, "welded": 10}, {"t": 50.0, "welded": 10}, {"t": 50.5, "welded": 10}, {"t": 51.0, "welded": 10}, {"t": 51.5, "welded": 10}, {"t": 52.0, "welded": 10}, {"t": 52.5, "welded": 10}, {"t": 53.0, "welded": 10}, {"t": 53.5, "welded": 10}, {"t": 54.0, "welded": 10}, {"t": 54.5, "welded": 10}, {"t": 55.0, "welded": 10}, {"t": 55.5, "welded": 10}, {"t": 56.0, "welded": 10}, {"t": 56.5, "welded": 10}, {"t": 57.0, "welded": 10}, {"t": 57.5, "welded": 10}, {"t": 58.0, "welded": 10}, {"t": 58.5, "welded": 10}, {"t": 59.0, "welded": 10}, {"t": 59.5, "welded": 10}, {"t": 60.0, "welded": 10}, {"t": 60.5, "welded": 10}, {"t": 61.0, "welded": 10}, {"t": 61.5, "welded": 10}, {"t": 62.0, "welded": 10}, {"t": 62.5, "welded": 10}, {"t": 63.0, "welded": 10}, {"t": 63.5, "welded": 10}, {"t": 64.0, "welded": 10}, {"t": 64.5, "welded": 10}, {"t": 65.0, "welded": 10}, {"t": 65.5, "welded": 10}, {"t": 66.0, "welded": 10}, {"t": 66.5, "welded": 10}, {"t": 67.0, "welded": 10}, {"t": 67.5, "welded": 10}, {"t": 68.0, "welded": 10}, {"t": 68.5, "welded": 10}, {"t": 69.0, "welded": 10}, {"t": 69.5, "welded": 10}, {"t": 70.0, "welded": 10}, {"t": 70.5, "welded": 10}, {"t": 71.0, "welded": 10}, {"t": 71.5, "welded": 10}, {"t": 72.0, "welded": 10}, {"t": 72.5, "welded": 10}, {"t": 73.0, "welded": 10}, {"t": 73.5, "welded": 10}, {"t": 74.0, "welded": 10}, {"t": 74.5, "welded": 10}, {"t": 75.0, "welded": 10}, {"t": 75.5, "welded": 10}, {"t": 76.0, "welded": 10}, {"t": 76.5, "welded": 10}, {"t": 77.0, "welded": 10}, {"t": 77.5, "welded": 10}, {"t": 78.0, "welded": 10}, {"t": 78.5, "welded": 10}, {"t": 79.0, "welded": 10}, {"t": 79.5, "welded": 10}, {"t": 80.0, "welded": 10}, {"t": 80.5, "welded": 10}, {"t": 81.0, "welded": 10}, {"t": 81.5, "welded": 10}, {"t": 82.0, "welded": 10}, {"t": 82.5, "welded": 10}, {"t": 83.0, "welded": 10}, {"t": 83.5, "welded": 10}, {"t": 84.0, "welded": 10}, {"t": 84.5, "welded": 10}, {"t": 85.0, "welded": 10}, {"t": 85.5, "welded": 10}, {"t": 86.0, "welded": 10}, {"t": 86.5, "welded": 10}, {"t": 87.0, "welded": 10}, {"t": 87.5, "welded": 10}, {"t": 88.0, "welded": 10}, {"t": 88.5, "welded": 10}, {"t": 89.0, "welded": 10}, {"t": 89.5, "welded": 10}, {"t": 90.0, "welded": 10}, {"t": 90.5, "welded": 10}, {"t": 91.0, "welded": 10}, {"t": 91.5, "welded": 10}, {"t": 92.0, "welded": 10}, {"t": 92.5, "welded": 10}, {"t": 93.0, "welded": 10}, {"t": 93.5, "welded": 10}, {"t": 94.0, "welded": 10}, {"t": 94.5, "welded": 10}, {"t": 95.0, "welded": 10}, {"t": 95.5, "welded": 10}, {"t": 96.0, "welded": 10}, {"t": 96.5, "welded": 10}, {"t": 97.0, "welded": 10}, {"t": 97.5, "welded": 10}, {"t": 98.0, "welded": 10}, {"t": 98.5, "welded": 10}, {"t": 99.0, "welded": 10}, {"t": 99.5, "welded": 10}, {"t": 100.0, "welded": 10}, {"t": 100.5, "welded": 10}, {"t": 101.0, "welded": 10}, {"t": 101.5, "welded": 10}, {"t": 102.0, "welded": 10}, {"t": 102.5, "welded": 10}, {"t": 103.0, "welded": 10}, {"t": 103.5, "welded": 10}, {"t": 104.0, "welded": 10}, {"t": 104.5, "welded": 10}, {"t": 105.0, "welded": 10}, {"t": 105.5, "welded": 10}, {"t": 106.0, "welded": 10}, {"t": 106.5, "welded": 10}, {"t": 107.0, "welded": 10}, {"t": 107.5, "welded": 10}, {"t": 108.0, "welded": 10}, {"t": 108.5, "welded": 10}, {"t": 109.0, "welded": 10}, {"t": 109.5, "welded": 10}, {"t": 110.0, "welded": 10}, {"t": 110.5, "welded": 10}, {"t": 111.0, "welded": 10}, {"t": 111.5, "welded": 10}, {"t": 112.0, "welded": 10}, {"t": 112.5, "welded": 10}, {"t": 113.0, "welded": 10}, {"t": 113.5, "welded": 10}, {"t": 114.0, "welded": 10}, {"t": 114.5, "welded": 10}, {"t": 115.0, "welded": 10}, {"t": 115.5, "welded": 10}, {"t": 116.0, "welded": 10}, {"t": 116.5, "welded": 10}, {"t": 117.0, "welded": 10}, {"t": 117.5, "welded": 10}, {"t": 118.0, "welded": 10}, {"t": 118.5, "welded": 10}, {"t": 119.0, "welded": 10}, {"t": 119.5, "welded": 10}, {"t": 120.0, "welded": 10}, {"t": 120.5, "welded": 10}, {"t": 121.0, "welded": 10}, {"t": 121.5, "welded": 10}, {"t": 122.0, "welded": 10}, {"t": 122.5, "welded": 10}, {"t": 123.0, "welded": 10}, {"t": 123.5, "welded": 10}, {"t": 124.0, "welded": 10}, {"t": 124.5, "welded": 10}, {"t": 125.0, "welded": 10}, {"t": 125.5, "welded": 10}, {"t": 126.0, "welded": 10}, {"t": 126.5, "welded": 10}, {"t": 127.0, "welded": 10}, {"t": 127.5, "welded": 10}, {"t": 128.0, "welded": 10}, {"t": 128.5, "welded": 10}, {"t": 129.0, "welded": 10}, {"t": 129.5, "welded": 10}]}, "mark": {"type": "area", "line": true, "tooltip": true, "interpolate": "step-after"}, "encoding": {"x": {"field": "t", "type": "quantitative", "title": "Time (s)"}, "y": {"field": "welded", "type": "quantitative", "title": "Welded crates", "scale": {"domain": [0, 10]}}}}
```

![Loose crates sliding into the headboard under braking, then hopping over a hump (test.cargo.brake and test.cargo.bump, native client)](../assets/img/fate-32/cargo.gif)

The CI `perf` job runs `cargo_bench` (the off-road drive with and without
its crates) against `[sim] cargo_overhead_pct = 10` in `perf-budgets.toml`,
and `tests/golden/cargo_brake` replays the brake test.

??? warning "Differences from Plane (spec 06b §11, FATE-32)"
    - **Welds are compound, not a temporary Fixed joint.** The welded item's
      collider joins the bed's body. Fixed joints (impulse or multibody)
      cost more than letting the crates rest (+34% and +44% against +14%),
      so they could not meet the 10% budget; the compound weld adds 1.9%.
      The bed's mass grows by the item's, but it is spread like the bed's
      own (massless collider), not at the item's exact spot.
    - **Release generalises the tilt rule** to the bed's apparent gravity, so
      welded cargo also lets go under hard braking, in turns and over bumps
      (the owner's FATE-32 additions), plus a crash rule (Δv over 3 m/s).
    - **Bed contacts** count at the bed's existing report threshold
      (1,500 N·s, from the impact boost), not 400 N·s; item contacts use 400.
    - **Press E to grab, and the forklift,** wait for an on-foot player and
      possession. Loading is a debug action now (`L`/`K` in the native client),
      and scavenging (FATE-34) will feed it.
    - **The off-road track** is a 12 m dirt heightfield with 4 cm rolls at
      9 m, 2 cm at 4.3 m, a cross-slope component and 8 mm ripples.
    - **The tilt test chocks the truck** to its tilting platform and takes the
      tailgate off: the test is about the cargo, not the tyres at 40°.
    - **The bump test runs at 60 km/h.** At 40–50 km/h a 6 cm hump does not
      unload the bed enough for a crate to leave the floor.
    - **`JointDesc::contacts`** (default off) keeps contacts between strapped
      bodies, and `PhysicsWorld` gains `remove_collider` and `set_body_mass`
      for the compound weld (Rapier, Jolt and bench-f64).

## The fleet (FATE-109)

FATE-109 gives the ten drivable pack vehicles (FATE-108) the pickup's
part-level physics: sedan, police car, panel van, ambulance, armoured van,
armoured car, cab truck, box truck, city bus and semi tractor. Their data is
in `data/vehicles/<id>.ron` and `data/parts/<id>_*.ron`; the
[fleet reference](../reference/fleet.md) has a GIF of each, the spec table
generated from those files, and the stat charts. The trailer, hitch and
props follow in later FATE-109 PRs.

### Generalised axles

`VehicleAssembly::wheels` is now a list. Each `WheelRef` carries its axle
letter (`f`, `m`, `r`, from the `ANCHOR_wheel_<axle><side>` name) and side,
sorted front to rear, left before right; a vehicle needs at least four wheels.
The front axle steers (Ackermann about the mean of the other axles' wheel
centres), every other axle is fixed, and the handbrake works on all non-front
axles.

The drivetrain sees a list of `DriveAxle { wheels, front, driven }`.
`DrivetrainSpec::driven` names the driven axles by letter (empty: all). The
centre diff splits the gearbox output $T$ between the driven front and rear
groups only when both are driven; a group's torque is shared equally between
its axles (an open inter-axle diff, as on a tandem), and each axle's diff
splits its share between its wheels:

$$
T_g = \begin{cases}\text{centre split of } T & \text{both groups driven}\\ T & \text{only group } g \text{ driven}\end{cases},\qquad
T_a = \frac{T_g}{n_g},\qquad (T_{a,l},\ T_{a,r}) = \text{diff}_a(T_a)
$$

*Worked example:* the semi tractor drives `m` and `r`, both in the rear
group. At 2,500 N·m in 1st (11.0) with a 4.065 final drive at 90% efficiency,
$T = 2500 \times 11.0 \times 4.065 \times 0.9 = 100{,}609$ N·m at the wheels;
no front group, so $T_r = T$; $n_r = 2$, so each tandem axle gets 50.3 kN·m
and each wheel 25.2 kN·m through its open diff.

### Where the drive torque reacts

The drive torque reaches a wheel through its spin joint's motor, which puts
the reaction $-\tau$ on the hub, so it loads the arm. That is right for a
**live axle**, whose differential sits in the axle housing, and it is what
the pickup's tests (spec 06b) are calibrated on. With **independent
suspension** the differential is on the chassis, and the driveshaft puts the
reaction there. `DrivetrainSpec::reaction` chooses: `Axle` (the default, and
the pickup) or `Chassis` (all ten fleet vehicles). With `Chassis`, each tick
adds $-\tau\hat a$ to the hub and $+\tau\hat a$ to the frame, about the wheel's
spin axis $\hat a$, which moves the reaction to the chassis.

Left on the arm, the reaction torque changes the force the arm presses into
the spring and the ground, by about the torque over the arm's length $\ell$:

$$
\Delta F_z \approx \frac{\tau}{\ell}
$$

*Worked example:* the police car makes 320 N·m; in 1st (3.0, final drive
4.925, 90%) that is $320 \times 3.0 \times 4.925 \times 0.9 = 4{,}255$ N·m
through the open rear diff, 2,128 N·m per wheel. Its rear arms are
$\ell = 0.50$ m long, so $\Delta F_z \approx 4.3$ kN, more than the 3.5 kN
static load on that corner. On the arm, launch would push the rear tyres down
far beyond the real squat. On the chassis, the same torque pitches the body
and the tyres see the load a real independent rear end gives.

A tyre-load correction instead (adding $\sigma\tau/\ell$ to the load the tyre
model sees, with no matching force) was tried first and dropped: it gave a
lifting inside wheel grip it did not have, and the pickup rolled over in
`steady_cornering` instead of sliding.

### Tie rods

The front hubs had independent PI holds that eased off around centre. On a
front-drive car the drive force at the scrub radius then splayed the wheels
to 27° of toe. A real rack lets the steering go light but holds toe through
the tie rods. Each tick splits the two hubs' angle errors into a common part
(steering) and a differential part (toe), and raises the hold torque from the
soft hold $H_s$ to the full hold $H$ with the toe's share:

$$
e_c = \tfrac12(e_l + e_r),\quad e_d = \tfrac12(e_l - e_r),\qquad
H' = H_s + (H - H_s)\,\frac{|e_d|}{|e_c| + |e_d| + 10^{-4}}
$$

*Worked example:* the sedan ($H_s$ 140 N·m centred, $H$ 2,800 N·m). Steering
both wheels 0.01 rad off: $e_d = 0$, so $H' = 140$ N·m and the wheel stays
light. Toe opening $\pm0.01$ rad: $e_c = 0$, share $0.01/0.0101 = 0.99$, so
$H' = 140 + 2660 \times 0.99 = 2{,}773$ N·m holds it.

### Tyre load

**Nominal load per tyre.** Grip falls with load as
$1 - \lambda(F_z/F_{z0} - 1)$ with $\lambda = 0.10$ (see the tyre model). The
tyre model's $F_{z0}$ is 3,700 N, a car tyre. `TireStats::nominal_load_n`
gives a tyre its own: each fleet tyre's is its static corner load, so a truck
tyre is not judged against a car's. *Worked example:* a box-truck rear tyre
at 9,270 N against 3,700 N would lose
$0.10 \times (9270/3700 - 1) = 15\%$ of its grip at rest; against its own
9,270 N it loses none.

**Per-corner preload.** Each spring link's rest length carries its own
corner's static load (measured by `examples/vehicle_settle.rs`), not the
axle mean, so a body whose mass is off-centre still sits level.

### Centre of mass

Each part's mass sits at its hulls' centroid. For a frame whose hulls are the
whole body shell, that is far too high: the box truck's frame hull is the cab
and the box, so its 3.7 t sat 1.9 m up and the whole truck's centre of mass
1.6 m above the ground, with a static rollover threshold $T/2h$ of 0.57 g.
It lifted both right wheels turning in at full lock at 17 km/h, and the bus
(1.44 m) went over the same way. `VehicleDef::frame_com` sets where the
frame's centre of mass sits (vehicle space; `BodyDesc::com` in the physics
layer, which Jolt ignores). `examples/frame_com.rs` solves it from two class
values, the whole vehicle's centre-of-mass height $h$ and front weight share
$f$, counting the other parts at their body origins:

$$
\mathbf c_\text{frame} = \frac{M\,\mathbf c^* - \sum_{i \ne \text{frame}} m_i\,\mathbf p_i}{m_\text{frame}},\qquad
\mathbf c^* = \big(0,\ y_\text{ground} + h,\ z_f + (1 - f)(z_r - z_f)\big)
$$

*Worked example:* the box truck, $M$ = 7,650 kg with a 3,715 kg frame,
$h$ = 1.20 m and $f$ = 0.42: the frame's centre of mass goes to
$(0.01, 1.11, 0.65)$ m, and $T/2h = 1.81 / 2.40 = 0.75$ g. The targets are
empty-vehicle figures: 0.55 m for the cars, 0.8 m for the panel van, about
1.0 m for the vans, armoured vehicles, cab truck and semi, 1.1 m for the bus
and 1.2 m for the box truck. Every vehicle is now at 0.75 g (box truck) or
more.

### Steering trim

`SteeringDef::trim_rad` is a fixed offset on the steering target: the thrust
angle an alignment shop would set. It is capped at `MAX_TRIM_RAD` = 0.5°
(parse rejects more) so it cannot hide a geometry fault, and every value is
in the fleet table.

The wheel and suspension anchors of every vehicle are mirror images to
0.1 mm, so the pull a trim cancels is not geometry. Most of it was **mass**:
with each frame's mass at its hull centroid the ambulance carried 54.6% of
its weight on the right and the bus 54%, and the unequal loads gave the
load-sensitive tyres unequal cornering stiffness and aligning torque. Putting
the frame's centre of mass on the centreline (above) balanced the loads to
within 1% and cut the untrimmed drift over 500 m from 38 m to 15 m on the
ambulance, 14.5 m to 1.5 m on the police car and 9.3 m to 1.2 m on the bus.
A steady steer angle $\delta$ gives a curvature $\kappa \approx \delta/L$, and
over a distance $s$ a drift of $\kappa s^2/2$.

*Worked example:* untrimmed, the ambulance still drifts 15.0 m over 500 m, a
curvature $\kappa = 2 \times 15.0 / 500^2 = 1.2\times10^{-4}$ 1/m. Its
wheelbase is 3.97 m, so $\delta = \kappa L = 4.8\times10^{-4}$ rad: the trim
`examples/vehicle_trim.rs` found is 0.00052 rad (0.030°), which leaves
0.06 m. Its remaining pull is not explained by load or anchors (its one
asymmetric part, the side door, weighs little); at 0.030° it is the largest
trim in the fleet, a seventeenth of the cap. Every other trim is under
0.004°.

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "Drift over 500 m of straight road with and without the steering trim", "width": "container", "height": 260, "data": {"values": [{"vehicle": "sedan", "untrimmed_m": 0.507, "trimmed_m": 0.0}, {"vehicle": "police_sedan", "untrimmed_m": 1.539, "trimmed_m": 0.06}, {"vehicle": "panel_van", "untrimmed_m": 0.099, "trimmed_m": 0.099}, {"vehicle": "ambulance", "untrimmed_m": 14.968, "trimmed_m": 0.061}, {"vehicle": "armoured_van", "untrimmed_m": 1.094, "trimmed_m": 0.034}, {"vehicle": "armoured_car", "untrimmed_m": 0.963, "trimmed_m": 0.057}, {"vehicle": "cab_truck", "untrimmed_m": 0.289, "trimmed_m": 0.012}, {"vehicle": "box_truck", "untrimmed_m": 0.237, "trimmed_m": 0.009}, {"vehicle": "city_bus", "untrimmed_m": 1.178, "trimmed_m": 0.005}, {"vehicle": "semi_tractor", "untrimmed_m": 0.128, "trimmed_m": 0.128}]}, "transform": [{"fold": ["untrimmed_m", "trimmed_m"], "as": ["case", "m"]}], "mark": {"type": "bar", "tooltip": true}, "encoding": {"y": {"field": "vehicle", "type": "nominal", "title": null}, "yOffset": {"field": "case"}, "x": {"field": "m", "type": "quantitative", "title": "Drift over 500 m (m)", "scale": {"type": "symlog"}}, "color": {"field": "case", "type": "nominal", "title": null}}}
```

### Impact boost look-ahead between vehicles

The impact boost (ADR 0005) raised the solver iterations after a hit or when
a frame ray found terrain ahead. Two vehicles closing fast could still meet
on a normal tick. Each tick, for every pair, each vehicle's
`probe_half_extents` box is turned into a world AABB
($\mathbf e = |R|\,\mathbf h$) and the pair's relative velocity
$\mathbf v = \mathbf v_b - \mathbf v_a$ sweeps one against the other over
`lookahead_s`, when the vehicles are closing faster than `min_speed_mps`.
Overlap anywhere in the sweep (a slab test per axis) starts the boost on both.

*Worked example:* two sedans flat out at each other from 80 m apart
(`tests/v2v_boost.rs`) meet near the middle; with
`lookahead_s` = 0.3 s the boost starts at tick 298 and the frames first touch
at tick 316, 18 ticks (0.30 s) later, with 0.35 mm of joint error.

### Tests and tuning

`crates/game/tests/fleet.rs` runs every vehicle through the pickup's tests:
straight drift ≤ 0.5 m over 500 m, slalom, 0-100 km/h (0-80 for the bus) and
top speed in its class band, an 80 km/h wall crash with joint error ≤ 2 cm,
and the FATE-107 bump course at 30, 60 and 90 km/h. They run hundreds of
thousands of ticks, so they are release-only (`cargo test --release -p
fate-game --test fleet`, a CI step); in a debug build they are ignored. The
worst crash joint error is the cab truck's, 7 mm.

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "Acceleration time against each vehicle's class band (0-100 km/h; 0-80 for the bus)", "width": "container", "height": 300, "data": {"values": [{"vehicle": "sedan", "s": 12.3, "lo": 9.0, "hi": 13.5}, {"vehicle": "police_sedan", "s": 10.02, "lo": 8.0, "hi": 11.5}, {"vehicle": "panel_van", "s": 17.63, "lo": 12, "hi": 19}, {"vehicle": "ambulance", "s": 23.27, "lo": 16, "hi": 27}, {"vehicle": "armoured_van", "s": 21.1, "lo": 16, "hi": 25}, {"vehicle": "armoured_car", "s": 14.28, "lo": 12, "hi": 18}, {"vehicle": "cab_truck", "s": 29.02, "lo": 24, "hi": 40}, {"vehicle": "box_truck", "s": 31.9, "lo": 26, "hi": 42}, {"vehicle": "city_bus", "s": 24.92, "lo": 20, "hi": 45}, {"vehicle": "semi_tractor", "s": 20.03, "lo": 16, "hi": 28}]}, "layer": [{"mark": {"type": "rule", "strokeWidth": 8, "opacity": 0.35}, "encoding": {"y": {"field": "vehicle", "type": "nominal", "title": null}, "x": {"field": "lo", "type": "quantitative", "title": "Acceleration time (s)"}, "x2": {"field": "hi"}}}, {"mark": {"type": "point", "filled": true, "size": 80, "tooltip": true}, "encoding": {"y": {"field": "vehicle", "type": "nominal"}, "x": {"field": "s", "type": "quantitative"}}}]}
```

**Box truck settle sweep.** The box truck's kerb settle at 90 km/h (the
bump-course rule: roll and pitch rates under 3°/s within 1 s, here held to
0.9 s) was chaotic, 0.67 to 1.4 s, until its rear anti-roll bar went to 4×
the class value and its centre of mass came down to 1.2 m. The sweep below
varies the damping scale and the front anti-roll scale (rear 4×). Every
point is at or under 0.90 s. The shipped point (damping 1.1, front 2.5)
settles in 0.47 s, and the whole block from damping 1.05 to 1.15 and front
2.0 to 3.0 settles in 0.45 to 0.53 s, with every wheel over 95% contact.
Above damping 1.2 the settle measure catches a second roll-rate peak just
over 3°/s and reads 0.75–0.90 s.

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "Box truck kerb settle at 90 km/h against damping scale and front anti-roll scale (rear 4x); shipped point 1.1, 2.5", "width": "container", "height": 220, "data": {"values": [{"damp": 1.05, "arb_f": 2.0, "settle_s": 0.5}, {"damp": 1.05, "arb_f": 2.5, "settle_s": 0.53}, {"damp": 1.05, "arb_f": 3.0, "settle_s": 0.53}, {"damp": 1.1, "arb_f": 2.0, "settle_s": 0.48}, {"damp": 1.1, "arb_f": 2.5, "settle_s": 0.47}, {"damp": 1.1, "arb_f": 3.0, "settle_s": 0.53}, {"damp": 1.15, "arb_f": 2.0, "settle_s": 0.48}, {"damp": 1.15, "arb_f": 2.5, "settle_s": 0.57}, {"damp": 1.15, "arb_f": 3.0, "settle_s": 0.45}, {"damp": 1.2, "arb_f": 2.0, "settle_s": 0.88}, {"damp": 1.2, "arb_f": 2.5, "settle_s": 0.85}, {"damp": 1.2, "arb_f": 3.0, "settle_s": 0.85}, {"damp": 1.25, "arb_f": 2.0, "settle_s": 0.87}, {"damp": 1.25, "arb_f": 2.5, "settle_s": 0.75}, {"damp": 1.25, "arb_f": 3.0, "settle_s": 0.8}, {"damp": 1.3, "arb_f": 2.0, "settle_s": 0.9}, {"damp": 1.3, "arb_f": 2.5, "settle_s": 0.88}, {"damp": 1.3, "arb_f": 3.0, "settle_s": 0.87}, {"damp": 1.35, "arb_f": 2.0, "settle_s": 0.9}, {"damp": 1.35, "arb_f": 2.5, "settle_s": 0.87}, {"damp": 1.35, "arb_f": 3.0, "settle_s": 0.82}]}, "layer": [{"mark": "rect", "encoding": {"x": {"field": "damp", "type": "ordinal", "title": "Damping scale"}, "y": {"field": "arb_f", "type": "ordinal", "title": "Front anti-roll scale", "sort": "descending"}, "color": {"field": "settle_s", "type": "quantitative", "title": "Settle (s)", "scale": {"domain": [0.3, 1.1], "scheme": "redyellowgreen", "reverse": true}}}}, {"mark": {"type": "text", "fontSize": 12}, "encoding": {"x": {"field": "damp", "type": "ordinal"}, "y": {"field": "arb_f", "type": "ordinal", "sort": "descending"}, "text": {"field": "settle_s", "type": "quantitative", "format": ".2f"}}}]}
```

The light cars needed more damping than the class formula gave (sedan and
police car 1.5×: at 1.2× the sedan took 1.02 s to settle after the kerb), and
the semi a 2× rear anti-roll bar. Every vehicle leaves the 10 cm kerb at
90 km/h on two wheels for a moment, as the pickup does (FATE-107); the light
cars lift most, so the kerb-side contact rule (93%) is what they pass on.

!!! warning "The semi's tandem is at the contact bar"
    At 90 km/h the semi's left tandem wheels (not kerb side, so the bar is
    95%) are in contact 94.2–96.0% of the course across damping scales 1.0
    to 1.3, with no trend: 1.0 and 1.1 pass, 1.05, 1.2 and 1.3 do not. The
    shipped 1.1 passes (95.3% worst). Two independent axles on one rigid
    frame share the bumps badly; a walking-beam tandem (second FATE-109 PR)
    or tyre compliance (FATE-113, evaluated in the third) should give it
    margin.

### Weapon mounts

Weapons belong to the vehicle: each vehicle file lists its weapon mounts,
and the class sets how many and what size (owner rule, FATE-109). A weapon
is a `WeaponMount` part mounted at the mount's anchor; with none there the
mount is empty and the garage shows an empty slot. Weapon models and firing
come in Phase 2 (FATE-49).

| Vehicle | Mounts |
| --- | --- |
| Sedan, police car | `HOOD L` |
| Panel van, ambulance, armoured van | `ROOF M` |
| Armoured car | `TURRET H` (the asset's turret anchor) |
| Cab truck | `ROOF H` (its body mount carries the box body) |
| Box truck | `ROOF H` |
| City bus | `ROOF F M`, `ROOF R M` |
| Semi tractor | `CAB H` |
| Pickup | `BED H` (the bed mount), `HOOD L` |

The positions are the hood or roof tops from `examples/mount_points.rs`. An
anchor that no part defines is added to the frame (a fixed joint that breaks
at 10,000 N·s, like the bed mount), at the model's node of that name or the
mount's vehicle-space `pos`. `garage::fit` fits a weapon to an empty mount
when its id carries the mount's size word (`light`, `medium`, `heavy`) and
refuses another size; `garage::weapon_mounts` lists the mounts with what is
fitted, for the garage screen and the HUD, which shows only the mounts the
current vehicle has. Every mount is swappable.

![The pickup in the garage: BED H holds the bed mount, HOOD L is empty](../assets/img/fate-109/mounts-garage.png)

![The bus HUD: its two roof mounts, both empty](../assets/img/fate-109/mounts-hud.png)

??? warning "Differences from Plane (FATE-109)"
    - **Class masses.** Plane suggests about 2.5 t for a van or ambulance and
      3–5 t for armoured cars. The panel van is 2.4 t, but the ambulance is
      4.3 t (a box body on a truck chassis) and the armoured van 5.3 t. The
      bus (12.2 t), box truck (7.7 t), semi (8.4 t) and police car (1.7 t)
      are near Plane's figures.
    - **The bus is timed 0-80 km/h** (20–45 s), not 0-100: it is governed to
      about 100 km/h, so 0-100 would time the governor.
    - **Only the front axle steers.** None of the ten needs rear steering;
      the assembly supports it, but no data uses it yet.
    - **New model pieces** not in Plane: drive reaction per vehicle, tie-rod
      toe hold, frame centre of mass, per-tyre nominal load, per-corner
      preload and steering trim (capped at 0.5°).
    - **Split into three PRs.** This PR is the ten drivable vehicles. The
      trailer, fifth-wheel hitch, jackknife test, semi-with-trailer golden
      and the 30-vehicle 8 ms budget come in the second PR; the props and
      the FATE-113 tyre-compliance evaluation in the third. `bench.fleet30`
      and the per-vehicle step cost are recorded in CI now.
    - **Plan stats** (speed, handling, durability, payload) come from
      FATE-33, which reads these files.

## Prepared colliders (FATE-29)

`PreparedCollider::new(desc)` builds a collider's engine geometry ahead of time, on any thread. For Rapier that is the shape, including a trimesh's bounding-volume tree. `PhysicsWorld::add_prepared_collider(body, prepared)` then inserts it, with the same result as `add_collider(body, &prepared.desc)`. Backends that can't use prebuilt geometry fall back to `add_collider` (the trait's default method), so Jolt is unchanged. The terrain colliders ([world, Edits and colliders](world.md#edits-and-colliders)) use it to keep the 0.4 to 0.7 ms trimesh build off the main thread.
