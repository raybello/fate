# Pipe section (`pipe_section`)

Made for FATE-52 (Mission 2, "Running Water") through the owner's GenCraft → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-27. It is the cargo item `cargo.pipe_section`
(`data/cargo/pipe_section.ron`).

## Concept (GenCraft, MiniMax H3)

- Prompt: "Game prop concept: a single long slender section of rusted steel water main pipe lying on its side, a straight cylinder about five times as long as it is wide, with a thin bolted round flange at each end, one weathered yellow paint band near the middle, stylized game asset, faint cyan alien resonance glow on one flange bolt ring, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 54; 1:1, 1 MP; prompt enhancement off.
- GenCraft asset id `f1a8c3604ba0404e`.
- A first concept (seed 52, asset `bd6aa25775a045a5`) came out as a short, fat spool, which could not be scaled to a pipe without squashing its flanges, so it was replaced.

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000 --seed 54`, background removal on.

## Optimised (Blender 5.3)

`optimize_glb.py --tris 5000 --tex 512`, then `tools/blender/fit_pipe_section.py`. That script
turns the long axis onto the bed's length (Fate Z) and centres it. It scales the pipe to 1.6 m long
and 0.34 m across its flanges; the length shrinks more than the width, which keeps the flanges round.
It names the mesh `pipe_section` and adds one `COL_pipe_section` convex hull (60 vertices). The
result is 5,000 triangles and 0.3 MB. Nothing moves.
