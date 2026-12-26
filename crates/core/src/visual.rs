//! Render tuning data shared by the renderer and the tools (FATE-30):
//! graphics presets from `data/graphics.ron` and time-of-day lighting from
//! `data/lighting.ron`.
//!
//! The schemas live here, not in `fate-render`, because `fate-tools`
//! (headless, never linked to the renderer) renders their docs tables. Both
//! files are compiled in, so native and wasm read the same numbers.

use serde::Deserialize;

/// A graphics preset name.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Deserialize, PartialOrd, Ord)]
pub enum PresetId {
    /// Lowest cost: one shadow cascade, no bloom, no FXAA.
    Low,
    /// The budget target: 3 cascades at 2048², 150 m.
    Medium,
    /// More cascades, distance and particles.
    High,
}

impl PresetId {
    /// Every preset, cheapest first.
    pub const ALL: [PresetId; 3] = [PresetId::Low, PresetId::Medium, PresetId::High];

    /// Parses `low`, `medium` or `high` (any case).
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "low" => Some(Self::Low),
            "medium" | "med" => Some(Self::Medium),
            "high" => Some(Self::High),
            _ => None,
        }
    }

    /// Lower-case name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

/// One row of `data/graphics.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphicsPreset {
    /// Which preset.
    pub id: PresetId,
    /// Shadow map size per cascade, texels.
    pub shadow_size: u32,
    /// Shadow cascades, 1 to 4.
    pub cascades: u32,
    /// How far shadows reach, metres.
    pub shadow_distance: f32,
    /// Terrain material texture size, texels.
    pub terrain_texture: u32,
    /// Particle pool size.
    pub particles: u32,
    /// Projected decal slots, at most [`MAX_DECALS`].
    pub decals: u32,
    /// Bloom and glow pass on.
    pub bloom: bool,
    /// FXAA after tone mapping.
    pub fxaa: bool,
    /// MSAA samples, 1 or 4.
    pub msaa: u32,
    /// Distance beyond which vehicles draw merged, metres.
    pub part_lod_distance: f32,
}

/// Most decals any preset may ask for (the shader's uniform array size).
pub const MAX_DECALS: u32 = 64;

/// Most shadow cascades.
pub const MAX_CASCADES: u32 = 4;

/// The whole of `data/graphics.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphicsTable {
    /// File format version.
    pub version: u32,
    /// One entry per [`PresetId`].
    pub presets: Vec<GraphicsPreset>,
    /// Cascade split blend: 0 uniform, 1 logarithmic.
    pub cascade_lambda: f32,
    /// Cascade cap on WebGL2.
    pub webgl2_max_cascades: u32,
    /// Particle pool cap on WebGL2.
    pub webgl2_max_particles: u32,
    /// Bloom threshold, linear luminance after exposure.
    pub bloom_threshold: f32,
    /// Soft knee width of the threshold.
    pub bloom_knee: f32,
    /// Strength of the glow added back.
    pub bloom_intensity: f32,
}

/// `data/graphics.ron`, compiled in.
pub const GRAPHICS_RON: &str = include_str!("../../../data/graphics.ron");

impl GraphicsTable {
    /// Parses and validates a graphics file.
    pub fn parse(src: &str) -> Result<Self, String> {
        let t: GraphicsTable = ron::from_str(src).map_err(|e| e.to_string())?;
        if t.version != 1 {
            return Err(format!("unsupported version {}", t.version));
        }
        for id in PresetId::ALL {
            if !t.presets.iter().any(|p| p.id == id) {
                return Err(format!("preset {id:?} is missing"));
            }
        }
        for p in &t.presets {
            if !(1..=MAX_CASCADES).contains(&p.cascades) {
                return Err(format!("{:?}: cascades must be 1 to {MAX_CASCADES}", p.id));
            }
            if p.decals > MAX_DECALS {
                return Err(format!("{:?}: at most {MAX_DECALS} decals", p.id));
            }
            if !p.shadow_size.is_power_of_two() || !p.terrain_texture.is_power_of_two() {
                return Err(format!("{:?}: texture sizes must be powers of two", p.id));
            }
            if p.msaa != 1 && p.msaa != 4 {
                return Err(format!("{:?}: msaa must be 1 or 4", p.id));
            }
            if p.shadow_distance <= 0.0 || p.part_lod_distance <= 0.0 {
                return Err(format!("{:?}: distances must be positive", p.id));
            }
        }
        if !(0.0..=1.0).contains(&t.cascade_lambda) {
            return Err("cascade_lambda must be in 0..=1".into());
        }
        Ok(t)
    }

    /// The compiled-in table.
    pub fn builtin() -> &'static GraphicsTable {
        static T: std::sync::OnceLock<GraphicsTable> = std::sync::OnceLock::new();
        T.get_or_init(|| GraphicsTable::parse(GRAPHICS_RON).expect("data/graphics.ron is valid"))
    }

    /// The preset `id`.
    pub fn preset(&self, id: PresetId) -> &GraphicsPreset {
        self.presets
            .iter()
            .find(|p| p.id == id)
            .expect("parse checked every preset is present")
    }
}

/// One row of `data/lighting.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LightingPreset {
    /// Name, such as `noon` or `dusk`.
    pub id: String,
    /// Sun height above the horizon, degrees.
    pub sun_elevation: f32,
    /// Sun bearing, degrees: 0 towards −Z, 90 towards +X.
    pub sun_azimuth: f32,
    /// Sun colour, linear RGB.
    pub sun_color: (f32, f32, f32),
    /// Sun radiance scale.
    pub sun_intensity: f32,
    /// Sky colour straight up, linear RGB.
    pub zenith: (f32, f32, f32),
    /// Sky colour at the horizon, and the fog colour.
    pub horizon: (f32, f32, f32),
    /// Ambient from below.
    pub ground: (f32, f32, f32),
    /// Distance fog per metre.
    pub fog_density: f32,
    /// Height fog density at the base, per metre.
    pub height_fog_density: f32,
    /// Height fog base, metres.
    pub height_fog_base: f32,
    /// Height fog e-folding height, metres.
    pub height_fog_falloff: f32,
    /// Scene exposure before tone mapping.
    pub exposure: f32,
}

impl LightingPreset {
    /// Unit vector towards the sun (Y up, azimuth 0 along −Z).
    pub fn sun_dir(&self) -> glam::Vec3 {
        let (el, az) = (
            self.sun_elevation.to_radians(),
            self.sun_azimuth.to_radians(),
        );
        glam::Vec3::new(el.cos() * az.sin(), el.sin(), -el.cos() * az.cos())
    }
}

/// The whole of `data/lighting.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LightingTable {
    /// File format version.
    pub version: u32,
    /// Time-of-day presets.
    pub presets: Vec<LightingPreset>,
}

/// `data/lighting.ron`, compiled in.
pub const LIGHTING_RON: &str = include_str!("../../../data/lighting.ron");

impl LightingTable {
    /// Parses and validates a lighting file.
    pub fn parse(src: &str) -> Result<Self, String> {
        let t: LightingTable = ron::from_str(src).map_err(|e| e.to_string())?;
        if t.version != 1 {
            return Err(format!("unsupported version {}", t.version));
        }
        if t.presets.is_empty() {
            return Err("no presets".into());
        }
        for p in &t.presets {
            if !(-10.0..=90.0).contains(&p.sun_elevation) {
                return Err(format!("{}: sun_elevation must be -10 to 90", p.id));
            }
            if p.height_fog_falloff <= 0.0 || p.exposure <= 0.0 {
                return Err(format!("{}: falloff and exposure must be positive", p.id));
            }
        }
        Ok(t)
    }

    /// The compiled-in table.
    pub fn builtin() -> &'static LightingTable {
        static T: std::sync::OnceLock<LightingTable> = std::sync::OnceLock::new();
        T.get_or_init(|| LightingTable::parse(LIGHTING_RON).expect("data/lighting.ron is valid"))
    }

    /// A preset by name.
    pub fn get(&self, id: &str) -> Option<&LightingPreset> {
        self.presets.iter().find(|p| p.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_files_parse() {
        let g = GraphicsTable::builtin();
        assert_eq!(g.preset(PresetId::Medium).cascades, 3);
        assert_eq!(g.preset(PresetId::Medium).shadow_size, 2048);
        assert!(LightingTable::builtin().get("noon").is_some());
        assert!(LightingTable::builtin().get("dusk").is_some());
    }

    #[test]
    fn presets_get_more_expensive() {
        let g = GraphicsTable::builtin();
        let [lo, med, hi] = PresetId::ALL.map(|id| g.preset(id));
        assert!(lo.cascades <= med.cascades && med.cascades <= hi.cascades);
        assert!(lo.particles < med.particles && med.particles <= hi.particles);
        assert!(lo.shadow_distance < med.shadow_distance);
    }

    #[test]
    fn unknown_fields_and_bad_values_are_rejected() {
        let bad = GRAPHICS_RON.replace("cascade_lambda: 0.8", "cascade_lambda: 0.8, extra: 1");
        assert!(GraphicsTable::parse(&bad).is_err());
        let bad = GRAPHICS_RON.replace("cascades: 4", "cascades: 9");
        assert!(GraphicsTable::parse(&bad).is_err());
    }

    #[test]
    fn sun_direction_follows_azimuth_and_elevation() {
        let mut p = LightingTable::builtin().get("noon").unwrap().clone();
        p.sun_elevation = 90.0;
        assert!((p.sun_dir().y - 1.0).abs() < 1e-5);
        p.sun_elevation = 0.0;
        p.sun_azimuth = 90.0;
        assert!((p.sun_dir().x - 1.0).abs() < 1e-5);
        p.sun_azimuth = 0.0;
        assert!((p.sun_dir().z + 1.0).abs() < 1e-5);
    }
}
