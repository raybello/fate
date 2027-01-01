# Phase 2 spec

!!! info "Mirrors Plane, and is canonical from here on"
    This page mirrors Plane page "07a · Spec: Phase 2 (persistence, loot, crafting, economy, first combat)" (page `edfb298c`), as Tiny passed it on 2026-12-28. The text keeps 07a's sections, numbers and wording, apart from formatting. Each section's **Differences from Plane** box lists what was built differently, so Plane can be updated. Each box links to the feature page that holds the details. FATE-53 (the Phase 2 gate) checks this page against 07a; the [gate evidence](../guides/phase2-gate-evidence.md) is the other half.

    07a: *Canonical once landed. Plane owns planning. Once a feature lands, its canonical spec lives on the docs site: Specs gets a Phase 2 page (docs/specs/phase-2.md) when the phase starts, and from then on the repo page is canonical and lists any difference from this one.*

!!! abstract "Differences that cut across sections"
    - **The store bridge (FATE-136).** Both clients run the game against the store: the in-process `fate-meta-memory` in solo, the same engine as the SpacetimeDB module. The sim sends store calls through a bridge and reads the replies at the start of the next tick by request id. The inventory and the garage are the store's, projected into the world. Headless scenes and golden replays run with the store mode off. See [Meta](../architecture/meta.md).
    - **Grams, not units.** Stores hold grams, as Phase 1's inventory does. 07a's unit amounts (costs, caps, yields, loot amounts, the starter kit) convert with each material's `unit_g`.
    - **One engine, two backends.** The rules are `fate_meta::engine`. The SpacetimeDB module is storage and identity, with a single `meta_call` procedure (§2).
    - **Numbers are data.** Every (tunable) number below is in `data/meta.ron`, `data/economy.ron`, `data/garage.ron`, `data/power.ron`, `data/damage.ron`, `data/weapons/`, `data/hollow*.ron` or `data/lineages/`. The feature pages carry tables generated from those files.

Lead spec, written 2026-12-26. It follows the conventions page and the design plan (pages 01a and 01b). Numbers marked (tunable) are proposals; they move into `data/*.ron` and get tuned by playtest, without code changes. The work items FATE-41 to FATE-53, plus FATE-97 and FATE-98, link to the sections here. The repo copy lives at `docs/specs/phase-2.md`, and the two must stay in sync.

Owner-approved mechanics this phase relies on:

- Power-cell charge refills at grid points. Running dry slows you, but never strands you.
- One vehicle per activity, chosen from the settlement garage before joining.
- Activity maps reset their edits each run.
- No trading at launch.

## §1 Meta-game interface (crate fate-meta)

The game, the tools and the servers talk to persistence only through this crate, so swapping SpacetimeDB for Postgres touches one adapter crate. There are two adapters: `fate-meta-spacetime`, which uses the SpacetimeDB Rust client SDK, and `fate-meta-memory`, an in-memory store for tests and sandbox mode. A Postgres adapter, if it's ever needed, implements the same trait.

```rust
pub type AccountId = u64;        // stable, never reused
pub type ItemId = u64;           // item_instance primary key
pub type WorldId = u64;
pub struct ArchetypeId(pub u32); // from data/parts, data/weapons
pub struct PerkId(pub u32);      // from data/perks
pub enum Rarity { Common, Uncommon, Rare, Legendary, Exotic }
pub enum MaterialId { ScrapSteel, Rubber, Polymer, CopperWire, Glass, Aluminium, CopperIngot,
  SilicaSand, Lithium, SiliconWafer, RareEarthMagnet, CarbonFibre, SalvagedMicrochip,
  FabricatedProcessor, Superalloy, Graphene, ResonantCrystal, CorruptedCore, /* data-driven ids later */ }
pub struct ItemView { id: ItemId, archetype: ArchetypeId, rarity: Rarity, perks: Vec<PerkSlotRoll>,
  tuning: Vec<(StatId, u8)>, condition: u16 /*0..=1000 per-mille*/, origin: Option<OriginId>,
  sandbox: bool, equipped_on: Option<VehicleId> }
pub struct PerkSlotRoll { column: u8, options: SmallVec<[PerkId; 2]>, selected: u8 }

#[async_trait]
pub trait MetaStore: Send + Sync {
  // identity
  async fn sign_in(&self, cred: Credential) -> Result<Session, MetaError>;
  async fn account(&self, s: &Session) -> Result<AccountView, MetaError>;
  // inventory (reads are subscriptions in the SpacetimeDB adapter)
  async fn inventory(&self, s: &Session) -> Result<Inventory, MetaError>;      // items + material stacks
  fn subscribe_inventory(&self, s: &Session) -> BoxStream<'static, InventoryDelta>;
  async fn equip(&self, s: &Session, vehicle: VehicleId, slot: MountSlot, item: ItemId) -> Result<(), MetaError>;
  async fn select_perk(&self, s: &Session, item: ItemId, column: u8, option: u8) -> Result<(), MetaError>;
  // loot (client-facing entry points can only submit *claims*; rolls happen server-side)
  async fn claim_solo_rewards(&self, s: &Session, claim: SoloRewardClaim) -> Result<GrantReceipt, MetaError>;
  async fn grant_loot(&self, auth: &ServerAuth, report: MatchResultReport) -> Result<Vec<GrantReceipt>, MetaError>; // trusted only
  // crafting
  async fn craft(&self, s: &Session, req: CraftRequest) -> Result<ItemId, MetaError>;
  async fn dismantle(&self, s: &Session, item: ItemId) -> Result<DismantleReceipt, MetaError>;
  async fn tune(&self, s: &Session, item: ItemId, stat: StatId) -> Result<u8, MetaError>;
  async fn repair(&self, s: &Session, item: ItemId) -> Result<u16, MetaError>;
  // vehicles / wrecks / garage
  async fn garage(&self, s: &Session) -> Result<Vec<VehicleView>, MetaError>;
  async fn record_wreck(&self, auth: &WreckAuthority, vehicle: VehicleId, damage: Vec<(ItemId, u16)>) -> Result<(), MetaError>;
  async fn break_down(&self, s: &Session, vehicle: VehicleId) -> Result<BreakdownReceipt, MetaError>;
  // settlements
  async fn contribute(&self, s: &Session, project: ProjectId, mats: Vec<(MaterialId, u32)>) -> Result<ProjectProgress, MetaError>;
  // worlds and edit logs
  async fn create_world(&self, s: &Session, seed: u64, settings: WorldSettings) -> Result<WorldId, MetaError>;
  async fn append_edits(&self, w: WorldAuth, chunk: ChunkCoord, from_seq: u32, edits: Vec<EditOp>) -> Result<u32, MetaError>;
  async fn edits_since(&self, world: WorldId, chunk: ChunkCoord, seq: u32) -> Result<ChunkEdits, MetaError>;
  async fn put_snapshot(&self, w: WorldAuth, chunk: ChunkCoord, upto_seq: u32, object_key: String) -> Result<(), MetaError>;
  // matchmaking (Phase 3)
  async fn enqueue(&self, s: &Session, activity: ActivityId, vehicle: VehicleId) -> Result<QueueTicket, MetaError>;
  async fn dequeue(&self, s: &Session) -> Result<(), MetaError>;
}
```

`MetaError` is one of `Unauthorized`, `NotFound`, `Conflict` (version mismatch), `CapExceeded`, `Implausible`, `InsufficientMaterials`, `Locked` or `Backend(String)`.

Every mutating call is idempotent through a client-supplied `request_id: u128`. That id is stored in `audit_log`, and repeating it returns the first result.

??? warning "Differences from Plane: §1 (FATE-42, FATE-136)"
    Details: [Meta](../architecture/meta.md).

    - **Every mutating method takes a `RequestId`** (`u128`). `CraftRequest` and `SoloRewardClaim` carry theirs, and `grant_loot` uses the match id. **A repeat must match:** reusing a request id with different arguments is `Conflict`.
    - **Added methods:** `unequip`, `rename_vehicle`, `refine` (FATE-45); `assemble`, `select_vehicle` and `release_vehicle` (FATE-98, the run lock); `equip_chip`, `unequip_chip` and `select_lineage` (FATE-51); `salvage_item` and `claim_debris` (FATE-136); `project_progress`; and the world reads `world` and `chunks`. `inventory` also returns pattern progress. The admin calls (`audit`, `revert`, `dupe_scan`) are `MetaAdmin`, separate from `MetaStore`.
    - **`edits_since` takes a `WorldAuth`**, since chunk logs are private to world members, and **`subscribe_inventory` returns a `Result`**.
    - **Content ids are hashes of the data keys** (`xxh3("tire.all_terrain")`, truncated), not an enum, since the data is keyed by string.
    - **Loot claims name sources, never items** (`ItemClaim { source, count }`); the store rolls each one.
    - **Mounts are anchors:** `MountSlot` is the hash of the anchor name (`"ANCHOR_wheel_fl"`).
    - **Edits are opaque 16-byte `EditRecord`s**; the world crate owns their layout (§7).
    - **The memory store checks signatures with a keyed hash**; the SpacetimeDB module uses ed25519.
    - **Audit rows are unique on `(request_id, seq)`**, since one request (a breakdown) changes many rows.

## §2 SpacetimeDB module (backend/spacetime/, Rust module)

In the tables below, PK is the primary key and IDX an index. "Private" means the table is not public, and clients see only rows exposed through views filtered by `ctx.sender`.

| Table | Columns | Keys / visibility |
| --- | --- | --- |
| `account` | id u64, identity Identity, display_name String, created_at Timestamp, lineage u8, flags u32 (banned, tester) | PK id, unique identity; private, with view `my_account` |
| `item_instance` | id u64, owner u64, archetype u32, rarity u8, condition u16, origin Option<u32>, sandbox bool, equipped_vehicle Option<u64>, equipped_slot Option<u8>, created_at, source u8 (drop, craft, breakdown, starter) | PK id, IDX owner; private, with view `my_items` |
| `perk_roll` | item u64, column u8, option_a u32, option_b Option<u32>, selected u8 | PK (item, column); private, with view `my_perks` (joined on owner) |
| `item_tuning` | item u64, stat u8, level u8 | PK (item, stat); private |
| `material_stack` | owner u64, material u16, amount u64 | PK (owner, material); private, with view `my_materials` |
| `daily_yield` | owner u64, day u32 (UTC days since epoch), material_tier u8, amount u64 | PK (owner, day, tier); private, server only |
| `pattern_unlock` | owner u64, archetype u32, unlocked_perks Vec<u32>, dismantle_count u16 | PK (owner, archetype); private, with view `my_patterns` |
| `vehicle` | id u64, owner u64, class u8, name String, frame_item u64, state u8 (ok, wrecked, broken_down), wrecked_at Option | PK id, IDX owner; private, with view `my_garage` |
| `settlement` | id u64, world u64, owner u64, name String, tier u8, utilities u32 bitflags (water, power, fab, foundry, comms) | PK id, IDX world; public within the world (members) |
| `project_progress` | settlement u64, project u16, stage u8, materials_in Vec<(u16, u64)>, job_done bool, completed_at Option | PK (settlement, project); public |
| `world` | id u64, owner u64, seed u64, settings_ron String, gen_version u16, created_at, members Vec<u64> (8 or fewer) | PK id; private, with view `my_worlds` |
| `chunk_edit_log` | world u64, chunk_x i32, chunk_y i32, chunk_z i32, seq u32, op_bytes Vec<u8> (bincode EditOp), author u64, tick u64 | PK (world, cx, cy, cz, seq); private, read through a world-member reducer or view |
| `chunk_snapshot` | world u64, cx, cy, cz, upto_seq u32, object_key String, bytes u32, blake3 [u8;32] | PK (world, cx, cy, cz) |
| `match_queue` | ticket u64, account u64, activity u16, vehicle u64, region u8, enqueued_at, mmr i32 | PK ticket, IDX activity; private, with view `my_ticket` |
| `match_instance` | id u64, activity u16, server_id u32, addr String, started_at, state u8, players Vec<u64> | PK id |
| `match_result` | match_id u64, account u64, role u8, contribution u32, placement u8, completed bool, duration_s u32 | PK (match_id, account); private |
| `server_key` | server_id u32, pubkey [u8;32], role u8 (activity, world, orchestrator), revoked bool | PK server_id; private, admin only |
| `audit_log` | id u64 (auto inc), at Timestamp, actor u64 (account or 0 for server), server Option<u32>, request_id u128, kind u16, item Option<u64>, material Option<u16>, delta i64, note String | PK id, IDX actor, IDX item, unique request_id; private, admin only |

**Reducers.** Each one validates its input, writes an `audit_log` row and is all-or-nothing.

- `sign_in(display_name)` creates the account for `ctx.sender` on first call and grants the starter kit: a Common pickup, Common tires, and 50 Scrap Steel (tunable).
- Item management: `equip(vehicle, slot, item)`, `unequip`, `select_perk(item, column, option)` and `rename_vehicle`.
- Crafting and repair: `craft(request_id, archetype, rarity, perk_choices)`, `dismantle(request_id, item)`, `tune(request_id, item, stat)` and `repair(request_id, item)`.
- Solo play: `claim_solo_rewards(request_id, claim)` handles solo PVE and solo world mining claims. Daily caps and plausibility checks apply (§6).
- Wrecks: `break_down(request_id, vehicle)`.
- Settlements: `contribute(request_id, project, mats)`, and `complete_job(server_sig, settlement, project)`, which is trusted and only accepted when signed by a world or activity server.
- Worlds: `create_world(seed, settings)`, `invite(world, account)`, `append_edits(server_sig_or_owner, world, chunk, from_seq, ops)` and `put_snapshot(...)`.
- Phase 3 matchmaking: `enqueue(activity, vehicle)`, `dequeue()`, `orchestrator_claim(server_sig, activity, n)` and `orchestrator_register_instance(...)`.
- Trusted: `report_match_result(server_id, match_id, payload, signature)` and `record_wreck(server_id, vehicle, part_damage, signature)`.

**Server authentication.** Each activity, world or orchestrator server holds an ed25519 key pair. Its public key is registered in `server_key` by the admin CLI `fate-tools admin register-server`. The server connects to SpacetimeDB with its own Identity, and every trusted reducer also carries `signature = ed25519(server_privkey, blake3(match_id || payload_bincode))`, which the reducer verifies against `server_key` before applying. Replays are blocked because `match_id` is single-use and `match_instance.state` must be running, then becomes reported.

**Visibility.** No public table exposes another player's items. Views are `my_*`, as listed above. Lobby and match views show other players only as display name, lineage and vehicle class plus cosmetic loadout. Licence and hosting choices belong to FATE-41's ADR (BSL 1.1 single production instance, or Maincloud).

??? warning "Differences from Plane: §2 (FATE-43)"
    Details: [Persistence](../architecture/persistence.md), [ADR decisions](../design/decisions.md).

    - **There is one procedure, not a reducer per method.** Every `MetaStore` call is `meta_call(bytes) -> bytes`: a bincode `fate_meta::wire::Call` in, a `Result<Reply, MetaError>` out, running the shared `fate_meta::engine` in one transaction. **The rules are not written in the module**, so the two backends cannot drift.
    - **Multi-column keys are auto-increment ids plus an index** (for example `perk_roll` keyed by `id`, indexed on `item`).
    - **The module adds tables:** `config`, `request_result` (results for idempotent repeats), `match_queue` for the run lock, and `activity_pity`, plus a `my_tuning` view.
    - **Signatures are ed25519 over the `fate_meta::signing` bytes**, not over `blake3(match_id || payload)`. The match id is inside the signed report, and a context string stops one call's signature being replayed as another.
    - **The starter kit is Mission 1's start** (FATE-136): the pickup on four Common street tyres at 450 per mille, 50 scrap steel and the all-terrain tyre pattern, with no spare items. Since FATE-62 the pickup also has a Common light machine gun on its hood mount; older accounts get it on their next sign-in.
    - **It is one database for now**; ADR 0010 plans three.
    - **The rate limit** (§6) is applied by the engine.

## §3 Rarity, perks and loot rolls

| Tier | Random perk columns | Options per column | Tuning levels | Typical source | Drop weight in a generic table (tunable) |
| --- | --- | --- | --- | --- | --- |
| Common | 0 (one fixed perk) | 1 | 0 | Scavenging, starter kit | 60 |
| Uncommon | 1 | 1 | 2 | Solo PVE, delivery jobs | 28 |
| Rare | 2 | 1 | 5 | Open-world missions, early group activities | 10 |
| Legendary | 4 | 1, or 2 from top activities | 10 | Group activities, PVP, story, crafting | 2 |
| Exotic | 2 plus a unique fixed perk | 1 | 10 | Story finales, bosses, rare world events | 0 in generic tables; only from named sources |

Roll algorithm (the `fate_game::loot` module, pure and deterministic, run inside the SpacetimeDB reducer):

1. Seed the RNG. In SpacetimeDB use `ctx.rng()`, which is seeded per transaction. In tests and simulation use `Pcg64Mcg::seed_from(blake3(match_id, account, roll_index))`, so the balance simulator reproduces identical results.
2. Choose the table. `loot_table = data/loot/<source>.ron`, where the source is an activity id, a mission id, an enemy id or a solo-claim kind.
3. Roll the number of drops: `n = base + floor(contribution_score / per_drop)`, clamped to `max`.
4. For each drop:
    - Pick an entry by weight.
    - The entry gives an archetype pool and a rarity, or a rarity weight map.
    - For each random perk column of that archetype's `perk_pool`, pick `options_per_column` distinct perks by weight. Two options appear only if `entry.double_options = true` and the tier is Legendary.
    - Add the Origin trait when the source has one; an activity drop carries its origin id.
    - Exotics always get their fixed unique perk.
5. Apply pity: after 8 runs of one activity without a Legendary, the next roll's Legendary weight goes up 4x (tunable). The counter is stored per account and activity.
6. Insert `item_instance` and `perk_roll` rows and write the audit row.

Exotic limits are checked at equip, not at drop: at most one Exotic part and one Exotic weapon per vehicle.

```ron
// data/loot/scrapyard_brawl.ron
(version: 1, source: "activity.scrapyard_brawl", origin: Some("origin.scrap_born"),
 drops: (base: 1, per_drop: 400, max: 3),
 entries: [
   (weight: 50, pool: ["weapon.mg.*", "weapon.scatter.*"], rarity: Weights({Uncommon: 60, Rare: 32, Legendary: 8})),
   (weight: 30, pool: ["part.tires.*", "part.armour.*"],  rarity: Weights({Uncommon: 55, Rare: 35, Legendary: 10})),
   (weight: 20, pool: ["material.rare.*"], amount: (4, 12)),
 ],
 legendary_double_options: false)
```

Perk files look like this: `data/perks/tires.ron` with columns compound (SoftCompound, HardCompound, SilicaBlend, SelfSealing) and tread (Siped, DeepLug, Directional), plus traits (DriftCharger, ScrappersTread, ColdWeld). Each perk carries a list of `StatMod { stat, op: Add|Mul, value }` and optional tags. The names and values come from the plan.

??? warning "Differences from Plane: §3 (FATE-44, FATE-136)"
    Details: [Loot](../design/loot.md), [Loot architecture](../architecture/loot.md), [Meta](../architecture/meta.md).

    - **The roller lives in `fate_meta::loot`, not `fate_game::loot`**, so the SpacetimeDB module and the web client can share it without fate-game's engine dependencies.
    - **The RNG is seeded from the store seed, the request and the roll index (xxh3) in every backend**, SpacetimeDB included, rather than `ctx.rng()`, so a roll replays exactly from its request.
    - **Fixed loot lines** (`LootTableFile::fixed`): materials given on every roll before the weighted picks. Phase 1's scavenge lines that always dropped are fixed lines. The store tables `data/loot/scavenge_{ruin,wreck,gas_station}.ron` replace the FATE-34 salvage tables, and the store rolls them in both clients.
    - **Debris claims** (FATE-136): a broken prop or a part off a vehicle the player does not own leaves a debris pickup naming its world, placement and catalog object. The store prices it from its catalog (`Catalog::debris`), once per placement and world; unpriced debris grants nothing. These claims are marked unverified in the audit log until Phase 3's server signing.
    - **Drone drops are rolled by the store**, with their own claim rate.
    - **A perk appears once per item, across all its columns**, and **Common items carry one fixed perk**, the perk file's `stock` perk.
    - **Solo claims lower the tier, they do not reroll:** a roll above Uncommon from a solo source becomes Uncommon (§6).
    - **Pity numbers are in `data/meta.ron`** (`pity_runs: 8`, `pity_legendary_multiplier: 4`).

## §4 Crafting, dismantling, patterns, tuning and repair

**Patterns.** An archetype's pattern unlocks after dismantling 3 copies of it at any rarity, or by completing its named objective (tunable). Each dismantle also unlocks the perks rolled on that copy for the pattern, so `unlocked_perks` grows.

**Crafting** requires the pattern, a settlement tier that allows the rarity, and the materials. A crafted item gets one option per column, chosen by the player from `unlocked_perks`. Crafting can never produce two options in a column; only random drops can.

- The workbench gives Common (Mission 1).
- The smelter gives Uncommon (Mission 2).
- The fabricator gives Rare (Mission 3).
- The foundry gives Legendary (Mission 4).
- Exotic patterns come only from named sources.

**Material cost** is the archetype's `base_cost` multiplied by the rarity factor (tunable): Common 1x, Uncommon 1.5x plus a 4-unit uncommon-tier material, Rare 2.5x plus 6 rare-tier, Legendary 4x plus 4 legendary-tier and 8 rare-tier. Example: Common all-terrain tires cost 12 Rubber, 4 Scrap Steel and 2 Polymer.

**Dismantling** returns 40% of the craft cost of the item's rarity, rounded down, scaled by condition / 1000 (tunable). It also increments `dismantle_count` and merges perks into the pattern.

**Tuning** raises one stat by +1 per level, up to the tier's tuning cap (Common 0, Uncommon 2, Rare 5, Legendary and Exotic 10). The cost of level k is k × `tier_tune_cost` materials of the item's tier (tunable).

**Repair** takes condition from c to 1000 at a cost of ceil((1000 − c) / 1000 × 0.3 × craft_cost). Below 250 condition a part works at reduced output, linearly down to 50% at condition 0.

??? warning "Differences from Plane: §4 (FATE-45, FATE-136)"
    Details: [Crafting](../design/crafting.md), [Recipes](recipes.md).

    - **Costs come from the recipes**, in grams. Common all-terrain tyres are FATE-35's recipe: 6 kg of rubber, 1.5 kg of steel and 0.5 kg of polymer for a set of four. **One craft makes the recipe's `count`.**
    - **A Common recipe with `requires_pattern: false` needs no pattern** (Mission 1's tyres). Every higher tier needs the pattern.
    - **The tier materials are one per tier** (`tier_materials` in `data/meta.ron`): aluminium, salvaged microchips, superalloy and resonant crystal.
    - **Salvage never pays more than the part costs.** Salvaging an own part gives `salvage_fraction` (0.3) of one item's bill, rounded down, which is at most a repair from empty (`repair_fraction` 0.3, rounded up). This is the no-loop rule; `salvage_never_pays_more_than_the_part_costs` checks it.
    - **Repair needs a bill, not a recipe.** Parts with no recipe are priced from FATE-31's material bill for their kind and mass, so every vehicle part can be repaired. In the garage, **Repair is one action for the whole vehicle**, for one bill shown first.
    - **Crafted Commons carry no stock perk yet**; dropped Commons do.
    - **The workbench screen is not in the clients yet.** Patterns, crafts with chosen perks and tuning go through the store (FATE-136, #162) and are proven by the scripted session `the_pattern_session_scavenges_unlocks_crafts_tunes_and_repairs`. In play, crafting is the field toolkit's fit (Mission 1) and the garage's Repair.

## §5 Wrecks, the spark and breakdown

- The sim (FATE-31) flags the vehicle Wrecked when the frame's health is 0, or when 3 or more vital parts (engine, transmission, core chip, power cell) are at 0.
- The alien leaves as a spark entity that the player steers for at most 15 s. It possesses a machine within 40 m that the possession whitelist allows, such as a derelict vehicle, a drone or a turret. If it finds none, it returns to the settlement after 15 s.
- Record the wreck:
    - In solo play, the client submits `record_wreck` through the solo-claim path with the damage list, and the server clamps it so condition can only drop.
    - In multiplayer, the server signs `record_wreck`.
    - Either way, `vehicle.state` becomes wrecked and it can never be driven again.
- At the garage, `break_down` returns every non-frame part as an `item_instance` that keeps its archetype, rarity, perks and tuning, with condition reduced to max(0, condition − wreck_damage), where wreck damage is at least 300. The frame becomes Scrap Steel equal to 50% of its craft cost, and the vehicle row becomes broken_down. Equipped weapons come back the same way.
- A starter Common pickup is always available as a loaner when the garage is empty, so the player can never be locked out. It has no perks and can't be broken down.

??? warning "Differences from Plane: §5 (FATE-46, FATE-98)"
    Details: [Wrecks](../design/wrecks.md), [Garage](../design/garage.md).

    - **The spark, then the loaner** (owner-approved, 2026-12-27). When the player's vehicle is wrecked, the spark flies for up to 15 s (`spark_max_s`) at 12 m/s, highlights every possessable machine or vehicle within 40 m without line of sight, and possesses the nearest with the normal hold. The **scrap loaner comes only once the spark ends**: on its timeout, when the player gives up (hold Interact), or when a possession it started ends. It arrives at the last checkpoint or the camp, not "the settlement" in general.
    - **The loaner is a scrap art pickup** (owner decision, FATE-100): street tyres, every part at 35 to 50 % condition, no weapons, a rust finish. It is never in the garage, so it can't be wrecked for good or broken down. It is offered whenever no garage vehicle can go.
    - **The frame takes landing damage**, so a drop of 20 m or more wrecks the frame.
    - **Wrecks are permanent per mission** (`wreck_mode`): Mission 1, the tutorial, is `Free`; Mission 2 on and every activity are `Permanent`. Flips, a lost wheel and getting stuck always reset for free.
    - **A frame's craft cost is its scrap bill** (its `data/damage.ron` bill times its mass), since no recipe makes a frame.
    - **Group activities** will wreck the player's vehicle at match end, with the activity server signing `record_wreck`; that waits for the activity servers.

## §6 Economy safety

**Daily caps** apply per account per UTC day to non-server-authoritative sources (solo PVE, solo world mining, local deliveries) (tunable):

- Common tier: 5,000 units.
- Uncommon tier: 1,200 units.
- Rare and above: 0 from solo sources, server-authoritative only.

Items from solo play are capped at Uncommon.

**Plausibility.** A solo claim covering an interval of T seconds is rejected if, for any material, amount > T/60 × max_yield_per_min[class][material] × 1.25. Per-minute rates by vehicle class (tunable):

- Excavator: 600 dirt, 180 ore.
- Pickup: 120 scrap.
- Dump truck: 0 for mining, but it carries other vehicles' haul.

Claims must also carry `start_tick` and `end_tick`, which must not overlap the account's previous claim. The wall-clock interval must be at least 90% of the tick interval.

**Sandbox flag.** Anything created in sandbox mode has `sandbox=true` and lives only in the in-memory store. The SpacetimeDB adapter refuses to insert a sandbox item, and no reducer accepts one.

**Audit log.** Every change to an inventory or material stack writes one audit row. The admin CLI can run `fate-tools admin audit --account N --since …` and `admin revert --request-id R`, which writes compensating rows.

**Duplication detection** runs as a nightly job (`fate-tools admin dupe-scan`) and checks that:

- every `item_instance` has exactly one creating audit row,
- for each account and material, the sum of audit deltas equals `material_stack.amount`,
- no `request_id` appears twice.

Any mismatch raises an alert.

??? warning "Differences from Plane: §6 (FATE-48, FATE-136)"
    Details: [Economy safety](../design/economy-safety.md), [Admin tools](../guides/admin-tools.md).

    - **Daily caps count units; stores hold grams.** A day's total per tier is kept in thousandths of a unit.
    - **The numbers are in `data/economy.ron`**, including per-class claim rates for items, enemy kills and debris, and `salvage_fraction`.
    - **A rate limit** (not in 07a): a token bucket of 20 mutating player calls a second with bursts of 40. Repeats of a call that already succeeded are free; signed server calls, `record_wreck` and edit batches are not limited.
    - **Revert writes compensating rows** for a request's material deltas and destroys the items it created. A request that destroyed an item (a dismantle, a breakdown), or whose materials have since been spent, can't be reverted (`Conflict`).
    - **The admin tools are publisher-only calls** on the module, and `MetaAdmin` on the memory store.
    - **The scavenge claims ride the plausibility rule** with the store's own windows: a burst too big for its window waits and is claimed later, and a mission reward waits for a window long enough (see [Mission 2](../design/missions/m2-running-water.md#the-water-works) for the worked example).

## §7 Solo world saves and edit sync

- A world is its seed, its settings and its `gen_version`, plus one edit log per chunk.
- `EditOp { brush: Sphere|Box|Capsule, size_mm: u16, pos: ChunkLocal(i16 × 3, in 1/64 m units), material: u8, mode: Add|Remove|Paint, strength: u8 }`. It encodes to 16 bytes or less with bincode.
- Playing alone, the client applies edits locally, sorted by (tick, local_seq). It uploads them in batches every 10 s or every 64 edits, whichever comes first, through `append_edits(from_seq)`. A seq conflict returns Conflict, and the client refetches.
- Compaction: when a chunk's log passes 256 edits, the owner client or the world server produces a snapshot. It uses the chunk's SDF voxels (32³ × (i8 distance + u8 material) = 64 KiB), compressed with zstd level 9. It goes to object storage at `worlds/{world_id}/chunks/{cx}_{cy}_{cz}/{upto_seq}.zst`, then `put_snapshot` runs, and edits at or below `upto_seq` are pruned after 24 h.
- Object storage is S3-compatible: MinIO when self-hosted, R2 or S3 in production. Clients fetch snapshots through signed URLs that expire after 10 minutes.
- Loading a chunk takes the newest snapshot, then the edits after it. If neither exists, the chunk is generated from the seed.
- Friend worlds (up to 8 players) use the same format, ordered by a world server. Activity maps keep no edits and are generated from the seed each run.

??? warning "Differences from Plane: §7 (FATE-47)"
    Details: [World persistence](../architecture/world-persistence.md), [World](../architecture/world.md).

    - **Local only, for now.** World stores are in memory (tests), on disk (desktop) and in IndexedDB (web). The backend hosts the same calls; a remote world store over it is the server's part.
    - **Edits are 16-byte `EditRecord`s** owned by the world crate, quantised (1/64 m, rotation to about 0.005 rad) on apply only in worlds that persist.
    - **zstd at ruzstd's fastest level**, not level 9: the pure-Rust encoder gives the same bytes on every platform and in wasm. Typical snapshots are 296 B.
    - **A local store prunes at once** when it stores a snapshot; a server waits 24 h.
    - **The seam gained `chunks(world)`**, so a save opens without scanning the world.
    - **Craters and detached islands persist** through a save (FATE-133): a blast's crater and the islands it cuts loose are edits like any other.

## §8 Power-cell charge and grid points (owner-approved)

- Every vehicle has a power cell part. Lead-acid holds 20 kWh, a lithium pack 45 kWh and solid-state 70 kWh (tunable).
- Charge drains with drive energy (the integral of wheel power ÷ drivetrain efficiency), plus ability use, plus 0.2 kW for idle systems.
- Combustion engines also draw from the cell, as "alien conversion", which keeps the mechanic to a single resource.
- Below 10% charge the vehicle enters Limp mode: power is capped at 15% and abilities are disabled. At 0% it keeps a floor of 8% power, which is enough to crawl about 20 km/h on flat ground. It never stops dead.
- Grid points are charging pads at the settlement and at restored substations. They charge at 50 kW, or 150 kW once the Power grid project is built. Possessing a derelict generator gives a one-time 25% top-up.
- The HUD shows charge and estimated range: remaining kWh ÷ average consumption over the last 60 s.

??? warning "Differences from Plane: §8 (FATE-97)"
    Details: [Power](../design/power.md), [Power cell](power-cell.md).

    - **The floor is 3% of rated power at the wheels, with a 22 km/h governor**, not an 8% engine cap. 8% of the art pickup's 106 kW held 56 km/h on the flat and stalled on any climb over 2%. 3% at the wheels climbs to 26%, and the governor holds 22 km/h on the flat, so it never strands.
    - **The cell is the `Battery` part**, with the existing capacities (the art pickup's is 20 kWh, lead-acid). Limp mode is the same for every cell.
    - **Abilities pay per cast**, spending their kWh at once, and are refused in limp mode. The steady ability draw term is wired and 0 today.
    - **Activities start full**: the garage keeps each vehicle's charge, and a vehicle spawned for a run starts with a full cell.
    - **The range estimate is a distance**: the charge left over the average draw, times the average speed over the same minute.
    - **The camp's grid point is a slot** (`grid_point` in `data/settlements/camp.ron`, the pylon) that charges once the camp is unlocked.

## §9 Garage and vehicle selection (owner-approved)

- The garage UI at the settlement lists `my_garage`: the vehicles that are ok, wrecked or broken down, each with its fitted parts and derived stats.
- From the garage you can fit parts, rename vehicles and break down wrecks.
- Before joining an activity you pick exactly one vehicle in an ok state, and it's locked for the run. In open world you swap only at a garage. Possession is temporary and never changes your garage vehicle.
- The garage holds 6 vehicles at first and grows with settlement tier (tunable).

??? warning "Differences from Plane: §9 (FATE-98, FATE-136)"
    Details: [Garage](../design/garage.md), [Inventory and garage screen](../design/ui-inventory.md).

    - **The garage is the store's** (FATE-136): every change is one store op (`equip`, `unequip`, `rename_vehicle`, `assemble`, `select_vehicle`, `release_vehicle`, `break_down`, `repair`), and the client's garage is a projection of it. A save from before the store imports once, crash-safely.
    - **"Frame rating" is defined here:** 1.25 times the mass of the vehicle file's stock parts.
    - **Needed parts:** every mount of a needed kind must be filled (engine, gearbox, power cell, core chip, suspension, tyres and the bed), a longer list than the three vital kinds.
    - **Construction machines are listed by id** (`construction` in `data/garage.ron`, today the K-51 crane). They take no weapons and never enter a garage.
    - **The pad holds one live vehicle:** focusing a vehicle in the roster swaps it in where the player's vehicle stands, so the parts screen fits parts on it.
    - **The pick is a mission flag** (`start.choose_vehicle`). Mission 1 keeps its story pickup, which becomes the first garage vehicle when it completes.
    - **The garage bay is a workshop with an up-and-over door**, standing beyond the camp's `garage_pad` slot.
    - **Repair is one action for the whole vehicle** (see §4).

## §10 Light weapons (machine guns) and projectiles

- Weapons mount on a WeaponMount part (hood, bed, roof or rear), sized light, medium or heavy. A mount turns at 180°/s for light, 120°/s for medium and 80°/s for heavy, with pitch from −10° to +45°.
- Machine gun archetypes (light mount): Rapid fires 900 rpm at 12 damage, Balanced 600 rpm at 18, and Heavy 360 rpm at 30. Shared stats (tunable):
    - Muzzle velocity 900 m/s and gravity 1.0 g.
    - Magazine 120 rounds, reloading in 2.5 s.
    - Heat +1.2 per shot against capacity 100, dissipating at 25/s. Over 100 it overheats and locks for 2 s.
    - Range falloff from 120 m to 250 m, down to 50% damage.
- Projectiles are simulated as ray segments, one per tick (v·dt). They are tested against hitboxes, never physics bodies: each part has an oriented-box hitbox, and the part takes the damage. Tracers render one in every three rounds.
- Damage model per part: the part takes damage × (1 − armour_mitigation). Armour panels absorb hits to the parts behind them: frame, engine, power cell. Sheet steel mitigates 20%, composite 35% (tunable).
- Weapon perk columns are Barrel, Feed, Trait 1, Trait 2 and Origin, with the example perks from the plan. Their data lives in `data/weapons/mg.ron` and `data/perks/weapons.ron`.

??? warning "Differences from Plane: §10 (FATE-49)"
    Details: [Weapons](../design/weapons.md), [Combat](../architecture/combat.md).

    - **A gun cools only while it is not firing**, after `cool_delay_s` (0.3 s) without a round. With cooling while firing, no machine gun could overheat: Rapid adds 18 heat/s against 25/s of cooling.
    - **What a round hits is decided by class:** the nearest armour or shielded part (engine, power cell, core chip) it meets inside the hull, else the frame, since the frame's box is the whole hull.
    - **Hit boxes come from the data** (`hitbox`, else the box around the part's collision hulls or primitives).
    - **Construction machines have no mounts**, from the garage's list.
    - **Perk hooks:** the always-on perks change stats; Momentum Gunner, Scrap Feeder and Convoy-Born are hooks the systems check.
    - **The models are generated** (GenCraft + TRELLIS.2), split into yoke and gun for aiming.
    - **Light weapon mounts unlock with Mission 2** (§13).

## §11 Hollow drones (first enemy)

Drone types (tunable):

- Skitter is a ground crawler with 60 HP that does 15 damage per melee hit at 1.5 s intervals and moves at 14 m/s.
- Wasp flies with 40 HP, fires a 6-damage beam at 5 shots/s from 40 m, and moves at 22 m/s.

Both are kinematic bodies with simple collision. They don't get full physics.

States: Dormant → Alert (player within 80 m with line of sight, or noise: Straight Pipe perk, gunfire within 150 m) → Chase → Attack (in range) → Flee (HP below 20%, Wasp only) → Return (lost the target for 8 s).

Wasps steer using velocity obstacles against nearby drones. Skitters steer by flow field on the terrain nav grid at 2 m resolution, built per chunk.

Spawning: from nests (world-gen ruins tagged `hollow_nest`) and from scripted mission waves. No more than 24 drones are active within 300 m of a player, and none spawn within 60 m of the player or in their view frustum.

Drops come from `data/loot/hollow_drone.ron`: Common materials, with a small chance of a corrupted-core fragment (Phase 5).

??? warning "Differences from Plane: §11 (FATE-50)"
    Details: [Enemies](../design/enemies.md), [AI](../architecture/ai.md).

    - **Drone colliders are sensors:** a drone never pushes a vehicle. Contact comes from a ray toward the vehicle's frame.
    - **Hits work both ways:** a drone's attack lands on the vehicle part a straight line meets first, resolved like a round, so armour shields what is behind it.
    - **Nests are not placed by world generation yet** (no `hollow_nest` tag): scenarios and missions add them.
    - **Noise has a hook but no source** yet.
    - **Additions:** one drone that spots a target wakes its whole nest; Wasps hold off at 60 % of their beam range; a quiet nest with no player within 360 m sleeps and later spawns whole again. Ramming a drone above 30 km/h closing speed damages it.
    - **The parts move only in the clients** (rotors, arms, legs), so the golden replays do not see them.
    - **The nav grid builds on the sim thread** (about 0.015 ms a tile, against a 2 ms budget).
    - **Drone drops are rolled by the store** (§3).

## §12 First lineage: Conduit, plus core chip stats

Conduit's abilities (tunable):

- **Super, Storm Host:** for 10 s, arcs hit up to 4 enemies within 25 m every 0.5 s for 35 damage each, chaining once to the next target within 10 m for 50% damage. It costs a full Super meter of 1,000.
- **Pulse, EMP burst:** thrown 30 m, radius 12 m. Engines in range stall, dropping to 0 power for 2.5 s; drones are disabled for 3 s. Base cooldown 30 s.
- **Surge, magnetic dash:** an 8 m lateral impulse with a velocity change of 9 m/s, applied to the chassis as an impulse at the centre of mass. Base cooldown 12 s, with 2 charges.

The core chip has four slots: Cortex, Sensor, Conduit and Heart. Each chip rolls points across six stats: Resonance, Pulse, Surge, Integrity, Sync and Overclock. Totals by rarity: Common 30–36, Uncommon 40–46, Rare 50–56, Legendary 60–68. Exotic is Legendary's range plus a unique perk.

- Per stat, the points add up across all four chips and are capped at 100.
- Super charge rate: base_rate × (1 + Resonance/100).
- Pulse and Surge cooldowns: base × (1 − 0.5 × stat/100).
- Integrity gives damage resistance of stat × 0.25%, up to 25%.
- Sync improves handling and aim assist: +stat × 0.15% steering rate and an aim-assist cone of stat × 0.02°.
- Overclock speeds weapon heat dissipation and reload by stat × 0.3%.

Traits and Echoes are out of scope until Phase 5. Their two Trait slots are stubbed in the data model.

??? warning "Differences from Plane: §12 (FATE-51)"
    Details: [Lineages](../design/lineages.md), [Core chips](../design/core-chips.md).

    - **The chip slots are on the account** (`equip_chip`, `unequip_chip`, `select_lineage`), so a vehicle swap keeps them, and **the ability state travels with the alien**, not the vehicle.
    - **Chips drop; nothing crafts them.** **Each chip has a primary and a secondary stat** (owner decision), taking 50 % and 30 % of its points.
    - **The alien takes the account's lineage and chips in play** (store mode, at attach and after every refresh; `the_accounts_lineage_and_chips_reach_the_alien_in_play`). A new account, headless scenes and the golden replays are Conduit with no chips.
    - **Every chip stat acts only when the alien has chips**, on the vehicle it drives: Integrity on weapon and drone hits (not crash or contact damage), Sync on the steering rate, Overclock on heat dissipation and reload (`crates/game/tests/chip_stats.rs`). **Sync's aim-assist cone takes effect with FATE-143**: there is no aim assist yet, and Sync has no turret slew-rate rule.
    - **Storm Host and the EMP act on the Hollow drones only** (and the EMP stalls engines); hitting other players waits for PvP.
    - **The meter fills with damage dealt**; the objective and drifting sources wait for the systems that report them.
    - **Dash charges recharge one after another**, 12 s each.
    - **Abilities pay their kWh per cast** from the power cell (§8).

## §13 Settlement camp and Mission 2 "Running Water"

The camp (from Mission 1) has a workbench, a garage pad, a grid point and a crystal seed. A settlement row is created and placed at a world-gen site flagged `settlement_site`.

Mission 2 beats:

1. A cutscene shows the crystal seed overheating (timeline file `data/missions/m2_intro.ron`).
2. Possess the derelict excavator, which uses the mission's temporary excavator prefab and the arm and bucket rig from the Phase 1 world-edit brushes. Dig a 60 m channel from the river to the camp. Progress counts voxels removed along a spline corridor; 70% fill is enough.
3. Collect 6 pipe sections from the ruined depot and haul them in the pickup bed, which uses cargo (FATE-32). Sections broken in transit respawn at the depot.
4. Possess two pump stations and hold them for 90 s against 3 waves of Skitters and Wasps.
5. An outro cutscene plays, and Water works completes: the smelter unlocks, light weapon mounts unlock and the `utilities.water` flag is set.

Mission state is server-validated in multiplayer. In solo play it's stored as `project_progress` with stages, so quitting resumes at the last stage.

??? warning "Differences from Plane: §13 (FATE-52)"
    Details: [Settlements](../design/settlements.md), [Mission 2](../design/missions/m2-running-water.md), [Excavator](../design/excavator.md), [Pipes](../design/pipes.md), [Pumps](../design/pumps.md).

    - **The camp is a record inside the player's world**, not a world of its own, at the world generator's `Settlement` anchor (the one Mission 1 uses), not a `settlement_site` flag.
    - **The excavator is a possessable machine**, kinematic like the forklift, not a mission prefab. **"70 % voxel removal" is measured on the channel's centre line:** a sample counts once the ground is 1 m below its untouched height. The channel runs from the camp towards the town. The rig never pushes a vehicle.
    - **The pipe depot is on the settlement road, 60 m short of the ford**, and pipes are collected by driving through them. A section breaks when it is thrown out of the bed or hit hard (500 N·s). Several trips are allowed.
    - **The hold's clock runs only while both stations run**, and kills do not gate it. A station is a tool, possessed until the alien jumps back.
    - **The Water Works is a fourth beat, right after the hold.** The mission loot is the project's materials (200 scrap steel, 80 copper wire and 40 polymer), rolled by the store from three loot sources; the salvage goes to the project through the store (`contribute`). The beat waits for the store to report the project done, and the store unlocks Water and the smelter on the account. Without the store (headless scenes and goldens) the objective is met at once.
    - **Checkpoints are the save's mission checkpoints**, one at each stage's start. The store keeps the project's progress; the save keeps only the calls in flight, to resend them.
    - **From a tool machine, Possess recalls the alien to its pickup from anywhere** when nothing is in reach.
    - **In the playtest builds Mission 2 follows Mission 1** on the same map and save (#158).
