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

**A changed hash fails CI and needs the owner's review.** If the change is
intended, regenerate with

```sh
fate-sim-run --replay tests/golden/<name>.fatereplay --write-hashes
```

and add the `needs-owner` label to the Plane item and the PR body.

`*.fatereplay` files are ignored everywhere else in the repo.
