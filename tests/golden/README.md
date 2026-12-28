# tests/golden/

Golden replays for determinism checks (spec 06a §6, FATE-16). Each
`<name>.fatereplay` sits next to `<name>.hashes`, with one `tick hex64` line
every 60 ticks. The CI `golden` job (`scripts/ci/golden.sh`) replays each
file with a release build of `fate-sim-run` and diffs the hashes.

The list of replays (scenario, seed, ticks and what each covers) is generated
from this folder into the docs: [Golden replays](../../docs/reference/golden.md)
(FATE-134). Each replay's scenario and seed come from its header and its
length from its `.hashes` file; an optional `<name>.md` beside it holds one
line on what it covers. Adding a golden touches no shared file.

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
