//! Fate renderer, built on wgpu, for WebGPU, WebGL2, Vulkan, Metal and DX12.
//!
//! Phase 1 (spec 06b §9, FATE-30): an HDR forward renderer with cascaded
//! shadow maps, metallic/roughness PBR-lite, triplanar two-material terrain,
//! instanced and LOD-merged vehicle parts, projected decals, particles, a
//! gradient sky with distance and height fog, bloom, a post-process slot,
//! ACES tone mapping and FXAA. Graphics presets (Low, Medium, High) come
//! from `data/graphics.ron`.
//!
//! ```text
//! let mut r = Renderer::new(target, RenderConfig::new(w, h)).await?;
//! let cube = r.upload_mesh(&MeshData::cuboid(Vec3::ONE));
//! let red = r.upload_material(&MaterialDesc::solid([0.8, 0.1, 0.1]));
//! r.set_sun(sun_dir, sun_color);
//! r.update(dt);                       // particle clock
//! let mut f = r.begin_frame(&camera);
//! f.draw(cube, red, Mat4::IDENTITY);
//! f.text(8.0, 8.0, 2.0, "hello");
//! r.end_frame(f);
//! ```
//!
//! See `docs/architecture/render.md` for the frame graph.

mod backend;
pub mod camera;
pub mod cascades;
pub mod culling;
pub mod day_night;
pub mod decals;
pub mod dent;
pub mod glb;
mod gpu;
pub mod irradiance;
pub mod lod;
pub mod optics;
pub mod particles;
pub mod post;
pub mod press;
pub mod sky;
pub mod text;
pub mod textures;
pub mod trails;
pub mod vfx;
pub mod weather;
pub mod wind;

use fate_core::visual::LightingPreset;
use fate_core::{Mat4, Vec3};

pub use backend::{Backend, BackendPreference, RenderConfig, RenderError};
pub use camera::{Camera, ChaseCamera, OrbitCamera, RigBody, RigBox, RigPose, rig_pose};
pub use decals::{Decal, DecalId, DecalKind};
pub use fate_core::orbit_rig::OrbitRig;
pub use fate_core::visual::{GraphicsPreset, GraphicsTable, LightingTable, PresetId};
pub use fate_world::{MeshData, MeshLod};
pub use glb::{GlbModel, GlbPrep};
pub use gpu::{Image, Renderer};
pub use optics::{
    OpticsController, OpticsMode, OpticsPreset, PhotoMode, Sensor, coc_mm, signed_coc_px,
};
pub use particles::{Blend, FeedMode, ParticleBurst, ParticleShape};
pub use post::{
    AutoExposureSettings, BloomSettings, ChromaticAberrationSettings, DESKTOP_POST_BUDGET_MS,
    FilmGrainSettings, PostConfig, PostQuality, PostStage, QualityGovernor, VignetteSettings,
    VolumetricSettings, WEB_POST_BUDGET_MS,
};
pub use textures::TextureData;
pub use weather::WeatherLook;
pub use wgpu::SurfaceTarget;

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Package names of the internal crates this crate depends on, in
/// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
pub const INTERNAL_DEPS: &[&str] = &[fate_core::CRATE_NAME, fate_world::CRATE_NAME];

/// Handle to an uploaded mesh.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MeshId(pub u32);

/// Handle to a material.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct MaterialId(pub u32);

/// Handle to an uploaded texture.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextureId(pub u32);

/// Handle to a registered post-process effect.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct PostEffectId(pub u32);

/// Handle to a vehicle's part group (its parts and merged LOD meshes).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct PartGroupId(pub u32);

/// Handle to a GPU-retained group of static lit instances (foliage, scatter,
/// roadside props, landmark parts), culled and LOD-selected on the GPU.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct InstanceGroupId(pub u32);

/// One static lit instance for [`Renderer::upload_instance_group`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct StaticInstance {
    /// Mesh handle (must be a lit mesh from [`Renderer::upload_mesh`] or
    /// [`Renderer::upload_mesh_double_sided`]).
    pub mesh: MeshId,
    /// Material handle.
    pub material: MaterialId,
    /// World/local transform.
    pub transform: Mat4,
    /// Wind sway amplitude in metres at 10 m height (`0.0` = rigid).
    pub sway_m: f32,
    /// Per-instance linear RGB albedo multiplier (`[1.0; 3]` for untinted).
    pub tint: [f32; 3],
}

/// A metallic/roughness material.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct MaterialDesc {
    /// Linear RGB albedo and alpha; multiplies the texture. A negative
    /// alpha makes the material an alpha-tested cutout: texels whose alpha
    /// is under minus this are not drawn (FATE-128, [`Self::cutout`]).
    pub base_color: [f32; 4],
    /// GGX roughness, 0.05 to 1.
    pub roughness: f32,
    /// 0 for dielectrics, 1 for metals.
    pub metallic: f32,
    /// World-space checker cell size in metres, or 0 for none.
    pub checker: f32,
    /// Emitted radiance, linear RGB (above 1 glows through bloom).
    pub emissive: [f32; 3],
    /// Base-colour texture (sRGB), from [`Renderer::upload_texture`].
    pub texture: Option<TextureId>,
}

impl Default for MaterialDesc {
    fn default() -> Self {
        Self::solid([0.8, 0.8, 0.8])
    }
}

impl MaterialDesc {
    /// `self` as an alpha-tested cutout (FATE-128): texels of its texture
    /// whose alpha is under `cutoff` are not drawn, the rest are opaque.
    /// For leaves, impostor cards and fences; glTF `alphaMode: MASK` loads
    /// as this.
    pub fn cutout(mut self, cutoff: f32) -> Self {
        self.base_color[3] = -cutoff.clamp(0.01, 1.0);
        self
    }

    /// The cutout threshold, if the material is one.
    pub fn alpha_cutoff(&self) -> Option<f32> {
        (self.base_color[3] < 0.0).then_some(-self.base_color[3])
    }

    /// An opaque dielectric with roughness 0.6.
    pub fn solid(rgb: [f32; 3]) -> Self {
        Self {
            base_color: [rgb[0], rgb[1], rgb[2], 1.0],
            roughness: 0.6,
            metallic: 0.0,
            checker: 0.0,
            emissive: [0.0; 3],
            texture: None,
        }
    }
}

/// Scene lighting: the sun, the sky gradient (also the ambient), and fog.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Lighting {
    /// Direction towards the sun (normalised on use).
    pub sun_dir: Vec3,
    /// Sun radiance, linear RGB.
    pub sun_color: Vec3,
    /// Sky colour straight up; ambient from above.
    pub sky: Vec3,
    /// Horizon colour: the sky at the horizon and the fog colour.
    pub horizon: Vec3,
    /// Ambient from straight below.
    pub ground: Vec3,
    /// Distance fog density per metre.
    pub fog_density: f32,
    /// Height fog: density at the base per metre, base height, e-folding
    /// height (metres).
    pub height_fog: (f32, f32, f32),
    /// Scene exposure before tone mapping.
    pub exposure: f32,
    /// Direction towards the moon, in world space.
    pub moon_dir: Vec3,
    /// Moon radiance in linear RGB.
    pub moon_color: Vec3,
    /// Linear RGB multiplier before tone mapping.
    pub grade: Vec3,
    /// Local vehicle headlight intensity, from zero to one.
    pub headlight: f32,
}

impl Default for Lighting {
    fn default() -> Self {
        Self::preset("noon").expect("data/lighting.ron has noon")
    }
}

impl Lighting {
    /// Lighting from a `data/lighting.ron` row.
    pub fn from_preset(p: &LightingPreset) -> Self {
        let v = |c: (f32, f32, f32)| Vec3::new(c.0, c.1, c.2);
        Self {
            sun_dir: p.sun_dir(),
            sun_color: v(p.sun_color) * p.sun_intensity,
            sky: v(p.zenith),
            horizon: v(p.horizon),
            ground: v(p.ground),
            fog_density: p.fog_density,
            height_fog: (
                p.height_fog_density,
                p.height_fog_base,
                p.height_fog_falloff,
            ),
            exposure: p.exposure,
            moon_dir: Vec3::Y,
            moon_color: Vec3::ZERO,
            grade: Vec3::ONE,
            headlight: 0.0,
        }
    }

    /// The compiled-in preset `id` (`noon`, `dusk`).
    pub fn preset(id: &str) -> Option<Self> {
        LightingTable::builtin().get(id).map(Self::from_preset)
    }
}

/// What the last frame cost.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RenderStats {
    /// Draw calls in every pass (shadow, main, post, overlay).
    pub draw_calls: u32,
    /// Draw calls in the shadow passes.
    pub shadow_draw_calls: u32,
    /// Triangles submitted in the main pass.
    pub triangles: u64,
    /// Triangles submitted in the shadow passes.
    pub shadow_triangles: u64,
    /// Mesh instances drawn in the main pass.
    pub instances: u32,
    /// Instances culled by the view frustum.
    pub culled: u32,
    /// Vehicles drawn as their merged LOD.
    pub merged_groups: u32,
    /// Live particles.
    pub particles: u32,
    /// Live decals.
    pub decals: u32,
    /// Ported VFX draw calls.
    pub vfx_draws: u32,
    /// Water surface draw calls in the main pass (FATE-137).
    pub water_draws: u32,
    /// Ground decals drawn (FATE-161), all in one instanced draw.
    pub ground_decals: u32,
    /// GPU time per pass group in ms, when the adapter has timestamp
    /// queries. Tile-based GPUs (Apple) overlap passes, so these can sum to
    /// more than the frame; use [`RenderStats::gpu_frame_ms`] for the total.
    pub gpu_ms: Vec<(&'static str, f32)>,
    /// GPU time from the first pass's start to the last pass's end, ms.
    pub gpu_frame_ms: Option<f32>,
    /// Non-overlapping wall-clock GPU time added by the post stack after the
    /// scene pass, ms (accurate on tile-based GPUs such as Apple Metal).
    pub gpu_post_ms: Option<f32>,
}

impl RenderStats {
    /// Total GPU time for the frame in ms, if measured.
    pub fn gpu_total_ms(&self) -> Option<f32> {
        self.gpu_frame_ms
    }

    /// GPU time spent in the post-processing stack in ms, if timestamp
    /// queries are active. Uses the non-overlapping post span when available.
    pub fn post_ms(&self) -> Option<f32> {
        self.gpu_post_ms
            .or_else(|| crate::post::sum_post_gpu_ms(&self.gpu_ms))
    }
}

/// An instance's albedo alpha: 1 for a see-through draw (its pipeline
/// does no alpha test), a cutout's negative threshold, else 0.
fn instance_alpha(see_through: bool, m: &MaterialDesc) -> f32 {
    if see_through {
        1.0
    } else {
        m.base_color[3].min(0.0)
    }
}

/// Dents per part, as in FATE-31's `DentMap`.
pub const DENT_SLOTS: usize = 8;
/// Most dented parts drawn per frame (the dent uniform holds this many).
pub const MAX_DENTED_PARTS: usize = 64;

/// An instance's `params.z` (checker cell; foliage has none) marking a draw
/// that casts no shadow, such as an impostor card (FATE-128 noon perf).
pub(crate) const NO_SHADOW_CELL: f32 = -1.0;

/// An instance's `params.z` marking foliage that bends under vehicles
/// (FATE-128 motion; `lit.wgsl` tests below −1.5). It casts its shadow.
pub(crate) const PRESSABLE_CELL: f32 = -2.0;

/// Per-instance data for lit meshes: model matrix columns, albedo, material
/// parameters and emission (7 × vec4).
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct InstanceRaw {
    model: [[f32; 4]; 4],
    albedo: [f32; 4],
    /// roughness, metallic, checker, dent tag (slot + 1; 0 = none).
    params: [f32; 4],
    emissive: [f32; 4],
}

/// A tread's motion and look for [`Frame::draw_tread`] (FATE-135): a belt
/// of grooves that runs around the tread mesh's loop. The loop itself (its
/// axis, run length and end radius) comes from the mesh's bounds.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Tread {
    /// How far the track has run forward, m: the grooves move by it.
    pub scroll_m: f32,
    /// Groove spacing along the belt, m (rounded so a whole number fit).
    pub pitch_m: f32,
    /// How much a groove darkens the surface, 0..1.
    pub groove: f32,
    /// How far the tread's texture gives way to plain worn-steel links,
    /// 0..1, so baked tread lines do not fight the moving grooves.
    pub flatten: f32,
    /// The links' worn-steel grey (linear albedo).
    pub plate: f32,
    /// The loop's axis in the mesh's space: `Some(0)` x, `Some(2)` z, or
    /// `None` for the longer of the two.
    pub axis: Option<u8>,
}

/// Per-instance data for tread meshes (FATE-135): the lit instance, then
/// (scroll, pitch, groove, flatten), (axis, half run, end radius, link
/// grey) and
/// the loop's centre in the mesh's space. Only tread draws carry it.
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct TreadInstanceRaw {
    base: InstanceRaw,
    tread: [f32; 4],
    shape: [f32; 4],
    centre: [f32; 4],
}

/// Per-instance data for terrain chunks: model matrix and debug tint.
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct TerrainInstanceRaw {
    model: [[f32; 4]; 4],
    /// rgb tint, a: strength (0 = none).
    tint: [f32; 4],
}

/// One ground decal to draw (FATE-161): `transform` places the unit quad
/// (x along the decal's length, z across, −0.5..0.5 each, y up) on the
/// surface; its x and z columns carry the length and width in metres.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct GroundDecalDraw {
    /// Unit quad to world (render origin).
    pub transform: Mat4,
    /// What it shows: the code of `fate_world::ground_decals::GroundDecalKind`
    /// (0 white paint, 1 yellow paint, 2 crack, 3 pothole, 4 oil, 5 skid,
    /// 6 scorch).
    pub kind: u8,
    /// Pattern seed.
    pub seed: u32,
    /// Strength, 0 to 1.
    pub alpha: f32,
}

/// One overlay rectangle in pixels, sRGB colour.
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct RectRaw {
    rect: [f32; 4],
    color: [f32; 4],
}

/// One part-group draw: id, root, part poses, dent tags, how far its
/// colour is still the loading primer (FATE-119), and whether it is drawn
/// see-through ([`Frame::see_through`]).
type GroupDraw = (PartGroupId, Mat4, Vec<Mat4>, Vec<f32>, f32, bool);

/// A screen circle the see-through draws dither away in (FATE-158): the
/// player's own vehicle fades there so it never hides what is aimed at.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct SeeThrough {
    /// Centre in pixels from the top left.
    pub centre_px: [f32; 2],
    /// Radius in pixels: fully faded inside 55 % of it, easing to opaque
    /// at its edge.
    pub radius_px: f32,
    /// Share of pixels removed at the centre, 0..1 (0 = off).
    pub strength: f32,
}

/// The draws for one frame, from [`Renderer::begin_frame`] to
/// [`Renderer::end_frame`].
pub struct Frame {
    camera: Camera,
    headlight: [[f32; 4]; 3],
    irradiance: Option<irradiance::Volume>,
    /// (mesh, texture slot, instance).
    draws: Vec<(MeshId, u32, InstanceRaw)>,
    /// Tread meshes (FATE-135): (mesh, texture slot, instance, tread).
    treads: Vec<(MeshId, u32, InstanceRaw, Tread)>,
    terrain: Vec<(MeshId, TerrainInstanceRaw)>,
    /// Water surfaces (FATE-137), placed like terrain chunks.
    water: Vec<(MeshId, TerrainInstanceRaw)>,
    /// Ground decals (FATE-161): the quad's transform, and kind, seed,
    /// strength and fade distance in the tint.
    ground_decals: Vec<TerrainInstanceRaw>,
    /// Per part group: root, part transforms, and each part's dent slot + 1
    /// (0 = none; may be shorter than the parts).
    groups: Vec<GroupDraw>,
    /// Retained GPU static instance groups active this frame.
    instance_groups: Vec<InstanceGroupId>,
    /// Dent slots for this frame: each 8 dents of world position and depth.
    dents: Vec<[[f32; 4]; DENT_SLOTS]>,
    rects: Vec<RectRaw>,
    materials: Vec<MaterialDesc>,
    post: Vec<(PostEffectId, [f32; 8])>,
    vfx: Vec<vfx::VfxDrawCmd>,
    impact: Option<vfx::impact::ImpactFrame>,
    ui: Option<(Vec<egui::ClippedPrimitive>, f32)>,
    ui_reuse: Option<f32>,
    /// Draws queued now are see-through ([`Self::see_through`]).
    cut_scope: bool,
    /// The see-through circles: centre px (x, y), radius px, strength.
    cuts: [[f32; 4]; 2],
}

impl Frame {
    fn new(camera: Camera, materials: Vec<MaterialDesc>) -> Self {
        Self {
            camera,
            headlight: [[0.0; 4]; 3],
            irradiance: None,
            draws: Vec::new(),
            treads: Vec::new(),
            terrain: Vec::new(),
            water: Vec::new(),
            ground_decals: Vec::new(),
            groups: Vec::new(),
            instance_groups: Vec::new(),
            dents: Vec::new(),
            rects: Vec::new(),
            materials,
            post: Vec::new(),
            vfx: Vec::new(),
            impact: None,
            ui: None,
            ui_reuse: None,
            cut_scope: false,
            cuts: [[0.0; 4]; 2],
        }
    }

    /// Marks the draws queued from now on (until called with `false`) as
    /// see-through (FATE-158): they dither away inside the frame's
    /// [`Self::see_through_circles`] with a 4×4 screen-door pattern, in
    /// their own pipeline so every other draw keeps early depth. They
    /// still cast their full shadow.
    pub fn see_through(&mut self, on: bool) {
        self.cut_scope = on;
    }

    /// The two screen circles see-through draws fade in this frame (the
    /// reticle and the locked target); a zero strength turns one off.
    pub fn see_through_circles(&mut self, circles: [SeeThrough; 2]) {
        for (c, s) in self.cuts.iter_mut().zip(circles) {
            *c = [
                s.centre_px[0],
                s.centre_px[1],
                s.radius_px.max(0.0),
                s.strength.clamp(0.0, 1.0),
            ];
        }
    }

    fn instance(&self, mat: MaterialId, transform: Mat4) -> (u32, InstanceRaw) {
        let m = self
            .materials
            .get(mat.0 as usize)
            .copied()
            .unwrap_or(MaterialDesc::solid([1.0, 0.0, 1.0]));
        let tex = m.texture.map_or(0, |t| t.0 + 1);
        let e = m.emissive;
        (
            tex,
            InstanceRaw {
                model: transform.to_cols_array_2d(),
                // Alpha is not drawn (opaque pass): it carries the
                // see-through mark (1, FATE-158) or a cutout's threshold
                // (negative, FATE-128), and 0 for every other draw.
                albedo: [
                    m.base_color[0],
                    m.base_color[1],
                    m.base_color[2],
                    instance_alpha(self.cut_scope, &m),
                ],
                params: [m.roughness, m.metallic, m.checker, 0.0],
                emissive: [e[0], e[1], e[2], 0.0],
            },
        )
    }

    /// Draws `mesh` with `material` at `transform` (rigid: rotation and
    /// translation, so normals stay correct).
    pub fn draw(&mut self, mesh: MeshId, material: MaterialId, transform: Mat4) {
        let (tex, i) = self.instance(material, transform);
        self.draws.push((mesh, tex, i));
    }

    /// Draws a tread mesh (FATE-135) with `material` at `transform`: lit as
    /// [`Self::draw`], with a belt of grooves moving around its loop by
    /// `tread`. It casts its shadow like any other mesh.
    pub fn draw_tread(
        &mut self,
        mesh: MeshId,
        material: MaterialId,
        transform: Mat4,
        tread: Tread,
    ) {
        let (tex, i) = self.instance(material, transform);
        self.treads.push((mesh, tex, i, tread));
    }

    /// Draws `mesh` at `transform` swaying in the wind (FATE-128 foliage):
    /// a vertex `y` m above the model's base moves sideways by about
    /// `sway_m · (y / 10)²`, with a phase from where the model stands, so a
    /// wood does not sway in step (0 keeps it still). `tint` multiplies the
    /// material's albedo, so no two plants of a species look the same.
    /// Instanced like [`Self::draw`].
    pub fn draw_foliage(
        &mut self,
        mesh: MeshId,
        material: MaterialId,
        transform: Mat4,
        sway_m: f32,
        tint: [f32; 3],
    ) {
        let (tex, mut i) = self.instance(material, transform);
        // A negative tag is a sway amplitude; a positive one a dent slot.
        i.params[3] = if sway_m > 0.0 { -sway_m.max(1e-3) } else { 0.0 };
        for (a, t) in i.albedo.iter_mut().zip(tint) {
            *a *= t;
        }
        self.draws.push((mesh, tex, i));
    }

    /// Draws `mesh` as [`Self::draw_foliage_dithered`], and also bends it
    /// under and around the vehicles pressing the foliage (FATE-128 motion,
    /// [`crate::Renderer::press_foliage`]): for grass and bushes, never for
    /// trees, whose trunks would kink.
    pub fn draw_pressable_foliage(
        &mut self,
        mesh: MeshId,
        material: MaterialId,
        transform: Mat4,
        sway_m: f32,
        tint: [f32; 3],
        dither: lod::Dither,
    ) {
        self.draw_foliage_dithered(mesh, material, transform, sway_m, tint, dither);
        if let Some(d) = self.draws.last_mut() {
            // Foliage has no checker, so a negative cell is a marker:
            // pressable here, casting no shadow on an impostor card.
            d.2.params[2] = PRESSABLE_CELL;
        }
    }

    /// [`Frame::draw_foliage`] on the screen-door pixels `dither` keeps
    /// (FATE-128 noon perf: a tree crossing to its impostor card).
    pub fn draw_foliage_dithered(
        &mut self,
        mesh: MeshId,
        material: MaterialId,
        transform: Mat4,
        sway_m: f32,
        tint: [f32; 3],
        dither: lod::Dither,
    ) {
        self.draw_foliage(mesh, material, transform, sway_m, tint);
        if let (Some(w), Some(d)) = (dither.encode(), self.draws.last_mut()) {
            d.2.emissive[3] = w;
        }
    }

    /// Draws an impostor card (FATE-128 noon perf): tinted, on the pixels
    /// `dither` keeps, and casting no shadow (`params.z` of
    /// [`NO_SHADOW_CELL`], which the shadow passes skip and the lit shader
    /// reads as no checker).
    pub fn draw_card(
        &mut self,
        mesh: MeshId,
        material: MaterialId,
        transform: Mat4,
        tint: [f32; 3],
        dither: lod::Dither,
    ) {
        let (tex, mut i) = self.instance(material, transform);
        i.params[2] = NO_SHADOW_CELL;
        for (a, t) in i.albedo.iter_mut().zip(tint) {
            *a *= t;
        }
        if let Some(w) = dither.encode() {
            i.emissive[3] = w;
        }
        self.draws.push((mesh, tex, i));
    }

    /// Draws `mesh` once per transform. Draws of the same mesh and texture
    /// become one instanced draw call.
    pub fn draw_instanced(&mut self, mesh: MeshId, material: MaterialId, transforms: &[Mat4]) {
        for t in transforms {
            self.draw(mesh, material, *t);
        }
    }

    /// Activates a GPU-retained static instance group for this frame.
    ///
    /// On GPU-culled backends (Metal, Vulkan, DX12, WebGPU), the instances
    /// remain resident in GPU memory with zero per-frame CPU upload or culling.
    /// On WebGL2 (or when GPU culling is disabled), the renderer falls back to
    /// CPU culling transparently.
    pub fn draw_instance_group(&mut self, id: InstanceGroupId) {
        self.instance_groups.push(id);
    }

    /// Draws a terrain chunk mesh (from [`Renderer::upload_terrain_mesh`]).
    pub fn draw_terrain(&mut self, mesh: MeshId, transform: Mat4) {
        self.draw_terrain_tinted(mesh, transform, [0.0; 4]);
    }

    /// Draws a chunk's water surface (FATE-137) at `transform`, as uploaded
    /// by [`Renderer::upload_water_mesh`].
    pub fn draw_water(&mut self, mesh: MeshId, transform: Mat4) {
        self.water.push((
            mesh,
            TerrainInstanceRaw {
                model: transform.to_cols_array_2d(),
                tint: [0.0; 4],
            },
        ));
    }

    /// Draws ground decals (FATE-161), all in one instanced draw after the
    /// opaque scene, blended over it. Each fades out over the last quarter
    /// of `fade_m` from the camera.
    pub fn draw_ground_decals(
        &mut self,
        decals: impl IntoIterator<Item = GroundDecalDraw>,
        fade_m: f32,
    ) {
        self.ground_decals
            .extend(decals.into_iter().map(|d| TerrainInstanceRaw {
                model: d.transform.to_cols_array_2d(),
                tint: [f32::from(d.kind), (d.seed % 97) as f32, d.alpha, fade_m],
            }));
    }

    /// Draws a terrain chunk mixed towards a debug tint (rgb, strength).
    pub fn draw_terrain_tinted(&mut self, mesh: MeshId, transform: Mat4, tint: [f32; 4]) {
        self.terrain.push((
            mesh,
            TerrainInstanceRaw {
                model: transform.to_cols_array_2d(),
                tint,
            },
        ));
    }

    /// Draws a vehicle's part group: each part at its own transform when
    /// near, or the merged LOD mesh at `root` beyond the preset's
    /// `part_lod_distance`. `parts` follows the order of
    /// [`Renderer::register_part_group`]; missing parts (broken off) may be
    /// left out by passing fewer, which disables the merged mesh.
    pub fn draw_parts(&mut self, group: PartGroupId, root: Mat4, parts: &[Mat4]) {
        self.groups
            .push((group, root, parts.to_vec(), Vec::new(), 0.0, self.cut_scope));
    }

    /// Registers a part's dents for this frame (FATE-31): world-space centres
    /// and depths, at most [`DENT_SLOTS`]. Returns the dent tag to pass to
    /// [`Self::draw_parts_dented`] or [`Self::draw_dented`], or 0 (none) when
    /// the frame already holds [`MAX_DENTED_PARTS`] dented parts.
    pub fn dents(&mut self, dents: &[(Vec3, f32)]) -> f32 {
        if self.dents.len() >= MAX_DENTED_PARTS || dents.is_empty() {
            return 0.0;
        }
        let mut slot = [[0.0; 4]; DENT_SLOTS];
        for (s, (p, d)) in slot.iter_mut().zip(dents) {
            *s = [p.x, p.y, p.z, *d];
        }
        self.dents.push(slot);
        self.dents.len() as f32
    }

    /// [`Self::draw_parts`] with each part's dent tag from [`Self::dents`]
    /// (0 = undented; the merged far mesh draws without dents), and `fade`,
    /// how far the parts' colour is still the loading primer
    /// (`GraphicsTable::loading_primer`; 1 = all primer, 0 = their own), so
    /// a model that streamed in eases in instead of popping (FATE-119).
    pub fn draw_parts_dented(
        &mut self,
        group: PartGroupId,
        root: Mat4,
        parts: &[Mat4],
        tags: &[f32],
        fade: f32,
    ) {
        self.groups.push((
            group,
            root,
            parts.to_vec(),
            tags.to_vec(),
            fade.clamp(0.0, 1.0),
            self.cut_scope,
        ));
    }

    /// [`Self::draw`] with a dent tag from [`Self::dents`].
    pub fn draw_dented(&mut self, mesh: MeshId, material: MaterialId, transform: Mat4, tag: f32) {
        let (tex, mut i) = self.instance(material, transform);
        i.params[3] = tag;
        self.draws.push((mesh, tex, i));
    }

    /// Runs a registered post-process effect this frame with 8 parameters.
    /// Effects run in the order they are added.
    pub fn post_effect(&mut self, id: PostEffectId, params: [f32; 8]) {
        self.post.push((id, params));
    }

    /// Draws egui's tessellated output on top of everything (HUD and menus).
    /// Apply the matching texture delta with [`Renderer::update_ui_textures`].
    pub fn ui(&mut self, primitives: Vec<egui::ClippedPrimitive>, pixels_per_point: f32) {
        self.ui = Some((primitives, pixels_per_point));
        self.ui_reuse = None;
    }

    /// Reuses the UI meshes already uploaded to the GPU from the previous frame.
    pub fn ui_reuse(&mut self, pixels_per_point: f32) {
        self.ui = None;
        self.ui_reuse = Some(pixels_per_point);
    }

    /// Runs the impact-frame pass this frame if `f` is mid-sequence.
    pub fn impact_frame(&mut self, f: &vfx::impact::ImpactFrame) {
        if f.pass().is_some() {
            self.impact = Some(f.clone());
        }
    }

    /// A filled screen-space rectangle in pixels, `rgba` in sRGB.
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, rgba: [f32; 4]) {
        self.rects.push(RectRaw {
            rect: [x, y, w, h],
            color: rgba,
        });
    }

    /// Debug text at pixel `(x, y)` (top-left), `scale` pixels per font
    /// pixel, on a dark panel.
    pub fn text(&mut self, x: f32, y: f32, scale: f32, s: &str) {
        let (w, h) = text::measure(s);
        let pad = 2.0 * scale;
        self.rect(
            x - pad,
            y - pad,
            w as f32 * scale + 2.0 * pad,
            h as f32 * scale + 2.0 * pad,
            [0.0, 0.0, 0.0, 0.55],
        );
        text::for_each_pixel(s, |px, py| {
            self.rects.push(RectRaw {
                rect: [x + px as f32 * scale, y + py as f32 * scale, scale, scale],
                color: [0.95, 0.97, 1.0, 1.0],
            });
        });
    }

    /// The camera this frame was begun with.
    pub fn camera(&self) -> &Camera {
        &self.camera
    }

    /// Number of mesh instances queued (parts groups count their parts).
    pub fn instance_count(&self) -> usize {
        self.draws.len() + self.groups.iter().map(|g| g.2.len()).sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_matches_package() {
        assert_eq!(CRATE_NAME, "fate-render");
    }

    #[test]
    fn gpu_structs_match_the_shader_layout() {
        // lit.wgsl: 4 model columns + albedo + params + emissive = 7 vec4s.
        assert_eq!(std::mem::size_of::<InstanceRaw>(), 7 * 16);
        assert_eq!(std::mem::size_of::<TerrainInstanceRaw>(), 5 * 16);
        // overlay.wgsl: rect + colour.
        assert_eq!(std::mem::size_of::<RectRaw>(), 2 * 16);
        assert_eq!(std::mem::size_of::<particles::ParticleRaw>(), 6 * 16);
        assert_eq!(std::mem::size_of::<decals::DecalRaw>(), 6 * 16);
    }

    #[test]
    fn text_queues_a_panel_then_pixels() {
        let mut f = Frame::new(Camera::default(), vec![MaterialDesc::solid([1.0; 3])]);
        f.text(0.0, 0.0, 1.0, "I");
        // Panel plus the 5 + 7 + ... lit pixels of 'I' (3 + 5 + 3 = 11).
        assert_eq!(f.rects.len(), 1 + 11);
        f.draw_instanced(MeshId(0), MaterialId(0), &[Mat4::IDENTITY; 3]);
        assert_eq!(f.instance_count(), 3);
    }

    #[test]
    fn textured_materials_pick_their_texture_slot() {
        let mut m = MaterialDesc::solid([1.0; 3]);
        m.texture = Some(TextureId(4));
        let mut f = Frame::new(Camera::default(), vec![MaterialDesc::solid([1.0; 3]), m]);
        f.draw(MeshId(0), MaterialId(0), Mat4::IDENTITY);
        f.draw(MeshId(0), MaterialId(1), Mat4::IDENTITY);
        // Slot 0 is the white texture; texture n is slot n + 1.
        assert_eq!(f.draws[0].1, 0);
        assert_eq!(f.draws[1].1, 5);
    }

    #[test]
    fn lighting_presets_load() {
        let noon = Lighting::preset("noon").unwrap();
        let dusk = Lighting::preset("dusk").unwrap();
        assert!(noon.sun_dir.y > dusk.sun_dir.y);
        assert!(Lighting::preset("midnight-on-mars").is_none());
    }
}

/// Every shader parses, validates, and translates to GLSL ES 3.00 for
/// WebGL2, so a shader error fails CI even though CI has no GPU.
#[cfg(test)]
mod shader_tests {
    #[test]
    fn cutout_draws_keep_their_threshold_and_see_through_draws_their_mark() {
        use crate::{MaterialDesc, instance_alpha};
        let leaf = MaterialDesc::default().cutout(0.4);
        assert_eq!(instance_alpha(false, &leaf), -0.4);
        assert_eq!(instance_alpha(false, &MaterialDesc::default()), 0.0);
        assert_eq!(instance_alpha(true, &leaf), 1.0);
        assert_eq!(instance_alpha(true, &MaterialDesc::default()), 1.0);
    }

    #[test]
    fn cutout_materials_carry_their_threshold_in_the_alpha() {
        let m = crate::MaterialDesc::solid([0.2, 0.4, 0.1]);
        assert_eq!(m.alpha_cutoff(), None);
        let c = m.cutout(0.4);
        assert_eq!(c.alpha_cutoff(), Some(0.4));
        assert_eq!(&c.base_color[..3], &m.base_color[..3]);
        assert_eq!(
            crate::MaterialDesc::solid([1.0; 3])
                .cutout(5.0)
                .alpha_cutoff(),
            Some(1.0)
        );
    }

    use naga::back::glsl;

    fn check(label: &str, src: &str) {
        let module = naga::front::wgsl::parse_str(src)
            .unwrap_or_else(|e| panic!("{label}: {}", e.emit_to_string(src)));
        let info = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{label}: {e:?}"));
        for ep in &module.entry_points {
            let options = glsl::Options {
                version: glsl::Version::Embedded {
                    version: 300,
                    is_webgl: true,
                },
                ..Default::default()
            };
            let pipeline = glsl::PipelineOptions {
                shader_stage: ep.stage,
                entry_point: ep.name.clone(),
                multiview: None,
            };
            let mut out = String::new();
            let mut w = glsl::Writer::new(
                &mut out,
                &module,
                &info,
                &options,
                &pipeline,
                naga::proc::BoundsCheckPolicies::default(),
            )
            .unwrap_or_else(|e| panic!("{label}/{}: {e:?}", ep.name));
            w.write()
                .unwrap_or_else(|e| panic!("{label}/{}: {e:?}", ep.name));
        }
    }

    #[test]
    fn every_shader_validates_and_translates_to_webgl2() {
        let all = crate::gpu::shader_sources();
        assert!(all.len() >= 10);
        for (label, src) in &all {
            check(label, src);
        }
    }

    /// The web build's shaders (`build.rs`): the engine's without comments,
    /// the ported ones without indentation.
    #[test]
    fn every_stripped_shader_validates_and_translates_to_webgl2() {
        for (label, src) in &crate::gpu::shader_sources() {
            let stripped = crate::gpu::wgsl_strip::strip(src);
            assert!(!stripped.contains("//"), "{label}");
            check(label, &stripped);
        }
        let s = crate::gpu::wgsl_strip::strip("a /* b /* c */ d */b // e\n  f\n\n");
        assert_eq!(s, "a  b\nf\n");
        let trim = crate::gpu::wgsl_strip::trim_lines;
        for src in crate::vfx::ported::PORTED {
            for (k, (vs, fs)) in src.shaders.iter().enumerate() {
                check(&format!("{}/{k}.vert", src.id), &trim(vs));
                check(&format!("{}/{k}.frag", src.id), &trim(fs));
            }
        }
        for (k, fs) in crate::vfx::impact::SHADERS.iter().enumerate() {
            check(&format!("impact-frame/{k}"), &trim(fs));
        }
    }

    #[test]
    fn every_ported_vfx_shader_validates_and_translates_to_webgl2() {
        for src in crate::vfx::ported::PORTED {
            for (k, (vs, fs)) in src.shaders.iter().enumerate() {
                check(&format!("{}/{k}.vert", src.id), vs);
                check(&format!("{}/{k}.frag", src.id), fs);
            }
        }
        for (k, fs) in crate::vfx::impact::SHADERS.iter().enumerate() {
            check(&format!("impact-frame/{k}"), fs);
        }
        check("impact-frame/vertex", crate::vfx::impact::VERTEX);
    }

    #[test]
    fn the_post_slot_prelude_accepts_an_effect() {
        let user = "fn post_effect(uv: vec2<f32>) -> vec4<f32> {\n\
                    let c = textureSampleLevel(src, samp, uv, 0.0);\n\
                    return vec4<f32>(vec3<f32>(1.0) - c.rgb, 1.0) * post.p[0].x;\n}";
        check("post", &crate::gpu::post_source(user));
    }

    #[test]
    fn gpu_cull_compute_shader_validates() {
        for (label, src, entry) in [
            ("cull.wgsl", crate::gpu::CULL_SHADER, "cs_cull"),
            (
                "hiz.wgsl",
                crate::gpu::HIZ_1X_SHADER,
                "cs_hiz_from_depth_1x",
            ),
            (
                "hiz_ms.wgsl",
                crate::gpu::HIZ_MS_SHADER,
                "cs_hiz_from_depth_ms",
            ),
            ("hiz_down.wgsl", crate::gpu::HIZ_DOWN_SHADER, "cs_hiz_down"),
        ] {
            let module = naga::front::wgsl::parse_str(src)
                .unwrap_or_else(|e| panic!("{label}: {}", e.emit_to_string(src)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{label} validation: {e:?}"));
            assert!(
                module
                    .entry_points
                    .iter()
                    .any(|ep| ep.name == entry && ep.stage == naga::ShaderStage::Compute),
                "{label} missing compute entry point {entry}"
            );
        }
    }

    #[test]
    fn gpu_hiz_occlusion_matches_cpu_headless() {
        let cfg = crate::RenderConfig::new(256, 256);
        let Ok(mut r) = pollster::block_on(crate::Renderer::headless(cfg)) else {
            return;
        };
        if !r.gpu_culling() {
            return;
        }
        let wall_mesh = r.upload_mesh(&crate::MeshData::cuboid(crate::Vec3::new(10.0, 10.0, 0.5)));
        let cube = r.upload_mesh(&crate::MeshData::cuboid(crate::Vec3::ONE));
        let wall_mat = r.upload_material(&crate::MaterialDesc::solid([0.3, 0.35, 0.4]));
        let hidden_mat = r.upload_material(&crate::MaterialDesc::solid([0.95, 0.1, 0.1]));
        let front_mat = r.upload_material(&crate::MaterialDesc::solid([0.1, 0.9, 0.2]));
        let cam = crate::Camera::look_at(
            crate::Vec3::new(0.0, 0.0, 10.0),
            crate::Vec3::new(0.0, 0.0, 0.0),
        );
        let group = r.upload_instance_group(&[
            // Large occluder wall in front of the hidden cubes.
            crate::StaticInstance {
                mesh: wall_mesh,
                material: wall_mat,
                transform: crate::Mat4::from_translation(crate::Vec3::new(0.0, 0.0, 2.0)),
                sway_m: 0.0,
                tint: [1.0; 3],
            },
            // Completely hidden behind the wall.
            crate::StaticInstance {
                mesh: cube,
                material: hidden_mat,
                transform: crate::Mat4::from_translation(crate::Vec3::new(0.0, 0.0, -5.0)),
                sway_m: 0.0,
                tint: [1.0; 3],
            },
            // Visible in front of the wall.
            crate::StaticInstance {
                mesh: cube,
                material: front_mat,
                transform: crate::Mat4::from_translation(crate::Vec3::new(0.0, 0.0, 5.0)),
                sway_m: 0.0,
                tint: [1.0; 3],
            },
        ]);

        let render_frame = |r: &mut crate::Renderer| {
            let mut f = r.begin_frame(&cam);
            f.draw_instance_group(group);
            r.capture(f)
        };

        r.set_gpu_culling(false);
        let img_cpu = render_frame(&mut r);

        // Render two frames with GPU + Hi-Z enabled: frame 1 builds Hi-Z,
        // frame 2 occlusion-culls using frame 1's depth pyramid.
        r.set_gpu_culling(true);
        r.set_hiz_culling(true);
        let _frame1 = render_frame(&mut r);
        let img_hiz = render_frame(&mut r);

        let max_diff = img_cpu
            .rgba
            .iter()
            .zip(&img_hiz.rgba)
            .map(|(&a, &b)| a.abs_diff(b))
            .max()
            .unwrap_or(0);
        assert!(
            max_diff <= 2,
            "Hi-Z occlusion render diverged from CPU (max channel diff = {max_diff})"
        );
    }

    #[test]
    fn gpu_cull_matches_cpu_cull_headless() {
        let cfg = crate::RenderConfig::new(128, 128);
        let Ok(mut r) = pollster::block_on(crate::Renderer::headless(cfg)) else {
            return;
        };
        if !r.gpu_culling() {
            return;
        }
        let cube = r.upload_mesh(&crate::MeshData::cuboid(crate::Vec3::ONE));
        let red = r.upload_material(&crate::MaterialDesc::solid([0.9, 0.2, 0.15]));
        let green = r.upload_material(&crate::MaterialDesc::solid([0.2, 0.8, 0.25]));
        let cam = crate::Camera::look_at(
            crate::Vec3::new(0.0, 2.0, 8.0),
            crate::Vec3::new(0.0, 0.0, 0.0),
        );
        // Upload static group with some visible and some behind-camera instances.
        let group = r.upload_instance_group(&[
            crate::StaticInstance {
                mesh: cube,
                material: green,
                transform: crate::Mat4::from_translation(crate::Vec3::new(-1.5, 0.0, 0.0)),
                sway_m: 0.0,
                tint: [1.0; 3],
            },
            crate::StaticInstance {
                mesh: cube,
                material: green,
                transform: crate::Mat4::from_translation(crate::Vec3::new(0.0, 0.0, 50.0)),
                sway_m: 0.0,
                tint: [1.0; 3],
            },
        ]);

        let render = |r: &mut crate::Renderer, gpu: bool| {
            r.set_gpu_culling(gpu);
            let mut f = r.begin_frame(&cam);
            f.draw(
                cube,
                red,
                crate::Mat4::from_translation(crate::Vec3::new(1.5, 0.0, 0.0)),
            );
            f.draw_instance_group(group);
            r.capture(f)
        };

        let img_cpu = render(&mut r, false);
        let img_gpu = render(&mut r, true);
        assert_eq!(img_cpu.rgba.len(), img_gpu.rgba.len());
        let max_diff = img_cpu
            .rgba
            .iter()
            .zip(&img_gpu.rgba)
            .map(|(&a, &b)| a.abs_diff(b))
            .max()
            .unwrap_or(0);
        assert!(
            max_diff <= 2,
            "GPU culling output diverged from CPU culling (max channel diff = {max_diff})"
        );
    }

    #[test]
    fn gpu_hiz_fast_90deg_turn_culls_nothing_visible() {
        let cfg = crate::RenderConfig::new(256, 256);
        let Ok(mut r) = pollster::block_on(crate::Renderer::headless(cfg)) else {
            return;
        };
        if !r.gpu_culling() {
            return;
        }
        // Disable temporal post-processing (auto-exposure / volumetric history)
        // so Frame 1's dark wall does not shift Frame 2's exposure relative to
        // the single-frame CPU reference.
        r.post_mut().enabled = false;
        let wall_mesh = r.upload_mesh(&crate::MeshData::cuboid(crate::Vec3::new(16.0, 12.0, 0.5)));
        let cube = r.upload_mesh(&crate::MeshData::cuboid(crate::Vec3::splat(1.2)));
        let wall_mat = r.upload_material(&crate::MaterialDesc::solid([0.3, 0.35, 0.4]));
        let bright_mat = r.upload_material(&crate::MaterialDesc::solid([0.95, 0.2, 0.15]));
        let green_mat = r.upload_material(&crate::MaterialDesc::solid([0.15, 0.9, 0.25]));

        // Frame 1 looks along -Z straight at a close full-screen occluder wall
        // (fills Hi-Z with near depth). Frame 2 snaps 90 degrees to look along +X
        // at a grid of clearly visible cubes that were outside Frame 1's view.
        let mut instances = vec![crate::StaticInstance {
            mesh: wall_mesh,
            material: wall_mat,
            transform: crate::Mat4::from_translation(crate::Vec3::new(0.0, 0.0, -3.0)),
            sway_m: 0.0,
            tint: [1.0; 3],
        }];
        for iy in -2..=2 {
            for iz in -3..=3 {
                instances.push(crate::StaticInstance {
                    mesh: cube,
                    material: if (iy + iz) % 2 == 0 {
                        bright_mat
                    } else {
                        green_mat
                    },
                    transform: crate::Mat4::from_translation(crate::Vec3::new(
                        12.0,
                        iy as f32 * 3.0,
                        iz as f32 * 3.0,
                    )),
                    sway_m: 0.0,
                    tint: [1.0; 3],
                });
            }
        }
        let group = r.upload_instance_group(&instances);

        let cam_frame1 = crate::Camera::look_at(
            crate::Vec3::new(0.0, 0.0, 0.0),
            crate::Vec3::new(0.0, 0.0, -10.0),
        );
        let cam_frame2 = crate::Camera::look_at(
            crate::Vec3::new(0.0, 0.0, 0.0),
            crate::Vec3::new(10.0, 0.0, 0.0),
        );

        // Reference: Frame 2 rendered with CPU culling.
        r.set_gpu_culling(false);
        let mut f_ref = r.begin_frame(&cam_frame2);
        f_ref.draw_instance_group(group);
        let img_cpu = r.capture(f_ref);

        // Test: Frame 1 populates Hi-Z looking at the close wall (-Z),
        // then Frame 2 snaps 90 degrees (+X) in one frame with Hi-Z enabled.
        r.set_gpu_culling(true);
        r.set_hiz_culling(true);
        let mut f1 = r.begin_frame(&cam_frame1);
        f1.draw_instance_group(group);
        let _ = r.capture(f1);

        let mut f2 = r.begin_frame(&cam_frame2);
        f2.draw_instance_group(group);
        let img_hiz = r.capture(f2);

        let max_diff = img_cpu
            .rgba
            .iter()
            .zip(&img_hiz.rgba)
            .map(|(&a, &b)| a.abs_diff(b))
            .max()
            .unwrap_or(0);
        assert!(
            max_diff <= 2,
            "90-degree 1-frame camera turn dropped visible geometry under Hi-Z (max channel diff = {max_diff})"
        );
    }
}
