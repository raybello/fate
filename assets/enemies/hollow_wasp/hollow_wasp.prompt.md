# Hollow Wasp (`hollow_wasp`)

Made for FATE-50 part 2 (the Hollow drones) through the owner's GenCraft → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-27.

## Concept (GenCraft, MiniMax H3)

- Prompt: "Game enemy concept: a corrupted flying wasp drone, small armoured central core pod with a sickly green-black glowing eye and a short beam emitter under its nose, four thin straight arms in an X shape, each arm ending in a separate round ducted rotor ring with visible propeller blades inside, clear gaps between the rotors and the body, rusted salvaged metal plates and cables, stylized alien tech, full body, three-quarter view from slightly above, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 50; 1:1, 1 MP.
- GenCraft asset id `19d03ae176d3461f` (job `00e407cc-78cd-459a-b2db-d7d8fb46c998`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on (142 s, 46.9 MB raw;
the raw output is not committed).

## Optimised (Blender, `optimize_glb.py`)

`--tris 12000 --tex 1024 --height 0.6`: one joined mesh, 1024 px JPEG q85 textures.

## Split into moving parts (`tools/blender/split_hollow.py wasp`)

The concept faces the rotors at the camera, so the model is turned −90° about x: the rotor axes
point up and the eye looks down, where the beam fires. Scaled to 1.3 m rotor to rotor, the origin
at the core's centre (the drone's sim position).

| Node | Parent | Pivot (glTF, m) | Axis | Limits | Triangles |
| --- | --- | --- | --- | --- | --- |
| `core` | – | (0, 0, 0) | – | fixed | 3,664 |
| `arm_fl` | `core` | (−0.169, 0.037, −0.166) | along the arm (−0.713, 0, −0.701) | ±25° bank | 1,985 |
| `arm_fr` | `core` | (0.170, 0.036, −0.165) | (0.718, 0, −0.697) | ±25° bank | 1,914 |
| `arm_rl` | `core` | (−0.174, 0.038, 0.160) | (−0.737, 0, 0.676) | ±25° bank | 1,944 |
| `arm_rr` | `core` | (0.176, 0.039, 0.157) | (0.746, 0, 0.666) | ±25° bank | 1,914 |
| `rotor_fl` | `arm_fl` | (−0.516, 0.037, −0.507) | up (0, 1, 0) | continuous, 2,400 rpm | 154 |
| `rotor_fr` | `arm_fr` | (0.526, 0.036, −0.510) | up | continuous | 87 |
| `rotor_rl` | `arm_rl` | (−0.527, 0.038, 0.484) | up | continuous | 198 |
| `rotor_rr` | `arm_rr` | (0.537, 0.039, 0.479) | up | continuous | 139 |

`COL_core` is a 60-vertex hull of the core. Anchors: `ANCHOR_arm_*` at the arm roots and
`ANCHOR_beam` under the eye. The model faces −z.
