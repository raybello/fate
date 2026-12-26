# Asset credits

Every third-party file under `assets/` has a row here. In-house work will be
listed in `assets/ORIGINAL.md` (FATE-96). The in-game credits screen reads this
file, so keep the table format.

## Policy

- CC0 and CC-BY are allowed. CC-BY needs the attribution below and in the
  shipped credits screen.
- CC-BY-NC, CC-BY-ND and anything with unclear provenance are
  `prototype-only`: usable in development builds, never in a public release.
- Status is one of `cleared`, `prototype-only` or `replace-before-release`.

## Assets

| Asset path | Title | Author | Licence (SPDX) | Source | Added | Status | Notes |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `assets/source/source_engine_vehicles.glb` | Source Engine Vehicles | Leafia dev ([sketchfab.com/Leaf_dev](https://sketchfab.com/Leaf_dev)) | CC-BY-4.0 | [Sketchfab](https://sketchfab.com/3d-models/source-engine-vehicles-b65bffadb23448ab83010eca278bbb29) | 2026-12-26 | cleared | 17 textured vehicle meshes, glTF 2.0 binary exported by Sketchfab, unmodified. Committed with CC-BY credit by the owner's decision. Provenance: Sketchfab-attributed to Leafia dev. |
| `assets/vehicles/pickup/pickup.glb` | Source Engine Vehicles: utility pickup, split into parts | Leafia dev ([sketchfab.com/Leaf_dev](https://sketchfab.com/Leaf_dev)) | CC-BY-4.0 | [Sketchfab](https://sketchfab.com/3d-models/source-engine-vehicles-b65bffadb23448ab83010eca278bbb29) | 2026-12-26 | cleared | Modified from source_engine_vehicles.glb: mesh `Object_10` rescaled to 5.3 m, split into frame, bed, panels and wheels, with generated hubs, `COL_*` hulls and `ANCHOR_*` empties added by `tools/blender/split_pickup.py` (FATE-95). |
| `assets/vfx/*.vfxgeo`, `crates/render/src/vfx/ported*/**`, `crates/render/src/vfx/meteor.rs`, `crates/render/src/vfx/impact.rs` | 00GameDevs VFX Library (00gamedevs.com): smoke-puff, smoke-column, steam-jet, energy-burst, fire-explosion, shockwave, dust-devil, astral-gate, energy-vortex, soul-siphon, meteor-strike, impact-frame | 00GameDevs ([@00vchannel](https://github.com/00vchannel)); Three.js authors | MIT (library and Three.js) | [GitHub](https://github.com/00vchannel/00GameDevs-VFX-Library) | 2026-12-26 | cleared | Shaders translated from the library's GLSL to WGSL by `tools/vfx-port` (naga), with the MIT and Three.js notices at the top of every ported shader; effect geometry exported from the library; meteor-strike choreography and textures and the impact-frame sequence ported to Rust by hand. Recoloured for Fate. The site's UI, branding and images are not used. |

## Attribution text

For the credits screen and any public build or video that shows the asset:

> "Source Engine Vehicles" (https://sketchfab.com/3d-models/source-engine-vehicles-b65bffadb23448ab83010eca278bbb29)
> by Leafia dev (https://sketchfab.com/Leaf_dev), licensed under CC-BY-4.0
> (http://creativecommons.org/licenses/by/4.0/). No changes were made to the
> original file.

For `assets/vehicles/pickup/pickup.glb`:

> Utility pickup from "Source Engine Vehicles" (https://sketchfab.com/3d-models/source-engine-vehicles-b65bffadb23448ab83010eca278bbb29)
> by Leafia dev (https://sketchfab.com/Leaf_dev), licensed under CC-BY-4.0
> (http://creativecommons.org/licenses/by/4.0/). Modified from
> source_engine_vehicles.glb: rescaled, split into parts, with collision hulls,
> joint anchors and hub meshes added.

For the VFX (FATE-105):

> Visual effects ported from the 00GameDevs VFX Library (https://00gamedevs.com,
> https://github.com/00vchannel/00GameDevs-VFX-Library), MIT License,
> Copyright (c) 2026 00GameDevs (@00vchannel). Includes code derived from
> Three.js, MIT License, Copyright © 2010-2026 three.js authors.

If a derived file is made from it (split, retopologised or re-textured), add a
row for that file with the same attribution and note "modified from
source_engine_vehicles.glb".
