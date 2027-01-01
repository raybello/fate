//! Fate game rules: vehicles, parts, damage, perks, loot and missions.
//!
//! Today it holds the minimal ECS glue to the physics world ([`physics`]),
//! vehicles assembled from part data ([`vehicle`], [`content`]) and the
//! scripted scenes ([`scenarios`]) shared by the headless runner and the
//! clients. See `docs/architecture/game.md`.

pub mod abilities;
pub mod ability_systems;
pub mod activity;
pub mod ai;
pub mod aim;
pub mod brawl;
pub mod brawl_map;
pub mod cargo;
pub mod channel;
pub mod content;
pub mod craft;
pub mod crane;
pub mod cutscene;
pub mod damage;
pub mod debris;
pub mod excavator;
pub mod foliage;
pub mod garage;
pub mod haul;
pub mod impostor;
pub mod inventory_store;
pub mod items;
pub mod join;
pub mod lag_comp;
pub mod lod;
pub mod loot;
pub mod match_vehicle;
pub mod meta_bridge;
pub mod mission;
pub mod objective_cues;
pub mod origin;
pub mod physics;
pub mod possess;
pub mod power;
pub mod project;
pub mod props;
pub mod pump;
pub mod quarry;
pub mod replicate;
pub mod rewind;
pub mod save;
pub mod scavenge;
pub mod scenarios;
pub mod self_right;
pub mod settlement;
pub mod sim_host;
pub mod sound;
pub mod spark;
pub mod stats;
pub mod structure;
pub mod terrain;
pub mod tow;
pub mod vehicle;
pub mod waves;
pub mod weapons;
pub mod world_areas;
pub mod world_caches;
pub mod world_meta;
pub mod yard_props;

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Package names of the internal crates this crate depends on, in
/// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
pub const INTERNAL_DEPS: &[&str] = &[
    fate_core::CRATE_NAME,
    fate_sim::CRATE_NAME,
    fate_world::CRATE_NAME,
    fate_meta::CRATE_NAME,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_matches_package() {
        assert_eq!(CRATE_NAME, "fate-game");
    }
}
