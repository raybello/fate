# Vehicle split configs (FATE-108)

One TOML file per pack mesh, read by `tools/blender/split_vehicle.py`.
`tools/blender/split_all.sh` runs them all. The pickup keeps its own script
and JSON config (`split_pickup.py`, `pickup.json`, FATE-95).

Units: **pack units** (the source glb, Blender Z-up) for the wheel search and
`origin_pack`; **metres in vehicle space** (Blender axes: x right, y forward,
z up, origin on the ground midway between the first and last axle) for
everything else.

| Key | Meaning |
| --- | --- |
| `id` | Output name: `assets/vehicles/<id>/<id>.glb` and `.ron` |
| `pack_number` | Mesh number in `assets/source/inventory.md` (documentation only) |
| `node` | Source node, `Object_N` |
| `kind` | `drivable`, `towed` or `prop`; decides hubs and the required anchors |
| `length_m` / `scale` | Uniform scale: to this overall length, or by this factor from pack units |
| `origin_pack` | Optional: put the origin at this pack-space point (the box body uses the cab truck's, so the two line up) |
| `split_large_piece_m` | Pieces longer than this in y are labelled face by face |
| `chunks`, `chunk_gap_m` | Props only: cluster the pieces into `chunk_<n>` parts, front to back |
| `[[extra]]` | More source nodes in the same pack space; `wheels_only = true` keeps only pieces that pass the wheel test |
| `[wheel_search]` | `centre_x` (pack units, middle of the track) and `tolerance` (cylinder radius factor, default 1.12) |
| `[[axle]]` | `name` (`f`, `m`, `r`), `y`, `z`, `radius` (pack units), `inner`/`outer` (allowed \|x − centre_x\|), `steer`, `drive`, `dual` |
| `[[cut]]` | `axis` (`x`, `y`, `z`), `at` (list of planes), optional `box` and `mirror`: bisect large pieces before labelling |
| `[[rule]]` | `part`, `box = [x0, x1, y0, y1, z0, z1]`, `normal` (`any`, `side`, `up`, `down`, `front`, `back`), `role` (`Panel`, `Body`, `Bed`, `Armour`), `mirror` (+ `suffix`), `whole` (default true) |
| `[hulls]` | `max_count` (16), `max_verts` (64), `frame_abs_x`, `frame_min_z`; `[hulls.slices]` sets how many y slices a part's hull is cut into (frame: 2) |
| `[[hull_box]]` | A generated box hull (`name`, `box`, `part`) for collision the mesh lacks |
| `[hub]`, `[suspension]` | Generated hub disc and suspension anchor offsets (defaults match the pickup) |
| `[internals]` | Drivable only: `engine`, `trans`, `battery`, `chip`, `seat` anchor positions |
| `[[mount]]` | Extra anchors: `name`, `pos`, `yaw` (default true: local X up) |

Rules are tried in order and the first match wins; an unmatched piece goes to
`frame`. A mirrored rule tests \|x\| and appends `_l` or `_r` (with
`suffix = ""`, `panel_door_f` becomes `panel_door_fl`).
