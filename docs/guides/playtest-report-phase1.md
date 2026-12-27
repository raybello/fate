# Playtest report: Phase 1, Mission 1 on the web

FATE-37 acceptance: Mission 1 "First Host" played by hand in the browser, on the hosted playtest build
(<https://raybello.github.io/fate/play/?playtest=1>) and then on local builds with the fixes below, on
27 December 2026. Keyboard and mouse, Orca's built-in browser (Chromium, WebGPU) on an Apple silicon Mac,
with Safari for a frame-rate check. The owner then played the fixed build and asked for the forklift
changes in rows 6 and 7.

![A playthrough in the browser](../assets/playtest/playthrough-web.gif){ width="480" }

*From the road checkpoint on a local build with the fixes: the respawn on the road, the crash into the
gas station (sparks, the damage silhouette turns orange) and the drive out across the grass to the dirt
road. One frame about every 0.7 s.*

## Findings

| # | Severity | Finding | Steps | Status |
| --- | --- | --- | --- | --- |
| 1 | Critical | A respawn at the gas station checkpoint put the truck inside the station, where it was torn apart. A wheel coming off then respawned it there again | Reach "The road out", reload the page | **Fixed here**: the craft and road checkpoints use a new area on the road beside the station (`gas_station_road`) |
| 2 | Critical | The client panicked on the first frame in every scene without a floating origin (`test.possess`, `smoke.pickup_art`, `world.spawn`, the `vfx.*` scenes), on the web and natively. It was a FATE-37 regression | Open `?scene=test.possess` | Fixed on main (dc7407e); #53 closed as a duplicate |
| 3 | High | The 25 s intro played behind the title menu, so players never saw it | Open the build and wait on the title | **Fixed here**: play mode does not step the scene while a menu (title, pause, garage) is open |
| 4 | High | The truck could wedge on the river bank or against a wall, revving at 0 km/h, with no way out short of a reload | Leave the ford into the river channel, reverse out at speed, try to drive | **Fixed here**: 8 s of throttle without moving shows a countdown hint, then respawns at the checkpoint |
| 5 | High | The ground was turquoise: chunks with a live collider were tinted (a debug view), which hid the dirt road | Any terrain scene | **Fixed here**: the tint is off in Mission 1 (the dig test scenes keep it) |
| 6 | High | The forklift's crate slid off at any movement, with no way to get it back | Possess the forklift, lift the crate, drive or turn | **Fixed here** (owner request): the crate moves with the forks while it rests on them, and holding E in the forklift puts a fallen crate back on the forks |
| 7 | Medium | The forklift's 20 s control limit and 30 s cooldown kept the player out of a tool they were using | Jump back to the truck, then try to possess the forklift again | **Fixed here** (owner request): the forklift has no limit and no cooldown; the pump and turret keep theirs |
| 8 | Medium | One held E ran two things: the second scavenge, then the craft straight away; the fit, then another scavenge | Hold E through the second scavenge | **Fixed here**: each mission action needs a fresh press, and the press that ran one does not start a scavenge |
| 9 | Medium | Nothing said when the truck was in scavenge range: at 18 m from the gas station E did nothing | Stop near the station and hold E | **Fixed here**: the hint says "In reach" or how many metres closer to drive |
| 10 | Medium | The pickup stays in first gear up to about 50 km/h on flat ground, and the heat bar turns red (no limp mode) | Hold W on the road; the headless autoplay shows gear 1 at 5,200 rpm the whole way | **Fixed in #70**: the upshift point follows the throttle |
| 11 | Medium | W while rolling backwards kept the gearbox in reverse and sped the truck up backwards (50 km/h) | Reverse at speed, then hold W | **Fixed in #66**: throttle against the travel brakes to a stop first, then the gearbox changes direction |
| 12 | Low | The chase camera clips into buildings and shows a grey screen | Drive against the gas station's shop | Fixed: the chase camera sweeps a sphere and pulls in ([clients](../architecture/clients.md#chase-camera-weapon-mounts-and-hidden-parts)) |
| 13 | Low | A magenta cube (the core chip's placeholder box) sits in the pickup's bed; it turns brown after the tyre fit | Look in the bed | Fixed: it was the empty weapon mount's box; it now draws a modelled base, and hidden parts stay hidden |
| 14 | Low | The objective line under the radar is small and low in contrast | Any beat | Fixed: its own panel, cyan title, 18 pt step; contrast 1.24:1 → 4.69:1 ([UI](../architecture/ui.md)) |
| 15 | Low | From the road checkpoint, the waypoint to the ford points straight through the gas station | Respawn at the road checkpoint, drive at the waypoint | **Fixed in FATE-125**: the HUD waypoint points beside the first building in the way |
| 16 | Low | Every scene with an inventory shares IndexedDB slot 0, so another scene's save replaces the mission's inventory; `test.craft.fit` panics when a mission save loads | Play Mission 1, then open `?scene=test.craft.fit` | **Fixed in FATE-125**: missions keep slot 0, and every other scene saves to its own slot (`scene.<id>`) |
| 17 | Info | Orca's built-in browser caps any canvas at about 14 fps: a plain 2D canvas does too. Viz throttles frames from the embedded view. Mission 1 costs 3–8 ms of CPU and 3–7 ms of GPU per frame | Any scene in Orca's browser | Not a game bug; Safari runs `test.scavenge` at 30 fps. Measure in Chrome |
| 18 | Info | Orca's browser tab disappeared twice, once on a reload and once on a navigation. The IndexedDB save survived both | — | Orca, not the game |

Also checked and working:

- **Load:** 10.4 s from opening the hosted page to the renderer ready (WebGPU).
- **The intro and skipping it:** the letterbox, subtitles and skip ring show, and holding E skips.
- **The early beats:** driving, scavenging twice at the gas station, crafting with the field toolkit, and the tyre fit.
- **The road:** the drive to the ford.
- **Damage (FATE-31):** a crash into the station throws sparks and dents the damage silhouette.
- **Save, reload and resume at a checkpoint:** inventory and fitted tyres come back.
- **Forklift (owner):** the crate reset with E.

## Captures

| | |
| --- | --- |
| ![The intro in the browser](../assets/playtest/01_after_continue.jpg) | ![After skipping](../assets/playtest/03_after_skip.jpg) |
| The intro behind its letterbox (hosted build) | Skipped: the HUD, subtitle and driving hint |
| ![Scavenging](../assets/playtest/11_scav_progress.jpg) | ![Fitting the tyres](../assets/playtest/14_fit_hold.jpg) |
| Scavenging at the gas station | The fit prompt with the field toolkit |
| ![The turquoise ground](../assets/playtest/25_road7.jpg) | ![In the river](../assets/playtest/30_ford2.jpg) |
| Row 5: the collider tint hid the road (hosted) | Row 4: off the ford and into the river channel (hosted) |
| ![Resumed inside the station](../assets/playtest/40_resumed.jpg) | ![Resumed on the road](../assets/playtest/41_resume_road.jpg) |
| Row 1: a resume inside the gas station (hosted) | Fixed: the resume on the road, with plain ground |
| ![A crash](../assets/playtest/42_road_a.jpg) | ![Back on the grass](../assets/playtest/45_after_stuck.jpg) |
| A crash into the station: sparks and damage | Out on the grass towards the dirt road |

## What the owner should try

1. Start from the title and watch the whole intro, then start again and skip it with E.
2. Drive the town, then stop at the gas station; check the scavenge hint changes as you get into reach.
3. Craft and fit the tyres, and feel the all-terrain tyres on the dirt road.
4. Cross the ford, and on purpose drive off it into the river: wait for the stuck countdown.
5. At the site, possess the crane and swing the crate into the bed (FATE-125 replaced the forklift). Lift it back out and drop it in again.
6. Quit at the possession beat and reload: you should resume at the site.
7. Crash into something hard (the station's shop) and watch the damage; wreck the truck if you can.
8. Try a gamepad on its own.
9. Play once in Chrome or Safari for a real frame rate (Orca's built-in browser caps at about 14 fps).

The crane that replaces the forklift (owner request) is FATE-125: see [Mobile crane](../specs/crane.md).
