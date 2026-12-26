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
    +body_state(BodyHandle) BodyState
    +set_body_state(BodyHandle, &BodyState)
    +step(&StepConfig, &mut Vec~PhysicsEvent~)
    +raycast(origin, dir, max, QueryFilter) Option~RayHit~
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
| `Shape` | `Ball`, `Cuboid` (half-extents), `Capsule` and `Cylinder` (along Y), `ConvexHull`, `TriMesh`, `HeightField` |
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
2. **Load.** $F_z$ is the corner spring force $k\,(L_0 - L)$ plus the
   unsprung weight, clamped at 0; it is 0 without contact.
3. **Slip.** $v_x$ and $v_y$ are the contact velocity along the wheel's
   heading and side, and $\omega r$ the tread speed:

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
| `test.tire.skidpad` | 0.8–0.95 g, street tyres on asphalt | **0.91 g** at 44 km/h (1 s average of the acceleration perpendicular to the velocity) |
| `test.tire.braking` | 100–0 km/h in 38–45 m on asphalt | **43.8 m** in 3.4 s (wheels lock; no ABS) |
| `test.tire.mud_hill_*` | Mud tyres climb the mud hill where street tyres fail | 25° mud slope, 21 m high: mud tyres reach the top (22.4 m); street tyres stall at 6.4 m |
| `test.tire.parked` | A parked truck on 20° creeps < 1 cm in 60 s | **2.4 mm** |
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
  w --> shift["auto shift<br/>up 0.92 / down 0.45 redline"] --> box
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
stable. Below `launch_rpm` the auto-clutch carries only what holds the
engine at launch speed. It is open below $1.2\times$ idle with no throttle,
open during a shift, and closes over `clutch_engage_s`.

**Gearbox.** $T_\text{out} = T_c \cdot \text{ratio} \cdot \text{final} \cdot \eta$,
times `low_range` in low range. The auto box shifts up at 0.92 × redline
and down at 0.45 × redline, but only if the lower gear stays under
0.85 × redline. It reads the slowest wheel, so a spinning wheel does not
shift it, and it holds a gear for at least 1 s. In manual mode the shift
buttons move one gear per press. Asking for reverse below a walking pace
selects reverse.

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
$E \leftarrow E - P\,\Delta t$, and adds heat,
$H \leftarrow H + P\,h\,\Delta t$, for Cooling later. An empty cell caps power
at `limp_power_frac` (35%) of rated, so the vehicle limps on and is never
stranded. See [Power cell](../specs/power-cell.md).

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
    - **The auto-clutch holds `launch_rpm`** (3,500) while it slips, so the
      truck pulls away instead of bogging down.
    - **Auto shifting** reads the slowest wheel, holds a gear for 1 s, and
      only downshifts if the lower gear stays under 0.85 × redline.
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

- **Mass conditioning (FATE-101).** Arms are 40 kg and hubs 30 kg, and the
  frame is lighter to keep the 1,503 kg total. Hubs, arms and wheels have
  inertia ×4. The largest joint mass ratio is 44:1.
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
- **Cost.** One pickup steps in 0.244 ms (p50, M1 Pro, release, including the
  ground and ECS systems), against a 0.25 ms budget.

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

## Prepared colliders (FATE-29)

`PreparedCollider::new(desc)` builds a collider's engine geometry ahead of time, on any thread. For Rapier that is the shape, including a trimesh's bounding-volume tree. `PhysicsWorld::add_prepared_collider(body, prepared)` then inserts it, with the same result as `add_collider(body, &prepared.desc)`. Backends that can't use prebuilt geometry fall back to `add_collider` (the trait's default method), so Jolt is unchanged. The terrain colliders ([world, Edits and colliders](world.md#edits-and-colliders)) use it to keep the 0.4 to 0.7 ms trimesh build off the main thread.
