# Activity HUD

Group activities draw one more layer over the driving HUD (FATE-62, FATE-63). It reads a single
generic record the activity server sends, `ActivityState`
([Net protocol: Activity state](../../architecture/net-protocol.md#activity-state-protocol-3)),
through the client's read-only `ActivityView`. The client turns it into a plain
`fate_ui::activity::ActivityHud` (`crates/client-web/src/activity_view.rs`), and
`fate_ui::activity::draw` paints it. Nothing in it reaches the simulation.

```mermaid
flowchart LR
  rules["ActivityRules::hud_state<br/>(server)"] --> rec["ActivityState<br/>Event::ActivityState"]
  rec --> view["ActivityView<br/>(client, read-only)"]
  view --> conv["activity_view::activity_hud<br/>slot, server tick"]
  conv --> ui["fate_ui::activity::draw"]
```

## Layout

The pieces follow genre conventions: the match clock sits top centre, team scores flank it, the
kill feed runs down the top right, and the scoreboard shows while a button is held. The look is
Fate's own: the theme's chamfered panels, Inter labels, cyan for your side and heat for rivals.

| Piece | Where | Shown when | Reads |
| --- | --- | --- | --- |
| Match clock | Top centre, under the compass | Always | `phase`, `phase_until` |
| Team scores, bars to the winning score | Either side of the clock | Two teams or more | `teams`, field `to_win` |
| Quota bar, quarter marks | Under the clock | A quota | `quota` |
| Wave line, then the warning banner | Under the quota | Waves | `wave` |
| Crew: role icon, name, head count, your share | Right side | Roles | `players[].role`, `contribution` |
| Kill feed, fading after 5 s | Top right | Wrecks | `feed` |
| Scoreboard | Centre | Tab or View held | `players` (standings order) |
| Result banner | Upper third | Ended | `winner_team`, `outcome` |

The clock turns to the danger colour in the last 30 s. The wave warning shows from
`warn_from` to `next_at`: Quarry Rush sets it `warn_s` (15 s) before each wave
(`data/activities/quarry_rush.ron`).

Icons: the crew panel shows `role.digger`, `role.hauler` and `role.guard`, and the kill feed
`hud.wreck` between killer and victim. Until they are delivered, the HUD draws placeholders: the
role's initial in the hexagon, and a ring with a cross.

In a match, Tab and the controller's View button hold the scoreboard instead of opening the
inventory, and the map opens from M only.

![A networked yard match with 29 bots: the countdown, the clock and the team scores, then the scoreboard held](../../assets/img/fate-63/hud-brawl.gif){ width="640" }

| Scoreboard held (networked, 30 players) | Kill feed and scores (representative values) | Quarry Rush (representative values) |
| --- | --- | --- |
| ![Scoreboard](../../assets/img/fate-63/hud-brawl-board.jpg) | ![Kill feed](../../assets/img/fate-63/hud-brawl-feed.jpg) | ![Quarry HUD](../../assets/img/fate-63/hud-quarry-preview.jpg) |

The GIF and the scoreboard come from a real networked match: `fate-server-activity --activity
activity.yard_skirmish --listen 127.0.0.1:4455 --bots 29`, joined by `fate-client-native --join`.
The test yard's bots damage parts but wreck nobody, and the yard puts two rows of ten in one team
and one row in the other. The kill-feed and Quarry stills use the representative HUDs
(`--hud activity_brawl`, `--hud activity_quarry`) over their scenes.

## Quarry Rush

`QuarryRules::hud_state` adds:

- each player's role (digger, hauler or guard: the role they contribute most to, from the ledger);
- the quota, ore delivered against it;
- the wave clock: the next wave at $t_\text{start} + t_\text{first} + n \cdot t_\text{every}$,
  its warning `warn_s` before, and the wave Hollow still alive;
- the piles on the ground (field `piles`);
- once decided, the outcome.

Worked example: the match starts running at tick 600, the first wave is 90 s in and the warning
15 s before it. With no wave yet ($n = 0$), the next wave is at
$600 + 90 \times 60 = 6{,}000$ and the warning from $6{,}000 - 15 \times 60 = 5{,}100$.

The objective cues for the drop zone and the veins are the cue system's (see
[Quarry Rush: Objective cues](quarry-rush.md#objective-cues)).

## Scrapyard Brawl

The Brawl HUD reads the team part of the same record: team scores and the score to win, each
player's kills and deaths, and the kill feed. `WreckRules` fills all of them today, so any
team activity on points for wrecks shows it; `BrawlRules` (FATE-62, the server lane) fills the
same fields from its own `hud_state`.

Names are "Player N" until display names (FATE-99) reach the match.

## Cost

The HUD's CPU time per frame is the egui pass and its tessellation, at 1920 × 1080, over the
representative driving HUD (`hud::demo_state`). The table gives medians of 600 frames, measured on
an M1 Pro under a load average of about 25.

```text
cargo run --release -p fate-ui --example activity_hud_cost
cargo build --release -p fate-ui --example activity_hud_cost --target wasm32-wasip1
node scripts/wasi-run.mjs target/wasm32-wasip1/release/examples/activity_hud_cost.wasm
```

The web row runs the same wasm in V8, the browser's engine, through Node's WASI.

| Case | Native µs | Native, the activity HUD's share | Web (wasm, V8) µs | Web, the activity HUD's share | Triangles |
| --- | --- | --- | --- | --- | --- |
| Driving HUD only | 74 | — | 130 | — | 6,295 |
| + Quarry Rush | 90 | 15 | 161 | 30 | 6,991 |
| + Scrapyard Brawl | 84 | 9 | 149 | 19 | 7,193 |
| + Brawl, scoreboard held | 126 | 52 | 219 | 89 | 8,049 |

The worst case, with the scoreboard held on the web, costs under 0.1 ms of a 16.7 ms frame.
