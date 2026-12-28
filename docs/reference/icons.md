# UI icons

Every icon the HUD, menus and garage ask for, from [`data/icons.ron`](https://github.com/raybello/fate/blob/main/data/icons.ron), with one contact sheet per kind.

The art comes from the image worker (decision FATE-112) as white glyphs on pure black, or (rounds 3 to 5) as white line art on transparency; both import the same way. Each image arrives with the prompt that made it, which is committed next to the icon. `fate-tools icon-import` keys black to transparency, resizes the glyph to its kind's size, writes `assets/icons/<kind>/<name>.png` and refreshes the rows in `assets/CREDITS.md`. `fate-tools docs-gen` then draws these sheets and generates the clients' icon table. How the import works: [UI architecture](../architecture/ui.md#theme-and-icons).

```sh
cargo run -p fate-tools -- icon-import --src ~/Github/Fate-refs/generated-art/batch-01
cargo run -p fate-tools -- docs-gen
```

The sheets show white on the panel colour, as the HUD draws them. Until the HUD has a real icon, it shows a placeholder glyph.

--8<-- "reference/generated/icons.md"

## UI images

| Image | Made by | Used for |
| --- | --- | --- |
| `assets/ui/vehicle_topdown_<id>.png` (the pickup, the ten fleet vehicles, the crane) | `tools/blender/topdown_vehicle.py`, all by `tools/blender/topdown_all.sh` (headless Blender, from each `<id>.glb`) | Garage (FATE-111); the regions masks drive the HUD damage silhouette |
| `assets/ui/vehicle_topdown_pickup_regions.png` and `.ron` | The same script: one flat colour per part node, and the colour table | HUD damage silhouette |
| `assets/ui/panel_grain.png` | `fate-tools docs-gen` (procedural, deterministic) | Grain over every panel |
| `assets/ui/logo_fate.png`, `assets/ui/title_bg.png` | The image worker (batch-01), imported by `fate-tools icon-import`: the logo keyed with alpha from its brightest channel (keeps the cyan), the backdrop not keyed and streamed rather than compiled in (FATE-119) | Title screen |

![Top-down silhouette and regions mask](../assets/img/ui/topdown-pickup.png)
