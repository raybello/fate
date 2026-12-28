//! Identifiers. Row ids (`AccountId`, `ItemId`, ...) are assigned by the
//! store and never reused. Content ids (`ArchetypeId`, `MaterialId`, ...) come
//! from the string keys in `data/` (`"tire.all_terrain"`, `"mat.scrap_steel"`)
//! through a stable hash, so the persisted columns stay small integers while
//! the data stays keyed by name.

use serde::{Deserialize, Serialize};
use xxhash_rust::xxh3::xxh3_64;

/// A player account. Stable and never reused.
pub type AccountId = u64;
/// An `item_instance` row.
pub type ItemId = u64;
/// A player world (seed, settings and edit logs).
pub type WorldId = u64;
/// A vehicle in a garage.
pub type VehicleId = u64;
/// A settlement.
pub type SettlementId = u64;
/// A client-supplied idempotency key. Repeating a mutating call with the same
/// id returns the first result without applying it again.
pub type RequestId = u128;

/// The stable 64-bit hash every content id is derived from.
pub fn key_hash(key: &str) -> u64 {
    xxh3_64(key.as_bytes())
}

macro_rules! content_id {
    ($(#[$doc:meta])* $name:ident($int:ty)) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        pub struct $name(pub $int);

        impl $name {
            /// The id for a data key, such as `"tire.all_terrain"`. Two keys
            /// that collide are caught by the catalog when it is built.
            pub fn of(key: &str) -> Self {
                // Truncating the hash is the point: the column is narrow.
                Self(key_hash(key) as $int)
            }
        }
    };
}

content_id!(
    /// A part, weapon or frame archetype (`data/parts`, `data/weapons`).
    ArchetypeId(u32)
);
content_id!(
    /// A perk (`data/perks`).
    PerkId(u32)
);
content_id!(
    /// A crafting material (`data/materials_items.ron`).
    MaterialId(u16)
);
content_id!(
    /// A vehicle class (`data/vehicles`).
    VehicleClass(u32)
);
content_id!(
    /// A kind of mount slot on a vehicle (tyre, weapon mount, engine bay...).
    SlotKind(u32)
);
content_id!(
    /// A loot source: an activity, mission, enemy or solo-claim kind
    /// (`data/loot/<source>.ron`).
    LootSourceId(u32)
);
content_id!(
    /// The Origin trait an activity's drops carry.
    OriginId(u32)
);
content_id!(
    /// An activity (Phase 3 matchmaking, and the pity counter).
    ActivityId(u16)
);
content_id!(
    /// A mount on a vehicle: the hash of its anchor name in
    /// `data/vehicles` (`"ANCHOR_wheel_fl"`), as FATE-98's loadouts key it.
    MountSlot(u32)
);
content_id!(
    /// An alien lineage (`data/lineages`).
    LineageId(u16)
);
content_id!(
    /// A settlement project (07a §13).
    ProjectId(u16)
);

content_id!(
    /// A world object's debris in the catalog (FATE-136): a prop chunk
    /// (`"prop.wreck_shell/chunk_0"`) or a vehicle part (`"tire.street"`).
    DebrisId(u32)
);

/// A tunable stat (07a `item_tuning.stat`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct StatId(pub u8);

/// A chunk of a world, in chunk coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ChunkCoord {
    /// Chunk x.
    pub x: i32,
    /// Chunk y.
    pub y: i32,
    /// Chunk z.
    pub z: i32,
}
