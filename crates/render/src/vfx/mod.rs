//! The VFX runtime (FATE-105): effects ported from the 00GameDevs VFX Library
//! (MIT, <https://github.com/00vchannel/00GameDevs-VFX-Library>).
//!
//! The library draws every effect with Three.js `ShaderMaterial`s whose GLSL
//! computes each particle or ribbon from a per-instance random seed and the
//! effect time. `tools/vfx-port` dumps each draw (shaders, geometry, blend
//! state and starting uniforms) and translates the GLSL to WGSL with naga, so
//! the shaders here are the library's own maths. This module ports the rest:
//!
//! - [`Vfx`]: the library lifecycle (`update`, `finished`, `hit`, `stop`,
//!   `reset`, `set_endpoints`, `set_direction`);
//! - [`LegacyEffect`]: the shared `legacy.js` runtime: phases, life
//!   uniforms, options and per-effect visibility windows;
//! - [`VfxManager`]: instance pools per effect, spawning from
//!   [`fate_core::vfx::VfxEvent`]s, and the per-frame draw list.
//!
//! Every particle is computed by the vertex shader from its seed, so the
//! same path runs on WebGPU, native and WebGL2, with no per-particle CPU work.

/// `src/vfx/<path>` (a ported shader) as built by `build.rs`: without line
/// indentation on wasm32, comments and notices kept.
macro_rules! vfx_wgsl {
    ($path:literal) => {
        include_str!(concat!(env!("OUT_DIR"), "/vfx/", $path))
    };
}

pub mod crimson;
pub mod impact;
pub mod meteor;
pub mod ported;

use std::collections::BTreeMap;

use fate_core::vfx::{VfxEvent, VfxKind};
use fate_core::visual::{VfxEventTable, VfxPreset};
use fate_core::{Mat3, Mat4, Quat, Vec3};
use serde::Deserialize;

use crate::Camera;

/// One ported effect as compiled in: its draw list and shaders. Its
/// geometry, `assets/vfx/<id>.vfxgeo`, is streamed (see [`geometry`]).
pub struct PortedSource {
    /// Library id.
    pub id: &'static str,
    /// `draws.json` from `tools/vfx-port`.
    pub draws: &'static str,
    /// (vertex, fragment) WGSL per draw.
    pub shaders: &'static [(&'static str, &'static str)],
}

impl PortedSource {
    /// The repo path of its geometry, `assets/vfx/<id>.vfxgeo`.
    pub fn geometry_path(&self) -> String {
        format!("assets/vfx/{}.vfxgeo", self.id)
    }
}

/// A ported effect by library id.
pub fn ported(id: &str) -> Option<&'static PortedSource> {
    ported::PORTED.iter().find(|p| p.id == id)
}

/// Geometry by library id: handed over by the client, or read from disk
/// (`None`: not on disk, so not read again; a later hand-over replaces it).
type GeometryStore = BTreeMap<&'static str, Option<std::sync::Arc<Vec<u8>>>>;
static GEOMETRY: std::sync::Mutex<GeometryStore> = std::sync::Mutex::new(BTreeMap::new());

/// Hands over the `.vfxgeo` bytes of ported effect `id`
/// ([`PortedSource::geometry_path`]). The web client fetches them like the
/// vehicle models (FATE-119, FATE-132); until they arrive the effect neither loads nor
/// spawns. Unknown ids are ignored.
pub fn provide_geometry(id: &str, bytes: Vec<u8>) {
    if let Some(src) = ported(id) {
        let mut g = GEOMETRY
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let slot = g.entry(src.id).or_insert(None);
        if slot.is_none() {
            *slot = Some(std::sync::Arc::new(bytes));
        }
    }
}

/// Ported effects whose geometry has not been provided yet, by library id.
/// On native, the ones found on disk are read in first.
pub fn geometry_missing() -> Vec<&'static str> {
    ported::PORTED
        .iter()
        .filter(|s| geometry(s.id).is_none())
        .map(|s| s.id)
        .collect()
}

/// The `.vfxgeo` bytes of ported effect `id`: the provided ones or, on
/// native, `assets/vfx/<id>.vfxgeo` read from disk (under `$FATE_ASSETS`,
/// the executable's folder, the macOS bundle's `Contents/Resources`, the
/// current folder or the source checkout, as the client's streamed assets).
pub fn geometry(id: &str) -> Option<std::sync::Arc<Vec<u8>>> {
    let src = ported(id)?;
    let mut g = GEOMETRY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(b) = g.get(src.id) {
        return b.clone();
    }
    let b = read_geometry(&src.geometry_path()).map(std::sync::Arc::new);
    if cfg!(not(target_arch = "wasm32")) {
        g.insert(src.id, b.clone());
    }
    b
}

#[cfg(not(target_arch = "wasm32"))]
fn read_geometry(path: &str) -> Option<Vec<u8>> {
    use std::path::PathBuf;
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(d) = std::env::var_os("FATE_ASSETS") {
        roots.push(d.into());
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(PathBuf::from))
    {
        roots.push(dir.join("../Resources"));
        roots.push(dir);
    }
    if let Ok(d) = std::env::current_dir() {
        roots.push(d);
    }
    roots.push(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")));
    roots.iter().find_map(|r| std::fs::read(r.join(path)).ok())
}

#[cfg(target_arch = "wasm32")]
fn read_geometry(_path: &str) -> Option<Vec<u8>> {
    None
}

/// A uniform's slot in a draw's block.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct UniformSlot {
    /// GLSL name.
    pub name: String,
    /// Byte offset (std140).
    pub offset: u32,
    /// Byte size.
    pub size: u32,
    /// GLSL type.
    #[serde(rename = "type")]
    pub ty: Option<String>,
}

/// A vertex input.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct VertexInput {
    /// Attribute name.
    pub name: String,
    /// Shader location.
    pub location: u32,
    /// Floats per element.
    pub components: u32,
}

/// One draw of a ported effect.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DrawDesc {
    /// Library object name (may be empty).
    pub name: String,
    /// Three.js render order within the effect.
    pub render_order: i32,
    /// Instances drawn at the library's default density.
    pub instance_count: Option<u32>,
    /// The object's matrix inside the effect group (column-major).
    pub matrix: Vec<f32>,
    /// Three.js blending: 0 none, 1 normal, 2 additive, 5 custom.
    pub blending: u32,
    /// Custom source factor (Three.js constant).
    pub blend_src: Option<u32>,
    /// Custom destination factor.
    pub blend_dst: Option<u32>,
    /// 0 front, 1 back, 2 double-sided.
    pub side: u32,
    /// Writes depth.
    pub depth_write: bool,
    /// Tests depth.
    pub depth_test: bool,
    /// Uniform block size in bytes.
    pub uniform_block_size: u32,
    /// Uniform slots.
    pub uniforms: Vec<UniformSlot>,
    /// Vertex inputs.
    pub inputs: Vec<VertexInput>,
    /// Starting uniform values, as dumped.
    pub defaults: BTreeMap<String, serde_json::Value>,
    /// Texture uniforms (bound in group 1), in binding order.
    #[serde(default)]
    pub textures: Vec<String>,
}

#[derive(Deserialize)]
struct DrawsFile {
    draws: Vec<DrawDesc>,
}

/// One attribute stream.
#[derive(Clone, Debug, PartialEq)]
pub struct Attribute {
    /// Name.
    pub name: String,
    /// Floats per element.
    pub components: u32,
    /// Per instance rather than per vertex.
    pub instanced: bool,
    /// Data.
    pub data: Vec<f32>,
}

/// One draw's geometry.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DrawGeometry {
    /// Vertices.
    pub vertex_count: u32,
    /// Instances the seed buffers hold (0 when not instanced).
    pub max_instances: u32,
    /// Attributes in the order of the draw's inputs.
    pub attributes: Vec<Attribute>,
    /// Triangle indices; empty for non-indexed draws.
    pub indices: Vec<u32>,
}

/// Parses a `.vfxgeo` file.
pub fn parse_geometry(b: &[u8]) -> Result<Vec<DrawGeometry>, String> {
    let mut at = 0usize;
    let mut take = |n: usize| -> Result<&[u8], String> {
        let s = b.get(at..at + n).ok_or("truncated geometry")?;
        at += n;
        Ok(s)
    };
    if take(4)? != b"FVFX" {
        return Err("not a vfxgeo file".into());
    }
    let u32_ = |s: &[u8]| u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
    let version = u32_(take(4)?);
    if version != 1 {
        return Err(format!("vfxgeo version {version}"));
    }
    let draws = u32_(take(4)?);
    let mut out = Vec::new();
    for _ in 0..draws {
        let vertex_count = u32_(take(4)?);
        let max_instances = u32_(take(4)?);
        let n_index = u32_(take(4)?) as usize;
        let n_attr = u32_(take(4)?);
        let mut attributes = Vec::new();
        for _ in 0..n_attr {
            let len = take(1)?[0] as usize;
            let name = String::from_utf8_lossy(take(len)?).into_owned();
            let components = u32::from(take(1)?[0]);
            let instanced = take(1)?[0] != 0;
            let n = u32_(take(4)?) as usize;
            let data = take(n * 4)?
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect();
            attributes.push(Attribute {
                name,
                components,
                instanced,
                data,
            });
        }
        let indices = take(n_index * 4)?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes(*c))
            .collect();
        out.push(DrawGeometry {
            vertex_count,
            max_instances,
            attributes,
            indices,
        });
    }
    Ok(out)
}

/// A ported effect, parsed.
#[derive(Clone, Debug, PartialEq)]
pub struct PortedEffect {
    /// Library id.
    pub id: String,
    /// Draws.
    pub draws: Vec<DrawDesc>,
    /// Geometry per draw.
    pub geometry: Vec<DrawGeometry>,
}

impl PortedEffect {
    /// Parses a compiled-in source with its streamed geometry; fails while
    /// the geometry has not arrived ([`geometry`]).
    pub fn load(src: &PortedSource) -> Result<Self, String> {
        let bytes = geometry(src.id).ok_or_else(|| format!("{}: geometry not loaded", src.id))?;
        let f: DrawsFile = serde_json::from_str(src.draws).map_err(|e| e.to_string())?;
        let geometry = parse_geometry(&bytes)?;
        if geometry.len() != f.draws.len() || src.shaders.len() != f.draws.len() {
            return Err(format!(
                "{}: draw, shader and geometry counts differ",
                src.id
            ));
        }
        Ok(Self {
            id: src.id.to_string(),
            draws: f.draws,
            geometry,
        })
    }
}

/// The library lifecycle phase.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Growing in.
    Starting,
    /// Looping (or at the burst's peak).
    Active,
    /// Fading out after `stop`, `hit` or the burst's end.
    Ending,
    /// Done; nothing draws.
    Finished,
}

/// The library's effect API.
pub trait Vfx {
    /// Advances by `dt` seconds of real time (scaled by the effect speed).
    fn update(&mut self, dt: f32);
    /// Whether it has finished.
    fn finished(&self) -> bool;
    /// A projectile-style effect hit something at `point` with `normal`
    /// (world space); others ignore it, as the library does.
    fn hit(&mut self, point: Vec3, normal: Vec3);
    /// Starts the fade-out of a looping effect.
    fn stop(&mut self);
    /// Replays from the start without reallocating.
    fn reset(&mut self);
    /// Stretches a beam from `a` to `b` (parent space).
    fn set_endpoints(&mut self, a: Vec3, b: Vec3);
    /// Points the effect along `dir`.
    fn set_direction(&mut self, dir: Vec3);
}

/// Uniform values that change per frame, for one effect instance.
#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub struct LifeUniforms {
    /// `uTime`.
    pub time: f32,
    /// `uLifeStage`: 0 starting, 1 active, 2 ending.
    pub stage: f32,
    /// `uLifeStart` (alias `uOpening`).
    pub start: f32,
    /// `uLifeEnd` (alias `uRetire`).
    pub end: f32,
    /// `uLifeOrigin`.
    pub origin: f32,
    /// `uStopTime` (alias `uStoppedAt`).
    pub stop_time: f32,
    /// `uImpact`.
    pub impact: f32,
    /// `uImpactAge`.
    pub impact_age: f32,
    /// `uImpactProgress`.
    pub impact_progress: f32,
    /// `uEmitterTime`.
    pub emitter_time: f32,
}

/// Options a preset sets (`setOptions` in the library).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct VfxOptions {
    /// Linear RGB.
    pub color: [f32; 3],
    /// 0.25 to 2.
    pub size: f32,
    /// 0.25 to 2.
    pub speed: f32,
    /// 0.25 to 2.
    pub detail: f32,
    /// 0.125 to 1.
    pub density: f32,
    /// Strands or bolts.
    pub quantity: f32,
}

impl VfxOptions {
    /// The preset's options.
    pub fn from_preset(p: &VfxPreset) -> Self {
        Self {
            color: p.color_linear(),
            size: p.size.clamp(0.25, 2.0),
            speed: p.speed.clamp(0.25, 2.0),
            detail: p.detail.clamp(0.25, 2.0),
            density: p.density.clamp(0.125, 1.0),
            quantity: p.quantity.unwrap_or(1) as f32,
        }
    }
}

/// An effect on the shared `legacy.js` runtime: the library's phase machine
/// and life uniforms (`syncLifecycle`, `stop`, `update`, `reset`).
#[derive(Clone, Debug, PartialEq)]
pub struct LegacyEffect {
    /// Fate id.
    pub id: String,
    start: f32,
    end: f32,
    duration: Option<f32>,
    time: f32,
    end_time: f32,
    stop_time: f32,
    end_start: f32,
    impact: bool,
    phase: Phase,
    /// Options.
    pub options: VfxOptions,
    /// Group transform in the world (position, rotation, scale), before the
    /// preset's scale and anchor.
    pub transform: Mat4,
    /// Beam stretch (`uStretch`), 1 unless endpoints are set.
    pub stretch: f32,
    life: LifeUniforms,
    /// A library projectile (kind 0, FATE-49): it travels until it is
    /// stopped or hits.
    projectile: bool,
    /// Travel velocity, m/s (projectiles; zero until `set_direction`).
    travel: Vec3,
}

/// The library's `setDirection` default speed, units/s.
pub const PROJECTILE_SPEED: f32 = 4.0;

impl LegacyEffect {
    /// A new instance of `preset`, at the origin.
    pub fn new(preset: &VfxPreset) -> Self {
        let mut e = Self {
            id: preset.id.clone(),
            start: preset.start.max(0.001),
            end: preset.end.max(0.001),
            duration: preset.duration,
            time: 0.0,
            end_time: 0.0,
            stop_time: -1.0,
            end_start: 1.0,
            impact: false,
            phase: Phase::Starting,
            options: VfxOptions::from_preset(preset),
            transform: Mat4::IDENTITY,
            stretch: 1.0,
            life: LifeUniforms::default(),
            projectile: preset.source.kind == 0,
            travel: Vec3::ZERO,
        };
        e.sync();
        e
    }

    /// Whether it has hit (projectiles).
    pub fn has_hit(&self) -> bool {
        self.impact
    }

    /// Points a projectile along `dir` and sets it travelling at `speed`
    /// (the library's `setDirection(vector, speed)`). Other effects only
    /// turn.
    pub fn set_travel(&mut self, dir: Vec3, speed: f32) {
        self.set_direction(dir);
        if self.projectile && !matches!(self.phase, Phase::Ending | Phase::Finished) {
            self.travel = dir.normalize_or(Vec3::X) * speed.max(0.0);
        }
    }

    /// The current phase.
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Effect time in seconds (speed-scaled).
    pub fn time(&self) -> f32 {
        self.time
    }

    /// This frame's life uniforms.
    pub fn life(&self) -> LifeUniforms {
        self.life
    }

    fn sync(&mut self) {
        let eps = 1e-6;
        self.phase = if let Some(d) = self.duration {
            if self.time + eps >= d {
                Phase::Finished
            } else if self.time + eps >= d - self.end {
                Phase::Ending
            } else if self.time + eps >= self.start {
                Phase::Active
            } else {
                Phase::Starting
            }
        } else if self.stop_time >= 0.0 {
            if self.end_time + eps >= self.end {
                Phase::Finished
            } else {
                Phase::Ending
            }
        } else if self.time + eps >= self.start {
            Phase::Active
        } else {
            Phase::Starting
        };
        let start = if self.stop_time >= 0.0 {
            self.end_start
        } else {
            (self.time / self.start).min(1.0)
        };
        let end = match self.duration {
            Some(d) => ((self.time - (d - self.end)) / self.end).clamp(0.0, 1.0),
            None if self.stop_time >= 0.0 => (self.end_time / self.end).min(1.0),
            None => 0.0,
        };
        self.life = LifeUniforms {
            time: self.time,
            stage: match self.phase {
                Phase::Active => 1.0,
                Phase::Starting => 0.0,
                _ => 2.0,
            },
            start,
            end,
            origin: self.end_start,
            stop_time: self.stop_time,
            impact: f32::from(u8::from(self.impact)),
            impact_age: self.end_time,
            impact_progress: (self.end_time / self.end).min(1.0),
            emitter_time: if self.stop_time >= 0.0 {
                self.stop_time
            } else {
                self.time
            },
        };
    }

    /// The world transform of the effect group: placement, then the preset
    /// scale, with the anchor at the placement point.
    pub fn group_matrix(&self, preset_scale: f32, anchor: Vec3) -> Mat4 {
        self.transform
            * Mat4::from_scale(Vec3::splat(preset_scale))
            * Mat4::from_translation(-anchor)
            * Mat4::from_scale(Vec3::new(self.stretch, 1.0, 1.0))
    }
}

impl Vfx for LegacyEffect {
    fn update(&mut self, dt: f32) {
        if !dt.is_finite() || dt < 0.0 || self.phase == Phase::Finished {
            return;
        }
        let visual = dt * self.options.speed;
        self.time += visual;
        if self.stop_time >= 0.0 {
            self.end_time += visual;
        }
        // A projectile flies on until it stops (the library moves its group
        // by the real, not the speed-scaled, step).
        if self.projectile && self.stop_time < 0.0 && self.travel != Vec3::ZERO {
            self.transform = Mat4::from_translation(self.travel * dt) * self.transform;
        }
        self.sync();
    }

    fn finished(&self) -> bool {
        self.phase == Phase::Finished
    }

    fn hit(&mut self, point: Vec3, _normal: Vec3) {
        // Like the library: only projectiles (kind 0) hit. The impact draws
        // show at the contact, and the flight ends.
        if !self.projectile || matches!(self.phase, Phase::Ending | Phase::Finished) {
            return;
        }
        let (s, r, _) = self.transform.to_scale_rotation_translation();
        self.transform = Mat4::from_scale_rotation_translation(s, r, point);
        self.impact = true;
        self.travel = Vec3::ZERO;
        self.stop();
    }

    fn stop(&mut self) {
        if matches!(self.phase, Phase::Ending | Phase::Finished) || self.duration.is_some() {
            return;
        }
        self.end_start = (self.time / self.start).min(1.0);
        self.stop_time = self.time;
        self.end_time = 0.0;
        self.sync();
    }

    fn reset(&mut self) {
        self.time = 0.0;
        self.end_time = 0.0;
        self.stop_time = -1.0;
        self.impact = false;
        self.end_start = 1.0;
        self.phase = Phase::Starting;
        self.sync();
    }

    fn set_endpoints(&mut self, a: Vec3, b: Vec3) {
        // The library maps its 4.8-unit beam along +X onto a..b.
        let d = b - a;
        let len = d.length();
        let rot = if len > 0.0 {
            Quat::from_rotation_arc(Vec3::X, d / len)
        } else {
            Quat::IDENTITY
        };
        self.transform = Mat4::from_rotation_translation(rot, (a + b) * 0.5);
        self.stretch = (len / 4.8).max(0.001);
    }

    fn set_direction(&mut self, dir: Vec3) {
        let d = dir.normalize_or(Vec3::X);
        let (s, _, t) = self.transform.to_scale_rotation_translation();
        self.transform =
            Mat4::from_scale_rotation_translation(s, Quat::from_rotation_arc(Vec3::X, d), t);
    }
}

/// Whether draw `name` of effect `id` shows at effect time `t`, and how many
/// indices it draws (`None` = all). Ports the per-effect `animated`
/// callbacks of the library (only `fire-explosion` has them in this set).
pub fn draw_window(id: &str, name: &str, t: f32) -> (bool, Option<u32>) {
    if id != "fire-explosion" {
        return (true, None);
    }
    let on = |a: f32, b: f32| t > a && t < b;
    match name {
        "fire-explosion-billowing-volume" => (on(0.0, 1.95), None),
        "fire-explosion-local-glow" => (on(0.0, 0.68), None),
        "fire-explosion-pressure-and-scorch" => {
            let rings = if t < 0.56 {
                4
            } else if t < 1.05 {
                2
            } else {
                0
            };
            (on(0.0, 2.8), Some(6 + rings * 128 * 4 * 6))
        }
        "fire-explosion-ballistic-trails" => (on(0.0, 1.7), None),
        "fire-explosion-embers" => (on(0.0, 2.1), None),
        _ => (true, None),
    }
}

/// Instances to draw at `density`: the library's default count, scaled from
/// its default density of 0.5 and capped by the seed buffer.
pub fn instances_at(default: Option<u32>, max: u32, density: f32) -> Option<u32> {
    default.map(|n| {
        let scaled = (n as f32 * density / 0.5).round() as u32;
        scaled.clamp(1, max.max(1))
    })
}

/// Writes one draw's uniform block.
#[allow(clippy::too_many_arguments)]
pub fn write_uniforms(
    desc: &DrawDesc,
    out: &mut Vec<u8>,
    model: Mat4,
    view: Mat4,
    proj: Mat4,
    eye: Vec3,
    life: &LifeUniforms,
    opts: &VfxOptions,
    stretch: f32,
    group: Mat4,
) {
    out.clear();
    out.resize(desc.uniform_block_size as usize, 0);
    let put = |out: &mut Vec<u8>, off: u32, vals: &[f32]| {
        let o = off as usize;
        for (i, v) in vals.iter().enumerate() {
            if let Some(dst) = out.get_mut(o + i * 4..o + i * 4 + 4) {
                dst.copy_from_slice(&v.to_le_bytes());
            }
        }
    };
    let mat3 = |out: &mut Vec<u8>, off: u32, m: Mat3| {
        put(out, off, &m.x_axis.to_array());
        put(out, off + 16, &m.y_axis.to_array());
        put(out, off + 32, &m.z_axis.to_array());
    };
    let mv = view * model;
    for u in &desc.uniforms {
        let o = u.offset;
        match u.name.as_str() {
            "modelMatrix" => put(out, o, &model.to_cols_array()),
            "viewMatrix" => put(out, o, &view.to_cols_array()),
            "projectionMatrix" => put(out, o, &proj.to_cols_array()),
            "modelViewMatrix" => put(out, o, &mv.to_cols_array()),
            "normalMatrix" => mat3(out, o, Mat3::from_mat4(mv).inverse().transpose()),
            "cameraPosition" => put(out, o, &eye.to_array()),
            "uGroupToClip" => put(out, o, &(proj * view * group).to_cols_array()),
            "uClipToGroup" => put(out, o, &(proj * view * group).inverse().to_cols_array()),
            "uTime" => put(out, o, &[life.time]),
            "uLifeStage" => put(out, o, &[life.stage]),
            "uLifeStart" | "uOpening" => put(out, o, &[life.start]),
            "uLifeEnd" | "uRetire" => put(out, o, &[life.end]),
            "uLifeOrigin" => put(out, o, &[life.origin]),
            "uStopTime" | "uStoppedAt" => put(out, o, &[life.stop_time]),
            "uImpact" => put(out, o, &[life.impact]),
            "uImpactAge" => put(out, o, &[life.impact_age]),
            "uImpactProgress" => put(out, o, &[life.impact_progress]),
            "uEmitterTime" => put(out, o, &[life.emitter_time]),
            "uColor" => put(out, o, &opts.color),
            "uSize" => put(out, o, &[opts.size]),
            "uDetail" => put(out, o, &[opts.detail]),
            "uDensity" => put(out, o, &[opts.density]),
            "uQuantity" => put(out, o, &[opts.quantity]),
            "uStretch" => put(out, o, &[stretch]),
            name => {
                // Constants: the library's starting value.
                if let Some(v) = desc.defaults.get(name) {
                    let vals: Vec<f32> = match v {
                        serde_json::Value::Number(n) => vec![n.as_f64().unwrap_or(0.0) as f32],
                        serde_json::Value::Bool(b) => vec![f32::from(u8::from(*b))],
                        serde_json::Value::Object(m) => m
                            .values()
                            .next()
                            .and_then(|x| x.as_array())
                            .map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect())
                            .unwrap_or_default(),
                        _ => Vec::new(),
                    };
                    if u.ty.as_deref() == Some("mat3") && vals.len() == 9 {
                        mat3(out, o, Mat3::from_cols_slice(&vals));
                    } else {
                        put(out, o, &vals);
                    }
                }
            }
        }
    }
}

/// Every compiled-in preset, `data/vfx/*.ron`.
pub fn presets() -> &'static [VfxPreset] {
    static P: std::sync::OnceLock<Vec<VfxPreset>> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        PRESET_FILES
            .iter()
            .map(|(name, src)| {
                VfxPreset::parse(src).unwrap_or_else(|e| panic!("data/vfx/{name}: {e}"))
            })
            .collect()
    })
}

/// A preset by Fate id.
pub fn preset(id: &str) -> Option<&'static VfxPreset> {
    presets().iter().find(|p| p.id == id)
}

macro_rules! presets {
    ($($id:literal),* $(,)?) => {
        &[$(($id, include_str!(concat!("../../../../data/vfx/", $id, ".ron")))),*]
    };
}

/// The preset files, compiled in. A test checks this list against the folder.
pub const PRESET_FILES: &[(&str, &str)] = presets![
    "astral-convergence",
    "astral-gate",
    "crimson-slash-hit",
    "dust-devil",
    "energy-burst",
    "energy-vortex",
    "fire-explosion",
    "ground-fog",
    "impact-frame",
    "meteor-strike",
    "muzzle-flash",
    "plasma-bolt",
    "shockwave",
    "smoke-column",
    "smoke-puff",
    "soul-siphon",
    "steam-jet",
];

/// Effects that are post-process passes, not instanced draws: an event
/// that asks for one queues it for the client ([`VfxManager::take_post`]).
pub const POST_EFFECTS: &[&str] = &["impact-frame"];

/// Handle to a live effect instance.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct VfxHandle {
    slot: u32,
    generation: u32,
}

impl VfxHandle {
    /// A handle that names no instance.
    pub const NONE: Self = Self {
        slot: u32::MAX,
        generation: u32::MAX,
    };
}

/// One draw of one live instance, for the renderer.
#[derive(Clone, Debug, PartialEq)]
pub struct VfxDrawCmd {
    /// Index into [`VfxManager::effects`].
    pub effect: usize,
    /// Draw index within the effect.
    pub draw: usize,
    /// Its uniform block.
    pub uniforms: Vec<u8>,
    /// Instances (`None` = not instanced).
    pub instances: Option<u32>,
    /// Indices or vertices to draw (`None` = all).
    pub count: Option<u32>,
    /// Sort key: render order, then distance (far first).
    pub order: (i32, f32),
    /// Per-instance data rewritten this frame (attribute name, floats).
    pub dynamic: Vec<(String, Vec<f32>)>,
}

/// Overwrites uniform `name` in a written block, if the draw has it.
pub fn set_uniform(desc: &DrawDesc, block: &mut [u8], name: &str, vals: &[f32]) {
    if let Some(u) = desc.uniforms.iter().find(|u| u.name == name) {
        for (i, v) in vals.iter().enumerate() {
            let o = u.offset as usize + i * 4;
            if let Some(dst) = block.get_mut(o..o + 4) {
                dst.copy_from_slice(&v.to_le_bytes());
            }
        }
    }
}

/// The library default of a colour uniform, linear RGB.
fn default_color(desc: &DrawDesc, name: &str) -> Option<[f32; 3]> {
    let v = desc.defaults.get(name)?.get("color")?.as_array()?;
    Some([0, 1, 2].map(|i| v.get(i).and_then(|x| x.as_f64()).unwrap_or(0.0) as f32))
}

struct Live {
    effect: LegacyEffect,
    /// Which ported effect (index into `effects`).
    ported: usize,
    preset: &'static VfxPreset,
    attach: Option<fate_core::bevy_ecs::entity::Entity>,
    generation: u32,
    /// Base size from the event's intensity, multiplied into the options.
    size: f32,
}

/// Live effects and their pools.
///
/// Each effect id has at most [`VfxManager::POOL`] live instances; spawning
/// past that replaces the oldest. Finished instances free their slot and are
/// reset and reused by the next spawn, so steady effects allocate nothing.
pub struct VfxManager {
    /// Ported effects in use, parsed once.
    pub effects: Vec<PortedEffect>,
    slots: Vec<Option<Live>>,
    generation: u32,
    events: VfxEventTable,
    spawned: u64,
    recycled: u64,
    /// Post-process effects queued by events ([`Self::take_post`]).
    post: Vec<(String, Vec3)>,
}

impl Default for VfxManager {
    fn default() -> Self {
        Self::new()
    }
}

impl VfxManager {
    /// Live instances per effect id, at most.
    pub const POOL: usize = 8;

    /// An empty manager with the compiled-in event table.
    pub fn new() -> Self {
        Self {
            effects: Vec::new(),
            slots: Vec::new(),
            generation: 0,
            events: VfxEventTable::parse(fate_core::visual::VFX_EVENTS_RON)
                .expect("data/vfx_events.ron is valid"),
            spawned: 0,
            recycled: 0,
            post: Vec::new(),
        }
    }

    fn ported_index(&mut self, library_id: &str) -> Option<usize> {
        if let Some(i) = self.effects.iter().position(|e| e.id == library_id) {
            return Some(i);
        }
        let src = ported(library_id)?;
        let e = PortedEffect::load(src).ok()?;
        self.effects.push(e);
        Some(self.effects.len() - 1)
    }

    /// Loads (parses) every effect the event table can start, so the
    /// renderer can build them ahead of their first use
    /// ([`crate::Renderer::prewarm_vfx`], FATE-37). Effects not on the ported
    /// path are skipped.
    ///
    /// Parses at most one effect per call, so a large one arriving from the
    /// network costs one slice of a frame; returns whether every such effect
    /// is loaded (false while some geometry is still on its way).
    pub fn preload_events(&mut self) -> bool {
        let mut ids: Vec<&'static str> = self
            .events
            .events
            .iter()
            .flat_map(|r| {
                r.effects
                    .iter()
                    .chain(r.heavy.iter().flat_map(|h| h.effects.iter()))
            })
            .chain(self.events.prewarm.iter())
            .filter_map(|id| preset(id))
            .map(|p| p.source.id.as_str())
            .filter_map(|id| ported(id).map(|s| s.id))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let (mut parsed, mut done) = (false, true);
        for id in ids {
            if self.effects.iter().any(|e| e.id == id) {
                continue;
            }
            if !parsed && geometry(id).is_some() && self.ported_index(id).is_some() {
                parsed = true;
            } else {
                done = false;
            }
        }
        done
    }

    /// Starts preset `id` with its group at `transform`, size multiplied by
    /// `size`. Returns `None` for unknown ids or effects not on the ported
    /// path (meteor-strike, impact-frame).
    pub fn spawn(&mut self, id: &str, transform: Mat4, size: f32) -> Option<VfxHandle> {
        let preset = preset(id)?;
        let ported = self.ported_index(&preset.source.id)?;
        // Pool: replace the oldest live instance of this effect when full.
        let live: Vec<usize> = (0..self.slots.len())
            .filter(|&i| self.slots[i].as_ref().is_some_and(|l| l.preset.id == id))
            .collect();
        let slot = if live.len() >= Self::POOL {
            *live
                .iter()
                .min_by_key(|&&i| self.slots[i].as_ref().map_or(0, |l| l.generation))
                .expect("pool is full")
        } else if let Some(i) = self.slots.iter().position(Option::is_none) {
            i
        } else {
            self.slots.push(None);
            self.slots.len() - 1
        };
        self.generation = self.generation.wrapping_add(1);
        let mut effect = match self.slots[slot].take() {
            Some(old) if old.preset.id == id => {
                self.recycled += 1;
                let mut e = old.effect;
                e.reset();
                e
            }
            _ => LegacyEffect::new(preset),
        };
        effect.transform = transform;
        effect.stretch = 1.0;
        effect.options = VfxOptions::from_preset(preset);
        self.slots[slot] = Some(Live {
            effect,
            ported,
            preset,
            attach: None,
            generation: self.generation,
            size,
        });
        self.spawned += 1;
        Some(VfxHandle {
            slot: slot as u32,
            generation: self.generation,
        })
    }

    /// The live instance behind `h`.
    pub fn get_mut(&mut self, h: VfxHandle) -> Option<&mut LegacyEffect> {
        self.slots
            .get_mut(h.slot as usize)?
            .as_mut()
            .filter(|l| l.generation == h.generation)
            .map(|l| &mut l.effect)
    }

    /// Stops `h` (looping effects fade out).
    pub fn stop(&mut self, h: VfxHandle) {
        if let Some(e) = self.get_mut(h) {
            e.stop();
        }
    }

    /// Spawns what a game event asks for (`data/vfx_events.ron`). Looping
    /// kinds remember `attach`, and [`VfxKind::Stop`] stops them.
    pub fn handle_event(&mut self, ev: &VfxEvent) {
        if ev.kind == VfxKind::Stop {
            for l in self.slots.iter_mut().flatten() {
                if l.attach.is_some() && l.attach == ev.attach {
                    l.effect.stop();
                }
            }
            return;
        }
        let name = format!("{:?}", ev.kind);
        let Some(row) = self.events.events.iter().find(|r| r.kind == name).cloned() else {
            return;
        };
        let t = ev.intensity.clamp(0.0, 1.0);
        let size = row.size.0 + (row.size.1 - row.size.0) * t;
        let up = ev.normal.normalize_or(Vec3::Y);
        let rot = Quat::from_rotation_arc(Vec3::Y, up);
        let heavy = row
            .heavy
            .as_ref()
            .filter(|h| t >= h.at)
            .map(|h| h.effects.clone())
            .unwrap_or_default();
        for id in row.effects.iter().chain(&heavy) {
            // Post-process effects are not instances: the client runs them
            // (impact-frame over the screen at the event's point).
            if POST_EFFECTS.contains(&id.as_str()) {
                self.post.push((id.clone(), ev.pos));
                continue;
            }
            if let Some(h) = self.spawn(id, Mat4::from_rotation_translation(rot, ev.pos), size)
                && ev.kind.looping()
                && let Some(Some(l)) = self.slots.get_mut(h.slot as usize)
            {
                l.attach = ev.attach;
            }
        }
    }

    /// Moves effects attached to `entity` (call each frame for followed parts).
    pub fn follow(&mut self, entity: fate_core::bevy_ecs::entity::Entity, pos: Vec3) {
        for l in self.slots.iter_mut().flatten() {
            if l.attach == Some(entity) {
                let (s, r, _) = l.effect.transform.to_scale_rotation_translation();
                l.effect.transform = Mat4::from_scale_rotation_translation(s, r, pos);
            }
        }
    }

    /// Stops every effect attached to an entity that no longer exists.
    pub fn stop_orphans(&mut self, alive: impl Fn(fate_core::bevy_ecs::entity::Entity) -> bool) {
        for l in self.slots.iter_mut().flatten() {
            if let Some(e) = l.attach
                && !alive(e)
            {
                l.effect.stop();
                l.attach = None;
            }
        }
    }

    /// Advances every instance; frees finished ones.
    pub fn update(&mut self, dt: f32) {
        // Finished instances keep their slot for reuse by the next spawn
        // of the same effect; they no longer draw.
        for l in self.slots.iter_mut().flatten() {
            l.effect.update(dt);
        }
    }

    /// Post-process effects events asked for since the last call, with the
    /// world point each is centred on (FATE-49: impact-frame on a heavy hit
    /// or an explosion).
    pub fn take_post(&mut self) -> Vec<(String, Vec3)> {
        std::mem::take(&mut self.post)
    }

    /// Live (unfinished) instances.
    pub fn live(&self) -> usize {
        self.slots
            .iter()
            .flatten()
            .filter(|l| !l.effect.finished())
            .count()
    }

    /// Instances spawned and how many reused a pooled instance.
    pub fn counters(&self) -> (u64, u64) {
        (self.spawned, self.recycled)
    }

    /// Per-draw visibility window including draw index for unnamed draws whose
    /// shader fades to zero early in the burst.
    fn draw_window_at(
        id: &str,
        draw: usize,
        name: &str,
        t: f32,
        impact: bool,
    ) -> (bool, Option<u32>) {
        // A projectile's impact draws show only after it hits (the library's
        // lifecycle-impact visibility).
        if name.starts_with("lifecycle-impact") || name == "lifecycle-contact-glow" {
            return (impact, None);
        }
        if id == "energy-burst" {
            return match draw {
                // Core flash fades to zero by t = 0.52 s.
                4 => (t > 0.0 && t < 0.52, None),
                // Ground shockwave ring fades to zero by t = 0.80 s.
                5 => (t > 0.0 && t < 0.80, None),
                _ => (true, None),
            };
        }
        draw_window(id, name, t)
    }

    /// Builds this frame's draw list for `cam` at `aspect` (full density).
    pub fn draws(&self, cam: &Camera, aspect: f32) -> Vec<VfxDrawCmd> {
        self.draws_scaled(cam, aspect, 1.0)
    }

    /// Builds this frame's draw list for `cam` at `aspect`, scaling instanced
    /// particle counts by `density_scale` (from `data/graphics.ron`).
    pub fn draws_scaled(&self, cam: &Camera, aspect: f32, density_scale: f32) -> Vec<VfxDrawCmd> {
        let density_scale = density_scale.clamp(0.1, 1.0);
        let view = glam::camera::rh::view::look_at_mat4(cam.eye, cam.target, cam.up);
        let proj = cam.view_proj(aspect) * view.inverse();
        let mut out = Vec::new();
        for l in self.slots.iter().flatten() {
            if l.effect.finished() {
                continue;
            }
            let pe = &self.effects[l.ported];
            let mut opts = l.effect.options;
            opts.size = (opts.size * l.size).clamp(0.05, 4.0);
            let anchor = Vec3::from(l.preset.anchor);
            let group = l.effect.group_matrix(l.preset.scale, anchor);
            let t = l.effect.time();
            let life = l.effect.life();
            if l.preset.source.id == "meteor-strike" {
                self.meteor_draws(l, pe, group, view, proj, cam.eye, density_scale, &mut out);
                continue;
            }
            for (k, d) in pe.draws.iter().enumerate() {
                // By name, or `#<index>` for the library's unnamed draws.
                if l.preset
                    .hide_draws
                    .iter()
                    .any(|h| h == &d.name || h.strip_prefix('#') == Some(&k.to_string()))
                {
                    continue;
                }
                // crimson-slash-hit's layers follow its ported timeline
                // (FATE-130); its size scales the whole group.
                let crimson = (l.preset.source.id == crimson::ID)
                    .then(|| crimson::Timeline::default().evaluate(&d.name, t));
                let (visible, count) = match &crimson {
                    Some(c) => (c.visible, None),
                    None => {
                        Self::draw_window_at(&l.preset.source.id, k, &d.name, t, l.effect.has_hit())
                    }
                };
                if !visible {
                    continue;
                }
                let local = Mat4::from_cols_slice(&d.matrix);
                let model = match &crimson {
                    Some(c) => {
                        group
                            * Mat4::from_scale(Vec3::splat(opts.size))
                            * local
                            * Mat4::from_scale(c.scale)
                    }
                    None => group * local,
                };
                let mut uniforms = Vec::new();
                write_uniforms(
                    d,
                    &mut uniforms,
                    model,
                    view,
                    proj,
                    cam.eye,
                    &life,
                    &opts,
                    l.effect.stretch,
                    group,
                );
                for (name, vals) in crimson.iter().flat_map(|c| &c.uniforms) {
                    set_uniform(d, &mut uniforms, name, vals);
                }
                let dist = model.w_axis.truncate().distance(cam.eye);
                out.push(VfxDrawCmd {
                    effect: l.ported,
                    draw: k,
                    uniforms,
                    instances: instances_at(
                        d.instance_count,
                        pe.geometry[k].max_instances,
                        opts.density * density_scale,
                    ),
                    count,
                    order: (d.render_order, -dist),
                    dynamic: Vec::new(),
                });
            }
        }
        // Three.js draws transparent objects by render order, then back to
        // front; tie-break by (effect, draw) so same-effect instances batch
        // pipeline and vertex-buffer state.
        out.sort_by(|a, b| {
            a.order
                .0
                .cmp(&b.order.0)
                .then(a.order.1.total_cmp(&b.order.1))
                .then(a.effect.cmp(&b.effect))
                .then(a.draw.cmp(&b.draw))
        });
        out
    }

    /// meteor-strike: the ported choreography at the effect's time.
    #[allow(clippy::too_many_arguments)]
    fn meteor_draws(
        &self,
        l: &Live,
        pe: &PortedEffect,
        group: Mat4,
        view: Mat4,
        proj: Mat4,
        eye: Vec3,
        density_scale: f32,
        out: &mut Vec<VfxDrawCmd>,
    ) {
        let g = meteor::Graph::builtin();
        let frame = meteor::evaluate(g, l.effect.time());
        let shift = meteor::hue_shift_to(l.effect.options.color);
        let life = l.effect.life();
        for (k, world, visible) in frame.draws(g, group) {
            let Some(d) = pe.draws.get(k) else { continue };
            if !visible {
                continue;
            }
            let mut block = Vec::new();
            write_uniforms(
                d,
                &mut block,
                world,
                view,
                proj,
                eye,
                &life,
                &l.effect.options,
                1.0,
                group,
            );
            // The library's colours, warm ones turned to the preset hue.
            for name in d.defaults.keys().filter(|n| n.starts_with("uColor")) {
                if let Some(c) = default_color(d, name) {
                    set_uniform(d, &mut block, name, &meteor::recolor(c, shift));
                }
            }
            for (name, v) in &frame.uniforms[k] {
                set_uniform(d, &mut block, name, v);
            }
            let total = d.instance_count.unwrap_or(0) as usize;
            let keep = if total > 8 && density_scale < 0.999 {
                ((total as f32 * density_scale).round() as usize).clamp(1, total)
            } else {
                total
            };
            // Uniform Bresenham decimation preserves every ring and plume of
            // meteor-strike's choreography while scaling dense instanced pools.
            let decimate = |vals: &[f32], stride: usize| -> Vec<f32> {
                if keep >= total || vals.len() < total * stride {
                    return vals.to_vec();
                }
                let mut out = Vec::with_capacity(keep * stride);
                for i in 0..total {
                    if i == 0 || (i * keep) / total != ((i - 1) * keep) / total {
                        out.extend_from_slice(&vals[i * stride..(i + 1) * stride]);
                    }
                }
                out
            };
            let mut dynamic: Vec<(String, Vec<f32>)> = frame.attributes[k]
                .iter()
                .map(|(n, v)| {
                    // Accent colours are warm too.
                    let v = if *n == "aColor" {
                        let recolored: Vec<f32> = v
                            .as_chunks::<3>()
                            .0
                            .iter()
                            .flat_map(|c| meteor::recolor(*c, shift))
                            .collect();
                        decimate(&recolored, 3)
                    } else if total > 0 && v.len() % total == 0 {
                        decimate(v, v.len() / total)
                    } else {
                        v.clone()
                    };
                    (n.to_string(), v)
                })
                .collect();
            if let Some(m) = &frame.instances[k] {
                dynamic.push(("instanceMatrix".into(), decimate(m, 16)));
            }
            let dist = world.w_axis.truncate().distance(eye);
            out.push(VfxDrawCmd {
                effect: l.ported,
                draw: k,
                uniforms: block,
                instances: d.instance_count.map(|_| keep as u32),
                count: None,
                order: (d.render_order, -dist),
                dynamic,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_streams_from_assets_and_loads_one_effect_a_call() {
        // Native reads every effect's geometry from the checkout.
        assert!(geometry_missing().is_empty());
        let disk = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/vfx/plasma-bolt.vfxgeo"
        ))
        .unwrap();
        assert_eq!(*geometry("plasma-bolt").unwrap(), disk);
        // A hand-over does not replace geometry already loaded.
        provide_geometry("plasma-bolt", vec![0; 4]);
        assert_eq!(*geometry("plasma-bolt").unwrap(), disk);
        assert!(geometry("no-such-effect").is_none());
        // The prewarm's preload parses one effect per call until done.
        let mut m = VfxManager::new();
        let mut calls = 0;
        while !m.preload_events() {
            calls += 1;
            assert_eq!(m.effects.len(), calls);
            assert!(calls < 20, "preload never finished");
        }
        assert!(m.effects.len() >= 2);
        // The weapon tracer, which the client starts itself rather than from
        // an event, is prewarmed too (FATE-131). Effects without ported
        // shaders (the impact frame, a post-process) have no pipelines.
        let tracer = preset("plasma-bolt").expect("the tracer preset");
        assert!(ported(&tracer.source.id).is_some());
        assert!(
            m.effects.iter().any(|e| e.id == tracer.source.id),
            "the tracer is not prewarmed"
        );
        // The Storm Host strike (FATE-130) comes from its event row.
        assert!(
            m.effects.iter().any(|e| e.id == crimson::ID),
            "crimson-slash-hit is not prewarmed"
        );
    }

    #[test]
    fn every_ported_effect_loads_and_matches_its_shaders() {
        assert_eq!(ported::PORTED.len(), 15);
        for src in ported::PORTED {
            let e = PortedEffect::load(src).unwrap();
            for (d, g) in e.draws.iter().zip(&e.geometry) {
                assert_eq!(d.inputs.len(), g.attributes.len(), "{}", e.id);
                for (i, a) in d.inputs.iter().zip(&g.attributes) {
                    assert_eq!(i.name, a.name);
                    let n = if a.instanced {
                        g.max_instances
                    } else {
                        g.vertex_count
                    };
                    assert_eq!(a.data.len() as u32, n * a.components, "{} {}", e.id, a.name);
                }
                assert!(g.indices.iter().all(|&i| i < g.vertex_count));
                assert_eq!(d.matrix.len(), 16);
            }
        }
    }

    #[test]
    fn every_preset_file_is_compiled_in() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/vfx");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().replace(".ron", ""))
            .collect();
        on_disk.sort();
        let listed: Vec<String> = PRESET_FILES.iter().map(|p| p.0.to_string()).collect();
        assert_eq!(on_disk, listed);
        assert_eq!(presets().len(), 17);
    }

    #[test]
    fn bursts_finish_on_their_own_and_loops_need_stop() {
        let mut burst = LegacyEffect::new(preset("energy-burst").unwrap());
        let mut loop_ = LegacyEffect::new(preset("smoke-column").unwrap());
        for _ in 0..(10 * 60) {
            burst.update(1.0 / 60.0);
            loop_.update(1.0 / 60.0);
        }
        assert!(burst.finished());
        assert_eq!(loop_.phase(), Phase::Active);
        loop_.stop();
        assert_eq!(loop_.phase(), Phase::Ending);
        for _ in 0..120 {
            loop_.update(1.0 / 60.0);
        }
        assert!(loop_.finished());
        loop_.reset();
        assert_eq!(loop_.phase(), Phase::Starting);
        assert_eq!(loop_.life().stop_time, -1.0);
    }

    /// The life uniforms match the library's values (sampled from the
    /// library running in Node by `tools/vfx-port/dump.mjs`).
    #[test]
    fn life_uniforms_match_the_library() {
        // smoke-column (start 0.5, end 1.2) stopped at t = 3.0: at t = 3.6,
        // 0.6 s into the fade.
        let mut e = LegacyEffect::new(preset("smoke-column").unwrap());
        for _ in 0..180 {
            e.update(1.0 / 60.0);
        }
        e.stop();
        for _ in 0..36 {
            e.update(1.0 / 60.0);
        }
        let l = e.life();
        assert_eq!(l.stage, 2.0);
        assert!((l.stop_time - 3.0).abs() < 1e-3);
        assert!((l.end - 0.5).abs() < 1e-3, "{l:?}");
        assert_eq!(l.start, 1.0);
        // energy-burst (2.8 s burst, end 1.26): uLifeEnd ramps from 1.54 s.
        let mut b = LegacyEffect::new(preset("energy-burst").unwrap());
        for _ in 0..120 {
            b.update(1.0 / 60.0);
        }
        assert!((b.life().end - (2.0 - 1.54) / 1.26).abs() < 1e-3);
    }

    #[test]
    fn pools_recycle_finished_instances_and_cap_live_ones() {
        let mut m = VfxManager::new();
        for _ in 0..20 {
            m.spawn("energy-burst", Mat4::IDENTITY, 1.0).unwrap();
        }
        assert_eq!(m.live(), VfxManager::POOL);
        for _ in 0..(4 * 60) {
            m.update(1.0 / 60.0);
        }
        assert_eq!(m.live(), 0);
        let before = m.counters().1;
        m.spawn("energy-burst", Mat4::IDENTITY, 1.0).unwrap();
        assert_eq!(m.counters().1, before + 1, "a finished instance was reused");
        assert!(m.spawn("impact-frame", Mat4::IDENTITY, 1.0).is_none());
        assert!(m.spawn("meteor-strike", Mat4::IDENTITY, 1.0).is_some());
    }

    #[test]
    fn events_spawn_and_stop_attached_loops() {
        use fate_core::bevy_ecs::world::World;
        let e = World::new().spawn_empty().id();
        let mut m = VfxManager::new();
        let ev = |kind| VfxEvent {
            kind,
            pos: Vec3::new(1.0, 0.0, 2.0),
            normal: Vec3::Y,
            intensity: 0.5,
            attach: Some(e),
            tick: 0,
        };
        m.handle_event(&ev(VfxKind::EngineSmoke));
        m.handle_event(&ev(VfxKind::Explosion));
        assert_eq!(m.live(), 3, "smoke column, fire explosion and shockwave");
        m.handle_event(&ev(VfxKind::Stop));
        for _ in 0..(5 * 60) {
            m.update(1.0 / 60.0);
        }
        assert_eq!(m.live(), 0);
    }

    #[test]
    fn draws_sort_by_render_order_and_fill_uniforms() {
        let mut m = VfxManager::new();
        m.spawn("shockwave", Mat4::IDENTITY, 1.0).unwrap();
        m.update(0.3);
        let cam = Camera::look_at(Vec3::new(0.0, 2.0, 8.0), Vec3::ZERO);
        let d = m.draws(&cam, 1.6);
        assert!(!d.is_empty());
        assert!(d.windows(2).all(|w| w[0].order.0 <= w[1].order.0));
        let desc = &m.effects[d[0].effect].draws[d[0].draw];
        let t = desc.uniforms.iter().find(|u| u.name == "uTime").unwrap();
        let o = t.offset as usize;
        let v = f32::from_le_bytes(d[0].uniforms[o..o + 4].try_into().unwrap());
        assert!((v - 0.3).abs() < 1e-5);
    }

    #[test]
    fn fire_explosion_parts_follow_the_library_windows() {
        assert!(draw_window("fire-explosion", "fire-explosion-local-glow", 0.5).0);
        assert!(!draw_window("fire-explosion", "fire-explosion-local-glow", 0.7).0);
        assert_eq!(
            draw_window("fire-explosion", "fire-explosion-pressure-and-scorch", 0.6).1,
            Some(6 + 2 * 128 * 4 * 6)
        );
        assert_eq!(instances_at(Some(48), 96, 1.0), Some(96));
        assert_eq!(instances_at(Some(48), 96, 0.125), Some(12));
    }

    #[test]
    fn a_projectile_flies_until_it_hits_then_shows_its_impact() {
        let p = preset("plasma-bolt").expect("plasma-bolt preset");
        assert_eq!(p.source.kind, 0, "a library projectile");
        let mut e = LegacyEffect::new(p);
        e.set_travel(Vec3::X, 2.0);
        for _ in 0..30 {
            e.update(1.0 / 60.0);
        }
        let at = e.transform.w_axis.truncate();
        assert!((at.x - 1.0).abs() < 1e-4 && at.y.abs() < 1e-6, "{at:?}");
        // Impact draws stay hidden in flight, show after the hit.
        let name = "lifecycle-impact";
        assert!(!VfxManager::draw_window_at("plasma-bolt", 5, name, 0.5, e.has_hit()).0);
        e.hit(Vec3::new(1.5, 0.2, 0.0), Vec3::NEG_X);
        assert!(e.has_hit());
        assert!(VfxManager::draw_window_at("plasma-bolt", 5, name, 0.5, e.has_hit()).0);
        assert_eq!(e.transform.w_axis.truncate(), Vec3::new(1.5, 0.2, 0.0));
        // The flight ended: it no longer moves, and it fades out.
        e.update(1.0 / 60.0);
        assert_eq!(e.transform.w_axis.truncate(), Vec3::new(1.5, 0.2, 0.0));
        assert_eq!(e.phase(), Phase::Ending);
        for _ in 0..120 {
            e.update(1.0 / 60.0);
        }
        assert!(e.finished());
    }

    #[test]
    fn effects_that_are_not_projectiles_ignore_travel_and_hits() {
        let mut e = LegacyEffect::new(preset("energy-burst").unwrap());
        e.set_travel(Vec3::X, 3.0);
        e.update(0.5);
        assert_eq!(e.transform.w_axis.truncate(), Vec3::ZERO);
        e.hit(Vec3::ONE, Vec3::Y);
        assert!(!e.has_hit());
    }

    #[test]
    fn the_tracer_hides_the_darts_lightning() {
        let p = preset("plasma-bolt").unwrap();
        assert!(p.hide_draws.contains(&"projectile-envelope".to_string()));
        let fx = PortedEffect::load(ported("plasma-bolt").expect("ported")).expect("loads");
        for h in &p.hide_draws {
            assert!(fx.draws.iter().any(|d| &d.name == h), "no draw {h}");
        }
    }

    #[test]
    fn a_heavy_hit_adds_the_impact_frame() {
        let ev = |intensity| VfxEvent {
            kind: VfxKind::Sparks,
            pos: Vec3::ZERO,
            normal: Vec3::Y,
            intensity,
            attach: None,
            tick: 0,
        };
        let mut m = VfxManager::new();
        m.handle_event(&ev(0.75));
        assert_eq!(m.live(), 1, "a heavy MG round (30 damage): sparks only");
        assert!(m.take_post().is_empty());
        let mut m = VfxManager::new();
        m.handle_event(&ev(0.97));
        assert_eq!(m.live(), 1, "sparks");
        let post = m.take_post();
        assert_eq!(post, vec![("impact-frame".to_string(), Vec3::ZERO)]);
        assert!(m.take_post().is_empty(), "taken once");
    }

    #[test]
    fn the_muzzle_flash_hides_its_ground_ring_by_index() {
        let p = preset("muzzle-flash").expect("muzzle-flash");
        assert_eq!(p.source.id, "energy-burst");
        assert_eq!(p.hide_draws, vec!["#5".to_string()]);
        let mut m = VfxManager::new();
        m.spawn("muzzle-flash", Mat4::IDENTITY, 1.0).unwrap();
        m.update(0.1);
        let cam = Camera::look_at(Vec3::new(0.0, 2.0, 6.0), Vec3::ZERO);
        let draws = m.draws(&cam, 16.0 / 9.0);
        assert!(draws.iter().all(|d| d.draw != 5), "draw 5 hidden");
        assert!(!draws.is_empty());
    }
}
