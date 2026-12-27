# mg_heavy: light machine gun, Heavy (360 rpm, 30 damage)

Generated (GenCraft + TRELLIS.2) for FATE-49. The asset-3d pipeline: concept
image, image to GLB, then `tools/blender/split_weapon.py` (see its header).

## 1. Concept (GenCraft, MiniMax H3)

- Seed: 4913
- Asset id: `6ab00519cfb84b6b`
- Prompt:

> Game weapon concept for a post-apocalyptic vehicle combat game: a heavy machine gun built from salvaged rusted steel and thick riveted armour plates, one very thick barrel with a heavy cylindrical cooling shroud and a big muzzle brake, large boxy ammo can on the left side with a belt feed, faint cyan alien-tech glow strip on the receiver, stylized hard-surface, mounted on a pintle: a small round flat base plate on the bottom, one short thick vertical post rising from the centre of the plate, and the gun sitting on top of the post on a horizontal pivot, the gun's ammo box held clear of the post, full object, side three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text

## 2. Image to GLB (TRELLIS.2)

`trellis_batch.py <concept> --resolution 1024 --faces 200000` (default seed),
then `optimize_glb.py --tris 7000 --tex 512 --height 0.7 --image-format AUTO`.
The raw output (about 35 MB) is not in the repo.

## 3. Split into moving parts

```text
Blender -b --factory-startup --python tools/blender/split_weapon.py -- \
    mg_heavy.opt.glb assets/weapons/mg_heavy --id mg_heavy --length 1.25 --pivot 0.36 --preview
```

| Node | Moves | Pivot (glTF, m) | Axis | Limits |
| --- | --- | --- | --- | --- |
| `base` | fixed on the vehicle's weapon mount | (0, 0, 0) | | |
| `yoke` | yaw, 180°/s on a light mount | see `mg_heavy.ron` | up (+Y) | none (full turn) |
| `gun` | pitch | see `mg_heavy.ron` | right (+X) | −10° to +45° |

Length 1.25 m, height 0.703 m, 7000 triangles, one 512 px
base-colour PNG, 862 KB (weapon budget: 3–8k triangles,
512–1024 px, at most 1 MB).
