//! The SpacetimeDB module behind `fate-meta` (FATE-43, spec 07a §2).
//!
//! The 07a tables are private. Players see their own rows through the
//! `my_*` views, filtered by `ctx.sender()`. Every call goes through one
//! procedure, `meta_call`, which decodes a `fate_meta::wire::Call`, runs
//! `fate_meta::engine` over these tables inside one transaction, and returns
//! the encoded `Result<Reply, MetaError>`. An error rolls the transaction
//! back, so a call is all or nothing. The rules live in the engine, not
//! here: this file is storage and identity only.

use std::sync::{Arc, OnceLock};

use fate_meta::engine::{
    AccountRow, Db, Engine, ItemRow, Outcome, PatternRow, StoredRequest, VehicleRow, WorldRow,
};
use fate_meta::rules::{LootRoller, MetaRules, ServerVerifier};
use fate_meta::wire::{self, Call, Reply};
use fate_meta::*;
use spacetimedb::{
    AnonymousViewContext, ConnectionId, Identity, ProcedureContext, ReducerContext, ScheduleAt,
    SpacetimeType, Table, TxContext, ViewContext, procedure, reducer, table, view,
};

// ---------------------------------------------------------------- tables

/// One row: the database seed, the publisher, the id counter and the dev
/// clock offset.
#[table(accessor = config)]
pub struct Config {
    #[primary_key]
    pub id: u8,
    pub owner: Identity,
    pub seed: u64,
    pub next_id: u64,
    pub clock_offset_ms: u64,
    /// Built with the `dev` feature (the conformance build). Only
    /// `tools/dev/spacetime.sh up` publishes one, and only to 127.0.0.1.
    pub dev_build: bool,
}

#[table(accessor = account)]
pub struct Account {
    #[primary_key]
    pub id: u64,
    #[unique]
    pub identity: Identity,
    pub display_name: String,
    pub created_ms: u64,
    /// The chosen lineage (`LineageId`), if any.
    pub lineage: Option<u16>,
    /// Chips in the account's four slots.
    pub chips: Vec<ChipEntry>,
    /// Bit 0 banned, bit 1 tester.
    pub flags: u32,
    pub utilities: u32,
    pub last_claim_end: Option<u64>,
    pub last_claim_at: Option<u64>,
    /// The vehicle locked for a run.
    pub selected_vehicle: Option<u64>,
    /// The rate limiter: thousandths of a call left, and when it was last
    /// filled.
    pub bucket_milli: u32,
    pub bucket_at_ms: u64,
}

#[table(accessor = item_instance)]
pub struct ItemInstance {
    #[primary_key]
    pub id: u64,
    #[index(btree)]
    pub owner: u64,
    pub archetype: u32,
    pub rarity: u8,
    pub condition: u16,
    pub origin: Option<u32>,
    pub sandbox: bool,
    /// 0 when not fitted.
    #[index(btree)]
    pub equipped_vehicle: u64,
    pub equipped_slot: u32,
    pub source: u8,
    /// A core chip's points, by `ChipStat` index (empty for other items).
    pub chip_stats: Vec<u8>,
}

#[table(accessor = perk_roll)]
pub struct PerkRoll {
    #[primary_key]
    #[auto_inc]
    pub id: u64,
    #[index(btree)]
    pub item: u64,
    #[index(btree)]
    pub owner: u64,
    pub column: u8,
    pub option_a: u32,
    pub option_b: Option<u32>,
    pub selected: u8,
}

#[table(accessor = item_tuning)]
pub struct ItemTuning {
    #[primary_key]
    #[auto_inc]
    pub id: u64,
    #[index(btree)]
    pub item: u64,
    #[index(btree)]
    pub owner: u64,
    pub stat: u8,
    pub level: u8,
}

#[table(accessor = material_stack)]
pub struct MaterialStackRow {
    #[primary_key]
    #[auto_inc]
    pub id: u64,
    #[index(btree)]
    pub owner: u64,
    pub material: u16,
    pub amount: u64,
}

#[table(accessor = daily_yield)]
pub struct DailyYield {
    #[primary_key]
    #[auto_inc]
    pub id: u64,
    #[index(btree)]
    pub owner: u64,
    pub day: u32,
    pub material_tier: u8,
    pub amount: u64,
}

#[table(accessor = pattern_unlock)]
pub struct PatternUnlock {
    #[primary_key]
    #[auto_inc]
    pub id: u64,
    #[index(btree)]
    pub owner: u64,
    pub archetype: u32,
    pub unlocked: bool,
    pub unlocked_perks: Vec<u32>,
    pub dismantle_count: u16,
}

#[derive(SpacetimeType, Clone, Copy)]
pub struct ChipEntry {
    pub slot: u8,
    pub item: u64,
}

#[derive(SpacetimeType, Clone, Copy)]
pub struct PartDamage {
    pub item: u64,
    pub damage: u16,
}

#[table(accessor = vehicle)]
pub struct Vehicle {
    #[primary_key]
    pub id: u64,
    #[index(btree)]
    pub owner: u64,
    pub class: u32,
    pub name: String,
    pub frame_item: u64,
    /// 0 ok, 1 wrecked, 2 broken down.
    pub state: u8,
    pub loaner: bool,
    pub wreck_damage: Vec<PartDamage>,
}

/// Identities beyond an account's first: an identity provider's, once
/// linked (FATE-99). Its id_token signs in to the same account anywhere.
#[table(accessor = account_identity)]
pub struct AccountIdentity {
    #[primary_key]
    pub identity: Identity,
    #[index(btree)]
    pub account: u64,
}

/// An identity provider's account linked to ours (07a `account_link`):
/// `key` is `issuer` and `subject` joined by a newline, unique.
#[table(accessor = account_link)]
pub struct AccountLink {
    #[primary_key]
    #[auto_inc]
    pub id: u64,
    #[unique]
    pub key: String,
    #[index(btree)]
    pub account: u64,
    pub issuer: String,
    pub subject: String,
}

/// A pending link: the client's secret (hex), its account and when it
/// stops working. Private: nobody can read another's secret.
#[table(accessor = link_secret)]
pub struct LinkSecret {
    #[primary_key]
    pub secret: String,
    pub account: u64,
    pub until_ms: u64,
}

/// Identity providers whose tokens may link or sign in to accounts. Only
/// the publisher sets them (`allow_issuer`); SpacetimeDB's own anonymous
/// tokens are never on the list.
///
/// A row is an issuer, or an issuer and an audience (the provider's client
/// id for one of the game's applications) joined by a newline, as
/// `account_link` joins its key. A token counts only when both its issuer
/// and one of its audiences are on the list ([`oidc_allowed`]). A token
/// from an allowed issuer for any other audience is refused outright
/// ([`oidc_refused`]): SpacetimeDB derives the identity from the issuer and
/// subject alone, so it is the same identity as the player's own token and
/// would otherwise reach their account (FATE-99).
#[table(accessor = oidc_issuer)]
pub struct OidcIssuer {
    #[primary_key]
    pub issuer: String,
}

/// Whether a token from `issuer` for `audience` may link or sign in:
/// `allowed` says which `oidc_issuer` rows exist. SpacetimeDB has already
/// checked its signature against the issuer's published keys (JWKS) and
/// its expiry when the connection opened.
fn oidc_allowed(allowed: impl Fn(&str) -> bool, issuer: &str, audience: &[String]) -> bool {
    allowed(issuer) && audience.iter().any(|a| allowed(&format!("{issuer}\n{a}")))
}

/// Whether every call with this token is refused: its issuer is allowed but
/// none of its audiences is. Its identity is the one the same subject's
/// allowed token has, so treating it as anonymous would still find the
/// account that identity is bound to. Tokens of issuers not on the list
/// (SpacetimeDB's own anonymous ones) are not refused.
fn oidc_refused(allowed: impl Fn(&str) -> bool, issuer: &str, audience: &[String]) -> bool {
    allowed(issuer) && !oidc_allowed(allowed, issuer, audience)
}

#[table(accessor = activity_pity)]
pub struct ActivityPity {
    #[primary_key]
    #[auto_inc]
    pub id: u64,
    #[index(btree)]
    pub owner: u64,
    pub activity: u16,
    pub runs: u16,
}

/// An account's mmr in one activity (FATE-61).
#[table(accessor = activity_mmr)]
pub struct ActivityMmr {
    #[primary_key]
    #[auto_inc]
    pub id: u64,
    #[index(btree)]
    pub owner: u64,
    pub activity: u16,
    pub mmr: i32,
}

/// One player's result in a reported match (07a `match_result`, FATE-61).
#[table(accessor = match_result)]
pub struct MatchResult {
    #[primary_key]
    #[auto_inc]
    pub id: u64,
    #[index(btree)]
    pub match_id: u64,
    #[index(btree)]
    pub owner: u64,
    pub activity: u16,
    pub placement: u16,
    pub contribution: u32,
    pub mmr_before: i32,
    pub mmr_after: i32,
    /// bincode of `fate_meta::MatchResultRow`: the line and the receipt.
    pub row: Vec<u8>,
}

#[derive(SpacetimeType, Clone, Copy)]
pub struct MaterialAmount {
    pub material: u16,
    pub amount: u64,
}

#[table(accessor = project_progress)]
pub struct ProjectProgressRow {
    #[primary_key]
    #[auto_inc]
    pub id: u64,
    #[index(btree)]
    pub owner: u64,
    pub project: u16,
    pub materials_in: Vec<MaterialAmount>,
}

#[table(accessor = world)]
pub struct World {
    #[primary_key]
    pub id: u64,
    #[index(btree)]
    pub owner: u64,
    pub seed: u64,
    /// 0 player world, 1 settlement, 2 activity.
    pub kind: u8,
    pub settings_ron: String,
    pub gen_version: u16,
    pub members: Vec<u64>,
}

#[table(accessor = chunk_edit_log, index(accessor = by_chunk, btree(columns = [world, cx, cy, cz])))]
pub struct ChunkEditLog {
    #[primary_key]
    #[auto_inc]
    pub id: u64,
    #[index(btree)]
    pub world: u64,
    pub cx: i32,
    pub cy: i32,
    pub cz: i32,
    pub seq: u32,
    pub op_bytes: Vec<u8>,
}

#[table(accessor = chunk_snapshot, index(accessor = snap_by_chunk, btree(columns = [world, cx, cy, cz])))]
pub struct ChunkSnapshot {
    #[primary_key]
    #[auto_inc]
    pub id: u64,
    #[index(btree)]
    pub world: u64,
    pub cx: i32,
    pub cy: i32,
    pub cz: i32,
    pub upto_seq: u32,
    pub object_key: String,
}

#[table(accessor = match_queue)]
pub struct MatchQueue {
    #[primary_key]
    pub account: u64,
    pub ticket: u64,
    pub activity: u16,
    pub vehicle: u64,
    pub enqueued_ms: u64,
    pub mmr: i32,
}

/// A queued ticket's connection and absolute expiry. Claimed seats do not expire here.
#[table(accessor = queue_expiry, scheduled(expire_queue_ticket))]
pub struct QueueExpiry {
    #[primary_key]
    pub ticket: u64,
    pub scheduled_at: ScheduleAt,
    pub account: u64,
    pub connection: Option<ConnectionId>,
}

const QUEUE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5 * 60);

impl QueueExpiry {
    fn owns(&self, ticket: u64, disconnecting: Option<ConnectionId>) -> bool {
        self.ticket == ticket && disconnecting.is_none_or(|id| self.connection == Some(id))
    }
}

/// A player's place in a match that is starting or running (FATE-60).
#[table(accessor = match_player)]
pub struct MatchPlayer {
    #[primary_key]
    pub account: u64,
    pub match_id: u64,
    pub team: u8,
    /// The queue row it came from.
    pub ticket: u64,
    pub activity: u16,
    pub vehicle: u64,
    pub enqueued_ms: u64,
    pub mmr: i32,
    /// The signed join token; empty until the server is up.
    pub token: Vec<u8>,
}

#[table(accessor = match_instance)]
pub struct MatchInstance {
    #[primary_key]
    pub id: u64,
    pub activity: u16,
    /// 0 starting, 1 running, 2 closed, 3 reported.
    pub state: u8,
    /// The orchestrator that claimed it (its `server_key` id).
    pub orchestrator: u32,
    pub addr: String,
    pub claimed_ms: u64,
    pub players: Vec<u64>,
    /// The activity server that may report it (FATE-61), once registered.
    pub server_id: Option<u32>,
}

#[table(accessor = server_key)]
pub struct ServerKey {
    #[primary_key]
    pub server_id: u32,
    pub pubkey: Vec<u8>,
    /// 0 activity, 1 world, 2 orchestrator.
    pub role: u8,
    pub revoked: bool,
}

/// Each successful request's result, for idempotent repeats.
#[table(accessor = request_result)]
pub struct RequestResult {
    #[primary_key]
    pub request_id: u128,
    pub owner: u64,
    pub method: String,
    /// Hash of the call's arguments: a repeat must match.
    pub args_hash: u64,
    /// bincode of `fate_meta::engine::Outcome`.
    pub outcome: Vec<u8>,
}

#[table(accessor = audit_log)]
pub struct AuditLog {
    #[primary_key]
    #[auto_inc]
    pub id: u64,
    pub at_ms: u64,
    #[index(btree)]
    pub actor: u64,
    #[index(btree)]
    pub owner: u64,
    pub server: Option<u32>,
    pub request_id: u128,
    pub seq: u16,
    pub kind: u8,
    pub item: Option<u64>,
    pub vehicle: Option<u64>,
    pub material: Option<u16>,
    pub delta: i64,
    pub note: String,
}

// ---------------------------------------------------------------- views

fn me(ctx: &ViewContext) -> Option<u64> {
    my_account(ctx).map(|a| a.id)
}

/// Whether this is a dev build, for the publish script's check.
#[derive(SpacetimeType)]
pub struct BuildInfo {
    pub dev_build: bool,
    pub version: String,
}

#[view(accessor = build_info, public)]
fn build_info(ctx: &AnonymousViewContext) -> Option<BuildInfo> {
    ctx.db.config().id().find(0).map(|c| BuildInfo {
        dev_build: c.dev_build,
        version: env!("CARGO_PKG_VERSION").into(),
    })
}

#[view(accessor = my_account, public)]
fn my_account(ctx: &ViewContext) -> Option<Account> {
    let me = ctx.sender();
    ctx.db.account().identity().find(me).or_else(|| {
        let a = ctx.db.account_identity().identity().find(me)?.account;
        ctx.db.account().id().find(a)
    })
}

#[view(accessor = my_items, public)]
fn my_items(ctx: &ViewContext) -> Vec<ItemInstance> {
    me(ctx).map_or(vec![], |a| {
        ctx.db.item_instance().owner().filter(a).collect()
    })
}

#[view(accessor = my_perks, public)]
fn my_perks(ctx: &ViewContext) -> Vec<PerkRoll> {
    me(ctx).map_or(vec![], |a| ctx.db.perk_roll().owner().filter(a).collect())
}

#[view(accessor = my_tuning, public)]
fn my_tuning(ctx: &ViewContext) -> Vec<ItemTuning> {
    me(ctx).map_or(vec![], |a| ctx.db.item_tuning().owner().filter(a).collect())
}

#[view(accessor = my_materials, public)]
fn my_materials(ctx: &ViewContext) -> Vec<MaterialStackRow> {
    me(ctx).map_or(vec![], |a| {
        ctx.db.material_stack().owner().filter(a).collect()
    })
}

#[view(accessor = my_patterns, public)]
fn my_patterns(ctx: &ViewContext) -> Vec<PatternUnlock> {
    me(ctx).map_or(vec![], |a| {
        ctx.db.pattern_unlock().owner().filter(a).collect()
    })
}

#[view(accessor = my_garage, public)]
fn my_garage(ctx: &ViewContext) -> Vec<Vehicle> {
    me(ctx).map_or(vec![], |a| ctx.db.vehicle().owner().filter(a).collect())
}

/// Where the caller is between queueing and playing.
#[derive(SpacetimeType)]
pub struct MyTicket {
    pub activity: u16,
    pub vehicle: u64,
    pub enqueued_ms: u64,
    /// 0 while queued.
    pub match_id: u64,
    pub team: u8,
    /// Where to connect and what to present; empty until the server is up.
    pub addr: String,
    pub token: Vec<u8>,
}

#[view(accessor = my_ticket, public)]
fn my_ticket(ctx: &ViewContext) -> Option<MyTicket> {
    let a = me(ctx)?;
    if let Some(q) = ctx.db.match_queue().account().find(a) {
        return Some(MyTicket {
            activity: q.activity,
            vehicle: q.vehicle,
            enqueued_ms: q.enqueued_ms,
            match_id: 0,
            team: 0,
            addr: String::new(),
            token: vec![],
        });
    }
    let p = ctx.db.match_player().account().find(a)?;
    let m = ctx.db.match_instance().id().find(p.match_id)?;
    Some(MyTicket {
        activity: p.activity,
        vehicle: p.vehicle,
        enqueued_ms: p.enqueued_ms,
        match_id: p.match_id,
        team: p.team,
        addr: m.addr,
        token: p.token,
    })
}

// ---------------------------------------------------------------- content

fn rules() -> Arc<MetaRules> {
    static R: OnceLock<Arc<MetaRules>> = OnceLock::new();
    R.get_or_init(|| {
        Arc::new(
            MetaRules::from_ron(
                include_str!("../../../data/meta.ron"),
                include_str!("../../../data/rarity.ron"),
                include_str!("../../../data/crafting.ron"),
                include_str!("../../../data/garage.ron"),
                include_str!("../../../data/economy.ron"),
            )
            .expect("data/meta.ron, rarity.ron and crafting.ron parse"),
        )
    })
    .clone()
}

/// The content catalog and loot roller. The conformance build uses the
/// suite's fixtures. The production build uses the content bundle
/// (`content/content.ron`: catalog, loot, recipes).
fn content() -> (Arc<Catalog>, Arc<dyn LootRoller>) {
    #[cfg(feature = "conformance")]
    {
        (
            Arc::new(fate_meta::conformance::catalog()),
            Arc::new(fate_meta::conformance::FixtureRoller),
        )
    }
    #[cfg(not(feature = "conformance"))]
    {
        // The catalog, loot tables and perk pools, resolved by
        // `fate-tools docs-gen` from data/ (FATE-44, FATE-45).
        static CONTENT: OnceLock<(Arc<Catalog>, Arc<fate_meta::loot::LootLibrary>)> =
            OnceLock::new();
        let (catalog, loot) = CONTENT.get_or_init(|| {
            let c: fate_meta::content::Content =
                ron::from_str(include_str!("../content/content.ron"))
                    .expect("content/content.ron parses");
            (Arc::new(c.catalog), Arc::new(c.loot))
        });
        (catalog.clone(), loot.clone())
    }
}

/// ed25519 against `server_key`, loaded at the start of a call.
struct Keys(Vec<(u32, u8, [u8; 32])>);

fn role_code(r: ServerRole) -> u8 {
    match r {
        ServerRole::Activity => 0,
        ServerRole::World => 1,
        ServerRole::Orchestrator => 2,
    }
}

impl ServerVerifier for Keys {
    fn verify(&self, server_id: u32, role: ServerRole, msg: &[u8], sig: &[u8]) -> bool {
        let Some(&(_, _, pk)) = self
            .0
            .iter()
            .find(|k| k.0 == server_id && k.1 == role_code(role))
        else {
            return false;
        };
        let (Ok(key), Ok(sig)) = (
            ed25519_dalek::VerifyingKey::from_bytes(&pk),
            ed25519_dalek::Signature::from_slice(sig),
        ) else {
            return false;
        };
        key.verify_strict(msg, &sig).is_ok()
    }
}

// ---------------------------------------------------------------- codes

fn rarity_code(r: Rarity) -> u8 {
    r as u8
}
fn rarity_of(c: u8) -> Rarity {
    Rarity::ALL[(c as usize).min(4)]
}
fn source_code(s: ItemSource) -> u8 {
    match s {
        ItemSource::Drop => 0,
        ItemSource::Craft => 1,
        ItemSource::Breakdown => 2,
        ItemSource::Starter => 3,
        ItemSource::Import => 4,
    }
}
fn source_of(c: u8) -> ItemSource {
    [
        ItemSource::Drop,
        ItemSource::Craft,
        ItemSource::Breakdown,
        ItemSource::Starter,
        ItemSource::Import,
    ][(c as usize).min(4)]
}
fn state_code(s: VehicleState) -> u8 {
    match s {
        VehicleState::Ok => 0,
        VehicleState::Wrecked => 1,
        VehicleState::BrokenDown => 2,
    }
}
fn state_of(c: u8) -> VehicleState {
    [
        VehicleState::Ok,
        VehicleState::Wrecked,
        VehicleState::BrokenDown,
    ][(c as usize).min(2)]
}
fn match_state_code(s: MatchState) -> u8 {
    match s {
        MatchState::Starting => 0,
        MatchState::Running => 1,
        MatchState::Closed => 2,
        MatchState::Reported => 3,
    }
}
fn match_state_of(c: u8) -> MatchState {
    [
        MatchState::Starting,
        MatchState::Running,
        MatchState::Closed,
        MatchState::Reported,
    ][(c as usize).min(3)]
}
fn kind_code(k: WorldKind) -> u8 {
    match k {
        WorldKind::PlayerWorld => 0,
        WorldKind::Settlement => 1,
        WorldKind::Activity => 2,
    }
}
fn kind_of(c: u8) -> WorldKind {
    [
        WorldKind::PlayerWorld,
        WorldKind::Settlement,
        WorldKind::Activity,
    ][(c as usize).min(2)]
}
fn audit_code(k: AuditKind) -> u8 {
    match k {
        AuditKind::ItemCreated => 0,
        AuditKind::ItemDestroyed => 1,
        AuditKind::ItemChanged => 2,
        AuditKind::Material => 3,
        AuditKind::Vehicle => 4,
        AuditKind::Match => 5,
    }
}

// ---------------------------------------------------------------- Db

/// The engine's storage over this module's tables, inside one transaction.
struct TxDb<'a> {
    tx: &'a TxContext,
    now_ms: u64,
    queue_connection: Option<ConnectionId>,
}

impl TxDb<'_> {
    fn config(&self) -> Config {
        self.tx.db.config().id().find(0).expect("init ran")
    }
}

impl Db for TxDb<'_> {
    fn now_ms(&self) -> u64 {
        self.now_ms
    }

    fn next_id(&mut self) -> u64 {
        let mut c = self.config();
        let id = c.next_id;
        c.next_id += 1;
        self.tx.db.config().id().update(c);
        id
    }

    fn account(&self, id: AccountId) -> Option<AccountRow> {
        self.tx.db.account().id().find(id).map(|a| AccountRow {
            display_name: a.display_name,
            sandbox: false,
            utilities: a.utilities,
            created_ms: a.created_ms,
            last_claim: a.last_claim_end.zip(a.last_claim_at),
            selected: a.selected_vehicle,
            bucket: (a.bucket_milli, a.bucket_at_ms),
            lineage: a.lineage.map(LineageId),
            chips: a
                .chips
                .iter()
                .map(|c| (ChipSlot::ALL[(c.slot as usize).min(3)], c.item))
                .collect(),
        })
    }

    fn put_account(&mut self, id: AccountId, row: AccountRow) {
        // The identity is set by `SignIn` before the engine sees the row.
        let mut a = self.tx.db.account().id().find(id).expect("signed in");
        a.display_name = row.display_name;
        a.utilities = row.utilities;
        a.created_ms = row.created_ms;
        a.last_claim_end = row.last_claim.map(|x| x.0);
        a.last_claim_at = row.last_claim.map(|x| x.1);
        a.selected_vehicle = row.selected;
        a.bucket_milli = row.bucket.0;
        a.bucket_at_ms = row.bucket.1;
        a.lineage = row.lineage.map(|l| l.0);
        a.chips = row
            .chips
            .iter()
            .map(|(slot, item)| ChipEntry {
                slot: ChipSlot::ALL.iter().position(|x| x == slot).unwrap_or(0) as u8,
                item: *item,
            })
            .collect();
        self.tx.db.account().id().update(a);
    }

    fn item(&self, id: ItemId) -> Option<ItemRow> {
        let i = self.tx.db.item_instance().id().find(id)?;
        Some(self.assemble(i))
    }

    fn put_item(&mut self, id: ItemId, row: ItemRow) {
        let db = &self.tx.db;
        let inst = ItemInstance {
            id,
            owner: row.owner,
            archetype: row.archetype.0,
            rarity: rarity_code(row.rarity),
            condition: row.condition,
            origin: row.origin.map(|o| o.0),
            sandbox: row.sandbox,
            equipped_vehicle: row.equipped.map_or(0, |e| e.0),
            equipped_slot: row.equipped.map_or(0, |e| e.1.0),
            source: source_code(row.source),
            chip_stats: if row.chip_stats.is_empty() {
                vec![]
            } else {
                ChipStat::ALL
                    .map(|s| row.chip_stats.iter().find(|x| x.0 == s).map_or(0, |x| x.1))
                    .to_vec()
            },
        };
        if db.item_instance().id().find(id).is_some() {
            db.item_instance().id().update(inst);
        } else {
            db.item_instance().insert(inst);
        }
        // Perks and tuning: rewrite only what changed, so views see
        // updates rather than churn.
        let old: Vec<PerkRoll> = db.perk_roll().item().filter(id).collect();
        for p in &row.perks {
            let new = PerkRoll {
                id: 0,
                item: id,
                owner: row.owner,
                column: p.column,
                option_a: p.options.first().map_or(0, |x| x.0),
                option_b: p.options.get(1).map(|x| x.0),
                selected: p.selected,
            };
            match old.iter().find(|o| o.column == p.column) {
                Some(o)
                    if o.option_a == new.option_a
                        && o.option_b == new.option_b
                        && o.selected == new.selected
                        && o.owner == new.owner => {}
                Some(o) => {
                    db.perk_roll().id().update(PerkRoll { id: o.id, ..new });
                }
                None => {
                    db.perk_roll().insert(new);
                }
            }
        }
        for o in old
            .iter()
            .filter(|o| !row.perks.iter().any(|p| p.column == o.column))
        {
            db.perk_roll().id().delete(o.id);
        }
        let old: Vec<ItemTuning> = db.item_tuning().item().filter(id).collect();
        for &(stat, level) in &row.tuning {
            match old.iter().find(|o| o.stat == stat.0) {
                Some(o) if o.level == level && o.owner == row.owner => {}
                Some(o) => {
                    db.item_tuning().id().update(ItemTuning {
                        id: o.id,
                        item: id,
                        owner: row.owner,
                        stat: stat.0,
                        level,
                    });
                }
                None => {
                    db.item_tuning().insert(ItemTuning {
                        id: 0,
                        item: id,
                        owner: row.owner,
                        stat: stat.0,
                        level,
                    });
                }
            }
        }
    }

    fn delete_item(&mut self, id: ItemId) {
        let db = &self.tx.db;
        db.item_instance().id().delete(id);
        for p in db.perk_roll().item().filter(id).collect::<Vec<_>>() {
            db.perk_roll().id().delete(p.id);
        }
        for t in db.item_tuning().item().filter(id).collect::<Vec<_>>() {
            db.item_tuning().id().delete(t.id);
        }
    }

    fn items_of(&self, owner: AccountId) -> Vec<(ItemId, ItemRow)> {
        let mut v: Vec<_> = self
            .tx
            .db
            .item_instance()
            .owner()
            .filter(owner)
            .map(|i| (i.id, self.assemble(i)))
            .collect();
        v.sort_by_key(|x| x.0);
        v
    }

    fn items_on(&self, vehicle: VehicleId) -> Vec<(ItemId, ItemRow)> {
        if vehicle == 0 {
            return vec![];
        }
        let mut v: Vec<_> = self
            .tx
            .db
            .item_instance()
            .equipped_vehicle()
            .filter(vehicle)
            .map(|i| (i.id, self.assemble(i)))
            .collect();
        v.sort_by_key(|x| x.0);
        v
    }

    fn material(&self, owner: AccountId, m: MaterialId) -> u64 {
        self.tx
            .db
            .material_stack()
            .owner()
            .filter(owner)
            .find(|s| s.material == m.0)
            .map_or(0, |s| s.amount)
    }

    fn set_material(&mut self, owner: AccountId, m: MaterialId, amount: u64) {
        let db = &self.tx.db;
        let row = db
            .material_stack()
            .owner()
            .filter(owner)
            .find(|s| s.material == m.0);
        match (row, amount) {
            (Some(r), 0) => {
                db.material_stack().id().delete(r.id);
            }
            (Some(r), n) => {
                db.material_stack()
                    .id()
                    .update(MaterialStackRow { amount: n, ..r });
            }
            (None, 0) => {}
            (None, n) => {
                db.material_stack().insert(MaterialStackRow {
                    id: 0,
                    owner,
                    material: m.0,
                    amount: n,
                });
            }
        }
    }

    fn materials_of(&self, owner: AccountId) -> Vec<MaterialStack> {
        let mut v: Vec<_> = self
            .tx
            .db
            .material_stack()
            .owner()
            .filter(owner)
            .map(|s| MaterialStack {
                material: MaterialId(s.material),
                amount: s.amount,
            })
            .collect();
        v.sort_by_key(|s| s.material);
        v
    }

    fn daily(&self, owner: AccountId, day: u32, tier: Rarity) -> u64 {
        self.tx
            .db
            .daily_yield()
            .owner()
            .filter(owner)
            .find(|d| d.day == day && d.material_tier == rarity_code(tier))
            .map_or(0, |d| d.amount)
    }

    fn set_daily(&mut self, owner: AccountId, day: u32, tier: Rarity, amount: u64) {
        let db = &self.tx.db;
        match db
            .daily_yield()
            .owner()
            .filter(owner)
            .find(|d| d.day == day && d.material_tier == rarity_code(tier))
        {
            Some(r) => {
                db.daily_yield().id().update(DailyYield { amount, ..r });
            }
            None => {
                db.daily_yield().insert(DailyYield {
                    id: 0,
                    owner,
                    day,
                    material_tier: rarity_code(tier),
                    amount,
                });
            }
        }
    }

    fn pattern(&self, owner: AccountId, a: ArchetypeId) -> Option<PatternRow> {
        self.tx
            .db
            .pattern_unlock()
            .owner()
            .filter(owner)
            .find(|p| p.archetype == a.0)
            .map(|p| PatternRow {
                unlocked: p.unlocked,
                dismantle_count: p.dismantle_count,
                perks: p.unlocked_perks.into_iter().map(PerkId).collect(),
            })
    }

    fn put_pattern(&mut self, owner: AccountId, a: ArchetypeId, row: PatternRow) {
        let db = &self.tx.db;
        let new = PatternUnlock {
            id: 0,
            owner,
            archetype: a.0,
            unlocked: row.unlocked,
            unlocked_perks: row.perks.iter().map(|p| p.0).collect(),
            dismantle_count: row.dismantle_count,
        };
        match db
            .pattern_unlock()
            .owner()
            .filter(owner)
            .find(|p| p.archetype == a.0)
        {
            Some(r) => {
                db.pattern_unlock()
                    .id()
                    .update(PatternUnlock { id: r.id, ..new });
            }
            None => {
                db.pattern_unlock().insert(new);
            }
        }
    }

    fn patterns_of(&self, owner: AccountId) -> Vec<(ArchetypeId, PatternRow)> {
        let mut v: Vec<_> = self
            .tx
            .db
            .pattern_unlock()
            .owner()
            .filter(owner)
            .map(|p| {
                (
                    ArchetypeId(p.archetype),
                    PatternRow {
                        unlocked: p.unlocked,
                        dismantle_count: p.dismantle_count,
                        perks: p.unlocked_perks.into_iter().map(PerkId).collect(),
                    },
                )
            })
            .collect();
        v.sort_by_key(|x| x.0);
        v
    }

    fn vehicle(&self, id: VehicleId) -> Option<VehicleRow> {
        self.tx.db.vehicle().id().find(id).map(vehicle_row)
    }

    fn put_vehicle(&mut self, id: VehicleId, row: VehicleRow) {
        let db = &self.tx.db;
        let v = Vehicle {
            id,
            owner: row.owner,
            class: row.class.0,
            name: row.name,
            frame_item: row.frame_item,
            state: state_code(row.state),
            loaner: row.loaner,
            wreck_damage: row
                .wreck_damage
                .iter()
                .map(|&(item, damage)| PartDamage { item, damage })
                .collect(),
        };
        if db.vehicle().id().find(id).is_some() {
            db.vehicle().id().update(v);
        } else {
            db.vehicle().insert(v);
        }
    }

    fn vehicles_of(&self, owner: AccountId) -> Vec<(VehicleId, VehicleRow)> {
        let mut v: Vec<_> = self
            .tx
            .db
            .vehicle()
            .owner()
            .filter(owner)
            .map(|v| (v.id, vehicle_row(v)))
            .collect();
        v.sort_by_key(|x| x.0);
        v
    }

    fn mmr(&self, owner: AccountId, activity: ActivityId) -> Option<i32> {
        self.tx
            .db
            .activity_mmr()
            .owner()
            .filter(owner)
            .find(|p| p.activity == activity.0)
            .map(|p| p.mmr)
    }

    fn set_mmr(&mut self, owner: AccountId, activity: ActivityId, mmr: i32) {
        let db = &self.tx.db;
        match db
            .activity_mmr()
            .owner()
            .filter(owner)
            .find(|p| p.activity == activity.0)
        {
            Some(r) => {
                db.activity_mmr().id().update(ActivityMmr { mmr, ..r });
            }
            None => {
                db.activity_mmr().insert(ActivityMmr {
                    id: 0,
                    owner,
                    activity: activity.0,
                    mmr,
                });
            }
        }
    }

    fn match_result(&self, match_id: u64, owner: AccountId) -> Option<MatchResultRow> {
        let r = self
            .tx
            .db
            .match_result()
            .match_id()
            .filter(match_id)
            .find(|r| r.owner == owner)?;
        wire::decode(&r.row).ok()
    }

    fn put_match_result(&mut self, row: MatchResultRow) {
        let db = &self.tx.db;
        let owner = row.line.account;
        if let Some(old) = db
            .match_result()
            .match_id()
            .filter(row.match_id)
            .find(|r| r.owner == owner)
        {
            db.match_result().id().delete(old.id);
        }
        db.match_result().insert(MatchResult {
            id: 0,
            match_id: row.match_id,
            owner,
            activity: row.activity.0,
            placement: row.line.placement,
            contribution: row.line.contribution,
            mmr_before: row.mmr_before,
            mmr_after: row.mmr_after,
            row: wire::encode(&row),
        });
    }

    fn link_secret(&self, secret: &[u8; 16]) -> Option<(AccountId, u64)> {
        self.tx
            .db
            .link_secret()
            .secret()
            .find(hex(secret))
            .map(|l| (l.account, l.until_ms))
    }

    fn set_link_secret(&mut self, secret: [u8; 16], link: Option<(AccountId, u64)>) {
        let db = &self.tx.db;
        db.link_secret().secret().delete(hex(&secret));
        if let Some((account, until_ms)) = link {
            db.link_secret().insert(LinkSecret {
                secret: hex(&secret),
                account,
                until_ms,
            });
        }
    }

    fn account_link(&self, issuer: &str, subject: &str) -> Option<AccountId> {
        self.tx
            .db
            .account_link()
            .key()
            .find(format!("{issuer}\n{subject}"))
            .map(|l| l.account)
    }

    fn put_account_link(&mut self, issuer: &str, subject: &str, account: AccountId) {
        self.tx.db.account_link().insert(AccountLink {
            id: 0,
            key: format!("{issuer}\n{subject}"),
            account,
            issuer: issuer.into(),
            subject: subject.into(),
        });
    }

    fn pity(&self, owner: AccountId, activity: ActivityId) -> u16 {
        self.tx
            .db
            .activity_pity()
            .owner()
            .filter(owner)
            .find(|p| p.activity == activity.0)
            .map_or(0, |p| p.runs)
    }

    fn set_pity(&mut self, owner: AccountId, activity: ActivityId, runs: u16) {
        let db = &self.tx.db;
        match db
            .activity_pity()
            .owner()
            .filter(owner)
            .find(|p| p.activity == activity.0)
        {
            Some(r) => {
                db.activity_pity().id().update(ActivityPity { runs, ..r });
            }
            None => {
                db.activity_pity().insert(ActivityPity {
                    id: 0,
                    owner,
                    activity: activity.0,
                    runs,
                });
            }
        }
    }

    fn project(&self, owner: AccountId, p: ProjectId) -> Vec<(MaterialId, u64)> {
        self.tx
            .db
            .project_progress()
            .owner()
            .filter(owner)
            .find(|r| r.project == p.0)
            .map_or(vec![], |r| {
                r.materials_in
                    .iter()
                    .map(|m| (MaterialId(m.material), m.amount))
                    .collect()
            })
    }

    fn put_project(&mut self, owner: AccountId, p: ProjectId, mats: Vec<(MaterialId, u64)>) {
        let db = &self.tx.db;
        let materials_in = mats
            .iter()
            .map(|&(m, amount)| MaterialAmount {
                material: m.0,
                amount,
            })
            .collect();
        match db
            .project_progress()
            .owner()
            .filter(owner)
            .find(|r| r.project == p.0)
        {
            Some(r) => {
                db.project_progress()
                    .id()
                    .update(ProjectProgressRow { materials_in, ..r });
            }
            None => {
                db.project_progress().insert(ProjectProgressRow {
                    id: 0,
                    owner,
                    project: p.0,
                    materials_in,
                });
            }
        }
    }

    fn world(&self, id: WorldId) -> Option<WorldRow> {
        self.tx.db.world().id().find(id).map(|w| WorldRow {
            owner: w.owner,
            members: w.members,
            seed: w.seed,
            settings: WorldSettings {
                kind: kind_of(w.kind),
                settings_ron: w.settings_ron,
                gen_version: w.gen_version,
            },
        })
    }

    fn put_world(&mut self, id: WorldId, row: WorldRow) {
        let db = &self.tx.db;
        let w = World {
            id,
            owner: row.owner,
            seed: row.seed,
            kind: kind_code(row.settings.kind),
            settings_ron: row.settings.settings_ron,
            gen_version: row.settings.gen_version,
            members: row.members,
        };
        if db.world().id().find(id).is_some() {
            db.world().id().update(w);
        } else {
            db.world().insert(w);
        }
    }

    fn chunks(&self, w: WorldId) -> Vec<ChunkCoord> {
        let mut v: Vec<ChunkCoord> = self
            .tx
            .db
            .chunk_edit_log()
            .world()
            .filter(w)
            .map(|e| ChunkCoord {
                x: e.cx,
                y: e.cy,
                z: e.cz,
            })
            .chain(
                self.tx
                    .db
                    .chunk_snapshot()
                    .world()
                    .filter(w)
                    .map(|s| ChunkCoord {
                        x: s.cx,
                        y: s.cy,
                        z: s.cz,
                    }),
            )
            .collect();
        v.sort();
        v.dedup();
        v
    }

    fn chunk_len(&self, w: WorldId, c: ChunkCoord) -> u32 {
        self.tx
            .db
            .chunk_edit_log()
            .by_chunk()
            .filter((w, c.x, c.y, c.z))
            .count() as u32
    }

    fn append_edits(&mut self, w: WorldId, c: ChunkCoord, from: u32, edits: &[EditRecord]) {
        for (i, e) in edits.iter().enumerate() {
            self.tx.db.chunk_edit_log().insert(ChunkEditLog {
                id: 0,
                world: w,
                cx: c.x,
                cy: c.y,
                cz: c.z,
                seq: from + i as u32,
                op_bytes: e.0.to_vec(),
            });
        }
    }

    fn edits_from(&self, w: WorldId, c: ChunkCoord, from: u32) -> Vec<(u32, EditRecord)> {
        let mut v: Vec<_> = self
            .tx
            .db
            .chunk_edit_log()
            .by_chunk()
            .filter((w, c.x, c.y, c.z))
            .filter(|e| e.seq >= from)
            .map(|e| {
                let mut b = [0u8; 16];
                b.copy_from_slice(&e.op_bytes[..16]);
                (e.seq, EditRecord(b))
            })
            .collect();
        v.sort_by_key(|x| x.0);
        v
    }

    fn snapshot(&self, w: WorldId, c: ChunkCoord) -> Option<SnapshotRef> {
        self.tx
            .db
            .chunk_snapshot()
            .snap_by_chunk()
            .filter((w, c.x, c.y, c.z))
            .next()
            .map(|s| SnapshotRef {
                upto_seq: s.upto_seq,
                object_key: s.object_key,
            })
    }

    fn put_snapshot(&mut self, w: WorldId, c: ChunkCoord, s: SnapshotRef) {
        let db = &self.tx.db;
        for old in db
            .chunk_snapshot()
            .snap_by_chunk()
            .filter((w, c.x, c.y, c.z))
            .collect::<Vec<_>>()
        {
            db.chunk_snapshot().id().delete(old.id);
        }
        db.chunk_snapshot().insert(ChunkSnapshot {
            id: 0,
            world: w,
            cx: c.x,
            cy: c.y,
            cz: c.z,
            upto_seq: s.upto_seq,
            object_key: s.object_key,
        });
    }

    fn ticket(&self, owner: AccountId) -> Option<QueueEntry> {
        let q = self.tx.db.match_queue().account().find(owner)?;
        Some(queue_entry(&q))
    }

    fn queue(&self) -> Vec<(AccountId, QueueEntry)> {
        let mut v: Vec<_> = self
            .tx
            .db
            .match_queue()
            .iter()
            .map(|q| (q.account, queue_entry(&q)))
            .collect();
        v.sort_by_key(|(_, q)| q.ticket);
        v
    }

    fn seat(&self, owner: AccountId) -> Option<Seat> {
        let p = self.tx.db.match_player().account().find(owner)?;
        Some(Seat {
            match_id: p.match_id,
            team: p.team,
            entry: QueueEntry {
                ticket: p.ticket,
                activity: ActivityId(p.activity),
                vehicle: p.vehicle,
                enqueued_ms: p.enqueued_ms,
                mmr: p.mmr,
            },
            token: p.token,
        })
    }

    fn set_seat(&mut self, owner: AccountId, s: Option<Seat>) {
        let db = &self.tx.db;
        db.match_player().account().delete(owner);
        if let Some(s) = s {
            db.match_player().insert(MatchPlayer {
                account: owner,
                match_id: s.match_id,
                team: s.team,
                ticket: s.entry.ticket,
                activity: s.entry.activity.0,
                vehicle: s.entry.vehicle,
                enqueued_ms: s.entry.enqueued_ms,
                mmr: s.entry.mmr,
                token: s.token,
            });
        }
    }

    fn match_row(&self, id: u64) -> Option<MatchRow> {
        self.tx.db.match_instance().id().find(id).map(match_row)
    }

    fn open_matches(&self) -> Vec<(u64, MatchRow)> {
        let mut v: Vec<_> = self
            .tx
            .db
            .match_instance()
            .iter()
            .map(|m| (m.id, match_row(m)))
            .filter(|(_, m)| m.state != MatchState::Closed)
            .collect();
        v.sort_by_key(|(id, _)| *id);
        v
    }

    fn put_match(&mut self, id: u64, row: MatchRow) {
        let db = &self.tx.db;
        db.match_instance().id().delete(id);
        db.match_instance().insert(MatchInstance {
            id,
            activity: row.activity.0,
            state: match_state_code(row.state),
            orchestrator: row.orchestrator,
            addr: row.addr,
            claimed_ms: row.claimed_ms,
            players: row.players,
            server_id: row.server_id,
        });
    }

    fn set_ticket(&mut self, owner: AccountId, t: Option<QueueEntry>) {
        let db = &self.tx.db;
        if let Some(old) = db.match_queue().account().find(owner) {
            db.queue_expiry().ticket().delete(old.ticket);
            db.match_queue().account().delete(owner);
        }
        if let Some(t) = t {
            db.queue_expiry().insert(QueueExpiry {
                ticket: t.ticket,
                scheduled_at: (self.tx.timestamp + QUEUE_TIMEOUT).into(),
                account: owner,
                connection: self.queue_connection,
            });
            db.match_queue().insert(MatchQueue {
                account: owner,
                ticket: t.ticket,
                activity: t.activity.0,
                vehicle: t.vehicle,
                enqueued_ms: t.enqueued_ms,
                mmr: t.mmr,
            });
        }
    }

    fn request(&self, req: RequestId) -> Option<StoredRequest> {
        let r = self.tx.db.request_result().request_id().find(req)?;
        Some(StoredRequest {
            owner: r.owner,
            method: r.method,
            args: r.args_hash,
            outcome: wire::decode::<Outcome>(&r.outcome).ok()?,
        })
    }

    fn put_request(&mut self, req: RequestId, r: StoredRequest) {
        self.tx.db.request_result().request_id().delete(req);
        self.tx.db.request_result().insert(RequestResult {
            request_id: req,
            owner: r.owner,
            method: r.method,
            args_hash: r.args,
            outcome: wire::encode(&r.outcome),
        });
    }

    fn audit_rows(&self, owner: Option<AccountId>, since_ms: u64) -> Vec<AuditRow> {
        let rows: Vec<AuditLog> = match owner {
            Some(o) => self.tx.db.audit_log().owner().filter(o).collect(),
            None => self.tx.db.audit_log().iter().collect(),
        };
        let mut v: Vec<AuditRow> = rows
            .into_iter()
            .filter(|r| r.at_ms >= since_ms)
            .map(audit_row)
            .collect();
        v.sort_by_key(|r| r.id);
        v
    }

    fn audit_of(&self, req: RequestId) -> Vec<AuditRow> {
        let mut v: Vec<AuditRow> = self
            .tx
            .db
            .audit_log()
            .iter()
            .filter(|r| r.request_id == req)
            .map(audit_row)
            .collect();
        v.sort_by_key(|r| r.id);
        v
    }

    fn all_items(&self) -> Vec<ItemId> {
        self.tx.db.item_instance().iter().map(|i| i.id).collect()
    }

    fn all_stacks(&self) -> Vec<((AccountId, MaterialId), u64)> {
        self.tx
            .db
            .material_stack()
            .iter()
            .map(|s| ((s.owner, MaterialId(s.material)), s.amount))
            .collect()
    }

    fn audit(&mut self, row: AuditRow) {
        self.tx.db.audit_log().insert(AuditLog {
            id: 0,
            at_ms: row.at_ms,
            actor: row.actor,
            owner: row.owner,
            server: row.server,
            request_id: row.request_id,
            seq: row.seq,
            kind: audit_code(row.kind),
            item: row.item,
            vehicle: row.vehicle,
            material: row.material.map(|m| m.0),
            delta: row.delta,
            note: row.note,
        });
    }
}

impl TxDb<'_> {
    fn assemble(&self, i: ItemInstance) -> ItemRow {
        let mut perks: Vec<PerkSlotRoll> = self
            .tx
            .db
            .perk_roll()
            .item()
            .filter(i.id)
            .map(|p| PerkSlotRoll {
                column: p.column,
                options: std::iter::once(PerkId(p.option_a))
                    .chain(p.option_b.map(PerkId))
                    .collect(),
                selected: p.selected,
            })
            .collect();
        perks.sort_by_key(|p| p.column);
        let mut tuning: Vec<(StatId, u8)> = self
            .tx
            .db
            .item_tuning()
            .item()
            .filter(i.id)
            .map(|t| (StatId(t.stat), t.level))
            .collect();
        tuning.sort();
        ItemRow {
            owner: i.owner,
            archetype: ArchetypeId(i.archetype),
            rarity: rarity_of(i.rarity),
            perks,
            tuning,
            condition: i.condition,
            origin: i.origin.map(OriginId),
            sandbox: i.sandbox,
            equipped: (i.equipped_vehicle != 0)
                .then_some((i.equipped_vehicle, MountSlot(i.equipped_slot))),
            source: source_of(i.source),
            chip_stats: ChipStat::ALL
                .iter()
                .zip(i.chip_stats.iter())
                .filter(|(_, p)| **p > 0)
                .map(|(s, p)| (*s, *p))
                .collect(),
        }
    }
}

fn match_row(m: MatchInstance) -> MatchRow {
    MatchRow {
        activity: ActivityId(m.activity),
        state: match_state_of(m.state),
        orchestrator: m.orchestrator,
        addr: m.addr,
        claimed_ms: m.claimed_ms,
        players: m.players,
        server_id: m.server_id,
    }
}

fn queue_entry(q: &MatchQueue) -> QueueEntry {
    QueueEntry {
        ticket: q.ticket,
        activity: ActivityId(q.activity),
        vehicle: q.vehicle,
        enqueued_ms: q.enqueued_ms,
        mmr: q.mmr,
    }
}

fn audit_row(r: AuditLog) -> AuditRow {
    AuditRow {
        id: r.id,
        at_ms: r.at_ms,
        actor: r.actor,
        owner: r.owner,
        server: r.server,
        request_id: r.request_id,
        seq: r.seq,
        kind: [
            AuditKind::ItemCreated,
            AuditKind::ItemDestroyed,
            AuditKind::ItemChanged,
            AuditKind::Material,
            AuditKind::Vehicle,
            AuditKind::Match,
        ][(r.kind as usize).min(5)],
        item: r.item,
        vehicle: r.vehicle,
        material: r.material.map(MaterialId),
        delta: r.delta,
        note: r.note,
    }
}

fn vehicle_row(v: Vehicle) -> VehicleRow {
    VehicleRow {
        owner: v.owner,
        class: VehicleClass(v.class),
        name: v.name,
        frame_item: v.frame_item,
        state: state_of(v.state),
        loaner: v.loaner,
        wreck_damage: v.wreck_damage.iter().map(|d| (d.item, d.damage)).collect(),
    }
}

// ---------------------------------------------------------------- entry points

#[reducer(init)]
pub fn init(ctx: &ReducerContext) {
    ctx.db.config().insert(Config {
        id: 0,
        owner: ctx.sender(),
        seed: ctx.random(),
        next_id: 1,
        clock_offset_ms: 0,
        dev_build: cfg!(feature = "dev"),
    });
}

fn remove_queued_ticket(
    ctx: &ReducerContext,
    expiry: &QueueExpiry,
    disconnecting: Option<ConnectionId>,
) {
    let Some(ticket) = ctx.db.match_queue().account().find(expiry.account) else {
        return;
    };
    if !expiry.owns(ticket.ticket, disconnecting) {
        return;
    }
    ctx.db.match_queue().account().delete(expiry.account);
    ctx.db.queue_expiry().ticket().delete(ticket.ticket);
    if let Some(mut account) = ctx.db.account().id().find(expiry.account)
        && account.selected_vehicle == Some(ticket.vehicle)
    {
        account.selected_vehicle = None;
        ctx.db.account().id().update(account);
    }
}

#[reducer(client_disconnected)]
pub fn leave_queue_on_disconnect(ctx: &ReducerContext) {
    let Some(connection) = ctx.connection_id() else {
        return;
    };
    if let Some(account) = ctx.db.account().identity().find(ctx.sender())
        && let Some(ticket) = ctx.db.match_queue().account().find(account.id)
        && let Some(expiry) = ctx.db.queue_expiry().ticket().find(ticket.ticket)
    {
        remove_queued_ticket(ctx, &expiry, Some(connection));
    }
}

#[reducer]
pub fn expire_queue_ticket(ctx: &ReducerContext, expiry: QueueExpiry) {
    if ctx.sender() == ctx.database_identity() {
        remove_queued_ticket(ctx, &expiry, None);
    }
}

#[cfg(test)]
mod oidc_tests {
    use super::*;

    #[test]
    fn a_token_needs_its_issuer_and_one_of_its_audiences_on_the_list() {
        let iss = "https://fate-playtest.us.auth0.com/";
        let rows = [
            iss.to_string(),
            format!("{iss}\n9fhUHCcEweW210WQpWNQ1Rf5Kwoy74sx"),
            format!("{iss}\naguoCcwME5ST5NIBcuIRKBC1wR0Xww6w"),
            "http://127.0.0.1:8090\nfate".to_string(),
        ];
        let allowed = |k: &str| rows.iter().any(|r| r == k);
        let aud = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(oidc_allowed(
            allowed,
            iss,
            &aud(&["9fhUHCcEweW210WQpWNQ1Rf5Kwoy74sx"])
        ));
        assert!(oidc_allowed(
            allowed,
            iss,
            &aud(&["https://api.example", "aguoCcwME5ST5NIBcuIRKBC1wR0Xww6w"])
        ));
        // Another application in the same tenant, or none at all.
        assert!(!oidc_allowed(allowed, iss, &aud(&["someone-elses-app"])));
        assert!(!oidc_allowed(allowed, iss, &[]));
        // An audience row alone does not allow its issuer.
        assert!(!oidc_allowed(
            allowed,
            "http://127.0.0.1:8090",
            &aud(&["fate"])
        ));
        // The issuer is compared exactly: Auth0's ends with a slash.
        assert!(!oidc_allowed(
            allowed,
            iss.trim_end_matches('/'),
            &aud(&["9fhUHCcEweW210WQpWNQ1Rf5Kwoy74sx"])
        ));
        // Refused outright: an allowed issuer with another audience, or none.
        assert!(oidc_refused(allowed, iss, &aud(&["someone-elses-app"])));
        assert!(oidc_refused(allowed, iss, &[]));
        assert!(!oidc_refused(
            allowed,
            iss,
            &aud(&["aguoCcwME5ST5NIBcuIRKBC1wR0Xww6w"])
        ));
        // An issuer not on the list (SpacetimeDB's anonymous tokens) is
        // only anonymous, not refused.
        assert!(!oidc_refused(allowed, "localhost", &aud(&["spacetimedb"])));
    }
}

#[cfg(test)]
mod queue_expiry_tests {
    use super::*;

    #[test]
    fn an_old_ticket_or_unrelated_socket_cannot_clear_the_queue() {
        let owner = ConnectionId::from_u128(1);
        let entry = QueueExpiry {
            ticket: 7,
            scheduled_at: spacetimedb::Timestamp::UNIX_EPOCH.into(),
            account: 1,
            connection: Some(owner),
        };
        assert!(entry.owns(7, Some(owner)));
        assert!(entry.owns(7, None));
        assert!(!entry.owns(8, None));
        assert!(!entry.owns(7, Some(ConnectionId::from_u128(2))));
    }
}

/// Allows or refuses an identity provider's tokens for linking and signing
/// in (FATE-99, ADR 0016): `issuer` is the issuer, or the issuer and an
/// audience joined by a newline (see [`OidcIssuer`]). Only the publisher
/// may call it.
#[reducer]
pub fn allow_issuer(ctx: &ReducerContext, issuer: String, allowed: bool) -> Result<(), String> {
    let owner = ctx.db.config().id().find(0).ok_or("not initialised")?.owner;
    if ctx.sender() != owner {
        return Err("Unauthorized".into());
    }
    ctx.db.oidc_issuer().issuer().delete(issuer.clone());
    if allowed {
        ctx.db.oidc_issuer().insert(OidcIssuer { issuer });
    }
    Ok(())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Registers or revokes a trusted server's ed25519 key (`fate-tools admin
/// register-server`). Only the publisher may call it, in every build: a
/// key lets a server grant loot, so nobody else can add one.
#[reducer]
pub fn register_server(
    ctx: &ReducerContext,
    server_id: u32,
    pubkey: Vec<u8>,
    role: u8,
    revoked: bool,
) -> Result<(), String> {
    let owner = ctx.db.config().id().find(0).ok_or("not initialised")?.owner;
    if ctx.sender() != owner {
        return Err("Unauthorized".into());
    }
    if pubkey.len() != 32 || role > 2 {
        return Err("bad key or role".into());
    }
    ctx.db.server_key().server_id().delete(server_id);
    ctx.db.server_key().insert(ServerKey {
        server_id,
        pubkey,
        role,
        revoked,
    });
    Ok(())
}

/// The caller's identity provider account, when its token is from an
/// allowed issuer (FATE-99): (issuer, subject).
type Oidc = Option<(String, String)>;

/// The caller's token's issuer, subject and audience, when it has one.
type Claims = Option<(String, String, Vec<String>)>;

fn run(
    tx: &TxContext,
    sender: Identity,
    claims: Claims,
    connection: Option<ConnectionId>,
    now_us: i64,
    call: Call,
) -> Result<Reply, MetaError> {
    let cfg = tx
        .db
        .config()
        .id()
        .find(0)
        .ok_or_else(|| MetaError::Backend("not initialised".into()))?;
    let now_ms = (now_us.max(0) as u64) / 1000 + cfg.clock_offset_ms;
    let queue_connection = if matches!(call, Call::Enqueue { .. }) {
        connection
    } else {
        None
    };
    let mut db = TxDb {
        tx,
        now_ms,
        queue_connection,
    };
    let (catalog, roller) = content();
    let keys = Keys(
        tx.db
            .server_key()
            .iter()
            .filter(|k| !k.revoked && k.pubkey.len() == 32)
            .map(|k| {
                let mut pk = [0u8; 32];
                pk.copy_from_slice(&k.pubkey);
                (k.server_id, k.role, pk)
            })
            .collect(),
    );
    let engine = Engine {
        rules: rules(),
        catalog,
        roller,
        verifier: Arc::new(keys),
        seed: cfg.seed,
    };
    let allowed = |k: &str| tx.db.oidc_issuer().issuer().find(k.to_string()).is_some();
    if let Some((iss, _, aud)) = &claims
        && oidc_refused(allowed, iss, aud)
    {
        return Err(MetaError::Unauthorized);
    }
    let me = tx
        .db
        .account()
        .identity()
        .find(sender)
        .map(|a| a.id)
        .or_else(|| {
            tx.db
                .account_identity()
                .identity()
                .find(sender)
                .map(|i| i.account)
        });
    let oidc: Oidc = claims
        .filter(|(iss, _, aud)| oidc_allowed(allowed, iss, aud))
        .map(|(iss, sub, _)| (iss, sub));

    match call {
        Call::SignIn { display_name } => {
            if let Some(id) = me {
                // An account made before the starter pickup came armed.
                engine.arm_starter(&mut db, id)?;
                return Ok(Reply::Account(engine.account(&db, id)?));
            }
            // Reserve the id and the identity, then let the engine fill in
            // the row and the starter kit.
            let peek = db.config().next_id;
            tx.db.account().insert(Account {
                id: peek,
                identity: sender,
                display_name: display_name.clone(),
                created_ms: now_ms,
                lineage: None,
                chips: vec![],
                flags: 0,
                utilities: 0,
                last_claim_end: None,
                last_claim_at: None,
                selected_vehicle: None,
                bucket_milli: 0,
                bucket_at_ms: now_ms,
            });
            let id = engine.create_account(&mut db, display_name, false)?;
            if id != peek {
                return Err(MetaError::Backend("account id race".into()));
            }
            // A first sign-in with an identity provider: the account is
            // linked from the start, so `FinishLink` cannot move it later.
            if let Some((iss, sub)) = &oidc {
                db.put_account_link(iss, sub, id);
            }
            Ok(Reply::Account(engine.account(&db, id)?))
        }
        Call::DevAdvanceClock { secs } => {
            if !cfg!(feature = "dev") || sender != cfg.owner {
                return Err(MetaError::Unauthorized);
            }
            let mut c = db.config();
            c.clock_offset_ms += secs * 1000;
            tx.db.config().id().update(c);
            // Queue expiries are scheduled on the real clock, so the dev
            // clock pulls them forward by the same amount (none earlier
            // than now): a test sees a five-minute timeout without waiting.
            let ahead = std::time::Duration::from_secs(secs);
            let expiries: Vec<QueueExpiry> = tx.db.queue_expiry().iter().collect();
            for mut e in expiries {
                if let ScheduleAt::Time(at) = e.scheduled_at {
                    let due = at.checked_sub_duration(ahead).unwrap_or(tx.timestamp);
                    e.scheduled_at = due.max(tx.timestamp).into();
                    tx.db.queue_expiry().ticket().update(e);
                }
            }
            Ok(Reply::Unit)
        }
        Call::DevCheckInvariants => {
            if !cfg!(feature = "dev") || sender != cfg.owner {
                return Err(MetaError::Unauthorized);
            }
            let audit: Vec<AuditRow> = tx.db.audit_log().iter().map(audit_row).collect();
            fate_meta::audit::check_invariants(
                &audit,
                tx.db.item_instance().iter().map(|i| i.id),
                tx.db
                    .material_stack()
                    .iter()
                    .map(|s| ((s.owner, MaterialId(s.material)), s.amount)),
            )
            .map_err(MetaError::Backend)?;
            Ok(Reply::Unit)
        }
        Call::AdminAudit { account, since_ms } => {
            if sender != cfg.owner {
                return Err(MetaError::Unauthorized);
            }
            Ok(Reply::Audit(engine.admin_audit(&db, account, since_ms)))
        }
        Call::AdminRevert { request_id } => {
            if sender != cfg.owner {
                return Err(MetaError::Unauthorized);
            }
            Ok(Reply::Audit(engine.admin_revert(&mut db, request_id)?))
        }
        Call::AdminDupeScan => {
            if sender != cfg.owner {
                return Err(MetaError::Unauthorized);
            }
            Ok(Reply::Violations(engine.admin_dupe_scan(&db)))
        }
        Call::DevOpenMatch {
            match_id,
            activity,
            server_id,
            players,
        } => {
            if !cfg!(feature = "dev") || sender != cfg.owner {
                return Err(MetaError::Unauthorized);
            }
            engine.dev_open_match(&mut db, match_id, activity, server_id, players);
            Ok(Reply::Unit)
        }
        Call::DevSeedDuplicate {
            account,
            archetype,
            material,
        } => {
            if !cfg!(feature = "dev") || sender != cfg.owner {
                return Err(MetaError::Unauthorized);
            }
            let id = db.next_id();
            db.put_item(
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
            let n = db.material(account, material);
            db.set_material(account, material, n + 1);
            Ok(Reply::Unit)
        }
        Call::FinishLink { secret } => {
            let acc = match &oidc {
                Some((iss, sub)) => engine.finish_link(&mut db, secret, iss, sub)?,
                // A new device (an anonymous identity with no account yet)
                // joining the account it signed in to with the provider.
                None if me.is_none() => engine.attach_identity(&mut db, secret)?,
                None => return Err(MetaError::Conflict),
            };
            match me {
                None => {
                    tx.db.account_identity().insert(AccountIdentity {
                        identity: sender,
                        account: acc,
                    });
                }
                Some(m) if m == acc => {}
                // This identity has an account of its own already.
                Some(_) => return Err(MetaError::Conflict),
            }
            Ok(Reply::Account(engine.account(&db, acc)?))
        }
        call => wire::dispatch(&engine, &mut db, me, call),
    }
}

/// Every `MetaStore` call: bincode `Call` in, bincode
/// `Result<Reply, MetaError>` out, in one transaction.
#[procedure]
pub fn meta_call(ctx: &mut ProcedureContext, call: Vec<u8>) -> Vec<u8> {
    let sender = ctx.sender();
    let connection = ctx.connection_id();
    let out: Result<Reply, MetaError> = match wire::decode::<Call>(&call) {
        Err(e) => Err(e),
        Ok(call) => ctx.try_with_tx(|tx| {
            // SpacetimeDB checked the token when the connection opened
            // (FATE-99).
            let claims = tx.sender_auth().jwt().map(|j| {
                (
                    j.issuer().to_string(),
                    j.subject().to_string(),
                    j.audience().to_vec(),
                )
            });
            run(
                tx,
                sender,
                claims,
                connection,
                tx.timestamp.to_micros_since_unix_epoch(),
                call.clone(),
            )
        }),
    };
    wire::encode(&out)
}
