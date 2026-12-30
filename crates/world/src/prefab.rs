//! Prefab definitions (FATE-28): structures placed by world generation are
//! objects made of breakable rigid pieces, not voxels (06b §7). Each file in
//! `data/prefabs/` names its glTF (when the art exists) and lists its pieces
//! as boxes, which is what the game uses until then.

use std::sync::OnceLock;

use fate_core::Vec3;
use serde::Deserialize;

/// One breakable piece: a box.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrefabPiece {
    /// Name, unique in the prefab.
    pub name: String,
    /// Half-extents, m.
    pub half: Vec3,
    /// Centre relative to the prefab origin (on the ground), m.
    pub offset: Vec3,
    /// Mass, kg.
    pub mass: f32,
    /// Impulse that knocks it loose, N·s; `None` is fixed.
    pub break_impulse: Option<f32>,
    /// Debug colour, linear RGB, until the art arrives.
    pub colour: (f32, f32, f32),
}

/// A salvage node: what it rolls and how often (FATE-136: the charge count
/// moved here from the FATE-34 loot table, which the store table replaces).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Salvage {
    /// Its store loot source (`salvage.wreck`; `salvage.wreck.last` on the
    /// last charge, with the debris).
    pub table: String,
    /// Times it can be scavenged.
    pub charges: u8,
}

/// One `data/prefabs/*.ron` file.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrefabDef {
    /// Format version (1).
    pub version: u32,
    /// Id used by placements.
    pub id: String,
    /// glTF node for the art, when it exists.
    pub mesh: String,
    /// The streamed model drawn in place of the pieces once it loads, and
    /// the glb node to draw (FATE-52: `("assets/props/<id>/<id>.glb",
    /// "<id>")`, made through GenCraft and TRELLIS.2). Without one, the
    /// pieces are drawn. The pieces stay the collision either way.
    #[serde(default)]
    pub model: Option<(String, String)>,
    /// The salvage node, if this is one.
    pub salvage: Option<Salvage>,
    /// The pieces.
    pub pieces: Vec<PrefabPiece>,
}

/// The prefab files, compiled in, by file name.
pub const PREFAB_FILES: &[(&str, &str)] = &[
    (
        "house_small.ron",
        include_str!("../../../data/prefabs/house_small.ron"),
    ),
    (
        "house_large.ron",
        include_str!("../../../data/prefabs/house_large.ron"),
    ),
    (
        "gas_station.ron",
        include_str!("../../../data/prefabs/gas_station.ron"),
    ),
    (
        "wreck_car.ron",
        include_str!("../../../data/prefabs/wreck_car.ron"),
    ),
    (
        "grid_pylon.ron",
        include_str!("../../../data/prefabs/grid_pylon.ron"),
    ),
    (
        "smelter.ron",
        include_str!("../../../data/prefabs/smelter.ron"),
    ),
    (
        "crystal_seed.ron",
        include_str!("../../../data/prefabs/crystal_seed.ron"),
    ),
    (
        "camp_tent.ron",
        include_str!("../../../data/prefabs/camp_tent.ron"),
    ),
    (
        "workbench.ron",
        include_str!("../../../data/prefabs/workbench.ron"),
    ),
    (
        "tunnel_portal.ron",
        include_str!("../../../data/prefabs/tunnel_portal.ron"),
    ),
];

/// Parses and validates one prefab file.
pub fn parse(src: &str) -> Result<PrefabDef, String> {
    let p: PrefabDef = ron::from_str(src).map_err(|e| e.to_string())?;
    if p.version != 1 {
        return Err(format!("unsupported version {}", p.version));
    }
    if p.pieces.is_empty() {
        return Err(format!("{}: no pieces", p.id));
    }
    Ok(p)
}

/// Every compiled-in prefab.
pub fn library() -> &'static [PrefabDef] {
    static L: OnceLock<Vec<PrefabDef>> = OnceLock::new();
    L.get_or_init(|| {
        PREFAB_FILES
            .iter()
            .map(|(name, src)| parse(src).unwrap_or_else(|e| panic!("data/prefabs/{name}: {e}")))
            .collect()
    })
}

/// The prefab with `id`.
pub fn get(id: &str) -> Option<&'static PrefabDef> {
    library().iter().find(|p| p.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_prefab_file_loads_and_is_compiled_in() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/prefabs");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .expect("data/prefabs")
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.ends_with(".ron"))
            .collect();
        on_disk.sort();
        let mut built: Vec<String> = PREFAB_FILES.iter().map(|(n, _)| n.to_string()).collect();
        built.sort();
        assert_eq!(on_disk, built, "add new prefab files to PREFAB_FILES");
        assert_eq!(library().len(), 10);
        for id in [
            "house.small",
            "house.large",
            "gas_station",
            "wreck.car",
            "crystal_seed",
            "camp_tent",
            "workbench",
            "grid_pylon",
            "tunnel_portal",
            "smelter",
        ] {
            assert!(get(id).is_some(), "{id}");
        }
        assert!(
            get("wreck.car").unwrap().salvage.is_some(),
            "wrecks are salvage nodes"
        );
    }

    #[test]
    fn every_placement_names_a_prefab() {
        let g = crate::worldgen::Generator::new(3);
        for pl in g.placements() {
            assert!(get(&pl.prefab_id).is_some(), "{}", pl.prefab_id);
        }
    }
}
