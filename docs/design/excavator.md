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
    - **The tread does not scroll yet.** The tracks are split nodes (`track_l`, `track_r`) and the
      sim records each track's speed, but the renderer's materials have no UV offset to scroll the
      tread texture. That is a follow-up for the render worker.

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
