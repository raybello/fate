# Phase 3 gate evidence

!!! info "A skeleton: most of the evidence is still in review"
    This page maps each FATE-67 criterion to the test, CI job, PR or page that proves it, so Tiny can verify the gate and the owner can decide. A criterion is **met** only with a link to main. **Open** means the evidence exists but is not on main yet, or shows a gap. **Not yet provable** means no test exists yet; the smallest test that would prove it is under [Proposed tests](#proposed-tests). Rows move to met as their PRs merge.

FATE-67, spec page 07b in Plane: *the MVP go/no-go*. Phase 3's children are FATE-54 to FATE-66 and FATE-99 (sign-in). The lead verifies this checklist. Then the owner decides from a one-page brief, covering metrics, playtest feedback, cost, risks and a recommendation, and chooses **go** (Phase 4), **iterate** (up to 2 more Phase 3 cycles) or **stop**.

Links point at **main at 8473123** (30 December 2026, #241) unless a PR is named.

!!! summary "Where it stands (8473123)"
    - **Met, 2:** fairness on the server (inputs clamped, fire rate, loot rolled only in the store) and lag compensation (at least 95 % confirmed hits up to 200 ms).
    - **Open, 8:** in review or partly on main: scale, load budgets, the full session loop, reconnect, match reports surviving a backend restart, replays verifying, distribution (the isolated web deploy is on main; the tag build and the dev stack are not), and docs.
    - **Not yet provable, 4:** prediction error, the 12-human activity playtests, the 1-hour 30-bot soak, and cost per 1k CCU.

```mermaid
pie showData title FATE-67 criteria (8473123)
    "Met" : 2
    "Open" : 8
    "Not yet provable" : 4
```

## Criteria

| # | Criterion (FATE-67) | Evidence | Status |
| --- | --- | --- | --- |
| 1 | **Scale:** 30 players in one activity at 60 Hz, in the browser (WebTransport, with the WSS fallback) and on desktop at the same time | On main: 30 bot players share one match across the LOD tiers in [`thirty_players_share_a_match_across_the_lod_tiers`](https://github.com/raybello/fate/blob/8473123/crates/server-activity/tests/loopback.rs#L56). Transport: [`ten_thousand_datagrams_round_trip_over_webtransport`](https://github.com/raybello/fate/blob/8473123/crates/transport/tests/loopback.rs#L122) and [`without_webtransport_the_client_falls_back_to_websocket`](https://github.com/raybello/fate/blob/8473123/crates/transport/tests/loopback.rs#L203), and the browser in [`web-transport.yml`](https://github.com/raybello/fate/blob/8473123/.github/workflows/web-transport.yml). The clients joining a real server: #240 (FATE-57 client hookup), in review. `fate-67-mixed-match` (on #240) adds `scripts/mixed-match.mjs` and the `mixed match` job in `web-transport.yml`. One `fate-server-activity --listen` hosts `activity.yard_skirmish` for desktop players (`fate-dev-client`, WebTransport) and browser players (the probe in headless Chrome, some with WebTransport hidden so they use WSS), in one match for 60 s. Every player must decode snapshots at 27 Hz or more and the server must tick at 57 Hz or more. Locally (M1 Pro): 6 desktop and 6 browser (2 over WSS) gave 29.99 to 30 Hz snapshots and a 59.99 Hz tick; the gate's 15 and 15 (3 over WSS, `FATE_GATE_FULL=1`) gave 30 players connected, snapshots at 29.98 Hz or better, and a 59.99 Hz tick. CI runs 6 and 6 on pull requests, and 15 and 15 by hand (`-f gate_full=true`) | **open** (`fate-67-mixed-match`, after #240) |
| 2 | **Load budgets met** (FATE-66): 30 players at 60 % or less of one reference core, p99 tick 12 ms or less, 0.1 % or fewer ticks over 16.6 ms, 1.2 MB/s out, 512 MB | #237 (29 % less CPU per tick, a nightly load test) and #246 (sparse multibody dynamics) are in review. The last measured p99, from #220, was 13.0 ms against 12 ms. [Activity server](../architecture/server-activity.md) | **open** |
| 3 | **Fairness, on the server:** inputs clamped, fire rate enforced, loot rolled only on the server | Inputs: [`bad_input_is_clamped_or_refused`](https://github.com/raybello/fate/blob/8473123/crates/server-activity/src/input_queue.rs#L118). Fire rate: the server runs the same weapons sim, [`archetypes_fire_at_their_rate_and_damage`](https://github.com/raybello/fate/blob/8473123/crates/game/src/weapons.rs#L1803). Loot only in the store: [`trusted_calls_need_a_signature`](https://github.com/raybello/fate/blob/8473123/crates/meta/src/conformance.rs#L1683) and [`production_build_refuses_non_owners`](https://github.com/raybello/fate/blob/8473123/crates/meta-spacetime/tests/conformance.rs#L298), on both stores. Match results go through `report_match_result` with its cheat checks in #234, in review. Aim snaps are logged in [`a_spinning_aim_is_counted_and_nothing_else`](https://github.com/raybello/fate/blob/8473123/crates/server-activity/tests/lifecycle.rs#L205) | **met** (match path: #234) |
| 4 | **Lag compensation:** at least 95 % confirmed hits at 150 ms | [`shots_hit_what_the_shooter_saw_up_to_200_ms`](https://github.com/raybello/fate/blob/8473123/crates/server-activity/tests/lagcomp.rs#L195) asserts at least 95 % confirmed at each RTT up to 200 ms (#229). [Spec: lag compensation](../specs/phase-3.md) | **met** |
| 5 | **Own-vehicle prediction:** under 3 cm mean visual error at 100 ms with 2 % loss | Prediction and reconciliation are on main (#223, #231), and client and server agree tick for tick in [`client_and_server_agree_after_600_ticks`](https://github.com/raybello/fate/blob/8473123/crates/server-activity/tests/prediction_determinism.rs#L15). No test measures the visual error under latency and loss | **not yet provable** |
| 6 | **The session loop:** sign in, garage, queue (Brawl or Quarry Rush), play, results, drops in inventory, craft or repair, queue again | The pieces are all in review:<br/>- sign-in: #243, then `fate-99-dev-provider`, `fate-99-web` and #248;<br/>- queue, orchestrator and join tokens: #239;<br/>- client hookup: #240;<br/>- match results and drops: #234 and #235;<br/>- Quarry Rush: #242.<br/><br/>Garage, craft and repair are on main from Phase 2. The netcode lane's `fate-60-client-ui` branch runs the loop from queue to drops end to end | **open** |
| 7 | **Activities:** Scrapyard Brawl and Quarry Rush both complete with 12 or more humans in an internal playtest, with notes in `docs/playtests/` | Quarry Rush part 1 is #242, in review. Scrapyard Brawl (FATE-62) has no PR yet. No playtest has run, and `docs/playtests/` does not exist | **not yet provable** |
| 8 | **Reliability: no crashes in a 1-hour 30-bot soak** | The Phase 2 hour soak covers the store, not the activity server. #237 adds a nightly load test of minutes | **not yet provable** |
| 9 | **Reliability: reconnect works** | The server keeps a dropped player's slot and gives it back: [`a_player_who_comes_back_in_time_drives_on`](https://github.com/raybello/fate/blob/8473123/crates/server-activity/tests/lifecycle.rs#L131), [`a_match_everyone_left_closes_after_the_grace`](https://github.com/raybello/fate/blob/8473123/crates/server-activity/tests/lifecycle.rs#L152). The client's late join and reconnect are in #240 | **open** (client: #240) |
| 10 | **Reliability: match reports survive a backend restart** | #235: `a_store_that_comes_back_gets_the_report_once` covers a store that is down, then takes the report and loses the reply. The retry gets the same receipts and nothing is granted twice. `a_store_that_stays_down_leaves_the_report_for_replay_report` covers the spool and `fate-tools admin replay-report`. In review | **open** |
| 11 | **Reliability: replays verify** | #238: `fate-tools replay verify`. A 10-minute 30-player match verifies clean over 620 checkpoints, and an injected divergence is caught at the next checkpoint with the vehicle named. On main, [`the_input_log_of_a_lossy_match_replays_to_the_same_hashes`](https://github.com/raybello/fate/blob/8473123/crates/server-activity/tests/loopback.rs#L34) replays a lossy match's input log to the same hashes. #247 runs record, upload to S3, read back and verify in the dev stack. In review | **open** |
| 12 | **Distribution:** desktop artefacts for 3 OSes, a cross-origin-isolated web deploy, and the dev stack via docker-compose | Desktop: [`release.yml`](https://github.com/raybello/fate/blob/8473123/.github/workflows/release.yml) builds the dmg, zip and AppImage (#236); no `v*` tag has run yet, and the launch on clean machines is to do. Web: [ADR 0014](../adr/0014-web-hosting.md), the Cloudflare Worker deploy and its isolation check (#241), and the `web isolation` CI job (#230). Dev stack: #247, in review, end to end locally | **open** (tag build, #247) |
| 13 | **Docs:** MkDocs complete for Phases 0 to 3; `docs/specs/phase-3.md` matches 07b; a new team member can build, run and extend the game from the docs alone (the lead's dry run) | [`docs/specs/phase-3.md`](../specs/phase-3.md) has a section per landed item with Differences boxes. Pages for the items in review come with their PRs. The dry run needs the lead | **open** (needs-lead) |
| 14 | **Cost:** CPU and bandwidth per instance, and cost per 1k CCU, reported | FATE-66's report `docs/perf/phase-3-load.md` does not exist yet. #237 measures CPU per tick | **not yet provable** |
| — | **Web deploy check** | The Worker URL <https://fate.raymondbello11.workers.dev/play/> is checked by `cloudflare isolation` after each main deploy; the first result is pending | (in row 12) |

## Proposed tests

The smallest test that would prove each criterion that isn't provable yet, or the missing piece of an open one:

| # | Test | Where |
| --- | --- | --- |
| 1 | Written: the `mixed match` job and `scripts/mixed-match.mjs` (`fate-67-mixed-match`, on #240): 6 and 6 on pull requests, 15 and 15 (3 over WSS) with `gate_full`. Met once #240 and it merge and a `gate_full` run is green | `web-transport.yml` |
| 2 | The nightly load test from #237 with the 07b budgets as perf-budget rows, on the reference machine | `perf-budgets.toml`, nightly |
| 5 | `prediction_error_under_100_ms_and_2_percent_loss`: the prediction ring and reconciler driven through a simulated link (100 ms RTT, 2 % loss) for 600 ticks of the scripted drive. Assert the mean distance between the rendered own-vehicle pose and the server's pose at the same tick is under 3 cm | `crates/server-activity/tests/`, beside `prediction_determinism.rs` |
| 6 | The netcode lane's loop test (queue → play → results → drops → repair → queue) on main, against the dev stack or the in-process store | `fate-60-client-ui` |
| 7 | The playtest itself: 12 or more humans per activity, notes in `docs/playtests/` | needs the owner |
| 8 | `soak_activity_hour`: `fate-server-activity --bots 30 --activity activity.yard_skirmish` for 216,000 ticks, release, in a weekly job. Assert exit 0, no panic, and memory under 512 MB at the end | `soak.yml` |
| 10 | Already written in #235; met on merge | — |
| 11 | Already written in #238; met on merge | — |
| 12 | A `v0.x.0` tag run of `release.yml`, then a launch of each artefact on a clean machine, recorded in its PR | the first release |
| 14 | FATE-66's report: CPU and bandwidth per instance from the load test, and cost per 1k CCU from a priced reference machine | `docs/perf/phase-3-load.md` |
