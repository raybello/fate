# A panel van shell on its side (`wreck_rust_van`)

Made for FATE-128 (world landmarks, `data/landmarks.ron`) on 2026-12-31. Not generated: derived from the vehicle pack model `assets/vehicles/panel_van/panel_van.glb` (Leafia dev, CC-BY-4.0), so the wrecks keep the silhouettes of the vehicles players drive.

```
Blender -b --factory-startup --python tools/blender/rust_shell.py -- \
    assets/vehicles/panel_van/panel_van.glb assets/props/wreck_rust_van/wreck_rust_van.glb wreck_rust_van --roll 90 --sink 0.15 --preview assets/props/wreck_rust_van/wreck_rust_van.preview.png
```

`rust_shell.py` drops the wheels, hubs, anchors and hulls (and the parts named by `--strip`), joins the rest into one node turned along +X, rolls it, sets it on the ground, rusts its texture, makes every material dielectric (metallic 0.1, roughness 0.92) and adds a `COL_` box. Then `fate-tools mesh-opt` for the LODs. No moving parts.
