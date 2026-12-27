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
      materials have since been spent. Both are `Conflict`.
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
