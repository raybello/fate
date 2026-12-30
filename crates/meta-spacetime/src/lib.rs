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

use fate_meta::*;
use spacetimedb_sdk::Table;

pub mod lobby;
#[allow(missing_docs, clippy::all, unused)]
mod module_bindings;
// The MetaStore (servers and tools): its futures are Send, which the
// browser SDK's are not, so the browser build has only the lobby.
#[cfg(not(feature = "browser"))]
mod store;
#[cfg(not(feature = "browser"))]
pub use store::SpacetimeStore;

use module_bindings::{MyPerksTableAccess, MyTuningTableAccess};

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

pub(crate) fn item_view(
    db: &module_bindings::RemoteTables,
    row: &module_bindings::ItemInstance,
) -> ItemView {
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
