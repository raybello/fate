# Scrapyard Brawl props

FATE-62. The props the Scrapyard Brawl map is dressed with: stacked car
shells, a shipping container, scrap piles, a scrapyard crane, chain-link and
corrugated fences, the hold-zone gantry and a low barrier. Each is a prefab in
`data/yard/`, with its model in `assets/props/<id>/`, and
`fate_game::yard_props` loads them (`yard_props::spawn(world, id, pos, yaw)`).

Every model is fitted to the footprint the Brawl map's placeholders use.
Its origin is at ground level in the middle of the footprint, and its
collision boxes (the prefab's pieces, the cover a vehicle hides behind) stay
inside the footprint.

## Footprints

| Prop | Id | Length × depth × height (m) | Collision | Moving parts |
| --- | --- | --- | --- | --- |
| Crushed car shell | `yard_shell_single` | 5.0 × 2.2 × 1.1 | one box | – |
| Two shells, stacked | `yard_shell_stack2` | 5.0 × 2.2 × 2.1 | one box | – |
| Three shells, stacked | `yard_shell_stack3` | 5.0 × 2.2 × 3.2 | one box | – |
| Shipping container (40 ft), doors shut | `yard_container` | 12.2 × 2.44 × 2.6 | one box; flat top and bottom, stacks two high | `door_l`, `door_r` |
| The same, doors open | `yard_container_open` | 12.2 × 2.44 × 2.6 | one box | the doors swung round flat against the sides |
| Scrap pile, large | `yard_pile_large` | 9 × 9 × 4 | three stepped boxes (a mound) | – |
| Scrap pile, medium | `yard_pile_medium` | 6 × 6 × 2.7 | three stepped boxes | – |
| Scrap pile, small | `yard_pile_small` | 3 × 3 × 1.3 | two stepped boxes | – |
| Scrapyard crane | `yard_crane` | 5 × 5 base, 14 tall | the base, up to 6 m; the jib overhangs only above | `cab`, `boom`, `magnet` |
| Chain-link fence panel | `yard_fence_chain` | 10 × 0.4 × 4 | one box; ends flush, `ANCHOR_end_a`, `ANCHOR_end_b` | – |
| Corrugated fence panel | `yard_fence_sheet` | 10 × 0.4 × 4 | one box; ends flush | – |
| Hold-zone gantry | `yard_gantry` | 19 × 1.2 × 7 | two 1.2 m legs and the beam, 5.5 m clear under it | – |
| Low barrier | `yard_barrier` | 4 × 0.6 × 1.0 | one box | – |

Length runs along the prop's x axis and depth along z, before the map turns
it. The gantry's legs stand at its ends, their centres 17.8 m apart (the 19 m
length holds two 1.2 m legs).

## Moving parts

The moving parts are their own glTF nodes with their pivots at the real
joints, with `ANCHOR_*` empties there and a `COL_*` hull each.
`data/yard/parts.ron` sets the angle each is drawn at. A part that hangs from
another (the boom on the cab, the magnet on the boom) turns with it. The crane's origin is the ground centre of its 5 × 5 base, and the cab slews and the boom luffs without moving the tracks.

| Prop | Part | Pivot | Axis (model frame) | Limits |
| --- | --- | --- | --- | --- |
| Container | `door_l` | outer corner of the door end, −z side | +y | 0 to 270° |
| Container | `door_r` | outer corner of the door end, +z side | −y | 0 to 270° |
| Crane | `cab` | the base's centre, on top of the tracks (1.26 m) | +y (slewing) | −180 to +180° |
| Crane | `boom` (child of `cab`) | the boom's foot on the cab (−0.71, 5.89, 0) | +z (luffing) | −10 to +25° |
| Crane | `magnet` (child of `boom`) | the jib tip, where the cable hangs (6.03, 13.97, 0) | −z (swing) | −15 to +15° |

| Container doors | Crane boom and magnet |
| --- | --- |
| ![The container's doors opening](../../assets/img/fate-62/yard_container.gif) | ![The crane's boom and magnet moving](../../assets/img/fate-62/yard_crane.gif) |

TRELLIS.2 baked the container's paint far darker than its concept (mean linear luminance 0.039, where
faded paint is about 0.15), so it was nearly black in the yard. The maps were in the right slots and the
loader read them correctly. `tools/blender/lift_base_colour.py --gain 4.5` brightened the base colour in
the model to 0.151.

![The container in the game, before and after, from its shaded and its sunlit side](../../assets/img/fate-62/container-before-after.jpg)

## The set

![Every Scrapyard prop](../../assets/img/fate-62/yard-props.jpg)

## How they were made

These props come from the owner's concept image → TRELLIS.2 → Blender
pipeline (the asset-3d skill), in the rust-and-salvage look of the loot
caches. Codex was out of its image quota for the batch, so every concept
came from GenCraft (MiniMax H3, seed 62). Each prop's `*.prompt.md` holds
its prompt and settings. After TRELLIS.2, `optimize_glb.py` decimated each
model to its budget with 1024 px JPEG textures. `tools/blender/split_yard.py`
then fitted it to its footprint, split its moving parts and added its
`COL_*` hulls, and `fate-tools mesh-opt` built its LOD chain.
