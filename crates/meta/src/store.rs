//! The `MetaStore` trait (07a §1): everything persistent passes through it.

use std::pin::Pin;

use async_trait::async_trait;
use futures_core::Stream;

use crate::error::MetaError;
use crate::ids::*;
use crate::matchmaking::*;
use crate::types::*;

/// A boxed, sendable stream (the shape `futures::stream::BoxStream` has).
pub type BoxStream<'a, T> = Pin<Box<dyn Stream<Item = T> + Send + 'a>>;

/// The meta-game store. Object safe: hold it as `Arc<dyn MetaStore>`.
///
/// Rules every backend keeps (checked by [`crate::conformance`] when the
/// `conformance` feature is on):
///
/// - **Server-authoritative.** Clients submit claims and choices; every
///   roll (loot, perks) happens inside the store. No method takes an item,
///   rarity or perk roll from a client.
/// - **Idempotent.** Every mutating call takes a [`RequestId`]. Repeating a
///   call that succeeded returns its first result and changes nothing.
///   Reusing an id for a different call is [`MetaError::Conflict`]. A call
///   that failed changed nothing, so it can be retried.
/// - **All or nothing**, with one audit row per inventory change.
/// - **Scoped** to one account or one world per call (no trading), so a
///   backend can shard by `AccountId` and `WorldId` (ADR 0010).
#[async_trait]
pub trait MetaStore: Send + Sync {
    // identity

    /// Signs in, creating the account and granting the starter kit on first
    /// sign-in.
    async fn sign_in(&self, cred: Credential) -> Result<Session, MetaError>;
    /// The signed-in account.
    async fn account(&self, s: &Session) -> Result<AccountView, MetaError>;

    // inventory

    /// Items, material stacks and patterns.
    async fn inventory(&self, s: &Session) -> Result<Inventory, MetaError>;
    /// Changes to the inventory from now on.
    fn subscribe_inventory(
        &self,
        s: &Session,
    ) -> Result<BoxStream<'static, InventoryDelta>, MetaError>;
    /// Fits an item into a vehicle slot, unfitting whatever was there.
    async fn equip(
        &self,
        req: RequestId,
        s: &Session,
        vehicle: VehicleId,
        slot: MountSlot,
        item: ItemId,
    ) -> Result<(), MetaError>;
    /// Empties a vehicle slot, returning the item that was in it.
    async fn unequip(
        &self,
        req: RequestId,
        s: &Session,
        vehicle: VehicleId,
        slot: MountSlot,
    ) -> Result<Option<ItemId>, MetaError>;
    /// Chooses the active option in a two-option perk column.
    async fn select_perk(
        &self,
        req: RequestId,
        s: &Session,
        item: ItemId,
        column: u8,
        option: u8,
    ) -> Result<(), MetaError>;

    // loot: clients submit claims; the store rolls

    /// Solo PVE and mining rewards, after the plausibility checks and daily
    /// caps (07a §6).
    async fn claim_solo_rewards(
        &self,
        s: &Session,
        claim: SoloRewardClaim,
    ) -> Result<GrantReceipt, MetaError>;
    /// A signed match result from an activity server (trusted only,
    /// FATE-61): rolls each player's loot, applies wrecks and part damage,
    /// moves mmr and stores the result rows, all at once. The match id is
    /// the idempotency key. Over `economy.ron`'s `matches` limits, or with a
    /// player twice, it is `Implausible`.
    async fn report_match_result(
        &self,
        auth: &ServerAuth,
        report: MatchResultReport,
    ) -> Result<Vec<GrantReceipt>, MetaError>;
    /// The caller's result in a reported match: the line, the mmr change
    /// and the drops (the results screen's data).
    async fn match_result(&self, s: &Session, match_id: u64) -> Result<MatchResultRow, MetaError>;

    // crafting

    /// Crafts from a recipe or an unlocked pattern: one craft makes the
    /// recipe's count (a set of four tyres).
    async fn craft(&self, s: &Session, req: CraftRequest) -> Result<Vec<ItemId>, MetaError>;
    /// Runs a refining recipe (ore to ingot, sand to wafer) at a station
    /// the account's settlement has, returning the grams made.
    async fn refine(
        &self,
        req: RequestId,
        s: &Session,
        recipe: String,
    ) -> Result<Vec<(MaterialId, u32)>, MetaError>;
    /// Dismantles an item into materials and pattern progress.
    async fn dismantle(
        &self,
        req: RequestId,
        s: &Session,
        item: ItemId,
    ) -> Result<DismantleReceipt, MetaError>;
    /// Raises one stat by one level, returning the new level.
    async fn tune(
        &self,
        req: RequestId,
        s: &Session,
        item: ItemId,
        stat: StatId,
    ) -> Result<u8, MetaError>;
    /// Repairs an item to full condition, returning it (1000).
    async fn repair(&self, req: RequestId, s: &Session, item: ItemId) -> Result<u16, MetaError>;
    /// Salvages a part that broke off one of the account's vehicles
    /// (FATE-136): the item is destroyed, and its material bill times
    /// `salvage_fraction` comes back, within the debris rate classes.
    /// Returns the grams given.
    async fn salvage_item(
        &self,
        req: RequestId,
        s: &Session,
        item: ItemId,
    ) -> Result<Vec<(MaterialId, u32)>, MetaError>;
    /// Claims the debris of a world object the account broke (FATE-136): a
    /// prop chunk or a part off a vehicle it does not own, at `placement` in
    /// `world`. The catalog prices it (its bill times `salvage_fraction`);
    /// each placement's piece is claimed once per world, a set piece once
    /// per world whatever its placement (`Conflict` after), within the
    /// debris rate classes. A placement outside the world's chunk grid, of
    /// the wrong class, or an unknown object is `Implausible`. Unverified
    /// until Phase 3: the audit rows carry the world. Returns the grams.
    async fn claim_debris(
        &self,
        req: RequestId,
        s: &Session,
        world: u64,
        placement: Placement,
        object: DebrisId,
    ) -> Result<Vec<(MaterialId, u32)>, MetaError>;

    // vehicles, wrecks and the garage

    /// Sets the account's display name (FATE-99): `meta.ron`'s
    /// `accounts` rules, else `Implausible`. Names need not be unique.
    async fn set_display_name(
        &self,
        req: RequestId,
        s: &Session,
        name: String,
    ) -> Result<(), MetaError>;
    /// Starts linking this account to an identity provider (FATE-99):
    /// `secret` is 16 random bytes the client made. Returns when it stops
    /// working (store ms).
    async fn begin_link(&self, s: &Session, secret: [u8; 16]) -> Result<u64, MetaError>;
    /// Finishes a link: signs in with the provider's credential and joins it
    /// to the account `secret` names. Afterwards that credential signs in to
    /// the same account on any device (account recovery).
    async fn link(&self, cred: Credential, secret: [u8; 16]) -> Result<Session, MetaError>;
    /// The garage, including the loaner when no vehicle is drivable.
    async fn garage(&self, s: &Session) -> Result<Vec<VehicleView>, MetaError>;
    /// Renames a vehicle.
    async fn rename_vehicle(
        &self,
        req: RequestId,
        s: &Session,
        vehicle: VehicleId,
        name: String,
    ) -> Result<(), MetaError>;
    /// Builds a vehicle from a loose frame and loose parts (FATE-98
    /// `Assemble`). The garage holds `garage_slots` vehicles.
    async fn assemble(
        &self,
        req: RequestId,
        s: &Session,
        frame: ItemId,
        parts: Vec<(MountSlot, ItemId)>,
        name: String,
    ) -> Result<VehicleId, MetaError>;
    /// Locks one drivable vehicle (or the loaner) for a run: it cannot be
    /// refitted until released (FATE-98 `Select`). `enqueue` takes the same
    /// lock.
    async fn select_vehicle(
        &self,
        req: RequestId,
        s: &Session,
        vehicle: VehicleId,
    ) -> Result<(), MetaError>;
    /// Drops the run lock (FATE-98 `Release`).
    async fn release_vehicle(&self, req: RequestId, s: &Session) -> Result<(), MetaError>;
    /// Puts a core chip in one of the account's four slots, returning the
    /// chip it replaced (FATE-51). Chips follow the player between vehicles.
    async fn equip_chip(
        &self,
        req: RequestId,
        s: &Session,
        slot: ChipSlot,
        item: ItemId,
    ) -> Result<Option<ItemId>, MetaError>;
    /// Empties a chip slot, returning the chip.
    async fn unequip_chip(
        &self,
        req: RequestId,
        s: &Session,
        slot: ChipSlot,
    ) -> Result<Option<ItemId>, MetaError>;
    /// Chooses the account's alien lineage, once (only Conduit in Phase 2).
    async fn select_lineage(
        &self,
        req: RequestId,
        s: &Session,
        lineage: LineageId,
    ) -> Result<(), MetaError>;
    /// Marks a vehicle wrecked for good, with damage per fitted part.
    async fn record_wreck(
        &self,
        req: RequestId,
        auth: &WreckAuthority,
        vehicle: VehicleId,
        damage: Vec<(ItemId, u16)>,
    ) -> Result<(), MetaError>;
    /// Breaks a wreck down into its parts (perks kept) and frame scrap.
    async fn break_down(
        &self,
        req: RequestId,
        s: &Session,
        vehicle: VehicleId,
    ) -> Result<BreakdownReceipt, MetaError>;

    // settlements

    /// Contributes materials to a settlement project.
    async fn contribute(
        &self,
        req: RequestId,
        s: &Session,
        project: ProjectId,
        mats: Vec<(MaterialId, u32)>,
    ) -> Result<ProjectProgress, MetaError>;

    /// A settlement project's progress (grams in, and whether it is done).
    async fn project_progress(
        &self,
        s: &Session,
        project: ProjectId,
    ) -> Result<ProjectProgress, MetaError>;

    // worlds and edit logs

    /// Creates a world owned by the caller.
    async fn create_world(
        &self,
        req: RequestId,
        s: &Session,
        seed: u64,
        settings: WorldSettings,
    ) -> Result<WorldId, MetaError>;
    /// A world's seed and settings, for its members and world servers.
    async fn world(&self, auth: &WorldAuth, world: WorldId) -> Result<WorldView, MetaError>;
    /// The chunks of a world that have edits or a snapshot, sorted, so a
    /// save opens without scanning the whole world.
    async fn chunks(&self, auth: &WorldAuth, world: WorldId) -> Result<Vec<ChunkCoord>, MetaError>;
    /// Appends edits at `from_seq`, returning the next sequence number.
    /// Sequence numbers are per chunk and 0-based; `from_seq` must equal the
    /// chunk's next sequence number or the call is [`MetaError::Conflict`]
    /// (refetch `next_seq` with `edits_since`). Activity worlds are
    /// [`MetaError::Locked`].
    async fn append_edits(
        &self,
        req: RequestId,
        auth: &WorldAuth,
        world: WorldId,
        chunk: ChunkCoord,
        from_seq: u32,
        edits: Vec<EditRecord>,
    ) -> Result<u32, MetaError>;
    /// The newest snapshot and the edits from `seq` on (inclusive), skipping
    /// any the snapshot covers.
    async fn edits_since(
        &self,
        auth: &WorldAuth,
        world: WorldId,
        chunk: ChunkCoord,
        seq: u32,
    ) -> Result<ChunkEdits, MetaError>;
    /// Records a chunk snapshot covering edits up to `upto_seq` (inclusive,
    /// below the next sequence number). The bytes are already in object
    /// storage under `object_key`; the server prunes covered edits 24 h
    /// later.
    async fn put_snapshot(
        &self,
        req: RequestId,
        auth: &WorldAuth,
        world: WorldId,
        chunk: ChunkCoord,
        upto_seq: u32,
        object_key: String,
    ) -> Result<(), MetaError>;

    // matchmaking (Phase 3)

    /// Queues for an activity with one drivable vehicle.
    async fn enqueue(
        &self,
        req: RequestId,
        s: &Session,
        activity: ActivityId,
        vehicle: VehicleId,
    ) -> Result<QueueTicket, MetaError>;
    /// Leaves the queue.
    async fn dequeue(&self, req: RequestId, s: &Session) -> Result<(), MetaError>;
    /// Where the player is between queueing and playing.
    async fn ticket(&self, s: &Session) -> Result<TicketStatus, MetaError>;
    /// Every activity somebody waits for (orchestrator only).
    async fn queue_depths(&self, auth: &ServerAuth) -> Result<Vec<QueueDepth>, MetaError>;
    /// Moves the `most` players who have waited longest for `activity` into
    /// a new match, drafted into `teams` (0 for none). `NotFound` when
    /// nobody waits (orchestrator only).
    async fn claim_match(
        &self,
        req: RequestId,
        auth: &ServerAuth,
        activity: ActivityId,
        most: u32,
        teams: u8,
    ) -> Result<MatchClaim, MetaError>;
    /// A claimed match's server is up at `addr`: hands every player their
    /// join token (orchestrator only). `server_id` is the activity server's
    /// `server_key` id, the one that may report the result (FATE-61).
    async fn register_instance(
        &self,
        auth: &ServerAuth,
        match_id: u64,
        server_id: u32,
        addr: String,
        tokens: Vec<(AccountId, Vec<u8>)>,
    ) -> Result<(), MetaError>;
    /// This orchestrator's matches that are not closed, for one that starts
    /// again after a crash.
    async fn open_matches(&self, auth: &ServerAuth) -> Result<Vec<(u64, MatchState)>, MetaError>;
    /// Ends a match and frees its players' vehicles. With `requeue`, for a
    /// server that never started, the players go back to where they were in
    /// the queue instead (orchestrator only).
    async fn close_match(
        &self,
        auth: &ServerAuth,
        match_id: u64,
        requeue: bool,
    ) -> Result<(), MetaError>;
    /// The store's own time, ms since the epoch (FATE-128: a player world's
    /// loot caches refill by it, never by the client's clock). A backend
    /// that cannot say answers [`MetaError::Backend`], and nothing refills.
    async fn now_ms(&self) -> Result<u64, MetaError> {
        Err(MetaError::Backend(
            "this store has no clock to share".into(),
        ))
    }
}

/// The admin tools (07a §6, FATE-48): `fate-tools admin audit`, `revert`
/// and `dupe-scan`. On SpacetimeDB only the publisher may call them.
#[async_trait]
pub trait MetaAdmin: Send + Sync {
    /// Audit rows for one account (or every account), at or after a time.
    async fn audit(
        &self,
        account: Option<AccountId>,
        since_ms: u64,
    ) -> Result<Vec<AuditRow>, MetaError>;
    /// Undoes a request by writing compensating rows: materials it added are
    /// taken back and materials it spent returned, items it created are
    /// destroyed. Returns the compensating rows. A request that destroyed an
    /// item, or whose materials are already spent, is `Conflict`. Repeating
    /// a revert changes nothing.
    async fn revert(&self, request_id: RequestId) -> Result<Vec<AuditRow>, MetaError>;
    /// The dupe scan: every invariant violation, sorted (empty when clean).
    async fn dupe_scan(&self) -> Result<Vec<String>, MetaError>;
}
