# meta: the persistence interface

FATE-42, spec 07a §1. Everything persistent passes through one trait,
`fate_meta::MetaStore`: accounts, inventory, items, perk rolls, crafting,
garages and wrecks, settlements, world edit logs and matchmaking. Each backend
is one adapter crate. Replacing SpacetimeDB with Postgres changes only that
adapter. The hosting decision is
[ADR 0010](../adr/0010-spacetimedb-hosting.md) (FATE-41); the SpacetimeDB
schema is in [Persistence](persistence.md).

```mermaid
flowchart LR
  subgraph callers
    game[fate-game<br/>loot rolls FATE-44]
    client[clients<br/>garage, workbench]
    servers[activity and world servers]
    tools[fate-tools<br/>balance sim, admin]
  end
  callers --> trait["fate-meta<br/>MetaStore (async, object safe)"]
  trait --> mem["fate-meta-memory<br/>tests · sandbox · balance sim"]
  trait --> stdb["fate-meta-spacetime<br/>FATE-43"]
  trait -.-> pg["fate-meta-postgres<br/>exit path"]
  suite[["fate_meta::conformance::run"]] -. every adapter passes .-> mem & stdb & pg
```

??? warning "Differences from Plane (spec 07a §1 and FATE-42)"
    - **Every mutating method takes a `RequestId`** (`u128`), as FATE-42
      asks. The 07a signatures only show it inside requests. `CraftRequest`
      and `SoloRewardClaim` carry theirs, and `report_match_result` uses the match
      id.
    - **Added methods:** `unequip` and `rename_vehicle` (07a §2 lists them as
      reducers). `inventory` also returns pattern progress (the `my_patterns`
      view).
    - **`edits_since` takes a `WorldAuth`.** The 07a signature has no caller,
      but chunk logs are private to world members (07a §2).
    - **`subscribe_inventory` returns a `Result`**, so a bad session fails
      instead of giving an empty stream.
    - **Audit rows are unique on `(request_id, seq)`.** 07a §2 makes
      `request_id` unique, but §2 also asks for one row per inventory change,
      and one request (a breakdown, say) changes many rows.
    - **Content ids are hashes of the data keys.** `ArchetypeId(u32)`,
      `MaterialId(u16)` and the rest are `xxh3("tire.all_terrain")`
      truncated. Phase 1 data is keyed by string, and 07a's `MaterialId` enum
      says "data-driven ids later". `Catalog::add_*` refuses a collision.
    - **Loot claims name sources, never items.** `ItemClaim { source, count }`:
      the store rolls each one, so clients never roll loot.
    - **Rules live in `data/meta.ron`.** It also reads the tiers from
      `data/rarity.ron` and the repair fraction from `data/crafting.ron`.
      FATE-48 may move the §6 numbers to `data/economy.ron`.
    - **The memory store checks signatures with a keyed hash.** The
      SpacetimeDB module uses ed25519 (FATE-43).
    - **Edits are opaque 16-byte `EditRecord`s.** The world crate (FATE-47)
      owns the layout; 07a §7's typed `EditOp` lives there.
    - **Added world reads:** `world` (seed and settings) and `chunks` (the
      chunks with edits or a snapshot, so a save opens without a scan).
      Worlds have a `WorldKind`, and activity maps refuse edits.
    - **Garage calls for FATE-98:** `assemble` (frame plus parts makes a
      vehicle), and `select_vehicle` and `release_vehicle` (the run lock,
      which `enqueue` also takes). A locked vehicle cannot be refitted.
    - **Mounts are anchors.** `MountSlot` is the hash of the anchor name
      (`"ANCHOR_wheel_fl"`), matching FATE-98's loadouts; 07a's
      `equipped_slot` column holds that `u32`.
    - **The garage rules come from `data/garage.ron` (FATE-98):** the
      capacity, the Exotic limits, the needed part kinds, the name length
      and the loaner. `meta.ron` does not repeat them. A mount's slot kind is
      its part kind's name (`"Tire"`), so `needs` applies directly: needed
      parts can be swapped but not taken off.
    - **A repeat must match.** The engine stores a hash of each call's
      arguments with its result. Reusing a request id (or a match id) with
      different contents is `Conflict`, even when a server signed it.
    - **Material amounts are grams** (FATE-45), as in the Phase 1
      inventory. Caps, yields, loot amounts and the starter kit are in units,
      converted with each material's `unit_g`.
    - **`refine`** runs a refining recipe (FATE-45).
    - **Chips and lineage** (FATE-51): `equip_chip`, `unequip_chip` and
      `select_lineage` act on the account, so they follow the player across
      vehicles.
    - **The starter kit is Mission 1's start** (FATE-136, matching the
      FATE-43 text). It is the pickup on four Common street tyres at
      450 per mille (`fitted_condition`, Mission 1's worn tyres), with no
      spare items, 50 scrap steel, the all-terrain tyre pattern and the
      workbench. Before this it had all-terrain tyres and four spares. The
      conformance suite gets its spare tyres from a fixture source.
    - **The starter pickup is armed** (FATE-62, owner-approved 2026-12-31):
      `starter.weapons` fits a Common `weapon.mg_light_rapid`, the lightest
      gun, to its light hood mount, at full condition, so it plays Scrapyard
      Brawl as it is. An account made before that, whose starter pickup still
      has no weapon, gets the gun on its next sign-in, once
      (`Engine::arm_starter`, request `arm_req`).
    - **The rate limit** (FATE-48) is a token bucket in the engine, from
      `data/economy.ron`. The admin tools are `MetaAdmin` (`audit`,
      `revert`, `dupe_scan`), separate from `MetaStore`. `project_progress` reads a settlement project, loaded from
      `data/settlements/projects.ron` (FATE-52's file, in units).

## The trait

The trait is async (`async_trait`) and object safe, so callers hold
`Arc<dyn MetaStore>`. Every method returns `MetaError`. The types derive serde
and encode with bincode through `bincode::serde`. The crate builds for
native and wasm32 and has no internal dependencies.

| Group | Methods | Who calls it |
| --- | --- | --- |
| Identity | `sign_in`, `account` | client |
| Inventory | `inventory`, `subscribe_inventory`, `equip`, `unequip`, `select_perk` | client |
| Loot | `claim_solo_rewards` (claims only), `report_match_result` (signed, FATE-61; [Match results](match-results.md)) | client, activity server |
| Crafting | `craft`, `dismantle`, `tune`, `repair` | client |
| Garage | `garage`, `rename_vehicle`, `assemble`, `select_vehicle`, `release_vehicle`, `record_wreck` (solo or signed), `break_down` | client, servers |
| Settlements | `contribute` | client |
| Worlds | `create_world`, `world`, `chunks`, `append_edits`, `edits_since`, `put_snapshot` | client, world server |
| [Matchmaking](matchmaking.md) | `enqueue`, `dequeue`, `ticket` | client |
| [Matchmaking](matchmaking.md) | `queue_depths`, `claim_match`, `register_instance`, `open_matches`, `close_match` | orchestrator |

The rules every backend keeps:

- **Server-authoritative.** No method takes an item, a rarity or a perk roll
  from a client. Rolls run inside the store through the injected
  `LootRoller`, which `fate_meta::loot::LootLibrary` implements ([loot rolls](loot.md), FATE-44).
- **Idempotent.** Repeating a call that succeeded returns its first result
  and applies nothing. Reusing a request id for a different call, or for
  the same call with different arguments, is `Conflict`. A failed call changed nothing, so it can be retried.
- **All or nothing**, with one audit row per inventory change.
- **One account or one world per call.** There is no trading, so a backend
  can shard by `AccountId` and `WorldId` (ADR 0010).

```mermaid
sequenceDiagram
  participant C as client
  participant S as MetaStore
  participant R as LootRoller
  C->>S: claim_solo_rewards(request_id, ticks, class, materials, [source × count])
  S->>S: plausibility (yield × T × 1.25, ticks, wall clock)
  loop each source × count
    S->>R: roll(source, seed(request, account, i), max = Uncommon)
    R-->>S: drops
  end
  S->>S: daily caps per tier (clamp, refuse the rest)
  S->>S: write items, stacks, audit rows
  S-->>C: GrantReceipt { items, materials, refused }
  C->>S: the same request_id again
  S-->>C: the same receipt, nothing applied
```

### Edit-log sequence numbers

Sequence numbers are per chunk and 0-based, and `next_seq` is the number
of edits:

- `append_edits(from_seq)` must start at `next_seq`, or it returns
  `Conflict`.
- `edits_since(seq)` is inclusive and skips edits the newest snapshot
  covers.
- `put_snapshot(upto_seq)` is inclusive and must be below `next_seq`.

The snapshot bytes are in object storage under `object_key`
(`worlds/{world}/chunks/{cx}_{cy}_{cz}/{upto_seq}.zst`). The server prunes
covered edits 24 h later.

## The engine

The rules are written once, in `fate_meta::engine::Engine`, over a small
`Db` trait of row reads and writes. Reads return owned rows, and lists come
back sorted by key. Every adapter runs the same engine:

- the memory store, over ordered maps;
- the SpacetimeDB module (FATE-43), over its tables inside a transaction;
- a Postgres service, over SQL.

An adapter maps its identity to an `AccountId` (an `Actor`), provides
storage, and moves the calls. Each engine call validates everything before
it writes, so a failed call leaves nothing behind, even on a backend with no
transactions.

```mermaid
flowchart LR
  store[adapter: MetaStore] -->|Actor + args| engine[fate_meta::engine::Engine]
  engine -->|rows| db[(Db: maps · STDB tables · SQL)]
  engine --> rules[MetaRules + Catalog]
  engine --> roller[LootRoller]
  engine --> verifier[ServerVerifier]
```

## What a store is built from

| Input | Type | Source |
| --- | --- | --- |
| Rules | `MetaRules` | `data/meta.ron`, `data/rarity.ron`, `data/crafting.ron` (`MetaRules::load`, or `from_ron` on wasm) |
| Content | `Catalog` | archetypes (kind, slot, base cost, tier materials, tunable stats), vehicle classes and slots, material tiers, projects. FATE-45 builds it from `data/parts` and `data/recipes`. |
| Loot | `dyn LootRoller` | FATE-44, pure and deterministic in `RollRequest::seed` |
| Servers | `dyn ServerVerifier` | `server_key` with ed25519 (FATE-43). The memory store uses `TestVerifier`. |
| Time | `dyn Clock` | daily caps and the wall-clock check. Tests use `ManualClock`. |

What each trusted call signs is defined once, in `fate_meta::signing`, so
the servers and the stores cannot drift.

## Rules

The economy and crafting numbers are generated from the data files:

--8<-- "reference/generated/meta-economy.md"

### Solo claim plausibility

A claim covering $T$ seconds is rejected if, for any material,

$$
\text{amount} > \frac{T}{60} \cdot y_{\text{class},\,\text{material}} \cdot 1.25
$$

where $y$ is the per-minute yield below. It is also rejected if its ticks
overlap the previous claim, or if less than $0.9\,T$ of wall-clock time has
passed since the previous claim (or since the account was made).

**Worked example: 50 t of copper ore in 3 minutes** (the FATE-48 cheat
test). An excavator mines 180 copper ore a minute, so a 180 s claim allows
at most $\frac{180}{60} \cdot 180 \cdot 1.25 = 675$ units (675 kg). The
claim of 50,000 units is about 74 times that, so it is `Implausible`. An
honest 40-minute claim of 6,000 iron ore is plausible (the limit is 9,000),
but the Common daily cap is 5,000, so 5,000 are granted and 1,000 refused.

--8<-- "reference/generated/meta-yields.md"

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "Most excavator ore a solo claim can carry against claim length, with the Common daily cap (tunable)",
  "width": "container",
  "height": 200,
  "layer": [
    {
      "data": {"values": [
        {"min": 0, "units": 0}, {"min": 5, "units": 1125}, {"min": 10, "units": 2250},
        {"min": 15, "units": 3375}, {"min": 20, "units": 4500}, {"min": 30, "units": 6750},
        {"min": 40, "units": 9000}, {"min": 60, "units": 13500}
      ]},
      "mark": {"type": "line", "point": true, "tooltip": true},
      "encoding": {
        "x": {"field": "min", "type": "quantitative", "title": "claim length (minutes)"},
        "y": {"field": "units", "type": "quantitative", "title": "most ore units (180/min × 1.25)"}
      }
    },
    {
      "data": {"values": [{"units": 5000}]},
      "mark": {"type": "rule", "strokeDash": [6, 4], "color": "#c62828"},
      "encoding": {"y": {"field": "units", "type": "quantitative"}}
    }
  ]
}
```

### Patterns, crafting and wrecks

```mermaid
stateDiagram-v2
  direction LR
  [*] --> Ok: starter kit or craft
  Ok --> Wrecked: record_wreck (solo, clamped, or signed)
  Wrecked --> BrokenDown: break_down
  BrokenDown --> [*]
  note right of BrokenDown
    parts come back with their perks and tuning,
    condition − max(damage, 300);
    the frame becomes 50 % of its cost in scrap steel
  end note
```

- **Patterns** unlock after 3 dismantles of an archetype, or from the
  starter kit. Each dismantle merges the copy's perks into
  `unlocked_perks`.
- **Crafting** needs the pattern, the utility for the rarity, one choice per
  random column from the unlocked perks, and the materials. A crafted item
  has one option per column. Exotics are never crafted.
- **The Exotic limit** is one Exotic part and one Exotic weapon per vehicle,
  checked at equip time.
- **The loaner pickup** appears in the garage whenever nothing else is
  drivable. It has no frame item and no parts, and it cannot be fitted, wrecked
  or broken down.

## The adapters

| Adapter | Crate | Sandbox | Use |
| --- | --- | --- | --- |
| Memory | `fate-meta-memory` | yes | tests, sandbox mode, the balance simulator |
| SpacetimeDB | `fate-meta-spacetime` (FATE-43) | refuses | production (Maincloud), and CI against a local standalone v2.19.0 ([persistence](persistence.md)) |
| Postgres | not written | refuses | the exit path in ADR 0010 |

The memory store keeps its `Db` tables behind one mutex. It is deterministic in
its seed: rolls, ids and session tokens all come from
`xxh3(seed, request, account, index)`, so two runs of the same calls produce
identical audit logs (`runs_are_deterministic`). `check_invariants` runs
07a §6's dupe-scan on its audit log:

- every item has exactly one creating row;
- every stack equals the sum of its deltas;
- no `(request_id, seq)` repeats.

| Budget (FATE-42) | Limit | Measured |
| --- | --- | --- |
| One memory-store call | 50 µs | about 3 µs (debug build, M-series Mac) |
| The conformance suite on the memory store | 5 s | about 5 ms (29 cases) |

## The conformance suite

`fate_meta::conformance::run(&harness)` (feature `conformance`) signs in
fresh accounts for every case, so it also runs against a persistent backend.
It derives its expected numbers from the `MetaRules` it is given, and uses a
fixture `catalog()` and `FixtureRoller`. The fixture roller deliberately
ignores the rarity cap, so the suite checks that the store enforces it.

| Case | Checks |
| --- | --- |
| `starter_kit_once` | the kit from `meta.ron` is granted once per account |
| `sessions_are_private` | a forged session fails; another player's items and vehicles are refused |
| `idempotent_repeats` | a repeated rename, dismantle or craft applies once; a reused id for another call is `Conflict` |
| `craft_needs_materials_pattern_and_tier` | `InsufficientMaterials`, no pattern, no smelter, Exotic |
| `craft_one_option_per_column` | perks must be unlocked; one choice per column; a crafted item has one option per column |
| `third_dismantle_unlocks_pattern` | the pattern unlocks on the 3rd copy, with the perks merged |
| `exotic_equip_limit` | one Exotic part and one Exotic weapon; slot kinds; an equipped item cannot be dismantled |
| `select_perk_on_double_column` | choosing between two options |
| `tuning_stops_at_cap` | the tier cap, Common untunable, cost k × tune cost |
| `wreck_then_breakdown_keeps_perks` | perks kept, condition − max(damage, 300), frame scrap, the loaner, the repair cost |
| `daily_caps_clamp` | 6,000 ore gives 5,000 and refuses 1,000; the cap is shared across the tier |
| `implausible_claims_rejected` | 50 t in 3 minutes, a material the class cannot mine, overlapping ticks, faster than the wall clock, 1,000 kills |
| `solo_drops_capped` | solo drops are at most Uncommon, with perks trimmed |
| `trusted_calls_need_a_signature` | forged, wrong-role and tampered reports fail; a replayed match grants once |
| `sandbox_refused` | a real backend refuses sandbox sign-in; the memory store flags its items, and servers cannot grant to them |
| `world_edit_logs` | world reads, sequence conflicts, member-only access, server appends, snapshots, activity maps refuse edits |
| `world_chunks_listed` | `chunks` lists each chunk with edits once, sorted, for members and world servers only |
| `inventory_subscription` | deltas arrive; another account's changes do not |
| `matchmaking_queue` | one ticket per account |
| `matchmaking_matches` | claim in ticket order, repeated claims, requeue with the old waiting time, tokens for every player, no queueing or releasing the vehicle during a match, vehicles freed at the end |
| `replays_do_nothing_new` | a captured signed report, wreck or edit batch replayed later changes nothing; the same match or request id with different contents is `Conflict`, even when validly signed; so is a player id reused with other arguments |
| `pity_counts_dry_runs_per_activity` | the pity counter counts dry runs per account and activity and resets on a Legendary (FATE-44) |
| `refine_needs_the_station` | refining needs its station, spends its inputs once, and refuses unknown recipes and short materials (FATE-45) |
| `chips_and_lineage_follow_the_account` | chips go in their own account slot only, swap, cannot be dismantled while slotted, and stay with the account; the lineage is chosen once, from the selectable ones (FATE-51) |
| `rate_limited_per_account` | a burst past `rate_limit_burst` is `CapExceeded`; another account is unaffected; the bucket refills (FATE-48) |
| `revert_restores_balances` | an admin revert of grants restores materials and items, repeats do nothing, a dismantle cannot be reverted, and the audit is per account |
| `dupe_double_spends_refused` | one item dismantled twice or fitted to two vehicles, a wreck broken down twice, and the same ticks claimed twice are all refused |
| `dupe_concurrent_repeats_apply_once` | two sessions of one account sending the same craft and rename at once apply them once |
| `dupe_scan_is_clean` | the admin dupe scan over the whole store after every other case |
| `assemble_select_release` | `assemble` from a loose frame and parts (mount kinds, one part per mount, parts already fitted, frames in use); the run lock from `select_vehicle` and `enqueue` blocks refits until `release_vehicle` or `dequeue` |

## The game bridge and the solo store (FATE-136)

The game reaches the store through a request bridge, `fate_game::meta_bridge`,
so the deterministic sim never waits on it.

```mermaid
sequenceDiagram
    participant Sim as sim system (tick t)
    participant Q as MetaRequests
    participant C as client (between ticks)
    participant S as MetaStore
    participant R as MetaReply (tick t+1)
    Sim->>Q: push(tick, player, Call)
    C->>Q: drain()
    C->>S: wire::call_store(call)
    S-->>C: Reply or MetaError
    C->>R: MetaInbox, delivered in FixedPreUpdate
    R-->>Sim: matched by request id
```

- **Requests** are `fate_meta::wire::Call`s with an id, the player and the tick.
  Ids are `xxh3_128(session nonce, player, tick, seq)`. The nonce is the
  client's (a clock reading), so a new play session never repeats an old
  session's ids in the store's idempotency table. Headless runs use a fixed
  nonce and a fresh store.
- **Replies** come back as `MetaReply` messages at a fixed point: the start of
  the next tick (`FixedPreUpdate`), before any `FixedUpdate` system. A loot
  drop appears only after the store's reply, in live play and in tests.
- **`wire::call_store`** runs a client's `Call` through any `MetaStore` and
  wraps the result as a `Reply`. Server, world-log, queue, admin and dev
  calls are refused.
- **Draining:** the client calls `SoloMeta::drain` after each frame. Headless
  tests call `meta_bridge::drain_blocking` with a `MemoryStore`, and
  `fate-sim-run` drains any scene that has `MetaRequests` against a fresh
  `MemoryStore` per run, on a clock that follows the ticks, so goldens replay
  exactly.

**The solo store** (`fate_meta_memory::persist`) is a `MemoryStore` for the
player's profile that survives restarts:

- a **snapshot** of the account-side tables and the credential subjects
  (`MemoryStore::snapshot`, `restore`). The world-log and queue tables are
  left out: `call_store` refuses those calls, so a solo store never fills
  them;
- a **journal** of each successful call that changes something, with the time
  it was made. Opening replays it over the snapshot at the recorded times
  (a clock override in the tables). The engine is deterministic, so the
  replay rebuilds the same rows, and the request table comes back too, so a
  replayed duplicate is still a duplicate. Every 64 entries, and on quit, the
  journal folds into a new snapshot;
- **storage** through `SoloStorage`. The clients keep the snapshot and the
  journal in two text slots of the save store they already have
  (`meta.<profile>.snapshot` and `.journal`): IndexedDB on the web, files on
  desktop (`client-web/src/solo_meta.rs`).

The solo store is built from `meta_bridge::solo_parts()`: the rules and the
content bundle the SpacetimeDB module embeds. The game's build script parses
those RON files and embeds them as one bincode file
(`fate_meta::content::encode_solo_bundle`), so the web build carries no RON
parser for them.

**Its cost in the web build.** The solo store adds about 0.22 MB gzip to the
wasm. Five measures keep it down:

| Measure | Why |
| --- | --- |
| Rules and content as build-time bincode | Removes the RON visitors for `Catalog`, `LootLibrary` and the rule files (about 0.1 MB gzip) |
| `call_store` generic over the store | Links only the store methods it calls, not the trait's whole vtable (world logs, the queue, admin) |
| `opt-level = "z"` for `fate-meta` and `fate-meta-memory` | These run a few calls a minute, so size matters more than speed (about 25 KB gzip) |
| One non-generic `decode_solo_bundle` | Its decoder is built once, inside `fate-meta` |
| No world-log or queue tables in the snapshot | Their encoders and decoders drop out | Profile 0 signs in with
`Credential::Dev { subject: "profile-0" }`, so its account is the same after
every restart.

The first step added the bridge and the persisted store. The garage came
next (below). Pickups, hauling, crafting, projects and loot follow in the
next FATE-136 PRs. Until then no scene pushes requests, so nothing in play
or in the goldens changes.

## The garage through the store (FATE-136)

??? warning "Differences from Plane (FATE-136 part 2), and what is next"
    - **The store mode is on in both clients** since part 3b; part 2
      added `StoreGarage` and the import with it off, until pickups,
      hauling and the workbench went through the store too (parts 3a and
      3b).
    - **The garage and inventory become a projection.** The roster, the pad
      and the sim keep their types (`Garage`, `Inventory`). Under the store
      mode those are rebuilt from the store after every op, never written on
      their own.
    - **The import replaces the starter kit.** A new store account gets the
      store's starter kit. On the first start with the store mode on, the
      save's garage and inventory take its place, once.
    - **Cargo stays in the save.** Cargo items (picked-up crates) are not
      store items. The projection keeps them from the save's inventory, and
      so do materials the store does not know.
    - **The cell's charge stays in the save** (FATE-97). It changes on
      every drive and has no economy, so it is not a store column. The
      projection keeps each vehicle's charge by vehicle id, and the save
      carries it as before. After the import, `renumber` gives the save's
      vehicles their new store ids, so each charge finds its vehicle.

`fate_game::garage::store::StoreGarage` is a `GarageStore`, the seam FATE-98
left for this. Each `GarageOp` runs the game's own checks on a copy of the
garage and inventory, the same refusals as `SoloGarage`. Then it makes the
store call the op was shaped after, and rebuilds the garage and inventory
from the store's `account`, `inventory` and `garage` views (`project`):

| `GarageOp` | Store call | Receipt from |
| --- | --- | --- |
| `Equip`, `Unequip` | `equip`, `unequip` | the items that left the vehicle, after the refresh |
| `Rename` | `rename_vehicle` | the game's check |
| `Assemble` | `assemble` | `Reply::Vehicle`: the store's new id |
| `BreakDown` | `break_down` | the store's `BreakdownReceipt` |
| `Select`, `Release` | `select_vehicle` (the loaner's store id for `Choice::Loaner`), `release_vehicle` | the choice |
| `StoreGarage::repair(item)` | `repair` | the new condition |

The ids are the store's: a garage vehicle's id is its `VehicleId`, and an
item's `instance_id` is its `ItemId`. `repair` takes any item the account
owns, fitted or not. The bill is the store's: $\text{cost} =
\text{repair\_cost}(\text{craft cost}, \text{count}, \text{missing},
\text{repair fraction})$, and an archetype without a recipe is refused
(`Locked`). With the store mode on, `note_wrecks` also pushes a
`record_wreck` request through the bridge, with each fitted item's id for
its anchor.

**Mapping.** Slots and conditions convert as follows:

| Game | Store |
| --- | --- |
| a part at anchor $a$ | `MountSlot::of(a)` |
| a weapon at weapon-mount anchor $a$ | `weapon_slot(a)`, which is `MountSlot::of(a + "#weapon")`; the mount part keeps `MountSlot::of(a)` |
| health $h \in [0, 1]$ | condition $c = \operatorname{round}(1000\,h)$ per mille |
| perk `PerkRoll { column, perk_id }` | `PerkSlotRoll { column, options: [PerkId::of(perk_id)], selected: 0 }` |
| material `"mat.rubber"`, grams | `MaterialId::of("mat.rubber")`, grams |

$$
c = \operatorname{round}(1000\,h), \qquad h' = \frac{c}{1000}
$$

*Worked example.* The wrecked panel van's battery is at $h = 0.05$,
so the import writes $c = \operatorname{round}(1000 \times 0.05) =
50$‰. The projection reads back $h' = 50 / 1000 = 0.05$. The
conversion keeps a health only to the nearest 0.001: $h = 0.1234$
becomes $c = 123$, so $h' = 0.123$.

**The one-time import.** `fate_game::garage::store::solo_import` turns the
save's garage and inventory into a `fate_meta::SoloImport`. Each material is
cut to the 5 t cap (`data/scavenging.ron`). A weapon brings its mount's
stock part, which the store keeps in its own slot.
`Engine::import_solo` then works like this:

1. It runs once per account. It is keyed on `Engine::import_req(account)`
   (an internal request id), and a second call changes nothing and returns
   `imported: false`.
2. It destroys the starter kit's items (not the loaner's) and empties its
   materials.
3. It creates the save's vehicles (a Common frame item each), fitted parts,
   items and materials. Every row carries the note `import`, so the dupe
   scan counts the rows as creations. Rows are never deleted, so the
   starter vehicle's row is reused: for the save's vehicle of the same
   class first (the Mission 1 pickup a pre-store build granted, so no
   second pickup appears), else for its first vehicle.
4. It drops unknown classes, archetypes, slots and materials and lists them
   in the receipt.

It is not a `Call`: only the solo store reaches it, through
`MemoryStore::import_solo` and `SoloStore::import`. `SoloStore::import`
compacts at once, because the import is not journalled. The client imports
at attach (`Demo::sync_meta`), then sets `SaveFile::meta_imported`. If the
client crashes between the two, the next start imports again and nothing
changes.

```mermaid
flowchart LR
    save["SaveFile<br/>garage · inventory"] -->|solo_import| imp["SoloImport<br/>store ids"]
    imp -->|"import_solo (once)"| store[("solo store")]
    store -->|"account · inventory · garage"| proj["project"]
    proj --> res["Garage · Inventory<br/>(roster, pad, sim)"]
    res -->|GarageOp| sg["StoreGarage"]
    sg -->|"equip · assemble · break_down · …"| store
```

| Test (`crates/game/tests/garage_store.rs`) | Checks |
| --- | --- |
| `a_pre_store_save_imports_and_passes_the_dupe_scan` | `tests/data/save_fate98.ron`, a camp save the pre-store build wrote, imports with nothing dropped. The dupe scan is clean, and the projection has the same vehicles, names, states, fitted parts, conditions, wreck damage, items and materials |
| `the_import_runs_once_even_after_a_crash` | reopening from storage and importing again changes nothing |
| `garage_ops_go_through_the_store` | rename, equip (the old part comes back), break down, select and release. The dupe scan is clean, and everything is there after a restart |
| `repair_pays_the_store_bill_by_item_id` | a worn street tyre is repaired to 1000 and materials are spent; a part with no recipe is refused |
| `a_vehicle_keeps_its_charge_across_an_op_and_a_reload` | each vehicle's charge survives the import, an op, a drain and a save-and-restart in store mode |
| `the_granted_mission_1_pickup_takes_the_starter_row` | a save's pickup takes the starter row even when it comes after a sedan in the save, with no second pickup |
| `a_save_from_mid_mission_1_keeps_the_starter_pickup` | `save_fate37.ron` (no garage) keeps the starter pickup and its parts; its unknown material is listed |
| `the_projection_keeps_local_cargo` | cargo items stay in the projection |

## Pickups and crafting through the store (FATE-136)

??? warning "Differences from Plane (FATE-136 part 3a), and what is next"
    - **The store mode is on in both clients** (part 3b). `attach_meta`
      sets it. Headless scenes never attach a store, so they keep the local
      path, and the goldens do not change.
    - **The workbench fit is a store `equip`** (part 3b). `garage::fit` sends
      one for each swap on a garage vehicle, and the parts that come off
      keep their store ids.
    - **Mission 1 drives the store's starter pickup** (part 3b).
      `bind_player_vehicle` gives the mission's vehicle the starter
      vehicle's id and parts at attach, so `grant_story_vehicle` grants
      nothing in store mode. The import puts a pickup granted before the
      store onto the starter's row. A save with no garage (mid Mission 1)
      keeps the starter pickup.
    - **Only a loaded save is imported.** A new profile starts from the
      store's starter kit.
    - **Salvage is still rolled by the game.** `data/loot/salvage_*.ron`
      are Phase 1 tables, so this PR claims the rolled materials. Store
      rolls for scavenging come in part 4.
    - **`scavenge_yield_per_min` was added** to `data/economy.ron` here, for
      the material pickups of a salvage run. Since the debris claims no
      pickup in store mode is claimed as grams, so it is gone, and a claim's
      allowance is its class yield alone.
    - **`winch.basic` cannot be crafted in store mode.** Its recipe
      (FATE-35) has no part file, so it is not a store item.
      `start_craft_in` refuses it with a clear error.
    - **The web budget is now 6.8 MB gzip** (`perf-budgets.toml`, from
      6.4), for the store engine on the web until Phase 3.

With `StoreMode` on, `fate_game::inventory_store` sends each writer of the
inventory to the store:

| Writer | In the sim | In the store |
| --- | --- | --- |
| Mining (and the starter class's scrap steel) | credited at once (the game's guard and cap as before), and noted in `PendingClaim` | `claim_solo_rewards` every 30 s of ticks, before any spend, and at quit |
| Crafting (`craft::start_craft_in`) | checked locally; the materials leave at once | the pending claim first, then `craft` (`refine` for a material); the items arrive with the job's delivery tick |
| Loot sources earned (a mission reward, `inventory_store::claim_items`) | none | rides the next claim with the pending grams, once the window allows an item claim; the claim sent is returned, for a replay after a restart |
| Cargo, the cell's charge | stay in the save | none |

**The save after the import** (FATE-136). Once `meta_imported` is set, the
save's text leaves out the inventory and the garage: the store holds them.
`SaveFile::to_text` writes only what the store does not hold: `cargo` (the
cargo items), `local_materials` (materials the store does not know) and
`charges` (each garage vehicle's cell charge, by store id). `from_text`
turns those back into an inventory of the cargo and the local materials,
plus one placeholder per vehicle carrying its charge, and the store's
projection completes them on attach. A save from before the import is
written whole, as before, so it still imports once.
`an_imported_save_carries_no_inventory_or_garage` (`garage_store.rs`)
checks both sides.

**The refresh.** After a drain whose answers the sim has read
(`StoreCalls::refresh`), the client rebuilds the inventory and garage from
the store (`refresh_world`). It adds the pending grams, local cargo and each
vehicle's charge, and hides crafted items still waiting for delivery.

**Clipped to the window** (part 4b). A claim carries at most what the store
allows each material in its class and window, and the rest stays pending.
So one material the class cannot earn (dirt credited in a pickup) no longer
holds every other gram back, because a claim with one material over its
allowance is refused whole.

**Refusals.** A claim refused as implausible (too much for its window) loses
nothing (part 3b). Its grams go back to `PendingClaim`, and if no later claim
was sent, the next window starts where the refused one did. So the grams are
claimed once enough time has passed. The daily caps are final: what a grant
refuses shows as `ScavengeEvent::Refused` with `Clamp::Store`, and so does a
claim refused for any other reason.

**Claim windows.** A claim covers the store ticks from the last claim's
end to now. The store tick is `ClaimClock::base` plus the sim tick, and
`base` is the account's `last_claim_tick`. The sim tick restarts at 0 each
session, but the windows never overlap. The store accepts a claim of $g$
grams of a material when

$$
\frac{g}{u} \le \frac{T}{60} \, y_{\text{class}} \times 1.25
\quad\text{and}\quad
\text{wall time since the last claim} \ge 0.9\,T,
$$

where $u$ is the material's grams per unit, $T$ is the window in seconds,
and the $y$ are units per minute.

*Worked example.* In the excavator, whose class yields 180 units of iron
ore a minute, 300 kg of ore mined in one second ($u = 1000$) allows
$\frac{1}{60} \times 180 \times 1.25 = 3.75$ units. The claim carries
3,750 g and the rest stays pending, so a large amount claimed moments after
another claim lands once its window is long enough: 300 kg needs
$300 / (180 \times 1.25) = 1.33$ minutes. (Until the debris claims,
material pickups were claimed this way too, with `scavenge_yield_per_min`
on top of the class's yield; now they are store claims.)

```mermaid
sequenceDiagram
    participant Sim as sim (tick t)
    participant Q as MetaRequests
    participant S as solo store
    participant P as projection
    Sim->>Sim: pickup: Inventory += g, PendingClaim += g
    Sim->>Q: craft: claim_solo_rewards (pending), then craft
    Q->>S: drain (in order)
    S-->>Sim: replies at tick t+1: grant, items
    Sim->>Sim: job keeps the item ids (hidden)
    Sim->>Sim: delivery tick: items into the Inventory
    S->>P: refresh_world: store + pending + cargo + charge
```

| Test (`crates/game/tests/inventory_store.rs`) | Checks |
| --- | --- |
| `a_craft_right_after_a_pickup_succeeds` | street tyres from rubber and polymer claimed as debris, and scrap steel just earned and not claimed: the claim lands before the craft, the tyres stay hidden until delivery, they are the store's items, and the dupe scan is clean |
| `pickups_are_claimed_and_still_there_after_a_restart` | scrap steel in the starter pickup's class: the claim period, a flush at quit, a restart whose first claim does not overlap the last session's |
| `a_burst_too_big_for_its_window_waits_and_is_claimed_later` | 300 kg of iron ore mined in a second: 3,750 g go with the first claim, the rest stays pending and shown and is claimed by the following claims |
| `the_daily_cap_is_final` | 5,100 Common units of dirt and sand mined in a plausible window: 100 are refused for good (`Clamp::Store`) and not retried |
| `mission_1_drives_the_starter_pickup_and_fits_through_the_store` | `m1.first_host` in store mode: the pickup is the starter vehicle with the store's worn street tyres. Crafting and fitting all-terrain tyres reaches the store as `equip`, the street tyres keep their store ids, and the dupe scan is clean |
| `a_crafted_item_survives_a_restart` | four all-terrain tyres are still there after a restart |
| `every_workbench_recipe_costs_the_same_in_the_store` | each part recipe's inputs, count and pattern rule match the store's archetype |
| `a_mission_reward_rides_the_claims_and_replays` | `claim_items` waits for a window long enough for an item claim (8 s for one), sends the pending grams with it, and resending the same claim replays it, with no second grant |

## Drops rolled by the store (FATE-136)

??? warning "Differences from Plane (FATE-136 part 4a), and what is next"
    - **Drone drops are rolled by the store.** A kill is counted in
      `HollowLedger` and claimed as `enemy.hollow_drone`. The store rolls
      it with `data/loot/hollow_drone.ron`, and the drop shows only after
      its reply.
    - **Enemy kills have their own claim rate** (`claim_rates` in
      `data/economy.ron`), derived from the spawn cap. The other solo
      sources keep `solo_item_claims_per_min`.
    - **Salvage is still rolled by the game.** Part 4b moves it to store
      tables, retires the Phase 1 salvage tables, and adds a salvage rate.
    - **Repair of parts with no recipe** (the FATE-31 bill) comes in a
      follow-up, on top of the vehicle worker's `fate_meta::craft::repair_bill`.
    - **`StoreGarage::dismantle`** sends the store's `dismantle` (materials
      back, pattern progress). There is no screen for it yet.

**Kills.** In store mode, `inventory_store::claim_kills` drains the kills
into `claim_items`. It sends as many as the window since the last claim
allows, and the rest wait in the ledger. A batch it cannot send whole sends
one part after 2 s, then the rest in one claim once the window covers it.
Small claims sent one after another would each restart the window and lose
the rounding. The store checks each rate on its own: claimed sources are
grouped by the first `claim_rates` prefix their key starts with, through
`fate_meta::rules::claim_rate` and the catalog's new `sources` map.

**The enemy rate.** It comes from the spawn rules (`data/enemies/hollow.ron`):
at most $N = 24$ drones are active, and a full cap cleared in $T_c = 24$ s
is the fastest plausible clear, so

$$
r_\text{enemy} = \frac{60\,N}{T_c} = \frac{60 \times 24}{24} = 60 \text{ a minute},
\qquad r_\text{enemy} \times 1.25 = 75 \text{ allowed}.
$$

*Worked example.* Right after another claim, a wave of 24 needs
$24 / 75$ min $= 19.2$ s of window: 2 kills go out after 2 s, and 22 at
19.6 s. With no claim in the last 25 s, the window already allows
$25 / 60 \times 75 = 31$, so all 24 are claimed at once. 200 kills in a
minute are refused. Nests refill only after `nest_respawn_s` (1,200 s), so
they add nothing within a minute.

**Claims follow the class the grams were earned in.** The yield table is
per class (an excavator digs dirt; a pickup does not), so `PendingClaim`
records the class the pending grams were earned in, and a change of class
claims them first. Before this, dirt dug in the excavator and claimed after
the player had gone back to the pickup was refused for good.

**Replays keep their ids.** A sign-in no longer takes an id from the
tables' counter: sessions count their own tokens. The journal replay signs
in for every entry, so before this, rows created after a restart got other
ids than they had. Equips in the journal then named the wrong items. The
scripted session below found it.

| Test (`crates/game/tests/inventory_store.rs`) | Checks |
| --- | --- |
| `missions_1_and_2_scripted_in_store_mode_pass_the_dupe_scan` | The acceptance test. `test.m1.autoplay` then `test.m2.autoplay` play to completion in store mode, each followed by a restart. After each: a clean dupe scan, no store refusals, one pickup, and the world's inventory and garage are the store's after reopening. Mission 2 runs on a fresh profile: its data starts the pickup on street tyres and its autopilot is tuned for them, while Mission 1 leaves all-terrain ones fitted. The store rebuilds the mission's pickup onto those, and on them the autopilot does not finish the pump hold. Mission 2 will start from what Mission 1 leaves in FATE-52 |
| `a_wave_drops_land_within_seconds_of_the_kills` | right after a claim, 24 kills are all claimed within 20 s, the store rolled drops, and the scan is clean |
| `a_wave_drops_land_at_once_when_no_claim_went_out_recently` | 25 s after the last claim, 24 kills are claimed within three ticks |
| `an_impossible_kill_count_is_refused` | 75 kills in a minute are accepted; 200 are refused (`Implausible`) |
| `the_enemy_claim_rate_follows_the_spawn_cap` | the `enemy.` rate equals 24 × 60 / 24 from `hollow.ron`'s `max_active` |
| `dismantle_goes_through_the_store` | a crafted tyre is dismantled: materials come back, the pattern counts one, and the scan is clean |
| `a_replay_gives_rows_the_ids_they_had` (`crates/meta-memory/tests/persist.rs`) | three restarts with journalled calls give the same snapshot each time |

## Salvage rolled by the store (FATE-136)

??? warning "Differences from Plane (FATE-136 part 4b)"
    - **Store tables replace the FATE-34 salvage tables everywhere**:
      `data/loot/scavenge_{ruin,wreck,gas_station}.ron` and their `_last`
      variants. The FATE-34 files are gone. With the store mode on, the store
      rolls them. Without a store (headless scenes, the goldens,
      `fate-sim-run`), `fate_game::loot::roll` runs the same roller with the
      node's seed, so there is one table format and one roller (the owner's
      option A).
    - **Fixed lines** (`LootTableFile::fixed`, new): materials given on every
      roll, before the weighted picks. FATE-34's lines that always dropped
      are fixed lines, so they still drop every time.
    - **Debris is granted as material** on the last charge (the `.last`
      source), not thrown out as pickups: a pickup already granted must not
      be claimed again.
    - **The charge count moved to the prefab** (`salvage: Some((table:
      "salvage.ruin", charges: 2))`).
    - **A material the claim's class can never earn** (dirt credited in a
      pickup) leaves the pending grams as a refusal (`Clamp::Store`), rather
      than waiting for ever.
    - No golden moved: all 22 replays match.

A finished scavenge in store mode queues its source
(`inventory_store::SourceQueue`): `salvage.<name>`, or
`salvage.<name>.last` on the node's last charge. The queue is claimed with
the drone kills, and the loot shows when the store answers, as the node's
`ScavengeEvent::Looted`. Scavenges have their own rate in `claim_rates`:
`salvage.` at $60 / 2.5\ \text{s} = 24$ a minute, from `scavenge_hold_s`.

**Matching the FATE-34 tables.** A FATE-34 line $i$ rolled on its own, with
chance $c_i$ and a mean amount $\bar a_i$, so it gave $c_i \bar a_i$ units per
scavenge. Lines with $c_i = 1$ become fixed lines (given every roll). The
other $n$ lines become $n$ weighted picks: each line is weighted $c_i / n$ at
its own amount, and an empty entry (amount 0) takes the rest of the weight.
So

$$
E_i = \bar a_i \ (c_i = 1), \qquad E_i = n \cdot \frac{c_i}{n} \cdot \bar a_i = c_i\,\bar a_i \ (c_i < 1).
$$

*Worked example.* The wreck's scrap steel $(8..15)$, rubber $(2..5)$, copper
wire $(0..2)$ and polymer $(1..2)$ always dropped, so they are fixed: rubber
gives $3.5$ units every time. Glass $(1..1)$ at chance 0.1 is its one pick,
weighted $0.1 = 100$ of 1000, so $E = 1 \times 0.1 \times 1 = 0.1$. Mission
1's tyre craft needs 6 rubber and 1 polymer from two wrecks. Fixed lines
cover it on $81\ \%$ of runs, as FATE-34 did. Picks alone, as PR 136 first
built them, covered $49\ \%$.

| Test | Checks |
| --- | --- |
| `scavenging_is_rolled_by_the_store` (`inventory_store.rs`) | `test.scavenge` in store mode. Both wrecks' loot shows within 3 s of their scavenges, no debris pickups are thrown, the store rolled the loot, and the scan is clean. The pickup-dug dirt is refused (it is never claimable), and the store holds the rest after a restart |
| `the_store_salvage_tables_match_fate_34_within_5_percent` (`salvage_store.rs`) | each store table's exact expectation against FATE-34's, which the test pins |
| `the_lines_that_always_dropped_still_do` | the fixed lines of each table, and 200 rolls of a wreck each give 2 to 5 kg of rubber |
| `the_salvage_claim_rate_follows_the_hold_time` | the `salvage.` rate is $60 /$ `scavenge_hold_s` |
| `production_build_refuses_non_owners` (`meta-spacetime`) | the production module: three signed `salvage.wreck` grants each give rubber, scrap steel and polymer from the fixed lines |
| `two_wrecks_fill_the_inventory_within_the_table_ranges` (`scavenge.rs`) | headless: the wrecks' loot is within the store table's bounds |

## Salvaging your own parts (FATE-136)

??? warning "Differences from Plane (FATE-136), and what is next"
    - **Salvage of the player's own parts is a store call.** In store mode,
      a part that breaks off a garage vehicle leaves a pickup naming its
      store item (`PickupContents::Salvage`). Collecting it sends
      `salvage_item`, and no grams are credited locally.
    - **Two debris rate classes** (`data/economy.ron`): claims a minute and
      grams of each material a minute. They are derived from the most a
      player can break in a minute.
    - **`salvage_fraction` is in `data/economy.ron`** too (0.3, equal to
      `damage.ron`'s, which a test checks).
    - **Part 2** (below) does the same for world objects: props, and parts
      of vehicles the player does not own.

`salvage_item(item)` works like this:
1. The item must be the account's and fitted to one of its vehicles, not
   the loaner.
2. The store destroys it and grants
   $\lfloor \text{salvage\_fraction} \times \text{bill}_m \rfloor$: one item's share of
   its recipe, at its rarity, or else its `repair_bill`. A part with neither
   is `Locked`.
3. Claim once is exact. The item no longer exists, so another request is
   `NotFound`, and the same request replays its answer.
4. The rate classes count the last minute's `salvage_item` audit rows: at
   most `debris_claims_per_min` claims and `debris_grams_per_min` grams of
   each material, times the margin. A refused salvage waits 5 s and is
   sent again.
5. Nothing is pruned. The request table and the audit rows are whole in
   every snapshot, so claim once and the rates hold across a compaction
   and a restart (`salvage_claims_once_and_its_rates_hold_across_restarts`).

**The rates.** The most a player can break in a minute is every part of the
vehicle they drive. So over the garageable vehicles,

$$
r_\text{claims} = \max_v \#\{\text{parts of } v\}, \qquad
r_m = \max_v \sum_{p \in v} \text{bill}_m(\text{kind}_p) \cdot \text{mass}_p \cdot \text{salvage\_fraction}.
$$

*Worked example.* The semi tractor has 27 parts besides its frame, so
$r_\text{claims} = 27$ a minute, and $27 \times 1.25 = 33$ are allowed. Its
parts' scrap steel at $0.3$ of their bill comes to 1,180.5 kg, so
`debris_grams_per_min` allows 1,181 kg of scrap a minute. The armoured car
sets the glass rate, at 35.7 kg. `the_debris_rates_follow_the_largest_garageable_vehicle`
derives both from `data/vehicles`, `data/parts` and `damage.ron`.

| Test | Checks |
| --- | --- |
| `salvage_destroys_the_part_once` (conformance) | the rubber back is `salvage_fraction` of one tyre's craft cost; the item is gone; the same request replays; another is `NotFound`; an unfitted part is `Locked` |
| `salvage_claims_once_and_its_rates_hold_across_restarts` (`meta-memory`) | 33 salvages in a minute pass and the 34th is refused; after a compaction and a restart the first is still `NotFound` and the 34th still refused; the first request replays with nothing new; a minute later it passes; the dupe scan is clean |
| `an_own_part_is_salvaged_once` (`inventory_store.rs`) | store mode on the Mission 1 pickup: a part's pickup collected twice gives its rubber once and the second is refused; after a reload, once more is refused; the scan is clean |
| `the_debris_rates_follow_the_largest_garageable_vehicle` (`salvage_store.rs`) | both rate classes and `salvage_fraction` against the data |

## World objects' debris (FATE-136)

??? warning "Differences from Plane (FATE-136, debris claims part 2)"
    - **Props and other vehicles' parts are store claims.** In store mode,
      a broken prop chunk, or a part off a vehicle the player does not
      own, leaves one pickup (`PickupContents::Debris`). It names the
      world, the object's placement and its catalog object. Collecting it
      sends `claim_debris`, and no grams are credited locally.
    - **The store prices it from its catalog**, never from the client:
      `Catalog::debris`, built by `fate-tools docs-gen` from `data/props`
      and `data/parts` with FATE-31's bills. `data/prefabs` adds nothing:
      prefabs are salvage nodes, rolled by the store, and do not break.
    - **Unverified until Phase 3.** The world id is the client's. Each
      grant's audit rows carry `claim_debris unverified world=<id>`, so
      Phase 3's server signing can audit them.
    - **`scavenge_yield_per_min` is gone** (follow-up PR). A claim's
      allowance is its class yield alone, so grams claimed outside the
      catalog are only what the vehicle class mines.
    - **Unpriced debris grants nothing.** In store mode a part with no store
      item, or an object outside the catalog or the grid, leaves no pickup
      at all. It is logged and counted (`debris::Unpriced`), and
      `every_breakable_object_has_a_store_price` keeps every prop chunk and
      every mounted part in the catalog, so this never fires in normal play.
    - **Two placement spaces.** A world-placed object (spawned with the
      scene, before its first tick) is the n-th spawned in its chunk since
      the world opened, so a reload names the same placements and claims
      stay claimed. A run-time spawn (after the first tick: an enemy, a
      vehicle that arrives during play) is the n-th run-time spawn in its
      chunk this session, claimed in the session's world: the world mixed
      with the session nonce (`debris::claim_world`). A later session's
      enemy at the same index is a new object. An activity run will use its
      run id the same way.

`claim_debris(world, placement, object)` works like this:

1. **Well formed.** The object must be in the catalog and of the
   placement's class (`Prop` or `VehiclePart`). The placement's chunk must
   be inside the world's grid: each coordinate below
   `debris_grid_half_chunks` (65,536) in absolute value. Anything else is
   `Implausible`, and the client checks the same before it queues a claim
   (`debris::claimable`).
2. **Claim once.** The claim writes a mark in the request table under
   `internal_req(8, hash(world, placement, object))`. A set piece (at
   least `debris_set_piece_kg`, 1,600 kg) is marked under
   `internal_req(9, hash(world, object))`, so it is claimed once per
   world, whatever its placement. A claim that finds a mark is `Conflict`.
   The same request replays its answer.
3. **The grant** is $\lfloor 0.3 \times \text{bill}_m \rfloor$ for each
   material, where the bill is `damage.ron`'s bill for the object's kind
   times its mass.
4. **The rates** are the own-part salvage's classes, counted over both
   kinds of rows: at most `debris_claims_per_min` claims in the last
   minute, and `debris_grams_per_min` of each material, times the margin.
   A set piece counts as a claim but is outside the grams: one bogie gives
   more than a minute's grams, and it is claimable once per world.
5. **Nothing is pruned.** The marks and the audit rows are whole in every
   snapshot, so no snapshot migration is needed
   (`debris_claims_once_across_restarts`).

*Worked example.* The wreck's 300 kg `Panel` chunk has a bill of
$850 \times 300 = 255{,}000$ g of scrap steel, 30,000 g of glass and
15,000 g of polymer. The claim gives 76,500 g, 9,000 g and 4,500 g. A
minute allows $36{,}000 \times 1.25 = 45{,}000$ g of glass, so five such
chunks a minute pass and the sixth waits: glass binds before steel
($1{,}476{,}250 / 76{,}500 = 19$) and polymer ($35{,}000 / 4{,}500 = 7$).

**The set-piece threshold.** An object must fit in one minute's grams, or
it could never be claimed. The heaviest object that fits is the box
truck's 1,500 kg bed. The lightest that does not is the crane's 1,800 kg
turntable ($0.3 \times 900 \times 1800 \times 1/1000$ = 486 kg of steel
fits, but its 54 kg of polymer is over $28 \times 1.25 = 35$ kg). So
1,600 kg sits between them, and
`the_set_piece_threshold_is_where_a_minute_of_grams_ends` checks both
sides.

**The grid.** The terrain is generated from f32 world metres. Below
$2^{20}$ m the step between two f32 values is at most $2^{-4}$ m, an eighth
of a 0.5 m voxel; at $2^{20}$ m it is $2^{-3}$ m. So the grid is
$2^{20} / 16 = 65{,}536$ chunks each way
(`the_debris_grid_ends_where_f32_loses_an_eighth_of_a_voxel`).

```mermaid
sequenceDiagram
    participant Sim as sim
    participant Q as SourceQueue
    participant S as solo store
    Sim->>Sim: chunk breaks / part comes off (not the player's)
    Sim->>Sim: Debris pickup: world, placement, object
    Sim->>Q: collected: DebrisClaim::World
    Q->>S: claim_debris
    S-->>Sim: Materials (or Conflict: claimed before, dropped quietly)
    S-->>Sim: Implausible (the rate): back in the queue, 5 s later
```

| Test | Checks |
| --- | --- |
| `debris_claims_once_per_placement` (conformance) | the catalog's grant; the replay; a second claim `Conflict`; another piece, placement or world passes; outside the grid (both edges), the wrong class and an unknown object are `Implausible`; a set piece under a second placement is `Conflict`, in another world it passes |
| `debris_claims_once_across_restarts` (`meta-memory`) | a chunk and a set piece claimed, then refused; a forged placement refused; 33 debris claims a minute; after a compaction and a restart, and after a reopen from the journal alone, every refusal holds; the first request replays with nothing new; a minute later the next passes; the dupe scan is clean |
| `a_world_object_is_claimed_once` (`inventory_store.rs`) | the crash scene in store mode: the first part off the vehicle leaves a debris pickup; collected twice it gives the catalog's steel once; a forged placement is refused; a set piece under two placements is refused the second time; after a reload the same part has the same placement and gives nothing; the dupe scan is clean |
| `in_store_mode_a_broken_chunk_is_a_debris_claim` (`props.rs`) | a broken wreck chunk leaves one pickup with the prop's placement, the chunk's piece and object, and the catalog's preview |
| `the_debris_catalog_is_every_prop_chunk_and_part` (`salvage_store.rs`) | one entry per prop chunk and non-frame part, each with `damage.ron`'s bill for its kind times its mass |
| `the_set_piece_threshold_is_where_a_minute_of_grams_ends`, `the_debris_grid_ends_where_f32_loses_an_eighth_of_a_voxel` | the two new numbers against the data |
| `every_breakable_object_has_a_store_price` (`salvage_store.rs`) | every prop chunk and every part mounted on every vehicle (not frames) is claimable |
| `a_run_time_spawn_is_claimed_once_per_session` (`inventory_store.rs`) | an enemy spawned at run time, its part claimed in session 1; a new enemy in session 2 at the same spawn index is granted once too; session 1's claim from session 2 is refused; the dupe scan is clean |
| `unpriced_debris_grants_nothing` (`inventory_store.rs`) | a vehicle placed outside the grid sheds a part: no pickup of any kind, one unpriced count |

## Adding an adapter

1. Make a crate `crates/meta-<backend>` that depends on `fate-meta` only,
   and add it to `crates/tools/tests/dependency_rules.rs`.
2. Implement `fate_meta::engine::Db` over your storage, and have
   `MetaStore` resolve identity to an `Actor` and call the `Engine`. The
   rules then stay in one place.
3. Store the 07a §2 tables, keep `(request_id, seq)` unique in the audit
   table, and keep the engine's `StoredRequest` rows: the engine stores
   results there and replays them on a repeat.
4. In its tests, implement `conformance::Harness`: build the store with
   `conformance::catalog()` and `FixtureRoller`, sign with a registered test
   server key, and move a dev-only clock offset in `advance_secs`. Then call
   `conformance::run` and fail on any case.
5. Add the job to CI, and add the adapter to the table above.
