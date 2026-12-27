# Controls

Fate plays with a keyboard and mouse or with a gamepad. Either works on its own. Every binding can be changed in **Settings → Controls**. Choose a row, press Enter or Ⓐ, then press the new key or button. A key replaces the row's other key, and a pad button replaces its other pad button, so each row keeps one input of each kind. Esc cancels.

Settings save on every change:

- **native:** `save/settings.ron` (override it with `--settings <file>`);
- **web:** `localStorage["fate.settings"]`.

A saved file from an older build gets any new actions with their defaults, so updating never loses your bindings.

The defaults come from [`data/settings.ron`](https://github.com/raybello/fate/blob/main/data/settings.ron). The tables below are generated from it by `fate-tools docs-gen`.

## Default bindings

--8<-- "reference/generated/controls-bindings.md"

Gamepad names follow the position on the pad, the same on every brand:

| Name | Xbox | PlayStation |
| --- | --- | --- |
| `South`, `East`, `West`, `North` | A, B, X, Y | Cross, Circle, Square, Triangle |
| `LeftBumper`, `RightBumper` | LB, RB | L1, R1 |
| `LeftTrigger+`, `RightTrigger+` | LT, RT | L2, R2 |
| `View`, `Menu` | View, Menu | Share/Create, Options |

Some rows work differently from a plain press:

- **Hold actions.** Possess and Interact/scavenge must be held for `hold_time`. The prompt's ring fills while you hold.
- **Tap or hold.** `North` (Y) does two jobs: a tap shorter than `hold_time` cycles the weapon, and a hold possesses.
- **Machine verbs.** In a possessed machine or the mobile crane, the weapon keys work its verbs. Primary and Special weapon (1 and 2) lift and lower the forks or raise and lower the crane's boom. Heavy weapon (3) and Machine verb 4 (4) slew the crane left and right. In the crane, a press of Interact (E) picks up the item under the magnet and a hold drops it (see [Mobile crane](../specs/crane.md)).
- **Brake and reverse.** Brake becomes reverse below 0.8 m/s forward. S or LT both slow you down and back you up.
- **Look.** The mouse turns the camera only while the cursor is captured (in play, with no menu open). On the web, click the canvas once to capture it.

## Options

--8<-- "reference/generated/controls-options.md"

## Stick steering

The left stick goes through a dead zone, then a response curve. Small movements give fine control, and full lock is still at full travel:

$$
s(x) = \operatorname{sign}(x)\,\left(\frac{|x| - d}{1 - d}\right)^{k}, \qquad s(x) = 0 \text{ when } |x| \le d
$$

- \(x\) is the stick position, from −1 to 1;
- \(d\) is `stick_dead_zone`;
- \(k\) is `steer_curve`.

**Worked example** with the defaults \(d = 0.12\) and \(k = 1.6\), the stick pushed halfway right (\(x = 0.5\)):

$$
s(0.5) = \left(\frac{0.5 - 0.12}{1 - 0.12}\right)^{1.6} = 0.4318^{1.6} = 0.261
$$

So half travel steers about a quarter of full lock; a linear response (\(k = 1\)) would give 0.43. The test `stick_steer_matches_the_worked_example` checks this number.

--8<-- "reference/generated/controls-steer-chart.md"

Keys can't be half-pressed, so A and D ramp the steering from 0 to full lock over `key_steer_ramp_s` (0.18 s) and spring back at the same rate. When the stick and a key are both held, the larger input wins.

## Menus

| | Keyboard and mouse | Gamepad |
| --- | --- | --- |
| Move | Arrow keys, or point with the mouse | D-pad or left stick |
| Select | Enter, or click | Ⓐ (`South`) |
| Back | Esc or Backspace | Ⓑ (`East`) |
| Adjust a slider or option | ← →, or click (right-click steps back) | D-pad ← → |
| Pause | Esc | `Menu` |
| Inventory and garage | I or Tab (tap) | `View` (tap; a hold is the map, once it exists) |

## Inventory and garage screen

| | Keyboard and mouse | Gamepad |
| --- | --- | --- |
| Move between slots | Arrow keys, or hover | D-pad or left stick |
| Open a slot's parts; equip the focused part | Enter, or click a part | Ⓐ |
| Inspect (detail view) | E | Ⓧ |
| Back, close | Esc | Ⓑ |
| Vehicle and Inventory tabs | Shift / Ctrl, or click | RB / LB |
| Turn the vehicle | Drag the middle of the screen | Right stick |
| Zoom | Wheel | RT / LT |
| Inventory tab: slot filter, rarity filter | F, C, or click the chips | Ⓨ, L3 |

Parts can be equipped at a garage or workbench only; elsewhere the screen shows what fits but Ⓐ does nothing. See [Inventory and garage](../design/ui-inventory.md).

Losing window focus while driving pauses the game and releases every held input. On the web, so does Esc releasing the pointer lock.

## Feedback note

F8 opens a playtest feedback note: type, then Enter saves it with a screenshot and the replay of the session (Esc cancels). See [Playtest](playtest.md#send-feedback).

## Recording what you play

With `--record-inputs <file>`, the native client saves your play-mode inputs and a state hash every 60 ticks. The headless runner replays them and checks every hash:

```sh
fate-client-native --scene smoke.pickup_art --play --record-inputs run.fateinputs.ron
fate-sim-run --inputs run.fateinputs.ron   # "input log ok" or exit 1
```

`tests/golden/play_pickup_drive.fateinputs.ron` is one such recording, and CI replays it (`cargo test -p fate-tools --test input_log`). See [UI architecture](../architecture/ui.md#play-mode-and-recording).
