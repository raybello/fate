# A derailed locomotive, rolled onto its side (`lm_train_loco`)

Made for FATE-128 (world landmarks, `data/landmarks.ron`) on 2026-12-31. Not generated: derived from the vehicle pack model `assets/vehicles/locomotive/locomotive.glb` (Leafia dev, CC-BY-4.0), so the wrecks keep the silhouettes of the vehicles players drive.

```
Blender -b --factory-startup --python tools/blender/rust_shell.py -- \
    assets/vehicles/locomotive/locomotive.glb assets/props/lm_train_loco/lm_train_loco.glb lm_train_loco --roll 24 --sink 0.5 --rust 0.45 --preview assets/props/lm_train_loco/lm_train_loco.preview.png
```

`rust_shell.py` drops the wheels, hubs, anchors and hulls (and the parts named by `--strip`), joins the rest into one node turned along +X, rolls it, sets it on the ground, rusts its texture, makes every material dielectric (metallic 0.1, roughness 0.92) and adds a `COL_` box. Then `fate-tools mesh-opt` for the LODs. No moving parts.
