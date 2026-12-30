//! The wire form of a `MetaStore` call, for backends that run the engine
//! behind a network hop (the SpacetimeDB module's `meta_call` procedure,
//! FATE-43). The caller's identity is not in the call: the backend takes it
//! from the connection (`ctx.sender`). Encoded with bincode's standard
//! config through `bincode::serde`.

use serde::{Deserialize, Serialize};

use crate::*;

/// One call. Player calls act for the connection's account; `Server*`
/// variants carry a signature and act for nobody in particular.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[allow(missing_docs)]
pub enum Call {
    SignIn {
        display_name: String,
    },
    Account,
    Inventory,
    Equip {
        req: RequestId,
        vehicle: VehicleId,
        slot: MountSlot,
        item: ItemId,
    },
    Unequip {
        req: RequestId,
        vehicle: VehicleId,
        slot: MountSlot,
    },
    SelectPerk {
        req: RequestId,
        item: ItemId,
        column: u8,
        option: u8,
    },
    ClaimSoloRewards {
        claim: SoloRewardClaim,
    },
    ReportMatchResult {
        auth: ServerAuth,
        report: MatchResultReport,
    },
    Craft {
        req: CraftRequest,
    },
    Refine {
        req: RequestId,
        recipe: String,
    },
    Dismantle {
        req: RequestId,
        item: ItemId,
    },
    Tune {
        req: RequestId,
        item: ItemId,
        stat: StatId,
    },
    Repair {
        req: RequestId,
        item: ItemId,
    },
    Garage,
    RenameVehicle {
        req: RequestId,
        vehicle: VehicleId,
        name: String,
    },
    RecordWreck {
        req: RequestId,
        server: Option<ServerAuth>,
        vehicle: VehicleId,
        damage: Vec<(ItemId, u16)>,
    },
    Assemble {
        req: RequestId,
        frame: ItemId,
        parts: Vec<(MountSlot, ItemId)>,
        name: String,
    },
    SelectVehicle {
        req: RequestId,
        vehicle: VehicleId,
    },
    ReleaseVehicle {
        req: RequestId,
    },
    EquipChip {
        req: RequestId,
        slot: ChipSlot,
        item: ItemId,
    },
    UnequipChip {
        req: RequestId,
        slot: ChipSlot,
    },
    SelectLineage {
        req: RequestId,
        lineage: LineageId,
    },
    BreakDown {
        req: RequestId,
        vehicle: VehicleId,
    },
    Contribute {
        req: RequestId,
        project: ProjectId,
        mats: Vec<(MaterialId, u32)>,
    },
    ProjectProgress {
        project: ProjectId,
    },
    CreateWorld {
        req: RequestId,
        seed: u64,
        settings: WorldSettings,
    },
    World {
        server: Option<ServerAuth>,
        world: WorldId,
    },
    Chunks {
        server: Option<ServerAuth>,
        world: WorldId,
    },
    AppendEdits {
        req: RequestId,
        server: Option<ServerAuth>,
        world: WorldId,
        chunk: ChunkCoord,
        from_seq: u32,
        edits: Vec<EditRecord>,
    },
    EditsSince {
        server: Option<ServerAuth>,
        world: WorldId,
        chunk: ChunkCoord,
        seq: u32,
    },
    PutSnapshot {
        req: RequestId,
        server: Option<ServerAuth>,
        world: WorldId,
        chunk: ChunkCoord,
        upto_seq: u32,
        object_key: String,
    },
    Enqueue {
        req: RequestId,
        activity: ActivityId,
        vehicle: VehicleId,
    },
    Dequeue {
        req: RequestId,
    },
    /// Dev builds only: moves the store clock forward (the conformance
    /// harness's `advance_secs`).
    DevAdvanceClock {
        secs: u64,
    },
    /// Dev builds only: runs `fate_meta::audit::check_invariants` over the
    /// whole database (`Backend(reason)` on a mismatch).
    DevCheckInvariants,
    /// Publisher only: `MetaAdmin::audit`.
    AdminAudit {
        account: Option<AccountId>,
        since_ms: u64,
    },
    /// Publisher only: `MetaAdmin::revert`.
    AdminRevert {
        request_id: RequestId,
    },
    /// Publisher only: `MetaAdmin::dupe_scan`.
    AdminDupeScan,
    /// Dev builds only, publisher only: corrupts an account the way a
    /// duplication bug would (an item with no creating row, a stack grown
    /// with no audit row), for the dupe-scan test.
    DevSeedDuplicate {
        account: AccountId,
        archetype: ArchetypeId,
        material: MaterialId,
    },
    /// `MetaStore::salvage_item` (FATE-136). Last, so journals written
    /// before it still decode.
    SalvageItem {
        req: RequestId,
        item: ItemId,
    },
    /// `MetaStore::claim_debris` (FATE-136). Last, so journals written
    /// before it still decode.
    ClaimDebris {
        req: RequestId,
        world: u64,
        placement: Placement,
        object: DebrisId,
    },
    /// Matchmaking (FATE-60). Last, for the same reason.
    Ticket,
    QueueDepths {
        auth: ServerAuth,
    },
    ClaimMatch {
        req: RequestId,
        auth: ServerAuth,
        activity: ActivityId,
        most: u32,
        teams: u8,
    },
    RegisterInstance {
        auth: ServerAuth,
        match_id: u64,
        server_id: u32,
        addr: String,
        tokens: Vec<(AccountId, Vec<u8>)>,
    },
    OpenMatches {
        auth: ServerAuth,
    },
    CloseMatch {
        auth: ServerAuth,
        match_id: u64,
        requeue: bool,
    },
    // FATE-99, after matchmaking. New calls go last: the solo store's
    // journal holds calls by their index.
    SetDisplayName {
        req: RequestId,
        name: String,
    },
    BeginLink {
        secret: [u8; 16],
    },
    /// Handled by the backend: the issuer and subject come from the
    /// connection's verified token.
    FinishLink {
        secret: [u8; 16],
    },
    // FATE-61, after FATE-99, for the same reason.
    MatchResult {
        match_id: u64,
    },
    /// Dev builds only, publisher only: a running match on a server, as
    /// FATE-60's claim and register leave it, for the match result tests.
    DevOpenMatch {
        match_id: u64,
        activity: ActivityId,
        server_id: u32,
        players: Vec<AccountId>,
    },
}

/// One reply.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[allow(missing_docs)]
pub enum Reply {
    Unit,
    Account(AccountView),
    Inventory(Inventory),
    Item(ItemId),
    Items(Vec<ItemId>),
    Materials(Vec<(MaterialId, u32)>),
    Audit(Vec<AuditRow>),
    Violations(Vec<String>),
    Unequipped(Option<ItemId>),
    Level(u8),
    Condition(u16),
    Grant(GrantReceipt),
    Grants(Vec<GrantReceipt>),
    Dismantle(DismantleReceipt),
    Breakdown(BreakdownReceipt),
    Garage(Vec<VehicleView>),
    Progress(ProjectProgress),
    WorldId(WorldId),
    World(WorldView),
    Chunks(Vec<ChunkCoord>),
    Seq(u32),
    Edits(ChunkEdits),
    Ticket(QueueTicket),
    Vehicle(VehicleId),
    TicketStatus(TicketStatus),
    Depths(Vec<QueueDepth>),
    Match(MatchClaim),
    Matches(Vec<(u64, MatchState)>),
    Until(u64),
    MatchResult(Box<MatchResultRow>),
}

fn cfg() -> bincode::config::Configuration {
    bincode::config::standard()
}

/// Encodes a value.
pub fn encode<T: Serialize>(v: &T) -> Vec<u8> {
    bincode::serde::encode_to_vec(v, cfg()).expect("plain data encodes")
}

/// Decodes a value.
pub fn decode<T: serde::de::DeserializeOwned>(b: &[u8]) -> Result<T, MetaError> {
    bincode::serde::decode_from_slice(b, cfg())
        .map(|(v, _)| v)
        .map_err(|e| MetaError::Backend(format!("decode: {e}")))
}

/// Runs a call on an engine for the connection's account (`None` before
/// sign-in). `SignIn` and `DevAdvanceClock` touch identity and the clock,
/// which only the backend owns, so it handles them itself and this returns
/// `Backend` for them.
pub fn dispatch(
    e: &engine::Engine,
    db: &mut dyn engine::Db,
    me: Option<AccountId>,
    call: Call,
) -> Result<Reply, MetaError> {
    use engine::Actor;
    let player = || me.ok_or(MetaError::Unauthorized);
    fn by(server: &Option<ServerAuth>, me: Option<AccountId>) -> Result<Actor<'_>, MetaError> {
        match server {
            Some(a) => Ok(Actor::Server(a)),
            None => Ok(Actor::Player(me.ok_or(MetaError::Unauthorized)?)),
        }
    }
    Ok(match call {
        Call::SignIn { .. }
        | Call::DevAdvanceClock { .. }
        | Call::DevCheckInvariants
        | Call::AdminAudit { .. }
        | Call::AdminRevert { .. }
        | Call::AdminDupeScan
        | Call::DevSeedDuplicate { .. }
        | Call::FinishLink { .. }
        | Call::DevOpenMatch { .. } => {
            return Err(MetaError::Backend("handled by the backend".into()));
        }
        Call::Account => Reply::Account(e.account(db, player()?)?),
        Call::SetDisplayName { req, name } => {
            e.set_display_name(db, req, player()?, name)?;
            Reply::Unit
        }
        Call::BeginLink { secret } => Reply::Until(e.begin_link(db, player()?, secret)?),
        Call::Inventory => Reply::Inventory(e.inventory(db, player()?)),
        Call::Equip {
            req,
            vehicle,
            slot,
            item,
        } => {
            e.equip(db, req, player()?, vehicle, slot, item)?;
            Reply::Unit
        }
        Call::Unequip { req, vehicle, slot } => {
            Reply::Unequipped(e.unequip(db, req, player()?, vehicle, slot)?)
        }
        Call::SelectPerk {
            req,
            item,
            column,
            option,
        } => {
            e.select_perk(db, req, player()?, item, column, option)?;
            Reply::Unit
        }
        Call::ClaimSoloRewards { claim } => {
            Reply::Grant(e.claim_solo_rewards(db, player()?, claim)?)
        }
        Call::ReportMatchResult { auth, report } => {
            Reply::Grants(e.report_match_result(db, &auth, report)?)
        }
        Call::MatchResult { match_id } => {
            Reply::MatchResult(Box::new(e.match_result(db, player()?, match_id)?))
        }
        Call::Craft { req } => Reply::Items(e.craft(db, player()?, req)?),
        Call::Refine { req, recipe } => Reply::Materials(e.refine(db, req, player()?, recipe)?),
        Call::Dismantle { req, item } => Reply::Dismantle(e.dismantle(db, req, player()?, item)?),
        Call::Tune { req, item, stat } => Reply::Level(e.tune(db, req, player()?, item, stat)?),
        Call::Repair { req, item } => Reply::Condition(e.repair(db, req, player()?, item)?),
        Call::SalvageItem { req, item } => {
            Reply::Materials(e.salvage_item(db, req, player()?, item)?)
        }
        Call::ClaimDebris {
            req,
            world,
            placement,
            object,
        } => Reply::Materials(e.claim_debris(db, req, player()?, world, placement, object)?),
        Call::Garage => Reply::Garage(e.garage(db, player()?)),
        Call::RenameVehicle { req, vehicle, name } => {
            e.rename_vehicle(db, req, player()?, vehicle, name)?;
            Reply::Unit
        }
        Call::RecordWreck {
            req,
            server,
            vehicle,
            damage,
        } => {
            e.record_wreck(db, req, by(&server, me)?, vehicle, damage)?;
            Reply::Unit
        }
        Call::BreakDown { req, vehicle } => {
            Reply::Breakdown(e.break_down(db, req, player()?, vehicle)?)
        }
        Call::Contribute { req, project, mats } => {
            Reply::Progress(e.contribute(db, req, player()?, project, mats)?)
        }
        Call::ProjectProgress { project } => {
            Reply::Progress(e.project_progress(db, player()?, project)?)
        }
        Call::CreateWorld {
            req,
            seed,
            settings,
        } => Reply::WorldId(e.create_world(db, req, player()?, seed, settings)?),
        Call::World { server, world } => Reply::World(e.world(db, by(&server, me)?, world)?),
        Call::Chunks { server, world } => Reply::Chunks(e.chunks(db, by(&server, me)?, world)?),
        Call::AppendEdits {
            req,
            server,
            world,
            chunk,
            from_seq,
            edits,
        } => {
            Reply::Seq(e.append_edits(db, req, by(&server, me)?, world, chunk, from_seq, edits)?)
        }
        Call::EditsSince {
            server,
            world,
            chunk,
            seq,
        } => Reply::Edits(e.edits_since(db, by(&server, me)?, world, chunk, seq)?),
        Call::PutSnapshot {
            req,
            server,
            world,
            chunk,
            upto_seq,
            object_key,
        } => {
            e.put_snapshot(
                db,
                req,
                by(&server, me)?,
                world,
                chunk,
                upto_seq,
                object_key,
            )?;
            Reply::Unit
        }
        Call::Assemble {
            req,
            frame,
            parts,
            name,
        } => Reply::Vehicle(e.assemble(db, req, player()?, frame, parts, name)?),
        Call::SelectVehicle { req, vehicle } => {
            e.select_vehicle(db, req, player()?, vehicle)?;
            Reply::Unit
        }
        Call::ReleaseVehicle { req } => {
            e.release_vehicle(db, req, player()?)?;
            Reply::Unit
        }
        Call::EquipChip { req, slot, item } => {
            Reply::Unequipped(e.equip_chip(db, req, player()?, slot, item)?)
        }
        Call::UnequipChip { req, slot } => {
            Reply::Unequipped(e.unequip_chip(db, req, player()?, slot)?)
        }
        Call::SelectLineage { req, lineage } => {
            e.select_lineage(db, req, player()?, lineage)?;
            Reply::Unit
        }
        Call::Enqueue {
            req,
            activity,
            vehicle,
        } => Reply::Ticket(e.enqueue(db, req, player()?, activity, vehicle)?),
        Call::Dequeue { req } => {
            e.dequeue(db, req, player()?)?;
            Reply::Unit
        }
        Call::Ticket => Reply::TicketStatus(e.ticket(db, player()?)?),
        Call::QueueDepths { auth } => Reply::Depths(e.queue_depths(db, &auth)?),
        Call::ClaimMatch {
            req,
            auth,
            activity,
            most,
            teams,
        } => Reply::Match(e.claim_match(db, req, &auth, activity, most, teams)?),
        Call::RegisterInstance {
            auth,
            match_id,
            server_id,
            addr,
            tokens,
        } => {
            e.register_instance(db, &auth, match_id, server_id, addr, tokens)?;
            Reply::Unit
        }
        Call::OpenMatches { auth } => Reply::Matches(e.open_matches(db, &auth)?),
        Call::CloseMatch {
            auth,
            match_id,
            requeue,
        } => {
            e.close_match(db, &auth, match_id, requeue)?;
            Reply::Unit
        }
    })
}

/// Runs a client's [`Call`] through a [`MetaStore`] and wraps the result as
/// a [`Reply`] (FATE-136: the game's request bridge drains its requests with
/// this). It covers the calls a game client makes for its own account, on
/// the session `s`; server, world-log, queue, admin and dev calls are
/// refused, since a client never sends those.
///
/// Generic over the store, so a client that runs one store type links only
/// the store methods called here, not the whole trait's vtable (world logs,
/// the queue): the web client's size (FATE-136).
pub async fn call_store<S: crate::store::MetaStore + ?Sized>(
    store: &S,
    s: &Session,
    call: Call,
) -> Result<Reply, MetaError> {
    Ok(match call {
        Call::Account => Reply::Account(store.account(s).await?),
        Call::Inventory => Reply::Inventory(store.inventory(s).await?),
        Call::Equip {
            req,
            vehicle,
            slot,
            item,
        } => {
            store.equip(req, s, vehicle, slot, item).await?;
            Reply::Unit
        }
        Call::Unequip { req, vehicle, slot } => {
            Reply::Unequipped(store.unequip(req, s, vehicle, slot).await?)
        }
        Call::SelectPerk {
            req,
            item,
            column,
            option,
        } => {
            store.select_perk(req, s, item, column, option).await?;
            Reply::Unit
        }
        Call::ClaimSoloRewards { claim } => Reply::Grant(store.claim_solo_rewards(s, claim).await?),
        Call::Craft { req } => Reply::Items(store.craft(s, req).await?),
        Call::Refine { req, recipe } => Reply::Materials(store.refine(req, s, recipe).await?),
        Call::Dismantle { req, item } => Reply::Dismantle(store.dismantle(req, s, item).await?),
        Call::Tune { req, item, stat } => Reply::Level(store.tune(req, s, item, stat).await?),
        Call::Repair { req, item } => Reply::Condition(store.repair(req, s, item).await?),
        Call::SalvageItem { req, item } => {
            Reply::Materials(store.salvage_item(req, s, item).await?)
        }
        Call::ClaimDebris {
            req,
            world,
            placement,
            object,
        } => Reply::Materials(store.claim_debris(req, s, world, placement, object).await?),
        Call::Garage => Reply::Garage(store.garage(s).await?),
        Call::SetDisplayName { req, name } => {
            store.set_display_name(req, s, name).await?;
            Reply::Unit
        }
        Call::BeginLink { secret } => Reply::Until(store.begin_link(s, secret).await?),
        Call::RenameVehicle { req, vehicle, name } => {
            store.rename_vehicle(req, s, vehicle, name).await?;
            Reply::Unit
        }
        Call::RecordWreck {
            req,
            server: None,
            vehicle,
            damage,
        } => {
            store
                .record_wreck(req, &WreckAuthority::Solo(*s), vehicle, damage)
                .await?;
            Reply::Unit
        }
        Call::Assemble {
            req,
            frame,
            parts,
            name,
        } => Reply::Vehicle(store.assemble(req, s, frame, parts, name).await?),
        Call::SelectVehicle { req, vehicle } => {
            store.select_vehicle(req, s, vehicle).await?;
            Reply::Unit
        }
        Call::ReleaseVehicle { req } => {
            store.release_vehicle(req, s).await?;
            Reply::Unit
        }
        Call::EquipChip { req, slot, item } => {
            Reply::Unequipped(store.equip_chip(req, s, slot, item).await?)
        }
        Call::UnequipChip { req, slot } => {
            Reply::Unequipped(store.unequip_chip(req, s, slot).await?)
        }
        Call::SelectLineage { req, lineage } => {
            store.select_lineage(req, s, lineage).await?;
            Reply::Unit
        }
        Call::BreakDown { req, vehicle } => {
            Reply::Breakdown(store.break_down(req, s, vehicle).await?)
        }
        Call::Contribute { req, project, mats } => {
            Reply::Progress(store.contribute(req, s, project, mats).await?)
        }
        Call::ProjectProgress { project } => {
            Reply::Progress(store.project_progress(s, project).await?)
        }
        Call::MatchResult { match_id } => {
            Reply::MatchResult(Box::new(store.match_result(s, match_id).await?))
        }
        other => {
            return Err(MetaError::Backend(format!(
                "not a client call: {}",
                format!("{other:?}")
                    .split([' ', '{', '('])
                    .next()
                    .unwrap_or("?")
            )));
        }
    })
}
