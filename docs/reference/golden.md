# Golden replays

The determinism checks (spec 06a §6, FATE-16): the CI `golden` job replays
each file in `tests/golden/` with a release `fate-sim-run` and compares its
state hash every 60 ticks. A changed hash needs the owner's review; see
`tests/golden/README.md`. This table is generated from that folder
(FATE-134), so adding a golden touches no shared file.

--8<-- "reference/generated/golden.md"
