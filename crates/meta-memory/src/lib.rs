//! `fate-meta-memory`: an in-memory, deterministic [`MetaStore`] (FATE-42).
//!
//! It backs the tests, sandbox mode and the balance simulator, and it runs
//! the same rules as the server backends: idempotent request ids, the daily
//! caps and plausibility checks (07a §6), the Exotic equip limit, patterns,
//! wrecks and breakdowns, and one audit row per inventory change. Every
//! roll is seeded from the store seed and the request, so a run replays
//! exactly.
//!
//! It is the only backend that accepts [`Credential::Sandbox`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use async_trait::async_trait;
use fate_meta::rules::{TICK_HZ, utc_day};
use fate_meta::*;
use futures_channel::mpsc::{UnboundedSender, unbounded};
use xxhash_rust::xxh3::{xxh3_64, xxh3_128};

/// This crate's package name.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Internal crates this one depends on (docs/architecture/overview.md).
pub const INTERNAL_DEPS: &[&str] = &[fate_meta::CRATE_NAME];

/// A clock that only moves when told to (tests, the balance simulator).
#[derive(Debug, Default)]
pub struct ManualClock(AtomicU64);

impl ManualClock {
    /// Starts at `ms` since the Unix epoch.
    pub fn new(ms: u64) -> Self {
        Self(AtomicU64::new(ms))
    }
    /// Moves forward.
    pub fn advance_ms(&self, ms: u64) {
        self.0.fetch_add(ms, Ordering::Relaxed);
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

/// The system clock. Not on wasm32, where the client passes its own.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Default)]
pub struct SystemClock;

#[cfg(not(target_arch = "wasm32"))]
impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64)
    }
}

/// A keyed-hash stand-in for the ed25519 check, for tests and sandbox
/// mode. The SpacetimeDB module checks real signatures (FATE-43).
#[derive(Debug, Default)]
pub struct TestVerifier {
    servers: BTreeMap<u32, (ServerRole, u64)>,
}

impl TestVerifier {
    /// Registers a server with its role and key.
    pub fn register(&mut self, server_id: u32, role: ServerRole, key: u64) {
        self.servers.insert(server_id, (role, key));
    }
    /// The signature a registered server produces.
    pub fn sign(&self, server_id: u32, msg: &[u8]) -> ServerAuth {
        let key = self.servers.get(&server_id).map_or(0, |s| s.1);
        ServerAuth {
            server_id,
            signature: Self::mac(key, msg).to_vec(),
        }
    }
    fn mac(key: u64, msg: &[u8]) -> [u8; 16] {
        let mut buf = key.to_le_bytes().to_vec();
        buf.extend_from_slice(msg);
        xxh3_128(&buf).to_le_bytes()
    }
}

impl ServerVerifier for TestVerifier {
    fn verify(&self, server_id: u32, role: ServerRole, msg: &[u8], sig: &[u8]) -> bool {
        self.servers
            .get(&server_id)
            .is_some_and(|&(r, key)| r == role && sig == Self::mac(key, msg))
    }
}

/// What a store is built from.
pub struct MemoryConfig {
    /// The rules (`MetaRules::load`).
    pub rules: Arc<MetaRules>,
    /// The content catalog.
    pub catalog: Arc<Catalog>,
    /// The loot roller (`fate_game::loot` from FATE-44).
    pub roller: Arc<dyn LootRoller>,
    /// Trusted server signatures.
    pub verifier: Arc<dyn ServerVerifier>,
    /// The clock.
    pub clock: Arc<dyn Clock>,
    /// Seeds every roll and session token.
    pub seed: u64,
    /// Accept [`Credential::Sandbox`].
    pub allow_sandbox: bool,
}

struct AccountRow {
    display_name: String,
    sandbox: bool,
    utilities: u32,
    created_ms: u64,
    last_claim: Option<(u64, u64)>, // (end tick, at ms)
}

struct ItemRow {
    owner: AccountId,
    archetype: ArchetypeId,
    rarity: Rarity,
    perks: Vec<PerkSlotRoll>,
    tuning: BTreeMap<StatId, u8>,
    condition: u16,
    origin: Option<OriginId>,
    sandbox: bool,
    equipped: Option<(VehicleId, MountSlot)>,
    source: ItemSource,
}

struct VehicleRow {
    owner: AccountId,
    class: VehicleClass,
    name: String,
    frame_item: ItemId,
    state: VehicleState,
    loaner: bool,
    wreck_damage: BTreeMap<ItemId, u16>,
}

#[derive(Default)]
struct PatternRow {
    unlocked: bool,
    dismantle_count: u16,
    perks: BTreeSet<PerkId>,
}

struct WorldRow {
    owner: AccountId,
    members: Vec<AccountId>,
}

#[derive(Default)]
struct ChunkLog {
    edits: Vec<EditOp>,
    snapshot: Option<SnapshotRef>,
}

#[derive(Clone)]
enum Outcome {
    Unit,
    Item(ItemId),
    Unequipped(Option<ItemId>),
    Level(u8),
    Condition(u16),
    Grant(GrantReceipt),
    Grants(Vec<GrantReceipt>),
    Dismantle(DismantleReceipt),
    Breakdown(BreakdownReceipt),
    Progress(ProjectProgress),
    World(WorldId),
    Seq(u32),
    Ticket(QueueTicket),
}

#[derive(Default)]
struct State {
    next_id: u64,
    subjects: BTreeMap<String, AccountId>,
    sessions: BTreeMap<u128, AccountId>,
    accounts: BTreeMap<AccountId, AccountRow>,
    items: BTreeMap<ItemId, ItemRow>,
    materials: BTreeMap<(AccountId, MaterialId), u64>,
    daily: BTreeMap<(AccountId, u32, Rarity), u64>,
    patterns: BTreeMap<(AccountId, ArchetypeId), PatternRow>,
    vehicles: BTreeMap<VehicleId, VehicleRow>,
    pity: BTreeMap<(AccountId, ActivityId), u16>,
    projects: BTreeMap<(AccountId, ProjectId), BTreeMap<MaterialId, u64>>,
    worlds: BTreeMap<WorldId, WorldRow>,
    chunks: BTreeMap<(WorldId, ChunkCoord), ChunkLog>,
    queue: BTreeMap<AccountId, QueueTicket>,
    requests: BTreeMap<RequestId, (AccountId, &'static str, Outcome)>,
    audit: Vec<AuditRow>,
    subscribers: BTreeMap<AccountId, Vec<UnboundedSender<InventoryDelta>>>,
}

/// One call's audit rows and subscription deltas, applied on commit.
struct Tx {
    req: RequestId,
    actor: AccountId,
    server: Option<u32>,
    note: &'static str,
    at_ms: u64,
    rows: Vec<AuditRow>,
    deltas: Vec<(AccountId, InventoryDelta)>,
}

impl Tx {
    fn log(
        &mut self,
        owner: AccountId,
        kind: AuditKind,
        item: Option<ItemId>,
        vehicle: Option<VehicleId>,
        material: Option<MaterialId>,
        delta: i64,
    ) {
        self.rows.push(AuditRow {
            id: 0,
            at_ms: self.at_ms,
            actor: self.actor,
            owner,
            server: self.server,
            request_id: self.req,
            seq: self.rows.len() as u16,
            kind,
            item,
            vehicle,
            material,
            delta,
            note: self.note.into(),
        });
    }
}

/// The in-memory store.
pub struct MemoryStore {
    cfg: MemoryConfig,
    state: Mutex<State>,
}

type R<T> = Result<T, MetaError>;

/// A request id that cannot collide with a client's: the top bit is set.
fn internal_req(tag: u64, id: u64) -> RequestId {
    (1u128 << 127) | ((tag as u128) << 64) | id as u128
}

impl MemoryStore {
    /// Builds a store.
    pub fn new(cfg: MemoryConfig) -> Self {
        Self {
            cfg,
            state: Mutex::new(State {
                next_id: 1,
                ..State::default()
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic mid-call leaves no half-applied change behind: calls
        // validate before they write.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn rules(&self) -> &MetaRules {
        &self.cfg.rules
    }

    fn seed(&self, parts: &[u64]) -> u64 {
        let mut b = self.cfg.seed.to_le_bytes().to_vec();
        for p in parts {
            b.extend_from_slice(&p.to_le_bytes());
        }
        xxh3_64(&b)
    }

    fn tx(&self, req: RequestId, actor: AccountId, server: Option<u32>, note: &'static str) -> Tx {
        Tx {
            req,
            actor,
            server,
            note,
            at_ms: self.cfg.clock.now_ms(),
            rows: vec![],
            deltas: vec![],
        }
    }

    /// Every audit row, oldest first (FATE-48's admin tools read these).
    pub fn audit_log(&self) -> Vec<AuditRow> {
        self.lock().audit.clone()
    }

    /// Checks 07a §6's dupe-scan invariants: every item has exactly one
    /// creating row and no destroying row, every material stack equals the
    /// sum of its deltas, and no `(request_id, seq)` repeats.
    pub fn check_invariants(&self) -> Result<(), String> {
        let st = self.lock();
        let mut created: BTreeMap<ItemId, i64> = BTreeMap::new();
        let mut sums: BTreeMap<(AccountId, MaterialId), i64> = BTreeMap::new();
        let mut keys = BTreeSet::new();
        for r in &st.audit {
            if !keys.insert((r.request_id, r.seq)) {
                return Err(format!("request {} seq {} repeats", r.request_id, r.seq));
            }
            match r.kind {
                AuditKind::ItemCreated | AuditKind::ItemDestroyed => {
                    *created.entry(r.item.unwrap_or(0)).or_default() += r.delta;
                }
                AuditKind::Material => {
                    *sums
                        .entry((r.owner, r.material.unwrap_or(MaterialId(0))))
                        .or_default() += r.delta;
                }
                _ => {}
            }
        }
        for id in st.items.keys() {
            if created.get(id) != Some(&1) {
                return Err(format!(
                    "item {id} has {:?} net creating rows",
                    created.get(id)
                ));
            }
        }
        for (id, n) in &created {
            if *n != 0 && !st.items.contains_key(id) {
                return Err(format!("destroyed item {id} still counted {n}"));
            }
        }
        for (k, amount) in &st.materials {
            if sums.get(k).copied().unwrap_or(0) != *amount as i64 {
                return Err(format!(
                    "stack {k:?} is {amount}, audit says {:?}",
                    sums.get(k)
                ));
            }
        }
        for (k, sum) in &sums {
            if *sum != st.materials.get(k).copied().unwrap_or(0) as i64 {
                return Err(format!("audit for {k:?} sums to {sum} with no stack"));
            }
        }
        Ok(())
    }
}

impl State {
    fn id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn session(&self, s: &Session) -> R<AccountId> {
        match self.sessions.get(&s.token) {
            Some(&a) if a == s.account => Ok(a),
            _ => Err(MetaError::Unauthorized),
        }
    }

    fn replay(&self, req: RequestId, owner: AccountId, method: &'static str) -> R<Option<Outcome>> {
        match self.requests.get(&req) {
            None => Ok(None),
            Some((o, m, out)) if *o == owner && *m == method => Ok(Some(out.clone())),
            Some(_) => Err(MetaError::Conflict),
        }
    }

    fn commit(&mut self, tx: Tx, owner: AccountId, method: &'static str, out: Outcome) {
        for mut r in tx.rows {
            r.id = self.audit.len() as u64 + 1;
            self.audit.push(r);
        }
        for (acc, d) in tx.deltas {
            if let Some(subs) = self.subscribers.get_mut(&acc) {
                subs.retain(|s| s.unbounded_send(d.clone()).is_ok());
            }
        }
        self.requests.insert(tx.req, (owner, method, out));
    }

    fn view(&self, id: ItemId) -> ItemView {
        let r = &self.items[&id];
        ItemView {
            id,
            archetype: r.archetype,
            rarity: r.rarity,
            perks: r.perks.clone(),
            tuning: r.tuning.iter().map(|(k, v)| (*k, *v)).collect(),
            condition: r.condition,
            origin: r.origin,
            sandbox: r.sandbox,
            equipped_on: r.equipped,
            source: r.source,
        }
    }

    fn pattern_view(&self, acc: AccountId, a: ArchetypeId) -> PatternView {
        let p = self.patterns.get(&(acc, a));
        PatternView {
            archetype: a,
            unlocked: p.is_some_and(|p| p.unlocked),
            dismantle_count: p.map_or(0, |p| p.dismantle_count),
            unlocked_perks: p.map_or(vec![], |p| p.perks.iter().copied().collect()),
        }
    }

    fn owned_item(&self, acc: AccountId, id: ItemId) -> R<&ItemRow> {
        match self.items.get(&id) {
            None => Err(MetaError::NotFound),
            Some(i) if i.owner != acc => Err(MetaError::Unauthorized),
            Some(i) => Ok(i),
        }
    }

    fn owned_vehicle(&self, acc: AccountId, id: VehicleId) -> R<&VehicleRow> {
        match self.vehicles.get(&id) {
            None => Err(MetaError::NotFound),
            Some(v) if v.owner != acc => Err(MetaError::Unauthorized),
            Some(v) => Ok(v),
        }
    }

    fn amount(&self, acc: AccountId, m: MaterialId) -> u64 {
        self.materials.get(&(acc, m)).copied().unwrap_or(0)
    }

    fn has(&self, acc: AccountId, cost: &[(MaterialId, u32)]) -> bool {
        cost.iter().all(|&(m, n)| self.amount(acc, m) >= n as u64)
    }

    fn add_mat(&mut self, tx: &mut Tx, acc: AccountId, m: MaterialId, delta: i64) {
        if delta == 0 {
            return;
        }
        let e = self.materials.entry((acc, m)).or_default();
        *e = (*e as i64 + delta) as u64;
        let amount = *e;
        if amount == 0 {
            self.materials.remove(&(acc, m));
        }
        tx.log(acc, AuditKind::Material, None, None, Some(m), delta);
        tx.deltas.push((
            acc,
            InventoryDelta::Material(MaterialStack {
                material: m,
                amount,
            }),
        ));
    }

    #[allow(clippy::too_many_arguments)]
    fn create_item(
        &mut self,
        tx: &mut Tx,
        owner: AccountId,
        archetype: ArchetypeId,
        rarity: Rarity,
        perks: Vec<PerkSlotRoll>,
        origin: Option<OriginId>,
        source: ItemSource,
    ) -> ItemId {
        let id = self.id();
        let sandbox = self.accounts[&owner].sandbox;
        self.items.insert(
            id,
            ItemRow {
                owner,
                archetype,
                rarity,
                perks,
                tuning: BTreeMap::new(),
                condition: 1000,
                origin,
                sandbox,
                equipped: None,
                source,
            },
        );
        tx.log(owner, AuditKind::ItemCreated, Some(id), None, None, 1);
        tx.deltas.push((owner, InventoryDelta::Item(self.view(id))));
        id
    }

    fn destroy_item(&mut self, tx: &mut Tx, id: ItemId) {
        if let Some(r) = self.items.remove(&id) {
            tx.log(r.owner, AuditKind::ItemDestroyed, Some(id), None, None, -1);
            tx.deltas.push((r.owner, InventoryDelta::ItemRemoved(id)));
        }
    }

    fn touch_item(&mut self, tx: &mut Tx, id: ItemId) {
        let owner = self.items[&id].owner;
        tx.log(owner, AuditKind::ItemChanged, Some(id), None, None, 0);
        tx.deltas.push((owner, InventoryDelta::Item(self.view(id))));
    }

    fn fitted(&self, v: VehicleId) -> Vec<(MountSlot, ItemId)> {
        let mut f: Vec<_> = self
            .items
            .iter()
            .filter_map(|(id, i)| match i.equipped {
                Some((veh, slot)) if veh == v => Some((slot, *id)),
                _ => None,
            })
            .collect();
        f.sort();
        f
    }

    fn vehicle_view(&self, id: VehicleId) -> VehicleView {
        let v = &self.vehicles[&id];
        VehicleView {
            id,
            class: v.class,
            name: v.name.clone(),
            frame_item: v.frame_item,
            state: v.state,
            loaner: v.loaner,
            fitted: self.fitted(id),
        }
    }
}

macro_rules! replay {
    ($st:expr, $req:expr, $owner:expr, $method:literal, $variant:ident) => {
        if let Some(out) = $st.replay($req, $owner, $method)? {
            return match out {
                Outcome::$variant(x) => Ok(x),
                _ => Err(MetaError::Conflict),
            };
        }
    };
    ($st:expr, $req:expr, $owner:expr, $method:literal) => {
        if $st.replay($req, $owner, $method)?.is_some() {
            return Ok(());
        }
    };
}

impl MemoryStore {
    fn verify(&self, auth: &ServerAuth, roles: &[ServerRole], msg: &[u8]) -> R<()> {
        if roles.iter().any(|&r| {
            self.cfg
                .verifier
                .verify(auth.server_id, r, msg, &auth.signature)
        }) {
            Ok(())
        } else {
            Err(MetaError::Unauthorized)
        }
    }

    fn world_auth(
        &self,
        st: &State,
        auth: &WorldAuth,
        world: WorldId,
        msg: impl FnOnce() -> Vec<u8>,
    ) -> R<(AccountId, Option<u32>)> {
        let w = st.worlds.get(&world);
        match auth {
            WorldAuth::Member(s) => {
                let acc = st.session(s)?;
                let w = w.ok_or(MetaError::NotFound)?;
                if w.members.contains(&acc) {
                    Ok((acc, None))
                } else {
                    Err(MetaError::Unauthorized)
                }
            }
            WorldAuth::Server(a) => {
                self.verify(a, &[ServerRole::World], &msg())?;
                w.ok_or(MetaError::NotFound)?;
                Ok((0, Some(a.server_id)))
            }
        }
    }

    fn create_account(&self, st: &mut State, display_name: String, sandbox: bool) -> R<AccountId> {
        let rules = self.rules();
        let cat = &self.cfg.catalog;
        let kit = &rules.file.starter;
        let class = VehicleClass::of(&kit.vehicle_class);
        let class_def = cat.vehicles.get(&class).ok_or_else(|| {
            MetaError::Backend(format!("starter class {} missing", kit.vehicle_class))
        })?;
        let acc = st.id();
        st.accounts.insert(
            acc,
            AccountRow {
                display_name,
                sandbox,
                utilities: kit.utilities.iter().fold(0, |b, u| b | u.bit()),
                created_ms: self.cfg.clock.now_ms(),
                last_claim: None,
            },
        );
        let mut tx = self.tx(internal_req(1, acc), acc, None, "sign_in");
        let frame = st.create_item(
            &mut tx,
            acc,
            class_def.frame,
            Rarity::Common,
            vec![],
            None,
            ItemSource::Starter,
        );
        let vid = st.id();
        st.vehicles.insert(
            vid,
            VehicleRow {
                owner: acc,
                class,
                name: kit.vehicle_name.clone(),
                frame_item: frame,
                state: VehicleState::Ok,
                loaner: false,
                wreck_damage: BTreeMap::new(),
            },
        );
        tx.log(acc, AuditKind::Vehicle, None, Some(vid), None, 0);
        for (slot, key) in &kit.fitted {
            let id = st.create_item(
                &mut tx,
                acc,
                ArchetypeId::of(key),
                Rarity::Common,
                vec![],
                None,
                ItemSource::Starter,
            );
            st.items.get_mut(&id).expect("just made").equipped = Some((vid, MountSlot(*slot)));
        }
        for key in &kit.items {
            st.create_item(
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
            st.add_mat(&mut tx, acc, MaterialId::of(key), *n as i64);
        }
        for key in &kit.patterns {
            st.patterns
                .entry((acc, ArchetypeId::of(key)))
                .or_default()
                .unlocked = true;
        }
        // The loaner: no frame item, no parts, never broken down.
        let loaner = st.id();
        st.vehicles.insert(
            loaner,
            VehicleRow {
                owner: acc,
                class: VehicleClass::of(&rules.file.loaner_class),
                name: "Loaner".into(),
                frame_item: 0,
                state: VehicleState::Ok,
                loaner: true,
                wreck_damage: BTreeMap::new(),
            },
        );
        st.commit(tx, acc, "sign_in", Outcome::Unit);
        Ok(acc)
    }

    /// Validates drops and applies them; materials from solo claims pass
    /// the daily caps.
    #[allow(clippy::too_many_arguments)]
    fn apply_drops(
        &self,
        st: &mut State,
        tx: &mut Tx,
        acc: AccountId,
        drops: Vec<Drop>,
        source: ItemSource,
        solo_cap: Option<Rarity>,
        receipt: &mut GrantReceipt,
    ) -> R<()> {
        let rules = self.rules();
        let mut mats: BTreeMap<MaterialId, u64> = BTreeMap::new();
        for d in drops {
            match d {
                Drop::Item {
                    archetype,
                    rarity,
                    mut perks,
                    origin,
                } => {
                    if !self.cfg.catalog.archetypes.contains_key(&archetype) {
                        return Err(MetaError::Backend(
                            "roller produced an unknown archetype".into(),
                        ));
                    }
                    let rarity = solo_cap.map_or(rarity, |cap| rarity.min(cap));
                    if solo_cap.is_some() {
                        perks.truncate(rules.perk_columns[&rarity] as usize);
                    }
                    let id = st.create_item(tx, acc, archetype, rarity, perks, origin, source);
                    receipt.items.push(st.view(id));
                }
                Drop::Material { id, amount } => *mats.entry(id).or_default() += amount as u64,
            }
        }
        for (m, amount) in mats {
            self.grant_material(st, tx, acc, m, amount, solo_cap.is_some(), receipt)?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn grant_material(
        &self,
        st: &mut State,
        tx: &mut Tx,
        acc: AccountId,
        m: MaterialId,
        amount: u64,
        capped: bool,
        receipt: &mut GrantReceipt,
    ) -> R<()> {
        let mut grant = amount;
        if capped {
            let tier = *self
                .cfg
                .catalog
                .materials
                .get(&m)
                .ok_or(MetaError::NotFound)?;
            let cap = self.rules().daily_caps.get(&tier).copied().unwrap_or(0);
            let day = utc_day(tx.at_ms);
            let used = st.daily.entry((acc, day, tier)).or_default();
            grant = amount.min(cap.saturating_sub(*used));
            *used += grant;
            if grant < amount {
                receipt.refused.push((m, (amount - grant) as u32));
            }
        }
        if grant > 0 {
            st.add_mat(tx, acc, m, grant as i64);
            receipt.materials.push((m, grant as u32));
        }
        Ok(())
    }

    fn check_claim(&self, st: &State, acc: AccountId, c: &SoloRewardClaim, now: u64) -> R<()> {
        let rules = self.rules();
        if c.end_tick <= c.start_tick {
            return Err(MetaError::Implausible);
        }
        let row = &st.accounts[&acc];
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
        if wall < rules.file.min_wall_clock_ratio as f64 * t {
            return Err(MetaError::Implausible);
        }
        let margin = rules.file.plausibility_margin as f64;
        let mut per: BTreeMap<MaterialId, u64> = BTreeMap::new();
        for &(m, n) in &c.materials {
            if !self.cfg.catalog.materials.contains_key(&m) {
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
            if n as f64 > t / 60.0 * y * margin {
                return Err(MetaError::Implausible);
            }
        }
        let kills: u64 = c.items.iter().map(|i| i.count as u64).sum();
        if kills as f64 > t / 60.0 * rules.file.solo_item_claims_per_min as f64 * margin {
            return Err(MetaError::Implausible);
        }
        Ok(())
    }
}

#[async_trait]
impl MetaStore for MemoryStore {
    async fn sign_in(&self, cred: Credential) -> R<Session> {
        let mut st = self.lock();
        let acc = match cred {
            Credential::Sandbox { display_name } => {
                if !self.cfg.allow_sandbox {
                    return Err(MetaError::Unauthorized);
                }
                self.create_account(&mut st, display_name, true)?
            }
            Credential::Dev {
                subject,
                display_name,
            } => {
                let key = format!("dev:{subject}");
                match st.subjects.get(&key) {
                    Some(&a) => a,
                    None => {
                        let a = self.create_account(&mut st, display_name, false)?;
                        st.subjects.insert(key, a);
                        a
                    }
                }
            }
            Credential::Token(t) => {
                let key = format!("token:{t}");
                match st.subjects.get(&key) {
                    Some(&a) => a,
                    None => {
                        let a = self.create_account(&mut st, "Player".into(), false)?;
                        st.subjects.insert(key, a);
                        a
                    }
                }
            }
        };
        let n = st.id();
        let token = xxh3_128(&[self.seed(&[2, acc, n]).to_le_bytes(), n.to_le_bytes()].concat());
        st.sessions.insert(token, acc);
        Ok(Session {
            account: acc,
            token,
        })
    }

    async fn account(&self, s: &Session) -> R<AccountView> {
        let st = self.lock();
        let acc = st.session(s)?;
        let a = &st.accounts[&acc];
        Ok(AccountView {
            id: acc,
            display_name: a.display_name.clone(),
            sandbox: a.sandbox,
            utilities: a.utilities,
        })
    }

    async fn inventory(&self, s: &Session) -> R<Inventory> {
        let st = self.lock();
        let acc = st.session(s)?;
        Ok(Inventory {
            items: st
                .items
                .iter()
                .filter(|(_, i)| i.owner == acc)
                .map(|(id, _)| st.view(*id))
                .collect(),
            materials: st
                .materials
                .range((acc, MaterialId(0))..=(acc, MaterialId(u16::MAX)))
                .map(|(&(_, material), &amount)| MaterialStack { material, amount })
                .collect(),
            patterns: st
                .patterns
                .range((acc, ArchetypeId(0))..=(acc, ArchetypeId(u32::MAX)))
                .map(|(&(_, a), _)| st.pattern_view(acc, a))
                .collect(),
        })
    }

    fn subscribe_inventory(&self, s: &Session) -> R<BoxStream<'static, InventoryDelta>> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        let (tx, rx) = unbounded();
        st.subscribers.entry(acc).or_default().push(tx);
        Ok(Box::pin(rx))
    }

    async fn equip(
        &self,
        req: RequestId,
        s: &Session,
        vehicle: VehicleId,
        slot: MountSlot,
        item: ItemId,
    ) -> R<()> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        replay!(st, req, acc, "equip");
        let v = st.owned_vehicle(acc, vehicle)?;
        if v.loaner {
            return Err(MetaError::Locked);
        }
        if v.state != VehicleState::Ok {
            return Err(MetaError::Conflict);
        }
        let class = self
            .cfg
            .catalog
            .vehicles
            .get(&v.class)
            .ok_or(MetaError::NotFound)?;
        let kind = *class
            .slots
            .get(slot.0 as usize)
            .ok_or(MetaError::NotFound)?;
        let sandbox = st.accounts[&acc].sandbox;
        let it = st.owned_item(acc, item)?;
        let def = self
            .cfg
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
            st.commit(
                self.tx(req, acc, None, "equip"),
                acc,
                "equip",
                Outcome::Unit,
            );
            return Ok(());
        }
        if it.equipped.is_some() {
            return Err(MetaError::Conflict);
        }
        if it.rarity == Rarity::Exotic {
            let limit = match def.kind {
                ItemKind::Weapon => self.rules().file.exotic_weapons_per_vehicle,
                _ => self.rules().file.exotic_parts_per_vehicle,
            } as usize;
            let n = st
                .fitted(vehicle)
                .iter()
                .filter(|(sl, id)| {
                    let other = &st.items[id];
                    *sl != slot
                        && other.rarity == Rarity::Exotic
                        && self
                            .cfg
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
        let mut tx = self.tx(req, acc, None, "equip");
        if let Some(&(_, old)) = st.fitted(vehicle).iter().find(|(sl, _)| *sl == slot) {
            st.items.get_mut(&old).expect("fitted").equipped = None;
            st.touch_item(&mut tx, old);
        }
        st.items.get_mut(&item).expect("checked").equipped = Some((vehicle, slot));
        st.touch_item(&mut tx, item);
        st.commit(tx, acc, "equip", Outcome::Unit);
        Ok(())
    }

    async fn unequip(
        &self,
        req: RequestId,
        s: &Session,
        vehicle: VehicleId,
        slot: MountSlot,
    ) -> R<Option<ItemId>> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        replay!(st, req, acc, "unequip", Unequipped);
        let v = st.owned_vehicle(acc, vehicle)?;
        if v.state != VehicleState::Ok {
            return Err(MetaError::Conflict);
        }
        let mut tx = self.tx(req, acc, None, "unequip");
        let old = st
            .fitted(vehicle)
            .iter()
            .find(|(sl, _)| *sl == slot)
            .map(|x| x.1);
        if let Some(old) = old {
            st.items.get_mut(&old).expect("fitted").equipped = None;
            st.touch_item(&mut tx, old);
        }
        st.commit(tx, acc, "unequip", Outcome::Unequipped(old));
        Ok(old)
    }

    async fn select_perk(
        &self,
        req: RequestId,
        s: &Session,
        item: ItemId,
        column: u8,
        option: u8,
    ) -> R<()> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        replay!(st, req, acc, "select_perk");
        let it = st.owned_item(acc, item)?;
        let col = it
            .perks
            .iter()
            .position(|p| p.column == column)
            .ok_or(MetaError::NotFound)?;
        if option as usize >= it.perks[col].options.len() {
            return Err(MetaError::NotFound);
        }
        let mut tx = self.tx(req, acc, None, "select_perk");
        st.items.get_mut(&item).expect("checked").perks[col].selected = option;
        st.touch_item(&mut tx, item);
        st.commit(tx, acc, "select_perk", Outcome::Unit);
        Ok(())
    }

    async fn claim_solo_rewards(&self, s: &Session, claim: SoloRewardClaim) -> R<GrantReceipt> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        replay!(st, claim.request_id, acc, "claim_solo_rewards", Grant);
        let now = self.cfg.clock.now_ms();
        self.check_claim(&st, acc, &claim, now)?;
        let cap = self.rules().file.solo_max_rarity;
        let mut drops = vec![];
        let mut k = 0u64;
        for c in &claim.items {
            for _ in 0..c.count {
                let seed = self.seed(&[
                    3,
                    claim.request_id as u64,
                    (claim.request_id >> 64) as u64,
                    acc,
                    k,
                ]);
                k += 1;
                drops.extend(self.cfg.roller.roll(&RollRequest {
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
        drops.extend(
            claim
                .materials
                .iter()
                .map(|&(id, amount)| Drop::Material { id, amount }),
        );
        let mut tx = self.tx(claim.request_id, acc, None, "claim_solo_rewards");
        let mut receipt = GrantReceipt {
            account: acc,
            ..GrantReceipt::default()
        };
        // Validate everything the drops name before writing.
        for d in &drops {
            let known = match d {
                Drop::Material { id, .. } => self.cfg.catalog.materials.contains_key(id),
                Drop::Item { archetype, .. } => self.cfg.catalog.archetypes.contains_key(archetype),
            };
            if !known {
                return Err(MetaError::NotFound);
            }
        }
        self.apply_drops(
            &mut st,
            &mut tx,
            acc,
            drops,
            ItemSource::Drop,
            Some(cap),
            &mut receipt,
        )?;
        st.accounts.get_mut(&acc).expect("signed in").last_claim = Some((claim.end_tick, now));
        st.commit(
            tx,
            acc,
            "claim_solo_rewards",
            Outcome::Grant(receipt.clone()),
        );
        Ok(receipt)
    }

    async fn grant_loot(
        &self,
        auth: &ServerAuth,
        report: MatchResultReport,
    ) -> R<Vec<GrantReceipt>> {
        self.verify(auth, &[ServerRole::Activity], &signing::grant_loot(&report))?;
        let mut st = self.lock();
        let req = internal_req(4, report.match_id);
        replay!(st, req, 0, "grant_loot", Grants);
        for p in &report.players {
            let a = st.accounts.get(&p.account).ok_or(MetaError::NotFound)?;
            if a.sandbox {
                return Err(MetaError::Unauthorized);
            }
        }
        let mut rolls = vec![];
        for p in &report.players {
            let pity = st
                .pity
                .get(&(p.account, report.activity))
                .copied()
                .unwrap_or(0);
            let drops = self.cfg.roller.roll(&RollRequest {
                source: report.source,
                account: p.account,
                seed: self.seed(&[4, report.match_id, p.account]),
                contribution: p.contribution,
                max_rarity: Rarity::Exotic,
                pity_runs: pity,
                origin: report.origin,
            });
            for d in &drops {
                match d {
                    Drop::Item { archetype, .. }
                        if !self.cfg.catalog.archetypes.contains_key(archetype) =>
                    {
                        return Err(MetaError::Backend(
                            "roller produced an unknown archetype".into(),
                        ));
                    }
                    Drop::Material { id, .. } if !self.cfg.catalog.materials.contains_key(id) => {
                        return Err(MetaError::Backend(
                            "roller produced an unknown material".into(),
                        ));
                    }
                    _ => {}
                }
            }
            rolls.push((p.account, drops));
        }
        let mut tx = self.tx(req, 0, Some(auth.server_id), "grant_loot");
        let mut receipts = vec![];
        for (acc, drops) in rolls {
            let legendary = drops
                .iter()
                .any(|d| matches!(d, Drop::Item { rarity, .. } if *rarity >= Rarity::Legendary));
            let mut r = GrantReceipt {
                account: acc,
                ..GrantReceipt::default()
            };
            self.apply_drops(&mut st, &mut tx, acc, drops, ItemSource::Drop, None, &mut r)?;
            let pity = st.pity.entry((acc, report.activity)).or_default();
            *pity = if legendary { 0 } else { pity.saturating_add(1) };
            receipts.push(r);
        }
        st.commit(tx, 0, "grant_loot", Outcome::Grants(receipts.clone()));
        Ok(receipts)
    }

    async fn craft(&self, s: &Session, req: CraftRequest) -> R<ItemId> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        replay!(st, req.request_id, acc, "craft", Item);
        let rules = self.rules();
        let def = self
            .cfg
            .catalog
            .archetypes
            .get(&req.archetype)
            .ok_or(MetaError::NotFound)?;
        let gate = rules.craft_gate.get(&req.rarity).ok_or(MetaError::Locked)?;
        if st.accounts[&acc].utilities & gate.bit() == 0 {
            return Err(MetaError::Locked);
        }
        let pattern = st
            .patterns
            .get(&(acc, req.archetype))
            .filter(|p| p.unlocked)
            .ok_or(MetaError::Locked)?;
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
        if chosen.values().any(|p| !pattern.perks.contains(p)) {
            return Err(MetaError::Locked);
        }
        let cost = rules.craft_cost(def, req.rarity);
        if !st.has(acc, &cost) {
            return Err(MetaError::InsufficientMaterials);
        }
        let mut tx = self.tx(req.request_id, acc, None, "craft");
        for &(m, n) in &cost {
            st.add_mat(&mut tx, acc, m, -(n as i64));
        }
        let perks = chosen
            .into_iter()
            .map(|(column, p)| PerkSlotRoll {
                column,
                options: [p].into_iter().collect(),
                selected: 0,
            })
            .collect();
        let id = st.create_item(
            &mut tx,
            acc,
            req.archetype,
            req.rarity,
            perks,
            None,
            ItemSource::Craft,
        );
        st.commit(tx, acc, "craft", Outcome::Item(id));
        Ok(id)
    }

    async fn dismantle(&self, req: RequestId, s: &Session, item: ItemId) -> R<DismantleReceipt> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        replay!(st, req, acc, "dismantle", Dismantle);
        let it = st.owned_item(acc, item)?;
        let in_use = st
            .vehicles
            .values()
            .any(|v| v.frame_item == item && v.state != VehicleState::BrokenDown);
        if it.equipped.is_some() || in_use {
            return Err(MetaError::Locked);
        }
        let rules = self.rules();
        let def = self
            .cfg
            .catalog
            .archetypes
            .get(&it.archetype)
            .ok_or(MetaError::NotFound)?;
        let scale = rules.file.dismantle_return as f64 * it.condition as f64 / 1000.0;
        let back: Vec<_> = rules
            .craft_cost(def, it.rarity)
            .into_iter()
            .map(|(m, n)| (m, (n as f64 * scale).floor() as u32))
            .filter(|&(_, n)| n > 0)
            .collect();
        let archetype = it.archetype;
        let perks: Vec<PerkId> = it
            .perks
            .iter()
            .flat_map(|p| p.options.iter().copied())
            .collect();
        let mut tx = self.tx(req, acc, None, "dismantle");
        for &(m, n) in &back {
            st.add_mat(&mut tx, acc, m, n as i64);
        }
        st.destroy_item(&mut tx, item);
        let need = rules.file.pattern_dismantles;
        let p = st.patterns.entry((acc, archetype)).or_default();
        p.dismantle_count += 1;
        p.perks.extend(perks);
        p.unlocked |= p.dismantle_count >= need;
        let pattern = st.pattern_view(acc, archetype);
        tx.deltas
            .push((acc, InventoryDelta::Pattern(pattern.clone())));
        let r = DismantleReceipt {
            materials: back,
            pattern,
        };
        st.commit(tx, acc, "dismantle", Outcome::Dismantle(r.clone()));
        Ok(r)
    }

    async fn tune(&self, req: RequestId, s: &Session, item: ItemId, stat: StatId) -> R<u8> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        replay!(st, req, acc, "tune", Level);
        let rules = self.rules();
        let it = st.owned_item(acc, item)?;
        let cap = rules.tuning_cap[&it.rarity];
        if cap == 0 {
            return Err(MetaError::CapExceeded);
        }
        let def = self
            .cfg
            .catalog
            .archetypes
            .get(&it.archetype)
            .ok_or(MetaError::NotFound)?;
        if !def.tunable.contains(&stat) {
            return Err(MetaError::NotFound);
        }
        let level = it.tuning.get(&stat).copied().unwrap_or(0) + 1;
        if level > cap {
            return Err(MetaError::CapExceeded);
        }
        let per = rules.tune_cost.get(&it.rarity).copied().unwrap_or(0);
        let m = *def
            .tier_material
            .get(&it.rarity)
            .ok_or(MetaError::NotFound)?;
        let cost = [(m, level as u32 * per)];
        if !st.has(acc, &cost) {
            return Err(MetaError::InsufficientMaterials);
        }
        let mut tx = self.tx(req, acc, None, "tune");
        st.add_mat(&mut tx, acc, m, -(cost[0].1 as i64));
        st.items
            .get_mut(&item)
            .expect("checked")
            .tuning
            .insert(stat, level);
        st.touch_item(&mut tx, item);
        st.commit(tx, acc, "tune", Outcome::Level(level));
        Ok(level)
    }

    async fn repair(&self, req: RequestId, s: &Session, item: ItemId) -> R<u16> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        replay!(st, req, acc, "repair", Condition);
        let rules = self.rules();
        let it = st.owned_item(acc, item)?;
        let def = self
            .cfg
            .catalog
            .archetypes
            .get(&it.archetype)
            .ok_or(MetaError::NotFound)?;
        let missing = (1000 - it.condition.min(1000)) as f64 / 1000.0;
        let cost: Vec<_> = rules
            .craft_cost(def, it.rarity)
            .into_iter()
            .map(|(m, n)| {
                (
                    m,
                    (missing * rules.repair_fraction as f64 * n as f64).ceil() as u32,
                )
            })
            .filter(|&(_, n)| n > 0)
            .collect();
        if !st.has(acc, &cost) {
            return Err(MetaError::InsufficientMaterials);
        }
        let mut tx = self.tx(req, acc, None, "repair");
        for &(m, n) in &cost {
            st.add_mat(&mut tx, acc, m, -(n as i64));
        }
        st.items.get_mut(&item).expect("checked").condition = 1000;
        st.touch_item(&mut tx, item);
        st.commit(tx, acc, "repair", Outcome::Condition(1000));
        Ok(1000)
    }

    async fn garage(&self, s: &Session) -> R<Vec<VehicleView>> {
        let st = self.lock();
        let acc = st.session(s)?;
        let mine: Vec<_> = st.vehicles.iter().filter(|(_, v)| v.owner == acc).collect();
        let drivable = mine
            .iter()
            .any(|(_, v)| !v.loaner && v.state == VehicleState::Ok);
        Ok(mine
            .into_iter()
            .filter(|(_, v)| !v.loaner || !drivable)
            .map(|(id, _)| st.vehicle_view(*id))
            .collect())
    }

    async fn rename_vehicle(
        &self,
        req: RequestId,
        s: &Session,
        vehicle: VehicleId,
        name: String,
    ) -> R<()> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        replay!(st, req, acc, "rename_vehicle");
        let v = st.owned_vehicle(acc, vehicle)?;
        if v.loaner {
            return Err(MetaError::Locked);
        }
        if name.trim().is_empty() || name.chars().count() > 32 {
            return Err(MetaError::Conflict);
        }
        let mut tx = self.tx(req, acc, None, "rename_vehicle");
        st.vehicles.get_mut(&vehicle).expect("checked").name = name;
        tx.log(acc, AuditKind::Vehicle, None, Some(vehicle), None, 0);
        st.commit(tx, acc, "rename_vehicle", Outcome::Unit);
        Ok(())
    }

    async fn record_wreck(
        &self,
        req: RequestId,
        auth: &WreckAuthority,
        vehicle: VehicleId,
        damage: Vec<(ItemId, u16)>,
    ) -> R<()> {
        let mut st = self.lock();
        let (actor, server) = match auth {
            WreckAuthority::Solo(s) => (st.session(s)?, None),
            WreckAuthority::Server(a) => {
                self.verify(
                    a,
                    &[ServerRole::Activity, ServerRole::World],
                    &signing::record_wreck(req, vehicle, &damage),
                )?;
                (0, Some(a.server_id))
            }
        };
        let v = st.vehicles.get(&vehicle).ok_or(MetaError::NotFound)?;
        if server.is_none() && v.owner != actor {
            return Err(MetaError::Unauthorized);
        }
        let owner = v.owner;
        replay!(st, req, owner, "record_wreck");
        if v.loaner {
            return Err(MetaError::Locked);
        }
        if v.state != VehicleState::Ok {
            return Err(MetaError::Conflict);
        }
        let fitted: BTreeSet<ItemId> = st.fitted(vehicle).into_iter().map(|x| x.1).collect();
        let mut tx = self.tx(req, actor, server, "record_wreck");
        let v = st.vehicles.get_mut(&vehicle).expect("checked");
        // Damage only ever lowers condition, and only on fitted parts.
        for (item, d) in damage {
            if fitted.contains(&item) {
                let e = v.wreck_damage.entry(item).or_default();
                *e = (*e).max(d.min(1000));
            }
        }
        v.state = VehicleState::Wrecked;
        tx.log(owner, AuditKind::Vehicle, None, Some(vehicle), None, 0);
        st.commit(tx, owner, "record_wreck", Outcome::Unit);
        Ok(())
    }

    async fn break_down(
        &self,
        req: RequestId,
        s: &Session,
        vehicle: VehicleId,
    ) -> R<BreakdownReceipt> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        replay!(st, req, acc, "break_down", Breakdown);
        let v = st.owned_vehicle(acc, vehicle)?;
        if v.loaner {
            return Err(MetaError::Locked);
        }
        if v.state != VehicleState::Wrecked {
            return Err(MetaError::Conflict);
        }
        let rules = self.rules();
        let frame = v.frame_item;
        let damage = v.wreck_damage.clone();
        let scrap: u32 = match st.items.get(&frame) {
            Some(f) => {
                let def = self
                    .cfg
                    .catalog
                    .archetypes
                    .get(&f.archetype)
                    .ok_or(MetaError::NotFound)?;
                let total: u32 = rules.craft_cost(def, f.rarity).iter().map(|x| x.1).sum();
                (total as f64 * rules.file.frame_scrap_fraction as f64).floor() as u32
            }
            None => 0,
        };
        let mut tx = self.tx(req, acc, None, "break_down");
        let mut items = vec![];
        for (_, id) in st.fitted(vehicle) {
            let d = damage
                .get(&id)
                .copied()
                .unwrap_or(0)
                .max(rules.file.min_wreck_damage);
            let it = st.items.get_mut(&id).expect("fitted");
            it.condition = it.condition.saturating_sub(d);
            it.equipped = None;
            st.touch_item(&mut tx, id);
            items.push(st.view(id));
        }
        st.destroy_item(&mut tx, frame);
        let mut materials = vec![];
        if scrap > 0 {
            st.add_mat(&mut tx, acc, rules.scrap, scrap as i64);
            materials.push((rules.scrap, scrap));
        }
        st.vehicles.get_mut(&vehicle).expect("checked").state = VehicleState::BrokenDown;
        tx.log(acc, AuditKind::Vehicle, None, Some(vehicle), None, 0);
        let r = BreakdownReceipt { items, materials };
        st.commit(tx, acc, "break_down", Outcome::Breakdown(r.clone()));
        Ok(r)
    }

    async fn contribute(
        &self,
        req: RequestId,
        s: &Session,
        project: ProjectId,
        mats: Vec<(MaterialId, u32)>,
    ) -> R<ProjectProgress> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        replay!(st, req, acc, "contribute", Progress);
        let def = self
            .cfg
            .catalog
            .projects
            .get(&project)
            .ok_or(MetaError::NotFound)?;
        let have = st
            .projects
            .get(&(acc, project))
            .cloned()
            .unwrap_or_default();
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
        if !st.has(acc, &take) {
            return Err(MetaError::InsufficientMaterials);
        }
        let mut tx = self.tx(req, acc, None, "contribute");
        let mut have = have;
        for &(m, n) in &take {
            st.add_mat(&mut tx, acc, m, -(n as i64));
            *have.entry(m).or_default() += n as u64;
        }
        let finished = done(&have);
        if finished {
            let bits = def.unlocks.iter().fold(0, |b, u| b | u.bit());
            st.accounts.get_mut(&acc).expect("signed in").utilities |= bits;
        }
        let p = ProjectProgress {
            project,
            materials_in: have.iter().map(|(m, n)| (*m, *n)).collect(),
            done: finished,
        };
        st.projects.insert((acc, project), have);
        st.commit(tx, acc, "contribute", Outcome::Progress(p.clone()));
        Ok(p)
    }

    async fn create_world(
        &self,
        req: RequestId,
        s: &Session,
        _seed: u64,
        _settings: WorldSettings,
    ) -> R<WorldId> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        replay!(st, req, acc, "create_world", World);
        let id = st.id();
        st.worlds.insert(
            id,
            WorldRow {
                owner: acc,
                members: vec![acc],
            },
        );
        let tx = self.tx(req, acc, None, "create_world");
        st.commit(tx, acc, "create_world", Outcome::World(id));
        Ok(id)
    }

    async fn append_edits(
        &self,
        req: RequestId,
        auth: &WorldAuth,
        world: WorldId,
        chunk: ChunkCoord,
        from_seq: u32,
        edits: Vec<EditOp>,
    ) -> R<u32> {
        let mut st = self.lock();
        let (actor, server) = self.world_auth(&st, auth, world, || {
            signing::append_edits(req, world, chunk, from_seq, &edits)
        })?;
        let owner = st.worlds[&world].owner;
        replay!(st, req, owner, "append_edits", Seq);
        let log = st.chunks.entry((world, chunk)).or_default();
        if from_seq as usize != log.edits.len() {
            return Err(MetaError::Conflict);
        }
        log.edits.extend(edits);
        let next = log.edits.len() as u32;
        let tx = self.tx(req, actor, server, "append_edits");
        st.commit(tx, owner, "append_edits", Outcome::Seq(next));
        Ok(next)
    }

    async fn edits_since(
        &self,
        auth: &WorldAuth,
        world: WorldId,
        chunk: ChunkCoord,
        seq: u32,
    ) -> R<ChunkEdits> {
        let st = self.lock();
        self.world_auth(&st, auth, world, || signing::edits_since(world, chunk, seq))?;
        let Some(log) = st.chunks.get(&(world, chunk)) else {
            return Ok(ChunkEdits::default());
        };
        let from = log
            .snapshot
            .as_ref()
            .map_or(seq, |s| seq.max(s.upto_seq + 1));
        Ok(ChunkEdits {
            snapshot: log.snapshot.clone(),
            edits: log
                .edits
                .iter()
                .enumerate()
                .skip(from as usize)
                .map(|(i, e)| (i as u32, *e))
                .collect(),
            next_seq: log.edits.len() as u32,
        })
    }

    async fn put_snapshot(
        &self,
        req: RequestId,
        auth: &WorldAuth,
        world: WorldId,
        chunk: ChunkCoord,
        upto_seq: u32,
        object_key: String,
    ) -> R<()> {
        let mut st = self.lock();
        let (actor, server) = self.world_auth(&st, auth, world, || {
            signing::put_snapshot(req, world, chunk, upto_seq, &object_key)
        })?;
        let owner = st.worlds[&world].owner;
        replay!(st, req, owner, "put_snapshot");
        let log = st.chunks.entry((world, chunk)).or_default();
        if upto_seq as usize >= log.edits.len()
            || log
                .snapshot
                .as_ref()
                .is_some_and(|s| s.upto_seq >= upto_seq)
        {
            return Err(MetaError::Conflict);
        }
        log.snapshot = Some(SnapshotRef {
            upto_seq,
            object_key,
        });
        let tx = self.tx(req, actor, server, "put_snapshot");
        st.commit(tx, owner, "put_snapshot", Outcome::Unit);
        Ok(())
    }

    async fn enqueue(
        &self,
        req: RequestId,
        s: &Session,
        activity: ActivityId,
        vehicle: VehicleId,
    ) -> R<QueueTicket> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        replay!(st, req, acc, "enqueue", Ticket);
        if st.owned_vehicle(acc, vehicle)?.state != VehicleState::Ok || st.queue.contains_key(&acc)
        {
            return Err(MetaError::Conflict);
        }
        let t = QueueTicket {
            ticket: st.id(),
            activity,
            vehicle,
        };
        st.queue.insert(acc, t);
        let tx = self.tx(req, acc, None, "enqueue");
        st.commit(tx, acc, "enqueue", Outcome::Ticket(t));
        Ok(t)
    }

    async fn dequeue(&self, req: RequestId, s: &Session) -> R<()> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        replay!(st, req, acc, "dequeue");
        st.queue.remove(&acc).ok_or(MetaError::NotFound)?;
        let tx = self.tx(req, acc, None, "dequeue");
        st.commit(tx, acc, "dequeue", Outcome::Unit);
        Ok(())
    }
}
