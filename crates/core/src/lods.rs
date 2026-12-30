//! Level-of-detail chains for models (FATE-127): the schema of
//! `data/model_lods.ron`, shared by the import step that builds the chains
//! (`fate-tools mesh-opt`) and the renderer that switches them. Compiled
//! in, so native and wasm read the same numbers.

use serde::Deserialize;

/// One coarser level of a class.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LodStep {
    /// Share of the full mesh's triangles the level aims for.
    pub triangles: f32,
    /// Most a vertex of the full mesh may be from the level's surface, m.
    pub error_m: f32,
    /// Distance from the camera to the mesh's bounding sphere from which it
    /// may draw, m, before the preset's `lod_distance_scale`.
    pub distance_m: f32,
}

/// The whole of `data/model_lods.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelLods {
    /// File format version.
    pub version: u32,
    /// Most pixels a level's measured deviation may cover where it draws.
    pub max_error_px: f32,
    /// Share of a switch distance to come back inside before a mesh
    /// returns to the finer level.
    pub hysteresis: f32,
    /// Meshes under this many triangles get no chain.
    pub min_triangles: u32,
    /// Most triangles a kept level has, as a share of the level before it.
    pub keep_below: f32,
    /// `assets/vehicles/`, finest coarser level first.
    pub vehicle: Vec<LodStep>,
    /// `assets/props/`.
    pub prop: Vec<LodStep>,
    /// `assets/enemies/`.
    pub enemy: Vec<LodStep>,
    /// `assets/weapons/`.
    pub weapon: Vec<LodStep>,
}

/// `data/model_lods.ron`, compiled in.
pub const MODEL_LODS_RON: &str = include_str!("../../../data/model_lods.ron");

impl ModelLods {
    /// Parses and validates the file.
    pub fn parse(src: &str) -> Result<Self, String> {
        let t: Self = ron::from_str(src).map_err(|e| e.to_string())?;
        if t.version != 1 {
            return Err(format!("unsupported version {}", t.version));
        }
        if t.max_error_px <= 0.0 || !(0.0..1.0).contains(&t.hysteresis) {
            return Err("max_error_px must be positive and hysteresis in 0..1".into());
        }
        if !(0.0..=1.0).contains(&t.keep_below) {
            return Err("keep_below must be in 0..=1".into());
        }
        for (name, steps) in t.classes() {
            let mut last = LodStep {
                triangles: 1.0,
                error_m: 0.0,
                distance_m: 0.0,
            };
            for s in steps {
                if s.triangles >= last.triangles
                    || s.triangles <= 0.0
                    || s.error_m <= last.error_m
                    || s.distance_m <= last.distance_m
                {
                    return Err(format!(
                        "{name}: each level needs fewer triangles, a larger error and a larger distance than the one before"
                    ));
                }
                last = *s;
            }
        }
        Ok(t)
    }

    /// The compiled-in table.
    pub fn builtin() -> &'static Self {
        static T: std::sync::OnceLock<ModelLods> = std::sync::OnceLock::new();
        T.get_or_init(|| Self::parse(MODEL_LODS_RON).expect("data/model_lods.ron is valid"))
    }

    /// Every class with its levels.
    pub fn classes(&self) -> [(&'static str, &[LodStep]); 4] {
        [
            ("vehicle", &self.vehicle),
            ("prop", &self.prop),
            ("enemy", &self.enemy),
            ("weapon", &self.weapon),
        ]
    }

    /// The levels of `class` (`prop` for an unknown one).
    pub fn class(&self, class: &str) -> &[LodStep] {
        match class {
            "vehicle" => &self.vehicle,
            "enemy" => &self.enemy,
            "weapon" => &self.weapon,
            _ => &self.prop,
        }
    }

    /// The levels of the model at repo path `path`, by its folder.
    pub fn for_path(&self, path: &str) -> &[LodStep] {
        self.class(if path.contains("assets/vehicles/") {
            "vehicle"
        } else if path.contains("assets/enemies/") {
            "enemy"
        } else if path.contains("assets/weapons/") {
            "weapon"
        } else {
            "prop"
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_parses_and_paths_pick_their_class() {
        let t = ModelLods::builtin();
        assert_eq!(t.for_path("assets/vehicles/pickup/pickup.glb"), t.vehicle);
        assert_eq!(t.for_path("assets/weapons/mg_heavy/mg_heavy.glb"), t.weapon);
        assert_eq!(t.for_path("assets/enemies/x/x.glb"), t.enemy);
        assert_eq!(t.for_path("assets/props/x/x.glb"), t.prop);
    }

    #[test]
    fn levels_out_of_order_are_rejected() {
        let bad = MODEL_LODS_RON.replacen("distance_m: 60.0", "distance_m: 5.0", 1);
        assert!(ModelLods::parse(&bad).is_err());
    }
}
