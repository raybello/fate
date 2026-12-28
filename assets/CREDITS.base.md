# Asset credits

Every third-party file under `assets/` has a row here, and every in-house
file matches a glob in `assets/ORIGINAL.md`. `fate-tools credits-check` (FATE-96)
enforces both in CI. The in-game credits screen reads this table through
`fate_core::credits`, so keep the table format: one row per asset or group,
backticked paths or globs in the first cell, eight cells.

Since FATE-134 the rows are not edited here: each is a one-line
`<name>.credit.md` file beside the asset it credits, and this file is
assembled from `assets/CREDITS.base.md` and those rows (`fate-tools
credits-gen`, the clients' build scripts and the desktop package). To credit
a new asset, add its `.credit.md` file.

## Policy

- CC0 and CC-BY are allowed. CC-BY needs the attribution below and in the
  shipped credits screen.
- CC-BY-NC, CC-BY-ND and anything with unclear provenance are
  `prototype-only`: usable in development builds, never in a public release.
- Status is one of `cleared`, `prototype-only` or `replace-before-release`.

## Assets

| Asset path | Title | Author | Licence (SPDX) | Source | Added | Status | Notes |
| --- | --- | --- | --- | --- | --- | --- | --- |
<!-- credit rows: assembled from assets/**/*.credit.md -->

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
