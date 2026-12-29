# Map screen

The map (FATE-146) opens full screen with **M**, or by **holding View** on a gamepad (a tap of View is still the inventory). It shows the world from above, with the roads and rivers the world generator made, and a marker for each place a player looks for. The layout is our own and follows the genre's world-map conventions:

- north up;
- the player's vehicle centred on open, as an arrow along its heading;
- the legend on the right;
- a scale bar in a corner;
- an objective off the frame rides its edge, pointing the way.

It uses the FATE-38 look ([UI and HUD](ui-hud.md)). How it is built: [ui architecture](../architecture/ui.md#map-screen). The map is read only: it changes nothing in the sim, and no golden moves.

=== "Native"
    ![The map screen on native](../assets/img/fate-146/map-native.gif)

    `--map-capture` on `m2.running_water`, every input sent as a player would. The capture shows these steps:

    1. The HUD, with the sites on the radar.
    2. M opens the map on the pickup at the camp.
    3. A drag brings the pipe depot to the middle, and the wheel zooms in on it, the ford and the two pump stations.
    4. The wheel zooms out over the whole chart.
    5. C centres on the pickup, and the wheel zooms in on the camp.
    6. Esc closes the map.

    The capture is 800 × 450 at 10 fps. This copy is re-encoded at 640 px and 8 fps to keep it under 4 MB:
    `ffmpeg -i map.gif -vf "fps=8,scale=640:-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff:max_colors=128[p];[b][p]paletteuse=dither=bayer:bayer_scale=3:diff_mode=rectangle" map-native.gif`.
=== "Web"
    ![The map screen in the browser](../assets/img/fate-146/map-web.gif)

    `node scripts/map-web.mjs` on the dev build: Chromium, WebGPU, the same scene. The script presses E (to skip the intro), M, the mouse wheel, a mouse drag and Esc.
=== "Opening"
    ![The map on open](../assets/img/fate-146/map-open.jpg)
=== "The ford"
    ![Zoomed in on the depot, the ford and the pumps](../assets/img/fate-146/map-depot.jpg)

    The objective (the excavator by the camp) is off the frame, so it rides the top edge with an arrow.
=== "The world"
    ![The whole chart](../assets/img/fate-146/map-world.jpg)

    The Dead Town's grid of asphalt roads and buildings (bottom left), the dirt road to the camp, the placed river at the ford, the generator's other rivers and the rocky hills.
=== "Radar"
    ![The radar with the same markers](../assets/img/fate-146/map-radar.jpg)

    The radar draws the same markers, small, for the sites within its 120 m range: here the camp, the garage and the grid point around the pickup.

## Layout

```text
┌──────────────────────────────────────────────────────────────────┐
│ MAP   RUNNING WATER                                              │
│       Possess the old excavator                                  │
│ ┌──────────────────────────────────────────────┐ ┌────────────┐  │
│ │ terrain from above                         ▲ │ │ LEGEND     │  │
│ │                                            N │ │ ▲ vehicle  │  │
│ │        ◆ objective     ▲ your vehicle        │ │ ◆ objective│  │
│ │   ⌂ camp   grid point   pump station         │ │ ⌂ camp     │  │
│ │                                              │ │ …          │  │
│ │ ├─ 200 m ─┤                                  │ └────────────┘  │
│ └──────────────────────────────────────────────┘                 │
│   drag or WASD pan   wheel or Shift / Ctrl zoom   C centre   Esc │
└──────────────────────────────────────────────────────────────────┘
```

| Region | What | Conventions it uses |
| --- | --- | --- |
| Top-left | MAP, the mission and its current step | The objective tracker's mission name in cyan and the step under it, as on the HUD |
| Centre | The terrain chart, faint 100 m grid lines (500 m zoomed out), the markers and the vehicle | North up with a north mark; markers as icons on dark discs, so they read on any ground; the vehicle as an arrow, drawn last; hovering a marker names it and gives its distance from the vehicle |
| Frame edge | An objective off the frame | Rides the edge with an arrow pointing to it |
| Bottom-left of the frame | Scale bar | A round length (10 m to 2 km) closest to 160 points |
| Right | Legend | Only the kinds on this map, with a count when there are several ("Pump station ×2") |
| Bottom | Button hints | Keyboard and mouse, or gamepad, whichever is in use |

## Markers

| Marker | Icon | Tint | Where it comes from |
| --- | --- | --- | --- |
| Your vehicle | Drawn arrow | Resonance cyan | The vehicle you drive (or the machine you possess) and its heading |
| Objective | Drawn diamond, pulsing | Resonance cyan | The mission's waypoint, the same one as the HUD's compass pin |
| Camp | `map.camp` | Text white | The middle of the camp's slots, placed off the settlement anchor |
| Garage | `map.garage` | Text white | Each garage bay that stands (a `GaragePad`) |
| Grid point | `map.grid_point` | Good green | Each charging point in `PowerState` |
| Pipe depot | `map.pipe_depot` | Text white | The area a mission's `Haul` objective collects from (Mission 2's depot) |
| Pump station | `map.pump_station` | Text white | Each `PumpStation` that stands; before they are spawned, the areas the mission spawns them in |
| Hollow nest | `map.hollow_nest` | Danger red | Each nest in `Nests` (none in the missions yet; the `test.hollow.*` scenes have them) |

The radar on the HUD draws the site markers too (`BlipKind::Site`): the same icons at 18 points, for those within its range.

## Controls

| Action | Keyboard and mouse | Gamepad |
| --- | --- | --- |
| Open | M | Hold View |
| Pan | Drag, WASD, or the arrows | Left stick, or the d-pad |
| Zoom | Wheel (about the pointer), or Shift and Ctrl | Right stick up and down, or RB and LB |
| Centre on the vehicle | C | L3 |
| Close | M, or Esc | View, or B |

WASD pans only on the keyboard, because on a gamepad W and S are the triggers. The key that opened the map does not close it on the same frame. After the map closes, it does not reopen until Map is released, so holding M or View does not open it again.

The zoom runs from 0.2 to 3 points per metre at 1080p. It opens at 0.9, which shows about 1.7 km across the frame.

## The terrain chart

The chart is a top-down image of the generator's columns (`Generator::column`). It covers the Dead Town, the dirt road and the settlement, in a square of side

$$
s = \max(d + 1400\ \text{m},\ 2400\ \text{m})
$$

centred halfway between the town and the settlement, where \(d\) is the distance from the town to the settlement.

!!! example "Worked example: the solo map"
    The settlement is \(d = 1200\) m from the town, so \(s = 2600\) m. At 768 × 768 pixels, each pixel is \(2600 / 768 = 3.4\) m. The town's 12 m asphalt roads are 3.5 pixels wide and the 7 m dirt road is 2. At the closest zoom (3 points per metre, 2.5 screen points at 900 lines) a pixel spans about 8 points, so the chart is soft up close. That is why the zoom stops there.

Each pixel takes its colour from the column's surface:

| Surface | Colour |
| --- | --- |
| Grass on plains | dark green |
| Grass on rocky hills | olive grey |
| Rock | grey |
| Asphalt (the town's roads) | road grey |
| Dirt (the settlement road) | tan |
| Mud (river beds) | dark brown |
| Sand | sand |

On top of that colour:

- **Slope shading.** The colour is multiplied by

  $$
  \text{shade} = \operatorname{clamp}\!\left(1 - 0.9\,(g_x + g_z),\ 0.55,\ 1.35\right),
  $$

  where \(g_x\) and \(g_z\) are the height gradient east and south. Slopes facing the north-west come out brighter.
- **Contours.** Every 10 m of height has a contour, darkened to 86 %.
- **Water.** Standing water above the bed is blue.
- **Buildings.** The town's prefabs (not the wrecks) are drawn as light blocks.

The client charts a few rows each frame, from the moment a scene on the solo map loads: 1.5 ms of each frame, or 8 ms while the map is open. A full chart is about 0.2 s of generator time natively, so it is done within seconds of loading, long before most players press M. If the map is opened sooner, it says "Charting the terrain…" with the share done. Scenes without a generated world (the test planes) show the markers on a dark field with the grid.
