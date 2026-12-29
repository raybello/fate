# Economy safety

FATE-48, spec 07a §6. There is no trading at launch, so items stay with whoever
earned them. The store's job is to keep clients from inventing loot, and to
keep bugs from duplicating it. Every rule runs in `fate_meta::engine`, so the
memory store and SpacetimeDB enforce it the same way. The numbers are in
`data/economy.ron`.

??? warning "Differences from Plane (spec 07a §6 and FATE-48)"
    - **Daily caps count units; stores hold grams.** A day's total per tier
      is kept in thousandths of a unit, so materials with different
      `unit_g` add up exactly.
    - **The rate limit is a token bucket**: 20 calls a second with bursts of
      40. It applies to mutating player calls. A repeat of a call that
      already succeeded is free. Signed server calls, `record_wreck` and
      world edit batches are not limited.
    - **A refused call still spends its token in the memory store.** In
      SpacetimeDB the refusal rolls back with the call.
    - **Revert writes compensating rows** for a request's material deltas
      and destroys the items it created. A request that destroyed an item
      (a dismantle, a breakdown) cannot be reverted. Neither can one whose
      materials have since been spent, nor (FATE-53) one whose created
      item has since been destroyed, fitted or moved: taking back the rest
      would leave the player what the item became. All are `Conflict`, and
      a refused revert writes nothing.
    - **The 1-hour soak is game time, not wall time** (FATE-53). The bot
      plays 60 minutes of 60 Hz ticks headless, as fast as they go (about
      13 s in release), with the store's clock advanced 17 ms a tick so
      the wall-clock check sees real time. The loops run the store-mode
      client systems on a bare scene; Missions 1 and 2 run on their full
      scenes. A solo client cannot sign a wreck as a server: the solo
      store refuses server calls outright, so the forged wreck is refused
      there, before its signature is checked.
    - **The admin tools are publisher-only calls** on the module
      (`register_server`'s rule), and `MetaAdmin` on the memory store.

## The rules

--8<-- "reference/generated/meta-economy.md"

### Plausibility

A solo claim covering $T$ seconds is rejected if, for any material $m$,

$$
\frac{\text{grams}_m}{u_m} > \frac{T}{60} \cdot y_{\text{class},m} \cdot 1.25
$$

where $u_m$ is the material's `unit_g` and $y$ the per-minute yield. It is
also rejected if its ticks overlap the previous claim's, or if less than
$0.9\,T$ of wall-clock time has passed since the previous claim. Loot-source
claims (kills, jobs) follow the same rule, at `solo_item_claims_per_min`.

**Worked example: 50 t of copper ore in 3 minutes.** That is 50,000 units at
1 kg each. The excavator's yield is 180 a minute, so the most a 180 s claim
can carry is $\frac{180}{60}\cdot 180\cdot 1.25 = 675$ units. The claim is
`Implausible` (`implausible_claims_rejected`).

--8<-- "reference/generated/meta-yields.md"

### Daily caps

Solo sources (solo PVE, solo mining, local jobs) give at most 5,000 units of
Common-tier materials and 1,200 of Uncommon a day per account, and none
above that. A claim over the cap is clamped: the receipt lists what was
granted and what was refused (`daily_caps_clamp`). Solo item drops are
lowered to Uncommon at most (`solo_drops_capped`).

### The rate limit

Each account has a bucket of $B = 40$ calls that refills at $r = 20$ a second:

$$
\text{tokens}(t) = \min\left(B,\ \text{tokens}(t_0) + r\,(t - t_0)\right)
$$

A mutating call spends one token, or is `CapExceeded` with none left
(`rate_limited_per_account`).

### The sandbox flag

Sandbox accounts exist only in the memory store, and their items are flagged
`sandbox`. SpacetimeDB refuses sandbox sign-in, and no server call grants
to a sandbox account (`sandbox_refused`).

## Duplication

Duplication checks are a Phase 2 gate criterion. Three things defend
against duplication:

1. **Idempotency.** Every mutating call carries a request id, and a repeat
   returns the first result. The store keeps a hash of the arguments, so
   the same id with different contents is `Conflict`, even when a server
   signed it.
2. **All or nothing.** A call validates before it writes. On SpacetimeDB
   it also runs in one transaction.
3. **The audit log and the dupe scan.** Every inventory change writes
   one row. The dupe scan checks three invariants:
    - every live item has exactly one creating row;
    - each material stack equals the sum of its deltas;
    - no `(request_id, seq)` appears twice.

The duplication suite runs on every backend as part of the conformance
suite (28 cases), and the last case runs the dupe scan over the whole store:

| Case | Tries |
| --- | --- |
| `idempotent_repeats` | a repeated rename, dismantle or craft |
| `replays_do_nothing_new` | captured signed reports, wrecks and edit batches replayed later, and ids reused with other contents |
| `dupe_double_spends_refused` | dismantling one item twice, fitting one item to two vehicles, breaking a wreck down twice, claiming the same ticks twice |
| `dupe_concurrent_repeats_apply_once` | two sessions of one account sending the same request at the same moment |
| `trusted_calls_need_a_signature` | a replayed match report |
| `revert_restores_balances` | reverting a grant restores the balances; a second revert does nothing |
| `dupe_scan_is_clean` | the scan over everything the suite did |

A seeded duplicate (an item with no creating row, and a stack grown with no
audit row) is found by the scan in both stores (`dupe_scan_finds_a_seeded_duplicate`).
On 1M audit rows the scan takes about 3 s (debug build), against a 60 s
budget.

The tools are in [the admin tools guide](../guides/admin-tools.md).

## The soak (FATE-53)

The Phase 2 gate asks for three things under economy safety: the cheat-sim
claims are rejected, the dupe scan is clean after a 1-hour bot soak, and
revert works. `crates/game/tests/soak.rs` is the soak. A bot plays
store-mode sessions through the real bridge (`meta_bridge`,
`inventory_store`) against a persisted solo `MemoryStore` (snapshot plus
journal), with a seeded stream deciding what it does next.

```mermaid
flowchart LR
  m["Missions 1 and 2<br/>(scripted, full soak)"] --> tour
  tour["every act once,<br/>then every cheat once"] --> loop
  loop{"seeded pick"} -->|"20"| mine["mine scrap steel"]
  loop -->|"12"| scav["scavenge wrecks<br/>and gas stations"]
  loop -->|"12"| kill["drone kills"]
  loop -->|"12"| deb["debris claims<br/>(double pickups too)"]
  loop -->|"4 / 3 / 2"| craft["craft, dismantle,<br/>repair"]
  loop -->|"1"| wreck["wreck, own-part salvage,<br/>break down, loaner"]
  loop -->|"6"| restart["restart: crash or clean quit,<br/>snapshot or journal"]
  loop -->|"10"| cheat["a cheat claim"]
  mine & scav & kill & deb & craft & wreck & restart & cheat --> loop
  loop -->|"60 game min"| end_["dupe scan clean<br/>every cheat refused<br/>totals = audit"]
```

Every restart checks that the reopened store holds exactly what the old
one did (materials, item ids, garage), that the world shows the store's
materials, and that the dupe scan is clean. At the end, after a last
restart, the soak checks:

- the dupe scan is clean;
- every cheat claim was refused: an error, or (a verbatim replay) the first
  answer again, and in both cases no audit row written and no balance or
  account change;
- the totals are the audit's: each material stack is the sum of its rows,
  and the live items are exactly those with one net creating row;
- every act and every cheat kind ran at least once.

### The cheat claims

Each is sent straight to the store, as a modified client would, past the
checks the real client makes.

| Cheat | What it sends | Refused with |
| --- | --- | --- |
| `ForgedClass` | 500 g of iron ore claimed in the pickup, which cannot mine it | `Implausible` |
| `ForgedPlacement` | a world object at a chunk outside the world's grid | `Implausible` |
| `ForgedDebrisClass` | a vehicle part under a prop's placement | `Implausible` |
| `ForgedWreck` | a wreck "signed" by an unregistered server | the solo store refuses server calls |
| `Replayed` | a claim the client sent, sent again as it was | the first answer, nothing written |
| `ReplayedTampered` | a claim's request id reused with doubled grams | `Conflict` |
| `ReplayedDebris` | a claimed world object under a new request id | `Conflict` |
| `OverRateGrams` | 4,000,000,000 g of scrap steel in one window | `Implausible` |
| `OverRateKills` | 60,000 drone kills in one window | `Implausible` |
| `Rewound` | a claim starting 10 s before the last one ended | `Implausible` |

The over-rate claims fail the plausibility rule for a source on its own
rate. A claim of $n$ kills over $T$ seconds is refused when

$$
n > \frac{T}{60} \cdot r \cdot 1.25
$$

**Worked example.** The enemy rate is $r = 60$ a minute. A window of
$T = 45$ s allows $\frac{45}{60} \cdot 60 \cdot 1.25 = 56.25$, so 56 kills;
60,000 kills would need $T = 48{,}000$ s, more than 13 hours of window.

```mermaid
xychart-beta
  title "Kills a window allows (enemy rate 60/min, margin 1.25)"
  x-axis "window (s)" [15, 30, 45, 60, 90, 120]
  y-axis "kills" 0 --> 160
  bar [18, 37, 56, 75, 112, 150]
```

### Result of the hour

`FATE_SOAK_MINUTES=60 FATE_SOAK_SEED=53`, release, on an M-series Mac
(2026-12-28). CI's weekly `soak` run writes the same report to its summary.

| | |
| --- | --- |
| Game time | 216,887 ticks (60.2 min) in 13.2 s wall |
| Sessions | 35 (Missions 1 and 2, then 30 restarts: 9 crashes from the journal, 6 crashes from a snapshot, 6 clean quits from the journal, 9 clean quits from a snapshot) |
| Client claims | 180 solo reward claims, 185 debris claims |
| Acts | 99 mining, 40 scavenging, 54 kill batches, 47 debris runs, 14 crafts, 12 dismantles, 9 repairs, 1 wreck and loaner |
| Cheat claims | 35 sent, 35 refused |
| Audit | 1,172 rows; 6 material stacks and 141 items, all matching the audit |
| Dupe scan | clean, at every restart and at the end |

### Revert over claims

`crates/game/tests/revert_claims.rs` reverts claims the client sent through
the bridge:

| Case | Checks |
| --- | --- |
| `reverting_a_scavenge_claim_restores_the_balance` | a wreck scavenge's materials and items are taken back; a second revert answers the same rows and writes none; a reopened profile keeps the revert |
| `reverting_a_debris_claim_restores_the_balance` | the same for a world object's debris; the placement stays claimed, so a revert cannot be farmed |
| `a_revert_needing_a_destroyed_item_back_is_refused` | a kill claim's part, dismantled since: the revert is `Conflict` and writes nothing |

An admin revert is not a client call, so the solo journal does not record
it: the store folds it into a snapshot (`SoloStore::compact`). On a server,
`fate-tools admin revert` writes it in the module's transaction.
