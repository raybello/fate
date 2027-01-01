//! `fate-meta-memory`: an in-memory, deterministic [`MetaStore`] (FATE-42).
//!
//! It backs the tests, sandbox mode and the balance simulator. The rules
//! are `fate_meta::engine`, the same code the SpacetimeDB module runs; this
//! crate only stores rows in ordered maps behind one mutex, issues sessions
//! and pushes subscription deltas. Every roll is seeded from the store seed
//! and the request, so a run replays exactly.
//!
//! It is the only backend that accepts [`Credential::Sandbox`].

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use async_trait::async_trait;
use fate_meta::engine::{
    AccountRow, Actor, Db, Engine, ItemRow, PatternRow, StoredRequest, VehicleRow, WorldRow,
};
use fate_meta::*;
use futures_channel::mpsc::{UnboundedSender, unbounded};
use xxhash_rust::xxh3::{xxh3_64, xxh3_128};

pub mod persist;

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

/// The rows, in ordered maps so iteration is deterministic.
struct Tables {
    clock: Arc<dyn Clock>,
    /// While replaying a journal: the time each call was made at.
    clock_override: Option<u64>,
    next_id: u64,
    accounts: BTreeMap<AccountId, AccountRow>,
    items: BTreeMap<ItemId, ItemRow>,
    materials: BTreeMap<(AccountId, MaterialId), u64>,
    daily: BTreeMap<(AccountId, u32, Rarity), u64>,
    patterns: BTreeMap<(AccountId, ArchetypeId), PatternRow>,
    vehicles: BTreeMap<VehicleId, VehicleRow>,
    pity: BTreeMap<(AccountId, ActivityId), u16>,
    mmr: BTreeMap<(AccountId, ActivityId), i32>,
    match_results: BTreeMap<(u64, AccountId), MatchResultRow>,
    link_secrets: BTreeMap<[u8; 16], (AccountId, u64)>,
    account_links: BTreeMap<(String, String), AccountId>,
    projects: BTreeMap<(AccountId, ProjectId), Vec<(MaterialId, u64)>>,
    worlds: BTreeMap<WorldId, WorldRow>,
    edits: BTreeMap<(WorldId, ChunkCoord), Vec<EditRecord>>,
    snapshots: BTreeMap<(WorldId, ChunkCoord), SnapshotRef>,
    tickets: BTreeMap<AccountId, QueueEntry>,
    seats: BTreeMap<AccountId, Seat>,
    matches: BTreeMap<u64, MatchRow>,
    requests: BTreeMap<RequestId, StoredRequest>,
    audit: Vec<AuditRow>,
    subscribers: BTreeMap<AccountId, Vec<UnboundedSender<InventoryDelta>>>,
}

struct State {
    t: Tables,
    subjects: BTreeMap<String, AccountId>,
    sessions: BTreeMap<u128, AccountId>,
    /// Sessions made so far, for their tokens. Not the tables' id counter:
    /// a sign-in must not move the ids rows get, or a journal replayed
    /// after a restart (which signs in again) would give its rows other
    /// ids than they had (FATE-136).
    session_seq: u64,
}

impl Db for Tables {
    fn now_ms(&self) -> u64 {
        self.clock_override.unwrap_or_else(|| self.clock.now_ms())
    }
    fn next_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
    fn account(&self, id: AccountId) -> Option<AccountRow> {
        self.accounts.get(&id).cloned()
    }
    fn put_account(&mut self, id: AccountId, row: AccountRow) {
        self.accounts.insert(id, row);
    }
    fn item(&self, id: ItemId) -> Option<ItemRow> {
        self.items.get(&id).cloned()
    }
    fn put_item(&mut self, id: ItemId, row: ItemRow) {
        self.items.insert(id, row);
    }
    fn delete_item(&mut self, id: ItemId) {
        self.items.remove(&id);
    }
    fn items_of(&self, owner: AccountId) -> Vec<(ItemId, ItemRow)> {
        self.items
            .iter()
            .filter(|(_, r)| r.owner == owner)
            .map(|(k, v)| (*k, v.clone()))
            .collect()
    }
    fn items_on(&self, vehicle: VehicleId) -> Vec<(ItemId, ItemRow)> {
        self.items
            .iter()
            .filter(|(_, r)| r.equipped.is_some_and(|e| e.0 == vehicle))
            .map(|(k, v)| (*k, v.clone()))
            .collect()
    }
    fn material(&self, owner: AccountId, m: MaterialId) -> u64 {
        self.materials.get(&(owner, m)).copied().unwrap_or(0)
    }
    fn set_material(&mut self, owner: AccountId, m: MaterialId, amount: u64) {
        if amount == 0 {
            self.materials.remove(&(owner, m));
        } else {
            self.materials.insert((owner, m), amount);
        }
    }
    fn materials_of(&self, owner: AccountId) -> Vec<MaterialStack> {
        self.materials
            .range((owner, MaterialId(0))..=(owner, MaterialId(u16::MAX)))
            .map(|(&(_, material), &amount)| MaterialStack { material, amount })
            .collect()
    }
    fn daily(&self, owner: AccountId, day: u32, tier: Rarity) -> u64 {
        self.daily.get(&(owner, day, tier)).copied().unwrap_or(0)
    }
    fn set_daily(&mut self, owner: AccountId, day: u32, tier: Rarity, amount: u64) {
        self.daily.insert((owner, day, tier), amount);
    }
    fn pattern(&self, owner: AccountId, a: ArchetypeId) -> Option<PatternRow> {
        self.patterns.get(&(owner, a)).cloned()
    }
    fn put_pattern(&mut self, owner: AccountId, a: ArchetypeId, row: PatternRow) {
        self.patterns.insert((owner, a), row);
    }
    fn patterns_of(&self, owner: AccountId) -> Vec<(ArchetypeId, PatternRow)> {
        self.patterns
            .range((owner, ArchetypeId(0))..=(owner, ArchetypeId(u32::MAX)))
            .map(|(&(_, a), p)| (a, p.clone()))
            .collect()
    }
    fn vehicle(&self, id: VehicleId) -> Option<VehicleRow> {
        self.vehicles.get(&id).cloned()
    }
    fn put_vehicle(&mut self, id: VehicleId, row: VehicleRow) {
        self.vehicles.insert(id, row);
    }
    fn vehicles_of(&self, owner: AccountId) -> Vec<(VehicleId, VehicleRow)> {
        self.vehicles
            .iter()
            .filter(|(_, v)| v.owner == owner)
            .map(|(k, v)| (*k, v.clone()))
            .collect()
    }
    fn mmr(&self, owner: AccountId, activity: ActivityId) -> Option<i32> {
        self.mmr.get(&(owner, activity)).copied()
    }
    fn set_mmr(&mut self, owner: AccountId, activity: ActivityId, mmr: i32) {
        self.mmr.insert((owner, activity), mmr);
    }
    fn match_result(&self, match_id: u64, owner: AccountId) -> Option<MatchResultRow> {
        self.match_results.get(&(match_id, owner)).cloned()
    }
    fn put_match_result(&mut self, row: MatchResultRow) {
        self.match_results
            .insert((row.match_id, row.line.account), row);
    }
    fn link_secret(&self, secret: &[u8; 16]) -> Option<(AccountId, u64)> {
        self.link_secrets.get(secret).copied()
    }
    fn set_link_secret(&mut self, secret: [u8; 16], link: Option<(AccountId, u64)>) {
        match link {
            Some(l) => self.link_secrets.insert(secret, l),
            None => self.link_secrets.remove(&secret),
        };
    }
    fn account_link(&self, issuer: &str, subject: &str) -> Option<AccountId> {
        self.account_links
            .get(&(issuer.to_string(), subject.to_string()))
            .copied()
    }
    fn put_account_link(&mut self, issuer: &str, subject: &str, account: AccountId) {
        self.account_links
            .insert((issuer.to_string(), subject.to_string()), account);
    }
    fn pity(&self, owner: AccountId, activity: ActivityId) -> u16 {
        self.pity.get(&(owner, activity)).copied().unwrap_or(0)
    }
    fn set_pity(&mut self, owner: AccountId, activity: ActivityId, runs: u16) {
        self.pity.insert((owner, activity), runs);
    }
    fn project(&self, owner: AccountId, p: ProjectId) -> Vec<(MaterialId, u64)> {
        self.projects.get(&(owner, p)).cloned().unwrap_or_default()
    }
    fn put_project(&mut self, owner: AccountId, p: ProjectId, mats: Vec<(MaterialId, u64)>) {
        self.projects.insert((owner, p), mats);
    }
    fn world(&self, id: WorldId) -> Option<WorldRow> {
        self.worlds.get(&id).cloned()
    }
    fn put_world(&mut self, id: WorldId, row: WorldRow) {
        self.worlds.insert(id, row);
    }
    fn chunks(&self, w: WorldId) -> Vec<ChunkCoord> {
        let lo = |m: i32| ChunkCoord { x: m, y: m, z: m };
        let mut out: Vec<ChunkCoord> = self
            .edits
            .range((w, lo(i32::MIN))..=(w, lo(i32::MAX)))
            .filter(|(_, e)| !e.is_empty())
            .map(|(k, _)| k.1)
            .chain(
                self.snapshots
                    .range((w, lo(i32::MIN))..=(w, lo(i32::MAX)))
                    .map(|(k, _)| k.1),
            )
            .collect();
        out.sort();
        out.dedup();
        out
    }
    fn chunk_len(&self, w: WorldId, c: ChunkCoord) -> u32 {
        self.edits.get(&(w, c)).map_or(0, |e| e.len() as u32)
    }
    fn append_edits(&mut self, w: WorldId, c: ChunkCoord, _from: u32, edits: &[EditRecord]) {
        self.edits
            .entry((w, c))
            .or_default()
            .extend_from_slice(edits);
    }
    fn edits_from(&self, w: WorldId, c: ChunkCoord, from: u32) -> Vec<(u32, EditRecord)> {
        self.edits.get(&(w, c)).map_or(vec![], |e| {
            e.iter()
                .enumerate()
                .skip(from as usize)
                .map(|(i, op)| (i as u32, *op))
                .collect()
        })
    }
    fn snapshot(&self, w: WorldId, c: ChunkCoord) -> Option<SnapshotRef> {
        self.snapshots.get(&(w, c)).cloned()
    }
    fn put_snapshot(&mut self, w: WorldId, c: ChunkCoord, s: SnapshotRef) {
        self.snapshots.insert((w, c), s);
    }
    fn ticket(&self, owner: AccountId) -> Option<QueueEntry> {
        self.tickets.get(&owner).copied()
    }
    fn set_ticket(&mut self, owner: AccountId, t: Option<QueueEntry>) {
        match t {
            Some(t) => self.tickets.insert(owner, t),
            None => self.tickets.remove(&owner),
        };
    }
    fn queue(&self) -> Vec<(AccountId, QueueEntry)> {
        let mut v: Vec<_> = self.tickets.iter().map(|(a, t)| (*a, *t)).collect();
        v.sort_by_key(|(_, t)| t.ticket);
        v
    }
    fn seat(&self, owner: AccountId) -> Option<Seat> {
        self.seats.get(&owner).cloned()
    }
    fn set_seat(&mut self, owner: AccountId, s: Option<Seat>) {
        match s {
            Some(s) => self.seats.insert(owner, s),
            None => self.seats.remove(&owner),
        };
    }
    fn match_row(&self, id: u64) -> Option<MatchRow> {
        self.matches.get(&id).cloned()
    }
    fn open_matches(&self) -> Vec<(u64, MatchRow)> {
        self.matches
            .iter()
            .filter(|(_, m)| m.state != MatchState::Closed)
            .map(|(id, m)| (*id, m.clone()))
            .collect()
    }
    fn put_match(&mut self, id: u64, row: MatchRow) {
        self.matches.insert(id, row);
    }
    fn request(&self, req: RequestId) -> Option<StoredRequest> {
        self.requests.get(&req).cloned()
    }
    fn put_request(&mut self, req: RequestId, r: StoredRequest) {
        self.requests.insert(req, r);
    }
    fn audit(&mut self, mut row: AuditRow) {
        row.id = self.audit.len() as u64 + 1;
        self.audit.push(row);
    }
    fn audit_rows(&self, owner: Option<AccountId>, since_ms: u64) -> Vec<AuditRow> {
        self.audit
            .iter()
            .filter(|r| r.at_ms >= since_ms && owner.is_none_or(|o| r.owner == o))
            .cloned()
            .collect()
    }
    fn audit_of(&self, req: RequestId) -> Vec<AuditRow> {
        self.audit
            .iter()
            .filter(|r| r.request_id == req)
            .cloned()
            .collect()
    }
    fn all_items(&self) -> Vec<ItemId> {
        self.items.keys().copied().collect()
    }
    fn all_stacks(&self) -> Vec<((AccountId, MaterialId), u64)> {
        self.materials.iter().map(|(k, v)| (*k, *v)).collect()
    }
    fn delta(&mut self, owner: AccountId, d: InventoryDelta) {
        if let Some(subs) = self.subscribers.get_mut(&owner) {
            subs.retain(|s| s.unbounded_send(d.clone()).is_ok());
        }
    }
}

/// The in-memory store.
pub struct MemoryStore {
    engine: Engine,
    seed: u64,
    allow_sandbox: bool,
    state: Mutex<State>,
}

type R<T> = Result<T, MetaError>;

impl MemoryStore {
    /// A fresh session for `acc`.
    fn mint(&self, st: &mut State, acc: AccountId) -> Session {
        st.session_seq += 1;
        let n = st.session_seq;
        let mut b = self.seed.to_le_bytes().to_vec();
        b.extend_from_slice(&[2u64, acc, n].map(u64::to_le_bytes).concat());
        let token = xxh3_128(&[xxh3_64(&b).to_le_bytes(), n.to_le_bytes()].concat());
        st.sessions.insert(token, acc);
        Session {
            account: acc,
            token,
        }
    }

    /// Builds a store.
    pub fn new(cfg: MemoryConfig) -> Self {
        let t = Tables {
            clock: cfg.clock,
            clock_override: None,
            next_id: 1,
            accounts: BTreeMap::new(),
            items: BTreeMap::new(),
            materials: BTreeMap::new(),
            daily: BTreeMap::new(),
            patterns: BTreeMap::new(),
            vehicles: BTreeMap::new(),
            pity: BTreeMap::new(),
            mmr: BTreeMap::new(),
            match_results: BTreeMap::new(),
            link_secrets: BTreeMap::new(),
            account_links: BTreeMap::new(),
            projects: BTreeMap::new(),
            worlds: BTreeMap::new(),
            edits: BTreeMap::new(),
            snapshots: BTreeMap::new(),
            tickets: BTreeMap::new(),
            seats: BTreeMap::new(),
            matches: BTreeMap::new(),
            requests: BTreeMap::new(),
            audit: vec![],
            subscribers: BTreeMap::new(),
        };
        Self {
            engine: Engine {
                rules: cfg.rules,
                catalog: cfg.catalog,
                roller: cfg.roller,
                verifier: cfg.verifier,
                seed: cfg.seed,
            },
            seed: cfg.seed,
            allow_sandbox: cfg.allow_sandbox,
            state: Mutex::new(State {
                t,
                subjects: BTreeMap::new(),
                sessions: BTreeMap::new(),
                session_seq: 0,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // Calls validate before they write, so a panic mid-call leaves no
        // half-applied change behind.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Every audit row, oldest first (FATE-48's admin tools read these).
    pub fn audit_log(&self) -> Vec<AuditRow> {
        self.lock().t.audit.clone()
    }

    /// Checks 07a §6's dupe-scan invariants: every item has exactly one
    /// creating row and no destroying row, every material stack equals the
    /// sum of its deltas, and no `(request_id, seq)` repeats.
    pub fn check_invariants(&self) -> Result<(), String> {
        match self
            .engine
            .admin_dupe_scan(&self.lock().t)
            .into_iter()
            .next()
        {
            Some(v) => Err(v),
            None => Ok(()),
        }
    }
}

impl State {
    fn session(&self, s: &Session) -> R<AccountId> {
        match self.sessions.get(&s.token) {
            Some(&a) if a == s.account => Ok(a),
            _ => Err(MetaError::Unauthorized),
        }
    }
}

fn actor<'a>(st: &State, w: &'a WorldAuth) -> R<Actor<'a>> {
    Ok(match w {
        WorldAuth::Member(s) => Actor::Player(st.session(s)?),
        WorldAuth::Server(a) => Actor::Server(a),
    })
}

#[async_trait]
impl MetaAdmin for MemoryStore {
    async fn audit(&self, account: Option<AccountId>, since_ms: u64) -> R<Vec<AuditRow>> {
        Ok(self.engine.admin_audit(&self.lock().t, account, since_ms))
    }
    async fn revert(&self, request_id: RequestId) -> R<Vec<AuditRow>> {
        self.engine.admin_revert(&mut self.lock().t, request_id)
    }
    async fn dupe_scan(&self) -> R<Vec<String>> {
        Ok(self.engine.admin_dupe_scan(&self.lock().t))
    }
}

impl MemoryStore {
    /// Imports a pre-store solo save into the session's account, once
    /// (FATE-136, [`fate_meta::engine::Engine::import_solo`]). Not part of
    /// [`MetaStore`], so no wire call reaches it: only the solo store calls
    /// it.
    pub fn import_solo(&self, s: &Session, imp: &SoloImport) -> R<ImportReceipt> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine.import_solo(&mut st.t, acc, imp)
    }

    /// Test hook: a running match on `server_id` without the queue
    /// ([`fate_meta::engine::Engine::dev_open_match`]).
    pub fn dev_open_match(
        &self,
        match_id: u64,
        activity: ActivityId,
        server_id: u32,
        players: Vec<AccountId>,
    ) {
        let mut st = self.lock();
        self.engine
            .dev_open_match(&mut st.t, match_id, activity, server_id, players);
    }

    /// Test hook: corrupts the store the way a duplication bug would, so
    /// the dupe scan has something to find (FATE-48). It adds an item with
    /// no creating audit row and grows a material stack with no audit row.
    pub fn seed_duplicate(&self, account: AccountId, archetype: ArchetypeId, material: MaterialId) {
        let mut st = self.lock();
        let t = &mut st.t;
        let id = t.next_id();
        t.items.insert(
            id,
            ItemRow {
                owner: account,
                archetype,
                rarity: Rarity::Rare,
                perks: vec![],
                tuning: vec![],
                condition: 1000,
                origin: None,
                sandbox: false,
                equipped: None,
                source: ItemSource::Drop,
                chip_stats: vec![],
            },
        );
        *t.materials.entry((account, material)).or_default() += 1;
    }
}

#[async_trait]
impl MetaStore for MemoryStore {
    async fn now_ms(&self) -> R<u64> {
        Ok(self.lock().t.now_ms())
    }

    async fn sign_in(&self, cred: Credential) -> R<Session> {
        let mut st = self.lock();
        let st = &mut *st;
        let e = &self.engine;
        let acc = match cred {
            Credential::Sandbox { display_name } => {
                if !self.allow_sandbox {
                    return Err(MetaError::Unauthorized);
                }
                e.create_account(&mut st.t, display_name, true)?
            }
            Credential::Dev {
                subject,
                display_name,
            } => {
                let key = format!("dev:{subject}");
                match st.subjects.get(&key) {
                    Some(&a) => a,
                    None => {
                        let a = e.create_account(&mut st.t, display_name, false)?;
                        st.subjects.insert(key, a);
                        a
                    }
                }
            }
            Credential::Oidc { issuer, subject } => {
                match e.oidc_account(&st.t, &issuer, &subject) {
                    Some(a) => a,
                    None => {
                        // A first sign-in with the provider: an account of its
                        // own, linked from the start.
                        let a = e.create_account(&mut st.t, "Player".into(), false)?;
                        st.t.put_account_link(&issuer, &subject, a);
                        a
                    }
                }
            }
            Credential::Token(tok) => {
                let key = format!("token:{tok}");
                match st.subjects.get(&key) {
                    Some(&a) => a,
                    None => {
                        let a = e.create_account(&mut st.t, "Player".into(), false)?;
                        st.subjects.insert(key, a);
                        a
                    }
                }
            }
        };
        // An account made before the starter pickup came armed.
        e.arm_starter(&mut st.t, acc)?;
        Ok(self.mint(st, acc))
    }

    async fn account(&self, s: &Session) -> R<AccountView> {
        let st = self.lock();
        self.engine.account(&st.t, st.session(s)?)
    }

    async fn inventory(&self, s: &Session) -> R<Inventory> {
        let st = self.lock();
        Ok(self.engine.inventory(&st.t, st.session(s)?))
    }

    fn subscribe_inventory(&self, s: &Session) -> R<BoxStream<'static, InventoryDelta>> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        let (tx, rx) = unbounded();
        st.t.subscribers.entry(acc).or_default().push(tx);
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
        self.engine.equip(&mut st.t, req, acc, vehicle, slot, item)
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
        self.engine.unequip(&mut st.t, req, acc, vehicle, slot)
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
        self.engine
            .select_perk(&mut st.t, req, acc, item, column, option)
    }

    async fn claim_solo_rewards(&self, s: &Session, claim: SoloRewardClaim) -> R<GrantReceipt> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine.claim_solo_rewards(&mut st.t, acc, claim)
    }

    async fn report_match_result(
        &self,
        auth: &ServerAuth,
        report: MatchResultReport,
    ) -> R<Vec<GrantReceipt>> {
        self.engine
            .report_match_result(&mut self.lock().t, auth, report)
    }

    async fn match_result(&self, s: &Session, match_id: u64) -> R<MatchResultRow> {
        let st = self.lock();
        let acc = st.session(s)?;
        self.engine.match_result(&st.t, acc, match_id)
    }

    async fn craft(&self, s: &Session, req: CraftRequest) -> R<Vec<ItemId>> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine.craft(&mut st.t, acc, req)
    }

    async fn refine(
        &self,
        req: RequestId,
        s: &Session,
        recipe: String,
    ) -> R<Vec<(MaterialId, u32)>> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine.refine(&mut st.t, req, acc, recipe)
    }

    async fn dismantle(&self, req: RequestId, s: &Session, item: ItemId) -> R<DismantleReceipt> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine.dismantle(&mut st.t, req, acc, item)
    }

    async fn tune(&self, req: RequestId, s: &Session, item: ItemId, stat: StatId) -> R<u8> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine.tune(&mut st.t, req, acc, item, stat)
    }

    async fn salvage_item(
        &self,
        req: RequestId,
        s: &Session,
        item: ItemId,
    ) -> R<Vec<(MaterialId, u32)>> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine.salvage_item(&mut st.t, req, acc, item)
    }

    async fn claim_debris(
        &self,
        req: RequestId,
        s: &Session,
        world: u64,
        placement: Placement,
        object: DebrisId,
    ) -> R<Vec<(MaterialId, u32)>> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine
            .claim_debris(&mut st.t, req, acc, world, placement, object)
    }

    async fn repair(&self, req: RequestId, s: &Session, item: ItemId) -> R<u16> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine.repair(&mut st.t, req, acc, item)
    }

    async fn set_display_name(&self, req: RequestId, s: &Session, name: String) -> R<()> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine.set_display_name(&mut st.t, req, acc, name)
    }

    async fn begin_link(&self, s: &Session, secret: [u8; 16]) -> R<u64> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine.begin_link(&mut st.t, acc, secret)
    }

    async fn link(&self, cred: Credential, secret: [u8; 16]) -> R<Session> {
        let Credential::Oidc { issuer, subject } = cred else {
            return Err(MetaError::Unauthorized);
        };
        let mut st = self.lock();
        let st = &mut *st;
        let acc = self
            .engine
            .finish_link(&mut st.t, secret, &issuer, &subject)?;
        Ok(self.mint(st, acc))
    }

    async fn garage(&self, s: &Session) -> R<Vec<VehicleView>> {
        let st = self.lock();
        Ok(self.engine.garage(&st.t, st.session(s)?))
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
        self.engine
            .rename_vehicle(&mut st.t, req, acc, vehicle, name)
    }

    async fn record_wreck(
        &self,
        req: RequestId,
        auth: &WreckAuthority,
        vehicle: VehicleId,
        damage: Vec<(ItemId, u16)>,
    ) -> R<()> {
        let mut st = self.lock();
        let by = match auth {
            WreckAuthority::Solo(s) => Actor::Player(st.session(s)?),
            WreckAuthority::Server(a) => Actor::Server(a),
        };
        self.engine
            .record_wreck(&mut st.t, req, by, vehicle, damage)
    }

    async fn assemble(
        &self,
        req: RequestId,
        s: &Session,
        frame: ItemId,
        parts: Vec<(MountSlot, ItemId)>,
        name: String,
    ) -> R<VehicleId> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine
            .assemble(&mut st.t, req, acc, frame, parts, name)
    }

    async fn select_vehicle(&self, req: RequestId, s: &Session, vehicle: VehicleId) -> R<()> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine.select_vehicle(&mut st.t, req, acc, vehicle)
    }

    async fn release_vehicle(&self, req: RequestId, s: &Session) -> R<()> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine.release_vehicle(&mut st.t, req, acc)
    }

    async fn equip_chip(
        &self,
        req: RequestId,
        s: &Session,
        slot: ChipSlot,
        item: ItemId,
    ) -> R<Option<ItemId>> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine.equip_chip(&mut st.t, req, acc, slot, item)
    }

    async fn unequip_chip(&self, req: RequestId, s: &Session, slot: ChipSlot) -> R<Option<ItemId>> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine.unequip_chip(&mut st.t, req, acc, slot)
    }

    async fn select_lineage(&self, req: RequestId, s: &Session, lineage: LineageId) -> R<()> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine.select_lineage(&mut st.t, req, acc, lineage)
    }

    async fn break_down(
        &self,
        req: RequestId,
        s: &Session,
        vehicle: VehicleId,
    ) -> R<BreakdownReceipt> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine.break_down(&mut st.t, req, acc, vehicle)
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
        self.engine.contribute(&mut st.t, req, acc, project, mats)
    }

    async fn project_progress(&self, s: &Session, project: ProjectId) -> R<ProjectProgress> {
        let st = self.lock();
        self.engine.project_progress(&st.t, st.session(s)?, project)
    }

    async fn create_world(
        &self,
        req: RequestId,
        s: &Session,
        seed: u64,
        settings: WorldSettings,
    ) -> R<WorldId> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine
            .create_world(&mut st.t, req, acc, seed, settings)
    }

    async fn world(&self, auth: &WorldAuth, world: WorldId) -> R<WorldView> {
        let st = self.lock();
        self.engine.world(&st.t, actor(&st, auth)?, world)
    }

    async fn chunks(&self, auth: &WorldAuth, world: WorldId) -> R<Vec<ChunkCoord>> {
        let st = self.lock();
        self.engine.chunks(&st.t, actor(&st, auth)?, world)
    }

    async fn append_edits(
        &self,
        req: RequestId,
        auth: &WorldAuth,
        world: WorldId,
        chunk: ChunkCoord,
        from_seq: u32,
        edits: Vec<EditRecord>,
    ) -> R<u32> {
        let mut st = self.lock();
        let by = actor(&st, auth)?;
        self.engine
            .append_edits(&mut st.t, req, by, world, chunk, from_seq, edits)
    }

    async fn edits_since(
        &self,
        auth: &WorldAuth,
        world: WorldId,
        chunk: ChunkCoord,
        seq: u32,
    ) -> R<ChunkEdits> {
        let st = self.lock();
        self.engine
            .edits_since(&st.t, actor(&st, auth)?, world, chunk, seq)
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
        let by = actor(&st, auth)?;
        self.engine
            .put_snapshot(&mut st.t, req, by, world, chunk, upto_seq, object_key)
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
        self.engine.enqueue(&mut st.t, req, acc, activity, vehicle)
    }

    async fn dequeue(&self, req: RequestId, s: &Session) -> R<()> {
        let mut st = self.lock();
        let acc = st.session(s)?;
        self.engine.dequeue(&mut st.t, req, acc)
    }

    async fn ticket(&self, s: &Session) -> R<TicketStatus> {
        let st = self.lock();
        let acc = st.session(s)?;
        self.engine.ticket(&st.t, acc)
    }

    async fn queue_depths(&self, auth: &ServerAuth) -> R<Vec<QueueDepth>> {
        self.engine.queue_depths(&self.lock().t, auth)
    }

    async fn claim_match(
        &self,
        req: RequestId,
        auth: &ServerAuth,
        activity: ActivityId,
        most: u32,
        teams: u8,
    ) -> R<MatchClaim> {
        let mut st = self.lock();
        self.engine
            .claim_match(&mut st.t, req, auth, activity, most, teams)
    }

    async fn register_instance(
        &self,
        auth: &ServerAuth,
        match_id: u64,
        server_id: u32,
        addr: String,
        tokens: Vec<(AccountId, Vec<u8>)>,
    ) -> R<()> {
        let mut st = self.lock();
        self.engine
            .register_instance(&mut st.t, auth, match_id, server_id, addr, tokens)
    }

    async fn open_matches(&self, auth: &ServerAuth) -> R<Vec<(u64, MatchState)>> {
        self.engine.open_matches(&self.lock().t, auth)
    }

    async fn close_match(&self, auth: &ServerAuth, match_id: u64, requeue: bool) -> R<()> {
        let mut st = self.lock();
        self.engine.close_match(&mut st.t, auth, match_id, requeue)
    }
}
