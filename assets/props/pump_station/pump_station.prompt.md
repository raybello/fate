# Pump station (`pump_station`)

Made for FATE-52 (Mission 2, "Running Water") through the owner's GenCraft → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-27. It is three models, one per moving part, assembled
into one glb by `tools/blender/assemble_pump_station.py`.

## Concepts (GenCraft, MiniMax H3)

Every prompt ends with: "stylized game asset, rusted weathered green and yellow industrial
machinery with faint cyan alien resonance glow accents, full object, three-quarter view, centered,
entire object in frame, plain flat light grey background, soft even studio lighting, no shadows,
clean 3D render, no text". All are seed 52, 1:1, 1 MP, with prompt enhancement off.

| Part | Prompt (before the common ending) | GenCraft asset id |
| --- | --- | --- |
| Housing | "Game prop concept: an old water pump station housing only, a squat cast iron centrifugal pump body on a concrete plinth with inlet and outlet pipe flanges and a small control box, a short bare axle stub sticking out of the front for a valve handwheel and an empty slot on the side for a lever, no handwheel, no lever" | `d3505971fc3f4bae` |
| Handwheel | "Game prop concept: a single large cast iron valve handwheel only, a round spoked wheel with a central hub, seen at a three-quarter angle" | `2d5d8d09d21148ba` |
| Lever | "Game prop concept: a single heavy industrial throw lever only, a straight steel handle with a rubber grip at the top and a round pivot boss at the bottom" | `79303c4a2c834241` |

## Models (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000 --seed 52`, background removal on.

## Optimised and assembled (Blender 5.3)

`optimize_glb.py` takes the housing to 9,000 triangles at 1024 px, the handwheel to 2,500 at 512 px,
and the lever to 1,500 at 512 px, with JPEG textures. `assemble_pump_station.py` then:

- turns the housing so its axle stub faces forward, and scales it to 1.1 m tall;
- puts the handwheel (0.62 m across) on the stub's tip, turning about the axle;
- puts the lever (0.75 m) beside the housing's right side, pivoting about +X at its boss;
- adds `ANCHOR_wheel`, `ANCHOR_lever` and one `COL_*` hull per part.

The result is 13,000 triangles and 1.3 MB. The pivots, axes and limits are in
`data/pump_station.ron` and `docs/design/pumps.md`.
