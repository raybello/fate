# Playtest QA: Phase 2

A QA pass of the Phase 2 playtest build before the owner plays it (FATE-53). It follows the [Playtest](playtest.md) guide, item by item, and logs every bug, crash, confusing prompt and placeholder found, each with a capture and the steps to see it. Small fixes have their own PRs. Bigger items are listed for Tiny with a severity.

!!! summary "Where it stands"
    - **Build:** `main` at 73b3b29 (29 December 2026), the native client (`--release`, Metal on an Apple M1) and the web client (`scripts/web-build.sh --dev`, Playwright's headless Chromium shell with WebGPU).
    - **No crash** in any scene or mission. Both missions' autoplays run to the end: Mission 1 in 200 s, Mission 2 in about 335 s.
    - **13 findings:** 1 high (fixed by #182), 2 medium, 10 low. Two low ones are fixed in #186 and #187; the rest are listed for Tiny under [For Tiny](#for-tiny).
    - **Not covered here:** live feel (steering, braking, camera), a gamepad, the power cell run flat and the grid point (no scene sets them up), and the workbench screen (PR 177 is not merged). These are for the owner's playtest.

## How it was run

No one played live. Every check is scripted or an autoplay, captured headless:

| What | How |
| --- | --- |
| Title menu | `fate-client-native --playtest --save-dir <empty> --screenshot …`; the web build at `?playtest=1` in headless Chromium (Playwright), a fresh profile |
| Mission 1, Mission 2 | `--scene test.m1.autoplay` and `test.m2.autoplay` with `--record`, a still every 10 s or 15 s |
| Scavenging, crafting, the crane | Mission 1's autoplay |
| Digging, pipes, pumps, the hold, drones | Mission 2's autoplay |
| Garage roster, repair, the pad | `--roster-capture`, `--repair-capture`, `--garage-capture`, `--pad-capture` |
| Wreck, spark, loaner | `--scene test.wreck.wall` and `test.garage.loaner`, screenshots at fixed frames |
| Caves, tunnel, crater, dig | `test.caves`, `test.tunnel.drive`, `test.dig.drive` |
| Drone fights, Storm Host, EMP | `test.hollow.gunfight`, `test.abilities.storm_host`, `test.abilities.emp`, native and web |
| Menus | `--menu-screen pause`, `inventory`, `workbench`, `garage` |

Mission 1 continuing into Mission 2, and the browser reload between them, are not re-run here: #158's test and captures cover them.

## Findings

| # | Severity | Where | Finding | Status |
| --- | --- | --- | --- | --- |
| 1 | high | Web (WebGPU) | Storm Host's strike effect drops whole frames | Fixed by #182; recheck on `main` after it merges |
| 2 | medium | Mission 2, excavator | After possessing the excavator, the camera sits inside it | Open: for Tiny |
| 3 | medium | Garage roster | Stat labels are hard to read | Open: for Tiny |
| 4 | low | Title | A new profile reads Continue, not New game | Fixed in #187 |
| 5 | low | Test scenes | Every test scene shows Mission 1's objective | Fixed in #186 |
| 6 | low | Garage roster, Repair | "not repairable" gives no reason | Open: for Tiny |
| 7 | low | HUD, possessing a machine | The weapon block shows the pickup's mounts | Open: for Tiny |
| 8 | low | HUD | The radar is an empty grey disc | Open: placeholder |
| 9 | low | Mission 1 | The world is still greybox | Open: placeholder |
| 10 | low | Mission 1 | About 80 s of driving with nothing on screen | Open: pacing |
| 11 | low | `test.camp`, `test.dig.drive` | The ground is flat turquoise | Open: for Tiny |
| 12 | low | Pause menu | No Workbench row | Known; PR 177 |
| 13 | low | Every launch, terminal | A wall of bevy schedule warnings | Open: tooling |

### 1. Storm Host's strike effect drops frames on the web (high, fixed by #182)

![Storm Host on the web: the Super, then the strikes not drawn](../assets/img/fate-53/qa/web-storm-host.jpg)

**Steps:** build the web client, open `?scene=test.abilities.storm_host&menu=none` in Chrome with WebGPU, and watch the console.

The `crimson-slash-hit` shaders (the StormStrike effect, #163) call `textureSample` inside a branch on a varying, so WebGPU rejects them: "'textureSample' must only be called from uniform control flow" in `0.frag`, `1.frag` and `2.frag`. The pipeline is invalid, and each frame that draws a strike loses its whole command buffer ("Invalid CommandBuffer 'frame'", 17 times in one Super). The screen holds the last good frame, so the Super stutters and the strike never shows. Native Metal and WebGL don't enforce the rule, so CI and the native captures missed it.

**Fix:** #182 moves the samples into uniform control flow and adds `crates/render/tests/vfx_shaders.rs`, which checks all 149 VFX shaders. A follow-up: `tools/vfx-port`'s own `uniform::check` traces `fwidth` and `dpdx` but not `textureSample`. If it still skips it after #182, a new port can bring the bug back.

### 2. The camera sits inside the excavator (medium)

![Mission 2, 12 s to 36 s: the excavator from the pickup, then the camera inside the excavator](../assets/img/fate-53/qa/excavator-camera.jpg)

**Steps:** play Mission 2 (or `test.m2.autoplay`), possess the excavator, and start digging.

For about 20 s (20 s to 45 s into the autoplay) the chase camera is inside the excavator's house. The player sees a dark close-up of its body, not the bucket or the channel. It clears once the machine turns. The chase camera keeps the scene's distance and height (`ChaseCamera`, set per scene in `Demo`) when the focus moves to a possessed machine, and those are sized for the pickup. Its collision sweep tests only the terrain, so it never pulls back out of the machine's own body.

**Suggested fix (bigger than an hour):** a chase distance and height per machine, taken from its size or set in its data, applied when possession moves the focus.

### 3. Garage roster stat labels are hard to read (medium)

![The roster's detail panel: grey labels on a grey panel over a bright sky](../assets/img/fate-53/qa/roster-contrast.jpg)

**Steps:** open the garage at the camp pad (or `--repair-capture`) and look at the detail panel.

The stat labels (Condition, Top speed, Handling, Traction, Durability), the section headings and the disabled actions are dark grey on a translucent grey panel. Over a bright sky the panel is light, so they almost vanish. The values on the right read fine.

### 4. A new profile reads Continue (low, fixed in #187)

![Before: Continue on a new profile; after: New game](../assets/img/fate-53/qa/title-new-game.jpg)

**Steps:** start the playtest build with an empty save folder (or a fresh browser profile).

The first title row came from `demo_data()`'s `can_continue`, which is always true. Both clients now set it from whether a save was loaded.

### 5. Test scenes show Mission 1's objective (low, fixed in #186)

![test.caves: before with the stray objective, after without](../assets/img/fate-53/qa/test-scene-objective.jpg)

**Steps:** open any test scene the guide suggests (`test.caves`, `test.wreck.wall`, `test.hollow.gunfight`).

The HUD started every scene with a placeholder objective, *First Host · Drive to the gas station*. `test.camp` shows *First Host · Mission complete*, from its finished Mission 1 state, which is correct.

### 6. "not repairable" gives no reason (low)

**Steps:** open Repair on Old Faithful (capture 3 above).

The bill lists *Rusted inline-4: not repairable*. It doesn't say why: there is no recipe, or no pattern. A player may think repair is broken. A short reason would fix it, such as "no recipe" or "needs a pattern".

### 7. The weapon block shows the pickup's mounts in a machine (low)

**Steps:** possess the excavator (capture 2, the lower frames).

The HUD's weapon block still lists *BED H* and *HOOD L · EMPTY* while you drive the excavator, which has no mounts.

### 8. The radar is an empty grey disc (low, placeholder)

![Mission 1 at 50 s: the grey radar, the white gas station](../assets/img/fate-53/qa/m1-greybox-minimap.jpg)

The top-left disc shows only the heading arrow and, in a mission, the waypoint blip. No roads or terrain. Players read it as a broken minimap. The playtest guide's known issues say there is no map screen; it could also say the disc is a radar.

### 9. The world is still greybox (low, placeholder)

The gas station is two white boxes, and most of the map is flat green with grey roads (capture 8). Fine for the systems, but the owner should know before playing. The guide's known issues don't mention it.

### 10. About 80 s of driving with nothing on screen (low, pacing)

![Mission 1's autoplay, a still every 10 s](../assets/img/fate-53/qa/m1-autoplay-sheet.jpg)

From the ford to the settlement site (70 s to 150 s of the autoplay), eight stills in a row are the pickup on an empty dirt road. A live player drives it in about the same time. It's a long stretch with nothing to do.

### 11. The ground in `test.camp` and `test.dig.drive` is flat turquoise (low)

![test.camp with water (left) and with --no-water (right): the same turquoise ground](../assets/img/fate-53/qa/test-camp-ground.jpg)

**Steps:** `--scene test.camp` or `test.dig.drive`.

The terrain there is a flat pale turquoise, not grass; `--no-water` shows it is the ground itself, not the river. Mission 2's camp, in the generated world, is green. It's a test-scene look, but the guide sends players to these scenes.

### 12. No Workbench row in the pause menu (low, known)

Already in the guide's known issues. PR 177 adds the workbench screen; recheck it here after it merges.

### 13. A wall of bevy schedule warnings at every launch (low, tooling)

**Steps:** run `fate-client-native` from a terminal.

Each launch prints a bevy `WARN`, *hierarchy contains redundant edge(s)*, followed by about 30 lines: systems in `FixedUpdate` sets that are also put directly in `FixedUpdate`. Harmless, but the terminal is where playtesters on desktop see errors, so it hides real ones.

## What worked

- Both missions play through on their autoplays, every beat in order, with no crash and no stuck state.

    ![Mission 2's autoplay, a still every 15 s: the dig, the pipes, the hold at the pumps](../assets/img/fate-53/qa/m2-autoplay-sheet.jpg)

- The title, the pause menu, the inventory, the garage parts screen, the roster, Repair's bill and confirm, and the pad's bay door all render and read as the guide says (apart from 3, 6 and 7).
- The wreck in `test.wreck.wall`, the spark and the scrap loaner in `test.garage.loaner` work.
- The cave opening in `test.caves`, the drone gunfight, Storm Host and the EMP work on native.
- The web client builds and runs the title and the test scenes in headless Chromium, apart from 1.

## Workbench recheck (main 6fd0d76)

The workbench (FATE-136, PR 177) merged after this pass, so it was rechecked on main at 6fd0d76.

- `--workbench-capture` runs clean: the offer, the perk choice (Hardened), and "Made 1 × Uncommon Armour sheet (Hardened)".
- In play, there are two ways to open it: tap Interact at a workbench prop (in the camp, Mission 1 and Mission 2), or press the Surge key on the garage's parts screen.
- The pause menu has no Workbench row (Resume, Inventory, Garage, Settings, Quit to title). This is as designed, since the bench is a place in the world, but the guide should say how to reach it.
- The guide's known issue "No workbench screen yet" (`docs/guides/playtest.md`) is now stale. It should be replaced with the two ways in. This is left for the gate-evidence pass, so that the open guide PR (#197) doesn't conflict.

    ![The workbench on main: the offer, the perk choice and the made part](../assets/img/fate-53/qa/workbench-recheck-sheet.jpg)

## For Tiny

The bigger items, by severity:

| # | Severity | Item | Size |
| --- | --- | --- | --- |
| 1 | high | `tools/vfx-port` `uniform::check` should cover `textureSample`, once #182 merges, if it doesn't already | small |
| 2 | medium | A chase camera per possessed machine (the excavator) | half a day |
| 3 | medium | Contrast of the roster's labels and headings | an hour or two, needs a look from the UI owner |
| 6, 7 | low | The repair reason; the weapon block in machines | small each |
| 8, 9, 10 | low | Placeholders and pacing: a note in the guide's known issues | small |
| 11 | low | The test terrain's colour | small |
| 13 | low | The schedule's redundant edges | small |

Media from this pass (the full autoplay videos) are not committed. The stills above are from them.
