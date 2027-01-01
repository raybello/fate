//! The store's rules, written once over a small [`Db`] trait (FATE-43).
//!
//! Every backend runs this engine: the memory store over its maps, the
//! SpacetimeDB module over its tables inside a transaction, and a Postgres
//! service if we ever move (ADR 0010). An adapter's job shrinks to identity
//! (session or `ctx.sender` to an [`AccountId`]), storage and transport.
//!
//! Each call validates everything before it writes, so a failed call leaves
//! nothing behind even on a backend without transactions.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use xxhash_rust::xxh3::xxh3_64;

use crate::rules::{TICK_HZ, utc_day};
use crate::*;

/// An account row (07a `account`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountRow {
    /// Shown to others.
    pub display_name: String,
    /// A sandbox account (memory store only).
    pub sandbox: bool,
    /// [`Utility`] bitflags.
    pub utilities: u32,
    /// Creation time, ms since the epoch.
    pub created_ms: u64,
    /// The previous solo claim: (end tick, store time in ms).
    pub last_claim: Option<(u64, u64)>,
    /// The vehicle locked for a run (FATE-98 `Select`), if any.
    pub selected: Option<VehicleId>,
    /// The rate limiter's bucket: thousandths of a call, and when it was
    /// last filled (FATE-48).
    #[serde(default)]
    pub bucket: (u32, u64),
    /// The chosen lineage (FATE-51).
    #[serde(default)]
    pub lineage: Option<LineageId>,
    /// Chips in the account's four slots.
    #[serde(default)]
    pub chips: Vec<(ChipSlot, ItemId)>,
}

/// An item row (07a `item_instance`, `perk_roll` and `item_tuning`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemRow {
    /// The owner.
    pub owner: AccountId,
    /// What it is.
    pub archetype: ArchetypeId,
    /// Its tier.
    pub rarity: Rarity,
    /// Perk columns.
    pub perks: Vec<PerkSlotRoll>,
    /// Tuning levels, by stat.
    pub tuning: Vec<(StatId, u8)>,
    /// Per-mille condition.
    pub condition: u16,
    /// Origin trait.
    pub origin: Option<OriginId>,
    /// Sandbox item.
    pub sandbox: bool,
    /// Where it is fitted.
    pub equipped: Option<(VehicleId, MountSlot)>,
    /// How it was made.
    pub source: ItemSource,
    /// A core chip's points, by stat.
    #[serde(default)]
    pub chip_stats: Vec<(ChipStat, u8)>,
}

/// A vehicle row (07a `vehicle`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VehicleRow {
    /// The owner.
    pub owner: AccountId,
    /// The class.
    pub class: VehicleClass,
    /// The name.
    pub name: String,
    /// The frame item (0 for the loaner).
    pub frame_item: ItemId,
    /// The state.
    pub state: VehicleState,
    /// The loaner pickup.
    pub loaner: bool,
    /// Damage per fitted part, recorded at the wreck.
    pub wreck_damage: Vec<(ItemId, u16)>,
}

/// A pattern row (07a `pattern_unlock`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatternRow {
    /// Craftable.
    pub unlocked: bool,
    /// Dismantles so far.
    pub dismantle_count: u16,
    /// Unlocked perks, sorted.
    pub perks: Vec<PerkId>,
}

/// A world row (07a `world`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldRow {
    /// The owner.
    pub owner: AccountId,
    /// Members, owner first (8 or fewer).
    pub members: Vec<AccountId>,
    /// The seed.
    pub seed: u64,
    /// The settings.
    pub settings: WorldSettings,
}

/// What a successful call returned, kept for idempotent repeats.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Outcome {
    /// No value.
    Unit,
    /// A new item.
    Item(ItemId),
    /// New items (a craft makes a recipe's count).
    Items(Vec<ItemId>),
    /// Materials made, in grams.
    Materials(Vec<(MaterialId, u32)>),
    /// The compensating rows of a revert.
    Reverted(Vec<AuditRow>),
    /// What an unequip removed.
    Unequipped(Option<ItemId>),
    /// A tuning level.
    Level(u8),
    /// A condition.
    Condition(u16),
    /// A solo grant.
    Grant(GrantReceipt),
    /// A match's grants.
    Grants(Vec<GrantReceipt>),
    /// A dismantle.
    Dismantle(DismantleReceipt),
    /// A breakdown.
    Breakdown(BreakdownReceipt),
    /// Project progress.
    Progress(ProjectProgress),
    /// A new world.
    World(WorldId),
    /// The next edit sequence number.
    Seq(u32),
    /// A queue ticket.
    Ticket(QueueTicket),
    /// A new vehicle.
    Vehicle(VehicleId),
    /// A claimed match. Last, so stored requests written before it still
    /// decode.
    Match(MatchClaim),
}

/// A stored request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoredRequest {
    /// Whose request it was (0 for a server call with no single owner).
    pub owner: AccountId,
    /// The method.
    pub method: String,
    /// A hash of the call's arguments.
    pub args: u64,
    /// Its result.
    pub outcome: Outcome,
}

/// The storage an engine runs over. Reads return owned rows; list methods
/// return rows sorted by key, so every backend iterates in the same order.
pub trait Db {
    /// Store time, ms since the epoch.
    fn now_ms(&self) -> u64;
    /// A fresh row id, never reused.
    fn next_id(&mut self) -> u64;

    /// An account.
    fn account(&self, id: AccountId) -> Option<AccountRow>;
    /// Writes an account.
    fn put_account(&mut self, id: AccountId, row: AccountRow);

    /// An item.
    fn item(&self, id: ItemId) -> Option<ItemRow>;
    /// Writes an item.
    fn put_item(&mut self, id: ItemId, row: ItemRow);
    /// Deletes an item.
    fn delete_item(&mut self, id: ItemId);
    /// An account's items, by id.
    fn items_of(&self, owner: AccountId) -> Vec<(ItemId, ItemRow)>;
    /// Items fitted to a vehicle, by id.
    fn items_on(&self, vehicle: VehicleId) -> Vec<(ItemId, ItemRow)>;

    /// A material stack's amount (0 if none).
    fn material(&self, owner: AccountId, m: MaterialId) -> u64;
    /// Sets a stack; 0 removes it.
    fn set_material(&mut self, owner: AccountId, m: MaterialId, amount: u64);
    /// An account's non-empty stacks, by material.
    fn materials_of(&self, owner: AccountId) -> Vec<MaterialStack>;

    /// Units claimed from solo sources on a UTC day, by tier.
    fn daily(&self, owner: AccountId, day: u32, tier: Rarity) -> u64;
    /// Sets the day's total.
    fn set_daily(&mut self, owner: AccountId, day: u32, tier: Rarity, amount: u64);

    /// A pattern.
    fn pattern(&self, owner: AccountId, a: ArchetypeId) -> Option<PatternRow>;
    /// Writes a pattern.
    fn put_pattern(&mut self, owner: AccountId, a: ArchetypeId, row: PatternRow);
    /// An account's patterns, by archetype.
    fn patterns_of(&self, owner: AccountId) -> Vec<(ArchetypeId, PatternRow)>;

    /// A vehicle.
    fn vehicle(&self, id: VehicleId) -> Option<VehicleRow>;
    /// Writes a vehicle.
    fn put_vehicle(&mut self, id: VehicleId, row: VehicleRow);
    /// An account's vehicles, by id.
    fn vehicles_of(&self, owner: AccountId) -> Vec<(VehicleId, VehicleRow)>;

    /// An account's mmr in an activity, if it has played it (FATE-61).
    fn mmr(&self, owner: AccountId, activity: ActivityId) -> Option<i32>;
    /// Sets it.
    fn set_mmr(&mut self, owner: AccountId, activity: ActivityId, mmr: i32);
    /// One player's stored match result (07a `match_result`).
    fn match_result(&self, match_id: u64, owner: AccountId) -> Option<MatchResultRow>;
    /// Stores one.
    fn put_match_result(&mut self, row: MatchResultRow);
    /// A pending account link (FATE-99): the account a secret links to, and
    /// when the secret stops working (store ms).
    fn link_secret(&self, secret: &[u8; 16]) -> Option<(AccountId, u64)>;
    /// Sets or clears one.
    fn set_link_secret(&mut self, secret: [u8; 16], link: Option<(AccountId, u64)>);
    /// The account an identity provider's (issuer, subject) is linked to.
    fn account_link(&self, issuer: &str, subject: &str) -> Option<AccountId>;
    /// Links (issuer, subject) to an account.
    fn put_account_link(&mut self, issuer: &str, subject: &str, account: AccountId);

    /// Runs of an activity since the last Legendary.
    fn pity(&self, owner: AccountId, activity: ActivityId) -> u16;
    /// Sets the pity counter.
    fn set_pity(&mut self, owner: AccountId, activity: ActivityId, runs: u16);

    /// Materials contributed to a project.
    fn project(&self, owner: AccountId, p: ProjectId) -> Vec<(MaterialId, u64)>;
    /// Writes a project's materials.
    fn put_project(&mut self, owner: AccountId, p: ProjectId, mats: Vec<(MaterialId, u64)>);

    /// A world.
    fn world(&self, id: WorldId) -> Option<WorldRow>;
    /// Writes a world.
    fn put_world(&mut self, id: WorldId, row: WorldRow);
    /// Chunks of a world with edits or a snapshot, sorted.
    fn chunks(&self, w: WorldId) -> Vec<ChunkCoord>;
    /// Edits in a chunk's log.
    fn chunk_len(&self, w: WorldId, c: ChunkCoord) -> u32;
    /// Appends edits at sequence numbers `from..`.
    fn append_edits(&mut self, w: WorldId, c: ChunkCoord, from: u32, edits: &[EditRecord]);
    /// Edits from a sequence number on.
    fn edits_from(&self, w: WorldId, c: ChunkCoord, from: u32) -> Vec<(u32, EditRecord)>;
    /// The newest snapshot.
    fn snapshot(&self, w: WorldId, c: ChunkCoord) -> Option<SnapshotRef>;
    /// Writes the snapshot.
    fn put_snapshot(&mut self, w: WorldId, c: ChunkCoord, s: SnapshotRef);

    /// An account's place in the queue.
    fn ticket(&self, owner: AccountId) -> Option<QueueEntry>;
    /// Sets or clears it.
    fn set_ticket(&mut self, owner: AccountId, t: Option<QueueEntry>);
    /// Everyone in the queue, by ticket.
    fn queue(&self) -> Vec<(AccountId, QueueEntry)>;
    /// An account's seat in a match that is starting or running.
    fn seat(&self, owner: AccountId) -> Option<Seat>;
    /// Sets or clears it.
    fn set_seat(&mut self, owner: AccountId, s: Option<Seat>);
    /// A match.
    fn match_row(&self, id: u64) -> Option<MatchRow>;
    /// The matches that are not closed, by id.
    fn open_matches(&self) -> Vec<(u64, MatchRow)>;
    /// Writes a match.
    fn put_match(&mut self, id: u64, row: MatchRow);

    /// A stored request.
    fn request(&self, req: RequestId) -> Option<StoredRequest>;
    /// Stores a request.
    fn put_request(&mut self, req: RequestId, r: StoredRequest);

    /// Appends an audit row (the backend assigns `id`).
    fn audit(&mut self, row: AuditRow);
    /// Audit rows for an owner (or all), at or after a time, oldest first.
    fn audit_rows(&self, owner: Option<AccountId>, since_ms: u64) -> Vec<AuditRow>;
    /// The audit rows a request wrote.
    fn audit_of(&self, req: RequestId) -> Vec<AuditRow>;
    /// Every item id (the dupe scan).
    fn all_items(&self) -> Vec<ItemId>;
    /// Every material stack (the dupe scan).
    fn all_stacks(&self) -> Vec<((AccountId, MaterialId), u64)>;
    /// A change for the owner's subscription. Backends whose reads are
    /// already subscriptions (SpacetimeDB views) ignore it.
    fn delta(&mut self, _owner: AccountId, _d: InventoryDelta) {}
}

/// Who is making a call, once the adapter has checked identity.
#[derive(Clone, Copy, Debug)]
pub enum Actor<'a> {
    /// A signed-in player.
    Player(AccountId),
    /// A trusted server, to be verified against the call's signing bytes.
    Server(&'a ServerAuth),
}

/// The rules, content, roller and verifier a store runs with.
#[derive(Clone)]
pub struct Engine {
    /// The rules.
    pub rules: Arc<MetaRules>,
    /// The content catalog.
    pub catalog: Arc<Catalog>,
    /// The loot roller.
    pub roller: Arc<dyn LootRoller>,
    /// Trusted server signatures.
    pub verifier: Arc<dyn ServerVerifier>,
    /// Seeds every roll.
    pub seed: u64,
}

type R<T> = Result<T, MetaError>;

/// The audit note of a world-object debris claim (FATE-136), followed by
/// `unverified world=<id>`; a set piece's starts with [`SET_PIECE_NOTE`].
pub const DEBRIS_NOTE: &str = "claim_debris";
/// The audit note of a set piece's debris claim.
pub const SET_PIECE_NOTE: &str = "claim_debris set_piece";

/// A request id that cannot collide with a client's: the top bit is set.
pub fn internal_req(tag: u64, id: u64) -> RequestId {
    (1u128 << 127) | ((tag as u128) << 64) | id as u128
}

/// One call's audit rows, written as the call goes.
struct Tx {
    req: RequestId,
    actor: AccountId,
    server: Option<u32>,
    note: String,
    at_ms: u64,
    seq: u16,
}

impl Tx {
    #[allow(clippy::too_many_arguments)]
    fn log(
        &mut self,
        db: &mut dyn Db,
        owner: AccountId,
        kind: AuditKind,
        item: Option<ItemId>,
        vehicle: Option<VehicleId>,
        material: Option<MaterialId>,
        delta: i64,
    ) {
        db.audit(AuditRow {
            id: 0,
            at_ms: self.at_ms,
            actor: self.actor,
            owner,
            server: self.server,
            request_id: self.req,
            seq: self.seq,
            kind,
            item,
            vehicle,
            material,
            delta,
            note: self.note.clone(),
        });
        self.seq += 1;
    }
}

fn view(id: ItemId, r: &ItemRow) -> ItemView {
    ItemView {
        id,
        archetype: r.archetype,
        rarity: r.rarity,
        perks: r.perks.clone(),
        tuning: r.tuning.clone(),
        condition: r.condition,
        origin: r.origin,
        sandbox: r.sandbox,
        equipped_on: r.equipped,
        source: r.source,
        chip_stats: r.chip_stats.clone(),
    }
}

fn pattern_view(a: ArchetypeId, p: Option<&PatternRow>) -> PatternView {
    PatternView {
        archetype: a,
        unlocked: p.is_some_and(|p| p.unlocked),
        dismantle_count: p.map_or(0, |p| p.dismantle_count),
        unlocked_perks: p.map_or(vec![], |p| p.perks.clone()),
    }
}

fn owned_item(db: &dyn Db, acc: AccountId, id: ItemId) -> R<ItemRow> {
    match db.item(id) {
        None => Err(MetaError::NotFound),
        Some(i) if i.owner != acc => Err(MetaError::Unauthorized),
        Some(i) => Ok(i),
    }
}

fn owned_vehicle(db: &dyn Db, acc: AccountId, id: VehicleId) -> R<VehicleRow> {
    match db.vehicle(id) {
        None => Err(MetaError::NotFound),
        Some(v) if v.owner != acc => Err(MetaError::Unauthorized),
        Some(v) => Ok(v),
    }
}

fn has(db: &dyn Db, acc: AccountId, cost: &[(MaterialId, u32)]) -> bool {
    cost.iter().all(|&(m, n)| db.material(acc, m) >= n as u64)
}

fn fitted(db: &dyn Db, v: VehicleId) -> Vec<(MountSlot, ItemId)> {
    let mut f: Vec<_> = db
        .items_on(v)
        .into_iter()
        .filter_map(|(id, i)| i.equipped.map(|(_, slot)| (slot, id)))
        .collect();
    f.sort();
    f
}

fn vehicle_view(db: &dyn Db, id: VehicleId, v: VehicleRow) -> VehicleView {
    VehicleView {
        id,
        class: v.class,
        name: v.name,
        frame_item: v.frame_item,
        state: v.state,
        loaner: v.loaner,
        fitted: fitted(db, id),
        wreck_damage: v.wreck_damage,
    }
}

/// Vehicle `id` with its fitted items, if `acc` owns it and it drives.
fn brought(db: &dyn Db, acc: AccountId, id: VehicleId) -> Option<BroughtVehicle> {
    let row = owned_vehicle(db, acc, id).ok()?;
    (row.state == VehicleState::Ok).then(|| BroughtVehicle {
        vehicle: vehicle_view(db, id, row),
        items: db.items_on(id).iter().map(|(i, r)| view(*i, r)).collect(),
    })
}

fn add_mat(db: &mut dyn Db, tx: &mut Tx, acc: AccountId, m: MaterialId, delta: i64) {
    if delta == 0 {
        return;
    }
    let amount = (db.material(acc, m) as i64 + delta) as u64;
    db.set_material(acc, m, amount);
    tx.log(db, acc, AuditKind::Material, None, None, Some(m), delta);
    db.delta(
        acc,
        InventoryDelta::Material(MaterialStack {
            material: m,
            amount,
        }),
    );
}

fn put_item_logged(db: &mut dyn Db, tx: &mut Tx, id: ItemId, row: ItemRow) {
    let owner = row.owner;
    let v = view(id, &row);
    db.put_item(id, row);
    tx.log(db, owner, AuditKind::ItemChanged, Some(id), None, None, 0);
    db.delta(owner, InventoryDelta::Item(v));
}

fn destroy_item(db: &mut dyn Db, tx: &mut Tx, id: ItemId) {
    if let Some(r) = db.item(id) {
        db.delete_item(id);
        tx.log(
            db,
            r.owner,
            AuditKind::ItemDestroyed,
            Some(id),
            None,
            None,
            -1,
        );
        db.delta(r.owner, InventoryDelta::ItemRemoved(id));
    }
}

/// A hash of a call's arguments, kept with its result: a repeat must carry
/// the same arguments, or it is a `Conflict` (a captured request id cannot
/// be reused for a different call, signed or not).
fn args_hash<T: Serialize>(method: &str, args: &T) -> u64 {
    xxh3_64(&crate::rules::signing_bytes(method, args))
}

fn replay(
    db: &dyn Db,
    req: RequestId,
    owner: AccountId,
    args: u64,
    method: &str,
) -> R<Option<Outcome>> {
    match db.request(req) {
        None => Ok(None),
        Some(r) if r.owner == owner && r.method == method && r.args == args => Ok(Some(r.outcome)),
        Some(_) => Err(MetaError::Conflict),
    }
}

fn store(
    db: &mut dyn Db,
    req: RequestId,
    owner: AccountId,
    args: u64,
    method: &str,
    outcome: Outcome,
) {
    db.put_request(
        req,
        StoredRequest {
            owner,
            method: method.into(),
            args,
            outcome,
        },
    );
}

macro_rules! replay {
    ($db:expr, $req:expr, $owner:expr, $args:expr, $method:literal, $variant:ident) => {
        if let Some(out) = replay($db, $req, $owner, $args, $method)? {
            return match out {
                Outcome::$variant(x) => Ok(x),
                _ => Err(MetaError::Conflict),
            };
        }
    };
    ($db:expr, $req:expr, $owner:expr, $args:expr, $method:literal) => {
        if replay($db, $req, $owner, $args, $method)?.is_some() {
            return Ok(());
        }
    };
}

impl Engine {
    fn rules(&self) -> &MetaRules {
        &self.rules
    }

    fn mix(&self, parts: &[u64]) -> u64 {
        let mut b = self.seed.to_le_bytes().to_vec();
        for p in parts {
            b.extend_from_slice(&p.to_le_bytes());
        }
        xxh3_64(&b)
    }

    fn tx(
        db: &dyn Db,
        req: RequestId,
        actor: AccountId,
        server: Option<u32>,
        note: impl Into<String>,
    ) -> Tx {
        Tx {
            req,
            actor,
            server,
            note: note.into(),
            at_ms: db.now_ms(),
            seq: 0,
        }
    }

    fn verify(&self, auth: &ServerAuth, roles: &[ServerRole], msg: &[u8]) -> R<()> {
        if roles.iter().any(|&r| {
            self.verifier
                .verify(auth.server_id, r, msg, &auth.signature)
        }) {
            Ok(())
        } else {
            Err(MetaError::Unauthorized)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn create_item(
        &self,
        db: &mut dyn Db,
        tx: &mut Tx,
        owner: AccountId,
        archetype: ArchetypeId,
        rarity: Rarity,
        perks: Vec<PerkSlotRoll>,
        origin: Option<OriginId>,
        source: ItemSource,
    ) -> ItemId {
        let id = db.next_id();
        let sandbox = db.account(owner).is_some_and(|a| a.sandbox);
        let row = ItemRow {
            owner,
            archetype,
            rarity,
            perks,
            tuning: vec![],
            condition: 1000,
            origin,
            sandbox,
            equipped: None,
            source,
            chip_stats: vec![],
        };
        let v = view(id, &row);
        db.put_item(id, row);
        tx.log(db, owner, AuditKind::ItemCreated, Some(id), None, None, 1);
        db.delta(owner, InventoryDelta::Item(v));
        id
    }

    /// Creates an account with the starter kit and the loaner.
    pub fn create_account(
        &self,
        db: &mut dyn Db,
        display_name: String,
        sandbox: bool,
    ) -> R<AccountId> {
        let rules = self.rules();
        let kit = &rules.file.starter;
        let class = VehicleClass::of(&kit.vehicle_class);
        let frame_arch = self
            .catalog
            .vehicles
            .get(&class)
            .ok_or_else(|| {
                MetaError::Backend(format!("starter class {} missing", kit.vehicle_class))
            })?
            .frame;
        let acc = db.next_id();
        let now = db.now_ms();
        db.put_account(
            acc,
            AccountRow {
                display_name,
                sandbox,
                utilities: kit.utilities.iter().fold(0, |b, u| b | u.bit()),
                created_ms: now,
                last_claim: None,
                selected: None,
                bucket: (self.rules().economy.rate_limit_burst * 1000, now),
                lineage: None,
                chips: vec![],
            },
        );
        let mut tx = Self::tx(db, internal_req(1, acc), acc, None, "sign_in");
        let frame = self.create_item(
            db,
            &mut tx,
            acc,
            frame_arch,
            Rarity::Common,
            vec![],
            None,
            ItemSource::Starter,
        );
        let vid = db.next_id();
        db.put_vehicle(
            vid,
            VehicleRow {
                owner: acc,
                class,
                name: kit.vehicle_name.clone(),
                frame_item: frame,
                state: VehicleState::Ok,
                loaner: false,
                wreck_damage: vec![],
            },
        );
        tx.log(db, acc, AuditKind::Vehicle, None, Some(vid), None, 0);
        // The class's stock parts, with the kit's parts in place of them
        // by anchor (FATE-98: every fitted part is an item row).
        let mut fit: BTreeMap<MountSlot, ArchetypeId> = self
            .catalog
            .vehicles
            .get(&class)
            .map_or(BTreeMap::new(), |c| c.stock.iter().copied().collect());
        for (slot, key) in kit.fitted.iter().chain(&kit.weapons) {
            fit.insert(MountSlot::of(slot), ArchetypeId::of(key));
        }
        let worn: BTreeSet<MountSlot> = kit.fitted.iter().map(|f| MountSlot::of(&f.0)).collect();
        for (slot, archetype) in fit {
            let id = self.create_item(
                db,
                &mut tx,
                acc,
                archetype,
                Rarity::Common,
                vec![],
                None,
                ItemSource::Starter,
            );
            let mut row = db.item(id).expect("just made");
            row.equipped = Some((vid, slot));
            if worn.contains(&slot)
                && let Some(c) = kit.fitted_condition
            {
                row.condition = c.min(1000);
            }
            db.put_item(id, row);
        }
        for key in &kit.items {
            self.create_item(
                db,
                &mut tx,
                acc,
                ArchetypeId::of(key),
                Rarity::Common,
                vec![],
                None,
                ItemSource::Starter,
            );
        }
        for (key, n) in &kit.materials {
            let m = MaterialId::of(key);
            add_mat(
                db,
                &mut tx,
                acc,
                m,
                *n as i64 * self.catalog.unit_g(m) as i64,
            );
        }
        for key in &kit.patterns {
            let a = ArchetypeId::of(key);
            let mut p = db.pattern(acc, a).unwrap_or_default();
            p.unlocked = true;
            db.put_pattern(acc, a, p);
        }
        let loaner = db.next_id();
        db.put_vehicle(
            loaner,
            VehicleRow {
                owner: acc,
                class: VehicleClass::of(&rules.garage.loaner.vehicle),
                name: rules.garage.loaner.name.clone(),
                frame_item: 0,
                state: VehicleState::Ok,
                loaner: true,
                wreck_damage: vec![],
            },
        );
        store(db, tx.req, acc, 0, "sign_in", Outcome::Unit);
        // Born armed: a later sign-in never arms it again.
        if !kit.weapons.is_empty() {
            store(db, Self::arm_req(acc), acc, 0, "arm_starter", Outcome::Unit);
        }
        Ok(acc)
    }

    /// The request id of an account's one-time arming of its starter
    /// vehicle ([`Engine::arm_starter`]).
    pub fn arm_req(acc: AccountId) -> RequestId {
        internal_req(11, acc)
    }

    /// Fits the starter kit's weapons to the account's starter vehicle if it
    /// still has no weapon, once per account: an account made before the
    /// starter came armed gets them on its next sign-in. Accounts made since
    /// were armed at birth. Slots already taken are skipped. Returns whether
    /// it fitted any.
    pub fn arm_starter(&self, db: &mut dyn Db, acc: AccountId) -> R<bool> {
        let req = Self::arm_req(acc);
        let rules = self.rules();
        let kit = &rules.file.starter;
        if kit.weapons.is_empty() || db.request(req).is_some() || db.account(acc).is_none() {
            return Ok(false);
        }
        let class = VehicleClass::of(&kit.vehicle_class);
        let starter = db.vehicles_of(acc).into_iter().find(|(_, v)| {
            !v.loaner
                && v.class == class
                && db
                    .item(v.frame_item)
                    .is_some_and(|f| f.source == ItemSource::Starter)
        });
        let mut tx = Self::tx(db, req, acc, None, "arm_starter");
        let mut armed = false;
        if let Some((vid, _)) = starter {
            let on = db.items_on(vid);
            // The data's weapons are `weapon.` parts; the mounts they sit
            // on (the pickup's stock bed mount) share their slot kind.
            let is_weapon = |a: &ArchetypeId| {
                self.catalog
                    .archetypes
                    .get(a)
                    .is_some_and(|d| d.kind == ItemKind::Weapon || d.key.starts_with("weapon."))
            };
            if !on.iter().any(|(_, r)| is_weapon(&r.archetype)) {
                for (slot, key) in &kit.weapons {
                    let slot = MountSlot::of(slot);
                    if on
                        .iter()
                        .any(|(_, r)| r.equipped.is_some_and(|e| e.1 == slot))
                    {
                        continue;
                    }
                    let id = self.create_item(
                        db,
                        &mut tx,
                        acc,
                        ArchetypeId::of(key),
                        Rarity::Common,
                        vec![],
                        None,
                        ItemSource::Starter,
                    );
                    let mut row = db.item(id).expect("just made");
                    row.equipped = Some((vid, slot));
                    db.put_item(id, row);
                    armed = true;
                }
            }
        }
        store(db, req, acc, 0, "arm_starter", Outcome::Unit);
        Ok(armed)
    }

    /// The account view.
    pub fn account(&self, db: &dyn Db, acc: AccountId) -> R<AccountView> {
        let a = db.account(acc).ok_or(MetaError::NotFound)?;
        Ok(AccountView {
            id: acc,
            display_name: a.display_name,
            sandbox: a.sandbox,
            utilities: a.utilities,
            selected: a.selected,
            lineage: a.lineage,
            chips: a.chips,
            last_claim_tick: a.last_claim.map(|c| c.0),
        })
    }

    /// Items, stacks and patterns.
    pub fn inventory(&self, db: &dyn Db, acc: AccountId) -> Inventory {
        Inventory {
            items: db
                .items_of(acc)
                .iter()
                .map(|(id, r)| view(*id, r))
                .collect(),
            materials: db.materials_of(acc),
            patterns: db
                .patterns_of(acc)
                .iter()
                .map(|(a, p)| pattern_view(*a, Some(p)))
                .collect(),
        }
    }

    /// The request id of an account's one-time save import: one per
    /// account, so the import runs at most once.
    pub fn import_req(acc: AccountId) -> RequestId {
        internal_req(7, acc)
    }

    /// Imports a pre-store solo save's garage and inventory, once
    /// (FATE-136). Only the solo store calls this; it is not a wire call.
    ///
    /// The save takes the starter kit's place: the account's items (except
    /// the loaner's) are destroyed and its materials emptied, then the
    /// save's vehicles, fitted parts, items and materials are created. Every
    /// row is audited under [`Engine::import_req`] with the note `import`,
    /// so the dupe scan counts them as creations. The starter vehicle's row
    /// is reused for the save's vehicle of the same class (the Mission 1
    /// pickup a pre-store build granted), else its first vehicle (rows are
    /// never deleted). A save with no garage keeps the starter vehicle and
    /// its parts; a starter row no save vehicle took is left broken down. Unknown classes,
    /// archetypes, slots and materials are dropped and listed. A second call
    /// changes nothing and returns `imported: false`.
    pub fn import_solo(
        &self,
        db: &mut dyn Db,
        acc: AccountId,
        imp: &SoloImport,
    ) -> R<ImportReceipt> {
        let req = Self::import_req(acc);
        if let Some(r) = db.request(req) {
            return if r.owner == acc && r.method == "import_solo" {
                Ok(ImportReceipt::default())
            } else {
                Err(MetaError::Conflict)
            };
        }
        let mut account = db.account(acc).ok_or(MetaError::NotFound)?;
        let mut tx = Self::tx(db, req, acc, None, "import");
        let mut dropped = vec![];
        let mine = db.vehicles_of(acc);
        // A save with no garage (from before FATE-98, mid Mission 1) keeps
        // the starter vehicle and its parts: it is the pickup the player
        // drives. Otherwise only the loaner's parts stay.
        let keep: BTreeSet<VehicleId> = mine
            .iter()
            .filter(|(_, v)| v.loaner || imp.vehicles.is_empty())
            .map(|x| x.0)
            .collect();
        for (id, row) in db.items_of(acc) {
            let on_kept = row.equipped.is_some_and(|(v, _)| keep.contains(&v));
            let kept_frame = mine
                .iter()
                .any(|(v, r)| keep.contains(v) && r.frame_item == id);
            if !on_kept && !kept_frame {
                destroy_item(db, &mut tx, id);
            }
        }
        for m in db.materials_of(acc) {
            add_mat(db, &mut tx, acc, m.material, -(m.amount as i64));
        }
        // The starter rows, reused for the save's vehicles of the same class
        // first: a Mission 1 pickup granted before the store takes over the
        // starter pickup's row (FATE-136), so no second pickup appears.
        let mut reuse: Vec<(VehicleId, VehicleClass)> = mine
            .iter()
            .filter(|(id, _)| !keep.contains(id))
            .map(|(id, v)| (*id, v.class))
            .collect();
        // Two passes: same class first, then any row left.
        let mut rows: Vec<Option<VehicleId>> = vec![None; imp.vehicles.len()];
        for (k, v) in imp.vehicles.iter().enumerate() {
            if let Some(j) = reuse.iter().position(|r| r.1 == v.class) {
                rows[k] = Some(reuse.remove(j).0);
            }
        }
        for row in rows.iter_mut().filter(|r| r.is_none()) {
            if !reuse.is_empty() {
                *row = Some(reuse.remove(0).0);
            }
        }
        let fits = |slots: &[(MountSlot, SlotKind)], slot: MountSlot, a: ArchetypeId| {
            let kind = slots.iter().find(|s| s.0 == slot).map(|s| s.1);
            kind.is_some()
                && self
                    .catalog
                    .archetypes
                    .get(&a)
                    .is_some_and(|d| d.slot == kind)
        };
        let mut vehicles = vec![];
        for (k, v) in imp.vehicles.iter().enumerate() {
            let Some(class) = self.catalog.vehicles.get(&v.class) else {
                // Its row, if it had one, stays for the record.
                if let Some(r) = rows[k] {
                    reuse.push((r, v.class));
                }
                dropped.push(format!("vehicle {:?}: unknown class", v.name));
                vehicles.push(None);
                continue;
            };
            let frame = self.create_item(
                db,
                &mut tx,
                acc,
                class.frame,
                Rarity::Common,
                vec![],
                None,
                ItemSource::Import,
            );
            let vid = rows[k].unwrap_or_else(|| db.next_id());
            let mut on: BTreeMap<MountSlot, ItemId> = BTreeMap::new();
            for (slot, it) in &v.fitted {
                if on.contains_key(slot) || !fits(&class.slots, *slot, it.archetype) {
                    dropped.push(format!(
                        "vehicle {:?}: archetype {} at slot {}",
                        v.name, it.archetype.0, slot.0
                    ));
                    continue;
                }
                let id = self.import_item(db, &mut tx, acc, it);
                let mut row = db.item(id).expect("just made");
                row.equipped = Some((vid, *slot));
                db.put_item(id, row);
                on.insert(*slot, id);
            }
            let wreck_damage = v
                .wreck_damage
                .iter()
                .filter_map(|(slot, d)| on.get(slot).map(|id| (*id, (*d).min(1000))))
                .collect();
            db.put_vehicle(
                vid,
                VehicleRow {
                    owner: acc,
                    class: v.class,
                    name: v.name.clone(),
                    frame_item: frame,
                    state: v.state,
                    loaner: false,
                    wreck_damage,
                },
            );
            tx.log(db, acc, AuditKind::Vehicle, None, Some(vid), None, 0);
            vehicles.push(Some(vid));
        }
        // Starter rows the save had no vehicle for: empty and broken down.
        for (vid, _) in reuse {
            if let Some(mut row) = db.vehicle(vid) {
                row.state = VehicleState::BrokenDown;
                row.frame_item = 0;
                row.wreck_damage.clear();
                db.put_vehicle(vid, row);
                tx.log(db, acc, AuditKind::Vehicle, None, Some(vid), None, 0);
            }
        }
        for it in &imp.items {
            if self.catalog.archetypes.contains_key(&it.archetype) {
                self.import_item(db, &mut tx, acc, it);
            } else {
                dropped.push(format!("item: unknown archetype {}", it.archetype.0));
            }
        }
        for &(m, g) in &imp.materials {
            if self.catalog.materials.contains_key(&m) {
                add_mat(db, &mut tx, acc, m, g.min(i64::MAX as u64) as i64);
            } else {
                dropped.push(format!("material {}: unknown", m.0));
            }
        }
        account.chips.retain(|(_, id)| db.item(*id).is_some());
        if account
            .selected
            .is_some_and(|v| !vehicles.contains(&Some(v)))
        {
            account.selected = None;
        }
        db.put_account(acc, account);
        store(db, req, acc, 0, "import_solo", Outcome::Unit);
        Ok(ImportReceipt {
            imported: true,
            vehicles,
            dropped,
        })
    }

    fn import_item(&self, db: &mut dyn Db, tx: &mut Tx, acc: AccountId, it: &ImportItem) -> ItemId {
        let id = self.create_item(
            db,
            tx,
            acc,
            it.archetype,
            it.rarity,
            it.perks.clone(),
            None,
            ItemSource::Import,
        );
        if it.condition < 1000 {
            let mut row = db.item(id).expect("just made");
            row.condition = it.condition;
            db.put_item(id, row);
        }
        id
    }

    /// The garage, with the loaner when nothing else is drivable.
    pub fn garage(&self, db: &dyn Db, acc: AccountId) -> Vec<VehicleView> {
        let mine = db.vehicles_of(acc);
        let drivable = mine
            .iter()
            .any(|(_, v)| !v.loaner && v.state == VehicleState::Ok);
        mine.into_iter()
            .filter(|(_, v)| !v.loaner || !drivable)
            .map(|(id, v)| vehicle_view(db, id, v))
            .collect()
    }

    /// `MetaStore::equip`.
    pub fn equip(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        vehicle: VehicleId,
        slot: MountSlot,
        item: ItemId,
    ) -> R<()> {
        let h = args_hash("equip", &(vehicle, slot, item));
        replay!(db, req, acc, h, "equip");
        self.throttle(db, acc)?;
        let v = owned_vehicle(db, acc, vehicle)?;
        if run_locked(db, acc, vehicle) {
            return Err(MetaError::Locked);
        }
        if v.loaner {
            return Err(MetaError::Locked);
        }
        if v.state != VehicleState::Ok {
            return Err(MetaError::Conflict);
        }
        let class = self
            .catalog
            .vehicles
            .get(&v.class)
            .ok_or(MetaError::NotFound)?;
        let kind = class
            .slots
            .iter()
            .find(|s| s.0 == slot)
            .ok_or(MetaError::NotFound)?
            .1;
        let sandbox = db.account(acc).is_some_and(|a| a.sandbox);
        let it = owned_item(db, acc, item)?;
        let def = self
            .catalog
            .archetypes
            .get(&it.archetype)
            .ok_or(MetaError::NotFound)?;
        if def.slot != Some(kind) {
            return Err(MetaError::Conflict);
        }
        if it.sandbox != sandbox {
            return Err(MetaError::Unauthorized);
        }
        if it.equipped == Some((vehicle, slot)) {
            store(db, req, acc, h, "equip", Outcome::Unit);
            return Ok(());
        }
        if it.equipped.is_some() {
            return Err(MetaError::Conflict);
        }
        let on = db.items_on(vehicle);
        if it.rarity == Rarity::Exotic {
            let limit = match def.kind {
                ItemKind::Weapon => self.rules().garage.max_exotic_weapons,
                _ => self.rules().garage.max_exotic_parts,
            } as usize;
            let n = on
                .iter()
                .filter(|(_, other)| {
                    other.equipped.map(|e| e.1) != Some(slot)
                        && other.rarity == Rarity::Exotic
                        && self
                            .catalog
                            .archetypes
                            .get(&other.archetype)
                            .map(|d| d.kind)
                            == Some(def.kind)
                })
                .count();
            if n >= limit {
                return Err(MetaError::CapExceeded);
            }
        }
        let mut tx = Self::tx(db, req, acc, None, "equip");
        if let Some((old, mut row)) = on
            .into_iter()
            .find(|(_, r)| r.equipped.map(|e| e.1) == Some(slot))
        {
            row.equipped = None;
            put_item_logged(db, &mut tx, old, row);
        }
        let mut it = it;
        it.equipped = Some((vehicle, slot));
        put_item_logged(db, &mut tx, item, it);
        store(db, req, acc, h, "equip", Outcome::Unit);
        Ok(())
    }

    /// `MetaStore::unequip`.
    pub fn unequip(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        vehicle: VehicleId,
        slot: MountSlot,
    ) -> R<Option<ItemId>> {
        let h = args_hash("unequip", &(vehicle, slot));
        replay!(db, req, acc, h, "unequip", Unequipped);
        self.throttle(db, acc)?;
        if run_locked(db, acc, vehicle) {
            return Err(MetaError::Locked);
        }
        let v = owned_vehicle(db, acc, vehicle)?;
        if v.state != VehicleState::Ok {
            return Err(MetaError::Conflict);
        }
        // Needed part kinds (data/garage.ron) can be swapped, not taken off.
        let kind = self
            .catalog
            .vehicles
            .get(&v.class)
            .and_then(|c| c.slots.iter().find(|s| s.0 == slot))
            .map(|s| s.1);
        if kind.is_some_and(|k| self.rules().garage.needed(k)) {
            return Err(MetaError::Locked);
        }
        let mut tx = Self::tx(db, req, acc, None, "unequip");
        let old = db
            .items_on(vehicle)
            .into_iter()
            .find(|(_, r)| r.equipped.map(|e| e.1) == Some(slot));
        let id = old.as_ref().map(|x| x.0);
        if let Some((old, mut row)) = old {
            row.equipped = None;
            put_item_logged(db, &mut tx, old, row);
        }
        store(db, req, acc, h, "unequip", Outcome::Unequipped(id));
        Ok(id)
    }

    /// `MetaStore::select_perk`.
    pub fn select_perk(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        item: ItemId,
        column: u8,
        option: u8,
    ) -> R<()> {
        let h = args_hash("select_perk", &(item, column, option));
        replay!(db, req, acc, h, "select_perk");
        self.throttle(db, acc)?;
        let mut it = owned_item(db, acc, item)?;
        let col = it
            .perks
            .iter()
            .position(|p| p.column == column)
            .ok_or(MetaError::NotFound)?;
        if option as usize >= it.perks[col].options.len() {
            return Err(MetaError::NotFound);
        }
        let mut tx = Self::tx(db, req, acc, None, "select_perk");
        it.perks[col].selected = option;
        put_item_logged(db, &mut tx, item, it);
        store(db, req, acc, h, "select_perk", Outcome::Unit);
        Ok(())
    }

    fn check_drops(&self, drops: &[Drop]) -> R<()> {
        for d in drops {
            let known = match d {
                Drop::Material { id, .. } => self.catalog.materials.contains_key(id),
                Drop::Item { archetype, .. } => self.catalog.archetypes.contains_key(archetype),
            };
            if !known {
                return Err(MetaError::NotFound);
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_drops(
        &self,
        db: &mut dyn Db,
        tx: &mut Tx,
        acc: AccountId,
        drops: Vec<Drop>,
        grams: Vec<(MaterialId, u64)>,
        solo_cap: Option<Rarity>,
        receipt: &mut GrantReceipt,
    ) {
        let mut mats: BTreeMap<MaterialId, u64> = BTreeMap::new();
        for d in drops {
            match d {
                Drop::Item {
                    archetype,
                    rarity,
                    mut perks,
                    origin,
                    chip_stats,
                } => {
                    let rarity = solo_cap.map_or(rarity, |cap| rarity.min(cap));
                    if solo_cap.is_some() {
                        perks.truncate(self.rules().perk_columns[&rarity] as usize);
                    }
                    let id = self.create_item(
                        db,
                        tx,
                        acc,
                        archetype,
                        rarity,
                        perks,
                        origin,
                        ItemSource::Drop,
                    );
                    if !chip_stats.is_empty() {
                        let mut row = db.item(id).expect("just made");
                        row.chip_stats = chip_stats;
                        db.delta(acc, InventoryDelta::Item(view(id, &row)));
                        db.put_item(id, row);
                    }
                    receipt
                        .items
                        .push(view(id, &db.item(id).expect("just made")));
                }
                // Loot counts units; the store holds grams.
                Drop::Material { id, amount } => {
                    *mats.entry(id).or_default() += amount as u64 * self.catalog.unit_g(id) as u64
                }
            }
        }
        for (m, g) in grams {
            *mats.entry(m).or_default() += g;
        }
        for (m, amount) in mats {
            let mut grant = amount;
            if solo_cap.is_some() {
                // The caps count units per tier; the day's total is kept in
                // thousandths of a unit, so mixed unit sizes add up exactly.
                let tier = self.catalog.tier(m).unwrap_or(Rarity::Common);
                let unit = self.catalog.unit_g(m) as u64;
                let cap = self.rules().daily_caps.get(&tier).copied().unwrap_or(0) * 1000;
                let day = utc_day(tx.at_ms);
                let used = db.daily(acc, day, tier);
                let left_g = cap.saturating_sub(used) * unit / 1000;
                grant = amount.min(left_g);
                db.set_daily(acc, day, tier, used + grant * 1000 / unit);
                if grant < amount {
                    receipt.refused.push((m, (amount - grant) as u32));
                }
            }
            if grant > 0 {
                add_mat(db, tx, acc, m, grant as i64);
                receipt.materials.push((m, grant as u32));
            }
        }
    }

    /// [`crate::rules::claim_rate`] for this engine's rules and catalog.
    pub fn claim_rate(&self, source: LootSourceId) -> (u32, f32) {
        crate::rules::claim_rate(self.rules(), &self.catalog, source)
    }

    fn check_claim(&self, db: &dyn Db, acc: AccountId, c: &SoloRewardClaim, now: u64) -> R<()> {
        let rules = self.rules();
        if c.end_tick <= c.start_tick {
            return Err(MetaError::Implausible);
        }
        let row = db.account(acc).ok_or(MetaError::NotFound)?;
        let since = match row.last_claim {
            Some((end, at)) => {
                if c.start_tick < end {
                    return Err(MetaError::Implausible);
                }
                at
            }
            None => row.created_ms,
        };
        let t = (c.end_tick - c.start_tick) as f64 / TICK_HZ as f64;
        let wall = now.saturating_sub(since) as f64 / 1000.0;
        if wall < rules.economy.min_wall_clock_ratio as f64 * t {
            return Err(MetaError::Implausible);
        }
        let margin = rules.economy.plausibility_margin as f64;
        let mut per: BTreeMap<MaterialId, u64> = BTreeMap::new();
        for &(m, n) in &c.materials {
            if !self.catalog.materials.contains_key(&m) {
                return Err(MetaError::NotFound);
            }
            *per.entry(m).or_default() += n as u64;
        }
        for (m, n) in per {
            let y = rules
                .yields
                .get(&(c.vehicle_class, m))
                .copied()
                .unwrap_or(0.0) as f64;
            // The yield table is in units per minute; claims are grams.
            let units = n as f64 / self.catalog.unit_g(m) as f64;
            if units > t / 60.0 * y * margin {
                return Err(MetaError::Implausible);
            }
        }
        // Each kind of source on its own rate (enemy kills, salvage, the
        // rest).
        let mut per_rate: BTreeMap<u32, (f32, u64)> = BTreeMap::new();
        for i in &c.items {
            let (k, rate) = self.claim_rate(i.source);
            per_rate.entry(k).or_insert((rate, 0)).1 += i.count as u64;
        }
        for (rate, n) in per_rate.values() {
            if *n as f64 > t / 60.0 * *rate as f64 * margin {
                return Err(MetaError::Implausible);
            }
        }
        Ok(())
    }

    /// `MetaStore::claim_solo_rewards`.
    pub fn claim_solo_rewards(
        &self,
        db: &mut dyn Db,
        acc: AccountId,
        claim: SoloRewardClaim,
    ) -> R<GrantReceipt> {
        let h = args_hash("claim_solo_rewards", &&claim);
        replay!(db, claim.request_id, acc, h, "claim_solo_rewards", Grant);
        self.throttle(db, acc)?;
        let now = db.now_ms();
        self.check_claim(db, acc, &claim, now)?;
        let cap = self.rules().economy.solo_max_rarity;
        let mut drops = vec![];
        let mut k = 0u64;
        for c in &claim.items {
            for _ in 0..c.count {
                let seed = self.mix(&[
                    3,
                    claim.request_id as u64,
                    (claim.request_id >> 64) as u64,
                    acc,
                    k,
                ]);
                k += 1;
                drops.extend(self.roller.roll(&RollRequest {
                    source: c.source,
                    account: acc,
                    seed,
                    contribution: 0,
                    max_rarity: cap,
                    pity_runs: 0,
                    origin: None,
                }));
            }
        }
        self.check_drops(&drops)?;
        // Claimed materials are grams, as the client inventory holds them.
        let grams: Vec<(MaterialId, u64)> = claim
            .materials
            .iter()
            .map(|&(m, g)| (m, g as u64))
            .collect();
        let mut tx = Self::tx(db, claim.request_id, acc, None, "claim_solo_rewards");
        let mut receipt = GrantReceipt {
            account: acc,
            ..GrantReceipt::default()
        };
        self.apply_drops(db, &mut tx, acc, drops, grams, Some(cap), &mut receipt);
        let mut row = db.account(acc).expect("checked");
        row.last_claim = Some((claim.end_tick, now));
        db.put_account(acc, row);
        store(
            db,
            claim.request_id,
            acc,
            h,
            "claim_solo_rewards",
            Outcome::Grant(receipt.clone()),
        );
        Ok(receipt)
    }

    /// `MetaStore::report_match_result` (trusted, FATE-61): in one call,
    /// checks the report, rolls each player's loot, applies wrecks and part
    /// damage, moves mmr, stores the `match_result` rows, releases the run
    /// locks and writes the audit rows. The match id is the idempotency key:
    /// the same report again returns the first receipts, another report with
    /// that id is `Conflict`.
    pub fn report_match_result(
        &self,
        db: &mut dyn Db,
        auth: &ServerAuth,
        report: MatchResultReport,
    ) -> R<Vec<GrantReceipt>> {
        self.verify(
            auth,
            &[ServerRole::Activity],
            &signing::report_match_result(&report),
        )?;
        let req = internal_req(4, report.match_id);
        let h = args_hash("report_match_result", &&report);
        replay!(db, req, 0, h, "report_match_result", Grants);
        // The match: running, on this server, for this activity, with these
        // players. A report for a match nobody opened is `NotFound`.
        let mut m = db.match_row(report.match_id).ok_or(MetaError::NotFound)?;
        if m.server_id != Some(auth.server_id) {
            return Err(MetaError::Unauthorized);
        }
        if m.state != MatchState::Running {
            return Err(MetaError::Conflict);
        }
        let rules = &self.rules().economy.matches;
        // The cheat checks: what a server cannot claim even when signed.
        let mut seen = BTreeSet::new();
        if report.activity != m.activity
            || report.players.is_empty()
            || report.duration_s > rules.max_duration_s
            || report.players.iter().any(|p| {
                p.contribution > rules.max_contribution
                    || !seen.insert(p.account)
                    || !m.players.contains(&p.account)
            })
        {
            return Err(MetaError::Implausible);
        }
        for p in &report.players {
            if db.account(p.account).ok_or(MetaError::NotFound)?.sandbox {
                return Err(MetaError::Unauthorized);
            }
            if let Some(v) = p.vehicle {
                let row = db.vehicle(v).ok_or(MetaError::NotFound)?;
                if row.owner != p.account {
                    return Err(MetaError::Implausible);
                }
            }
        }
        let persist_wrecks = rules
            .persist_wrecks
            .iter()
            .any(|a| ActivityId::of(a) == report.activity);
        let before: Vec<i32> = report
            .players
            .iter()
            .map(|p| {
                db.mmr(p.account, report.activity)
                    .unwrap_or(self.rules().file.mmr_start)
            })
            .collect();
        let after = crate::mmr::update(
            &before
                .iter()
                .zip(&report.players)
                .map(|(&r, p)| (r, p.placement))
                .collect::<Vec<_>>(),
            rules.mmr_k,
        );
        let mut rolls = vec![];
        for p in &report.players {
            let drops = self.roller.roll(&RollRequest {
                source: report.source,
                account: p.account,
                seed: self.mix(&[4, report.match_id, p.account]),
                contribution: p.contribution,
                max_rarity: Rarity::Exotic,
                pity_runs: db.pity(p.account, report.activity),
                origin: report.origin,
            });
            self.check_drops(&drops)
                .map_err(|_| MetaError::Backend("roller produced unknown content".into()))?;
            rolls.push(drops);
        }
        let mut tx = Self::tx(db, req, 0, Some(auth.server_id), "report_match_result");
        let mut receipts = vec![];
        for (i, (p, drops)) in report.players.iter().zip(rolls).enumerate() {
            let acc = p.account;
            let legendary = drops
                .iter()
                .any(|d| matches!(d, Drop::Item { rarity, .. } if *rarity >= Rarity::Legendary));
            let mut r = GrantReceipt {
                account: acc,
                ..GrantReceipt::default()
            };
            self.apply_drops(db, &mut tx, acc, drops, vec![], None, &mut r);
            let pity = db.pity(acc, report.activity);
            db.set_pity(
                acc,
                report.activity,
                if legendary { 0 } else { pity.saturating_add(1) },
            );
            if let Some(v) = p.vehicle {
                self.match_damage(db, &mut tx, v, p, persist_wrecks);
            }
            // The run lock (enqueue, select_vehicle) ends with the match.
            if let Some(mut a) = db.account(acc)
                && a.selected.is_some()
                && a.selected == p.vehicle
            {
                a.selected = None;
                db.put_account(acc, a);
            }
            db.set_mmr(acc, report.activity, after[i]);
            tx.log(
                db,
                acc,
                AuditKind::Match,
                None,
                p.vehicle,
                None,
                i64::from(after[i] - before[i]),
            );
            db.put_match_result(MatchResultRow {
                match_id: report.match_id,
                activity: report.activity,
                duration_s: report.duration_s,
                line: p.clone(),
                mmr_before: before[i],
                mmr_after: after[i],
                receipt: r.clone(),
            });
            receipts.push(r);
        }
        m.state = MatchState::Reported;
        db.put_match(report.match_id, m);
        store(
            db,
            req,
            0,
            h,
            "report_match_result",
            Outcome::Grants(receipts.clone()),
        );
        Ok(receipts)
    }

    /// A reported vehicle's damage: each fitted part's condition drops by
    /// its damage (never rises, never below 0). A wreck in an activity
    /// whose wrecks persist also marks the vehicle wrecked for good, with
    /// that damage (as `record_wreck` does).
    fn match_damage(
        &self,
        db: &mut dyn Db,
        tx: &mut Tx,
        vehicle: VehicleId,
        p: &PlayerResult,
        persist_wrecks: bool,
    ) {
        // A loaner costs nothing, in every activity: it is not the player's own
        // vehicle, and refusing the report would lose everyone's results.
        let Some(mut v) = db.vehicle(vehicle).filter(|v| !v.loaner) else {
            return;
        };
        let on: BTreeSet<ItemId> = fitted(db, vehicle).into_iter().map(|x| x.1).collect();
        let mut dmg: BTreeMap<ItemId, u16> = BTreeMap::new();
        for &(item, d) in &p.part_damage {
            if on.contains(&item) {
                let e = dmg.entry(item).or_default();
                *e = (*e).max(d.min(1000));
            }
        }
        if p.wrecked && persist_wrecks && v.state == VehicleState::Ok {
            v.wreck_damage = dmg.into_iter().collect();
            v.state = VehicleState::Wrecked;
            db.put_vehicle(vehicle, v);
            tx.log(
                db,
                p.account,
                AuditKind::Vehicle,
                None,
                Some(vehicle),
                None,
                0,
            );
            return;
        }
        for (item, d) in dmg {
            if let Some(mut row) = db.item(item)
                && d > 0
                && row.condition > 0
            {
                row.condition = row.condition.saturating_sub(d);
                put_item_logged(db, tx, item, row);
            }
        }
    }

    /// Test fixture (dev builds and the memory store's tests only, never a
    /// client or server call): a running match on `server_id`, as FATE-60's
    /// claim and register leave it, without the queue.
    pub fn dev_open_match(
        &self,
        db: &mut dyn Db,
        match_id: u64,
        activity: ActivityId,
        server_id: u32,
        players: Vec<AccountId>,
    ) {
        db.put_match(
            match_id,
            MatchRow {
                activity,
                state: MatchState::Running,
                orchestrator: 0,
                addr: String::new(),
                claimed_ms: db.now_ms(),
                players,
                server_id: Some(server_id),
            },
        );
    }

    /// `MetaStore::match_result`: the caller's line of a reported match.
    pub fn match_result(&self, db: &dyn Db, acc: AccountId, match_id: u64) -> R<MatchResultRow> {
        db.match_result(match_id, acc).ok_or(MetaError::NotFound)
    }

    /// `MetaStore::set_display_name` (FATE-99).
    pub fn set_display_name(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        name: String,
    ) -> R<()> {
        let h = args_hash("set_display_name", &name);
        replay!(db, req, acc, h, "set_display_name");
        self.throttle(db, acc)?;
        if !self.rules().file.accounts.check_name(&name) {
            return Err(MetaError::Implausible);
        }
        let mut a = db.account(acc).ok_or(MetaError::NotFound)?;
        a.display_name = name;
        db.put_account(acc, a);
        store(db, req, acc, h, "set_display_name", Outcome::Unit);
        Ok(())
    }

    /// `MetaStore::begin_link` (FATE-99): `secret` links the caller's account
    /// to an identity provider's account until `link_secret_s` from now.
    /// The client makes the secret (16 random bytes from the OS or browser);
    /// the store only keeps it, in a table nobody else can read. Returns
    /// when it stops working.
    pub fn begin_link(&self, db: &mut dyn Db, acc: AccountId, secret: [u8; 16]) -> R<u64> {
        self.throttle(db, acc)?;
        if secret == [0; 16] || db.link_secret(&secret).is_some() {
            return Err(MetaError::Implausible);
        }
        let until = db.now_ms() + self.rules().file.accounts.link_secret_s * 1000;
        db.set_link_secret(secret, Some((acc, until)));
        Ok(until)
    }

    /// A device joining an account (FATE-99): the backend attaches the
    /// calling identity, which has no account of its own, to the account
    /// `secret` names. Only a signed-in session can make a secret
    /// (`begin_link`), so this hands a new device the account it signed in to
    /// with the identity provider, under a long-lived token of its own.
    pub fn attach_identity(&self, db: &mut dyn Db, secret: [u8; 16]) -> R<AccountId> {
        let (acc, until) = db.link_secret(&secret).ok_or(MetaError::NotFound)?;
        if db.now_ms() > until {
            return Err(MetaError::NotFound);
        }
        db.set_link_secret(secret, None);
        Ok(acc)
    }

    /// The account an identity provider's (issuer, subject) is linked to.
    pub fn oidc_account(&self, db: &dyn Db, issuer: &str, subject: &str) -> Option<AccountId> {
        db.account_link(issuer, subject)
    }

    /// The second half of a link (FATE-99): the identity provider's
    /// (issuer, subject), proven by the backend, joins the account
    /// `secret` names. Linking the same pair to the same account again
    /// changes nothing. A pair already linked elsewhere is `Conflict`, and an
    /// unknown or expired secret is `NotFound`. The secret works once.
    pub fn finish_link(
        &self,
        db: &mut dyn Db,
        secret: [u8; 16],
        issuer: &str,
        subject: &str,
    ) -> R<AccountId> {
        let (acc, until) = db.link_secret(&secret).ok_or(MetaError::NotFound)?;
        if db.now_ms() > until {
            return Err(MetaError::NotFound);
        }
        match db.account_link(issuer, subject) {
            Some(a) if a == acc => {}
            Some(_) => return Err(MetaError::Conflict),
            None => db.put_account_link(issuer, subject, acc),
        }
        db.set_link_secret(secret, None);
        Ok(acc)
    }

    /// `MetaStore::craft`.
    pub fn craft(&self, db: &mut dyn Db, acc: AccountId, req: CraftRequest) -> R<Vec<ItemId>> {
        let h = args_hash("craft", &&req);
        replay!(db, req.request_id, acc, h, "craft", Items);
        self.throttle(db, acc)?;
        let rules = self.rules();
        let def = self
            .catalog
            .archetypes
            .get(&req.archetype)
            .ok_or(MetaError::NotFound)?;
        let gate = rules.craft_gate.get(&req.rarity).ok_or(MetaError::Locked)?;
        let account = db.account(acc).ok_or(MetaError::NotFound)?;
        if account.utilities & gate.bit() == 0 {
            return Err(MetaError::Locked);
        }
        if def.base_cost.is_empty() {
            // No recipe makes it.
            return Err(MetaError::Locked);
        }
        let pattern = db.pattern(acc, req.archetype).filter(|p| p.unlocked);
        let needs_pattern = req.rarity != Rarity::Common || def.common_needs_pattern;
        if needs_pattern && pattern.is_none() {
            return Err(MetaError::Locked);
        }
        let unlocked = pattern.map_or(vec![], |p| p.perks);
        let cols = rules.perk_columns[&req.rarity];
        let mut chosen: BTreeMap<u8, PerkId> = BTreeMap::new();
        for &(col, p) in &req.perk_choices {
            if col >= cols || chosen.insert(col, p).is_some() {
                return Err(MetaError::NotFound);
            }
        }
        if chosen.len() != cols as usize {
            return Err(MetaError::NotFound);
        }
        if chosen.values().any(|p| !unlocked.contains(p)) {
            return Err(MetaError::Locked);
        }
        let cost = rules.craft_cost(&self.catalog, def, req.rarity);
        if !has(db, acc, &cost) {
            return Err(MetaError::InsufficientMaterials);
        }
        let mut tx = Self::tx(db, req.request_id, acc, None, "craft");
        for &(m, n) in &cost {
            add_mat(db, &mut tx, acc, m, -(n as i64));
        }
        let perks: Vec<PerkSlotRoll> = chosen
            .into_iter()
            .map(|(column, p)| PerkSlotRoll {
                column,
                options: [p].into_iter().collect(),
                selected: 0,
            })
            .collect();
        // One craft makes the recipe's count (a set of four tyres).
        let ids: Vec<ItemId> = (0..def.craft_count.max(1))
            .map(|_| {
                self.create_item(
                    db,
                    &mut tx,
                    acc,
                    req.archetype,
                    req.rarity,
                    perks.clone(),
                    None,
                    ItemSource::Craft,
                )
            })
            .collect();
        store(
            db,
            req.request_id,
            acc,
            h,
            "craft",
            Outcome::Items(ids.clone()),
        );
        Ok(ids)
    }

    /// `MetaStore::dismantle`.
    pub fn dismantle(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        item: ItemId,
    ) -> R<DismantleReceipt> {
        let h = args_hash("dismantle", &item);
        replay!(db, req, acc, h, "dismantle", Dismantle);
        self.throttle(db, acc)?;
        let it = owned_item(db, acc, item)?;
        let in_use = db
            .vehicles_of(acc)
            .iter()
            .any(|(_, v)| v.frame_item == item && v.state != VehicleState::BrokenDown);
        let slotted = db
            .account(acc)
            .is_some_and(|a| a.chips.iter().any(|c| c.1 == item));
        if it.equipped.is_some() || in_use || slotted {
            return Err(MetaError::Locked);
        }
        let rules = self.rules();
        let def = self
            .catalog
            .archetypes
            .get(&it.archetype)
            .ok_or(MetaError::NotFound)?;
        // One item's share of the craft cost.
        let scale = rules.file.dismantle_return as f64 * it.condition as f64
            / 1000.0
            / def.craft_count.max(1) as f64;
        let back: Vec<_> = rules
            .craft_cost(&self.catalog, def, it.rarity)
            .into_iter()
            .map(|(m, n)| (m, (n as f64 * scale).floor() as u32))
            .filter(|&(_, n)| n > 0)
            .collect();
        let mut tx = Self::tx(db, req, acc, None, "dismantle");
        for &(m, n) in &back {
            add_mat(db, &mut tx, acc, m, n as i64);
        }
        destroy_item(db, &mut tx, item);
        let mut p = db.pattern(acc, it.archetype).unwrap_or_default();
        p.dismantle_count += 1;
        let perks: BTreeSet<PerkId> = p
            .perks
            .iter()
            .copied()
            .chain(it.perks.iter().flat_map(|c| c.options.iter().copied()))
            .collect();
        p.perks = perks.into_iter().collect();
        p.unlocked |= p.dismantle_count >= rules.file.pattern_dismantles;
        let pattern = pattern_view(it.archetype, Some(&p));
        db.put_pattern(acc, it.archetype, p);
        db.delta(acc, InventoryDelta::Pattern(pattern.clone()));
        let r = DismantleReceipt {
            materials: back,
            pattern,
        };
        store(db, req, acc, h, "dismantle", Outcome::Dismantle(r.clone()));
        Ok(r)
    }

    /// `MetaStore::salvage_item` (FATE-136): a part that broke off one of
    /// the account's vehicles. The item must be the account's and fitted
    /// to one of its vehicles (the loaner's parts give nothing). It is
    /// destroyed, and `salvage_fraction` of one item's bill comes back: its
    /// recipe's share (`base_cost / craft_count`, at its rarity), else its
    /// `repair_bill`. A part with neither is `Locked`. The debris rate
    /// classes bound it: at most `debris_claims_per_min` salvages and
    /// `debris_grams_per_min` grams of each material in any minute (times
    /// the plausibility margin), counted from the audit rows, so they hold
    /// across restarts.
    pub fn salvage_item(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        item: ItemId,
    ) -> R<Vec<(MaterialId, u32)>> {
        let h = args_hash("salvage_item", &item);
        replay!(db, req, acc, h, "salvage_item", Materials);
        self.throttle(db, acc)?;
        let it = owned_item(db, acc, item)?;
        let (vehicle, _) = it.equipped.ok_or(MetaError::Locked)?;
        if owned_vehicle(db, acc, vehicle)?.loaner {
            return Err(MetaError::Locked);
        }
        let rules = self.rules();
        let e = &rules.economy;
        let def = self
            .catalog
            .archetypes
            .get(&it.archetype)
            .ok_or(MetaError::NotFound)?;
        let bill: Vec<(MaterialId, f64)> = if !def.base_cost.is_empty() {
            rules
                .craft_cost(&self.catalog, def, it.rarity)
                .into_iter()
                .map(|(m, g)| (m, f64::from(g) / f64::from(def.craft_count.max(1))))
                .collect()
        } else if !def.repair_bill.is_empty() {
            let as_recipe = ArchetypeDef {
                base_cost: def.repair_bill.clone(),
                craft_count: 1,
                ..def.clone()
            };
            rules
                .craft_cost(&self.catalog, &as_recipe, it.rarity)
                .into_iter()
                .map(|(m, g)| (m, f64::from(g)))
                .collect()
        } else {
            return Err(MetaError::Locked);
        };
        let back: Vec<(MaterialId, u32)> = bill
            .into_iter()
            .map(|(m, g)| (m, crate::craft::salvage_grams(g, e.salvage_fraction)))
            .filter(|&(_, g)| g > 0)
            .collect();
        self.debris_rates(db, acc, &back, true)?;
        let mut tx = Self::tx(db, req, acc, None, "salvage_item");
        for &(m, g) in &back {
            add_mat(db, &mut tx, acc, m, i64::from(g));
        }
        destroy_item(db, &mut tx, item);
        store(
            db,
            req,
            acc,
            h,
            "salvage_item",
            Outcome::Materials(back.clone()),
        );
        Ok(back)
    }

    /// The debris rate classes (FATE-136), over the last minute of debris
    /// rows (own-part salvage and world-object claims): one more claim, and
    /// with `grams`, `back` on top of each material's grams, must stay
    /// within `debris_claims_per_min` and `debris_grams_per_min` times the
    /// margin. A set piece's rows count as claims, not grams.
    fn debris_rates(
        &self,
        db: &dyn Db,
        acc: AccountId,
        back: &[(MaterialId, u32)],
        grams: bool,
    ) -> R<()> {
        let e = &self.rules().economy;
        let now = db.now_ms();
        let recent: Vec<AuditRow> = db
            .audit_rows(Some(acc), now.saturating_sub(60_000))
            .into_iter()
            .filter(|r| r.note == "salvage_item" || r.note.starts_with(DEBRIS_NOTE))
            .collect();
        let margin = f64::from(e.plausibility_margin);
        let claims: BTreeSet<RequestId> = recent.iter().map(|r| r.request_id).collect();
        if (claims.len() + 1) as f64 > f64::from(e.debris_claims_per_min) * margin {
            return Err(MetaError::Implausible);
        }
        if !grams {
            return Ok(());
        }
        for &(m, g) in back {
            let had: i64 = recent
                .iter()
                .filter(|r| {
                    r.kind == AuditKind::Material
                        && r.material == Some(m)
                        && !r.note.starts_with(SET_PIECE_NOTE)
                })
                .map(|r| r.delta)
                .sum();
            let cap = e
                .debris_grams_per_min
                .iter()
                .find(|(k, _)| MaterialId::of(k) == m)
                .map_or(0.0, |c| f64::from(c.1))
                * margin;
            if (had + i64::from(g)) as f64 > cap {
                return Err(MetaError::Implausible);
            }
        }
        Ok(())
    }

    /// The request id that marks a world object's piece claimed in `world`
    /// (FATE-136): per placement and object, or for a set piece per object
    /// alone. Request rows are never pruned, so the mark lasts.
    pub fn debris_claim_req(
        world: u64,
        placement: &Placement,
        object: DebrisId,
        set_piece: bool,
    ) -> RequestId {
        if set_piece {
            internal_req(9, args_hash("debris_set_piece", &(world, object)))
        } else {
            internal_req(8, args_hash("debris_piece", &(world, placement, object)))
        }
    }

    /// `MetaStore::claim_debris`.
    pub fn claim_debris(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        world: u64,
        placement: Placement,
        object: DebrisId,
    ) -> R<Vec<(MaterialId, u32)>> {
        let h = args_hash("claim_debris", &(world, placement, object));
        replay!(db, req, acc, h, "claim_debris", Materials);
        self.throttle(db, acc)?;
        let e = &self.rules().economy;
        let def = self
            .catalog
            .debris
            .get(&object)
            .ok_or(MetaError::Implausible)?;
        // Well formed: inside the world's chunk grid, of the object's class.
        let c = placement.chunk;
        let inside = |v: i32| v.unsigned_abs() < e.debris_grid_half_chunks.max(0) as u32;
        if placement.class != def.class || !(inside(c.x) && inside(c.y) && inside(c.z)) {
            return Err(MetaError::Implausible);
        }
        let mark = Self::debris_claim_req(world, &placement, object, def.set_piece);
        if db.request(mark).is_some() {
            return Err(MetaError::Conflict);
        }
        let back: Vec<(MaterialId, u32)> = def
            .bill
            .iter()
            .map(|&(m, g)| {
                (
                    m,
                    crate::craft::salvage_grams(f64::from(g), e.salvage_fraction),
                )
            })
            .filter(|&(_, g)| g > 0)
            .collect();
        self.debris_rates(db, acc, &back, !def.set_piece)?;
        // Unverified until Phase 3 signs world objects: the world rides in
        // the note, for that audit.
        let note = if def.set_piece {
            format!("{SET_PIECE_NOTE} unverified world={world:016x}")
        } else {
            format!("{DEBRIS_NOTE} unverified world={world:016x}")
        };
        let mut tx = Self::tx(db, req, acc, None, note);
        for &(m, g) in &back {
            add_mat(db, &mut tx, acc, m, i64::from(g));
        }
        store(db, mark, acc, h, "debris_claimed", Outcome::Unit);
        store(
            db,
            req,
            acc,
            h,
            "claim_debris",
            Outcome::Materials(back.clone()),
        );
        Ok(back)
    }

    /// `MetaStore::tune`.
    pub fn tune(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        item: ItemId,
        stat: StatId,
    ) -> R<u8> {
        let h = args_hash("tune", &(item, stat));
        replay!(db, req, acc, h, "tune", Level);
        self.throttle(db, acc)?;
        let rules = self.rules();
        let mut it = owned_item(db, acc, item)?;
        let cap = rules.tuning_cap[&it.rarity];
        if cap == 0 {
            return Err(MetaError::CapExceeded);
        }
        let def = self
            .catalog
            .archetypes
            .get(&it.archetype)
            .ok_or(MetaError::NotFound)?;
        if !def.tunable.contains(&stat) {
            return Err(MetaError::NotFound);
        }
        let level = it.tuning.iter().find(|t| t.0 == stat).map_or(0, |t| t.1) + 1;
        if level > cap {
            return Err(MetaError::CapExceeded);
        }
        let per = rules.tune_cost.get(&it.rarity).copied().unwrap_or(0);
        let m = *def
            .tier_material
            .get(&it.rarity)
            .ok_or(MetaError::NotFound)?;
        // Units of the tier material, held in grams.
        let cost = level as u32 * per * self.catalog.unit_g(m);
        if !has(db, acc, &[(m, cost)]) {
            return Err(MetaError::InsufficientMaterials);
        }
        let mut tx = Self::tx(db, req, acc, None, "tune");
        add_mat(db, &mut tx, acc, m, -(cost as i64));
        it.tuning.retain(|t| t.0 != stat);
        it.tuning.push((stat, level));
        it.tuning.sort();
        put_item_logged(db, &mut tx, item, it);
        store(db, req, acc, h, "tune", Outcome::Level(level));
        Ok(level)
    }

    /// `MetaStore::repair`.
    pub fn repair(&self, db: &mut dyn Db, req: RequestId, acc: AccountId, item: ItemId) -> R<u16> {
        let h = args_hash("repair", &item);
        replay!(db, req, acc, h, "repair", Condition);
        self.throttle(db, acc)?;
        let rules = self.rules();
        let mut it = owned_item(db, acc, item)?;
        let def = self
            .catalog
            .archetypes
            .get(&it.archetype)
            .ok_or(MetaError::NotFound)?;
        let cost = crate::craft::repair_bill(&self.catalog, rules, def, it.rarity, it.condition)?;
        if !has(db, acc, &cost) {
            return Err(MetaError::InsufficientMaterials);
        }
        let mut tx = Self::tx(db, req, acc, None, "repair");
        for &(m, n) in &cost {
            add_mat(db, &mut tx, acc, m, -(n as i64));
        }
        it.condition = 1000;
        put_item_logged(db, &mut tx, item, it);
        store(db, req, acc, h, "repair", Outcome::Condition(1000));
        Ok(1000)
    }

    /// `MetaStore::rename_vehicle`.
    pub fn rename_vehicle(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        vehicle: VehicleId,
        name: String,
    ) -> R<()> {
        let h = args_hash("rename_vehicle", &(vehicle, &name));
        replay!(db, req, acc, h, "rename_vehicle");
        self.throttle(db, acc)?;
        let mut v = owned_vehicle(db, acc, vehicle)?;
        if v.loaner {
            return Err(MetaError::Locked);
        }
        if name.trim().is_empty()
            || name.chars().count() > self.rules().garage.name_max_chars as usize
        {
            return Err(MetaError::Conflict);
        }
        let mut tx = Self::tx(db, req, acc, None, "rename_vehicle");
        v.name = name;
        db.put_vehicle(vehicle, v);
        tx.log(db, acc, AuditKind::Vehicle, None, Some(vehicle), None, 0);
        store(db, req, acc, h, "rename_vehicle", Outcome::Unit);
        Ok(())
    }

    /// `MetaStore::record_wreck`.
    pub fn record_wreck(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        by: Actor<'_>,
        vehicle: VehicleId,
        damage: Vec<(ItemId, u16)>,
    ) -> R<()> {
        let (actor, server) = match by {
            Actor::Player(a) => (a, None),
            Actor::Server(auth) => {
                self.verify(
                    auth,
                    &[ServerRole::Activity, ServerRole::World],
                    &signing::record_wreck(req, vehicle, &damage),
                )?;
                (0, Some(auth.server_id))
            }
        };
        let mut v = db.vehicle(vehicle).ok_or(MetaError::NotFound)?;
        if server.is_none() && v.owner != actor {
            return Err(MetaError::Unauthorized);
        }
        let owner = v.owner;
        let h = args_hash("record_wreck", &(vehicle, &damage));
        replay!(db, req, owner, h, "record_wreck");
        if v.loaner {
            return Err(MetaError::Locked);
        }
        if v.state != VehicleState::Ok {
            return Err(MetaError::Conflict);
        }
        let on: BTreeSet<ItemId> = fitted(db, vehicle).into_iter().map(|x| x.1).collect();
        let mut dmg: BTreeMap<ItemId, u16> = BTreeMap::new();
        // Damage only ever lowers condition, and only on fitted parts.
        for (item, d) in damage {
            if on.contains(&item) {
                let e = dmg.entry(item).or_default();
                *e = (*e).max(d.min(1000));
            }
        }
        let mut tx = Self::tx(db, req, actor, server, "record_wreck");
        v.wreck_damage = dmg.into_iter().collect();
        v.state = VehicleState::Wrecked;
        db.put_vehicle(vehicle, v);
        tx.log(db, owner, AuditKind::Vehicle, None, Some(vehicle), None, 0);
        store(db, req, owner, h, "record_wreck", Outcome::Unit);
        Ok(())
    }

    /// `MetaStore::break_down`.
    pub fn break_down(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        vehicle: VehicleId,
    ) -> R<BreakdownReceipt> {
        let h = args_hash("break_down", &vehicle);
        replay!(db, req, acc, h, "break_down", Breakdown);
        self.throttle(db, acc)?;
        let mut v = owned_vehicle(db, acc, vehicle)?;
        if v.loaner {
            return Err(MetaError::Locked);
        }
        if v.state != VehicleState::Wrecked {
            return Err(MetaError::Conflict);
        }
        let rules = self.rules();
        let scrap: u32 = match db.item(v.frame_item) {
            Some(f) => {
                let def = self
                    .catalog
                    .archetypes
                    .get(&f.archetype)
                    .ok_or(MetaError::NotFound)?;
                let total: u32 = rules
                    .craft_cost(&self.catalog, def, f.rarity)
                    .iter()
                    .map(|x| x.1)
                    .sum();
                (total as f64 * rules.file.frame_scrap_fraction as f64).floor() as u32
            }
            None => 0,
        };
        let mut tx = Self::tx(db, req, acc, None, "break_down");
        let mut items = vec![];
        for (id, mut it) in db.items_on(vehicle) {
            let d = v
                .wreck_damage
                .iter()
                .find(|x| x.0 == id)
                .map_or(0, |x| x.1)
                .max(rules.file.min_wreck_damage);
            it.condition = it.condition.saturating_sub(d);
            it.equipped = None;
            items.push(view(id, &it));
            put_item_logged(db, &mut tx, id, it);
        }
        destroy_item(db, &mut tx, v.frame_item);
        let mut materials = vec![];
        if scrap > 0 {
            add_mat(db, &mut tx, acc, rules.scrap, scrap as i64);
            materials.push((rules.scrap, scrap));
        }
        v.state = VehicleState::BrokenDown;
        db.put_vehicle(vehicle, v);
        tx.log(db, acc, AuditKind::Vehicle, None, Some(vehicle), None, 0);
        let r = BreakdownReceipt { items, materials };
        store(db, req, acc, h, "break_down", Outcome::Breakdown(r.clone()));
        Ok(r)
    }

    /// `MetaStore::contribute`.
    pub fn contribute(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        project: ProjectId,
        mats: Vec<(MaterialId, u32)>,
    ) -> R<ProjectProgress> {
        let h = args_hash("contribute", &(project, &mats));
        replay!(db, req, acc, h, "contribute", Progress);
        self.throttle(db, acc)?;
        let def = self
            .catalog
            .projects
            .get(&project)
            .ok_or(MetaError::NotFound)?;
        let mut have: BTreeMap<MaterialId, u64> = db.project(acc, project).into_iter().collect();
        let done = |have: &BTreeMap<MaterialId, u64>| {
            def.needs
                .iter()
                .all(|(m, n)| have.get(m).copied().unwrap_or(0) >= *n)
        };
        if done(&have) {
            return Err(MetaError::Conflict);
        }
        let mut take: Vec<(MaterialId, u32)> = vec![];
        for (m, n) in mats {
            let need = def
                .needs
                .iter()
                .find(|x| x.0 == m)
                .ok_or(MetaError::NotFound)?
                .1;
            let left = need.saturating_sub(have.get(&m).copied().unwrap_or(0));
            let n = (n as u64).min(left) as u32;
            if n > 0 {
                take.push((m, n));
            }
        }
        if !has(db, acc, &take) {
            return Err(MetaError::InsufficientMaterials);
        }
        let mut tx = Self::tx(db, req, acc, None, "contribute");
        for &(m, n) in &take {
            add_mat(db, &mut tx, acc, m, -(n as i64));
            *have.entry(m).or_default() += n as u64;
        }
        let finished = done(&have);
        if finished {
            let mut a = db.account(acc).ok_or(MetaError::NotFound)?;
            a.utilities |= def.unlocks.iter().fold(0, |b, u| b | u.bit());
            db.put_account(acc, a);
        }
        let materials_in: Vec<_> = have.into_iter().collect();
        db.put_project(acc, project, materials_in.clone());
        let p = ProjectProgress {
            project,
            materials_in,
            done: finished,
        };
        store(db, req, acc, h, "contribute", Outcome::Progress(p.clone()));
        Ok(p)
    }

    /// `MetaStore::project_progress`.
    pub fn project_progress(
        &self,
        db: &dyn Db,
        acc: AccountId,
        project: ProjectId,
    ) -> R<ProjectProgress> {
        let def = self
            .catalog
            .projects
            .get(&project)
            .ok_or(MetaError::NotFound)?;
        let materials_in = db.project(acc, project);
        let done = def
            .needs
            .iter()
            .all(|(m, n)| materials_in.iter().find(|x| x.0 == *m).map_or(0, |x| x.1) >= *n);
        Ok(ProjectProgress {
            project,
            materials_in,
            done,
        })
    }

    /// `MetaStore::create_world`.
    pub fn create_world(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        seed: u64,
        settings: WorldSettings,
    ) -> R<WorldId> {
        let h = args_hash("create_world", &(seed, &settings));
        replay!(db, req, acc, h, "create_world", World);
        self.throttle(db, acc)?;
        let id = db.next_id();
        db.put_world(
            id,
            WorldRow {
                owner: acc,
                members: vec![acc],
                seed,
                settings,
            },
        );
        store(db, req, acc, h, "create_world", Outcome::World(id));
        Ok(id)
    }

    fn world_actor(
        &self,
        db: &dyn Db,
        by: Actor<'_>,
        world: WorldId,
        msg: impl FnOnce() -> Vec<u8>,
    ) -> R<(WorldRow, AccountId, Option<u32>)> {
        let w = db.world(world);
        match by {
            Actor::Player(acc) => {
                let w = w.ok_or(MetaError::NotFound)?;
                if w.members.contains(&acc) {
                    Ok((w, acc, None))
                } else {
                    Err(MetaError::Unauthorized)
                }
            }
            Actor::Server(auth) => {
                self.verify(auth, &[ServerRole::World], &msg())?;
                Ok((w.ok_or(MetaError::NotFound)?, 0, Some(auth.server_id)))
            }
        }
    }

    /// `MetaStore::world`.
    pub fn world(&self, db: &dyn Db, by: Actor<'_>, world: WorldId) -> R<WorldView> {
        let (w, _, _) = self.world_actor(db, by, world, || signing::world(world))?;
        Ok(WorldView {
            id: world,
            owner: w.owner,
            members: w.members,
            seed: w.seed,
            settings: w.settings,
        })
    }

    /// `MetaStore::chunks`.
    pub fn chunks(&self, db: &dyn Db, by: Actor<'_>, world: WorldId) -> R<Vec<ChunkCoord>> {
        self.world_actor(db, by, world, || signing::chunks(world))?;
        Ok(db.chunks(world))
    }

    /// `MetaStore::append_edits`.
    #[allow(clippy::too_many_arguments)]
    pub fn append_edits(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        by: Actor<'_>,
        world: WorldId,
        chunk: ChunkCoord,
        from_seq: u32,
        edits: Vec<EditRecord>,
    ) -> R<u32> {
        let (w, _, _) = self.world_actor(db, by, world, || {
            signing::append_edits(req, world, chunk, from_seq, &edits)
        })?;
        let h = args_hash("append_edits", &(world, chunk, from_seq, &edits));
        replay!(db, req, w.owner, h, "append_edits", Seq);
        if w.settings.kind == WorldKind::Activity {
            return Err(MetaError::Locked);
        }
        if from_seq != db.chunk_len(world, chunk) {
            return Err(MetaError::Conflict);
        }
        db.append_edits(world, chunk, from_seq, &edits);
        let next = from_seq + edits.len() as u32;
        store(db, req, w.owner, h, "append_edits", Outcome::Seq(next));
        Ok(next)
    }

    /// `MetaStore::edits_since`.
    pub fn edits_since(
        &self,
        db: &dyn Db,
        by: Actor<'_>,
        world: WorldId,
        chunk: ChunkCoord,
        seq: u32,
    ) -> R<ChunkEdits> {
        self.world_actor(db, by, world, || signing::edits_since(world, chunk, seq))?;
        let snapshot = db.snapshot(world, chunk);
        let from = snapshot.as_ref().map_or(seq, |s| seq.max(s.upto_seq + 1));
        Ok(ChunkEdits {
            edits: db.edits_from(world, chunk, from),
            next_seq: db.chunk_len(world, chunk),
            snapshot,
        })
    }

    /// `MetaStore::put_snapshot`.
    #[allow(clippy::too_many_arguments)]
    pub fn put_snapshot(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        by: Actor<'_>,
        world: WorldId,
        chunk: ChunkCoord,
        upto_seq: u32,
        object_key: String,
    ) -> R<()> {
        let (w, _, _) = self.world_actor(db, by, world, || {
            signing::put_snapshot(req, world, chunk, upto_seq, &object_key)
        })?;
        let h = args_hash("put_snapshot", &(world, chunk, upto_seq, &object_key));
        replay!(db, req, w.owner, h, "put_snapshot");
        if upto_seq >= db.chunk_len(world, chunk)
            || db
                .snapshot(world, chunk)
                .is_some_and(|s| s.upto_seq >= upto_seq)
        {
            return Err(MetaError::Conflict);
        }
        db.put_snapshot(
            world,
            chunk,
            SnapshotRef {
                upto_seq,
                object_key,
            },
        );
        store(db, req, w.owner, h, "put_snapshot", Outcome::Unit);
        Ok(())
    }

    /// `MetaStore::enqueue`.
    pub fn enqueue(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        activity: ActivityId,
        vehicle: VehicleId,
    ) -> R<QueueTicket> {
        let h = args_hash("enqueue", &(activity, vehicle));
        replay!(db, req, acc, h, "enqueue", Ticket);
        self.throttle(db, acc)?;
        let mut a = db.account(acc).ok_or(MetaError::NotFound)?;
        if owned_vehicle(db, acc, vehicle)?.state != VehicleState::Ok
            || busy(db, acc)
            || a.selected.is_some_and(|v| v != vehicle)
        {
            return Err(MetaError::Conflict);
        }
        // Queueing takes the run lock on the vehicle.
        a.selected = Some(vehicle);
        db.put_account(acc, a);
        let t = QueueTicket {
            ticket: db.next_id(),
            activity,
            vehicle,
        };
        let entry = QueueEntry {
            ticket: t.ticket,
            activity,
            vehicle,
            enqueued_ms: db.now_ms(),
            mmr: db.mmr(acc, activity).unwrap_or(self.rules().file.mmr_start),
        };
        db.set_ticket(acc, Some(entry));
        store(db, req, acc, h, "enqueue", Outcome::Ticket(t));
        Ok(t)
    }

    /// `MetaStore::dequeue`.
    pub fn dequeue(&self, db: &mut dyn Db, req: RequestId, acc: AccountId) -> R<()> {
        let h = args_hash("dequeue", &());
        replay!(db, req, acc, h, "dequeue");
        self.throttle(db, acc)?;
        let t = db.ticket(acc).ok_or(MetaError::NotFound)?;
        db.set_ticket(acc, None);
        let mut a = db.account(acc).ok_or(MetaError::NotFound)?;
        if a.selected == Some(t.vehicle) {
            a.selected = None;
            db.put_account(acc, a);
        }
        store(db, req, acc, h, "dequeue", Outcome::Unit);
        Ok(())
    }

    /// `MetaStore::ticket`.
    pub fn ticket(&self, db: &dyn Db, acc: AccountId) -> R<TicketStatus> {
        if let Some(q) = db.ticket(acc) {
            return Ok(TicketStatus::Queued {
                activity: q.activity,
                waited_ms: db.now_ms().saturating_sub(q.enqueued_ms),
            });
        }
        let Some(seat) = db.seat(acc) else {
            return Ok(TicketStatus::None);
        };
        let row = db.match_row(seat.match_id).ok_or(MetaError::NotFound)?;
        Ok(match row.state {
            // Reported: the server still shows the results until it closes.
            MatchState::Running | MatchState::Reported => TicketStatus::Ready {
                match_id: seat.match_id,
                addr: row.addr,
                token: seat.token,
            },
            _ => TicketStatus::Starting {
                match_id: seat.match_id,
            },
        })
    }

    /// `MetaStore::queue_depths` (trusted).
    pub fn queue_depths(&self, db: &dyn Db, auth: &ServerAuth) -> R<Vec<QueueDepth>> {
        self.verify(auth, &[ServerRole::Orchestrator], &signing::queue_depths())?;
        let now = db.now_ms();
        let mut out = BTreeMap::<ActivityId, QueueDepth>::new();
        for (_, q) in db.queue() {
            let d = out.entry(q.activity).or_insert(QueueDepth {
                activity: q.activity,
                waiting: 0,
                oldest_ms: 0,
            });
            d.waiting += 1;
            d.oldest_ms = d.oldest_ms.max(now.saturating_sub(q.enqueued_ms));
        }
        Ok(out.into_values().collect())
    }

    /// `MetaStore::claim_match` (trusted).
    pub fn claim_match(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        auth: &ServerAuth,
        activity: ActivityId,
        most: u32,
        teams: u8,
    ) -> R<MatchClaim> {
        self.verify(
            auth,
            &[ServerRole::Orchestrator],
            &signing::claim_match(req, activity, most, teams),
        )?;
        let h = args_hash("claim_match", &(activity, most, teams));
        replay!(db, req, 0, h, "claim_match", Match);
        let picked: Vec<(AccountId, QueueEntry)> = db
            .queue()
            .into_iter()
            .filter(|(_, q)| q.activity == activity)
            .take(most as usize)
            .collect();
        if picked.is_empty() {
            return Err(MetaError::NotFound);
        }
        let mmr: Vec<i32> = picked.iter().map(|(_, q)| q.mmr).collect();
        let match_id = db.next_id();
        let mut players = Vec::with_capacity(picked.len());
        for ((account, entry), team) in picked.into_iter().zip(snake_draft(&mmr, teams)) {
            db.set_ticket(account, None);
            db.set_seat(
                account,
                Some(Seat {
                    match_id,
                    team,
                    entry,
                    token: vec![],
                }),
            );
            players.push(ClaimedPlayer {
                account,
                vehicle: entry.vehicle,
                team,
                brought: brought(db, account, entry.vehicle),
            });
        }
        db.put_match(
            match_id,
            MatchRow {
                activity,
                state: MatchState::Starting,
                orchestrator: auth.server_id,
                addr: String::new(),
                claimed_ms: db.now_ms(),
                players: players.iter().map(|p| p.account).collect(),
                server_id: None,
            },
        );
        let claim = MatchClaim {
            match_id,
            activity,
            players,
        };
        store(db, req, 0, h, "claim_match", Outcome::Match(claim.clone()));
        Ok(claim)
    }

    /// `MetaStore::register_instance` (trusted). Repeating it changes
    /// nothing; another address or other tokens for the match are refused.
    pub fn register_instance(
        &self,
        db: &mut dyn Db,
        auth: &ServerAuth,
        match_id: u64,
        server_id: u32,
        addr: String,
        tokens: Vec<(AccountId, Vec<u8>)>,
    ) -> R<()> {
        self.verify(
            auth,
            &[ServerRole::Orchestrator],
            &signing::register_instance(match_id, server_id, &addr, &tokens),
        )?;
        let req = internal_req(10, match_id);
        let h = args_hash("register_instance", &(server_id, &addr, &tokens));
        replay!(db, req, 0, h, "register_instance");
        let mut row = own_match(db, auth, match_id)?;
        if row.state != MatchState::Starting {
            return Err(MetaError::Conflict);
        }
        let named: BTreeSet<AccountId> = tokens.iter().map(|t| t.0).collect();
        if tokens.len() != row.players.len() || !row.players.iter().all(|p| named.contains(p)) {
            return Err(MetaError::Conflict);
        }
        for (account, token) in tokens {
            let mut seat = db.seat(account).ok_or(MetaError::NotFound)?;
            seat.token = token;
            db.set_seat(account, Some(seat));
        }
        row.state = MatchState::Running;
        row.addr = addr;
        row.server_id = Some(server_id);
        db.put_match(match_id, row);
        store(db, req, 0, h, "register_instance", Outcome::Unit);
        Ok(())
    }

    /// `MetaStore::open_matches` (trusted).
    pub fn open_matches(&self, db: &dyn Db, auth: &ServerAuth) -> R<Vec<(u64, MatchState)>> {
        self.verify(auth, &[ServerRole::Orchestrator], &signing::open_matches())?;
        Ok(db
            .open_matches()
            .into_iter()
            .filter(|(_, m)| m.orchestrator == auth.server_id)
            .map(|(id, m)| (id, m.state))
            .collect())
    }

    /// `MetaStore::close_match` (trusted). Closing a closed match changes
    /// nothing.
    pub fn close_match(
        &self,
        db: &mut dyn Db,
        auth: &ServerAuth,
        match_id: u64,
        requeue: bool,
    ) -> R<()> {
        self.verify(
            auth,
            &[ServerRole::Orchestrator],
            &signing::close_match(match_id, requeue),
        )?;
        let mut row = own_match(db, auth, match_id)?;
        if row.state == MatchState::Closed {
            return Ok(());
        }
        // Players already sent to a server have had their match.
        if requeue && row.state != MatchState::Starting {
            return Err(MetaError::Conflict);
        }
        for &acc in &row.players {
            let Some(seat) = db.seat(acc).filter(|s| s.match_id == match_id) else {
                continue;
            };
            db.set_seat(acc, None);
            if requeue {
                db.set_ticket(acc, Some(seat.entry));
                continue;
            }
            let mut a = db.account(acc).ok_or(MetaError::NotFound)?;
            if a.selected == Some(seat.entry.vehicle) {
                a.selected = None;
                db.put_account(acc, a);
            }
        }
        row.state = MatchState::Closed;
        db.put_match(match_id, row);
        Ok(())
    }

    /// `MetaStore::assemble`: a new vehicle from a loose frame and loose
    /// parts (FATE-98 `Assemble`).
    pub fn assemble(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        frame: ItemId,
        parts: Vec<(MountSlot, ItemId)>,
        name: String,
    ) -> R<VehicleId> {
        let h = args_hash("assemble", &(frame, &parts, &name));
        replay!(db, req, acc, h, "assemble", Vehicle);
        self.throttle(db, acc)?;
        let f = owned_item(db, acc, frame)?;
        let fdef = self
            .catalog
            .archetypes
            .get(&f.archetype)
            .ok_or(MetaError::NotFound)?;
        if fdef.kind != ItemKind::Frame {
            return Err(MetaError::Conflict);
        }
        let mine = db.vehicles_of(acc);
        if mine
            .iter()
            .any(|(_, v)| v.frame_item == frame && v.state != VehicleState::BrokenDown)
        {
            return Err(MetaError::Conflict);
        }
        let in_garage = mine
            .iter()
            .filter(|(_, v)| !v.loaner && v.state != VehicleState::BrokenDown)
            .count();
        if in_garage >= self.rules().garage.capacity_base as usize {
            return Err(MetaError::CapExceeded);
        }
        if name.trim().is_empty()
            || name.chars().count() > self.rules().garage.name_max_chars as usize
        {
            return Err(MetaError::Conflict);
        }
        let (class, cdef) = self
            .catalog
            .vehicles
            .iter()
            .find(|(_, v)| v.frame == f.archetype)
            .ok_or(MetaError::NotFound)?;
        let sandbox = db.account(acc).is_some_and(|a| a.sandbox);
        let mut seen_slots = BTreeSet::new();
        let mut seen_items = BTreeSet::new();
        let mut exotics: BTreeMap<u8, usize> = BTreeMap::new();
        let mut rows = vec![];
        for &(slot, item) in &parts {
            let it = owned_item(db, acc, item)?;
            let kind = cdef
                .slots
                .iter()
                .find(|s| s.0 == slot)
                .ok_or(MetaError::NotFound)?
                .1;
            let def = self
                .catalog
                .archetypes
                .get(&it.archetype)
                .ok_or(MetaError::NotFound)?;
            if def.slot != Some(kind)
                || it.equipped.is_some()
                || it.sandbox != sandbox
                || item == frame
            {
                return Err(MetaError::Conflict);
            }
            if !seen_slots.insert(slot) || !seen_items.insert(item) {
                return Err(MetaError::Conflict);
            }
            if it.rarity == Rarity::Exotic {
                let (key, limit) = match def.kind {
                    ItemKind::Weapon => (1, self.rules().garage.max_exotic_weapons),
                    _ => (0, self.rules().garage.max_exotic_parts),
                };
                let n = exotics.entry(key).or_default();
                *n += 1;
                if *n > limit as usize {
                    return Err(MetaError::CapExceeded);
                }
            }
            rows.push((item, slot, it));
        }
        // Every mount of a needed part kind (data/garage.ron) is filled.
        let needed_empty = cdef
            .slots
            .iter()
            .any(|(m, k)| self.rules().garage.needed(*k) && !seen_slots.contains(m));
        if needed_empty {
            return Err(MetaError::Conflict);
        }
        let mut tx = Self::tx(db, req, acc, None, "assemble");
        let vid = db.next_id();
        db.put_vehicle(
            vid,
            VehicleRow {
                owner: acc,
                class: *class,
                name,
                frame_item: frame,
                state: VehicleState::Ok,
                loaner: false,
                wreck_damage: vec![],
            },
        );
        tx.log(db, acc, AuditKind::Vehicle, None, Some(vid), None, 0);
        for (item, slot, mut it) in rows {
            it.equipped = Some((vid, slot));
            put_item_logged(db, &mut tx, item, it);
        }
        store(db, req, acc, h, "assemble", Outcome::Vehicle(vid));
        Ok(vid)
    }

    /// `MetaStore::select_vehicle`: takes the run lock on one drivable
    /// vehicle, or the loaner (FATE-98 `Select`).
    pub fn select_vehicle(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        vehicle: VehicleId,
    ) -> R<()> {
        let h = args_hash("select_vehicle", &vehicle);
        replay!(db, req, acc, h, "select_vehicle");
        self.throttle(db, acc)?;
        let v = owned_vehicle(db, acc, vehicle)?;
        let mut a = db.account(acc).ok_or(MetaError::NotFound)?;
        // The loaner is only offered when nothing else can go (FATE-98).
        let drivable = db
            .vehicles_of(acc)
            .iter()
            .any(|(_, o)| !o.loaner && o.state == VehicleState::Ok);
        if v.loaner && drivable {
            return Err(MetaError::Locked);
        }
        if v.state != VehicleState::Ok || a.selected.is_some_and(|s| s != vehicle) || busy(db, acc)
        {
            return Err(MetaError::Conflict);
        }
        a.selected = Some(vehicle);
        db.put_account(acc, a);
        store(db, req, acc, h, "select_vehicle", Outcome::Unit);
        Ok(())
    }

    /// `MetaStore::release_vehicle`: drops the run lock (FATE-98 `Release`).
    pub fn release_vehicle(&self, db: &mut dyn Db, req: RequestId, acc: AccountId) -> R<()> {
        let h = args_hash("release_vehicle", &());
        replay!(db, req, acc, h, "release_vehicle");
        self.throttle(db, acc)?;
        let mut a = db.account(acc).ok_or(MetaError::NotFound)?;
        if a.selected.is_none() {
            return Err(MetaError::NotFound);
        }
        if busy(db, acc) {
            return Err(MetaError::Conflict);
        }
        a.selected = None;
        db.put_account(acc, a);
        store(db, req, acc, h, "release_vehicle", Outcome::Unit);
        Ok(())
    }

    /// `MetaStore::refine`: a refining recipe at a settlement station.
    pub fn refine(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        recipe: String,
    ) -> R<Vec<(MaterialId, u32)>> {
        let h = args_hash("refine", &&recipe);
        replay!(db, req, acc, h, "refine", Materials);
        self.throttle(db, acc)?;
        let r = self
            .catalog
            .refining
            .get(&recipe)
            .ok_or(MetaError::NotFound)?;
        let account = db.account(acc).ok_or(MetaError::NotFound)?;
        if account.utilities & r.station.bit() == 0 {
            return Err(MetaError::Locked);
        }
        if !has(db, acc, &r.inputs) {
            return Err(MetaError::InsufficientMaterials);
        }
        let mut tx = Self::tx(db, req, acc, None, "refine");
        for &(m, g) in &r.inputs {
            add_mat(db, &mut tx, acc, m, -(g as i64));
        }
        let g = r.count * self.catalog.unit_g(r.output);
        add_mat(db, &mut tx, acc, r.output, g as i64);
        let out = vec![(r.output, g)];
        store(db, req, acc, h, "refine", Outcome::Materials(out.clone()));
        Ok(out)
    }

    /// The rate limit (07a §6): a token bucket of `rate_limit_burst` calls,
    /// refilled at `rate_limit_per_s`. A mutating player call spends one, or
    /// is `CapExceeded`.
    fn throttle(&self, db: &mut dyn Db, acc: AccountId) -> R<()> {
        let e = &self.rules().economy;
        let mut a = db.account(acc).ok_or(MetaError::NotFound)?;
        let now = db.now_ms();
        let (milli, at) = a.bucket;
        let cap = e.rate_limit_burst as u64 * 1000;
        let filled = (milli as u64 + now.saturating_sub(at) * e.rate_limit_per_s as u64).min(cap);
        if filled < 1000 {
            return Err(MetaError::CapExceeded);
        }
        a.bucket = ((filled - 1000) as u32, now);
        db.put_account(acc, a);
        Ok(())
    }

    /// `MetaAdmin::audit`.
    pub fn admin_audit(
        &self,
        db: &dyn Db,
        account: Option<AccountId>,
        since_ms: u64,
    ) -> Vec<AuditRow> {
        db.audit_rows(account, since_ms)
    }

    /// `MetaAdmin::dupe_scan`.
    pub fn admin_dupe_scan(&self, db: &dyn Db) -> Vec<String> {
        crate::audit::scan(&db.audit_rows(None, 0), db.all_items(), db.all_stacks())
    }

    /// `MetaAdmin::revert`.
    pub fn admin_revert(&self, db: &mut dyn Db, target: RequestId) -> R<Vec<AuditRow>> {
        let key = internal_req(6, xxh3_64(&target.to_le_bytes()));
        let h = args_hash("revert", &target);
        if let Some(r) = db.request(key) {
            return match (r.args == h, r.outcome) {
                (true, Outcome::Reverted(rows)) => Ok(rows),
                _ => Err(MetaError::Conflict),
            };
        }
        let rows = db.audit_of(target);
        if rows.is_empty() {
            return Err(MetaError::NotFound);
        }
        // Validate the whole revert before writing any of it.
        let mut mats: BTreeMap<(AccountId, MaterialId), i64> = BTreeMap::new();
        let mut items = vec![];
        for r in &rows {
            match r.kind {
                AuditKind::Material => {
                    *mats
                        .entry((r.owner, r.material.unwrap_or(MaterialId(0))))
                        .or_default() += r.delta
                }
                AuditKind::ItemCreated => items.extend(r.item),
                AuditKind::ItemDestroyed => return Err(MetaError::Conflict),
                AuditKind::ItemChanged | AuditKind::Vehicle | AuditKind::Match => {}
            }
        }
        for (&(owner, m), d) in &mats {
            if *d > 0 && (db.material(owner, m) as i64) < *d {
                return Err(MetaError::Conflict);
            }
        }
        // Every item the request created must still be there, its owner's
        // and loose, to be taken back: one dismantled (or traded, or fitted)
        // since cannot be, and reverting the rest would keep what it became
        // (FATE-53).
        for r in &rows {
            if r.kind == AuditKind::ItemCreated
                && let Some(id) = r.item
                && !db
                    .item(id)
                    .is_some_and(|it| it.owner == r.owner && it.equipped.is_none())
            {
                return Err(MetaError::Conflict);
            }
        }
        let mut tx = Self::tx(db, key, 0, None, "revert");
        for ((owner, m), d) in mats {
            add_mat(db, &mut tx, owner, m, -d);
        }
        for id in items {
            destroy_item(db, &mut tx, id);
        }
        let written = db.audit_of(key);
        db.put_request(
            key,
            StoredRequest {
                owner: 0,
                method: "revert".into(),
                args: h,
                outcome: Outcome::Reverted(written.clone()),
            },
        );
        Ok(written)
    }

    /// `MetaStore::equip_chip`: puts a core chip in one of the account's
    /// four slots, returning the chip it replaced.
    pub fn equip_chip(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        slot: ChipSlot,
        item: ItemId,
    ) -> R<Option<ItemId>> {
        let h = args_hash("equip_chip", &(slot, item));
        replay!(db, req, acc, h, "equip_chip", Unequipped);
        self.throttle(db, acc)?;
        let it = owned_item(db, acc, item)?;
        let def = self
            .catalog
            .archetypes
            .get(&it.archetype)
            .ok_or(MetaError::NotFound)?;
        if def.kind != ItemKind::Chip || def.chip_slot != Some(slot) || it.equipped.is_some() {
            return Err(MetaError::Conflict);
        }
        let mut a = db.account(acc).ok_or(MetaError::NotFound)?;
        if a.chips.iter().any(|c| c.1 == item && c.0 != slot) {
            return Err(MetaError::Conflict);
        }
        let old = a
            .chips
            .iter()
            .find(|c| c.0 == slot)
            .map(|c| c.1)
            .filter(|o| *o != item);
        a.chips.retain(|c| c.0 != slot);
        a.chips.push((slot, item));
        a.chips.sort();
        db.put_account(acc, a);
        let mut tx = Self::tx(db, req, acc, None, "equip_chip");
        tx.log(db, acc, AuditKind::ItemChanged, Some(item), None, None, 0);
        store(db, req, acc, h, "equip_chip", Outcome::Unequipped(old));
        Ok(old)
    }

    /// `MetaStore::unequip_chip`.
    pub fn unequip_chip(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        slot: ChipSlot,
    ) -> R<Option<ItemId>> {
        let h = args_hash("unequip_chip", &slot);
        replay!(db, req, acc, h, "unequip_chip", Unequipped);
        self.throttle(db, acc)?;
        let mut a = db.account(acc).ok_or(MetaError::NotFound)?;
        let old = a.chips.iter().find(|c| c.0 == slot).map(|c| c.1);
        a.chips.retain(|c| c.0 != slot);
        db.put_account(acc, a);
        if let Some(o) = old {
            let mut tx = Self::tx(db, req, acc, None, "unequip_chip");
            tx.log(db, acc, AuditKind::ItemChanged, Some(o), None, None, 0);
        }
        store(db, req, acc, h, "unequip_chip", Outcome::Unequipped(old));
        Ok(old)
    }

    /// `MetaStore::select_lineage`: chosen once, at the end of Mission 1.
    pub fn select_lineage(
        &self,
        db: &mut dyn Db,
        req: RequestId,
        acc: AccountId,
        lineage: LineageId,
    ) -> R<()> {
        let h = args_hash("select_lineage", &lineage);
        replay!(db, req, acc, h, "select_lineage");
        self.throttle(db, acc)?;
        let selectable = *self
            .catalog
            .lineages
            .get(&lineage)
            .ok_or(MetaError::NotFound)?;
        if !selectable {
            return Err(MetaError::Locked);
        }
        let mut a = db.account(acc).ok_or(MetaError::NotFound)?;
        if a.lineage.is_some_and(|l| l != lineage) {
            return Err(MetaError::Conflict);
        }
        a.lineage = Some(lineage);
        db.put_account(acc, a);
        store(db, req, acc, h, "select_lineage", Outcome::Unit);
        Ok(())
    }
}

/// Queued, or in a match.
fn busy(db: &dyn Db, acc: AccountId) -> bool {
    db.ticket(acc).is_some() || db.seat(acc).is_some()
}

/// A match, for the orchestrator that claimed it.
fn own_match(db: &dyn Db, auth: &ServerAuth, id: u64) -> R<MatchRow> {
    let row = db.match_row(id).ok_or(MetaError::NotFound)?;
    if row.orchestrator != auth.server_id {
        return Err(MetaError::Unauthorized);
    }
    Ok(row)
}

fn run_locked(db: &dyn Db, acc: AccountId, vehicle: VehicleId) -> bool {
    db.account(acc).is_some_and(|a| a.selected == Some(vehicle))
}
