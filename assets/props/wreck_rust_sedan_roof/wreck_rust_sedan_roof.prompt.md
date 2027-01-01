# A sedan shell on its roof (`wreck_rust_sedan_roof`)

Made for FATE-128 (world landmarks, `data/landmarks.ron`) on 2026-12-31. Not generated: derived from the vehicle pack model `assets/vehicles/sedan/sedan.glb` (Leafia dev, CC-BY-4.0), so the wrecks keep the silhouettes of the vehicles players drive.

```
Blender -b --factory-startup --python tools/blender/rust_shell.py -- \
    assets/vehicles/sedan/sedan.glb assets/props/wreck_rust_sedan_roof/wreck_rust_sedan_roof.glb wreck_rust_sedan_roof --strip panel_trunk --roll 180 --sink 0.1 --preview assets/props/wreck_rust_sedan_roof/wreck_rust_sedan_roof.preview.png
```

`rust_shell.py` drops the wheels, hubs, anchors and hulls (and the parts named by `--strip`), joins the rest into one node turned along +X, rolls it, sets it on the ground, rusts its texture, makes every material dielectric (metallic 0.1, roughness 0.92) and adds a `COL_` box. Then `fate-tools mesh-opt` for the LODs. No moving parts.
