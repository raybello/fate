//! Domain types shared by every backend (spec 07a §1). All of them derive
//! serde, so they encode with bincode through `bincode::serde`.

use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::ids::*;

/// The five rarity tiers, in order (07a §3).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum Rarity {
    /// Scavenging and the starter kit.
    #[default]
    Common,
    /// Solo PVE and delivery jobs.
    Uncommon,
    /// Open-world missions and early group activities.
    Rare,
    /// Group activities, PVP, story and crafting.
    Legendary,
    /// Named sources only.
    Exotic,
}

impl Rarity {
    /// Every tier, lowest first.
    pub const ALL: [Rarity; 5] = [
        Rarity::Common,
        Rarity::Uncommon,
        Rarity::Rare,
        Rarity::Legendary,
        Rarity::Exotic,
    ];
}

/// Settlement utilities that gate crafting and are unlocked by projects
/// (07a §4 and §13; stored as bitflags).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Utility {
    /// Mission 1: Common crafting.
    Workbench,
    /// Mission 2: Uncommon crafting.
    Smelter,
    /// Mission 3: Rare crafting.
    Fabricator,
    /// Mission 4: Legendary crafting.
    Foundry,
    /// Water works (Mission 2).
    Water,
    /// The power grid.
    Power,
    /// Comms.
    Comms,
}

impl Utility {
    /// The bit this utility sets in [`AccountView::utilities`].
    pub fn bit(self) -> u32 {
        1 << (self as u32)
    }
}

/// The alien's four core chip slots (07a §12). Chips belong to the account,
/// so they follow the player from vehicle to vehicle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ChipSlot {
    /// Cortex.
    Cortex,
    /// Sensor.
    Sensor,
    /// Conduit.
    Conduit,
    /// Heart.
    Heart,
}

impl ChipSlot {
    /// Every slot, in order.
    pub const ALL: [ChipSlot; 4] = [
        ChipSlot::Cortex,
        ChipSlot::Sensor,
        ChipSlot::Conduit,
        ChipSlot::Heart,
    ];
}

/// The six core chip stats (07a §12).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ChipStat {
    /// Super charge rate.
    Resonance,
    /// Pulse cooldown.
    Pulse,
    /// Surge cooldown.
    Surge,
    /// Damage resistance.
    Integrity,
    /// Steering rate and aim assist.
    Sync,
    /// Weapon heat dissipation and reload.
    Overclock,
}

impl ChipStat {
    /// Every stat, in order.
    pub const ALL: [ChipStat; 6] = [
        ChipStat::Resonance,
        ChipStat::Pulse,
        ChipStat::Surge,
        ChipStat::Integrity,
        ChipStat::Sync,
        ChipStat::Overclock,
    ];
}

/// One perk column of an item: one option, or two on a top-activity
/// Legendary drop, of which `selected` is active.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerkSlotRoll {
    /// The column, from 0.
    pub column: u8,
    /// One or two options.
    pub options: SmallVec<[PerkId; 2]>,
    /// Index into `options`.
    pub selected: u8,
}

/// How an item came to exist (07a `item_instance.source`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemSource {
    /// A loot drop, rolled by the server.
    Drop,
    /// Crafted at a workbench.
    Craft,
    /// Returned by breaking down a wreck.
    Breakdown,
    /// The starter kit.
    Starter,
    /// Imported once from a pre-store solo save (FATE-136).
    Import,
}

/// An item as its owner sees it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemView {
    /// The row id.
    pub id: ItemId,
    /// What it is.
    pub archetype: ArchetypeId,
    /// Its tier.
    pub rarity: Rarity,
    /// The perk columns, in column order.
    pub perks: Vec<PerkSlotRoll>,
    /// Tuning levels per stat, in stat order.
    pub tuning: Vec<(StatId, u8)>,
    /// Condition in per-mille, 0..=1000.
    pub condition: u16,
    /// The Origin trait, for activity drops.
    pub origin: Option<OriginId>,
    /// Created in sandbox mode; lives only in the memory store.
    pub sandbox: bool,
    /// Where it is fitted, if anywhere.
    pub equipped_on: Option<(VehicleId, MountSlot)>,
    /// How it was made.
    pub source: ItemSource,
    /// A core chip's rolled points, by stat (empty for other items).
    #[serde(default)]
    pub chip_stats: Vec<(ChipStat, u8)>,
}

/// A material stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaterialStack {
    /// The material.
    pub material: MaterialId,
    /// Units held.
    pub amount: u64,
}

/// A pattern's progress for one archetype (07a `pattern_unlock`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatternView {
    /// The archetype.
    pub archetype: ArchetypeId,
    /// Whether it can be crafted.
    pub unlocked: bool,
    /// Copies dismantled so far.
    pub dismantle_count: u16,
    /// Perks that crafting may choose, sorted.
    pub unlocked_perks: Vec<PerkId>,
}

/// Everything a player owns, as one read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Inventory {
    /// Items, by id.
    pub items: Vec<ItemView>,
    /// Material stacks with a non-zero amount, by material id.
    pub materials: Vec<MaterialStack>,
    /// Pattern progress, by archetype.
    pub patterns: Vec<PatternView>,
}

/// One change pushed to an inventory subscription.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum InventoryDelta {
    /// An item was created or changed.
    Item(ItemView),
    /// An item was destroyed (dismantled, or a frame scrapped).
    ItemRemoved(ItemId),
    /// A material stack's new amount.
    Material(MaterialStack),
    /// A pattern's new progress.
    Pattern(PatternView),
}

/// How a client proves who it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Credential {
    /// Development and tests: a stable subject string.
    Dev {
        /// Unique per player.
        subject: String,
        /// Shown to other players.
        display_name: String,
    },
    /// A backend token: the SpacetimeDB identity token of an anonymous
    /// account (07b §13), or an identity provider's OIDC id_token, which
    /// SpacetimeDB verifies itself (FATE-99, ADR 0016).
    Token(String),
    /// An identity provider's verified (issuer, subject). Only the memory
    /// store takes it, standing in for a provider's id_token in tests and
    /// the dev tools. A real backend learns these from the token it checked.
    Oidc {
        /// The provider (`iss`).
        issuer: String,
        /// The provider's account (`sub`).
        subject: String,
    },
    /// Sandbox mode. Only the memory store accepts it; its items are flagged
    /// `sandbox` and never leave that store.
    Sandbox {
        /// Shown in the sandbox UI.
        display_name: String,
    },
}

/// A signed-in session. Opaque outside the store that issued it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Session {
    /// The account.
    pub account: AccountId,
    /// The store's secret for this session.
    pub token: u128,
}

/// An account as its owner sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountView {
    /// The id.
    pub id: AccountId,
    /// The display name.
    pub display_name: String,
    /// A sandbox account.
    pub sandbox: bool,
    /// [`Utility`] bitflags.
    pub utilities: u32,
    /// The vehicle locked for a run (FATE-98 `Select`), if any.
    pub selected: Option<VehicleId>,
    /// The alien lineage chosen at the end of Mission 1 (FATE-51).
    pub lineage: Option<LineageId>,
    /// Chips in the four slots, in slot order.
    pub chips: Vec<(ChipSlot, ItemId)>,
    /// The end tick of the last solo claim: the next claim starts at or
    /// after it (FATE-136; the sim tick restarts each session).
    #[serde(default)]
    pub last_claim_tick: Option<u64>,
}

/// A vehicle's state (07a `vehicle.state`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VehicleState {
    /// Drivable.
    Ok,
    /// Wrecked for good; it can only be broken down.
    Wrecked,
    /// Broken down into parts and scrap.
    BrokenDown,
}

/// A vehicle in the garage.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VehicleView {
    /// The id.
    pub id: VehicleId,
    /// The class.
    pub class: VehicleClass,
    /// The player's name for it.
    pub name: String,
    /// The frame item.
    pub frame_item: ItemId,
    /// The state.
    pub state: VehicleState,
    /// The always-available loaner pickup: no perks, never broken down.
    pub loaner: bool,
    /// Fitted items by slot, in slot order.
    pub fitted: Vec<(MountSlot, ItemId)>,
    /// Once wrecked: what each fitted item lost, per mille (the break-down
    /// preview needs it).
    #[serde(default)]
    pub wreck_damage: Vec<(ItemId, u16)>,
}

/// A craft order (07a §4, FATE-45).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CraftRequest {
    /// Idempotency key.
    pub request_id: RequestId,
    /// What to make.
    pub archetype: ArchetypeId,
    /// The tier; the account's utilities must allow it.
    pub rarity: Rarity,
    /// One perk per random column, each from the pattern's unlocked perks.
    pub perk_choices: Vec<(u8, PerkId)>,
}

/// Loot the client says it earned in solo play. The server rolls it; the
/// client never names an item, a rarity or a perk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemClaim {
    /// The loot source (an enemy kind, a solo job...).
    pub source: LootSourceId,
    /// How many times it was earned in the claim's interval.
    pub count: u16,
}

/// A solo reward claim (07a §6, FATE-48).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SoloRewardClaim {
    /// Idempotency key.
    pub request_id: RequestId,
    /// First sim tick covered (60 Hz).
    pub start_tick: u64,
    /// Last sim tick covered; must not overlap the previous claim.
    pub end_tick: u64,
    /// The vehicle class used, for the yield table.
    pub vehicle_class: VehicleClass,
    /// Materials mined or scavenged.
    pub materials: Vec<(MaterialId, u32)>,
    /// Loot sources earned.
    pub items: Vec<ItemClaim>,
}

/// What a grant gave.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GrantReceipt {
    /// The account.
    pub account: AccountId,
    /// New items.
    pub items: Vec<ItemView>,
    /// Materials added.
    pub materials: Vec<(MaterialId, u32)>,
    /// Materials refused by the daily caps.
    pub refused: Vec<(MaterialId, u32)>,
}

/// One player's line in a match report (07b §8, FATE-61).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerResult {
    /// The account.
    pub account: AccountId,
    /// The vehicle the player brought, if any. A loaner may be named: it
    /// takes no wreck and no damage.
    pub vehicle: Option<VehicleId>,
    /// The role the player mostly played (`"driver"`, `"gunner"`, …; the
    /// activity's data names them).
    pub role: String,
    /// The team, for team activities (0 otherwise).
    pub team: u8,
    /// Contribution score, which sets the number of drops. At most
    /// `economy.ron`'s `matches.max_contribution`.
    pub contribution: u32,
    /// 1 is best. Players with the same placement tied (a team).
    pub placement: u16,
    /// Finished the activity.
    pub completed: bool,
    /// The owned vehicle was wrecked during the match.
    pub wrecked: bool,
    /// Damage per fitted part of the owned vehicle, 0 to 1000.
    pub part_damage: Vec<(ItemId, u16)>,
}

impl PlayerResult {
    /// A line with no vehicle, role or damage: first place, completed.
    pub fn new(account: AccountId, contribution: u32) -> Self {
        Self {
            account,
            vehicle: None,
            role: String::new(),
            team: 0,
            contribution,
            placement: 1,
            completed: true,
            wrecked: false,
            part_damage: vec![],
        }
    }
}

/// A signed match result from an activity server (trusted).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchResultReport {
    /// Single-use; also the idempotency key. Must name a running match
    /// instance.
    pub match_id: u64,
    /// The activity (for the pity counter and mmr).
    pub activity: ActivityId,
    /// The loot table.
    pub source: LootSourceId,
    /// The activity's Origin trait, if it has one.
    pub origin: Option<OriginId>,
    /// How long the match ran, in seconds.
    pub duration_s: u32,
    /// One line per player.
    pub players: Vec<PlayerResult>,
}

/// A match report and its signature (FATE-61): what an activity server
/// spools and sends, and what `fate-tools admin replay-report` resends.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SignedReport {
    /// The activity server's signature over `signing::report_match_result`.
    pub auth: ServerAuth,
    /// The report.
    pub report: MatchResultReport,
}

/// The first bytes of a spooled report, then the format version.
const REPORT_MAGIC: &[u8; 8] = b"FATEMRR\0";
const REPORT_VERSION: u8 = 1;

impl SignedReport {
    /// The spool file's bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = REPORT_MAGIC.to_vec();
        b.push(REPORT_VERSION);
        b.extend(crate::wire::encode(self));
        b
    }

    /// Reads a spool file's bytes.
    pub fn from_bytes(b: &[u8]) -> Result<Self, String> {
        let body = b
            .strip_prefix(REPORT_MAGIC)
            .ok_or("not a spooled match report")?;
        match body.split_first() {
            Some((&REPORT_VERSION, rest)) => crate::wire::decode(rest).map_err(|e| e.to_string()),
            Some((v, _)) => Err(format!(
                "match report version {v}, this build reads {REPORT_VERSION}"
            )),
            None => Err("an empty match report".into()),
        }
    }

    /// Its spool file in `dir`.
    pub fn path_in(&self, dir: &std::path::Path) -> std::path::PathBuf {
        dir.join(format!("{}.bin", self.report.match_id))
    }
}

/// One player's stored result (07a `match_result`), the results screen's
/// data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatchResultRow {
    /// The match.
    pub match_id: u64,
    /// The activity.
    pub activity: ActivityId,
    /// How long it ran, in seconds.
    pub duration_s: u32,
    /// The player's line, as reported.
    pub line: PlayerResult,
    /// mmr for the activity before and after.
    pub mmr_before: i32,
    /// After.
    pub mmr_after: i32,
    /// What the player got.
    pub receipt: GrantReceipt,
}

/// What a dismantle returned.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DismantleReceipt {
    /// Materials returned.
    pub materials: Vec<(MaterialId, u32)>,
    /// The pattern after merging the item's perks.
    pub pattern: PatternView,
}

/// What a breakdown returned.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BreakdownReceipt {
    /// Parts returned, perks and tuning kept, condition reduced.
    pub items: Vec<ItemView>,
    /// Scrap from the frame.
    pub materials: Vec<(MaterialId, u32)>,
}

/// A settlement project's progress.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectProgress {
    /// The project.
    pub project: ProjectId,
    /// Materials contributed so far.
    pub materials_in: Vec<(MaterialId, u64)>,
    /// All materials are in.
    pub done: bool,
}

/// What a world is for (FATE-47).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorldKind {
    /// A player's world (up to 8 members).
    PlayerWorld,
    /// A settlement.
    Settlement,
    /// An activity map: generated from the seed each run, never edited.
    Activity,
}

/// World settings (07a `world`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldSettings {
    /// What the world is for.
    pub kind: WorldKind,
    /// The settings, as RON.
    pub settings_ron: String,
    /// The world-gen version the seed is read with.
    pub gen_version: u16,
}

/// One persisted terrain edit: 16 opaque bytes in the world crate's fixed
/// little-endian layout (FATE-47, 07a §7). The store never decodes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditRecord(pub [u8; 16]);

/// A world as its members see it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldView {
    /// The id.
    pub id: WorldId,
    /// The owner.
    pub owner: AccountId,
    /// Members, owner first.
    pub members: Vec<AccountId>,
    /// The seed.
    pub seed: u64,
    /// The settings.
    pub settings: WorldSettings,
}

/// A chunk snapshot in object storage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotRef {
    /// Edits up to and including this sequence number are in the snapshot.
    pub upto_seq: u32,
    /// The object key.
    pub object_key: String,
}

/// A chunk's newest snapshot and the edits to replay on top of it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkEdits {
    /// The newest snapshot, if there is one.
    pub snapshot: Option<SnapshotRef>,
    /// `(seq, op)` in order, from the requested sequence number.
    pub edits: Vec<(u32, EditRecord)>,
    /// The sequence number the next append must start at.
    pub next_seq: u32,
}

/// A matchmaking ticket (Phase 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueTicket {
    /// The ticket.
    pub ticket: u64,
    /// The activity.
    pub activity: ActivityId,
    /// The vehicle, locked for the run.
    pub vehicle: VehicleId,
}

/// The kind of trusted server (07a `server_key.role`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerRole {
    /// An activity server.
    Activity,
    /// A world server.
    World,
    /// The matchmaking orchestrator.
    Orchestrator,
}

/// A trusted server's signature over a call's payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerAuth {
    /// The registered server.
    pub server_id: u32,
    /// ed25519 over `blake3(signing bytes)` in the SpacetimeDB adapter; the
    /// store's [`crate::ServerVerifier`] checks it.
    pub signature: Vec<u8>,
}

/// Who records a wreck (07a §5).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WreckAuthority {
    /// Solo play: the owner's client. Damage is clamped so condition can
    /// only drop.
    Solo(Session),
    /// Multiplayer: the server, signed.
    Server(ServerAuth),
}

/// Who writes or reads a world's edit logs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorldAuth {
    /// A world member's client (solo or the owner).
    Member(Session),
    /// The world server, signed.
    Server(ServerAuth),
}

/// The kind of an audit row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditKind {
    /// An item was created (`delta` +1).
    ItemCreated,
    /// An item was destroyed (`delta` −1).
    ItemDestroyed,
    /// An item changed: equip, perk, tuning, condition (`delta` 0).
    ItemChanged,
    /// A material stack changed by `delta`.
    Material,
    /// A vehicle changed: name, wreck, breakdown (`delta` 0).
    Vehicle,
    /// A match result: the player's mmr changed by `delta` (FATE-61).
    Match,
}

/// One audit row (07a `audit_log`). A request writes one row per change, so
/// `(request_id, seq)` is unique.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditRow {
    /// Auto-increment id.
    pub id: u64,
    /// Store time, ms since the Unix epoch.
    pub at_ms: u64,
    /// The account, or 0 for a server.
    pub actor: AccountId,
    /// The account whose inventory changed.
    pub owner: AccountId,
    /// The signing server, for trusted calls.
    pub server: Option<u32>,
    /// The request.
    pub request_id: RequestId,
    /// The row's index within its request.
    pub seq: u16,
    /// What changed.
    pub kind: AuditKind,
    /// The item, if an item changed.
    pub item: Option<ItemId>,
    /// The vehicle, if a vehicle changed.
    pub vehicle: Option<VehicleId>,
    /// The material, if a stack changed.
    pub material: Option<MaterialId>,
    /// The change.
    pub delta: i64,
    /// The method that wrote it.
    pub note: String,
}

/// A pre-store solo save's garage and inventory, in store ids, for the
/// one-time import (FATE-136, `Engine::import_solo`). Only the solo store
/// runs it: it is not a [`crate::wire::Call`], so no client can send it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SoloImport {
    /// The garage's vehicles, oldest first.
    pub vehicles: Vec<ImportVehicle>,
    /// Items in the inventory (not fitted).
    pub items: Vec<ImportItem>,
    /// Material stacks, grams.
    pub materials: Vec<(MaterialId, u64)>,
}

/// One imported vehicle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportVehicle {
    /// Its class.
    pub class: VehicleClass,
    /// Its name.
    pub name: String,
    /// Its state.
    pub state: VehicleState,
    /// What is fitted, by slot.
    pub fitted: Vec<(MountSlot, ImportItem)>,
    /// Once wrecked: what each fitted slot lost, per mille.
    pub wreck_damage: Vec<(MountSlot, u16)>,
}

/// One imported item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportItem {
    /// What it is.
    pub archetype: ArchetypeId,
    /// Its tier.
    pub rarity: Rarity,
    /// Its perks.
    pub perks: Vec<PerkSlotRoll>,
    /// Condition, per mille.
    pub condition: u16,
}

/// What an import did.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportReceipt {
    /// False when the account was already imported (nothing changed).
    pub imported: bool,
    /// Each imported vehicle's new id, in the import's order (`None` for
    /// one left out).
    pub vehicles: Vec<Option<VehicleId>>,
    /// What was left out, and why (unknown archetypes, classes, slots or
    /// materials).
    pub dropped: Vec<String>,
}

/// What kind of world object a piece of debris is (FATE-136).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum DebrisClass {
    /// A chunk of a prop (`data/props`).
    Prop,
    /// A part off a vehicle the player does not own (`data/parts`).
    VehiclePart,
}

/// Where a world object was placed (FATE-136): the chunk it spawned in, its
/// spawn index in that chunk, the piece of it (a prop's chunk, a vehicle's
/// part) and its class. A debris claim names one, and the store claims each
/// placement's piece once per world.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Placement {
    /// The chunk the object spawned in.
    pub chunk: ChunkCoord,
    /// The object's spawn index in that chunk.
    pub index: u32,
    /// The piece: a prop chunk's index, a vehicle part's assembly index.
    pub piece: u16,
    /// What it is; it must be the catalog object's class.
    pub class: DebrisClass,
}
