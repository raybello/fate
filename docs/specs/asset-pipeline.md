# Asset pipeline: part-level pickup

FATE-95, Plane spec 06b §13. This page describes how the pickup in
`assets/vehicles/pickup/` is made from the vehicle pack, what is in the file,
and the checks it has to pass. The other 16 pack meshes are split by
FATE-108's config-driven script: see [Vehicle assets](vehicle-assets.md).
To process another vehicle, see the
[Assets and Blender guide](../guides/assets-and-blender.md).

??? warning "Differences from Plane (spec 06b §13 and FATE-95)"
    - **The manifest is `assets/vehicles/pickup/pickup.ron`**, written by the
      Blender script next to the glb. It lists every node, origin, wheel size,
      hull and anchor. `asset-check` validates the glb against it. Plane had
      `asset-check` read `data/vehicles/pickup_4x4.ron`. That file and the part
      RON files belong to FATE-22, which adds the schema. FATE-22 points them
      at the manifest's node names and extends `asset-check` to follow the
      vehicle definition.
    - **`smoke.pickup_art` moves to FATE-22**, which builds the assembler. It is
      the scenario that assembles this pickup and drives it 200 m.
    - **Wheels have no `COL_*` hull.** The sim gives wheels a cylinder with the
      radius and width from the manifest, which rolls better than a 64-vertex
      hull. That leaves the hull budget (12 in FATE-95, 16 since FATE-108)
      for the body, bed and panels.
    - **Hubs are generated.** The pack has no knuckles or brake discs, so the
      script adds a 16-sided disc (`hub_*`) just inboard of each wheel.
    - **Extra anchors.** As well as Plane's list, the file has these anchors
      for the FATE-22 assembler and FATE-23 suspension:
      - `ANCHOR_spring_*`: the spring's top mount on the frame;
      - `ANCHOR_hub_*`: the arm's hub end, where the hub mounts and the spring's
        lower end attaches;
      - `ANCHOR_steer_fl/fr`: the steering axis;
      - `ANCHOR_battery` and `ANCHOR_chip`: mounts for the internals. The
        battery sits on the centre line, because an off-centre battery yawed
        the truck in FATE-23's straight test;
      - `ANCHOR_hood`, `ANCHOR_roof`, `ANCHOR_door_l/r` and
        `ANCHOR_fender_fl/fr`: the panel mounts, at each panel's origin.
    - **The utility bed is one `bed` part.** It has four hulls: floor, left
      box, right box and tailgate. The bumpers stay on `frame` and `bed`: in the
      source mesh they are joined to those parts.

## Overview

```mermaid
flowchart LR
  src["assets/source/<br/>source_engine_vehicles.glb<br/>17 meshes, Z-up, pack units"]
  inv["tools/blender/inventory.py<br/>previews + inventory.md"]
  split["tools/blender/split_pickup.py<br/>+ pickup.json (regions)"]
  glb["assets/vehicles/pickup/<br/>pickup.glb"]
  ron["assets/vehicles/pickup/<br/>pickup.ron (manifest)"]
  prev["tools/blender/preview_pickup.py<br/>docs/assets/img/fate-95/"]
  check["fate-tools asset-check<br/>(CI lint job + unit tests)"]
  gen["fate-tools docs-gen<br/>tables on this page"]
  sim["fate-sim loader (FATE-22)"]
  src --> inv
  src --> split --> glb & ron
  glb --> prev
  glb & ron --> check
  ron --> gen
  glb & ron --> sim
```

## 1. Inventory

`inventory.py` renders each mesh in the pack at 1024 px into
`assets/source/previews/NN.png` and writes `assets/source/inventory.md`
(dimensions, triangles, textures, a guessed class and a class checked by eye).
Mesh 09 (`Object_10`) is the only pickup: a single-cab truck with a utility
bed.

![The 17 meshes in the pack, 01 to 17 left to right, top to bottom](../assets/img/fate-95/inventory.png)

## 2. Vehicle space and scale

The pack has no real-world scale. The script scales the pickup uniformly so
it is 5.3 m long:

$$
s = \frac{L_\text{target}}{L_\text{source}}, \qquad
r_\text{wheel} = s \cdot r_\text{source}
$$

**Worked example.** The pickup is 2.50 pack units long, so
$s = 5.3 / 2.50 = 2.12$. Its wheels measure 0.1765 units in radius, so
$r = 2.12 \times 0.1765 = 0.374\ \text{m}$. That is close to the 0.40 m Plane
proposes; the tyre data can change it.

The origin is on the ground, midway between the axles and the wheel tracks.
Blender works Z-up. The glTF exporter turns Blender's $(x, y, z)$ into glTF's
$(x, z, -y)$, so a vehicle that faces $+y$ in Blender faces $-z$ in the game:

$$
\begin{pmatrix} x \\ y \\ z \end{pmatrix}_\text{glTF} =
\begin{pmatrix} 1 & 0 & 0 \\ 0 & 0 & 1 \\ 0 & -1 & 0 \end{pmatrix}
\begin{pmatrix} x \\ y \\ z \end{pmatrix}_\text{Blender}
$$

So the front-left wheel at Blender $(-0.878, 1.541, 0.374)$ is at glTF
$(-0.878, 0.374, -1.541)$: left ($-x$), up ($+y$) and forward ($-z$).

## 3. Splitting

The source mesh is a polygon soup of 392 loose pieces, so the script never
cuts geometry. It assigns whole pieces:

1. **Wheels.** A piece belongs to a wheel if all of its vertices lie inside
   a cylinder around that wheel's guessed position (`wheel_search` in
   `pickup.json`). Each wheel's centre comes from the bounds of its pieces.
   Then each axle is made symmetric, because the pack's left and right wheels
   differ by a few centimetres.
2. **Panels.** Every other piece is labelled from its area-weighted centroid
   and mean normal. A panel piece must lie wholly inside its region (the
   regions are listed in `pickup.json`). On the pickup's left side, one skin
   runs from the bed to the nose. Pieces longer than `split_large_piece_m`
   like that one are labelled face by face instead.
3. **Hubs.** Each hub is generated as a disc 0.55 × the wheel radius, 6 cm
   thick, just inboard of the wheel.

| Rule (first match wins) | Part |
| --- | --- |
| \|x\| > 1.15 m (mirrors) | `frame` |
| behind the cab (y < −0.42 m) | `bed` |
| in front of the windscreen, side-facing, \|x\| > 0.78 m | `panel_fender_fl` / `fr` |
| in front of the windscreen, facing up | `panel_hood` |
| over the cab, facing up, z > 1.55 m | `panel_roof` (includes the windscreen) |
| in the door box, side-facing, \|x\| > 0.85 m | `panel_door_l` / `r` |
| anything else | `frame` (chassis and cab shell) |

![Parts in flat colours](../assets/img/fate-95/parts.png)

![Exploded view: wheels, hubs, doors, hood, roof, fenders and bed pushed apart](../assets/img/fate-95/exploded.png)

## 4. Collision hulls and anchors

Each hull is Blender's convex hull of a part's vertices (or a region of
them). If it has more than 64 vertices, the script decimates it and takes
the hull again, until it fits. A flat panel is first thickened to 4 cm so
that its hull has volume. Hulls are children of their part node, so they
move with it. Anchors are empties whose **local X is the hinge axis**:

- wheels, suspension arms, springs and fixed mounts use the vehicle's $+x$;
- the steering axes and the two weapon mounts point local X up (yaw).

![Hulls coloured by part, anchors as axes (X red, Y green, Z blue)](../assets/img/fate-95/hulls.png)

--8<-- "reference/generated/pickup-asset-hulls-chart.md"

## 5. What is in the file

Generated by `fate-tools docs-gen` from `assets/vehicles/pickup/pickup.ron`:

--8<-- "reference/generated/pickup-asset-parts.md"

--8<-- "reference/generated/pickup-asset-anchors.md"

## 6. Checks and budgets

`fate-tools asset-check assets/vehicles/pickup/pickup.glb assets/vehicles/pickup/pickup.ron`
runs in the CI lint job, and as a unit test that also feeds it broken copies.
It fails when:

- a node named in the manifest is missing, or its origin differs by more than 1 mm;
- a wheel node is not centred on its hub;
- a `COL_*` node is not in the manifest, is not a child of its part, or has
  too many unique vertices (vertices split on normals or UVs count once);
- an `ANCHOR_*` frame is not orthonormal and right-handed, or its local X is
  not the manifest's hinge axis;
- the triangles, texture sizes, file size or hull count are over budget.

--8<-- "reference/generated/asset-budgets.md"

| Measured (pickup) | Value | Budget |
| --- | --- | --- |
| Triangles | 3,219 | 30,000 |
| Hulls | 12 | 16 |
| Largest hull | 59 vertices | 64 |
| Largest texture | 512 px | 2,048 px |
| glb size | 0.40 MB | 8 MB |

## 7. Reproducibility

Re-running the scripts with Blender 5.3.1 gives byte-identical `pickup.glb`,
`pickup.ron`, previews and `inventory.md`. Positions are rounded to 0.1 mm.
Workbench renders have no sampling noise, and the PNGs carry no date stamps.
A different Blender version may change the exporter's byte layout. In that
case, `asset-check` and the docs tables, not the hashes, show whether
anything that matters changed.
