# tests/golden/

Golden replays for determinism checks (spec 06a §6). Each `<name>.fatereplay`
sits next to `<name>.hashes`, a text file with one `tick hex64` line every 60
ticks. The CI `golden` job replays each file and diffs the hashes.

A changed hash fails CI. Regenerating hashes needs the owner's review: add the
`needs-owner` label to the Plane item and say so in the PR body.

`*.fatereplay` files are ignored everywhere else in the repo.
