# Persistence

Everything persistent in Fate (accounts, items, perk rolls, materials, world
edit logs and, in Phase 3, matchmaking) goes through the `fate-meta` trait
([meta](meta.md), FATE-42; spec 07a §1). The SpacetimeDB module and its adapter (FATE-43; 07a
§2) implement that trait.

**Hosting.** The data runs on SpacetimeDB Maincloud (Pro plan), as three
databases: meta, world edit logs and matchmaking. CI and development run a
local `spacetime start`, pinned to v2.19.0. The licence reading, the costs per
1k MAU, the memory limits, the latency and the exit path to Postgres are in
[ADR 0010: SpacetimeDB licence and hosting](../adr/0010-spacetimedb-hosting.md).

```mermaid
flowchart LR
  game[fate-game / tools / servers] --> trait[fate-meta: MetaStore]
  trait --> mem[fate-meta-memory<br/>tests, sandbox, balance sim]
  trait --> stdb[fate-meta-spacetime<br/>FATE-43]
  trait -. exit path .-> pg[fate-meta-postgres<br/>if ever needed]
  stdb --> mc[(Maincloud<br/>meta · world logs · matchmaking)]
```

??? warning "Differences from Plane (spec 07a §2 and FATE-43)"
    - **There is one procedure, not a reducer per method.** Every
      `MetaStore` call is `meta_call(bytes) -> bytes`: a bincode
      `fate_meta::wire::Call` in, and a `Result<Reply, MetaError>` out. It
      runs the shared `fate_meta::engine` in one transaction. Procedures
      return values, which reducers cannot, so receipts and new ids come
      straight back. The only reducers are `init` and `register_server`; the
      only public view besides `my_*` is `build_info`.
    - **The rules are not written in the module.** The module is storage
      and identity. The same engine runs in `fate-meta-memory`, so the two
      backends cannot drift.
    - **Multi-column keys are auto-increment ids plus an index.** For
      example, `perk_roll` is keyed by `id` and indexed on `item`. Each
      per-owner table has an `owner` index, so the views filter directly.
    - **The module adds tables:** `config` (seed, publisher, id counter, dev
      clock), `request_result` (results for idempotent repeats), `match_queue`
      for the run lock, and `activity_pity`. It also adds a `my_tuning` view.
    - **Signatures are ed25519 over the `fate_meta::signing` bytes**, not
      over `blake3(match_id || payload)`. The match id is inside the signed
      report, and a context string stops one call's signature being
      replayed as another.
    - **It is one database for now.** ADR 0010 plans three databases (meta,
      world logs, matchmaking). Splitting them means routing in the adapter;
      the engine does not change.
    - **There is no content yet.** The production build has an empty catalog
      and no loot, so sign-in fails until FATE-45 builds the catalog from
      `data/parts` and FATE-44 adds the roller. The conformance build uses the
      suite's fixtures.
    - **CI runs the pinned release binary in the job**, not in a service
      container. It is the same binary as the dev script, from the shared
      cache.

## The module

`backend/spacetime/` is a Rust SpacetimeDB module, pinned to `spacetimedb =
"=2.19.0"`, and outside the game workspace. It is published as wasm32.

```mermaid
sequenceDiagram
  participant A as fate-meta-spacetime (one connection per session)
  participant M as module: meta_call
  participant E as fate_meta::engine
  participant T as tables
  A->>M: bincode Call (identity = ctx.sender)
  M->>T: account by identity
  M->>E: Engine::<method>(TxDb, Actor, args)
  E->>T: validate, then write rows + audit rows + request_result
  E-->>M: Reply or MetaError
  M-->>A: bincode Result (an error rolls the transaction back)
  T-->>A: my_* view updates (subscriptions)
```

### Tables

All tables are private; clients read only through the views.

| Table | Columns | Keys |
| --- | --- | --- |
| `config` | id, owner (publisher), seed, next_id, clock_offset_ms | PK id |
| `account` | id, identity, display_name, created_ms, lineage, flags, utilities, last_claim_end, last_claim_at, selected_vehicle | PK id, unique identity |
| `item_instance` | id, owner, archetype, rarity, condition, origin, sandbox, equipped_vehicle (0 = none), equipped_slot (anchor hash), source | PK id, IDX owner, IDX equipped_vehicle |
| `perk_roll` | id, item, owner, column, option_a, option_b, selected | PK id, IDX item, IDX owner |
| `item_tuning` | id, item, owner, stat, level | PK id, IDX item, IDX owner |
| `material_stack` | id, owner, material, amount | PK id, IDX owner |
| `daily_yield` | id, owner, day, material_tier, amount | PK id, IDX owner |
| `pattern_unlock` | id, owner, archetype, unlocked, unlocked_perks, dismantle_count | PK id, IDX owner |
| `vehicle` | id, owner, class, name, frame_item, state, loaner, wreck_damage | PK id, IDX owner |
| `activity_pity` | id, owner, activity, runs | PK id, IDX owner |
| `project_progress` | id, owner, project, materials_in | PK id, IDX owner |
| `world` | id, owner, seed, kind, settings_ron, gen_version, members | PK id, IDX owner |
| `chunk_edit_log` | id, world, cx, cy, cz, seq, op_bytes (16 B) | PK id, IDX world, IDX (world, cx, cy, cz) |
| `chunk_snapshot` | id, world, cx, cy, cz, upto_seq, object_key | PK id, IDX world, IDX (world, cx, cy, cz) |
| `match_queue` | account, ticket, activity, vehicle | PK account |
| `server_key` | server_id, pubkey (ed25519), role, revoked | PK server_id |
| `request_result` | request_id (u128), owner, method, outcome (bincode) | PK request_id |
| `audit_log` | id, at_ms, actor, owner, server, request_id, seq, kind, item, vehicle, material, delta, note | PK id (auto), IDX actor, IDX owner |

### Views

Each view finds the caller's account by `ctx.sender()` and returns only
rows with that `owner`:

| View | Rows |
| --- | --- |
| `my_account` | the caller's account |
| `my_items` | `item_instance` |
| `my_perks` | `perk_roll` |
| `my_tuning` | `item_tuning` |
| `my_materials` | `material_stack` |
| `my_patterns` | `pattern_unlock` |
| `my_garage` | `vehicle` |

`subscribe_inventory` subscribes to the first five views on the session's
own connection, and turns their inserts and deletes into `InventoryDelta`s.
An update arrives as a delete and then an insert.

### Calls and trust

- **Player calls** act for `ctx.sender()`'s account. `SignIn` creates the
  account and the starter kit on the first call.
- **Trusted calls** (`grant_loot`, a server-signed `record_wreck`, and world
  calls from a world server) carry an ed25519 signature over
  `fate_meta::signing::<call>`. The module checks it against `server_key`,
  whatever connection the call arrives on.
- **`register_server`** answers only the publisher (`config.owner`, the
  identity that ran `init`), in every build. A server key can grant loot, so
  nobody else can add one.
- **The dev calls** (`DevAdvanceClock`, `DevCheckInvariants`) exist only in
  the dev build, and answer only its publisher. The production build refuses
  them even from the publisher. `production_build_refuses_non_owners` checks
  both builds in CI.
- **A repeat must match.** `request_result` keeps a hash of each call's
  arguments. A captured signed call replayed later returns its first result
  and changes nothing. The same request or match id with different
  contents is `Conflict`, even when validly signed (`replays_do_nothing_new`).
- **Publishing has one path.** Only `tools/dev/spacetime.sh up` publishes
  the dev build, and only to `127.0.0.1`. `tools/dev/spacetime.sh publish
  <server> <database>` is the only path anywhere else. It always builds
  without dev features, and afterwards checks the public `build_info` view
  (`dev_build`, recorded in `config` at `init`) and fails if it is true. The
  module cannot see which host it runs on, so it cannot refuse a dev build
  away from localhost itself. Its dev calls answer the publisher alone, so a
  dev build published by mistake still gives nobody else any power.
- **The admin calls** (`AdminAudit`, `AdminRevert`, `AdminDupeScan`)
  answer only the publisher, in every build. They back `fate-tools admin`
  ([guide](../guides/admin-tools.md)). `DevSeedDuplicate` (dev build,
  publisher only) corrupts a separate test database (`fate-meta-dupe`) so
  the dupe scan has something to find.
- **The rate limit** is the engine's token bucket, kept on the `account`
  row (`bucket_milli`, `bucket_at_ms`). A refused call rolls back with its
  transaction.
- **Sandbox sign-in** is refused by the adapter, and the module never writes
  a sandbox row.

### Budgets (FATE-43)

Measured by `budgets_with_200_and_500_items` against a local standalone
v2.19.0 on an M-series Mac:

| Budget | Limit | Measured |
| --- | --- | --- |
| A call with 200 items (client round trip, so the reducer time is less) | 1 ms in the module | 1.5–1.9 ms round trip p50 |
| The initial `my_items` subscription, 500 items, localhost | 300 ms | 4–7 ms |
| The conformance suite, 28 cases | 5 s | 1.4 s |

Running it locally is covered in [the dev backend guide](../guides/dev-backend.md).
