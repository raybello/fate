# Phase 3 gate evidence

This page maps each FATE-67 criterion to the command that proves it, with the result of a **dry run on main at 3bc025a0** (30 December 2026) and what is still missing. The real gate runs the same commands on final main. The spec is page 07b in Plane; its copy here is [Phase 3](../specs/phase-3.md).

The lead verifies this checklist. Then the owner decides from a one-page brief, covering metrics, playtest feedback, cost, risks and a recommendation, and chooses **go** (Phase 4), **iterate** (up to 2 more Phase 3 cycles) or **stop**.

!!! summary "Where it stands (3bc025a0)"
    - **Met, 7:** fairness, lag compensation, prediction, reconnect, match reports, replays and cost.
    - **Run on final main, 4:** the 15 and 15 mixed match, the load budgets, the 1-hour soak and the packages. Every small version passes today.
    - **Check by hand, 1:** a whole session in each activity.
    - **Needs people, 2:** the 12-person playtest (owner) and the docs dry run (lead).
    - **Blocker:** #313, only if browser testers join through the public tunnel.

```mermaid
pie showData title FATE-67 criteria (3bc025a0)
    "Met" : 7
    "Run on final main" : 4
    "Hand check" : 1
    "Needs people" : 2
```

## Criteria

| # | Criterion (FATE-67) | Evidence command | Result now | Missing for the gate | Status |
| --- | --- | --- | --- | --- | --- |
| 1 | **Scale:** 30 players in one activity at 60 Hz, in the browser (WebTransport, with the WebSocket fallback) and on desktop at the same time | `gh workflow run web-transport.yml -f gate_full=true` (15 and 15)<br/>Small: `node scripts/mixed-match.mjs --seconds 30` | Small size passes. Locally, 6 and 6 for 30 s: 59.99 Hz tick, slowest player 29.84 Hz. CI, 6 and 6 for 60 s ([run](https://github.com/raybello/fate/actions/runs/52883497207)): 59.99 Hz tick, slowest player 29.99 Hz. [`thirty_players_share_a_match_across_the_lod_tiers`](https://github.com/raybello/fate/blob/3bc025a0/crates/server-activity/tests/loopback.rs#L56) passes. The real web client with 30 players: frame interval p99 16.7 ms (PR 293; [Phase 3 client](../perf/phase-3-client.md)) | The 15 and 15 run on final main. It has only passed locally, on #259's branch | **run on final main** |
| 2 | **Load budgets** (FATE-66, `perf-budgets.toml` `[server]`): 60 % of a core, p99 tick 12 ms, 0.1 % of ticks over 16.67 ms, 512 MB, 1.2 MB/s out | `gh workflow run load.yml` (5 minutes)<br/>Small: `scripts/ci/server-load.sh target/release/fate-server-activity "" 3600` | Passes. Last nightly ([run](https://github.com/raybello/fate/actions/runs/52746051927), 04c39f88): 27.6 % of a core, p99 6.8 ms, 0.011 % over (slowest 18.79 ms), 70 MB, on an EPYC 9V45. Locally, 1 minute: 26.4 % of a core, p99 5.6 ms, none over, 66 MB. Bytes out: 0.066 MB/s scaled to 30 players from CI's 6 and 6; 0.20 MB/s when 15 and 15 last ran. | A run on final main; the nightly above is older than Brawl and the lobby. The nightly now also hosts Scrapyard Brawl and Quarry Rush with 12 bots each, beside the yard's 30. Bytes out at 30 players come from row 1's run. The reference machine and its ADR are still to choose | **run on final main** |
| 3 | **Fairness on the server:** inputs clamped, fire rate enforced, loot rolled only on the server | `cargo test -p fate-server-activity --lib --test lifecycle`<br/>`cargo test -p fate-game --lib weapons`<br/>`tools/dev/spacetime.sh up && tools/dev/spacetime.sh test` | Passes: [`bad_input_is_clamped_or_refused`](https://github.com/raybello/fate/blob/3bc025a0/crates/server-activity/src/input_queue.rs#L118), [`a_spinning_aim_is_counted_and_nothing_else`](https://github.com/raybello/fate/blob/3bc025a0/crates/server-activity/tests/lifecycle.rs#L205), [`archetypes_fire_at_their_rate_and_damage`](https://github.com/raybello/fate/blob/3bc025a0/crates/game/src/weapons.rs#L1803), [`trusted_calls_need_a_signature`](https://github.com/raybello/fate/blob/3bc025a0/crates/meta/src/conformance.rs) and [`production_build_refuses_non_owners`](https://github.com/raybello/fate/blob/3bc025a0/crates/meta-spacetime/tests/conformance.rs) (the last two on SpacetimeDB in [main CI](https://github.com/raybello/fate/actions/runs/52881878616)). The first three also pass locally. | Nothing: CI runs them on final main | **met** |
| 4 | **Lag compensation:** at least 95 % confirmed hits at 150 ms | `cargo test -p fate-server-activity --test lagcomp -- --nocapture` | Passes: 20 of 20 at 0, 100, 150 and 200 ms with 2 % loss; without the rewind, 7 of 20 at 150 ms. [`shots_hit_what_the_shooter_saw_up_to_200_ms`](https://github.com/raybello/fate/blob/3bc025a0/crates/server-activity/tests/lagcomp.rs#L195) | Nothing | **met** |
| 5 | **Own-vehicle prediction:** under 3 cm mean visual error at 100 ms with 2 % loss | `cargo test -p fate-server-activity --test prediction_error -- --nocapture` | Passes: mean 0.0 cm driving (26 packets lost), and 0.69 cm when the server knocks the pickup sideways (max 15.75 cm, 3 corrections, no snaps). [`prediction_error_under_100_ms_and_2_percent_loss`](https://github.com/raybello/fate/blob/3bc025a0/crates/server-activity/tests/prediction_error.rs#L374) | Nothing. The criterion is the mean; the 15.75 cm peak belongs in the brief | **met** |
| 6 | **The session loop:** sign in, garage, queue, play, results, drops in inventory, craft or repair, queue again | `tools/dev/spacetime.sh up && tools/dev/spacetime.sh match-loop`<br/>Without a store: `cargo test -p fate-server-activity --test match_loop`<br/>Sign-in in Chrome: `scripts/web-sign-in.sh` | Passes on `activity.net_duel`, two players over WebTransport. It used to stop at the drops; it now goes on to salvage a worn tyre, repair another (450 to 1000) and queue again. In headless Chrome, sign-in passes in CI, and sign-in to results with a reconnect passed by hand (PR 293) | One session by hand on final main in each of Brawl and Quarry Rush: the test plays the duel. Brawl has no scoreboard on the client | **hand check** |
| 7 | **Activities:** Scrapyard Brawl and Quarry Rush both complete with 12 or more humans in a playtest, with notes in `docs/playtests/` | `scripts/playtest-host.sh up` ([guide](../playtests/phase3-guide.md)), then notes from the [template](../playtests/TEMPLATE.md)<br/>With bots: `cargo test -p fate-server-activity --test brawl --test quarry` | No playtest yet. With bots, both pass: [`twelve_bots_play_a_match_and_the_store_takes_the_report`](https://github.com/raybello/fate/blob/3bc025a0/crates/server-activity/tests/brawl.rs#L57) (a 75 s match) and [`the_server_starts_the_quarry_clock_and_reports_the_outcome`](https://github.com/raybello/fate/blob/3bc025a0/crates/server-activity/tests/quarry.rs#L30) | **The playtest: 12 people, needs the owner.** Browser testers through the public tunnel also need #313: on main the clients ignore the link's `ws_url=` and `wt=0`, so they cannot join a match | **needs-owner** |
| 8 | **Reliability:** no crash in a 1-hour 30-bot soak | `gh workflow run soak.yml -f activity_ticks=216000`<br/>Small: `scripts/ci/activity-soak.sh target/release/fate-server-activity 18000`, then the same with `activity.scrapyard_brawl` or `activity.quarry_rush` last | The hour has never run on main. Locally, 18,000 ticks (5 minutes of game time) pass: no panic, every tick ran, 81 MB, in 69 s. | The 1-hour run on final main. The first weekly one is Sunday, 3 January 2027, 06:00 UTC. It now runs three jobs: the yard with 30 bots, and Scrapyard Brawl and Quarry Rush with 12 each (their scenes' slots), match after match (`--rematch`) | **run on final main** |
| 9 | **Reliability:** reconnect works | `cargo test -p fate-server-activity --test lifecycle --test netplay`<br/>`tools/dev/spacetime.sh test` (the lobby) | Passes: [`a_player_who_comes_back_in_time_drives_on`](https://github.com/raybello/fate/blob/3bc025a0/crates/server-activity/tests/lifecycle.rs#L131), [`a_late_joiner_and_a_reconnect_play_on_from_the_servers_world`](https://github.com/raybello/fate/blob/3bc025a0/crates/server-activity/tests/netplay.rs#L350), [`the_lobby_reconnects_with_its_saved_token_when_the_store_comes_back`](https://github.com/raybello/fate/blob/3bc025a0/crates/meta-spacetime/tests/reconnect.rs#L94) | Nothing for the criterion. The browser's lobby now reconnects by itself too, as the desktop's does (`lobby_reconnects_by_itself` in `scripts/web-sign-in.mjs`, CI's headless Chrome job) | **met** |
| 10 | **Reliability:** match reports survive a backend restart | `cargo test -p fate-server-activity --test report`<br/>`tools/dev/spacetime.sh restart-test` | Passes in two halves: [`a_store_that_comes_back_gets_the_report_once`](https://github.com/raybello/fate/blob/3bc025a0/crates/server-activity/tests/report.rs#L113) and [`a_store_that_stays_down_leaves_the_report_for_replay_report`](https://github.com/raybello/fate/blob/3bc025a0/crates/server-activity/tests/report.rs#L143) on a store that goes away, and [`the_backend_restarts_with_the_session_intact`](https://github.com/raybello/fate/blob/3bc025a0/crates/meta-spacetime/tests/restart.rs#L232) on a real SpacetimeDB restart | No single test restarts a real SpacetimeDB while a report is waiting. Optional: stop and start the store at the end of a hand-played match | **met** |
| 11 | **Reliability:** replays verify | `cargo test --release -p fate-server-activity --test replay_verify`<br/>`scripts/dev-stack.sh test` (upload, read back, verify)<br/>By hand: `fate-tools replay verify FILE` | Passes: [`a_quarry_rush_bot_match_verifies_past_its_first_wave`](https://github.com/raybello/fate/blob/3bc025a0/crates/server-activity/tests/replay_verify.rs#L49), and `a_scrapyard_brawl_bot_match_verifies`, which this dry run added: no test covered Brawl's replays. The dev stack's uploaded replay: 30 checkpoints over 1,800 ticks match ([run](https://github.com/raybello/fate/actions/runs/52883497215)) | Nothing. The whole 12-minute Quarry Rush check runs with row 8's workflow | **met** |
| 12 | **Distribution:** desktop artefacts for 3 OSes, a cross-origin-isolated web deploy, and the dev stack in docker compose | `gh workflow run release.yml` (three packages, no release)<br/>`node scripts/web-coi.mjs --url https://fate.raymondbello11.workers.dev/ --cases play --headers`<br/>`gh workflow run dev-stack.yml` | Packages: all three built on 17092a22 ([run](https://github.com/raybello/fate/actions/runs/52818811583)): macOS 76 MB, Windows 53 MB, Linux 56 MB. Web: isolated on main 3bc025a0, on Cloudflare and on GitHub Pages ([run](https://github.com/raybello/fate/actions/runs/52881878532)). Dev stack: passes on pull requests ([run](https://github.com/raybello/fate/actions/runs/52883497215)) | The packages and the dev stack on final main (neither runs there by itself), a launch of each package on a clean machine, and a `v0.1.0` tag if the gate wants a release. The notes are written: [0.1.0](../releases/v0.1.0.md), with what is in the MVP, the known gaps and the commands to run before the tag | **run on final main** |
| 13 | **Docs:** complete for Phases 0 to 3; `docs/specs/phase-3.md` matches 07b; a new team member can build, run and extend the game from the docs alone | `mkdocs build --strict` ([docs CI](ci.md))<br/>By hand: [New contributor](new-contributor.md), from a fresh clone | The strict build passes on main ([run](https://github.com/raybello/fate/actions/runs/52881878532)). This dry run found the spec and the walk-through still calling merged work "in review", and fixed them | **The lead's dry run** of New contributor | **needs-lead** |
| 14 | **Cost:** CPU and bandwidth per instance, and cost per 1,000 concurrent players, reported | [Phase 3 cost](../perf/phase-3-cost.md), from rows 1 and 2 | Reported: 36.9 % of a vCPU, 196.5 KB/s an instance, $3.65 an hour per 1,000 players as measured and $12.48 in the worst case | Optional: refresh it with rows 1 and 2 on final main | **met** |

The local results are from a Mac mini (Apple M1, 8 cores) shared with other work, so its times are looser than the CI runs'. Load average during the load test: 4.2 to 6.2.

## The gate run

```mermaid
flowchart LR
  f["final main,<br/>CI green"] --> g1["mixed match 15 + 15<br/>(rows 1, 2, 14)"]
  f --> g2["load, 5 min<br/>(row 2)"]
  f --> g3["soak, 1 hour of game time<br/>(rows 8, 11)"]
  f --> g4["packages + dev stack<br/>(rows 11, 12)"]
  f --> h["hand checks<br/>(rows 6, 12, 13)"]
  f --> p["playtest<br/>(row 7)"]
  g1 & g2 & g3 & g4 & h & p --> b["one-page brief"] --> o{"owner decides"}
```

With `main` final and its CI green (rows 3, 4, 5, 9 and 10 are in that run), start these together; they don't depend on each other:

```sh
gh workflow run web-transport.yml -R raybello/fate -f gate_full=true      # rows 1, 2, 14
gh workflow run load.yml -R raybello/fate                                 # row 2
gh workflow run soak.yml -R raybello/fate -f activity_ticks=216000        # rows 8, 11
gh workflow run release.yml -R raybello/fate                              # row 12, no release made
gh workflow run dev-stack.yml -R raybello/fate                            # rows 11, 12
```

Each writes its numbers to the run's summary or log. Copy them into *Result now*, with the run's link and the commit. Then the hand checks: a whole session in each activity (row 6), each package on a clean machine (row 12), and [New contributor](new-contributor.md) from a fresh clone (row 13).

## Known gaps to put in the brief

- **Some players don't drive their own vehicle.** In Brawl, a vehicle without a weapon is swapped for a stock one, and that includes every new account's starter pickup. A late joiner now drives their own (rows 6 and 7); only the test activities take late joiners.
- **Brawl shows no score** on the client: no scoreboard, kill feed or end screen.
- **Brawl and Quarry Rush are soaked and load-tested at 12 bots,** their scenes' slots; only the yard runs 30.
- **The mixed match's browser players are the network probe,** not the full game client. The full client was measured alone, with 29 bots.
