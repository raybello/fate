# mg_rapid: light machine gun, Rapid (900 rpm, 12 damage)

Generated (GenCraft + TRELLIS.2) for FATE-49. The asset-3d pipeline: concept
image, image to GLB, then `tools/blender/split_weapon.py` (see its header).

## 1. Concept (GenCraft, MiniMax H3)

- Seed: 4911
- Asset id: `8208e5faed8d485e`
- Prompt:

> Game weapon concept for a post-apocalyptic vehicle combat game: a compact rapid-fire twin-barrel light machine gun built from salvaged rusted steel and riveted plates, short twin barrels with perforated cooling jackets, small box magazine on the left side, faint cyan alien-tech glow strip on the receiver, stylized hard-surface, mounted on a pintle: a small round flat base plate on the bottom, one short thick vertical post rising from the centre of the plate, and the gun sitting on top of the post on a horizontal pivot, the gun's ammo box held clear of the post, full object, side three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text

## 2. Image to GLB (TRELLIS.2)

`trellis_batch.py <concept> --resolution 1024 --faces 200000` (default seed),
then `optimize_glb.py --tris 7000 --tex 512 --height 0.7 --image-format AUTO`.
The raw output (about 35 MB) is not in the repo.

## 3. Split into moving parts

```text
Blender -b --factory-startup --python tools/blender/split_weapon.py -- \
    mg_rapid.opt.glb assets/weapons/mg_rapid --id mg_rapid --length 1.05 --pivot 0.571 --preview
```

| Node | Moves | Pivot (glTF, m) | Axis | Limits |
| --- | --- | --- | --- | --- |
| `base` | fixed on the vehicle's weapon mount | (0, 0, 0) | | |
| `yoke` | yaw, 180°/s on a light mount | see `mg_rapid.ron` | up (+Y) | none (full turn) |
| `gun` | pitch | see `mg_rapid.ron` | right (+X) | −10° to +45° |

Length 1.05 m, height 0.581 m, 7000 triangles, one 512 px
base-colour PNG, 702 KB (weapon budget: 3–8k triangles,
512–1024 px, at most 1 MB).
