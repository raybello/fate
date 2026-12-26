# Vehicle assets: every pack vehicle in parts

FATE-108. The [asset pipeline](asset-pipeline.md) (FATE-95) split the
pickup. This page covers the other 16 meshes in the pack: how
`tools/blender/split_vehicle.py` turns each into a part-level glb with
wheels, panels, `COL_*` hulls and `ANCHOR_*` joints, and what FATE-109 can
rely on when it builds their physics. Every result is in the
[vehicle gallery](../reference/vehicles.md).

??? warning "Differences from Plane (FATE-108)"
    - **The pickup keeps `split_pickup.py`.** Its glb is byte-identical to
      FATE-95's, so no golden replay changes. The helpers the two scripts
      share (pieces, part meshes, hubs, hulls, anchors) moved to
      `tools/blender/_split.py`. Everything else is config-driven, from
      `tools/blender/vehicles/<id>.toml` as Plane asks.
    - **The semi tractor is 7.85 m, not 6 m.** It uses the trailer's scale
      (1.8615, which makes the trailer 12.0 m), so the fifth wheel and the
      kingpin meet at nearly the same height. At 6 m the tractor's wheels
      would be 0.35 m in radius against the trailer's 0.49 m, and its fifth
      wheel 26 cm too low.
    - **The city bus (#14) borrows its wheels from the bus chassis (#11).**
      The pack's bus body has no wheels at all. The chassis sits in the same
      pack space, so the script copies only the chassis pieces that pass the
      wheel test (`[[extra]] wheels_only = true`). The bus chassis is scaled
      to match (1.9549).
    - **#16 is the locomotive's pair of bogies, not wreck chunks.** The
      locomotive (#15) includes them as `bogie_f` and `bogie_r` parts
      (role `Body`), with `ANCHOR_bogie_f` and `ANCHOR_bogie_r`. #16 is also
      exported on its own as `loco_bogies`, a prop of four `chunk_*` parts
      (two bogies, two buffer beams) in the locomotive's space.
    - **#7 is a conventional-cab truck** (Plane: "cab-over truck"), so its id
      is `cab_truck`. The pack has no chassis between its axles and leaves
      the rear wheels floating, so a generated box hull `COL_frame_rails`
      carries the rear axle. The box body (#5, `box_body`) shares its scale
      and origin, and both have a mount anchor at the same point
      (`ANCHOR_mount_body` on the truck, `ANCHOR_mount` on the box).
    - **Dual rear wheels are one wheel node per side.** The node covers both
      tyres. Its `half_width_m` spans the pair, and the manifest's axle
      entry has `dual: true`.
    - **The hull budget is 16 per vehicle** (`data/asset_budgets.ron`, up
      from FATE-95's 12), as Plane's scope says.
    - **Props have no hubs or suspension anchors.** Their wheels get only
      `ANCHOR_wheel_*`, so FATE-109 can let them spin freely.
    - **Panels are split where the topology allows.** On the sedans, vans and
      cab trucks the body skin is one connected piece, so the script bisects
      it at the door and fender seams (`[[cut]]`) before labelling faces.
      This adds about 5 % triangles. The city bus body is 614 triangles with
      no seams, and the trailer, box body and bus chassis are single shells.
      They keep a frame (plus rear doors on the trailer) and no panels.
    - **The manifest gains `kind` and `axles`, and `bed_floor_y` became
      optional** (the pickup's manifest still parses unchanged).
      `asset-check` now also checks that the joints the kind needs are
      present (see [Anchors](#4-anchors)).
    - **The galleries show two renders per vehicle** (exploded, and hulls
      with anchors) at 640 px, as JPEG, so all 17 add under 1 MB.

## Overview

```mermaid
flowchart LR
  src["assets/source/<br/>source_engine_vehicles.glb"]
  cfg["tools/blender/vehicles/<br/>&lt;id&gt;.toml (16)"]
  split["split_vehicle.py<br/>+ _split.py"]
  glb["assets/vehicles/&lt;id&gt;/<br/>&lt;id&gt;.glb"]
  ron["assets/vehicles/&lt;id&gt;/<br/>&lt;id&gt;.ron manifest"]
  prev["preview_vehicle.py<br/>exploded + hulls"]
  check["fate-tools asset-check --all<br/>(CI lint + unit test)"]
  gen["fate-tools docs-gen<br/>gallery + charts"]
  sim["FATE-109<br/>vehicle physics"]
  src & cfg --> split --> glb & ron
  glb --> prev --> gen
  glb & ron --> check
  ron --> gen
  glb & ron --> sim
```

`tools/blender/split_all.sh` runs the split and the previews for every
config. The config keys are listed in `tools/blender/vehicles/README.md`.

| # | id | Kind | What it is |
| --- | --- | --- | --- |
| 1 | `trailer` | Towed | Box semi trailer, tandem dual axles, kingpin |
| 2 | `panel_van` | Drivable | Panel van |
| 3 | `armoured_van` | Drivable | Armoured cash van, dual rear wheels |
| 4 | `ambulance` | Drivable | Box ambulance, dual rear wheels; the pack poses one rear door open |
| 5 | `box_body` | Prop | Box body with no cab; sits on `cab_truck` |
| 6 | `police_sedan` | Drivable | Police sedan |
| 7 | `cab_truck` | Drivable | Medium truck cab, dual rear wheels, loose in the pack |
| 8 | `box_truck` | Drivable | Box truck, dual rear wheels |
| 9 | `pickup` | Drivable | The FATE-95 pickup (unchanged) |
| 10 | `semi_tractor` | Drivable | Semi tractor, tandem dual drive axles, fifth wheel |
| 11 | `bus_chassis` | Prop | Bus frame with wheels |
| 12 | `sedan` | Drivable | Four-door sedan |
| 13 | `armoured_car` | Drivable | 4x4 armoured car with a turret ring |
| 14 | `city_bus` | Drivable | City bus (wheels from #11) |
| 15 | `locomotive` | Prop | Locomotive on its bogies |
| 16 | `loco_bogies` | Prop | The two bogies and buffer beams, as chunks |
| 17 | `wreck_shell` | Prop | Car wreck pieces, as chunks |

## 1. Scale and vehicle space

Vehicle space is the pickup's: metres, glTF $+y$ up, forward $-z$, right
$+x$, origin on the ground midway between the first and last axle. Props
without wheels use the point on the ground under the centre of their
bounds, unless `origin_pack` puts it somewhere else. Each config scales
uniformly, either to a length or by a factor:

$$
s = \frac{L_\text{target}}{L_\text{source}}, \qquad
L = s \cdot L_\text{source}, \qquad r_\text{wheel} = s \cdot r_\text{source}
$$

**Worked example: the semi pair.** The trailer is 6.447 pack units long. At
$s = 1.8615$ it is $6.447 \times 1.8615 = 12.00\ \text{m}$. The tractor,
4.219 units long, gets the same $s$, so it is
$4.219 \times 1.8615 = 7.85\ \text{m}$. Its tyres measure 0.2465 units, so
$r = 1.8615 \times 0.2465 = 0.459\ \text{m}$, against the trailer's
0.491 m. The fifth wheel's top is at 1.106 m and the trailer's floor
underside at the kingpin is at 1.035 m. Coupled, the trailer's nose rises
by 7.1 cm over the 9.22 m from its axles to the kingpin:

$$
\theta = \arctan\frac{1.106 - 1.035}{9.22} = 0.44^\circ
$$

That is small enough to leave alone. At Plane's 6 m the tractor's scale
would be $6 / 4.219 = 1.422$, and the fifth wheel would sit at
$1.106 \times 1.422 / 1.8615 = 0.845\ \text{m}$, 19 cm below the kingpin.

Pairs that share pack space share a scale: the city bus and bus chassis
(1.9549), the locomotive and its bogies (1.9548), and the cab truck and box
body (1.83). Every wheeled vehicle's length against its wheel radius:

--8<-- "reference/generated/vehicle-scale-chart.md"

## 2. Wheels

A piece belongs to wheel $\langle a, \text{side}\rangle$ when **every**
vertex lies inside a cylinder around axle $a$ (spin axis $x$) and on one
side of the centre line, between `inner` and `outer`:

$$
(y - y_a)^2 + (z - z_a)^2 \le (\tau\, r_a)^2, \qquad
\text{inner}_a \le |x - c_x| \le \text{outer}_a
$$

**Worked example.** The sedan's front axle is at $y_a = 4.21$,
$z_a = 1.67$, $r_a = 0.165$ (pack units), with $\tau = 1.12$, so the
cylinder's radius is $0.1848$ and $(\tau r_a)^2 = 0.0342$. A tyre vertex at
$(-7.77, 4.33, 1.56)$ gives $0.12^2 + 0.11^2 = 0.0265 \le 0.0342$, and
$|{-7.77} + 7.295| = 0.475 \ge 0.25$: it is inside, on the left. A wheel
arch vertex at $(-7.77, 4.36, 1.85)$ gives $0.15^2 + 0.18^2 = 0.0549$, so
the arch stays on the body. Every vertex of a piece must pass, so a fender
that dips into the cylinder is not taken.

Each wheel's centre, radius and half width come from the bounds of its
pieces, and each axle is then made symmetric (the pack's sides differ by a
few centimetres). Wheels are named `wheel_<axle><side>` with axles `f`, `m`
and `r` from front to back: the tractor has `wheel_fl` to `wheel_rr` across
three axles. Like the pickup, wheels have no hull: the sim gives them a
cylinder from `radius_m` and `half_width_m`.

## 3. Parts

The source meshes are polygon soups, so a part is a set of whole pieces, or
whole faces for pieces longer than `split_large_piece_m`. Rules are boxes in
vehicle space with a normal test, and the first match wins:

| Role | Names | Examples |
| --- | --- | --- |
| `Frame` | `frame` | chassis, cab shell, everything unmatched |
| `Panel` | `panel_hood`, `panel_roof`, `panel_trunk`, `panel_door_<l/r>`, `panel_door_<f/r><l/r>`, `panel_door_rear`, `panel_door_back`, `panel_door_side`, `panel_fender_f<l/r>`, `panel_hatch` | doors, hoods, lids, hatches |
| `Body` | `body`, `body_sleeper`, `turret`, `bogie_f`, `bogie_r` | cargo boxes, the sleeper, the turret ring, bogies |
| `Armour` | `armour_front`, `armour_glacis`, `armour_side_<l/r>`, `armour_skirt_<l/r>` | bolt-on plates on the armoured vehicles |
| `Chunk` | `chunk_<n>` | wreck and bogie pieces, numbered front to back |
| `Wheel`, `Hub` | `wheel_*`, `hub_*` | as FATE-95; hubs only on drivable and towed vehicles |

Where one skin covers the whole side, `[[cut]]` planes bisect it at the
seams first, so a door ends at a straight line rather than along the skin's
long triangles:

![Sedan, exploded: hood, roof, trunk, four doors and two fenders](../assets/img/vehicles/sedan/exploded.jpg)

## 4. Anchors

Anchor names and frames are FATE-95's (local X is the hinge axis; steering
and turret mounts point local X up). `asset-check` fails a manifest that
lacks any anchor its kind requires:

| Anchor | Drivable | Towed | Prop |
| --- | --- | --- | --- |
| `ANCHOR_wheel_<k>` | every wheel | every wheel | every wheel |
| `ANCHOR_susp_<k>`, `ANCHOR_spring_<k>`, `ANCHOR_hub_<k>` | every wheel | every wheel | — |
| `ANCHOR_steer_<k>` | steered axles | steered axles | — |
| `ANCHOR_diff_<axle>` | driven axles | — | — |
| `ANCHOR_engine`, `_trans`, `_battery`, `_chip`, `_seat` | yes | — | — |
| `ANCHOR_kingpin` | — | yes | — |
| `ANCHOR_<panel>` (without `panel_`), `ANCHOR_<body/armour/bed>` | every such part | every such part | every such part |

Extra anchors come from `[[mount]]`: `ANCHOR_hitch` (the tractor's fifth
wheel, at $(0, 1.106, 3.1)$ in glTF space), `ANCHOR_kingpin` (the trailer,
$(0, 1.035, -9.22)$), `ANCHOR_mount_turret` (armoured car, yaw) and the
cab truck and box body's shared `ANCHOR_mount_body` / `ANCHOR_mount`. The
`steer` and `drive` flags in each config are the split script's guess: the
front axle steers, and the rear axles drive, except on the sedan (front
drive) and the armoured car (all four). FATE-109 owns
the final layout in `data/vehicles/`.

![Semi tractor: hulls coloured by part, anchors as axes](../assets/img/vehicles/semi_tractor/hulls.jpg)

## 5. Hulls

As in FATE-95, each part's hull is the convex hull of its vertices,
decimated until it has 64 vertices or fewer. Long frames are sliced along
$y$ first (`[hulls.slices]`): two slices by default, three on the tractor,
trailer, bus, bus chassis and locomotive. The tractor's hulls:

$$
n_\text{hulls} = \underbrace{3}_\text{frame} + \underbrace{2}_\text{doors}
+ \underbrace{1}_\text{sleeper} + \underbrace{1}_\text{hood} = 7 \le 16
$$

The [gallery](../reference/vehicles.md) has every vehicle's hull count and
triangle count against the budgets.

## 6. Checks and reproducibility

`fate-tools asset-check --all` checks every manifest under
`assets/vehicles/` in the CI lint job, and the unit test `every_vehicle_passes`
does the same in `cargo test`. On top of FATE-95's checks, it fails when:

- a wheel listed in `wheels` has no part with role `Wheel`, or an axle
  names an unknown wheel;
- a drivable or towed vehicle has fewer than four wheels;
- an anchor from the table above is missing.

Re-running `tools/blender/split_all.sh` with Blender 5.3.1 gives
byte-identical glb, RON and JPEG files. Positions are rounded to 0.1 mm,
pieces and chunks are taken in a stable order, and Workbench renders have no
sampling noise or stamps.
