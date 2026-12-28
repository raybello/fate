# tests/golden/

Golden replays for determinism checks (spec 06a §6, FATE-16). Each
`<name>.fatereplay` sits next to `<name>.hashes`, with one `tick hex64` line
every 60 ticks. The CI `golden` job (`scripts/ci/golden.sh`) replays each
file with a release build of `fate-sim-run` and diffs the hashes.

| File | Scenario | Seed | Ticks |
| --- | --- | --- | --- |
| `smoke_drop` | `smoke.drop` | 1 | 600 |
| `smoke_pickup1` | `smoke.pickup1` | 1 | 1200 |
| `test_longdrive` | `test.longdrive` | 1 | 4800 (two floating-origin shifts; the full 20 km runs in `cargo test -p fate-game --test longdrive`) |
| `bench_vehicles30` | `bench.vehicles30` | 1 | 600 (the full 3,600 ticks run in the `physics-bench` job) |
| `test_assembly` | `test.assembly` | 1 | 360 (FATE-22: primitive pickup assembled from `data/parts`, dropped 1 m) |
| `smoke_pickup_art` | `smoke.pickup_art` | 1 | 1200 (FATE-22: the FATE-95 art pickup driving 200 m) |
| `pickup_slalom` | `test.pickup.slalom` | 1 | 1800 (FATE-23: the art pickup through a slalom at about 50 km/h) |
| `test_dig_drive` | `test.dig.drive` | 1 | 720 (format version 2: 70 terrain edits and every collider swap are recorded as events, FATE-29) |
| `cargo_brake` | `test.cargo.brake` | 1 | 1200 (FATE-32: four loose crates in the art pickup's bed welding, then sliding into the headboard under full braking from 60 km/h) |
| `test_m1_autoplay` | `test.m1.autoplay` | 1 | 13200 (FATE-37, crane since FATE-125: Mission 1 "First Host" start to finish in the generated Dead Town: both cutscenes, scavenging, the field-toolkit craft and fit, 1.2 km through the ford with an origin shift, the mobile crane swinging the crate into the bed, delivery and the unlocks; complete at tick 11,784; LOD tiers on since §20, with no hash change: its only other vehicle, the crane, stays within 40 m) |
| `pickup_crash` | `test.pickup.crash` | 1 | 1200 (FATE-31: the art pickup into a wall at 80 km/h with the damage model on; the hood and the left fender come off) |
| `test_hollow_nest` | `test.hollow.nest` | 1 | 1500 (FATE-50: the art pickup drives through a Hollow nest at 60 km/h; it wakes, Skitters charge and are rammed, a Wasp holds off and fires its beam) |
| `test_weapons_mg` | `test.weapons.mg` | 1 | 2100 (FATE-49: a Heavy light MG on a pickup's hood fires at a pickup parked broadside; the near door takes the first hits and comes off, then the far door, then the frame; wrecked at tick 2044) |
| `test_excavator` | `test.excavator` | 1 | 10800 (FATE-52: the alien possesses the excavator and an autopilot digs a 60 m channel to 70 % with dig strokes, about 150 terrain edits; the kinematic rig follows the ground on its tracks) |

`play_pickup_drive.fateinputs.ron` is a client play-mode input log (FATE-38):
`fate-client-native --scene smoke.pickup_art --play --autodrive 20
--record-inputs <file>` held W and D from frame 20 for about 400 ticks and recorded
the input changes with a hash every 60 ticks. `cargo test -p fate-tools --test
input_log` (and `fate-sim-run --inputs <file>`) replays it headless and checks
the client's hashes, so the keyboard → action map → `DriveIntent` →
`InputFrame` path stays deterministic. Re-record it if the scenario or the
input mapping changes on purpose.

**A changed hash fails CI and needs the owner's review.** If the change is
intended, regenerate with

```sh
fate-sim-run --replay tests/golden/<name>.fatereplay --write-hashes
```

and add the `needs-owner` label to the Plane item and the PR body.

`*.fatereplay` files are ignored everywhere else in the repo.
