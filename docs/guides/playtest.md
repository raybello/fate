# Playtest

How to play the Phase 2 build without building anything, what to try, and how to send feedback (FATE-116). The Phase 2 gate (FATE-53, "progress persists and the economy is safe") ends with this playtest. The Phase 1 version of this page was the FATE-40 playtest; its findings are in the [Phase 1 playtest report](playtest-report-phase1.md).

The build plays **Mission 1 ("First Host")** and **Mission 2 ("Running Water")** on the solo map, one after the other, on one save. Everything you pick up, craft, fit, repair or break down goes through the player's solo store, so it survives a restart.

??? warning "Differences from Plane (FATE-116)"
    - **The replay covers the whole session, not the last 60 s.** A deterministic replay must start where the scene starts. The input log stores only input changes, so a session's log stays small: a few kilobytes per minute of driving.
    - **In the browser, the feedback files download.** A web page can't write a folder, so the note, the screenshot and the replay go to your downloads folder as three files.
    - **Cross-origin isolation in the browser comes from a service worker** under the existing Pages site (`/play/`). Pages can't send the COOP/COEP headers, so the worker adds them. The first visit reloads once while it installs.
    - **Moving to Mission 2 reloads the page in the browser** (`?scene=m2.running_water&menu=none`), 1.5 s after the save is written, so IndexedDB has time to store it. The desktop builds switch in place.

## Start

=== "Browser"
    Open **<https://fate.raymondbello11.workers.dev/play/>** in a recent Chrome, Edge or Firefox with WebGPU, or any browser with WebGL2. Every merge to `main` updates it. If it is down, the same build is at <https://raybello.github.io/fate/play/> (the first visit there reloads once while its service worker installs).

    The first visit reloads once, while a service worker installs; it turns on cross-origin isolation. Click the canvas to capture the mouse, and press Esc to let it go.

=== "macOS"
    Download `fate-playtest-macos.zip` from the newest **playtest-…** pre-release on the [releases page](https://github.com/raybello/fate/releases). It runs on Apple silicon and Intel.

    Unzip it. The app isn't signed yet, so the first time **right-click Fate.app and choose Open**, then Open in the dialog. After that it opens normally.

=== "Windows"
    Download `fate-playtest-windows.zip` from the newest **playtest-…** pre-release on the [releases page](https://github.com/raybello/fate/releases), unzip it and double-click **Play Fate.bat**.

    If SmartScreen warns about an unknown publisher, choose **More info**, then **Run anyway**.

=== "Linux"
    Download `fate-playtest-linux.tar.gz` from the newest **playtest-…** pre-release on the [releases page](https://github.com/raybello/fate/releases), untar it and run `./play.sh`.

    It needs Vulkan drivers and libudev, which most desktops have.

The game opens at the title menu. Press Enter or Ⓐ on **Continue** to play.

![The title menu of the playtest build: Continue, then Mission 1 and Mission 2](../assets/img/fate-53/title-missions.jpg)

| Title row | What it does |
| --- | --- |
| **Continue** (the default) | Resumes your save at its last checkpoint. If Mission 1 is already done, it starts Mission 2. |
| **Mission 1 · First Host** | Starts or resumes Mission 1, even when it is done (replay it). |
| **Mission 2 · Running Water** | Starts or resumes Mission 2 on the same save. |

Finishing Mission 1 (after its outro) shows *Mission complete. Next mission loading…* and continues into Mission 2 on the same map, with the camp, the workbench and Possession unlocked.


Desktop builds keep settings, saves (`slot0.ron`, the solo store's `meta.profile-0.*` and the map's `worlds/`) and feedback in a folder of your own. Delete the save files there to start from scratch. The browser keeps them in the site's IndexedDB (clear the site's data to start again):

| System | Folder |
| --- | --- |
| macOS | `~/Library/Application Support/Fate` |
| Windows | `%APPDATA%\Fate` |
| Linux | `~/.local/share/fate` |

## Controls

The essentials, from the defaults in [`data/settings.ron`](https://github.com/raybello/fate/blob/main/data/settings.ron). Every binding is in [Controls](controls.md) and can be changed in Settings → Controls.

| | Keyboard and mouse | Gamepad |
| --- | --- | --- |
| Drive | W / S, A / D (S brakes, then reverses) | RT / LT, left stick |
| Handbrake | Space | Ⓐ |
| Camera | Mouse; C switches chase and orbit | Right stick; L3 switches |
| Possess (hold); recall to the pickup from a machine | F | Ⓨ (hold) |
| Interact (hold): scavenge, mission actions, skip a cutscene; give up a spark | E | Ⓧ |
| Machine verbs (forks, boom, bucket, pump on and off) | 1, 2, 3, 4 | — |
| Fire; abilities Pulse, Surge; Super | Left mouse; Q, R; X | D-pad ↑; D-pad ←, →; R3 |
| Next weapon | Mouse wheel | Ⓨ (tap) |
| Inventory and garage | I or Tab | View (tap) |
| Map: pan, zoom, C centres ([Map screen](../design/ui-map.md)) | M; drag or WASD, wheel | View (hold); left stick, right stick |
| Pause | Esc | Menu |
| **Feedback note** | **F8** | — |

In the garage roster, **R** (or D-pad →) repairs and Enter or Ⓐ twice breaks a wreck down; the full list is on [Controls](controls.md#inventory-and-garage-screen).

## What to try

Both missions together take 30 to 45 minutes. The list for each is in order; the notes after it are what to look for.

### Mission 1: First Host

The full beat list and the last playtest's findings are in the [Phase 1 playtest report](playtest-report-phase1.md).

1. Watch the intro cutscene, or skip it (hold E).
2. Drive 50 m, then scavenge the gas station twice (stop in reach and hold E; the hint says how close).
3. Craft and fit all-terrain tyres with the field toolkit (hold E for each).
4. Follow the dirt road through the ford to the settlement site; the seed cutscene plays.
5. Park in the loading bay beside the crane and possess it (hold F). Swing the crate into your bed: 1 and 2 raise and lower the boom, 3 and 4 slew it, E picks up the item under the yellow marker, and holding E drops it. Raise the boom, jump back to the truck (hold F) and deliver the crate to the camp pad.
6. The camp, the workbench and Possession unlock, and Mission 2 starts.

New since Phase 1: **scavenging goes through the store.** What you pick up is claimed from the solo store, which checks each claim against its caps and rates (`data/economy.ron`), so the inventory fills a moment after the scavenge rather than on the same frame. Try scavenging fast and often: nothing should be lost or doubled, and a quit right after a scavenge should keep it.

### Mission 2: Running Water

The settlement's crystal seed is overheating and needs water ([Mission 2](../design/missions/m2-running-water.md)).

| Dig the channel | Haul the pipe | Hold the pumps |
| --- | --- | --- |
| ![The excavator digs the channel](../assets/img/fate-52/m2-dig.jpg) | ![Pipe sections at the depot](../assets/img/fate-52/m2-pipes.jpg) | ![The hold at the pump yard](../assets/img/fate-52/m2-hold.jpg) |

1. Drive behind the old excavator by the camp and possess it (hold F). Dig the channel towards the town: lower the bucket, drive it through the ground, raise it, advance ([The excavator](../design/excavator.md)). The HUD counts the channel to 70 %. Hold F to recall to your pickup.
2. Drive down the settlement road to the pipe depot, 60 m short of the ford. Drive over the six pipe sections to load them, then drive on to the pump yard by the ford; stopping there unloads them ([Pipe sections](../design/pipes.md)). Take a corner fast with a full bed and watch them shift.
3. Possess pump A from the pickup and switch it on (1), possess pump B from A and switch it on, and hold both for 90 s while three waves of Hollow drones attack ([Pumps and the hold](../design/pumps.md)).
4. The salvage goes to the camp's water works through the store; the outro plays and Water, the smelter and Uncommon crafting unlock. The smelter appears at the camp.

### Across both missions

**Crafting.** In play, crafting is Mission 1's field toolkit (the all-terrain tyres, crafted from what you scavenged and fitted in place) and the garage's Repair, which bills materials the same way ([Crafting](../design/crafting.md)). Check the materials go down by the recipe's cost once, and that a restart keeps both the part and the lower count. The rest of the loop (dismantle three copies to learn a pattern, then craft with a chosen perk; Uncommon recipes after Mission 2) is on the workbench screen.

**The workbench.** To open it, press E (or Ⓧ) at the camp's workbench, or press R (or D-pad →) on the garage's inventory tab. The pause menu has no Workbench row. Check that a craft with a chosen perk takes the materials once, and that the part keeps its perk after a restart.

**The garage.** Drive onto the camp's garage pad (the workshop bay with the up-and-over door) and the HUD offers the garage ([Garage](../design/garage.md)).

| Roster | Repair: the bill | The scrap loaner |
| --- | --- | --- |
| ![The roster](../assets/img/fate-98/garage-roster.jpg) | ![Repair asks first, with the bill](../assets/img/fate-98/garage-repair-confirm.jpg) | ![The scrap loaner](../assets/img/fate-98/loaner.jpg) |

- Focus each vehicle in the roster; the pad swaps it in. Rename one and fit parts in the parts screen.
- **Repair** (R): the first press lists the damaged parts and the bill, the second repairs. Check the bill is taken from your materials once.
- **Salvage a wreck:** wrecks are listed last, under WRECKS, with what breaking them down gives back. Enter twice breaks one down. Its parts keep their perks; the frame becomes scrap steel.

**Power.** Every vehicle runs on its cell ([Power](../design/power.md)); the HUD shows its charge and the range left. Run it flat: the vehicle slows to a crawl (about 22 km/h on the flat) but should never be stranded, even uphill. Park within 4 m of the camp's grid point (the pylon) below 5 km/h and it charges (the HUD shows CHARGING).

**Wrecks, the spark and the loaner.** A wrecked vehicle is gone for good ([Wrecks](../design/wrecks.md)). When yours is wrecked, the alien escapes as a spark for up to 15 s: fly it with the throttle and the camera, and hold F on a highlighted machine or vehicle within 40 m to take it over, or hold E to give up. Once the spark ends the scrap loaner arrives at the last checkpoint or the camp. Then break the wreck down at the garage. A hard crash into a building at speed does it; `?scene=test.wreck.wall` wrecks a pickup in a few seconds.

**The ground.** The excavator's channel is terrain deformation you can drive into; it is kept with the map, so check it is still there after a restart. The generated caves open to the sky here and there off the road ([Caves](../architecture/world.md#caves-fate-133)); `?scene=test.caves` parks you at one. `?scene=test.tunnel.drive` digs a tunnel through a hill, drives the pickup through it and sets off a blast by the exit, leaving a crater.

![A cave opening](../assets/img/world/fate-133-caves-1.jpg)

**The drones.** Hollow drones come in waves during the hold ([Enemies](../design/enemies.md)); ram them, and note how they aim and chase. `?scene=test.hollow.gunfight` (a pickup with a machine gun against a pack) and `?scene=test.hollow.nest` are longer fights.

**Everywhere:** try a gamepad on its own, and keyboard and mouse on their own. Quit in the middle of each mission and come back with Continue: the inventory, the garage, the camp's builds and the dug channel should all be as you left them. Note anything that feels off: steering, braking, camera, readability.

!!! tip "Test scenes"
    Any scene runs in the playtest build with `?playtest=1&scene=<id>` on the web, or `--playtest --scene <id>` on the desktop (from a terminal). Test scenes keep their own save slots, so they never touch your missions' save.

## Send feedback

Press **F8** at any moment. A note box opens over the game. Type what happened and press **Enter**, or press Esc to cancel.

| Note | Saved |
| --- | --- |
| ![The feedback note](../assets/img/ui/feedback-note.jpg) | ![Saved](../assets/img/ui/feedback-saved.jpg) |

Each note saves:

| File | What |
| --- | --- |
| `note.txt` | Your note |
| `screenshot.png` | The frame when you pressed Enter, without the note box |
| `session.fateinputs.ron` | Every input since the scene started, with state hashes; `fate-sim-run --inputs <file>` replays it exactly |
| `info.txt` | Build, scene, time in the session, renderer, system |

**Where they go:**

- On the desktop: a folder per note, `feedback/<date-time>/` in the data folder above. The toast shows the path.
- In the browser: three downloads, `fate-feedback-<date-time>.txt`, `.png` and `.fateinputs.ron`.

**Sending them.** Zip the folder (or the three downloads) and attach it to a comment on FATE-53 in Plane, or to a GitHub issue. Several notes from one session can go in one zip.

## Known issues

- **Craters and blown-through bridges can't be made in the missions yet.** The terrain supports them ([Explosion craters](../architecture/world.md#explosion-craters-fate-133), [Detached islands and bridges](../architecture/world.md#detached-islands-and-bridges-fate-133)), but nothing in Mission 1 or 2 sets off a blast, and the map has no bridges. `?scene=test.tunnel.drive` shows a scripted blast.
- **Most of the world is still greybox.** The gas station is plain white boxes, and most of the map is flat grass with grey roads. The art comes later; for now, judge the systems, not the look.
- **Mission 1 has a long empty drive.** From the ford to the settlement site there are about 80 s of dirt road with nothing to do (the Phase 2 QA pass, finding 10). Say in a note whether it drags.
- Builds are unsigned: see the first-launch steps above.
- In a browser window that is in the background, the browser throttles the game to a few frames per second. It recovers when the window is in front again.

## For developers

| What | How |
| --- | --- |
| Hosted web build | `.github/workflows/docs.yml` builds the web client on every push to `main`, packs it into `site/play/` with `scripts/web-play-package.sh` and deploys it with the docs. The CI `wasm` job runs the same packing on every PR. |
| Desktop pre-release | Run **Playtest builds** (`.github/workflows/playtest.yml`) from the Actions tab. It builds a universal macOS app (arm64 and x86_64, `lipo`), Windows and Linux, packages them with `scripts/package-desktop.sh` and publishes `playtest-YYYYMMDD-<sha>`, its notes opening with the pull requests merged since the last playtest pre-release (GitHub's release-notes generator). Pull requests check the packaging in [**Release**](release.md#when-the-packages-are-built) instead. Every package has `README.txt` and `CREDITS.md` (a copy of `assets/CREDITS.md`, for the CC-BY attribution) at its top level, beside the app or the executable. |
| Run it locally | `cargo run --release -p fate-client-native -- --playtest`, or `scripts/web-build.sh`, then `scripts/devserve.py` and `?playtest=1`. |
| Change the scene | Edit `data/playtest.ron`: the first scene id that exists is played, and `missions` lists the title's mission rows in story order (finishing one starts the next). |
| Test the feedback path | `fate-client-native --playtest --save-dir /tmp/fb --feedback-test 60 --frames 120` presses F8, types a note and saves it. |
