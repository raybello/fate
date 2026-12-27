# Phase 1 gate report: single-player vertical slice

**Result: passed.** The owner played the slice and passed the gate on 2026-12-27.

- **Builds played:** main 034f991. The browser build is at https://raybello.github.io/fate/play/?playtest=1 and the desktop pre-release is `playtest-20261227-034f991`.
- **Schedule:** the gate was planned for 2027-03-07 (end of cycle C05), so it passed about ten weeks early.

## Gate criteria

Evidence is in `docs/guides/phase1-gate-evidence.md` (PR 63), checked on main 877d69b. It was refreshed after the later merges.

| Criterion | Result |
| --- | --- |
| Owner playtest: is it fun (browser and desktop) | **Passed by the owner** |
| Mission 1 end to end | Passes headless (`test.m1.autoplay`), with the crane in place of the forklift |
| Perf budgets | All pass. Vehicle benchmarks are now enforced on the median of three runs (PR 74); runner-speed calibration is in progress |
| Web build | wasm about 7.2 MB gzip against the 8 MB CI budget (20 MB spec ceiling) |
| Web first frame | 0.6–2.9 s after the wasm on hosted first visits; under 1 s cached |
| Docs current | Strict MkDocs build, docs-gen and credits checks pass |
| Spec scope (§1–§20) | All in. §20 single-player LOD tiers merged in PR 73 |

## Golden replay change log

The design plan requires owner approval for golden hash changes. The owner approved changes 2 and 11–12 directly, and delegated Phase 1 vehicle and terrain tuning approvals to Tiny. Every change is listed here.

| # | PR | What changed | Hashes | Approved by |
| --- | --- | --- | --- | --- |
| 1 | 22 (FATE-23) | 4x4 pickup assembly in the same stack | test_assembly, smoke_pickup_art | Tiny |
| 2 | 24 (FATE-25) | Brush tyre model | pickup_slalom, smoke_pickup_art, test_assembly | **Owner** |
| 3 | 25 | Tyre tuning | pickup_slalom, smoke_pickup_art, test_assembly | Tiny (delegated) |
| 4 | 26 | Terrain dig and drive | test_dig_drive | Tiny (delegated) |
| 5 | 30 | Drivetrain and power cell | pickup_slalom, smoke_pickup_art, test_assembly, test_dig_drive | Tiny (delegated) |
| 6 | 34 (FATE-32) | Pickup bed cargo physics | pickup_slalom, smoke_pickup_art, test_dig_drive; new cargo_brake | Tiny (delegated) |
| 7 | 43 (FATE-109 PR 1) | All ten pack vehicles | pickup_slalom, cargo_brake, smoke_pickup_art, test_dig_drive, play_pickup_drive; new fleet_sedan, fleet_city_bus | Tiny (delegated) |
| 8 | 45 | Jolt benchmark file (not a game golden) | vehicles30-jolt.hashes | Tiny (delegated) |
| 9 | 52 (FATE-109 PR 2) | Trailer, fifth wheel, tyre grip by class | new fleet_semi_trailer; fleet_sedan, fleet_city_bus | Tiny (delegated) |
| 10 | 56 (FATE-121) | Brake-jacking load fix, ABS foot brake, pickup brakes 3,000 N·m | cargo_brake, fleet_city_bus, fleet_sedan, fleet_semi_trailer, test_m1_autoplay | Tiny (delegated) |
| 11 | 59 (FATE-37) | Owner's playtest requests: forklift as a tool, carry assist; longer run | test_m1_autoplay | **Owner request** |
| 12 | 64 (FATE-125) | Owner's crane replaces the forklift | test_m1_autoplay | **Owner request** (played it) |
| 13 | 66 (FATE-113, FATE-109 PR 3b) | Ray tyre springs on every vehicle; tyre load from the spring | cargo_brake, fleet_city_bus, fleet_sedan, fleet_semi_trailer, pickup_crash, pickup_slalom, smoke_pickup_art, test_assembly, test_dig_drive, test_m1_autoplay, play_pickup_drive input-log hashes | Tiny (delegated) |
| 14 | 69 (FATE-104) | Drag on the centreline, art pickup centre of mass, trims re-solved | cargo_brake, fleet_city_bus, fleet_sedan, pickup_crash, pickup_slalom, smoke_pickup_art, test_dig_drive, test_m1_autoplay, play_pickup_drive hashes | Tiny (delegated) |
| 15 | 70 (finding 10) | Auto-shift follows throttle, launch clutch, trims | nine goldens, including test_m1_autoplay | Tiny (delegated) |
| 16 | 72 | Windowed hitch break, semi mud flaps out of the hull, semi shift points | fleet_semi_trailer | Tiny (delegated) |

No golden changed in PRs 54, 55, 57, 58, 60, 61, 62, 65, 67, 68, 71, 73 or 74.

## Known issues carried into Phase 2

- Mission 1 does not use LOD tiers yet. The turn-on is in progress (PR 75), with its own golden re-record.
- 10 icons are still waiting on the image quota: 2 materials, 7 HUD glyphs and perk.generic.
- The desktop builds are unsigned; on macOS, right-click and choose Open.
- Plane updates are paused (expired token). The queued changes are kept on the Phase 1 item.
