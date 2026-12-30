//! `fate-meta-spacetime`: [`MetaStore`] over the SpacetimeDB module in
//! `backend/spacetime/` (FATE-43, spec 07a §2), through the SpacetimeDB
//! Rust client SDK, pinned to v2.19.0 with the module and the CLI
//! (ADR 0010).
//!
//! Each [`Session`] is one connection, with its own SpacetimeDB identity.
//! Every call is the module's `meta_call` procedure with a bincode
//! [`fate_meta::wire::Call`], which runs `fate_meta::engine` in one
//! transaction. Trusted calls go over a service connection; the signature,
//! not the connection, authorises them. Inventory subscriptions are the
//! module's `my_*` views. Sandbox sign-in is refused: sandbox items live
//! only in `fate-meta-memory` (07a §6).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use fate_meta::wire::{self, Call, Reply};
use fate_meta::*;
use futures_channel::{mpsc, oneshot};
use spacetimedb_sdk::{DbContext, Table};
use xxhash_rust::xxh3::xxh3_128;

#[allow(missing_docs, clippy::all, unused)]
mod module_bindings;

use module_bindings::{
    DbConnection, MyItemsTableAccess, MyMaterialsTableAccess, MyPatternsTableAccess,
    MyPerksTableAccess, MyTuningTableAccess, allow_issuer, meta_call, register_server,
};

/// This crate's package name.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Internal crates this one depends on (docs/architecture/overview.md).
pub const INTERNAL_DEPS: &[&str] = &[fate_meta::CRATE_NAME];

/// A trusted server's ed25519 key (07a §2 `server_key`).
pub struct ServerKey {
    /// The registered id.
    pub server_id: u32,
    /// The role it is registered with.
    pub role: ServerRole,
    key: ed25519_dalek::SigningKey,
}

impl ServerKey {
    /// A key from 32 secret bytes.
    pub fn from_secret(server_id: u32, role: ServerRole, secret: [u8; 32]) -> Self {
        Self {
            server_id,
            role,
            key: ed25519_dalek::SigningKey::from_bytes(&secret),
        }
    }
    /// The public key to register.
    pub fn public(&self) -> [u8; 32] {
        self.key.verifying_key().to_bytes()
    }
    /// Signs a call's `fate_meta::signing` bytes.
    pub fn sign(&self, msg: &[u8]) -> ServerAuth {
        use ed25519_dalek::Signer;
        ServerAuth {
            server_id: self.server_id,
            signature: self.key.sign(msg).to_bytes().to_vec(),
        }
    }
}

fn role_code(r: ServerRole) -> u8 {
    match r {
        ServerRole::Activity => 0,
        ServerRole::World => 1,
        ServerRole::Orchestrator => 2,
    }
}

struct Conn {
    conn: DbConnection,
    account: AccountId,
}

impl std::ops::Drop for Conn {
    fn drop(&mut self) {
        let _ = self.conn.disconnect();
    }
}

/// The SpacetimeDB-backed store.
pub struct SpacetimeStore {
    uri: String,
    db_name: String,
    /// Dev subjects to their SpacetimeDB tokens, so a subject signs in to
    /// the same identity again.
    subjects: Mutex<BTreeMap<String, String>>,
    sessions: Mutex<BTreeMap<u128, Arc<Conn>>>,
    service: Mutex<Option<Arc<Conn>>>,
    service_token: Option<String>,
    counter: AtomicU64,
}

type R<T> = Result<T, MetaError>;

fn backend(e: impl std::fmt::Display) -> MetaError {
    MetaError::Backend(e.to_string())
}

impl SpacetimeStore {
    /// A store for the database `db_name` on the server at `uri`
    /// (`http://127.0.0.1:3000`, or Maincloud).
    pub fn new(uri: impl Into<String>, db_name: impl Into<String>) -> Self {
        Self {
            uri: uri.into(),
            db_name: db_name.into(),
            subjects: Mutex::new(BTreeMap::new()),
            sessions: Mutex::new(BTreeMap::new()),
            service: Mutex::new(None),
            service_token: None,
            counter: AtomicU64::new(1),
        }
    }

    /// Runs trusted and admin calls as the identity behind `token`: the
    /// module's publisher for `register_server` and the dev calls. Without
    /// it, the service connection is anonymous and only signed calls work.
    pub fn with_service_token(mut self, token: impl Into<String>) -> Self {
        self.service_token = Some(token.into());
        self
    }

    async fn connect(&self, token: Option<String>) -> R<(DbConnection, String)> {
        let (tx, rx) = oneshot::channel::<Result<String, String>>();
        let tx = Arc::new(Mutex::new(Some(tx)));
        let (t1, t2) = (tx.clone(), tx);
        let conn = DbConnection::builder()
            .with_uri(self.uri.as_str())
            .with_database_name(self.db_name.as_str())
            .with_token(token)
            .on_connect(move |_, _identity, token| {
                if let Some(tx) = t1.lock().expect("lock").take() {
                    let _ = tx.send(Ok(token.to_string()));
                }
            })
            .on_connect_error(move |_, err, _| {
                if let Some(tx) = t2.lock().expect("lock").take() {
                    let _ = tx.send(Err(err.to_string()));
                }
            })
            .build()
            .map_err(backend)?;
        conn.run_threaded();
        let token = rx.await.map_err(backend)?.map_err(MetaError::Backend)?;
        Ok((conn, token))
    }

    async fn call_on(conn: &DbConnection, call: Call) -> R<Reply> {
        let (tx, rx) = oneshot::channel();
        conn.procedures
            .meta_call_then(wire::encode(&call), move |_, res| {
                let _ = tx.send(res);
            });
        let bytes = rx.await.map_err(backend)?.map_err(backend)?;
        wire::decode::<Result<Reply, MetaError>>(&bytes)?
    }

    fn conn(&self, s: &Session) -> R<Arc<Conn>> {
        match self.sessions.lock().expect("lock").get(&s.token) {
            Some(c) if c.account == s.account => Ok(c.clone()),
            _ => Err(MetaError::Unauthorized),
        }
    }

    async fn call(&self, s: &Session, call: Call) -> R<Reply> {
        let c = self.conn(s)?;
        Self::call_on(&c.conn, call).await
    }

    async fn service(&self) -> R<Arc<Conn>> {
        if let Some(c) = self.service.lock().expect("lock").clone() {
            return Ok(c);
        }
        let (conn, _) = self.connect(self.service_token.clone()).await?;
        let c = Arc::new(Conn { conn, account: 0 });
        *self.service.lock().expect("lock") = Some(c.clone());
        Ok(c)
    }

    async fn service_call(&self, call: Call) -> R<Reply> {
        let c = self.service().await?;
        Self::call_on(&c.conn, call).await
    }

    /// The connection a world or wreck call goes over, and the signature it
    /// carries, if any.
    async fn route(
        &self,
        auth: Option<&Session>,
        server: Option<&ServerAuth>,
    ) -> R<(Arc<Conn>, Option<ServerAuth>)> {
        match (auth, server) {
            (Some(s), _) => Ok((self.conn(s)?, None)),
            (None, Some(a)) => Ok((self.service().await?, Some(a.clone()))),
            (None, None) => Err(MetaError::Unauthorized),
        }
    }

    /// The token a `Credential::Dev` subject signed in with, to sign in
    /// as the same identity from another connection (after a server
    /// restart, say) with `Credential::Token`.
    pub fn token_of(&self, subject: &str) -> Option<String> {
        self.subjects.lock().expect("lock").get(subject).cloned()
    }

    /// Registers a trusted server's public key. The module accepts this only
    /// from its publisher (see [`Self::with_service_token`]).
    pub async fn register_server(&self, key: &ServerKey) -> R<()> {
        let c = self.service().await?;
        let (tx, rx) = oneshot::channel();
        c.conn
            .reducers
            .register_server_then(
                key.server_id,
                key.public().to_vec(),
                role_code(key.role),
                false,
                move |_, res| {
                    let _ = tx.send(res);
                },
            )
            .map_err(backend)?;
        rx.await
            .map_err(backend)?
            .map_err(backend)?
            .map_err(MetaError::Backend)
    }

    /// Publisher only: allows or refuses an identity provider's tokens for
    /// linking and signing in (FATE-99, ADR 0016).
    pub async fn allow_issuer(&self, issuer: &str, allowed: bool) -> R<()> {
        let c = self.service().await?;
        let (tx, rx) = oneshot::channel();
        c.conn
            .reducers
            .allow_issuer_then(issuer.to_string(), allowed, move |_, res| {
                let _ = tx.send(res);
            })
            .map_err(backend)?;
        rx.await
            .map_err(backend)?
            .map_err(backend)?
            .map_err(MetaError::Backend)
    }

    /// Dev builds only, publisher only: moves the module's clock forward.
    pub async fn dev_advance_clock(&self, secs: u64) -> R<()> {
        self.service_call(Call::DevAdvanceClock { secs })
            .await
            .map(|_| ())
    }

    /// Dev builds only, publisher only: runs the audit invariants (07a §6)
    /// in the module.
    pub async fn dev_check_invariants(&self) -> R<()> {
        self.service_call(Call::DevCheckInvariants)
            .await
            .map(|_| ())
    }

    /// Subscribes `sql` on a session's own connection and waits for the
    /// result: `Ok(rows applied)` or the server's refusal. Used by the
    /// privacy tests.
    pub async fn try_subscribe(&self, s: &Session, sql: &str) -> R<()> {
        let c = self.conn(s)?;
        let (tx, rx) = oneshot::channel::<Result<(), String>>();
        let tx = Arc::new(Mutex::new(Some(tx)));
        let (t1, t2) = (tx.clone(), tx);
        c.conn
            .subscription_builder()
            .on_applied(move |_| {
                if let Some(tx) = t1.lock().expect("lock").take() {
                    let _ = tx.send(Ok(()));
                }
            })
            .on_error(move |_, e| {
                if let Some(tx) = t2.lock().expect("lock").take() {
                    let _ = tx.send(Err(e.to_string()));
                }
            })
            .subscribe([sql]);
        rx.await.map_err(backend)?.map_err(MetaError::Backend)
    }

    /// The item ids a session's `my_items` view holds right now.
    pub fn visible_items(&self, s: &Session) -> R<Vec<ItemId>> {
        let c = self.conn(s)?;
        Ok(c.conn.db.my_items().iter().map(|i| i.id).collect())
    }

    /// How many rows each `my_*` view holds for a session, and the owners
    /// those rows name.
    pub fn visible_owners(&self, s: &Session) -> R<Vec<u64>> {
        let c = self.conn(s)?;
        let db = &c.conn.db;
        let mut owners: Vec<u64> = db
            .my_items()
            .iter()
            .map(|r| r.owner)
            .chain(db.my_perks().iter().map(|r| r.owner))
            .chain(db.my_tuning().iter().map(|r| r.owner))
            .chain(db.my_materials().iter().map(|r| r.owner))
            .chain(db.my_patterns().iter().map(|r| r.owner))
            .collect();
        owners.sort();
        owners.dedup();
        Ok(owners)
    }
}

macro_rules! expect {
    ($e:expr, $v:ident) => {
        match $e? {
            Reply::$v(x) => Ok(x),
            other => Err(MetaError::Backend(format!("unexpected reply {other:?}"))),
        }
    };
    ($e:expr) => {
        match $e? {
            Reply::Unit => Ok(()),
            other => Err(MetaError::Backend(format!("unexpected reply {other:?}"))),
        }
    };
}

fn item_view(db: &module_bindings::RemoteTables, row: &module_bindings::ItemInstance) -> ItemView {
    let mut perks: Vec<PerkSlotRoll> = db
        .my_perks()
        .iter()
        .filter(|p| p.item == row.id)
        .map(|p| PerkSlotRoll {
            column: p.column,
            options: std::iter::once(PerkId(p.option_a))
                .chain(p.option_b.map(PerkId))
                .collect(),
            selected: p.selected,
        })
        .collect();
    perks.sort_by_key(|p| p.column);
    let mut tuning: Vec<(StatId, u8)> = db
        .my_tuning()
        .iter()
        .filter(|t| t.item == row.id)
        .map(|t| (StatId(t.stat), t.level))
        .collect();
    tuning.sort();
    ItemView {
        id: row.id,
        archetype: ArchetypeId(row.archetype),
        rarity: Rarity::ALL[(row.rarity as usize).min(4)],
        perks,
        tuning,
        condition: row.condition,
        origin: row.origin.map(OriginId),
        sandbox: row.sandbox,
        equipped_on: (row.equipped_vehicle != 0)
            .then_some((row.equipped_vehicle, MountSlot(row.equipped_slot))),
        source: [
            ItemSource::Drop,
            ItemSource::Craft,
            ItemSource::Breakdown,
            ItemSource::Starter,
            ItemSource::Import,
        ][(row.source as usize).min(4)],
        chip_stats: ChipStat::ALL
            .iter()
            .zip(row.chip_stats.iter())
            .filter(|(_, p)| **p > 0)
            .map(|(s, p)| (*s, *p))
            .collect(),
    }
}

#[async_trait]
impl MetaAdmin for SpacetimeStore {
    async fn audit(&self, account: Option<AccountId>, since_ms: u64) -> R<Vec<AuditRow>> {
        expect!(
            self.service_call(Call::AdminAudit { account, since_ms })
                .await,
            Audit
        )
    }
    async fn revert(&self, request_id: RequestId) -> R<Vec<AuditRow>> {
        expect!(
            self.service_call(Call::AdminRevert { request_id }).await,
            Audit
        )
    }
    async fn dupe_scan(&self) -> R<Vec<String>> {
        expect!(self.service_call(Call::AdminDupeScan).await, Violations)
    }
}

impl SpacetimeStore {
    /// Dev builds only, publisher only: a running match on `server_id`
    /// without the queue, for the conformance suite's match reports.
    pub async fn dev_open_match(
        &self,
        match_id: u64,
        activity: ActivityId,
        server_id: u32,
        players: Vec<AccountId>,
    ) -> R<()> {
        expect!(
            self.service_call(Call::DevOpenMatch {
                match_id,
                activity,
                server_id,
                players
            })
            .await
        )
    }

    /// Dev builds only, publisher only: corrupts an account the way a
    /// duplication bug would, for the dupe-scan test.
    pub async fn dev_seed_duplicate(
        &self,
        account: AccountId,
        archetype: ArchetypeId,
        material: MaterialId,
    ) -> R<()> {
        expect!(
            self.service_call(Call::DevSeedDuplicate {
                account,
                archetype,
                material
            })
            .await
        )
    }
}

#[async_trait]
impl MetaStore for SpacetimeStore {
    async fn sign_in(&self, cred: Credential) -> R<Session> {
        let (token, display_name, subject) = match cred {
            Credential::Sandbox { .. } | Credential::Oidc { .. } => {
                return Err(MetaError::Unauthorized);
            }
            Credential::Dev {
                subject,
                display_name,
            } => (
                self.subjects.lock().expect("lock").get(&subject).cloned(),
                display_name,
                Some(subject),
            ),
            Credential::Token(t) => (Some(t), "Player".to_string(), None),
        };
        let (conn, token) = self.connect(token).await?;
        if let Some(subject) = subject {
            self.subjects
                .lock()
                .expect("lock")
                .insert(subject, token.clone());
        }
        let view = expect!(
            Self::call_on(&conn, Call::SignIn { display_name }).await,
            Account
        )?;
        let n = self.counter.fetch_add(1, Ordering::Relaxed);
        let session = Session {
            account: view.id,
            token: xxh3_128(format!("{token}/{n}").as_bytes()),
        };
        self.sessions.lock().expect("lock").insert(
            session.token,
            Arc::new(Conn {
                conn,
                account: view.id,
            }),
        );
        Ok(session)
    }

    async fn account(&self, s: &Session) -> R<AccountView> {
        expect!(self.call(s, Call::Account).await, Account)
    }

    async fn inventory(&self, s: &Session) -> R<Inventory> {
        expect!(self.call(s, Call::Inventory).await, Inventory)
    }

    fn subscribe_inventory(&self, s: &Session) -> R<BoxStream<'static, InventoryDelta>> {
        let c = self.conn(s)?;
        let (tx, rx) = mpsc::unbounded::<InventoryDelta>();
        let db = &c.conn.db;
        let t = tx.clone();
        db.my_items().on_insert(move |ctx, row| {
            let _ = t.unbounded_send(InventoryDelta::Item(item_view(&ctx.db, row)));
        });
        let t = tx.clone();
        db.my_items().on_delete(move |_, row| {
            let _ = t.unbounded_send(InventoryDelta::ItemRemoved(row.id));
        });
        let t = tx.clone();
        db.my_materials().on_insert(move |_, row| {
            let _ = t.unbounded_send(InventoryDelta::Material(MaterialStack {
                material: MaterialId(row.material),
                amount: row.amount,
            }));
        });
        let t = tx.clone();
        db.my_materials().on_delete(move |_, row| {
            let _ = t.unbounded_send(InventoryDelta::Material(MaterialStack {
                material: MaterialId(row.material),
                amount: 0,
            }));
        });
        let t = tx;
        db.my_patterns().on_insert(move |_, row| {
            let _ = t.unbounded_send(InventoryDelta::Pattern(PatternView {
                archetype: ArchetypeId(row.archetype),
                unlocked: row.unlocked,
                dismantle_count: row.dismantle_count,
                unlocked_perks: row.unlocked_perks.iter().copied().map(PerkId).collect(),
            }));
        });
        c.conn.subscription_builder().subscribe([
            "SELECT * FROM my_items",
            "SELECT * FROM my_perks",
            "SELECT * FROM my_tuning",
            "SELECT * FROM my_materials",
            "SELECT * FROM my_patterns",
        ]);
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
        expect!(
            self.call(
                s,
                Call::Equip {
                    req,
                    vehicle,
                    slot,
                    item
                }
            )
            .await
        )
    }

    async fn unequip(
        &self,
        req: RequestId,
        s: &Session,
        vehicle: VehicleId,
        slot: MountSlot,
    ) -> R<Option<ItemId>> {
        expect!(
            self.call(s, Call::Unequip { req, vehicle, slot }).await,
            Unequipped
        )
    }

    async fn select_perk(
        &self,
        req: RequestId,
        s: &Session,
        item: ItemId,
        column: u8,
        option: u8,
    ) -> R<()> {
        expect!(
            self.call(
                s,
                Call::SelectPerk {
                    req,
                    item,
                    column,
                    option
                }
            )
            .await
        )
    }

    async fn claim_solo_rewards(&self, s: &Session, claim: SoloRewardClaim) -> R<GrantReceipt> {
        expect!(self.call(s, Call::ClaimSoloRewards { claim }).await, Grant)
    }

    async fn report_match_result(
        &self,
        auth: &ServerAuth,
        report: MatchResultReport,
    ) -> R<Vec<GrantReceipt>> {
        expect!(
            self.service_call(Call::ReportMatchResult {
                auth: auth.clone(),
                report
            })
            .await,
            Grants
        )
    }

    async fn match_result(&self, s: &Session, match_id: u64) -> R<MatchResultRow> {
        expect!(
            self.call(s, Call::MatchResult { match_id }).await,
            MatchResult
        )
        .map(|b| *b)
    }

    async fn craft(&self, s: &Session, req: CraftRequest) -> R<Vec<ItemId>> {
        expect!(self.call(s, Call::Craft { req }).await, Items)
    }

    async fn refine(
        &self,
        req: RequestId,
        s: &Session,
        recipe: String,
    ) -> R<Vec<(MaterialId, u32)>> {
        expect!(self.call(s, Call::Refine { req, recipe }).await, Materials)
    }

    async fn dismantle(&self, req: RequestId, s: &Session, item: ItemId) -> R<DismantleReceipt> {
        expect!(self.call(s, Call::Dismantle { req, item }).await, Dismantle)
    }

    async fn tune(&self, req: RequestId, s: &Session, item: ItemId, stat: StatId) -> R<u8> {
        expect!(self.call(s, Call::Tune { req, item, stat }).await, Level)
    }

    async fn salvage_item(
        &self,
        req: RequestId,
        s: &Session,
        item: ItemId,
    ) -> R<Vec<(MaterialId, u32)>> {
        expect!(
            self.call(s, Call::SalvageItem { req, item }).await,
            Materials
        )
    }

    async fn claim_debris(
        &self,
        req: RequestId,
        s: &Session,
        world: u64,
        placement: Placement,
        object: DebrisId,
    ) -> R<Vec<(MaterialId, u32)>> {
        expect!(
            self.call(
                s,
                Call::ClaimDebris {
                    req,
                    world,
                    placement,
                    object
                }
            )
            .await,
            Materials
        )
    }

    async fn repair(&self, req: RequestId, s: &Session, item: ItemId) -> R<u16> {
        expect!(self.call(s, Call::Repair { req, item }).await, Condition)
    }

    async fn garage(&self, s: &Session) -> R<Vec<VehicleView>> {
        expect!(self.call(s, Call::Garage).await, Garage)
    }

    async fn set_display_name(&self, req: RequestId, s: &Session, name: String) -> R<()> {
        expect!(self.call(s, Call::SetDisplayName { req, name }).await)
    }

    async fn begin_link(&self, s: &Session, secret: [u8; 16]) -> R<u64> {
        expect!(self.call(s, Call::BeginLink { secret }).await, Until)
    }

    /// `cred` is the identity provider's id_token (`Credential::Token`).
    /// SpacetimeDB checks it when the connection opens, and the module reads
    /// its issuer and subject.
    async fn link(&self, cred: Credential, secret: [u8; 16]) -> R<Session> {
        let Credential::Token(id_token) = cred else {
            return Err(MetaError::Unauthorized);
        };
        let (conn, token) = self.connect(Some(id_token)).await?;
        let view = expect!(
            Self::call_on(&conn, Call::FinishLink { secret }).await,
            Account
        )?;
        let n = self.counter.fetch_add(1, Ordering::Relaxed);
        let session = Session {
            account: view.id,
            token: xxh3_128(format!("{token}/{n}").as_bytes()),
        };
        self.sessions.lock().expect("lock").insert(
            session.token,
            Arc::new(Conn {
                conn,
                account: view.id,
            }),
        );
        Ok(session)
    }

    async fn rename_vehicle(
        &self,
        req: RequestId,
        s: &Session,
        vehicle: VehicleId,
        name: String,
    ) -> R<()> {
        expect!(
            self.call(s, Call::RenameVehicle { req, vehicle, name })
                .await
        )
    }

    async fn record_wreck(
        &self,
        req: RequestId,
        auth: &WreckAuthority,
        vehicle: VehicleId,
        damage: Vec<(ItemId, u16)>,
    ) -> R<()> {
        let (c, server) = match auth {
            WreckAuthority::Solo(s) => self.route(Some(s), None).await?,
            WreckAuthority::Server(a) => self.route(None, Some(a)).await?,
        };
        expect!(
            Self::call_on(
                &c.conn,
                Call::RecordWreck {
                    req,
                    server,
                    vehicle,
                    damage
                }
            )
            .await
        )
    }

    async fn assemble(
        &self,
        req: RequestId,
        s: &Session,
        frame: ItemId,
        parts: Vec<(MountSlot, ItemId)>,
        name: String,
    ) -> R<VehicleId> {
        expect!(
            self.call(
                s,
                Call::Assemble {
                    req,
                    frame,
                    parts,
                    name
                }
            )
            .await,
            Vehicle
        )
    }

    async fn select_vehicle(&self, req: RequestId, s: &Session, vehicle: VehicleId) -> R<()> {
        expect!(self.call(s, Call::SelectVehicle { req, vehicle }).await)
    }

    async fn release_vehicle(&self, req: RequestId, s: &Session) -> R<()> {
        expect!(self.call(s, Call::ReleaseVehicle { req }).await)
    }

    async fn equip_chip(
        &self,
        req: RequestId,
        s: &Session,
        slot: ChipSlot,
        item: ItemId,
    ) -> R<Option<ItemId>> {
        expect!(
            self.call(s, Call::EquipChip { req, slot, item }).await,
            Unequipped
        )
    }

    async fn unequip_chip(&self, req: RequestId, s: &Session, slot: ChipSlot) -> R<Option<ItemId>> {
        expect!(
            self.call(s, Call::UnequipChip { req, slot }).await,
            Unequipped
        )
    }

    async fn select_lineage(&self, req: RequestId, s: &Session, lineage: LineageId) -> R<()> {
        expect!(self.call(s, Call::SelectLineage { req, lineage }).await)
    }

    async fn break_down(
        &self,
        req: RequestId,
        s: &Session,
        vehicle: VehicleId,
    ) -> R<BreakdownReceipt> {
        expect!(
            self.call(s, Call::BreakDown { req, vehicle }).await,
            Breakdown
        )
    }

    async fn contribute(
        &self,
        req: RequestId,
        s: &Session,
        project: ProjectId,
        mats: Vec<(MaterialId, u32)>,
    ) -> R<ProjectProgress> {
        expect!(
            self.call(s, Call::Contribute { req, project, mats }).await,
            Progress
        )
    }

    async fn project_progress(&self, s: &Session, project: ProjectId) -> R<ProjectProgress> {
        expect!(
            self.call(s, Call::ProjectProgress { project }).await,
            Progress
        )
    }

    async fn create_world(
        &self,
        req: RequestId,
        s: &Session,
        seed: u64,
        settings: WorldSettings,
    ) -> R<WorldId> {
        expect!(
            self.call(
                s,
                Call::CreateWorld {
                    req,
                    seed,
                    settings
                }
            )
            .await,
            WorldId
        )
    }

    async fn world(&self, auth: &WorldAuth, world: WorldId) -> R<WorldView> {
        let (c, server) = self.world_route(auth).await?;
        expect!(
            Self::call_on(&c.conn, Call::World { server, world }).await,
            World
        )
    }

    async fn chunks(&self, auth: &WorldAuth, world: WorldId) -> R<Vec<ChunkCoord>> {
        let (c, server) = self.world_route(auth).await?;
        expect!(
            Self::call_on(&c.conn, Call::Chunks { server, world }).await,
            Chunks
        )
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
        let (c, server) = self.world_route(auth).await?;
        expect!(
            Self::call_on(
                &c.conn,
                Call::AppendEdits {
                    req,
                    server,
                    world,
                    chunk,
                    from_seq,
                    edits
                }
            )
            .await,
            Seq
        )
    }

    async fn edits_since(
        &self,
        auth: &WorldAuth,
        world: WorldId,
        chunk: ChunkCoord,
        seq: u32,
    ) -> R<ChunkEdits> {
        let (c, server) = self.world_route(auth).await?;
        expect!(
            Self::call_on(
                &c.conn,
                Call::EditsSince {
                    server,
                    world,
                    chunk,
                    seq
                }
            )
            .await,
            Edits
        )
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
        let (c, server) = self.world_route(auth).await?;
        expect!(
            Self::call_on(
                &c.conn,
                Call::PutSnapshot {
                    req,
                    server,
                    world,
                    chunk,
                    upto_seq,
                    object_key
                }
            )
            .await
        )
    }

    async fn enqueue(
        &self,
        req: RequestId,
        s: &Session,
        activity: ActivityId,
        vehicle: VehicleId,
    ) -> R<QueueTicket> {
        expect!(
            self.call(
                s,
                Call::Enqueue {
                    req,
                    activity,
                    vehicle
                }
            )
            .await,
            Ticket
        )
    }

    async fn dequeue(&self, req: RequestId, s: &Session) -> R<()> {
        expect!(self.call(s, Call::Dequeue { req }).await)
    }

    async fn ticket(&self, s: &Session) -> R<TicketStatus> {
        expect!(self.call(s, Call::Ticket).await, TicketStatus)
    }

    async fn queue_depths(&self, auth: &ServerAuth) -> R<Vec<QueueDepth>> {
        let auth = auth.clone();
        expect!(self.service_call(Call::QueueDepths { auth }).await, Depths)
    }

    async fn claim_match(
        &self,
        req: RequestId,
        auth: &ServerAuth,
        activity: ActivityId,
        most: u32,
        teams: u8,
    ) -> R<MatchClaim> {
        let call = Call::ClaimMatch {
            req,
            auth: auth.clone(),
            activity,
            most,
            teams,
        };
        expect!(self.service_call(call).await, Match)
    }

    async fn register_instance(
        &self,
        auth: &ServerAuth,
        match_id: u64,
        server_id: u32,
        addr: String,
        tokens: Vec<(AccountId, Vec<u8>)>,
    ) -> R<()> {
        let call = Call::RegisterInstance {
            auth: auth.clone(),
            match_id,
            server_id,
            addr,
            tokens,
        };
        expect!(self.service_call(call).await)
    }

    async fn open_matches(&self, auth: &ServerAuth) -> R<Vec<(u64, MatchState)>> {
        let auth = auth.clone();
        expect!(self.service_call(Call::OpenMatches { auth }).await, Matches)
    }

    async fn close_match(&self, auth: &ServerAuth, match_id: u64, requeue: bool) -> R<()> {
        let call = Call::CloseMatch {
            auth: auth.clone(),
            match_id,
            requeue,
        };
        expect!(self.service_call(call).await)
    }
}

impl SpacetimeStore {
    async fn world_route(&self, auth: &WorldAuth) -> R<(Arc<Conn>, Option<ServerAuth>)> {
        match auth {
            WorldAuth::Member(s) => self.route(Some(s), None).await,
            WorldAuth::Server(a) => self.route(None, Some(a)).await,
        }
    }
}
