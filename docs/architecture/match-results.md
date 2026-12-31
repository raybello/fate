# Match results

How a finished match turns into loot, mmr and damage (FATE-61, spec 07b §8).
The activity server reports the result. The store checks the report against
the match FATE-60 opened, then does everything in one call. Clients never
see or call it. They read their own result back, and their new items arrive
through the `my_items` subscription.

```mermaid
sequenceDiagram
  participant O as Orchestrator
  participant A as Activity server
  participant M as Meta store (SpacetimeDB)
  participant C as Client
  O->>M: claim_match (Starting)
  O->>M: register_instance(match, server_id, addr, tokens) (Running)
  C->>A: join with the token, play
  A->>M: report_match_result(signed report)
  Note over M: one transaction: checks, loot, damage,<br/>mmr, match_result rows, audit (Reported)
  M-->>C: my_items: the drops
  C->>M: match_result(match_id): line, mmr, drops
  O->>M: close_match (Closed: seats and vehicles freed)
```

## The report

`fate_meta::MatchResultReport`, signed by the activity server with its
`server_key`: ed25519 over the context string and the bincode of the report
(`signing::report_match_result`), as every trusted call is signed.

| Field | What |
| --- | --- |
| `match_id` | The match. Also the idempotency key. |
| `activity`, `source`, `origin` | The activity, its loot table and its Origin trait |
| `duration_s` | How long the match ran |
| `players[]` | One `PlayerResult` each: `account`, `vehicle` (the vehicle brought, if any; naming the loaner is fine and costs nothing), `role`, `team`, `contribution`, `placement` (1 is best, and teammates share one), `completed`, `wrecked`, `part_damage` (per fitted part, 0 to 1000) |

## What the store checks

In this order. Nothing is written until every check has passed.

| Check | Refusal |
| --- | --- |
| The signature is a registered activity server's | `Unauthorized` |
| The same report again | Returns the first receipts, and changes nothing |
| Another report with a reported match's id | `Conflict` |
| The match exists | `NotFound` |
| It is registered to the reporting server (`register_instance`'s `server_id`) | `Unauthorized` |
| It is `Running` | `Conflict` |
| The activity is the match's. Every player is in the match, and none appears twice. No contribution is over `max_contribution`, and the match was no longer than `max_duration_s`. Each vehicle belongs to its player. | `Implausible` |
| No player is a sandbox account | `Unauthorized` |

The limits are `data/economy.ron`'s `matches` section.

## What it does

For each player, in the report's order:

1. **Loot:** rolls the activity's table with the contribution score and the
   pity counter, and moves the counter
   ([Loot rolls](loot.md); the same rolls as Phase 2).
2. **Damage:** each fitted part's condition drops by its `part_damage`,
   never below 0. A `wrecked` vehicle is wrecked for good only in an
   activity listed in `matches.persist_wrecks` (FATE-62's flag). There the
   damage goes on the wreck for `break_down` instead. The repo lists
   `activity.scrapyard_brawl`.
   **A loaner costs nothing, in every activity:** it takes no wreck and no
   condition damage, and gives no parts back. It is lent to a player whose own
   vehicles are wrecked, so there is nothing of theirs to lose. The report is
   accepted, and everyone in it gets their loot, mmr and result.
3. **Run lock:** the vehicle's run lock is released.
4. **mmr:** moves (below), with an audit row whose `delta` is the change.
5. **Result row:** a `match_result` row holds the line, the mmr before and
   after, and the receipt.

Then the match becomes `Reported`. It still holds its players' seats until
the orchestrator's `close_match`. Their ticket shows `Ready` meanwhile, since
the server still shows the results. A reported match can't go back to the
queue.

`fate-tools admin revert` on a report takes back its items and materials.
mmr, condition and wrecks stay, like the other `Vehicle` and `ItemChanged`
audit rows.

## Delivering the report

At the end of a match, `fate-server-activity` builds the report from the
standings (`fate_server_activity::report::build`) and signs it with its
`--key`, then delivers it (`report::deliver`). Before the first try it
writes the report to the spool, `/var/lib/fate/reports/<match id>.bin`, and
it removes the file once the store has the report.

```mermaid
flowchart LR
  end["match ends"] --> build["build: standings to report"]
  build --> sign["sign (--server-id, --key)"]
  sign --> spool[("spool/<match id>.bin")]
  spool --> send{"report_match_result"}
  send -->|ok| done["remove from spool"]
  send -->|"store unreachable"| wait["wait 1, 2, 4 … 60 s<br/>for up to 10 min"] --> send
  send -->|refused| keep["stays in spool"]
  wait -->|gave up| keep
  keep --> replay["fate-tools admin replay-report"] --> send
```

| From the standings | Rule |
| --- | --- |
| `contribution` | score × the activity's `results.contribution_per_point`, rounded. The yard skirmish uses 100 a wreck, as Brawl's 100 × kills |
| `placement` | competition ranking (1, 1, 3) by team score in a team activity, else by player score |
| `completed` | still connected at the end |
| `wrecked` | the slot's vehicle was wrecked while the match ran |
| `vehicle`, `part_damage` | empty for now: the server cannot name the store's items until it loads players' loadouts |

Only `Backend` errors (the store could not be reached, or failed inside)
are retried, with waits from `data/match_reports.ron`: 1 s doubling to 60 s,
for at most 600 s. Any other error is the store's answer, and the same
report gets the same answer again. Sending twice is always safe. A store
that applied the report but lost the reply returns the same receipts to the
retry, and grants nothing more.
`crates/server-activity/tests/report.rs` checks a store that is down, one
that loses the reply, one that never comes back (then `replay-report`), and
a refusal that is not retried.

```sh
fate-tools admin replay-report /var/lib/fate/reports/*.bin --url http://127.0.0.1:3010 --db fate-meta
```

## mmr

A per-activity Elo (07b §7), starting at `data/meta.ron`'s `mmr_start` and
moving by `matches.mmr_k` (`fate_meta::mmr`). A match has many players, so
each player rates against every player with a different placement and takes
the mean:

$$
E_{ij} = \frac{1}{1 + 10^{(r_j - r_i)/400}}, \qquad
S_{ij} = \begin{cases} 1 & \text{$i$ placed above $j$} \\ 0 & \text{below} \end{cases}, \qquad
\Delta_i = \operatorname{round}\!\Big(K \cdot \frac{1}{n_i} \sum_{j:\,p_j \ne p_i} (S_{ij} - E_{ij})\Big)
$$

Teammates share a placement, so they never rate against each other. A
player alone in their placement, or with no one else in the match, keeps
their rating. The maths is `libm`, so the memory store and the SpacetimeDB
module (wasm) get the same bits.

**Worked example** (K = 24):

- A 6v6 where everyone is at 1000. Each winner rates against six losers
  with $E = 0.5$, so $\Delta = \operatorname{round}(24 \times 0.5) = +12$,
  and each loser gets −12.
- An upset: a 1000 player beats a 1200 player. For the favourite,
  $E = 1 / (1 + 10^{-200/400}) = 0.760$, so it loses
  $\operatorname{round}(24 \times 0.760) = 18$. The underdog gains 18.

```vegalite
{"width": "container", "height": 220,
 "title": "mmr change for a win or a loss against one opponent (K = 24)",
 "data": {"values": [
   {"d": -400, "result": "win", "delta": 2}, {"d": -400, "result": "loss", "delta": -22},
   {"d": -300, "result": "win", "delta": 4}, {"d": -300, "result": "loss", "delta": -20},
   {"d": -200, "result": "win", "delta": 6}, {"d": -200, "result": "loss", "delta": -18},
   {"d": -100, "result": "win", "delta": 9}, {"d": -100, "result": "loss", "delta": -15},
   {"d": 0, "result": "win", "delta": 12}, {"d": 0, "result": "loss", "delta": -12},
   {"d": 100, "result": "win", "delta": 15}, {"d": 100, "result": "loss", "delta": -9},
   {"d": 200, "result": "win", "delta": 18}, {"d": 200, "result": "loss", "delta": -6},
   {"d": 300, "result": "win", "delta": 20}, {"d": 300, "result": "loss", "delta": -4},
   {"d": 400, "result": "win", "delta": 22}, {"d": 400, "result": "loss", "delta": -2}
 ]},
 "mark": {"type": "line", "point": true, "tooltip": true},
 "encoding": {
   "x": {"field": "d", "type": "quantitative", "title": "opponent's rating − yours"},
   "y": {"field": "delta", "type": "quantitative", "title": "mmr change"},
   "color": {"field": "result", "type": "nominal", "title": null}
 }}
```

FATE-60's queue entries carry the player's mmr for the activity when they
queue, which the snake draft balances teams with.

## Tables

| Table | Key | Holds |
| --- | --- | --- |
| `match_instance` (FATE-60) | match id | gains `server_id`, and state 3 for `Reported` |
| `match_result` | id; indexed by match and owner | one player's line: placement, contribution, mmr before and after, and the bincode of `MatchResultRow` |
| `activity_mmr` | id; indexed by owner | one account's mmr in one activity |

The memory store keeps the same in maps. Its solo snapshot leaves them out,
like the queue, because a solo store never takes a server's report.

## The results screen

The client reads its line back with `match_result(match_id)` once the server has closed the match
(`fate_net::lobby::MatchFlow`, Reporting), then reads `my_items` until every item on the receipt
is there. The screen shows the placement (`1st`), the score line (contribution and match length),
the role with what it earned, the rating before and after, and each drop in its tier's colour,
marked "on its way…" until it arrives. Continue goes back to the title. See
[The player's way through it](matchmaking.md#the-players-way-through-it).

## Testing

- The conformance suite runs on both stores. `match_reports_follow_the_match`
  covers each refusal above: no match, an unknown server, another server's
  match, and six signed cheats. It also checks the mmr of a 1v1 at the start
  rating (±12), the stored line and receipt, the condition drop, no
  permanent wreck outside `persist_wrecks`, and a repeat that changes
  nothing. `a_match_through_the_queue` runs FATE-60's flow end to end:
  enqueue, claim, report before registering (refused), register, report,
  requeue refused, close, queue again.
- `crates/meta-memory/tests/match_wrecks.rs`: the wreck rule with
  `persist_wrecks` on and off, and a report naming a loaner: both players
  are credited and the loaner is untouched, in both kinds of activity.
- `fate_meta::mmr`'s unit tests: even teams, an upset, ties, and a
  free-for-all that sums to about zero.
- `crates/server-activity/tests/match_loop.rs`: the whole loop on the
  memory store, from two players queueing to their results and drops
  (FATE-60). The real server signs and spools its report, and the dev host
  delivers it.

!!! warning "Differences from Plane (FATE-61, 07b §8)"
    - **The reducer is `report_match_result(auth, report)`**, Phase 2's
      `grant_loot` renamed and extended. The server id and the signature are
      in `ServerAuth`, and the match id is in the report. Plane writes
      `report_match_result(server_id, match_id, payload, sig)`.
    - **Wrecks are on each player's line** (`vehicle`, `wrecked`,
      `part_damage`), not in a separate `wrecks: [WreckEvent]` list. A
      report says what happened to each player's own vehicle, which is all
      the store keeps.
    - **The signature is the store's usual one:** ed25519 over a context
      string and the bincode of the report, which contains the match id, with
      no blake3 step. Plane writes ed25519 over `blake3(match_id ‖ payload)`.
      ed25519 hashes its message itself (SHA-512), so the pre-hash adds
      nothing, and every other trusted call is signed this way.
    - **The match stays seated after the report** until `close_match`, so
      FATE-60's orchestrator keeps one place where seats and vehicles are
      freed.
    - **Contribution is score × `contribution_per_point`** from the
      activity's `results`, until FATE-62 and FATE-63 bring their full
      formulas.
    - **Reports carry no vehicles or part damage yet.** The server would have
      to know each player's store items, which comes with loading loadouts
      from the store. Until then the store applies no damage from a match.
    - **Still to come in FATE-61:** the client's results screen. The
      "e2e Brawl with bots" check waits for FATE-62 and for the transport
      carrying real players' tokens: bots have no accounts.
