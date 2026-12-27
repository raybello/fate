# Part data format and vehicle assembly

FATE-22, Plane spec 06b §1. A vehicle is a frame plus parts mounted at named
anchors. Every part is its own rigid body, joined to its parent by the joint
its anchor names. This page covers the file formats, the assembly rules, and
the checks. The code is `fate_sim::vehicle` (see
[sim architecture](../architecture/sim.md#vehicle-assembly)).

??? warning "Differences from Plane (spec 06b §1 and FATE-22)"
    - **`AnchorDef` carries geometry.** Besides `name` and `joint`, an anchor
      has an optional part-local `pos` and `axis`, so primitive parts work
      without a glb. `joint` is optional: an anchor without one is a link end
      (a spring mount).
    - **`{s}` suffixes and mirroring.** Anchor names, hull names and glb node
      names can contain `{s}`, which the mount's `suffix` replaces. A mount
      can set `mirror: true` to flip the part's positions in X. One arm, hub
      or door definition then serves both sides.
    - **`VehicleDef` has `model`, `frame_at` and `links`.** `model` is the
      vehicle glb whose `ANCHOR_*` empties and part nodes give positions.
      `frame_at` places a primitive frame. `links` are extra joints between
      two anchors; springs are links. A mount can also name a `node` in the
      model that places and draws the part.
    - **Geometry strings:** `prim:cylinder(r, half_width)` (along X),
      `prim:ball(r)`, `prim:compound` (uses `prims`), `prim:wheel` (sized
      from the tyre stats) and `prim:none` (mass only), as well as Plane's
      `prim:box(hx, hy, hz)`.
    - **Centre of mass.** Mass and inertia come from the part data
      (`BodyDesc::mass` and `inertia_scale`). The centre of mass still comes
      from the collider shapes, because `PhysicsWorld` has no centre-of-mass
      override. Mass-only parts have it at the body origin.
    - **`detach` returns `Debris { part, body, carried }`.** Parts mounted on
      the detached part come off with it.
    - **The core chip is 12 kg, not 5 kg**, so the frame-to-chip mass ratio
      stays under 1:60 (58:1). Tyres are 0.375 m in radius, matching the art
      wheel (Plane: about 0.40 m, tunable).
    - **Collision filtering by kind** (FATE-101):
      - attached panels, utilities and weapon mounts skip terrain and other
        vehicles' bodies;
      - hidden parts (engine, gearbox, battery, chip, arms, hubs) have no
        colliders until they break off;
      - debris collides with everything.

      Panel-to-other-vehicle contacts come back with per-vehicle filtering in
      Phase 3.
    - **FATE-23 additions:**
      - `PartDef::ccd` (off by default);
      - `VehicleDef::anti_roll`, `controller` (steering and the temporary
        drive) and `impact_break`.

      `prim:wheel` now *collides as a sphere* of the tyre radius and draws as
      the tread cylinder: cylinder wheels hopped above 20 m/s on Rapier.
      Since FATE-25 the sphere has zero friction (`FrictionCombine::Min`)
      and the tyre model owns grip. Steering gained `caster_trail_m` and
      `centred_torque_nm`. The FATE-23 aids (`yaw_damping_s`, `heading_hold`)
      and the drive's traction control and lock coupling are removed, and
      the drive has a `speed_fade_mps` band.
    - **FATE-24:**
      - `PartStats` gains `Engine`, `Gearbox`, `Diff` and `Battery`;
      - `VehicleDef` gains `drivetrain` (diff part ids) and `aero`;
      - the controller's temporary drive is replaced by `brakes`.
    - **FATE-106:** `VehicleDef::impact_boost` (contact impulse, Δv,
      iterations, ticks, look-ahead time, minimum speed, probe box), as
      described in [ADR 0005](../adr/0005-impact-solver-boost.md).
      Assembled parts carry `render_shapes`: the glb mesh as a render-only
      `TriMesh`.
    - **FATE-107:**
      - `SteeringDef` gains `ackermann_pct`, `bump_steer_rad_per_m` and
        `damper_nms_rad`, all defaulting to 0;
      - `VehicleDef` gains `alignment` (per-axle `toe_deg` and `camber_deg`,
        plus `caster_deg` and `kpi_deg`) and `suspension` (per-axle progressive
        rate, two-rate bump and rebound damping, and bump and droop stops);
      - `data/tire_model.ron` gains `camber_slip_per_rad`;
      - assembled parts carry `joint_axis`, the mount joint's axis in the
        parent's frame.

      Caster and kingpin inclination tilt the revolute joints mounted at
      `ANCHOR_steer_*`, and toe and camber turn the wheels mounted at the
      corners `fl`, `fr`, `rl` and `rr`. The FATE-95 node and anchor names
      are unchanged.
    - **FATE-32:**
      - `data/cargo/<item>.ron` cargo prefabs (`CargoDef`: shape, mass,
        friction μ, restitution) and `data/cargo/rules.ron` (`CargoRules`);
      - `VehicleDef::cargo` (`CargoAreaDef`): the cargo part, its extra load
        surfaces, the load volume and the tie-down anchors;
      - beds gain link-only `ANCHOR_tie_l1`…`l4` and `ANCHOR_tie_r1`…`r4`;
      - `JointDesc::contacts` (default off) keeps contacts between jointed
        bodies (straps), and `PhysicsWorld` gains `remove_collider` and
        `set_body_mass`.

      See [Cargo in the bed](../architecture/sim.md#cargo-in-the-bed-fate-32).
    - **FATE-109:**
      - `VehicleClass` gains `Car`, `Van`, `Armoured`, `Truck`, `Bus`,
        `SemiTractor`, `Trailer` and `Prop`;
      - wheels are any number of axles `f`, `m`, `r` (anchors
        `ANCHOR_wheel_<axle><side>`), at least four wheels;
      - `DrivetrainSpec` gains `driven` (axle letters, empty for all) and
        `reaction` (`Axle`, the default, or `Chassis`: where the drive
        torque reacts);
      - `SteeringDef` gains `trim_rad` (default 0, capped at 0.5°);
      - `TireStats` gains `nominal_load_n` (default: the tyre model's);
      - `VehicleDef` gains `targets` (the class bands the fleet tests check:
        `accel_to_kmh`, `accel_s`, `top_kmh`) and `frame_com` (where the
        frame's centre of mass sits, vehicle space; default the hulls'
        centroid);
      - `BodyDesc` gains `com`, a body-local centre-of-mass override (Rapier;
        Jolt ignores it);
      - `VehicleDef` gains `weapon_mounts`: `(anchor, size, label, pos)`, the
        class's weapon mounts. A part mounted at `anchor` in `mounts` is the
        fitted weapon; with none there the mount is empty. An anchor no part
        defines goes on the frame, at the model node of that name or at the
        vehicle-space `pos`;
      - `VehicleDef` gains `hitch` (`HitchDef`: the part anchor a kingpin
        locks onto, the yaw limit and the break impulse), `towed`
        (`TowedDef`: the kingpin anchor) and `walking_beams`
        (`WalkingBeamDef`: front and rear corner, and the share of stiffness
        the beam takes out of their opposed mode); `PhysicsWorld` gains
        `joint_impulse`;
      - third PR: `HitchDef::kind` (`Swivel`, the default, or `Fixed`), a
        hitch anchor may be a model node on the frame, a `Prop` vehicle may
        have no wheels, and loose props live in `data/props/*.ron`
        (`PropDef`: model, salvage loot table, and per chunk its node,
        hulls, mass, break impulse and salvage kind).

      See [The fleet](../architecture/sim.md#the-fleet-fate-109).
    - **FATE-113:** `TireStats` gains `vertical` (`TireVertical`:
      `stiffness_n_m`, `damping_ns_m`, `travel_m`; default none, a rigid
      tyre). A tyre with it gets a vertical spring and a sphere collider
      `travel_m` smaller than `radius_m`, the rim's backstop, which reports
      hard contacts. `PhysicsWorld` gains `set_ray_springs` and
      `ray_spring_out`. See
      [Tyre springs](../architecture/sim.md#tyre-springs-fate-113).
    - **`smoke.pickup_art`** (moved here from FATE-95) drives the art pickup
      200 m. It uses a temporary wheel-motor drive with no tyre model, so the
      launch yaws the truck about 6° (18 m sideways over 224 m). FATE-23's
      straight-line test bounds drift.

## How a vehicle is assembled

```mermaid
flowchart TB
  parts["data/parts/*.ron<br/>PartDef"] --> lib["PartLibrary<br/>parts + glb Models"]
  glb["assets/vehicles/pickup/pickup.glb<br/>part nodes, COL_*, ANCHOR_*"] --> lib
  vdef["data/vehicles/*.ron<br/>VehicleDef"] --> asm
  lib --> asm["assemble(world, def, lib, at)"]
  asm --> f["1. frame body<br/>(model node or frame_at)"]
  f --> m["2. each mount in order:<br/>find the anchor on an earlier part,<br/>place the child, add the anchor's joint"]
  m --> l["3. links (springs)"]
  l --> out["VehicleAssembly<br/>parts, joints, wheels fl/fr/rl/rr"]
  out --> ecs["fate_game::vehicle::spawn_vehicle<br/>entity per part: PartOf, PartHealth, PartSlot, Transform"]
  out --> det["detach(world, v, part) → Debris"]
```

**Anchor frame.** If the vehicle model has an empty with the anchor's name,
its transform is used. Otherwise the anchor's `pos` and `axis` on the owning
part are used, with `pos.x` negated when that part was mirrored. The
anchor's local X is the joint axis.

**Child placement**, first match:

1. The mount names a `node`: the body goes at that model node (wheels, hubs).
2. The part's mesh is a node of the vehicle model: the body goes at that node
   (frame, panels, bed).
3. Otherwise the part's `attach` point goes on the anchor, so the body sits at
   $\mathbf{p}_\text{anchor} - R_\text{parent}\,\mathbf{a}$ (primitive parts).

**Joint frames.** Both joint anchors are the same world frame $W$, written in
each body's space: $A_a = P_a^{-1} W$ and $A_b = P_b^{-1} W$.

**Mass ratio.** The ratio of the heavier to the lighter body of each joint is
recorded. The stability rule (06b §2) keeps it at or under 60:

$$
r_j = \frac{\max(m_a, m_b)}{\min(m_a, m_b)} \le 60
$$

*Worked example:* the frame (700 kg) and the core chip (12 kg) give
$r = 700 / 12 = 58.3$. The 5 kg chip in 06a would give 140. The primitive
pickup's largest ratio is that 58.3.

**Joint error** is the largest separation of the two anchor points over the
rigid joints (all but springs and distances):

$$
e = \max_j \left\lVert (\mathbf{x}_a + R_a \mathbf{a}_j) - (\mathbf{x}_b + R_b \mathbf{b}_j) \right\rVert
$$

## `test.assembly`: drop and settle

`test.assembly` assembles the primitive pickup 1 m above flat ground and lets
it fall. The landing peaks at 25.7 mm. From 4 s on, the error stays at
**0.93 mm**, against a 10 mm limit. The art pickup settles at 1.26 mm in the
same test.

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "test.assembly: joint error and frame height after a 1 m drop",
  "width": "container",
  "height": 220,
  "data": {"values": [
      {"t": 0.10, "mm": 0.00, "y": 1.599},
      {"t": 0.20, "mm": 0.00, "y": 1.450},
      {"t": 0.30, "mm": 0.00, "y": 1.202},
      {"t": 0.40, "mm": 0.00, "y": 0.857},
      {"t": 0.50, "mm": 3.91, "y": 0.486},
      {"t": 0.60, "mm": 0.87, "y": 0.480},
      {"t": 0.70, "mm": 0.36, "y": 0.553},
      {"t": 0.80, "mm": 0.66, "y": 0.575},
      {"t": 0.90, "mm": 0.90, "y": 0.566},
      {"t": 1.00, "mm": 1.01, "y": 0.554},
      {"t": 1.10, "mm": 0.96, "y": 0.548},
      {"t": 1.20, "mm": 0.93, "y": 0.548},
      {"t": 1.30, "mm": 0.92, "y": 0.550},
      {"t": 1.40, "mm": 0.92, "y": 0.551},
      {"t": 1.50, "mm": 0.91, "y": 0.552},
      {"t": 1.60, "mm": 0.93, "y": 0.552},
      {"t": 1.70, "mm": 0.93, "y": 0.552},
      {"t": 1.80, "mm": 0.93, "y": 0.552},
      {"t": 1.90, "mm": 0.93, "y": 0.552},
      {"t": 2.00, "mm": 0.93, "y": 0.552},
      {"t": 2.10, "mm": 0.93, "y": 0.552},
      {"t": 2.20, "mm": 0.93, "y": 0.552},
      {"t": 2.30, "mm": 0.93, "y": 0.552},
      {"t": 2.40, "mm": 0.93, "y": 0.552},
      {"t": 2.50, "mm": 0.93, "y": 0.552},
      {"t": 2.60, "mm": 0.93, "y": 0.552},
      {"t": 2.70, "mm": 0.93, "y": 0.552},
      {"t": 2.80, "mm": 0.93, "y": 0.552},
      {"t": 2.90, "mm": 0.93, "y": 0.552},
      {"t": 3.00, "mm": 0.93, "y": 0.552},
      {"t": 3.10, "mm": 0.93, "y": 0.552},
      {"t": 3.20, "mm": 0.93, "y": 0.552},
      {"t": 3.30, "mm": 0.93, "y": 0.552},
      {"t": 3.40, "mm": 0.93, "y": 0.552},
      {"t": 3.50, "mm": 0.93, "y": 0.552},
      {"t": 3.60, "mm": 0.93, "y": 0.552},
      {"t": 3.70, "mm": 0.93, "y": 0.552},
      {"t": 3.80, "mm": 0.93, "y": 0.552},
      {"t": 3.90, "mm": 0.93, "y": 0.552},
      {"t": 4.00, "mm": 0.93, "y": 0.552},
      {"t": 4.10, "mm": 0.93, "y": 0.552},
      {"t": 4.20, "mm": 0.93, "y": 0.552},
      {"t": 4.30, "mm": 0.93, "y": 0.552},
      {"t": 4.40, "mm": 0.93, "y": 0.552},
      {"t": 4.50, "mm": 0.93, "y": 0.552},
      {"t": 4.60, "mm": 0.93, "y": 0.552},
      {"t": 4.70, "mm": 0.93, "y": 0.552},
      {"t": 4.80, "mm": 0.93, "y": 0.552},
      {"t": 4.90, "mm": 0.93, "y": 0.552},
      {"t": 5.00, "mm": 0.93, "y": 0.552},
      {"t": 5.10, "mm": 0.93, "y": 0.552},
      {"t": 5.20, "mm": 0.93, "y": 0.552},
      {"t": 5.30, "mm": 0.93, "y": 0.552},
      {"t": 5.40, "mm": 0.93, "y": 0.552},
      {"t": 5.50, "mm": 0.93, "y": 0.552},
      {"t": 5.60, "mm": 0.93, "y": 0.552},
      {"t": 5.70, "mm": 0.93, "y": 0.552},
      {"t": 5.80, "mm": 0.93, "y": 0.552},
      {"t": 5.90, "mm": 0.93, "y": 0.552},
      {"t": 6.00, "mm": 0.93, "y": 0.552}
  ]},
  "layer": [
    {"mark": {"type": "line", "point": false, "tooltip": true},
     "encoding": {"x": {"field": "t", "type": "quantitative", "title": "Time (s)"},
                  "y": {"field": "mm", "type": "quantitative", "title": "Max joint error (mm)"}}},
    {"mark": {"type": "rule", "strokeDash": [4, 4], "color": "#c0392b"},
     "encoding": {"y": {"datum": 10}}}
  ]
}
```

| Budget (FATE-22) | Measured (M1 Pro, release) | Limit |
| --- | --- | --- |
| Assemble the 25-body primitive pickup | 0.50 ms | 2 ms |
| Load all 25 part files and the pickup glb | 7.1 ms | 100 ms |
| Settled joint error, primitive / art | 0.93 / 1.26 mm | 10 mm |
| Largest joint mass ratio | 58.3 | 60 |

## `PartDef`: `data/parts/*.ron`

| Field | Type | Meaning |
| --- | --- | --- |
| `version` | `u32` | Must be 1 |
| `id` | string | Unique, for example `tire.all_terrain` |
| `kind` | `PartKind` | `Frame`, `Panel`, `Engine`, `Transmission`, `Differential`, `Suspension`, `Tire`, `Wheel`, `Brake`, `Battery`, `CoreChip`, `Cooling`, `Utility`, `WeaponMount`, `Bed` |
| `mesh` | string | `path.glb#node` or `prim:box(hx,hy,hz)`, `prim:cylinder(r,hw)`, `prim:ball(r)`, `prim:compound`, `prim:wheel`, `prim:none` |
| `prims` | list of `(shape, at)` | Shapes for `prim:compound` (`Box(hx,hy,hz)`, `Cylinder(r,hw)`, `Ball(r)`) |
| `hulls` | list of strings | `COL_*` nodes in the mesh's glb; `{s}` allowed |
| `mass` | kg | Overrides collider density |
| `inertia_scale` | × | Multiplies the angular inertia (4 on arms and hubs) |
| `health` | hit points | Damage arrives in FATE-31 |
| `anchors` | list of `AnchorDef` | Where children mount |
| `attach` | m, part-local | The point that sits on the parent's anchor (primitive placement) |
| `stats` | `Tire(...)` or omitted | Kind-specific stats |
| `perk_slots` | `u8` | Perk slots |
| `ccd` | `bool`, default false | Continuous collision detection on the body (FATE-23) |
| `hull_floor_m` | `Option<f32>`, default none | Part-local height below which the hulls' points are raised to it, m: flexible art (the semi's mud flaps) that must not carry the part on the ground |

`AnchorDef` is `(name, joint: Option<JointTemplate>, pos, axis)`.
`JointTemplate` is `(kind, break_impulse, motor, multibody)`, where `kind`
is one of:

- `Fixed`;
- `Revolute(limits)` or `Prismatic(limits)`, about the anchor's local X;
- `Spring(rest, stiffness, damping)`;
- `Spherical`;
- `Distance(min, max)`.

Loaders reject unknown fields, and `fate-sim`'s `vehicle_assembly` test
loads every file.

### Every part

--8<-- "reference/generated/parts-all.md"

### Tyres

--8<-- "reference/generated/parts-tires.md"

#### Tyre springs

`vertical: Some((stiffness_n_m, damping_ns_m, travel_m))` in a tyre's stats
(FATE-113). The preload is `nominal_load_n / stiffness_n_m`: under its nominal
load the wheel centre sits at `radius_m`, as a rigid tyre's would. The
fleet's tyres (from the FATE-109 generator) are set for an 18 mm sag at their
nominal load and 0.3 of critical damping on the corner's unsprung mass. The
semi tractor's drive tyres are rated for the trailer's kingpin load as well.

--8<-- "reference/generated/parts-tire-springs.md"

## `VehicleDef`: `data/vehicles/*.ron`

| Field | Meaning |
| --- | --- |
| `version`, `id`, `class` | Format version 1, unique id, `Pickup4x4`, `Car`, `Van`, `Armoured`, `Truck`, `Bus`, `SemiTractor`, `Trailer` or `Prop` |
| `model` | Optional vehicle glb that gives anchor and part positions |
| `frame`, `frame_at` | Root part id; frame origin in vehicle space when it has no model node |
| `mounts` | `(anchor, part, suffix, mirror, node)` in order; each anchor must belong to an earlier part |
| `links` | `(a, b, joint)`: extra joints between two anchors, such as springs |
| `anti_roll` | `(left, right, stiffness_nm_rad)`: torsion springs between the arms mounted at two anchors (FATE-23) |
| `controller` | `Some((steering: (...), drive: (...)))`: steering and temporary-drive tuning (FATE-23; see the [tuning guide](../guides/tuning-vehicles.md)) |
| `impact_break` | `Some((min_impulse_ns, radius_m))`: a frame or bed contact above the impulse breaks off panels mounted within the radius (until FATE-31) |
| `drivetrain` | `Some((front_diff, rear_diff, centre_diff, driven, reaction))`: diff part ids (FATE-24); driven axle letters and drive reaction (FATE-109) |
| `targets` | `Some((accel_to_kmh, accel_s, top_kmh))`: class bands for the fleet tests (FATE-109) |
| `frame_com` | `Some((x, y, z))`: the frame's centre of mass, vehicle space, m (FATE-109) |
| `hitch` | `Some((anchor, kind, yaw_limit_rad, break_impulse_ns, break_window_s))`: where a towed vehicle's kingpin locks (FATE-109). `break_window_s` (default none) sums the coupling's impulse over about that long before comparing it with `break_impulse_ns` |
| `towed` | `Some((kingpin))`: the model anchor that locks into a hitch (FATE-109) |
| `walking_beams` | `[(front, rear, share)]`: tandem corners on one beam (FATE-109) |
| `weapon_mounts` | `[(anchor, size: Light \| Medium \| Heavy, label, pos)]`: the weapon mounts, labelled for the HUD (FATE-109) |

### The primitive pickup (`test.assembly`)

--8<-- "reference/generated/vehicle-pickup_4x4.md"

### The art pickup (`smoke.pickup_art`)

--8<-- "reference/generated/vehicle-pickup_4x4_art.md"

## Breaking off: `detach`

`detach(world, &mut assembly, part)` does three things:

1. It removes the part's body, and with it the joint to its parent.
2. It creates a debris body with the same pose and velocity, the part's mass
   and inertia, and debris collision groups. Hidden parts get their
   primitive shape.
3. It does the same for every part mounted on the detached part.

In the game, `fate_game::vehicle::detach_broken_parts` calls it for every
`JointBroken` event and repoints the part's entity at the debris body.
