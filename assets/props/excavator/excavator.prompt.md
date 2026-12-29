# Crawler excavator (`excavator`)

Made for FATE-52 (Mission 2, "Running Water") through the owner's GenCraft → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-27. It is five models, one per moving part, assembled
into one rig by `tools/blender/assemble_excavator.py`.

## Concepts (GenCraft, MiniMax H3)

Every prompt ends with: "stylized game asset, rusted weathered yellow construction machinery with
faint cyan alien resonance glow accents, full object, three-quarter view, centered, entire object
in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render,
no text". All are 1:1, 1 MP, with prompt enhancement off.

| Part | Prompt (before the common ending) | Seed | GenCraft asset id |
| --- | --- | --- | --- |
| Undercarriage | "Game prop concept: the tracked undercarriage of a crawler excavator only, two long steel crawler tracks with track rollers and sprockets joined by a low central frame with a round slewing ring on top, no cab, no arm" | 52 | `6466d89d54db4dd1` |
| House | "Game prop concept: the upper rotating house of a crawler excavator only, seen from a high three-quarter front-left angle so its wide front and left side both show, the house is almost as wide as it is long and boxy, operator cab on the front left corner, engine housing and heavy counterweight across the back, flat underside, no tracks, no arm, no boom" (this prompt has no "three-quarter view" in its ending) | 53 | `efe12cc8c4f04d09` |
| Boom | "Game prop concept: a single excavator boom arm only, one long curved box-section steel beam with a hydraulic cylinder along its top, pivot lugs at both ends, lying on its side" | 52 | `4fb81e66f87243b1` |
| Stick | "Game prop concept: a single excavator dipper stick only, one straight box-section steel beam with pivot lugs at both ends and a hydraulic cylinder, lying on its side" | 52 | `be68e7df75f346bb` |
| Bucket | "Game prop concept: a single excavator digging bucket only, a steel bucket with five worn teeth along the lip and pivot lugs on top" | 52 | `758e06a267394e24` |

A first house (seed 52, asset `d7766ae88d8e4f96`) came out nearly side-on, and TRELLIS made it a
third as wide as it is long, so it was replaced by the prompt above.

## Models (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on, with the same
seed as each concept.

## Optimised (Blender 5.3, `optimize_glb.py`)

| Part | Triangles | Textures |
| --- | --- | --- |
| Undercarriage | 8,000 | 1024 px |
| House | 9,000 | 1024 px |
| Boom | 4,000 | 512 px |
| Stick | 3,000 | 512 px |
| Bucket | 3,000 | 512 px |

JPEG q85 textures; 27,000 triangles and 2.9 MB in all.

## Assembled (`tools/blender/assemble_excavator.py`)

The undercarriage is scaled to 4.2 m long and split into the frame and the two tracks. The house
is scaled to 3.2 m long and widened 1.5 times. The boom and the stick are fitted by their principal
axes and scaled so their pivots are 5.2 m and 2.7 m apart, and the bucket so its teeth are 1.25 m
from its pivot. Each part has its pivot at its node origin, an `ANCHOR_*` empty at each joint and one
`COL_*` box. The pivots, axes and limits are in `docs/design/excavator.md`. The glb is posed at rest
(boom at 20°, stroke open).

## Scripted repair (FATE-135)

The split tracks were slivers, not belts. `tools/blender/repair_treads.py` rebuilt `track_l` and `track_r` as closed stadium belts fitted to their bounds:

- 6 cm thick and 0.89 m wide;
- UVs along the loop;
- a generated worn-steel texture.

It also deleted the slivers, shards and edge flaps left in the undercarriage mesh, and, in the follow-up, everything else of the undercarriage inside each loop (1,302 of 2,311 triangles in all). The follow-up also built the running gear inside each loop, sized from it:

- a track frame (a side plate and roller brackets, joined into the undercarriage mesh);
- six road wheels, an idler, a 13-tooth drive sprocket and two top rollers, each its own node with its pivot on its axle (`wheel_track_l_0`…`5`, `idler_l`, `sprocket_l`, `roller_l_0`…`1`, and the same on the right);
- a generated wheel-face texture.

The excavator is 24,289 drawn triangles after the repair. No new generation was involved:

    Blender -b --factory-startup --python tools/blender/repair_treads.py -- excavator.glb excavator.glb track_l track_r
