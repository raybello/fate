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
    /// Seconds a switch between levels takes, the two levels dithered into
    /// each other; 0 switches at once.
    pub fade_s: f32,
    /// Pixels 1 m covers at 1 m on the view the `distance_m` are for (1080
    /// pixels high, 60 degrees: 935). Switch distances scale with a view's
    /// pixels per metre over this, so a mesh switches at the same size on
    /// screen at any resolution and field of view.
    pub reference_px_per_m: f32,
    /// Least and most that scaling.
    pub screen_scale: (f32, f32),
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
    /// The far version of a placed structure (FATE-128): one more level,
    /// after its class's, for the models in [`Self::far_models`]. Its
    /// `distance_m` is the Medium preset's; the renderer switches at the
    /// preset's `structure_far_m` (`data/graphics.ron`).
    pub far: LodStep,
    /// The `assets/props/<name>/` folders that get [`Self::far`]: the camp,
    /// garage, pump stations, settlement buildings, tunnel portals and
    /// large props.
    pub far_models: Vec<String>,
    /// `assets/props/<name>/` folders with levels of their own instead of
    /// the prop class's (FATE-128 5d: the Brawl yard's props).
    #[serde(default)]
    pub own: Vec<OwnLevels>,
}

/// Levels for a few prop folders, in place of the prop class's.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnLevels {
    /// The `assets/props/<name>/` folders.
    pub models: Vec<String>,
    /// Their levels, finest first.
    pub levels: Vec<LodStep>,
}

/// The folder name of a model at repo path `path` under `assets/props/`.
fn prop_folder(path: &str) -> Option<String> {
    let p = path.replace('\\', "/");
    p.split("assets/props/")
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .map(str::to_string)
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
        if !(t.fade_s >= 0.0 && t.fade_s <= 2.0) {
            return Err("fade_s must be in 0..=2".into());
        }
        let (lo, hi) = t.screen_scale;
        if t.reference_px_per_m <= 0.0 || !(lo > 0.0 && lo <= 1.0 && hi >= 1.0) {
            return Err(
                "reference_px_per_m must be positive and screen_scale span 1 (lo in 0..=1, hi 1 or more)"
                    .into(),
            );
        }
        if !(0.0..=1.0).contains(&t.keep_below) {
            return Err("keep_below must be in 0..=1".into());
        }
        let own = t.own.iter().map(|o| ("own", &o.levels[..]));
        for (name, steps) in t.classes().into_iter().chain(own) {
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
        let lasts = std::iter::once(&t.prop[..]).chain(t.own.iter().map(|o| &o.levels[..]));
        for steps in lasts {
            let last = steps.last().copied().unwrap_or(LodStep {
                triangles: 1.0,
                error_m: 0.0,
                distance_m: 0.0,
            });
            if t.far.triangles >= last.triangles
                || t.far.triangles <= 0.0
                || t.far.error_m <= last.error_m
                || t.far.distance_m <= last.distance_m
            {
                return Err(
                    "far: needs fewer triangles, a larger error and a larger distance than the last prop level".into(),
                );
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for o in &t.own {
            if o.levels.is_empty() {
                return Err("own: every entry needs levels".into());
            }
            for m in &o.models {
                if !seen.insert(m.as_str()) {
                    return Err(format!("own: {m} is listed twice"));
                }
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

    /// The levels of the model at repo path `path`: its class's, then the
    /// far version for a structure in [`Self::far_models`].
    pub fn steps(&self, path: &str) -> Vec<LodStep> {
        let mut out = self.for_path(path).to_vec();
        if self.is_far_model(path) {
            out.push(self.far);
        }
        out
    }

    /// Whether the model at repo path `path` gets the far version.
    pub fn is_far_model(&self, path: &str) -> bool {
        prop_folder(path).is_some_and(|name| self.far_models.contains(&name))
    }

    /// The level number of the far version of the model at `path`, if it
    /// has one (levels count from 1).
    pub fn far_level(&self, path: &str) -> Option<u8> {
        self.is_far_model(path)
            .then(|| self.for_path(path).len() as u8 + 1)
    }

    /// The levels of the model at repo path `path`: its own (a folder in
    /// [`Self::own`]), else its class's, by its folder.
    pub fn for_path(&self, path: &str) -> &[LodStep] {
        if let Some(name) = prop_folder(path)
            && let Some(o) = self.own.iter().find(|o| o.models.contains(&name))
        {
            return &o.levels;
        }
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
    fn structures_get_the_far_version_and_foliage_does_not() {
        let t = ModelLods::builtin();
        let portal = "assets/props/tunnel_portal/tunnel_portal.glb";
        assert!(t.is_far_model(portal));
        assert_eq!(t.steps(portal).len(), t.prop.len() + 1);
        assert_eq!(*t.steps(portal).last().unwrap(), t.far);
        assert_eq!(t.far_level(portal), Some(t.prop.len() as u8 + 1));
        for other in [
            "assets/props/tree_pine/tree_pine.glb",
            "assets/props/rock_boulder/rock_boulder.glb",
            "assets/vehicles/pickup/pickup.glb",
        ] {
            assert!(!t.is_far_model(other), "{other}");
            assert_eq!(t.steps(other), t.for_path(other));
            assert_eq!(t.far_level(other), None);
        }
        // Every listed structure has a model.
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/props");
        for m in &t.far_models {
            let f = format!("{root}/{m}/{m}.glb");
            assert!(std::path::Path::new(&f).exists(), "{f}");
        }
    }

    #[test]
    fn the_yard_props_have_levels_of_their_own() {
        let t = ModelLods::builtin();
        let own = &t.own[0];
        let c = "assets/props/yard_container/yard_container.glb";
        assert_eq!(t.for_path(c), own.levels);
        // Their far version follows their own levels.
        assert_eq!(t.steps(c).len(), own.levels.len() + 1);
        assert_eq!(t.far_level(c), Some(own.levels.len() as u8 + 1));
        // They keep the class's stops and add some between.
        for s in &t.prop {
            assert!(own.levels.contains(s), "{s:?}");
        }
        for other in [
            "assets/props/yard_gantry/yard_gantry.glb",
            "assets/props/yard_fence_chain/yard_fence_chain.glb",
            "assets/props/tree_pine/tree_pine.glb",
        ] {
            assert_eq!(t.for_path(other), t.prop, "{other}");
        }
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/props");
        for m in &own.models {
            let f = format!("{root}/{m}/{m}.glb");
            assert!(std::path::Path::new(&f).exists(), "{f}");
        }
        let twice = MODEL_LODS_RON.replacen(
            "\"yard_barrier\",\n                \"yard_container\",",
            "\"yard_barrier\",\n                \"yard_barrier\",",
            1,
        );
        assert_ne!(twice, MODEL_LODS_RON);
        assert!(ModelLods::parse(&twice).is_err());
    }

    #[test]
    fn levels_out_of_order_are_rejected() {
        let bad = MODEL_LODS_RON.replacen("distance_m: 60.0", "distance_m: 5.0", 1);
        assert!(ModelLods::parse(&bad).is_err());
    }
}
