# mg_balanced: light machine gun, Balanced (600 rpm, 18 damage)

Generated (GenCraft + TRELLIS.2) for FATE-49. The asset-3d pipeline: concept
image, image to GLB, then `tools/blender/split_weapon.py` (see its header).

## 1. Concept (GenCraft, MiniMax H3)

- Seed: 4912
- Asset id: `ab8e3122057348e7`
- Prompt:

> Game weapon concept for a post-apocalyptic vehicle combat game: a balanced medium machine gun built from salvaged rusted steel and riveted plates, one long barrel with a ribbed heat shroud and flash hider, round drum magazine on the left side, faint cyan alien-tech glow strip on the receiver, stylized hard-surface, mounted on a pintle: a small round flat base plate on the bottom, one short thick vertical post rising from the centre of the plate, and the gun sitting on top of the post on a horizontal pivot, the gun's ammo box held clear of the post, full object, side three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text

## 2. Image to GLB (TRELLIS.2)

`trellis_batch.py <concept> --resolution 1024 --faces 200000` (default seed),
then `optimize_glb.py --tris 7000 --tex 512 --height 0.7 --image-format AUTO`.
The raw output (about 35 MB) is not in the repo.

## 3. Split into moving parts

```text
Blender -b --factory-startup --python tools/blender/split_weapon.py -- \
    mg_balanced.opt.glb assets/weapons/mg_balanced --id mg_balanced --length 1.15 --pivot 0.63 --preview
```

| Node | Moves | Pivot (glTF, m) | Axis | Limits |
| --- | --- | --- | --- | --- |
| `base` | fixed on the vehicle's weapon mount | (0, 0, 0) | | |
| `yoke` | yaw, 180°/s on a light mount | see `mg_balanced.ron` | up (+Y) | none (full turn) |
| `gun` | pitch | see `mg_balanced.ron` | right (+X) | −10° to +45° |

Length 1.15 m, height 0.569 m, 6999 triangles, one 512 px
base-colour PNG, 772 KB (weapon budget: 3–8k triangles,
512–1024 px, at most 1 MB).
