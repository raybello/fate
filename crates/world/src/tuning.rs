//! Terrain edit tuning from `data/terrain_edits.ron` (FATE-29): the collider
//! budget, brush sizes and soil clumps. Compiled in, like
//! [`crate::materials`].

use std::sync::OnceLock;

use serde::Deserialize;

/// The per-tick collider budget (06b §8 `ColliderBudget`).
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColliderBudget {
    /// Rebuilds (swaps) per tick at most.
    pub max_rebuilds_per_frame: u32,
    /// Main-thread collider work per tick, ms.
    pub max_ms_per_frame: f32,
    /// Chunks within this distance of a dynamic body get colliders, m.
    pub radius_m: f32,
    /// Freed beyond `radius_m` plus this, m.
    pub free_margin_m: f32,
    /// A chunk this close to a wheel is rebuilt first, m.
    pub wheel_reach_m: f32,
    /// Urgent swaps per tick (FATE-133): stale chunks within
    /// `urgent_reach_m` of a wheel are meshed and swapped in the same tick,
    /// before the physics step, nearest the wheel first, so a wheel never
    /// meets the surface from before an edit. 0 turns it off.
    #[serde(default)]
    pub urgent_per_tick: u32,
    /// How close to a wheel a stale chunk must be to be urgent, m.
    #[serde(default = "default_urgent_reach")]
    pub urgent_reach_m: f32,
}

fn default_urgent_reach() -> f32 {
    3.0
}

/// Brush sizes.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrushSizes {
    /// Debug shovel radius, m.
    pub shovel_radius_m: f32,
    /// Explosion radius, m.
    pub explosion_radius_m: f32,
}

/// Explosion craters (FATE-133).
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CraterRules {
    /// Crater radius per cube root of blast energy, m per kJ^(1/3).
    pub radius_per_cbrt_kj: f32,
    /// Bowl depth as a fraction of the radius.
    pub depth_ratio: f32,
    /// Smallest crater radius, m.
    pub min_radius_m: f32,
    /// Largest crater radius, m.
    pub max_radius_m: f32,
    /// Rim mounds around a surface crater (0: no rim).
    pub rim_count: u32,
    /// Rim mound radius as a fraction of the crater radius.
    pub rim_ratio: f32,
    /// A blast deeper below the surface than this many crater radii opens
    /// a closed cavity instead of a bowl.
    pub cavity_depth_ratio: f32,
}

/// Detached islands (FATE-133).
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IslandRules {
    /// The search region is the edit's box plus this much on every side, m.
    pub margin_m: f32,
    /// An island up to this volume drops as soil clumps, m³; a larger one
    /// as a few rigid pieces.
    pub clump_max_m3: f32,
    /// Rigid pieces a larger island splits into, at most.
    pub max_pieces: u32,
}

/// Soil clump rules.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClumpRules {
    /// Removed volume that triggers clumps, m³.
    pub min_removed_m3: f32,
    /// Most clumps per edit.
    pub max_count: u32,
    /// Most clumps alive at once.
    pub max_live: u32,
    /// Most volume per clump, m³.
    pub volume_per_clump_m3: f32,
    /// Clump density as a fraction of the solid's.
    pub density_scale: f32,
    /// Resting linear speed, m/s.
    pub rest_speed: f32,
    /// Resting angular speed, rad/s.
    pub rest_spin: f32,
    /// Rest time before re-voxelising, s.
    pub rest_s: f32,
    /// Lifetime cap, s.
    pub max_life_s: f32,
}

/// The whole file.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditTuning {
    /// Format version (1).
    pub version: u32,
    /// Collider budget.
    pub colliders: ColliderBudget,
    /// Brush sizes.
    pub brushes: BrushSizes,
    /// Soil clumps.
    pub clumps: ClumpRules,
    /// Explosion craters (FATE-133).
    pub craters: CraterRules,
    /// Detached islands (FATE-133).
    pub islands: IslandRules,
    /// Material hardness on the tool-strength scale (FATE-133): a Remove
    /// with [`crate::Edit::strength`] below a sample's hardness leaves it.
    /// Materials not listed have hardness 0.
    #[serde(default)]
    pub hardness: Vec<(crate::voxel::Material, u8)>,
}

/// The data file, compiled in.
pub const TERRAIN_EDITS_RON: &str = include_str!("../../../data/terrain_edits.ron");

impl EditTuning {
    /// Parses and validates the file.
    pub fn parse(src: &str) -> Result<Self, String> {
        let t: EditTuning = ron::from_str(src).map_err(|e| e.to_string())?;
        if t.version != 1 {
            return Err(format!("unsupported version {}", t.version));
        }
        if t.colliders.max_rebuilds_per_frame == 0 || t.colliders.radius_m <= 0.0 {
            return Err("collider budget must allow rebuilds within a positive radius".into());
        }
        if t.clumps.max_count == 0 || t.clumps.volume_per_clump_m3 <= 0.0 {
            return Err("clumps need a positive count and volume".into());
        }
        let c = t.craters;
        if c.radius_per_cbrt_kj <= 0.0 || c.min_radius_m <= 0.0 || c.max_radius_m < c.min_radius_m {
            return Err("craters need a positive scale and min <= max radius".into());
        }
        if !(0.05..=1.0).contains(&c.depth_ratio) {
            return Err("crater depth_ratio must be within 0.05..1".into());
        }
        if t.hardness
            .iter()
            .any(|(_, h)| *h == crate::edit::FULL_STRENGTH)
        {
            return Err("a hardness of 255 would resist even a full-strength edit".into());
        }
        Ok(t)
    }

    /// The hardness of `m` (0 when not listed).
    pub fn hardness(&self, m: crate::voxel::Material) -> u8 {
        self.hardness
            .iter()
            .find(|(k, _)| *k == m)
            .map_or(0, |(_, h)| *h)
    }

    /// The compiled-in tuning.
    pub fn builtin() -> &'static EditTuning {
        static T: OnceLock<EditTuning> = OnceLock::new();
        T.get_or_init(|| {
            EditTuning::parse(TERRAIN_EDITS_RON).expect("data/terrain_edits.ron is valid")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_file_has_the_spec_values() {
        let t = EditTuning::builtin();
        assert_eq!(t.colliders.max_rebuilds_per_frame, 2);
        assert_eq!(t.colliders.max_ms_per_frame, 1.5);
        assert_eq!(t.colliders.radius_m, 48.0);
        assert_eq!(t.brushes.shovel_radius_m, 1.0);
        assert_eq!(t.brushes.explosion_radius_m, 2.0);
        assert_eq!(t.clumps.min_removed_m3, 0.5);
        assert_eq!(t.clumps.max_count, 12);
        assert!(t.clumps.max_live >= t.clumps.max_count);
        assert_eq!(t.clumps.rest_s, 2.0);
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let bad = TERRAIN_EDITS_RON.replacen("radius_m: 48.0,", "radius_m: 48.0, extra: 1,", 1);
        assert!(EditTuning::parse(&bad).is_err());
    }
}
