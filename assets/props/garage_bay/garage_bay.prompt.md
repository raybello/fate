# garage_bay (FATE-98)

Generated with the owner's GenCraft (MiniMax H3) → TRELLIS.2 → Blender pipeline (asset-3d skill), 2026-12-27.

Two models, assembled into one glb by `tools/blender/assemble_garage_bay.py`:

## Bay

- GenCraft asset `139b43797f2843ef`, seed 9801, 1:1, 1 MP, prompt:
  "Game prop concept: a small post-apocalyptic one-car vehicle workshop bay, a box-shaped shed built from rusted corrugated steel sheets on a scaffold-pipe frame, completely open front with an empty door opening and a shutter housing box above it, flat sloped roof, salvaged lamp, a thin faint cyan alien light strip along the roofline, stylized, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- TRELLIS.2: `--resolution 1024 --faces 200000 --seed 98` (raw 46.2 MB, not committed).
- Optimised: 9,000 triangles, 512 px base colour (PNG), height 3.4 m.

## Door

- GenCraft asset `41cc5e4b295845ef`, seed 9802, prompt:
  "Game prop concept: a single flat rusted steel roll-up shutter door panel for a garage, horizontal ribbed slats, a handle bar at the bottom, worn paint and rust streaks, standing upright on its own, stylized, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- TRELLIS.2: same settings (raw 32.9 MB, not committed).
- Optimised: 1,500 triangles, 512 px, then scaled to fill the bay's 3.56 × 2.50 m opening.

## Moving parts

| Part | Node | Pivot (glTF, m) | Axis | Limits |
| --- | --- | --- | --- | --- |
| Door | `door` | (0, 2.50, -1.56): the hinge at the top of the opening (`ANCHOR_door`) | local X (the bay's width); the bottom swings into the bay | 0° (shut, upright) to 90° (open, flat under the roof) |

Collision: `COL_bay_left`, `COL_bay_right`, `COL_bay_back`, `COL_bay_roof` on `bay`; `COL_door` on `door`.
