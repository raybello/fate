//! Streamed damage silhouettes for the vehicle HUD.

use crate::demo::assets;
use fate_render::TextureData;
use fate_ui::silhouette::Silhouette;

/// One vehicle's damage silhouette files, by its model: (glb path, regions
/// mask png, colour table), as `tools/blender/topdown_all.sh` renders them.
/// The masks are streamed (fetched the first time the vehicle is driven;
/// `scripts/copy-streamed-assets.sh` ships them); the colour tables, about
/// 1 KB of text each, are compiled in.
macro_rules! silhouette {
    ($id:literal) => {
        (
            concat!("assets/vehicles/", $id, "/", $id, ".glb"),
            concat!("assets/ui/vehicle_topdown_", $id, "_regions.png"),
            include_str!(concat!(
                "../../../assets/ui/vehicle_topdown_",
                $id,
                "_regions.ron"
            )),
        )
    };
}

/// Every vehicle the HUD draws a damage silhouette for: the art pickup, the
/// ten fleet vehicles and the crane. Sorted.
const SILHOUETTES: &[(&str, &str, &str)] = &[
    silhouette!("ambulance"),
    silhouette!("armoured_car"),
    silhouette!("armoured_van"),
    silhouette!("box_truck"),
    silhouette!("cab_truck"),
    silhouette!("city_bus"),
    silhouette!("crane_k51"),
    silhouette!("panel_van"),
    silhouette!("pickup"),
    silhouette!("police_sedan"),
    silhouette!("sedan"),
    silhouette!("semi_tractor"),
];

/// Where a model's silhouette stands.
pub(super) enum Load {
    /// Its mask is on its way (web).
    Pending,
    /// Reduced 4× (128 × 256).
    Ready(Silhouette),
    /// No silhouette for this model, or its mask failed to load: the HUD
    /// then lists damaged parts only.
    Missing,
}

/// The silhouette for vehicle model `glb`, requesting its mask on first use.
pub(super) fn silhouette_for(glb: &str) -> Load {
    let Some((_, png, ron)) = SILHOUETTES.iter().find(|(m, _, _)| *m == glb) else {
        return Load::Missing;
    };
    match assets::file(png) {
        assets::Fetch::Pending => Load::Pending,
        assets::Fetch::Failed => Load::Missing,
        assets::Fetch::Ready(bytes) => TextureData::from_png(&bytes)
            .ok()
            .and_then(|m| Silhouette::new(&m.rgba, m.width, m.height, ron, 4).ok())
            .map_or(Load::Missing, Load::Ready),
    }
}

/// The model the HUD starts with, before a vehicle is known.
pub(super) const DEFAULT_SILHOUETTE: &str = "assets/vehicles/pickup/pickup.glb";

#[cfg(test)]
mod silhouette_tests {
    use super::*;

    /// Every damage silhouette loads (natively the mask is read from the
    /// checkout at once), is the 128 × 256 map the texture is sized for,
    /// and is of a model that exists.
    #[test]
    fn every_vehicle_silhouette_loads() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let ready = |glb: &str| match silhouette_for(glb) {
            Load::Ready(s) => Some(s),
            Load::Pending | Load::Missing => None,
        };
        for (glb, png, _) in SILHOUETTES {
            assert!(root.join(glb).exists(), "{glb}");
            assert!(root.join(png).exists(), "{png}");
            let s = ready(glb).unwrap_or_else(|| panic!("{glb}: no silhouette"));
            assert_eq!((s.width, s.height), (128, 256), "{glb}");
            assert!(s.nodes.len() > 1, "{glb}: one part");
        }
        assert!(ready(DEFAULT_SILHOUETTE).is_some());
        assert!(ready("assets/vehicles/nope/nope.glb").is_none());
        // Sorted, so additions land on their own line.
        assert!(SILHOUETTES.windows(2).all(|w| w[0].0 < w[1].0));
    }
}
