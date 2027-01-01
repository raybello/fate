# Railway boxcar car on its side (`lm_train_boxcar_side`)

Made for FATE-128 (world landmarks, the derailed train) on 2026-12-31. Not generated separately: `assets/props/lm_train_boxcar/lm_train_boxcar.glb` (Codex + TRELLIS.2, see its prompt file) rolled onto its side:

```
Blender -b --factory-startup --python tools/blender/rust_shell.py -- \
    assets/props/lm_train_boxcar/lm_train_boxcar.glb assets/props/lm_train_boxcar_side/lm_train_boxcar_side.glb lm_train_boxcar_side \
    --no-turn --rust 0 --roll 90 --sink 0.3 --preview assets/props/lm_train_boxcar_side/lm_train_boxcar_side.preview.png
```

The texture is kept; the materials are made dielectric; a `COL_` box is added. Then `fate-tools mesh-opt` for the LODs. No moving parts.
