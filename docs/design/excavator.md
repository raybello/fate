# The excavator and channels

FATE-52, spec 07a §13: the first stage of Mission 2, "Running Water", is to possess the derelict
excavator and dig a 60 m channel. The excavator is a machine the alien possesses
(`crates/game/src/excavator.rs`, tuned in `data/excavator.ron`), and a channel is a spline a
mission lists, with a `DigChannel` objective (`crates/game/src/channel.rs`). Mission 2 itself wires
them up in a later PR; `test.excavator` and `test.excavator.swing` exercise them now.

!!! info "Differences from Plane (FATE-52)"
    - **The excavator is a possessable machine, not a mission prefab.** Like the forklift, it is
      kinematic: its tracks follow the ground, and its arm parts are posed from joint angles. The
      sim has no tracked or skid-steer drivetrain, and a kinematic rig is exact and deterministic.
      Its five parts are each a node of one glb (`assets/props/excavator`).
    - **"70 % voxel removal" is measured on the channel's centre line.** The channel is sampled
      every metre, and a sample counts once the ground there is 1 m below its untouched height.
      `DigChannel` completes when 70 % of the samples count (both numbers are data). That is the
      same test a player sees (a ditch along the line), and unloaded terrain never counts.
    - **The rig never pushes a vehicle.** A kinematic body pushes with unlimited force, so every
      part is swept along its motion each tick and the rig stalls instead of moving into a vehicle,
      cargo or debris (the hydraulic stall).
    - **The treads run** (FATE-135, [Treads](#treads-fate-135)): each is a belt of grooves moving
      around its loop at its track's speed.

## The rig

```mermaid
flowchart TB
  base["excavator: the undercarriage (drives, follows the ground)"]
  tl["track_l"]
  tr["track_r"]
  house["house: slews about +Y on the ring"]
  boom["boom: luffs about +X at the boom foot"]
  stick["stick: about +X at the boom tip"]
  bucket["bucket: about +X at the stick tip; the teeth dig"]
  base --> tl
  base --> tr
  base --> house --> boom --> stick --> bucket
```

--8<-- "reference/generated/excavator-rig.md"

![The joints in turn: slew, boom, a dig stroke (Blender, from the glb's nodes)](../assets/img/fate-52/excavator-joints.gif)

The model is five GenCraft + TRELLIS.2 models (undercarriage, house, boom, stick and bucket),
assembled by `tools/blender/assemble_excavator.py`. The boom and stick are fitted by their principal
axes, with the wider end at the pivot, and scaled so their pivots are exactly the data's lengths
apart. The script measures `ring_height_m`, the track gauge and length, and each part's collision
box, which go in `data/excavator.ron`; a test checks the glb's pivots, teeth and `COL_*` boxes
against the data.

## Treads (FATE-135)

Each track is a closed belt that runs with its track's speed: forward and back together when the
excavator drives, opposite ways when it turns on the spot. The belt's track shoes are drawn by the lit
shader's tread path (`Frame::draw_tread`, [render.md](../architecture/render.md#treads-fate-135)), and its
texture slides with them.

| Before (the glb as FATE-52 made it) | After |
| --- | --- |
| ![The old tracks: slivers of the undercarriage mesh around the rollers](../assets/img/fate-135/tread-before.jpg) | ![The repaired tracks: a closed steel belt with moving grooves](../assets/img/fate-135/tread-after.jpg) |

![The excavator drives forward, turns on the spot both ways and backs up; the treads run with the tracks](../assets/img/fate-135/excavator-treads.gif)

![Close on the left tread while it drives and turns; the road wheels, idler, sprocket and top rollers turn with the shoes](../assets/img/fate-135/tread-close.gif)

| Through the loop, before the track frame | With the track frame and its running gear |
| --- | --- |
| ![The loop was hollow: the sand and the frame blocks showed through, and slivers at the top](../assets/img/fate-135/tread-frame-before.jpg) | ![A track frame, six road wheels, an idler, a toothed sprocket and two top rollers inside the loop](../assets/img/fate-135/tread-frame-after.jpg) |

*`fate-client-native --tread-capture <dir>` on `test.excavator.drive`, Metal.*

**The belts.** The tracks were split from the undercarriage by distance from the centre line, which
left `track_l` and `track_r` shells of slivers, and the slivers that stayed in the undercarriage
mesh were what Mission 2 showed. `tools/blender/repair_treads.py` repairs the glb offline:

- it deletes the undercarriage's faces inside each track's loop outline or within 15 cm outside
  it, across the track's width (the old tread's slivers, and the generated model's own rollers and
  frame blocks there, which the running gear below replaces), and the thin flaps sticking out of
  the frame blocks' edges (1,302 of 2,311 triangles in all; the slew ring and the centre frame
  stay);
- it replaces each track node's mesh with a closed stadium band fitted to the node's bounds,
  6 cm thick and as wide as the mean of the two (0.89 m), with a plain worn-steel texture;
- it gives the band UVs whose `u` runs along the loop over its perimeter, the shader's loop
  coordinate below.

The nodes, pivots, `ANCHOR_` empties and `COL_` boxes are unchanged.

**The running gear.** The same script fills each loop, sized from it: the end radius \(r\), the half
run \(L\) and the belt's inner radius \(r_i = r - 0.06\) m.

- A **track frame**: a side plate with chamfered lower corners, half the belt's width, running
  from the sprocket to the idler between the road wheels and the top rollers, with a bracket
  either side of each roller. It does not move, so it is joined into the undercarriage mesh.
- Six **road wheels** (\(0.37\,r_i\)) along the bottom run, an **idler** at the front and a toothed
  drive **sprocket** at the rear (both about \(r_i\); the sprocket's tips reach 3 cm into the
  belt, one tooth per 0.2 m shoe pitch around them), and two **top rollers** (\(0.19\,r_i\)).
  Each rim touches the belt's inner face.

Each wheel is its own node, a child of `excavator`, with its origin on its axle:

```mermaid
graph TD
  X["excavator<br/>(undercarriage + track frames)"] --> TL["track_l (belt)"]
  X --> TR["track_r (belt)"]
  X --> WL["wheel_track_l_0 … 5"]
  X --> IL["idler_l"]
  X --> SL["sprocket_l"]
  X --> RL["roller_l_0, 1"]
  X --> WR["wheel_track_r_0 … 5, idler_r, sprocket_r, roller_r_0, 1"]
  X --> H["house → boom → stick → bucket"]
```

| Moving part | Pivot (Blender, m) | Axis | Limits | Radius |
| --- | --- | --- | --- | --- |
| `wheel_track_l_0` … `_5` | (−1.354, −1.174 … 1.151, 0.212) | x (the axle) | none, turns with `track_l` | 0.140 m |
| `idler_l` | (−1.354, 1.636, 0.445) | x | none | 0.373 m |
| `sprocket_l` | (−1.354, −1.659, 0.445) | x | none | 0.408 m (tips) |
| `roller_l_0`, `_1` | (−1.354, −0.588 and 0.565, 0.746) | x | none | 0.072 m |
| `wheel_track_r_0` … `_5` | (1.436, −1.170 … 1.170, 0.206) | x | none, turns with `track_r` | 0.141 m |
| `idler_r`, `sprocket_r`, `roller_r_0`, `_1` | x = 1.436, as on the left | x | none | 0.376, 0.411, 0.072 m |

The client turns each about its x axis by the distance its track has run, \(d\), over its largest
radius about that axis, read from the mesh:

$$
\varphi = -\frac{d}{\rho}
$$

The sign is negative because forward is −z in the glb's space: a wheel rolling forward turns its
top toward −z. The data lists the nodes per tread (`treads.wheels` in `data/excavator.ron`). This
is drawing only, so the sim and the goldens are unchanged.

!!! example "Worked example: driving at `drive_mps`"
    At 1.6 m/s a road wheel (\(\rho = 0.140\) m) turns at \(1.6 / 0.140 = 11.4\) rad/s, 1.8 turns a
    second. The sprocket (\(\rho = 0.408\) m) turns at 3.9 rad/s, 0.62 turns a second: its 13
    teeth pass 8.1 a second, against the 8.0 shoes a second passing under the frame. Turning on the
    spot at ±0.63 m/s, the left and right wheels turn at ±4.5 rad/s, opposite ways.

| Part (left) | \(\rho\), m | rad/s at 1.6 m/s | Turns a second |
| --- | --- | --- | --- |
| Road wheel | 0.140 | 11.4 | 1.82 |
| Top roller | 0.072 | 22.2 | 3.54 |
| Idler | 0.373 | 4.3 | 0.68 |
| Sprocket | 0.408 | 3.9 | 0.62 |

**The loop.** In the tread mesh's own space, with forward along −axis, the loop is a stadium in the
plane of the axis and +Y: end radius \(r\) is half the mesh's height, and the straight runs have
half-length \(L\), half the mesh's length less \(r\). The renderer takes both from the mesh's bounds,
so a new tracked machine needs only its tread node names in data. A point's place along the loop
\(s\) runs forward along the bottom first:

$$
s = \begin{cases}
L - a & \text{bottom run } (|a| \le L,\ y < 0) \\
2L + r\,(\theta + \tfrac{\pi}{2}) & \text{front arc, } \theta = \operatorname{atan2}(y,\ -L - a) \\
3L + \pi r + a & \text{top run } (|a| \le L,\ y \ge 0) \\
4L + \pi r + r\,(\theta + \tfrac{\pi}{2}) & \text{rear arc, } \theta = \operatorname{atan2}(-y,\ a - L)
\end{cases}
\qquad P = 4L + 2\pi r
$$

Each pitch \(p'\) is one track shoe: a dark joint gap at its ends, a light grouser ridge across its
middle and the ridge's shadow behind it, at phase \(\operatorname{fract}((s + d)/p')\), with \(d\) the distance the track has run and
\(p' = P / \operatorname{round}(P/p)\) the data's pitch rounded so a whole number fits around the
loop. The texture is sampled at \(u + d/P\). As \(d\) grows, both move to lower \(s\): rearward
along the bottom, which stays still against the ground, and forward along the top.

!!! example "Worked example: the left track"
    The repaired `track_l` is 4.17 m long and 0.876 m high, so \(r = 0.438\) m,
    \(L = 2.085 - 0.438 = 1.647\) m and \(P = 4 \times 1.647 + 2\pi \times 0.438 = 9.34\) m. The data's pitch of
    0.2 m rounds to \(p' = 9.34 / 47 = 0.199\) m. Driving at `drive_mps` (1.6 m/s), 8.0 shoes a
    second pass under the frame and the texture slides 0.17 of its width a second. Turning on the
    spot at `turn_rad_s` (0.45 rad/s), the tracks run at \(\pm 0.45 \times 2.79 / 2 = \pm 0.63\) m/s, opposite ways.

--8<-- "reference/generated/excavator-treads.md"

??? warning "Differences from Plane (FATE-135)"
    - **A procedural belt, not a plain UV offset.** Plane asked for a UV offset in the materials.
      The excavator's generated meshes have atlas UVs, scattered charts with no strip along a
      tread, so an offset alone would smear the texture. The belt's own UVs now run along the loop
      and slide by \(d/P\), and the grooves are drawn from the loop coordinate.
    - **The asset was repaired offline.** The broken tread is fixed in the glb by a script, not
      replaced at load, so the game ships no runtime mesh code and no slivers.
    - **Treads have their own pipeline and instance stream.** Only tread draws carry the extra
      three vec4s. Every other lit instance is as it was.
    - **A track frame and running gear were added.** Plane asked only for the tread's motion. Each
      loop was hollow, so the repair script also builds a track frame and turning wheels (above).
      Like the belts, they are scripted geometry in the generated model's glb, not a new
      generation.

## Controls

| Input | Does |
| --- | --- |
| Drive (throttle, steer) | The tracks: forward and back along the heading, turning on the spot |
| 1 / 2 | Raise and lower the boom |
| 3 / 4 | Slew the house left and right |
| Interact (hold) | A dig stroke: the stick pulls in and the bucket curls; letting go returns them |

--8<-- "reference/generated/excavator-tuning.md"

## Digging

While the stroke advances with the teeth in the ground, the teeth remove a sphere of terrain every
`dig_every_ticks` ticks. A stroke at angle $\beta$ of the boom and stroke $s \in [0, 1]$ puts the
teeth at

$$
\mathbf{t} = \mathbf{p}_\text{foot} + R_x(\beta)\,\Big(-L_b\,\hat{z} + R_x(\sigma(s))\big(-L_s\,\hat{z} + R_x(\kappa(s))\,(-L_k\,\hat{z})\big)\Big),
$$

where $L_b$, $L_s$ and $L_k$ are the boom, stick and bucket lengths, and the stick and bucket angles
$\sigma(s)$ and $\kappa(s)$ run linearly from `stick_deg.0` to `stick_deg.1` and from
`bucket_deg.0` to `bucket_deg.1` as $s$ goes from 0 to 1. A sphere of radius $r$ at the teeth digs
$d$ deep where the teeth are $d - r$ below the ground.

--8<-- "reference/generated/excavator-stroke.md"

Worked example: at a boom angle of 8° the stroke starts with the teeth 9.0 m ahead and 0.22 m
below the ground, and pulls them in to their lowest, 0.99 m below the ground 7.0 m ahead, before
they rise out at 5.1 m. With $r = 0.48$ m, a sample is dug 1 m deep wherever the teeth pass
$1 - 0.48 = 0.52$ m below the ground: from 8.5 m to 5.6 m ahead. The teeth dig a sphere every
`dig_every_ticks` ticks rather than continuously, and the ditch's ends slope, so a stroke leaves
somewhat less than those 2.9 m at full depth. The autopilot in `test.excavator` drives 1.6 m
between strokes, so the pits join into one ditch (at 2 m they left gaps).

The dig sphere stays under 0.5 m³ ($\tfrac43\pi\,0.48^3 = 0.46$ m³), the size above which a Remove
throws soil clumps, so digging does not fill the scene with debris.

## The hydraulic stall

Each tick, before it moves, every part's box is swept from where it is to where the input would put
it, against vehicles, cargo and debris (terrain and the rig itself are left out). If any part would
hit one, nothing moves that tick; a part already touching may move away. In
`test.excavator.swing` the pickup is parked broadside 6.5 m to the right and the arm slews into it:

| Run | The arm | The pickup's peak speed |
| --- | --- | --- |
| With the stall | stops at the pickup (slew −1.20 rad) and holds for 664 ticks | 0.037 m/s (settling at the start) |
| Without (for comparison) | sweeps through, 7.8 rad of slew | 3.6 m/s, shoved across the ground |

## Channels

A mission lists its channels (`channels:` in `data/missions/*.ron`), each a spline of points
placed off an anchor like the areas, with `depth_m`, `width_m` and `done_frac`. `DigChannel(id)`
completes once the channel's progress reaches `done_frac`; the HUD shows the percentage and points
the waypoint at the first sample not yet dug. With $N$ samples, one every metre, and $n$ of them
dug,

$$
P = \frac{n}{N}, \qquad \text{done when } P \ge f_\text{done}.
$$

Worked example: a 60 m channel has $N = 61$ samples (both ends included). At $f_\text{done} = 0.7$,
$P = 43/61 = 0.705$ completes it and $42/61 = 0.689$ does not.

![The autopilot's dig cycle: lower the boom, stroke, raise, advance (native, test.excavator)](../assets/img/fate-52/excavator-dig.gif)

| Mid-stroke | The channel at 70 % (tick 9,452) |
| --- | --- |
| ![The excavator mid-stroke](../assets/img/fate-52/excavator-1.jpg) | ![The channel from above](../assets/img/fate-52/excavator-channel.jpg) |

## Code and tests

| Piece | Where |
| --- | --- |
| The rig, control, stall and digging | `excavator::{ExcavatorRules, Excavator, spawn_in, excavator_control}` |
| Channels and `DigChannel` | `channel::{ChannelDef, Channel}`; `mission::resolve_channels` |
| Scenes | `test.excavator` (autopilot, golden `tests/golden/test_excavator`), `test.excavator.swing` |
| Tests | `tests/excavator.rs`: the channel to 70 % within three minutes; the stall against the parked pickup; the model matches the rig data. `channel::tests`, `excavator::tests` |
