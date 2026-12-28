# Playtest

How to play the Phase 1 slice without building anything, what to try, and how to send feedback (FATE-116). The Phase 1 gate (FATE-40) is this playtest.

??? warning "Differences from Plane (FATE-116)"
    - **Mission 1 isn't in the build yet.** FATE-37 registers it as `m1.first_host`. The build plays the first scene in `data/playtest.ron` that exists, so it falls back to `test.possess` (the pickup, a second vehicle and a forklift to possess) until then, and switches with no other change.
    - **The replay covers the whole session, not the last 60 s.** A deterministic replay must start where the scene starts. The input log stores only input changes, so a session's log stays small: a few kilobytes per minute of driving.
    - **In the browser, the feedback files download.** A web page can't write a folder, so the note, the screenshot and the replay go to your downloads folder as three files.
    - **Cross-origin isolation in the browser comes from a service worker** under the existing Pages site (`/play/`). Pages can't send the COOP/COEP headers, so the worker adds them. The first visit reloads once while it installs.

## Start

=== "Browser"
    Open **<https://raybello.github.io/fate/play/>** in a recent Chrome, Edge or Firefox with WebGPU, or any browser with WebGL2. Every merge to `main` updates it.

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

The game opens at the title menu. Press Enter or Ⓐ on **Continue** to play. **Mission 1** and **Mission 2** under it start that mission on the same save. Finishing Mission 1 continues into Mission 2 on the same solo map, and Continue on a save whose Mission 1 is done starts Mission 2.

Desktop builds keep settings and feedback in a folder of your own:

| System | Folder |
| --- | --- |
| macOS | `~/Library/Application Support/Fate` |
| Windows | `%APPDATA%\Fate` |
| Linux | `~/.local/share/fate` |

## Controls

The essentials. Every binding is in [Controls](controls.md) and can be changed in Settings → Controls.

| | Keyboard and mouse | Gamepad |
| --- | --- | --- |
| Drive | W / S, A / D (S brakes, then reverses) | RT / LT, left stick |
| Handbrake | Space | Ⓐ |
| Camera | Mouse | Right stick |
| Possess (hold) | F | Ⓨ |
| Scavenge (hold) | E | Ⓧ |
| Inventory and garage | I or Tab | View |
| Pause | Esc | Menu |
| **Feedback note** | **F8** | — |

## What to try

**In Mission 1 ("First Host"):** the full list and the last playtest's findings are in the
[Phase 1 playtest report](playtest-report-phase1.md).

1. Watch the intro cutscene, or skip it (hold E).
2. Drive 50 m, then scavenge the gas station twice (stop in reach and hold E; the hint says how close).
3. Craft and fit all-terrain tyres with the field toolkit (hold E for each).
4. Follow the dirt road through the ford to the settlement site; the seed cutscene plays.
5. Park in the loading bay beside the crane and possess it (hold F). Swing the crate into your bed: 1 and 2 raise and lower the boom, 3 and 4 slew it, E picks up the item under the yellow marker, and holding E drops it. Raise the boom, jump back to the truck (hold F) and deliver the crate to the camp pad.
6. The camp, the workbench and Possession unlock. A stuck or wrecked truck respawns at the last checkpoint.

Completion takes 15 to 20 minutes.

**In today's fallback scene (`test.possess`):**

- Drive the pickup around the test plane: throttle, braking into reverse, the handbrake, the camera.
- Drive near the second pickup or the forklift until the "Hold Possess" prompt shows, then hold F. The siphon, spark and gate effects play, and you take over the machine. A possessed machine runs for 20 s, then the jump has a 30 s cooldown; the prompt shows the time left.
- Open the inventory and garage screen (I) to see the vehicle on the turntable, and inspect its parts (E).
- Try the menus, rebind a key, and switch the graphics preset (Settings → Graphics).

**Everywhere:** try a gamepad on its own, and keyboard and mouse on their own. Note anything that feels off: steering, braking, camera, readability.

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

**Sending them.** Zip the folder (or the three downloads) and attach it to a comment on FATE-40 in Plane, or to a GitHub issue. Several notes from one session can go in one zip.

## Known issues

- The HUD's combat layer (weapons, abilities, super, boss bar, radar blips) shows representative values until the combat items land. The driving readouts are live.
- Only 7 of 47 icons have arrived; the rest show placeholder glyphs.
- There is no map screen yet (M, or holding View, does nothing).
- Builds are unsigned: see the first-launch steps above.
- In a browser window that is in the background, the browser throttles the game to a few frames per second. It recovers when the window is in front again.

## For developers

| What | How |
| --- | --- |
| Hosted web build | `.github/workflows/docs.yml` builds the web client on every push to `main`, packs it into `site/play/` with `scripts/web-play-package.sh` and deploys it with the docs. The CI `wasm` job runs the same packing on every PR. |
| Desktop pre-release | Run **Playtest builds** (`.github/workflows/playtest.yml`) from the Actions tab. It builds a universal macOS app (arm64 and x86_64, `lipo`), Windows and Linux, packages them with `scripts/package-desktop.sh` and publishes `playtest-YYYYMMDD-<sha>`, its notes opening with the pull requests merged since the last playtest pre-release (GitHub's release-notes generator). Every package has `README.txt` and `CREDITS.md` (a copy of `assets/CREDITS.md`, for the CC-BY attribution) at its top level, beside the app or the executable. |
| Run it locally | `cargo run --release -p fate-client-native -- --playtest`, or `scripts/web-build.sh`, then `scripts/devserve.py` and `?playtest=1`. |
| Change the scene | Edit `data/playtest.ron`: the first scene id that exists is played, and `missions` lists the title's mission rows in story order (finishing one starts the next). |
| Test the feedback path | `fate-client-native --playtest --save-dir /tmp/fb --feedback-test 60 --frames 120` presses F8, types a note and saves it. |
