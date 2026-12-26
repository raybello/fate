# ui

**Role:** `fate-ui` turns devices into actions and draws the HUD and menus (FATE-38). It depends only on `core`, as the [dependency rules](overview.md#dependency-rules) require. The clients feed it events and hand its output to the renderer. The game never sees a key, only `InputFrame`s and `UiEvent`s.

??? warning "Differences from Plane (spec 06b §18, FATE-38)"
    - **No egui-wgpu.** egui-wgpu 0.38 targets wgpu 30 and Fate is on wgpu 31, so `fate-render` has its own egui painter (`crates/render/src/gpu/ui.rs`, about 300 lines). See [Drawing](#drawing).
    - **More HUD than §18 lists.** The lead's FATE-38 scope adds an original combat HUD in the genre's conventions: a radar, weapons, abilities, a boss bar, hit numbers and a kill feed. Combat values are representative until the combat items land. The look and the conventions per screen are in [UI and HUD design](../design/ui-hud.md).
    - **Extra actions.** Weapons 1/2/3, next and previous weapon, fire, two abilities and a super are bound and drawn. Gamepad `North` (Y) switches weapon on a tap and possesses on a hold.
    - **Map** is bound (M; holding View) but there is no map screen yet.
    - **Inventory, workbench and garage** show representative data until FATE-33 and FATE-34 merge. The screens, navigation and stat-diff preview are done; FATE-111 builds the full garage on them.
    - **Credits** are read from `assets/CREDITS.md` at compile time (FATE-96's table), not from a separate file.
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
2. Calls `GameUi::begin(dt, forward_speed)`. It derives the actions, opens the pause menu or inventory, and returns the frame's `InputFrame`. While a menu is open the frame is neutral.
3. Runs the demo: the frame goes into the `LiveInput` resource, which a `FixedPreUpdate` system copies into the sim's `CurrentInputs`.
4. Calls `GameUi::end(renderer, frame, demo)`. It builds the `HudState` from the game, runs one egui pass for the HUD and menus, applies the menu events, tessellates, and puts the primitives in the `Frame`.

The UI code shared by the clients (`crates/client-web/src/game_ui.rs`) is compiled into both, like `demo.rs`. Each client only translates its own events (`main.rs`, `web.rs`).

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
| Radar and objective | Blips relative to the vehicle's heading; objective title and step |
| Compass and waypoint | Heading; waypoint bearing and distance |
| Boss or elite bar | Name, health, phase ticks |
| Crosshair and hit numbers | Floating damage values that rise and fade |
| Weapons, super and abilities | Icon, magazine and reserve; charge rings |
| Feed and toasts | Event lines that fade; pickup toasts |
| Integrity | Total health, shield, one segment per visible part, damaged-part list |
| Damage silhouette | The vehicle from above, each part tinted by health |
| Readouts | Speed, gear, rpm, charge and heat bars (heat scaled by `heat_full`) |
| Prompt | Possess or scavenge: verb, target, button, hold ring, cooldown |

The live values come from `Demo::hud`:

- the drivetrain telemetry (rpm, gear, charge, heat, limp);
- `PartHealth` and `PartSlot` per part;
- the assembly's node per part, for the silhouette.

`hud::demo_state(t)` gives representative values for screenshots (`--hud demo`, `?hud=demo`).

**Damage silhouette.** `tools/blender/topdown_pickup.py` renders `pickup.glb` from above in headless Blender. It writes a white silhouette and a regions mask with one flat colour per part node, with no anti-aliasing or dither, plus the colour table (`assets/ui/vehicle_topdown_pickup_regions.ron`). `fate_ui::silhouette` reduces the mask once to a 128 × 256 map of part indices. When part health changes, it repaints the map: white when whole, through heat orange to red, faint when broken off, with dark seams where parts meet. The client uploads the result as the `vehicle.damage` image. The test `the_regions_mask_holds_only_table_colours` checks that every mask pixel is a table colour, the front is at the top and the left is on the left.

**Cost.** Measured natively with `--stats` (1600 × 900, the full demo HUD), `begin` plus `end` take **0.17 ms median and 0.47 ms p95** of CPU per frame. The full controls menu takes 0.18 and 0.58 ms. The budget is 1 ms.

## Menus

`MenuState` is a stack of screens: title, pause, settings (graphics, audio, controls), inventory, workbench, garage and credits.

- Each screen is a list of rows: action, toggle, slider, choice, rebind, item, recipe, fit option or info.
- One focus index works for every input: arrows or D-pad or stick move it, Enter or Ⓐ selects, ← → adjust, and Esc or Ⓑ goes back.
- The mouse hovers and clicks rows through egui `Area`s.
- Long lists scroll to keep the focus visible, with a scroll track.
- A dark column behind the list keeps text readable over any scene.
- The garage shows the vehicle's stats beside the list, with the focused option's change in green or red.

Menus emit `UiEvent`s:

- `Settings(s)`: the client saves and applies the preset.
- `BeginRebind`
- `Play`, `Resume`, `QuitToTitle`, `Quit`
- `Craft`
- `Fit`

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
- **Panels.** Translucent `#0A0F16` with a thin cyan rule and chamfered corners. A procedural grain texture (`assets/ui/panel_grain.png`, 256², tileable, generated by docs-gen) lies over them at 7 % opacity.
- **Text.** Free-floating text has a soft drop shadow, so it reads over bright sky.

Icons come from the image worker as white glyphs on black. The pipeline from art to the clients:

```mermaid
flowchart LR
  art["batch-01/<id>.png<br/>+ <id>.prompt.md"] --> imp["fate-tools icon-import<br/>alpha = luminance, area resize"]
  list["data/icons.ron<br/>ids, kinds, sizes"] --> imp
  imp --> assets["assets/icons/<kind>/<name>.png<br/>+ prompt, CREDITS rows"]
  assets --> dg["fate-tools docs-gen"]
  list --> dg
  dg --> sheets["docs/assets/icons/<kind>.png<br/>contact sheets"]
  dg --> table["crates/client-web/src/icons.rs<br/>include_bytes table"]
  dg --> ref["reference/icons.md table"]
```

- **Coverage.** The glyphs are white, so a pixel's luminance is its coverage. Import clips the bottom and top 3 % (keying out noise and making white solid), then area-averages down to the kind's size. Area averaging is exact for coverage; `area_resize_keeps_coverage` checks it at non-integer ratios too.
- **Missing icons.** An icon that hasn't arrived shows a placeholder glyph in the HUD and a dashed tile on its [contact sheet](../reference/icons.md).
- **Checks.** docs-gen `--check` fails when the sheets, the grain or the client table are stale.
