# ui

**Role:** `fate-ui` turns devices into actions and draws the HUD and menus (FATE-38). It depends only on `core`, as the [dependency rules](overview.md#dependency-rules) require. The clients feed it events and hand its output to the renderer. The game never sees a key, only `InputFrame`s and `UiEvent`s.

??? warning "Differences from Plane (spec 06b §18, FATE-38)"
    - **No egui-wgpu.** egui-wgpu 0.38 targets wgpu 30 and Fate is on wgpu 31, so `fate-render` has its own egui painter (`crates/render/src/gpu/ui.rs`, about 300 lines). See [Drawing](#drawing).
    - **More HUD than §18 lists.** The lead's FATE-38 scope adds an original combat HUD in the genre's conventions: a radar, weapons, abilities, a boss bar, hit numbers and a kill feed. Combat values are representative until the combat items land. The look and the conventions per screen are in [UI and HUD design](../design/ui-hud.md).
    - **Extra actions.** Weapons 1/2/3, next and previous weapon, fire, two abilities and a super are bound and drawn. Gamepad `North` (Y) switches weapon on a tap and possesses on a hold.
    - **The map screen** (FATE-146) opens with M or by holding View; see [below](#map-screen).
    - **The workbench** menu shows representative data. The inventory and the garage became one full screen in FATE-111 ([below](#inventory-and-garage-screen)).
    - **Credits** are read from the credits table at compile time (FATE-96's table), not from a separate file, so the screen cannot drift from the table. Since FATE-134 the build script assembles the table from `assets/CREDITS.base.md` and the `*.credit.md` row files into `OUT_DIR/CREDITS.md`. The author cell drops each author's parenthesised profile link, so every name fits; a test checks that no author is cut and that the crane's row names both authors. Desktop packages also ship the table as `CREDITS.md`.
    - **Settings** live in `fate_core::settings`, not in `fate-ui`, so docs-gen can read `data/settings.ron`. `fate_ui::settings` re-exports them.

## Data flow

```mermaid
flowchart LR
  dev["winit / DOM events<br/>gilrs / Gamepad API"] --> is["InputState<br/>(keys, buttons, axes)"]
  set["Settings<br/>data/settings.ron + save"] --> is
  is --> as["ActionState<br/>value, pressed, tapped, held_long, look"]
  as --> di["DriveIntent<br/>throttle, brake/reverse, steer"]
  di --> if["InputFrame<br/>(the game's button bits)"]
  if --> live["Demo: LiveInput<br/>FixedPreUpdate"] --> sim["sim tick"]
  live --> log["InputLog<br/>changes + hashes"]
  as --> menu["MenuState"] --> ev["UiEvent"]
  game["game state"] --> hud["HudState"]
  hud --> egui["egui pass"]
  menu --> egui
  egui --> prim["ClippedPrimitives"] --> painter["fate-render UiPainter<br/>(present pass)"]
```

Each frame the client:

1. Feeds device events into `InputState`. Native uses winit and gilrs; the web uses DOM listeners and polls the Gamepad API.
2. Calls `GameUi::begin(dt, forward_speed)`. It derives the actions, opens the pause menu or the inventory and garage screen, and returns the frame's `InputFrame`. While a menu or that screen is open the frame is neutral.
3. Runs the demo: the frame goes into the `LiveInput` resource, which a `FixedPreUpdate` system copies into the sim's `CurrentInputs`.
4. Calls `GameUi::end(renderer, frame, demo)`. It builds the `HudState` from the game, runs one egui pass for the HUD and menus, applies the menu events, tessellates, and puts the primitives in the `Frame`.

The UI code shared by the clients (`crates/client/src/game_ui.rs`) lives in the shared `fate-client` crate with `demo.rs`. Each client only translates its own events (`main.rs`, `web.rs`).

Input sampled in `begin` drives the sim ticks of the same frame, so input latency is under one frame, as the spec asks.

## Actions

`InputState::update` reads each binding's inputs every frame and takes the largest value:

- a key, mouse button or pad button gives 0 or 1;
- an axis goes through its dead zone first.

From that value it derives:

| Field | Meaning |
| --- | --- |
| `value` | 0..1 per action |
| `pressed`, `released` | Edges this frame |
| `tapped` | Released before `hold_time` (0.35 s) |
| `held_long` | Held past `hold_time` (fires once) |
| `steer` | Stick through the dead zone and response curve, or keys ramping over `key_steer_ramp_s`, whichever is larger |
| `look` | Mouse counts × `mouse_sensitivity` plus right stick × `stick_look_speed` × dt, with `invert_y` |

Hold and tap on one button (Y: weapon on a tap, possess on a hold) come straight from `tapped` and `held_long`. The steering formula and its worked example are in [Controls](../guides/controls.md#stick-steering).

`DriveIntent::from_actions` maps actions onto the drivetrain:

- Brake turns into reverse below 0.8 m/s forward, so one trigger stops and reverses (06b §18).
- The client turns the intent into an `InputFrame` with the game's button bits (`BUTTON_HANDBRAKE`, `BUTTON_SHIFT_UP`, `BUTTON_SHIFT_DOWN`).

**Rebinding.** Settings → Controls starts a capture:

- `InputState` suspends actions and returns the next key, button, wheel step or stick flick past 0.6.
- `Settings::rebind` puts it in place of the row's input of the same kind.
- Esc cancels.
- While capturing, `InputState` keeps tracking what is held, so the key that ends the capture doesn't also act as a press afterwards.
- Settings save on every change: to `save/settings.ron` natively, to localStorage on the web. Older saved files gain new actions with their defaults.

## Play mode and recording

`--play` natively and `?play=1` on the web hand the scenario's first vehicle to the player. The scripted inputs stop.

- **Recording.** Every tick, the `FixedPreUpdate` system that applies `LiveInput` also records it in an `InputLog` (`fate_core::input`). The log stores only the ticks where the input changed. An exclusive system after `FixedPostUpdate` adds a state hash every 60 ticks:

$$
h_t = \text{StateHasher}\big(\,(t+1)_{u32},\ \text{physics.state\_hash}()_{u64}\big)
$$

  The runner uses the same formula, so its hashes line up tick for tick.
- **Checking.** `fate-sim-run --inputs <log>` converts the log to a replay (`replay::from_input_log`), runs it headless and compares every hash (`first_divergence`).
- **Fixture.** `tests/golden/play_pickup_drive.fateinputs.ron` is a 401-tick drive recorded through the keyboard path (W and D held). The `input_log` test replays it in CI, so the path from device to `InputFrame` to sim stays deterministic.

## HUD

`hud::draw(ctx, &HudState, &Theme, icons)` paints straight onto an egui layer painter; there are no widgets. That keeps it cheap and gives exact control over the look. Each element sits in a fixed screen region, and its sizes are in 1080p points scaled by window height ÷ 1080.

| Element | Data |
| --- | --- |
| Radar and objective | Blips relative to the vehicle's heading; objective title (cyan) and step (`text_objective`, semibold) on their own panel |
| Compass and waypoint | Heading; waypoint bearing and distance |
| Boss or elite bar | Name, health, phase ticks |
| Crosshair and hit numbers | Floating damage values that rise and fade |
| Weapons, super and abilities | Icon, magazine and reserve; charge rings |
| Feed and toasts | Event lines that fade; pickup toasts |
| Integrity | Total health, shield, one segment per visible part, damaged-part list |
| Damage silhouette | The vehicle from above, each part tinted by health |
| Readouts | Speed, gear, rpm, charge and heat bars (heat as a share of where sustained rated power settles, so normal driving stays out of the red) |
| Prompt | Possess or scavenge: verb, target, button, hold ring, cooldown |

The live values come from `Demo::hud`:

- the drivetrain telemetry (rpm, gear, charge, heat, limp);
- `PartHealth` and `PartSlot` per part;
- the assembly's node per part, for the silhouette.

`hud::demo_state(t)` gives representative values for screenshots (`--hud demo`, `?hud=demo`).

**Damage silhouette.** `tools/blender/topdown_vehicle.py` renders a vehicle glb from above in headless Blender; `tools/blender/topdown_all.sh` runs it for the art pickup, the ten fleet vehicles and the crane, into `assets/ui/vehicle_topdown_<id>*`. The HUD draws the silhouette of the current vehicle's model (its frame's glb, `HudState::silhouette_model`); the client fetches that model's regions mask the first time it is driven (a streamed file, about 7 KB, shipped in [`fate.pak`](../specs/asset-pack.md)), and hides the silhouette until it is in. Only the colour tables, about 1 KB of text each, are compiled in. A vehicle without one gets no silhouette, and the HUD lists its damaged parts instead. It writes a white silhouette and a regions mask with one flat colour per part node, with no anti-aliasing or dither, plus the colour table (`assets/ui/vehicle_topdown_pickup_regions.ron`). `fate_ui::silhouette` reduces the mask once to a 128 × 256 map of part indices. When part health changes, it repaints the map: white when whole, through heat orange to red, faint when broken off, with dark seams where parts meet. The client uploads the result as the `vehicle.damage` image. The tests `the_regions_mask_holds_only_table_colours` (the pickup: front at the top, left on the left) and `every_vehicle_silhouette_mask_holds_only_table_colours` (all 12: table colours only, the front wheels above the rear) check the masks.

**Cost.** Measured natively with `--stats` (1600 × 900, the full demo HUD), `begin` plus `end` take **0.17 ms median and 0.47 ms p95** of CPU per frame. The full controls menu takes 0.18 and 0.58 ms. The budget is 1 ms.

## Cutscene layer (FATE-37)

`cinema::draw(ctx, &CinemaState, &Theme)` paints over the scene on a
foreground layer: letterbox bars (11 % of the height each, eased in and out
by `cinema::ease_bars`), the subtitle line above the bottom bar, and a
**HOLD E SKIP** ring that fills while Interact is held. Outside cutscenes it
shows mission subtitles on the lower third and the contextual tutorial hint
above the interaction prompt. `GameUi` hides the HUD while the bars are in.
The client fills `CinemaState` from `mission::hud`; see
[Mission and cutscene format](../specs/mission-format.md).

The HUD's objective line, waypoint, radar blip and prompt come from the
mission too: **Craft** and **Fit** prompts while the mission offers them,
the scavenge progress bar, and the Possession slot, lit once it is learned.

The objective sits on its own panel under the radar (playtest finding 14):
the theme's panel colour at 78 %, a cyan rule on its left, the mission name
in cyan and the step in `text_objective` (18 pt at 1080p, semibold, from
`data/ui_theme.ron`). Over Mission 1's sky the step's contrast went from
1.24:1 (pale text on pale sky) to 4.69:1, above WCAG AA's 4.5:1 for body
text.

![The objective line before and after, at 2×](../assets/img/fate-37-playtest/objective.jpg)

## Menus

`MenuState` is a stack of screens: title, pause, settings (graphics, audio, controls), workbench and credits. The pause menu's Inventory and Garage rows open the [inventory and garage screen](#inventory-and-garage-screen).

- Each screen is a list of rows: action, toggle, slider, choice, rebind, item, recipe, fit option or info.
- One focus index works for every input: arrows or D-pad or stick move it, Enter or Ⓐ selects, ← → adjust, and Esc or Ⓑ goes back.
- The mouse hovers and clicks rows through egui `Area`s.
- Long lists scroll to keep the focus visible, with a scroll track.
- A dark column behind the list keeps text readable over any scene.

Menus emit `UiEvent`s:

- `Settings(s)`: the client saves and applies the preset.
- `BeginRebind`
- `Play`, `Resume`, `QuitToTitle`, `Quit`
- `Craft`
- `Fit`

## Inventory and garage screen

FATE-111 replaced the inventory and garage menus with one full screen: the vehicle on a turntable, slots around it, a fan of owned parts per slot, a tooltip, a part detail view and an inventory grid. The design and its rules are in [Inventory and garage](../design/ui-inventory.md).

```mermaid
flowchart LR
  world["game world<br/>Vehicles, Inventory, Fitted"] --> gv["garage_view::build<br/>(client)"]
  stats["fate_game::stats<br/>stats_of, preview, compare"] --> gv
  cache["DeltaCache<br/>per loadout"] <--> gv
  gv --> view["GarageView<br/>slots, cards, stats, cells"]
  view --> scr["fate_ui::garage::GarageScreen<br/>navigation + drawing"]
  act[ActionState] --> scr
  scr --> ev["GarageEvent<br/>Equip, Turn, Zoom, Close"]
  ev -->|Equip| fit["garage::fit<br/>reassemble at the same pose"]
  ev -->|Turn, Zoom| tt["Demo turntable camera"]
  fit --> world
  fit --> art["Demo::refresh_vehicles<br/>new textured model, old one freed"]
```

Each frame while the screen is open:

1. **The view.** `garage_view::build` reads the vehicle and the inventory into a `GarageView`. It takes the fitted parts per anchor from `garage::fitted_parts`, and the owned items grouped by part, rarity and perks. Live stats come from `garage::stats_of`. Each option's stat change comes from `stats::preview` of the loadout with that option fitted, compared with the current loadout.
2. **The cache.** `preview` assembles a vehicle in a scratch world, too slow to run for every option every frame. So deltas are cached by loadout and candidate, and the cache is cleared when the loadout changes.
3. **The screen.** `fate_ui::garage::GarageScreen` handles input first, so tests can drive it headless, then draws. It returns `GarageEvent`s.
4. **Equip.** `GameUi` calls `Demo::equip`, which calls `garage::fit`. The vehicle respawns as a new entity at the same pose. `Demo::refresh_vehicles` runs every frame: it frees part groups whose vehicle is gone (`Renderer::free_part_group`), builds the textured model for any vehicle that lacks one, and moves the chase camera onto the new frame body. So swaps made by a scene's own script also keep their textures.
5. **The turntable.** `Demo::turntable` replaces the camera while the screen is open. It orbits the vehicle root, drag and the right stick turn it, the wheel and the triggers zoom, and it turns by itself after 2 s idle.

**Hooks in `fate-game` (`garage.rs`).**

| Hook | What |
| --- | --- |
| `Fitted` | Component: anchor → the `ItemInstance` fitted there, so a part keeps its rarity and perks when it comes off |
| `fitted_parts(world, v)` | Every part with its anchor, kind, health and fitted item |
| `validate_fit` | The fitting rules (FATE-98): kind, weapon size, construction machines, the exotic limits and the frame rating; called for every swap in `fit` |
| `loadout_of` | Falls back to the vehicle file with the mounted parts when a scene spawned a modified vehicle without a `Loadout` |

**Captures.** For docs and debugging, the native client takes:

- `--give <part>:<rarity>:<count>` to put items in the inventory;
- `--field-toolkit` to allow swaps away from a workbench;
- `--garage-focus <slot>[:<option>][:detail]` to set the screen's focus;
- `--garage-demo` to show `fate_ui::garage::demo_view`;
- `--garage-capture <dir>` to write the GIF and stills headless.

On the web, the canvas carries `data-cpu-ms` and `data-gpu-ms`: the smoothed cost of a frame, which can be read even when the browser throttles a background window.

## Garage roster (FATE-98)

`fate_ui::roster` draws the vehicle list and the pick before a run, from a
`RosterView` that `garage_roster::build` (client-web) makes from the
`Garage`. It returns `RosterEvent`s:

- `Focus`: the client swaps that vehicle onto the pad (`garage::swap_in`).
- `Parts`: opens the parts screen on it.
- `Rename` and `Assemble`: garage ops through `SoloGarage`.
- `Pick`: `Select`, then `swap_in`.
- `Turn`, `Zoom` and `Close`.

`GameUi::open_roster` opens it, and so do `--menu-screen roster` and
`--menu-screen pick`. While the rename box is open, keys type into it and
only Enter and Esc reach the actions. See
[Garage and vehicle selection](../design/garage.md#the-garage-screen).

## Map screen

FATE-146 added the full-screen map. The design, markers, controls and terrain chart are in [Map screen](../design/ui-map.md).

```mermaid
flowchart LR
  gen["Generator::column<br/>(world seed)"] --> chart["map_view::Chart<br/>a few rows a frame"]
  chart --> tex["768² UI image"]
  world["game World<br/>CampSite, GaragePad, PowerState,<br/>MissionRun, PumpStation, Nests"] --> sites["map_view::sites<br/>(read only)"]
  mission["mission::hud<br/>waypoint"] --> view["Demo::map_view<br/>MapView"]
  sites --> view
  focus["focus Transform<br/>position, heading"] --> view
  tex --> view
  view --> screen["fate_ui::map::MapScreen<br/>pan, zoom, legend"]
  sites --> blips["Demo::site_blips<br/>BlipKind::Site"] --> radar["HUD radar"]
```

- **`fate_ui::map`.** This holds the screen: `MarkerKind`, `Marker`, `MapView`, and `MapScreen`, which tracks the centre and zoom and turns world points into screen points and back. Like the rest of `fate-ui`, it never reads the ECS. `marker()` draws one marker, and the radar uses it for `BlipKind::Site`.
- **`map_view.rs`.** This is shared by both clients, like `demo.rs`. `sites(&World)` reads the markers with `try_query` and resources, and writes nothing. `Chart` draws the terrain from the generator, a time budget of rows each frame. Every position is in absolute world metres (the floating origin added back), so the map does not move when the origin shifts.
- **`GameUi`.** `begin` asks for the map when Map is pressed and Inventory is not (M), or when Map is held long (View, which is both). `end` opens it centred on the vehicle, steps the chart, registers the finished image once per world seed, and draws the screen. While the map is open, the game gets a neutral input frame, as with the menus. `open_screen("map")` and `?menu=map` open it for captures.
- **Goldens.** The map and the radar's site blips only read the world, so no sim golden moves. The `visual` references have no HUD, so they do not move either.

Captures: `fate-client-native --map-capture <dir>`, and `node scripts/map-web.mjs <dir>` against a served dev build.

## Feedback note

F8 (`Action::Feedback`) opens the playtest feedback note (FATE-116, `fate_ui::feedback`). While it is open:

- `GameUi::key` routes keys to it instead of the game: Enter saves, Esc cancels, Backspace deletes.
- The clients pass typed characters to `GameUi::text`.
- The game gets neutral input.

On Enter, the note is handed to the client in `Requests::feedback` at the end of a frame with no note box on it, so that frame is the screenshot.

- **Native** writes `<save dir>/feedback/<UTC date-time>/` with:
    - `note.txt`;
    - `screenshot.png`, from `Renderer::capture`;
    - `session.fateinputs.ron`, the play-mode `InputLog`, which `fate-sim-run --inputs` replays;
    - `info.txt`: build, scene, tick, renderer, system.
- **The web** downloads the same as three files. The screenshot is a canvas data URL, taken in the same task as the frame.

How players use it: [Playtest](../guides/playtest.md#send-feedback).

## Drawing

`fate-render` draws egui's primitives in the present pass, after the overlay. Its `UiPainter`:

- one pipeline with premultiplied-alpha blending;
- a uniform: screen size in points, plus a flag for whether the target encodes sRGB;
- streamed vertex and index buffers;
- one scissor rectangle per primitive;
- egui's textures (the font atlas) uploaded from `TexturesDelta` and freed when egui says;
- our own images (icons, the panel grain, the silhouette) registered with `register_ui_image` and updated with `update_ui_image`. These are premultiplied on upload and sampled with a repeating sampler.

egui blends in gamma space: its vertex colours and font atlas are premultiplied sRGB values. So the painter uploads textures as plain `Rgba8Unorm`, multiplies colour by texture in gamma space, and converts only at the end, depending on the target:

$$
c_{out} =
\begin{cases}
c_\gamma & \text{non-sRGB target (WebGL2 canvas)} \\
\operatorname{srgb\_to\_linear}(c_\gamma) & \text{sRGB target (native, WebGPU)}
\end{cases}
\qquad c_\gamma = c_{vertex} \cdot c_{texture}
$$

On an sRGB target the hardware encodes the linear value back on write, so an opaque pixel equals \(c_\gamma\) on every backend.

Translucent shapes differ by backend. The hardware blends in the target's space, which is linear on an sRGB target and gamma on the WebGL2 canvas. A dark translucent panel therefore looks a little lighter on native and WebGPU than egui intends.

**Worked example.** A panel `#0A0F16` (red channel 0.039 in gamma, 0.003 linear) at alpha 0.78 lies over a bright sky of 0.80 in gamma (0.604 linear):

$$
\text{gamma blend: } 0.78 \cdot 0.039 + 0.22 \cdot 0.80 = 0.206
\qquad
\text{linear blend: } 0.78 \cdot 0.003 + 0.22 \cdot 0.604 = 0.135_{lin} \to 0.40_\gamma
$$

The theme's panel alpha (0.78, up from 0.62) and the menus' darker list column were tuned on native, the lighter case. On WebGL2 the same panels come out darker, which only helps contrast. The WebGPU and WebGL2 screenshots in [UI and HUD design](../design/ui-hud.md#browsers) show the difference is small in practice.

## Theme and icons

Colours, type sizes, margins and the grain come from `data/ui_theme.ron`; see the [palette](../design/ui-hud.md#palette).

- **Type.** Inter (OFL-1.1, `assets/fonts/`) in two weights. Labels are uppercase and letter-spaced.
- **Panels.** Translucent `#0A0F16` with a thin cyan rule and chamfered corners. A procedural grain texture (`assets/ui/panel_grain.png`, 256², tileable, written by docs-gen; the clients make the same pixels at start-up with `fate_core::grain`) lies over them at 7 % opacity.
- **Text.** Free-floating text has a soft drop shadow, so it reads over bright sky.

Icons come from the image worker as white glyphs, on opaque black (art
batch 01 rounds 1 and 2) or on transparency (rounds 3 to 5: white line art,
corner RGBA 255,255,255,0). The pipeline from art to the clients:

```mermaid
flowchart LR
  art["batch-01/<id>.png<br/>+ <id>.prompt.md"] --> imp["fate-tools icon-import<br/>alpha = luminance, area resize"]
  list["data/icons.ron<br/>ids, kinds, sizes"] --> imp
  imp --> assets["assets/icons/<kind>/<name>.png<br/>+ prompt, CREDITS rows"]
  assets --> dg["fate-tools docs-gen"]
  list --> dg
  dg --> sheets["docs/assets/icons/<kind>.png<br/>contact sheets"]
  dg --> table["crates/client/src/icons.rs<br/>include_bytes table"]
  dg --> ref["reference/icons.md table"]
```

- **Coverage.** The glyphs are white, so a pixel's coverage is its luminance $L$ times its alpha $A$, with the bottom and top 3 % of luminance clipped (keying out noise and making white solid):

    $$
    c = \operatorname{clamp}\!\left(\frac{L - 0.03}{0.94},\ 0,\ 1\right) A
    $$

    On black, $A = 1$ and the luminance carries the glyph; on transparency, $L = 1$ and the alpha does. Import then area-averages $c$ down to the kind's size. Area averaging is exact for coverage; `area_resize_keeps_coverage` checks it at non-integer ratios too, and `true_alpha_and_black_backgrounds_import_alike` checks that the two formats give the same icon.

    !!! example "Worked example: one anti-aliased edge pixel"
        On black, a half-lit grey pixel has $L = 0.5$, $A = 1$: $c = (0.5 - 0.03)/0.94 \times 1 = 0.50$. On transparency, the same edge is white at half alpha, $L = 1$, $A = 0.5$: $c = 1 \times 0.5 = 0.50$. Both import as alpha 128.

    ![Round 3's part icons, white on a dark panel and dark on a light one](../assets/img/fate-112/round3-panels.png)

    *The 11 round-3 part icons (true alpha) after import: white on the HUD's panel colour, and tinted dark on a light panel. In the garage (below), engine, transmission, suspension, tyres, armour and power cell now show their icons.*

    ![The garage's drivetrain column with the new icons](../assets/img/fate-112/round3-garage.jpg)

    ![Rounds 4 and 5: ten material icons and three HUD glyphs, white on a dark panel and dark on a light one](../assets/img/fate-112/round4-5-panels.png)

    *Rounds 4 and 5 (13 icons, true alpha): copper wire, glass, dirt, rock, sand, copper ore, bauxite, lithium brine, silica sand and rare earth, then `hud.objective`, `hud.scavenge` and `hud.charge`. The HUD does not draw those three yet: the objective marker uses `hud.waypoint`, and scavenging and charge have no glyph slot.*

    ![The inventory tab with every material icon](../assets/img/fate-112/round4-5-inventory.jpg)

    *The inventory after the import: every material shows its icon. Polymer has no art and shows the placeholder.*
- **Material icons come from the material data.** Each material in `data/materials_items.ron` names its icon id (`icon: "material.rock"` for `mat.stone`), and the inventory draws that. A test checks that every material icon in `data/icons.ron` is the icon of some material: building the id from the material's name had left `mat.stone`, `mat.iron_ore`, `mat.copper_ore` and `mat.bauxite` on the placeholder.
- **Missing icons.** An icon that hasn't arrived shows a placeholder glyph in the HUD and a dashed tile on its [contact sheet](../reference/icons.md).
- **Checks.** docs-gen `--check` fails when the sheets, the grain or the client table are stale.
