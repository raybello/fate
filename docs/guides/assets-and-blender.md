# Assets and Blender

Models live under `assets/` as glTF 2.0 binary (`.glb`). The layout and
naming rules are in `assets/README.md` in the repo; the essentials are here.

## Naming rules for game-ready parts

| Element | Convention |
| --- | --- |
| Units and axes | Metres; right-handed, Y-up; vehicle forward −Z, right +X |
| Collision hulls | Convex meshes named `COL_<part>[_n]` |
| Joint anchors | Empties named `ANCHOR_<joint>`; local X is the hinge axis |
| Wheels | Centred on the hub |
| Tool | Blender 5.3, run headless for conversions |

```mermaid
flowchart LR
  src["assets/source/*.glb<br/>(originals, never edited)"] --> blender["Blender 5.3 headless<br/>split parts, add COL_ and ANCHOR_"]
  blender --> game["game-ready .glb per part"]
  game --> data["data/parts/*.ron<br/>mass, stats, perk slots"]
  data --> sim["fate-sim assembly"]
```

## Licensing

Every third-party file needs a row in `assets/CREDITS.md`: path, title,
author, SPDX licence, source URL, date added, status and notes.

| Licence | Allowed? |
| --- | --- |
| CC0 | Yes |
| CC-BY | Yes, with attribution in CREDITS.md and the in-game credits |
| CC-BY-NC, CC-BY-ND, unclear provenance | Prototype only; never in a public release |

FATE-96 adds `fate-tools credits-check`, which fails CI when a file under
`assets/` has no CREDITS row.
