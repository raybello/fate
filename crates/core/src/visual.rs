//! Render tuning data shared by the renderer and the tools (FATE-30):
//! graphics presets from `data/graphics.ron` and time-of-day lighting from
//! `data/lighting.ron`.
//!
//! The schemas live here, not in `fate-render`, because `fate-tools`
//! (headless, never linked to the renderer) renders their docs tables. Both
//! files are compiled in, so native and wasm read the same numbers.

use serde::Deserialize;

/// A graphics preset name.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, Deserialize, PartialOrd, Ord,
)]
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
    /// Multiplier on the model LOD switch distances of
    /// `data/model_lods.ron` (FATE-127).
    pub lod_distance_scale: f32,
    /// Multiplier on ported VFX instanced particle counts (0.1 to 1.0).
    pub vfx_density: f32,
    /// How far trees and rocks of the open world are drawn, m (FATE-128).
    /// Never less than the foliage collider reach, so nothing solid is
    /// invisible.
    #[serde(default = "default_foliage_distance")]
    pub foliage_distance_m: f32,
    /// How far bushes are drawn, m.
    #[serde(default = "default_bush_distance")]
    pub bush_distance_m: f32,
    /// Share of bushes drawn, 0 to 1 (they have no colliders).
    #[serde(default = "default_bush_density")]
    pub bush_density: f32,
    /// How far grass is drawn, m; 0 turns it off (FATE-128).
    #[serde(default)]
    pub grass_distance_m: f32,
    /// Share of grass tufts drawn, 0 to 1.
    #[serde(default)]
    pub grass_density: f32,
    /// How far the open world's roadside and landmark props are drawn, m
    /// (FATE-128: pylons, signs, rails, outposts; and the power cables).
    /// Never less than `foliage_distance_m`.
    #[serde(default = "default_prop_distance")]
    pub prop_distance_m: f32,
    /// How much ambient life the client shows, 0 to 1 (FATE-128: dust,
    /// leaves, birds and night glow, `data/ambient.ron`); 0 turns it off.
    #[serde(default = "default_ambient_density")]
    pub ambient_density: f32,
    /// From how far a placed structure draws as its far version, m
    /// (FATE-128; `far` in `data/model_lods.ron`).
    #[serde(default = "default_structure_far")]
    pub structure_far_m: f32,
    /// How far placed structures with a far version are drawn, m: no
    /// further than the far ground reaches (`data/residency.ron`).
    #[serde(default = "default_structure_draw")]
    pub structure_draw_m: f32,
    /// From how far a tree with a baked impostor draws as its card, m
    /// (FATE-128 noon perf); 0 keeps every tree a model.
    #[serde(default = "default_impostor")]
    pub impostor_m: f32,
}

fn default_impostor() -> f32 {
    150.0
}

fn default_prop_distance() -> f32 {
    420.0
}

fn default_ambient_density() -> f32 {
    0.7
}

fn default_structure_far() -> f32 {
    320.0
}

fn default_structure_draw() -> f32 {
    1000.0
}

fn default_foliage_distance() -> f32 {
    260.0
}

fn default_bush_distance() -> f32 {
    90.0
}

fn default_bush_density() -> f32 {
    0.7
}

/// Most decals any preset may ask for (the shader's uniform array size).
pub const MAX_DECALS: u32 = 64;

/// Most shadow cascades.
pub const MAX_CASCADES: u32 = 4;

fn two() -> u32 {
    2
}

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
    /// The farthest cascade is drawn again only every this many frames, or
    /// sooner when the view or the sun has moved (FATE-128 noon perf).
    pub shadow_far_every: u32,
    /// How many frames, of those `shadow_far_every`, the next far map is
    /// drawn over (FATE-128 Brawl shadows), a share of its casters each;
    /// 1 draws it whole.
    #[serde(default = "two")]
    pub shadow_far_parts: u32,
    /// Share of the shadow map's side the farthest cascade draws into, for
    /// two or more cascades (its texels grow by its inverse).
    pub shadow_far_scale: f32,
    /// Casters smaller than this, m (bounding radius), cast into the first
    /// cascade only: grass, small bushes and rocks.
    pub shadow_small_m: f32,
    /// A shadow caster draws the coarsest LOD level whose measured
    /// deviation is at most this many of its cascade's texels (FATE-128
    /// Brawl shadows); 0 draws the view's level.
    #[serde(default)]
    pub shadow_lod_texels: f32,
    /// Terrain chunks farther than this, m (to their bounding sphere), draw
    /// their coarser level (FATE-128 noon perf); 0 never does.
    #[serde(default)]
    pub terrain_coarse_m: f32,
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
    /// Panel dents (FATE-31 DentMap): how far from a dent's centre the
    /// vertex shader still pushes the surface in, m.
    pub dent_radius_m: f32,
    /// Most a surface is pushed in where dents overlap, m.
    pub dent_max_m: f32,
    /// How much a dent at `dent_max_m` darkens the surface (0..1): the floor
    /// of a dent sees less sky.
    pub dent_occlusion: f32,
    /// Longest triangle edge in a part's dent mesh, m: vehicle panels are
    /// split down to this so the shader has vertices to push.
    pub dent_edge_m: f32,
    /// Most triangles a part's dent mesh may grow to.
    pub dent_mesh_max_tris: usize,
    /// Linear RGB of a vehicle part whose glb is still streaming in
    /// (FATE-119): its render shapes draw in it, and the textured parts
    /// fade from it once the glb arrives.
    pub loading_primer: [f32; 3],
    /// How long that fade takes, s.
    pub model_fade_s: f32,
    /// Main-thread time per frame the VFX prewarm may take, ms (FATE-37):
    /// after the first frame, the scene's effects are built ahead of their
    /// first use within this budget.
    pub vfx_prewarm_ms: f32,
    /// Draw the coarser terrain chunks past LOD 0 in the game's scenes
    /// (FATE-128).
    pub far_terrain: bool,
    /// Share of a structure's switch distance over which it dithers from
    /// one version to the next, and out at its draw distance (FATE-128).
    #[serde(default = "default_structure_fade")]
    pub structure_fade: f32,
}

fn default_structure_fade() -> f32 {
    0.1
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
            if p.shadow_distance <= 0.0 || p.part_lod_distance <= 0.0 || p.lod_distance_scale <= 0.0
            {
                return Err(format!("{:?}: distances must be positive", p.id));
            }
            if p.impostor_m < 0.0 {
                return Err(format!("{:?}: impostor_m must be 0 or more", p.id));
            }
            if p.structure_far_m <= 0.0 || p.structure_draw_m <= p.structure_far_m {
                return Err(format!(
                    "{:?}: structure_draw_m must be past structure_far_m",
                    p.id
                ));
            }
            if !(0.1..=1.0).contains(&p.vfx_density) {
                return Err(format!("{:?}: vfx_density must be in 0.1..=1.0", p.id));
            }
        }
        if t.shadow_far_every == 0
            || !(1..=t.shadow_far_every).contains(&t.shadow_far_parts)
            || !(0.25..=1.0).contains(&t.shadow_far_scale)
            || t.shadow_small_m < 0.0
            || t.shadow_lod_texels < 0.0
            || t.terrain_coarse_m < 0.0
        {
            return Err(
                "shadow_far_every must be 1 or more, shadow_far_parts in 1..=shadow_far_every, shadow_far_scale in 0.25..=1, shadow_small_m and shadow_lod_texels 0 or more"
                    .into(),
            );
        }
        if !(0.0..0.5).contains(&t.structure_fade) {
            return Err("structure_fade must be in 0..0.5".into());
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

/// Where a ported effect comes from in the 00GameDevs VFX Library (FATE-105).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VfxSource {
    /// Library effect id.
    pub id: String,
    /// Library display name.
    pub name: String,
    /// The library's live preview page.
    pub preview: String,
    /// The library's own colour, sRGB hex.
    pub color: String,
    /// Library runtime: kind and variant (`legacy.js`), or 0 for effects with
    /// their own runtime.
    pub kind: u32,
    /// Library runtime variant.
    pub variant: u32,
    /// Particle cap the library preset asks for.
    pub max_particles: u32,
}

/// One `data/vfx/<id>.ron`: a ported effect's final, recoloured preset.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VfxPreset {
    /// File format version.
    pub version: u32,
    /// Fate id (the file name).
    pub id: String,
    /// Where it comes from.
    pub source: VfxSource,
    /// Fate colour, sRGB hex (the alien-tech recolour).
    pub color: String,
    /// Size multiplier, 0.25 to 2.
    pub size: f32,
    /// Animation speed multiplier, 0.25 to 2.
    pub speed: f32,
    /// Decoration strength, 0.25 to 2.
    pub detail: f32,
    /// Particle density, 0.125 to 1.
    pub density: f32,
    /// Strands or bolts, for effects that have them.
    pub quantity: Option<u32>,
    /// Seconds to reach the loop (or burst peak).
    pub start: f32,
    /// Seconds to fade out after `stop` (or at the end of a burst).
    pub end: f32,
    /// A burst's total length in seconds; `None` loops until stopped.
    pub duration: Option<f32>,
    /// Metres per library unit.
    pub scale: f32,
    /// Library-space point placed at the spawn position (most effects stand
    /// on y = −1.4).
    pub anchor: (f32, f32, f32),
    /// Fate features that use it, as `FATE-N description`.
    pub features: Vec<String>,
    /// GPU budget per instance at 1080p, ms.
    pub gpu_budget_ms: f32,
    /// Library draws left out, by name or as `#<index>` for unnamed ones
    /// (FATE-49: the plasma dart's lightning envelope, which reads as a spell
    /// rather than a round; the muzzle flash's ground ring).
    #[serde(default)]
    pub hide_draws: Vec<String>,
}

impl VfxPreset {
    /// Parses and validates a preset.
    pub fn parse(src: &str) -> Result<Self, String> {
        let p: VfxPreset = ron::from_str(src).map_err(|e| e.to_string())?;
        if p.version != 1 {
            return Err(format!("unsupported version {}", p.version));
        }
        let hex = |s: &str| {
            s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
        };
        if !hex(&p.color) || !hex(&p.source.color) {
            return Err(format!("{}: colours must be #rrggbb", p.id));
        }
        if !(0.25..=2.0).contains(&p.size)
            || !(0.25..=2.0).contains(&p.speed)
            || !(0.25..=2.0).contains(&p.detail)
        {
            return Err(format!(
                "{}: size, speed and detail must be 0.25 to 2",
                p.id
            ));
        }
        if !(0.125..=1.0).contains(&p.density) {
            return Err(format!("{}: density must be 0.125 to 1", p.id));
        }
        if p.start <= 0.0
            || p.end <= 0.0
            || p.scale <= 0.0
            || p.duration.is_some_and(|d| d <= p.end)
        {
            return Err(format!(
                "{}: start, end and scale must be positive and a burst outlast its end",
                p.id
            ));
        }
        if p.features.is_empty() {
            return Err(format!("{}: list the features that use it", p.id));
        }
        Ok(p)
    }

    /// The Fate colour as linear RGB.
    pub fn color_linear(&self) -> [f32; 3] {
        hex_to_linear(&self.color)
    }
}

/// `#rrggbb` (sRGB) to linear RGB; black when malformed.
pub fn hex_to_linear(s: &str) -> [f32; 3] {
    let c = |i: usize| {
        let v = s
            .get(i..i + 2)
            .and_then(|h| u8::from_str_radix(h, 16).ok())
            .unwrap_or(0);
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    [c(1), c(3), c(5)]
}

/// What each [`crate::vfx::VfxKind`] shows: `data/vfx_events.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VfxEventTable {
    /// File format version.
    pub version: u32,
    /// (kind name, effect ids to start, size at intensity 0 and 1).
    pub events: Vec<VfxEventMap>,
    /// Effects the client starts itself rather than from an event (a
    /// weapon's tracer), prewarmed with the events' (FATE-131: the first
    /// shot compiled the tracer's pipelines, 53 ms).
    #[serde(default)]
    pub prewarm: Vec<String>,
}

/// Extra effects for strong events (see [`VfxEventMap::heavy`]).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeavyEffects {
    /// Intensity, 0 to 1, from which they start.
    pub at: f32,
    /// Effects to start, by Fate id.
    pub effects: Vec<String>,
}

/// One row of [`VfxEventTable`].
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VfxEventMap {
    /// `VfxKind` variant name, such as `Sparks`.
    pub kind: String,
    /// Effects to start, by Fate id.
    pub effects: Vec<String>,
    /// Size multiplier at intensity 0 and at intensity 1.
    pub size: (f32, f32),
    /// More effects when the intensity reaches a threshold (FATE-49: a heavy
    /// round's hit adds impact-frame).
    #[serde(default)]
    pub heavy: Option<HeavyEffects>,
}

/// `data/vfx_events.ron`, compiled in.
pub const VFX_EVENTS_RON: &str = include_str!("../../../data/vfx_events.ron");

impl VfxEventTable {
    /// Parses a table.
    pub fn parse(src: &str) -> Result<Self, String> {
        let t: VfxEventTable = ron::from_str(src).map_err(|e| e.to_string())?;
        if t.version != 1 {
            return Err(format!("unsupported version {}", t.version));
        }
        Ok(t)
    }
}

#[cfg(test)]
mod vfx_data_tests {
    use super::*;

    #[test]
    fn every_vfx_preset_and_the_event_table_parse() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/vfx");
        let mut n = 0;
        for e in std::fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            let p = VfxPreset::parse(&std::fs::read_to_string(&path).unwrap())
                .unwrap_or_else(|err| panic!("{}: {err}", path.display()));
            assert_eq!(
                format!("{}.ron", p.id),
                path.file_name().unwrap().to_string_lossy()
            );
            n += 1;
        }
        assert_eq!(n, 17);
        let t = VfxEventTable::parse(VFX_EVENTS_RON).unwrap();
        assert!(t.events.iter().any(|e| e.kind == "Sparks"));
        let c = hex_to_linear("#ffffff");
        assert!((c[0] - 1.0).abs() < 1e-6);
    }
}
