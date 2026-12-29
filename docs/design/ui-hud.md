# UI and HUD

Fate's HUD and menus (FATE-38) are original. They follow the conventions players already know from vehicle and looter-shooter games, so nothing needs explaining: the radar top-left, weapons bottom-left, speed bottom-right, the boss bar top-centre. The look is our own, from the alien-tech palette:

- Inter (an open-licence neo-grotesk);
- thin-ruled translucent panels with chamfered corners and a faint grain;
- rarity colours;
- icons made for Fate.

Each screen below lists the conventions it uses. How it is built: [ui architecture](../architecture/ui.md). Bindings: [Controls](../guides/controls.md).

??? warning "Differences from Plane (spec 06b §18, FATE-38)"
    - The HUD carries a full combat layer (radar, weapons, abilities, super, boss bar, hit numbers, feed) beyond §18's driving list, by the lead's FATE-38 scope. Its values are representative until the combat items land; the driving values (speed, gear, rpm, charge, heat, part health) are live.
    - The damage silhouette is the real vehicle seen from above, rendered from `pickup.glb` in Blender, not a drawn outline.
    - The workbench menu shows representative data. The inventory and the garage are one full screen since FATE-111: see [Inventory and garage](ui-inventory.md).

## HUD

![HUD at noon](../assets/img/ui/hud.jpg)

The representative values (`--hud demo`) at noon in the Dead Town, native at 1600 × 900. Below, the same at dusk.

![HUD at dusk](../assets/img/ui/hud-dusk.jpg)

### Layout

```text
┌──────────────────────────────────────────────────────────────────────────┐
│ ◉ radar              ─── N ──── NE ─── compass + waypoint                │
│ OBJECTIVE            ████████████░░░░  boss / elite bar                   │
│ step text                                                                 │
│                                                              + toasts     │
│                               ⌖ crosshair, hit numbers       + toasts     │
│                                                                           │
│ feed / event log                                                          │
│ ⬡ super  ⬡ ⬡ ⬡ abilities         [ HOLD POSSESS ]                         │
│ ┌ primary ── 42 / 380 ┐        INTEGRITY ▬▬▬▬▬ 74%    ┌▣┐ ┌ 70 KM/H   3 ┐ │
│ └ special ┘└ heavy ┘           ▭▭ ▭▭ ▭▭ ▭ segments    │ │ │ RPM ▬▬▬      │ │
│                                [DAMAGE list]          └▣┘ └ CHARGE HEAT ┘ │
└──────────────────────────────────────────────────────────────────────────┘
```

| Region | What | Conventions it uses |
| --- | --- | --- |
| Top-left | Radar; the objective tracker under it | Radar minimap top-left; north tick; blips by kind (enemy red, ally cyan, salvage orange, objective diamond; the [map's](ui-map.md) site markers as their icons, FATE-146); objective title with its current step underneath |
| Top-centre | Compass strip with waypoint and distance; boss or elite bar | Heading tape at the top edge; waypoint pin with metres; boss name above a wide bar with phase ticks |
| Centre | Crosshair; hit numbers | Small neutral reticle; damage numbers rise and fade, crits larger |
| Right edge | Pickup toasts | Short-lived "+ item" cards stacking on the right |
| Bottom-left | Feed; super; three abilities; the vehicle's weapon mounts | Kill feed and event log above the loadout; super as the largest charge ring; abilities as smaller hexes with cooldown fill; one card per weapon mount the current vehicle has (FATE-109), labelled as in its file (`HOOD L`, `BED H`, `ROOF M`): the first large with magazine large and reserve small, the rest side by side below, an empty mount reading EMPTY; a vehicle with no mounts shows none; switched with 1, 2 and 3, the wheel, or Y |
| Bottom-centre | Possession or scavenge prompt; vehicle integrity and shield | Context prompt with button glyph and a hold ring; health bar segmented per part, shield bar over it; damaged-part list while hit |
| Bottom-right | Damage silhouette; speed, gear, rpm, charge, heat | Vehicle silhouette coloured by part health; big speed with unit; gear in a box; thin bars that turn red near their limits (redline, empty cell, overheating) |

**In play** (`--play`, live values from the sim): on the test plane, all parts whole.

![HUD in play](../assets/img/ui/play.jpg)

### Weapon block (FATE-49)

The bottom-left block shows only the mounts the vehicle has, labelled as in
its file (`HOOD L`, `BED H`). While the alien is in a machine (the
excavator, a pump, the forklift) the block is the machine's, and machines
have no mounts, so it hides; the home vehicle's mounts come back on the
jump home (FATE-53 playtest QA, finding 7). The active weapon (Weapon next cycles it) takes
the large slot; the rest follow in mount order. A slot with a gun shows its
live state from `fate_game::weapons::Armaments`:

| State | Shown |
| --- | --- |
| Firing or ready | rounds left (large: `84 / 120`), and the heat bar along the bottom |
| Waiting to cool | a thin bar above the heat that shrinks over the cooling delay |
| Overheated | **OVERHEAT** in the danger colour; the bar turns red and drains with the lock |
| Reloading | **RELOAD** with its progress |
| A bare mount or an empty one | the mount glyph, or **EMPTY** |

The gun cools only when it is not firing, and only after a delay (Tiny's
heat rule; `cool_delay_s` 0.3 s and `heat_dissipation_per_s` in
`data/weapons/mg.ron`). So the bar holds at its level while the trigger is
down, and the thin bar shows how long until it starts to fall. Overheating
past `heat_capacity` (100) locks the gun for `overheat_lock_s` (2 s).

| Live (`test.weapons.mg`) | Every state (`--hud demo`) |
| --- | --- |
| ![Hood gun firing: 100 / 120 and the heat bar](../assets/img/fate-49/mg-hud.jpg) | ![Heat with the cooling wait, overheat and reload](../assets/img/fate-49/hud-weapon-states.jpg) |

The HUD's glyphs from art round 5 are in: `hud.objective` is the compass's
objective marker (it falls back to `hud.waypoint`), `hud.scavenge` sits in
the scavenge ring, and `hud.charge` marks the power cell's charge row.

### Glyphs (FATE-112 batch 01)

The last five batch 01 icons complete the set (49 of 49). They are
generated with Codex image generation, and `fate-tools icon-import` imports
them like the rest:

- `hud.heat` sits on the HEAT row, beside `hud.charge` on the CHARGE row;
- `hud.ally` and `hud.enemy` are the radar blips, tinted cyan and red (a dot
  until the texture loads);
- `hud.boss` heads the boss bar (`hud.elite` for elites);
- `perk.generic` sits in each perk cell of the part detail, above the
  perk's initials.

| Radar: enemies and an ally | Readouts: charge and heat | Boss bar |
| --- | --- | --- |
| ![Radar blips](../assets/img/fate-112/batch01-radar.jpg) | ![Readouts](../assets/img/fate-112/batch01-readout.jpg) | ![Boss bar](../assets/img/fate-112/batch01-boss.jpg) |

### Glyphs (FATE-112 batch 02)

Batch 02 adds 52 icons, all white on alpha:
- 12 higher-tier materials and 5 weapon perks;
- 3 MG variants: Blender renders of the in-game guns, because Codex refused weapon images;
- 4 core chip slots and 6 chip stats;
- 2 utilities and a project;
- 6 map markers, 5 status badges, 3 Mission 2 objectives and 5 rarity badges.

Eight new kinds hold the new families: `chip`, `stat`, `utility`, `project`, `status`, `objective` and `rarity` at 64 px, and `map` at 48 px.

Wired now:
- **Materials** show in the inventory and recipes (from `MaterialDef.icon`).
- **MG variants** show on their part cards: `weapon.mg_light_rapid` uses `weapon.mg_rapid`, and so on.
- **Weapon perks:** a perk cell shows `perk.<name>` (for example `perk.fluted_bore`) and falls back to `perk.generic`.
- **Rarity badges** sit on the part tiles and in the part detail, beside the rarity.
- **Status badges** sit on the roster cards: wrecked, broken down and loaner.
- **The overheat lock badge** sits beside OVERHEAT in the weapon block.

Not wired yet (no screen to put them on): the `chip.*` and `stat.*` glyphs (the core chip screen, FATE-51 part 2), `utility.*` and `project.water_works` (a camp screen), the `map.*` markers (a map), the `objective.*` glyphs (the Mission 2 HUD), and `status.spark` (FATE-46).

| Garage: the Heavy MG's icon | Roster: the wrecked badge | Weapon block: the overheat lock |
| --- | --- | --- |
| ![Garage](../assets/img/fate-112/batch02-garage.jpg) | ![Roster](../assets/img/fate-112/batch02-roster.jpg) | ![Overheat](../assets/img/fate-112/batch02-hud.jpg) |

### Damage silhouette

![Silhouette and regions mask](../assets/img/ui/topdown-pickup.png)

The pickup rendered from above (left). The regions mask (right) gives each part node one flat colour. The HUD tints each region by that part's health:

- white when whole;
- orange at half;
- red when nearly gone;
- faint when broken off.

Seams between parts are darkened so each part reads separately.

| Health \(h\) | Colour |
| --- | --- |
| \(h \ge 0.5\) | blend from heat orange (0.5) to text white (1.0) |
| \(0 < h < 0.5\) | blend from danger red (0) to heat orange (0.5) |
| \(h = 0\) (broken off) | danger red at 25 % opacity |

## Menus

The menus share one layout:

- the title top-left;
- a list of rows on a dark column;
- the focused row in a ruled panel with a cyan edge;
- values right-aligned;
- button hints at the bottom.

Everything works with a mouse, a keyboard or a gamepad alone.

| Screen | Conventions it uses |
| --- | --- |
| Title | The Fate wordmark (`logo_fate`, cyan fracture kept) over the generated backdrop of the ruined town (`title_bg`), its dark left third under the vertical list (Continue, Settings, Credits, Quit). The first row reads New game when no save was loaded (a new profile). Playtest builds add a row per mission from `data/playtest.ron` under Continue (Mission 1, Mission 2; FATE-53), and Continue stays the focused default |
| Pause | Dims the game; Resume first; quick routes to the [inventory and garage screen](ui-inventory.md) |
| Settings | Tabs as the first rows (Graphics, Audio, Controls); sliders adjust with ← →; rebinding asks "press a key"; Esc cancels |
| Workbench | Recipe rows with have/need counts; missing inputs flagged |
| Credits | Read from the credits table (assembled from the `*.credit.md` row files): title, author, licence. Authors show by name, without their profile links, so a row with two authors (the crane's Randonavt and the magnet's C.U.V) fits |

=== "Title"
    ![Title](../assets/img/ui/menu-title.jpg)
=== "Pause"
    ![Pause](../assets/img/ui/menu-pause.jpg)
=== "Graphics"
    ![Graphics settings](../assets/img/ui/menu-graphics.jpg)
=== "Controls"
    ![Controls](../assets/img/ui/menu-controls.jpg)
=== "Workbench"
    ![Workbench](../assets/img/ui/menu-workbench.jpg)
=== "Credits"
    ![Credits](../assets/img/ui/menu-credits.jpg)

    The real table, rendered headless (FATE-116): the crane's row names both authors.

    ![Credits rows for the crane and Inter](../assets/img/fate-116/credits-crane.jpg)

## Palette

From `data/ui_theme.ron` (generated):

--8<-- "reference/generated/ui-palette.md"

**Type.** All type is Inter at 1080p sizes that scale with the window height:

| Role | Size |
| --- | --- |
| Small | 12 pt |
| Body | 15 pt |
| Labels (semibold, uppercase, tracked 1.6 pt) | 13 pt |
| Titles | 22 pt |
| Big numbers | 44 pt |

**Panels.** `#0A0F16` at 78 %, a 1 pt cyan rule at 40 %, 6 pt chamfers, and the grain at 7 %. Free-floating text has a soft shadow so it reads over bright sky. The garage and roster side columns over the 3D view are `#0A0F16` at 90 % (`scene_panel_alpha`), and the roster's labels and headings there use `text_dim_scene`: the UI blends in linear light, so over a white sky that is 5.0:1, above WCAG's 4.5:1 (the old 72 % with `text_dim` measured 1.7:1; playtest QA finding 3). Disabled actions stay dim.

**Rarity.** Common, Uncommon, Rare, Legendary and Exotic run from grey through green, blue and violet to amber, as players expect.

**Icons.** Every icon is a white glyph tinted by the UI: cyan when ready, dim when charging, rarity colours in the inventory. See the [contact sheets](../reference/icons.md).

## Browsers

The same HUD in Orca's Chromium pane at 1280 × 720 (`?hud=demo`). WebGPU is on the left, WebGL2 at dusk on the right.

| WebGPU | WebGL2 |
| --- | --- |
| ![WebGPU](../assets/img/ui/web-webgpu.jpg) | ![WebGL2](../assets/img/ui/web-webgl2.jpg) |

Play mode on the web (`?scene=smoke.pickup_art&play=1`): live values, the real icons and the damage silhouette. A click on the canvas captures the pointer.

![Play mode on the web](../assets/img/ui/web-play.jpg)

## HUD conventions (FATE-143)

Vehicle combat HUD elements follow established genre conventions for immediate readability while
keeping Fate's own original angular, chamfered alien-tech shapes, palette, Inter typography, and
proportions:

- **Camera and reticle framing (`data/aim.ron`)**: the chase camera sits low behind the vehicle so
  the vehicle fills the lower-centre third and the screen-centre reticle sits clearly above the
  cab roofline on the horizon ahead.
- **Per-weapon vector reticles (`data/reticles.ron`)**: crisp egui vector primitives per weapon
  class (plus derived exotic reticles via `base` inheritance), reacting to spread bloom, heat,
  reload progress, overheat lock, mount limits, slewing barrel offset, and enemy lock (danger red
  with a thin chamfered lock bracket).
- **World-space enemy nameplates**: compact, constant screen size above locked or recently
  damaged non-boss enemies — chamfered tier/elite badge on the left, name beside it, thin
  danger-red health bar underneath (lost health dimmed), lingering 1.5 s and playing an
  empty-and-fade animation on kill. Bosses stay on the top-centre boss bar.
- **Floating damage numbers**: anchored to the hit point, drifting up and fanning out
  horizontally so rapid fire never stacks into a pile; white for normal hits and larger heat
  colour for crits, fading in under a second.
- **Player vehicle bar**: stays low on screen out of the way of the reticle and nameplates.

| Before (driving height, native) | After (driving height, native) |
| --- | --- |
| ![Native before](../assets/img/fate-143/native-before-framing.png) | ![Native after](../assets/img/fate-143/native-after-framing.png) |

| Before (driving height, WebGPU) | After (driving height, WebGPU) |
| --- | --- |
| ![Web before](../assets/img/fate-143/web-before-framing.png) | ![Web after](../assets/img/fate-143/web-after-framing.png) |

| Hollow drone lock & nameplate (native) | Hollow drone lock & nameplate (WebGPU) |
| --- | --- |
| ![Native enemy lock](../assets/img/fate-143/native-enemy-lock.gif) | ![Web enemy lock](../assets/img/fate-143/web-enemy-lock.gif) |

### 1:1 Readability crops (1920 × 1080, no downscaling)

| State | Native (sky) | Native (ground) | WebGPU (sky) | WebGPU (ground) |
| --- | --- | --- | --- | --- |
| Idle | ![idle sky](../assets/img/fate-143/native-crop-idle-sky.png) | ![idle ground](../assets/img/fate-143/native-crop-idle-ground.png) | ![web idle sky](../assets/img/fate-143/web-crop-idle-sky.png) | ![web idle ground](../assets/img/fate-143/web-crop-idle-ground.png) |
| Enemy lock | ![lock sky](../assets/img/fate-143/native-crop-lock-sky.png) | ![lock ground](../assets/img/fate-143/native-crop-lock-ground.png) | ![web lock sky](../assets/img/fate-143/web-crop-lock-sky.png) | ![web lock ground](../assets/img/fate-143/web-crop-lock-ground.png) |
| Reloading | ![reload sky](../assets/img/fate-143/native-crop-reload-sky.png) | ![reload ground](../assets/img/fate-143/native-crop-reload-ground.png) | ![web reload sky](../assets/img/fate-143/web-crop-reload-sky.png) | ![web reload ground](../assets/img/fate-143/web-crop-reload-ground.png) |
| Overheat lock | ![overheat sky](../assets/img/fate-143/native-crop-overheat-sky.png) | ![overheat ground](../assets/img/fate-143/native-crop-overheat-ground.png) | ![web overheat sky](../assets/img/fate-143/web-crop-overheat-sky.png) | ![web overheat ground](../assets/img/fate-143/web-crop-overheat-ground.png) |
| Ballistic OOR | ![oor sky](../assets/img/fate-143/native-crop-oor-sky.png) | ![oor ground](../assets/img/fate-143/native-crop-oor-ground.png) | ![web oor sky](../assets/img/fate-143/web-crop-oor-sky.png) | ![web oor ground](../assets/img/fate-143/web-crop-oor-ground.png) |
| Nameplate + hits | ![np sky](../assets/img/fate-143/native-crop-nameplate-sky.png) | ![np ground](../assets/img/fate-143/native-crop-nameplate-ground.png) | ![web np sky](../assets/img/fate-143/web-crop-nameplate-sky.png) | ![web np ground](../assets/img/fate-143/web-crop-nameplate-ground.png) |

## Cost

0.17 ms median and 0.47 ms p95 of CPU per frame for input, HUD, menus and tessellation (native, 1600 × 900, full demo HUD). The budget is 1 ms.
