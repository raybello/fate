//! The wgpu side of the renderer: device setup, resources, and the frame
//! graph (shadow cascades, the HDR scene pass, bloom, tone mapping, the post
//! slot, presentation and the overlay).

/// `src/shaders/<name>` as built by `build.rs`: without comments on wasm32.
macro_rules! shader {
    ($name:literal) => {
        include_str!(concat!(env!("OUT_DIR"), "/shaders/", $name))
    };
}

mod cull;
mod frame;
mod pipelines;
mod timer;
mod ui;
mod vfx;
#[cfg(test)]
pub(crate) mod wgsl_strip;

/// The dent uniform: one header vec4, then every dent slot's vec4s.
/// The frame uniform at group 2: two header rows (dent settings, the
/// loading primer), then the dent slots.
const DENT_BYTES: u64 = ((2 + crate::MAX_DENTED_PARTS * crate::DENT_SLOTS) * 16) as u64;
use fate_core::visual::{GraphicsPreset, GraphicsTable, MAX_DECALS, PresetId};
use fate_core::{Mat4, Vec3};
use fate_world::Material;
use wgpu::util::DeviceExt;

use crate::decals::{DecalRaw, DecalSet};
use crate::optics::{OpticsController, OpticsMode};
use crate::particles::{FeedMode, ParticlePool};
use crate::post::{PostConfig, PostQuality, QualityGovernor};
use crate::textures::{TextureData, mip_chain};
use crate::{
    Backend, BackendPreference, Blend, Camera, Decal, DecalId, Frame, Lighting, MaterialDesc,
    MaterialId, MeshData, MeshId, PartGroupId, ParticleBurst, PostEffectId, RenderConfig,
    RenderError, RenderStats, TextureId, lod,
};

#[cfg(test)]
pub(crate) use cull::{CULL_SHADER, HIZ_1X_SHADER, HIZ_DOWN_SHADER, HIZ_MS_SHADER};
use pipelines::{Formats, Layouts, Pipelines};
#[cfg(test)]
pub(crate) use pipelines::{post_source, sources as shader_sources};
use timer::GpuTimer;

pub(super) const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
pub(super) const SHADOW: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
pub(super) const LDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Terrain texture array layers: one per voxel material id (0 is air).
const TERRAIN_LAYERS: u32 = 16;

/// The material drawn on terrain layer `layer` (layer 0 and unused layers
/// are dirt).
fn terrain_layer_material(layer: u32) -> Material {
    if (1..Material::ALL.len() as u32).contains(&layer) {
        Material::ALL[layer as usize]
    } else {
        Material::Dirt
    }
}

/// Terrain layers being built a band of rows at a time (FATE-124, web).
struct TerrainJob {
    /// The layer array.
    tex: wgpu::Texture,
    /// Layer size, texels.
    size: u32,
    /// The layer being built.
    layer: u32,
    /// Its mip levels so far: level 0 from the detail generator, each next
    /// level from the one above; the last is the one being filled.
    levels: Vec<Vec<u8>>,
    /// Every level is built and these are written: one a step (FATE-65), since
    /// writing a whole layer at once held up a frame.
    written: Option<u32>,
}
/// Post-pass uniform slots per frame.
const POST_SLOTS: usize = 32;

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    inv_view_proj: [[f32; 4]; 4],
    cascade_vp: [[[f32; 4]; 4]; 4],
    eye: [f32; 4],
    cam_fwd: [f32; 4],
    cam_right: [f32; 4],
    cam_up: [f32; 4],
    sun_dir: [f32; 4],
    moon_dir: [f32; 4],
    moon_color: [f32; 4],
    headlight: [[f32; 4]; 3],
    irradiance_min: [f32; 4],
    irradiance_params: [f32; 4],
    sun_color: [f32; 4],
    zenith: [f32; 4],
    horizon: [f32; 4],
    ground: [f32; 4],
    height_fog: [f32; 4],
    splits: [f32; 4],
    shadow: [f32; 4],
    viewport: [f32; 4],
    /// See-through circles (FATE-158): centre px, radius px, strength.
    cut: [[f32; 4]; 2],
    /// The wind field (FATE-128 motion): [`crate::wind::WindState::raw`].
    wind: [[f32; 4]; 3],
    /// Foliage pressed by vehicles (FATE-128 motion): [`crate::press::PressState::raw`].
    press: [[f32; 4]; crate::press::MAX_PRESS],
    press_box: [f32; 4],
    press_params: [f32; 4],
    /// The sky (FATE-128): [`crate::sky::SkyState::raw`].
    sky: [[f32; 4]; 3],
    /// Cloud shadows (FATE-128): [`crate::sky::SkyState::shadow_grid`].
    cloud_grid: [[f32; 4]; crate::sky::GRID * crate::sky::GRID / 4],
    cloud_grid_at: [f32; 4],
    /// Weather (FATE-160): wetness, puddle share, rain, unused.
    weather: [f32; 4],
    /// Per cascade, the share of the shadow map's side it draws into
    /// (FATE-128 noon perf: the farthest one may use less).
    shadow_scale: [f32; 4],
    /// Per cascade, its layer in the shadow array (the farthest one swaps
    /// between its own and a spare, FATE-128 noon perf).
    shadow_layers: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct Vertex {
    pos: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
    color: [u8; 4],
}

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct TerrainVertex {
    pos: [f32; 3],
    normal: [f32; 3],
    blend: [u8; 4],
}

/// A water surface vertex (FATE-137): position, water depth, downhill
/// direction and kind ([`fate_world::water::WaterKind`] as a float).
#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct WaterVertex {
    pos: [f32; 3],
    depth: f32,
    flow: [f32; 2],
    kind: f32,
    /// How steeply the bed falls away, m per m (foam at the ford's edges).
    slope: f32,
}

/// One water kind's parameters as `water.wgsl` reads them.
#[repr(C)]
#[derive(Copy, Clone, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct WaterKindRaw {
    wave0: [f32; 4],
    wave1: [f32; 4],
    look: [f32; 4],
    shallow: [f32; 4],
    deep: [f32; 4],
    /// What gets through 1 m of water, per colour.
    transmit: [f32; 4],
}

/// Every water kind, indexed by [`fate_world::water::WaterKind`].
#[repr(C)]
#[derive(Copy, Clone, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct WaterParamsRaw {
    kinds: [WaterKindRaw; 4],
}

impl WaterParamsRaw {
    fn from_params(p: &fate_world::water::WaterParams) -> Self {
        let mut raw = Self::default();
        for t in &p.types {
            let w = t.waves;
            raw.kinds[t.kind as usize] = WaterKindRaw {
                wave0: [w.amplitude_m, w.wavelength_m, w.speed_mps, w.octaves as f32],
                wave1: [
                    w.vertex_octaves as f32,
                    w.lacunarity,
                    w.persistence,
                    w.angle_step_rad,
                ],
                look: [w.flow_mps, t.absorb_m, t.foam_depth_m, t.roughness],
                shallow: [t.shallow.0, t.shallow.1, t.shallow.2, 1.0],
                deep: [t.deep.0, t.deep.1, t.deep.2, 1.0],
                transmit: [t.transmit_1m.0, t.transmit_1m.1, t.transmit_1m.2, 1.0],
            };
        }
        raw
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum MeshKind {
    Lit { double_sided: bool },
    Terrain,
    Water,
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    /// Coarser levels, after the full mesh in `indices` (FATE-127).
    lods: Vec<lod::LodRange>,
    kind: MeshKind,
    centre: Vec3,
    radius: f32,
    /// Object-space bounds (lit meshes; a tread's loop comes from them).
    min: Vec3,
    max: Vec3,
    /// Offsets into `GpuCuller::mega` (0 for non-lit meshes or GL backends).
    mega_base_vertex: i32,
    mega_first_index: u32,
}

impl GpuMesh {
    /// The indices of LOD `level` (0 is the full mesh).
    fn range(&self, level: u8) -> std::ops::Range<u32> {
        match level
            .checked_sub(1)
            .and_then(|i| self.lods.get(usize::from(i)))
        {
            Some(l) => l.first..l.first + l.count,
            None => 0..self.index_count,
        }
    }
}

/// A grow-only GPU buffer for per-frame data.
struct Stream {
    buf: wgpu::Buffer,
    cap: u64,
    label: &'static str,
    usage: wgpu::BufferUsages,
}

impl Stream {
    fn new(device: &wgpu::Device, label: &'static str, usage: wgpu::BufferUsages) -> Self {
        let cap = 64 * 1024;
        let usage = usage | wgpu::BufferUsages::COPY_DST;
        Self {
            buf: Self::alloc(device, label, cap, usage),
            cap,
            label,
            usage,
        }
    }

    fn alloc(
        device: &wgpu::Device,
        label: &str,
        size: u64,
        usage: wgpu::BufferUsages,
    ) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage,
            mapped_at_creation: false,
        })
    }

    /// Makes room for `need` bytes, dropping the contents if it grows.
    fn reserve(&mut self, device: &wgpu::Device, need: u64) -> bool {
        if need > self.cap {
            self.cap = need.next_power_of_two();
            self.buf = Self::alloc(device, self.label, self.cap, self.usage);
            return true;
        }
        false
    }

    fn write(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, bytes: &[u8]) {
        self.reserve(device, bytes.len() as u64);
        if !bytes.is_empty() {
            queue.write_buffer(&self.buf, 0, bytes);
        }
    }
}

/// An RGBA8 (sRGB) image read back from the GPU, for screenshots and tests.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Row-major RGBA, 4 bytes per pixel, no padding.
    pub rgba: Vec<u8>,
}

/// Settings in force: the preset clamped to the backend's caps.
#[derive(Copy, Clone, Debug, PartialEq)]
struct Effective {
    cascades: u32,
    shadow_size: u32,
    shadow_distance: f32,
    particles: u32,
    decals: u32,
    bloom: bool,
    fxaa: bool,
    samples: u32,
    lod_distance: f32,
    lod_scale: f32,
    terrain_texture: u32,
    vfx_density: f32,
    /// Placed structures' far version and draw distance (FATE-128).
    far: lod::FarView,
}

/// Size-dependent targets.
struct Targets {
    width: u32,
    height: u32,
    /// Multisampled HDR colour, when MSAA is on.
    hdr_ms: Option<wgpu::TextureView>,
    /// Single-sample HDR colour (the resolve target).
    hdr: wgpu::TextureView,
    /// Second HDR image: the impact-frame pass writes here.
    hdr2: wgpu::TextureView,
    depth: wgpu::TextureView,
    ldr: [wgpu::TextureView; 2],
    /// Bloom chain, half resolution first: (view, width, height).
    bloom: Vec<(wgpu::TextureView, u32, u32)>,
    /// Half-resolution HDR ping-pong pair for gather-based bokeh DoF.
    dof: [wgpu::TextureView; 2],
    /// Quarter-resolution HDR ping-pong pair for volumetric lighting + temporal history.
    volumetric: [wgpu::TextureView; 2],
    /// 1×1 HDR ping-pong pair for temporal auto-exposure adaptation.
    exposure: [wgpu::TextureView; 2],
}

struct ShadowMaps {
    size: u32,
    array: wgpu::TextureView,
    layer_views: Vec<wgpu::TextureView>,
}

struct PartGroup {
    parts: Vec<(MeshId, MaterialId)>,
    /// CPU meshes kept for lazy dent subdivision (`None` once built or freed).
    part_meshes: Vec<Option<MeshData>>,
    /// Per part: its denser copy for dents ([`crate::dent`]), built on first
    /// dent so vehicle registration never stalls the frame (FATE-131).
    dense: Vec<Option<MeshId>>,
    /// Merged meshes and their texture slots.
    merged: Vec<(MeshId, u32)>,
    roughness: f32,
    metallic: f32,
}

/// In-progress incremental GPU upload of a prepared glb (FATE-131): uploads
/// textures and meshes across frames within a time budget on the single-thread
/// web build, so a large model never stalls one frame.
struct GlbUpload {
    tex: Vec<TextureId>,
    mats: Option<(Vec<MaterialId>, MaterialId)>,
    draws: std::collections::BTreeMap<String, Vec<(MeshId, MaterialId)>>,
    node_index: usize,
}

impl GlbUpload {
    fn new() -> Self {
        Self {
            tex: Vec::new(),
            mats: None,
            draws: std::collections::BTreeMap::new(),
            node_index: 0,
        }
    }
}

/// The renderer: a surface (or none, headless), a device and the Phase 1
/// frame graph.
pub struct Renderer {
    surface: Option<wgpu::Surface<'static>>,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    backend: Backend,
    adapter_name: String,
    msaa_cap: u32,
    manual_srgb: bool,
    preset: PresetId,
    eff: Effective,
    layouts: Layouts,
    pipes: Pipelines,
    targets: Targets,
    shadow: ShadowMaps,
    globals: wgpu::Buffer,
    decals_buf: wgpu::Buffer,
    scene_bind: wgpu::BindGroup,
    probe_texture: ProbeTexture,
    /// Panel dents (FATE-31): a header (radius, max push) and the frame's
    /// dent slots, written each frame.
    dent_buf: wgpu::Buffer,
    dent_bind: wgpu::BindGroup,
    light_bufs: Vec<wgpu::Buffer>,
    light_binds: Vec<wgpu::BindGroup>,
    post_bufs: Vec<wgpu::Buffer>,
    linear_clamp: wgpu::Sampler,
    material_sampler: wgpu::Sampler,
    shadow_sampler: wgpu::Sampler,
    /// Texture bind groups by slot: 0 is white, n is texture n − 1.
    textures: Vec<wgpu::BindGroup>,
    terrain_bind: Option<wgpu::BindGroup>,
    /// The water parameters (FATE-137).
    water_bind: wgpu::BindGroup,
    /// Web: terrain layers still being built a band at a time (FATE-124).
    terrain_job: Option<TerrainJob>,
    /// The flat layers being filled, and how many are.
    #[cfg(target_arch = "wasm32")]
    terrain_flat: Option<(wgpu::Texture, u32)>,
    terrain_params: wgpu::Buffer,
    meshes: Vec<Option<GpuMesh>>,
    materials: Vec<MaterialDesc>,
    sodium_materials: Vec<MaterialId>,
    groups: Vec<PartGroup>,
    /// GPU-retained static instance groups (foliage, scatter, props, landmarks).
    retained_groups: Vec<Option<cull::RetainedGroup>>,
    /// GPU-driven culler (`None` on WebGL2 or adapters without indirect first instance).
    culler: Option<cull::GpuCuller>,
    /// Dent meshes by the mesh they were split from, with how many part
    /// groups use each: vehicles drawn from the same model share them.
    dense_of: std::collections::HashMap<MeshId, (MeshId, u32)>,
    /// The LOD each draw had last frame, for the hysteresis.
    lod_memory: lod::LodMemory,
    /// The farthest shadow cascade as last drawn (FATE-128 noon perf).
    far_shadow: Option<crate::cascades::FarCache>,
    /// Renderer time at the last frame, s: how far LOD fades move.
    lod_time: f32,
    /// Whether models switch LODs (off for before-and-after captures).
    model_lods: bool,
    /// Whether placed structures switch to their far version and stop at
    /// the preset's draw distance (FATE-128; off for before-and-after).
    far_structures: bool,
    /// In-progress sliced glb uploads by asset key (FATE-131).
    glb_uploads: std::collections::BTreeMap<String, GlbUpload>,
    post_effects: Vec<wgpu::RenderPipeline>,
    instances: Stream,
    /// Tread instances (FATE-135), apart from the lit stream.
    tread_instances: Stream,
    terrain_instances: Stream,
    water_instances: Stream,
    /// Ground decal instances (FATE-161).
    ground_decal_instances: Stream,
    /// Reusable staging buffer for batched per-frame uniform and instance uploads.
    frame_staging: Stream,
    staging_cpu: Vec<u8>,
    /// Reusable per-frame instance scratch buffers (avoids heap churn).
    dent_scratch: Vec<[f32; 4]>,
    inst_scratch: Vec<crate::InstanceRaw>,
    tinst_scratch: Vec<crate::TerrainInstanceRaw>,
    trinst_scratch: Vec<crate::TreadInstanceRaw>,
    winst_scratch: Vec<crate::TerrainInstanceRaw>,
    rects: Stream,
    particle_bufs: [Stream; 2],
    pools: [ParticlePool; 2],
    feed: FeedMode,
    decal_set: DecalSet,
    timer: Option<GpuTimer>,
    vfx: Vec<vfx::GpuEffect>,
    /// The meteor-strike's generated textures, made once (FATE-37).
    vfx_textures: std::collections::HashMap<crate::vfx::meteor::MeteorTexture, wgpu::TextureView>,
    /// The VFX prewarm's progress.
    vfx_warm: vfx::VfxWarm,
    vfx_layout: wgpu::BindGroupLayout,
    vfx_uniforms: Stream,
    impact: Option<vfx::ImpactGpu>,
    ui: Option<ui::UiPainter>,
    time: f32,
    /// The wind (FATE-128 motion).
    wind: crate::wind::WindState,
    /// Foliage pressed by vehicles (FATE-128 motion).
    press: crate::press::PressState,
    /// The sky's clouds (FATE-128).
    sky: crate::sky::SkyState,
    last_dt: f32,
    exposure_idx: usize,
    exposure_ready: bool,
    volumetric_idx: usize,
    volumetric_ready: bool,
    stats: RenderStats,
    /// Scene lighting, read every frame.
    pub lighting: Lighting,
    /// The weather over the lighting (FATE-160), read every frame; clear
    /// by default.
    pub weather: crate::WeatherLook,
    /// Post-processing frame graph configuration (bloom, quality tier, etc.).
    pub post: PostConfig,
    /// Cinema camera optics controller (mode presets, thin-lens CoC, focus spring).
    pub optics: OpticsController,
    /// Automatic GPU-timed quality tier governor.
    governor: QualityGovernor,
}

fn map_backend(b: wgpu::Backend) -> Backend {
    match b {
        wgpu::Backend::BrowserWebGpu => Backend::WebGpu,
        wgpu::Backend::Vulkan => Backend::Vulkan,
        wgpu::Backend::Metal => Backend::Metal,
        wgpu::Backend::Dx12 => Backend::Dx12,
        _ if cfg!(target_arch = "wasm32") => Backend::WebGl2,
        _ => Backend::Gl,
    }
}

async fn make_instance(pref: BackendPreference) -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
    if pref == BackendPreference::Gl {
        desc.backends = wgpu::Backends::GL;
    }
    if cfg!(target_arch = "wasm32") && pref == BackendPreference::Auto {
        desc.backends = wgpu::Backends::BROWSER_WEBGPU | wgpu::Backends::GL;
        // WebGPU must be detected before the instance exists; without it,
        // wgpu builds the WebGL2 instance instead.
        return wgpu::util::new_instance_with_webgpu_detection(desc).await;
    }
    wgpu::Instance::new(desc)
}

fn pick_hdr(adapter: &wgpu::Adapter) -> wgpu::TextureFormat {
    let f = wgpu::TextureFormat::Rgba16Float;
    let feat = adapter.get_texture_format_features(f);
    if feat
        .allowed_usages
        .contains(wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING)
        && feat
            .flags
            .contains(wgpu::TextureFormatFeatureFlags::FILTERABLE)
    {
        f
    } else {
        tracing::warn!("Rgba16Float is not renderable here; HDR falls back to Rgba8Unorm");
        LDR
    }
}

fn effective(
    p: &GraphicsPreset,
    t: &GraphicsTable,
    backend: Backend,
    msaa_cap: u32,
    hdr_ms: bool,
) -> Effective {
    let gl = backend.is_gl();
    Effective {
        cascades: if gl {
            p.cascades.min(t.webgl2_max_cascades)
        } else {
            p.cascades
        },
        shadow_size: p.shadow_size,
        shadow_distance: p.shadow_distance,
        particles: if gl {
            p.particles.min(t.webgl2_max_particles)
        } else {
            p.particles
        },
        decals: p.decals.min(MAX_DECALS),
        bloom: p.bloom,
        fxaa: p.fxaa,
        samples: if gl || !hdr_ms {
            1
        } else {
            p.msaa.min(msaa_cap).max(1)
        },
        lod_distance: p.part_lod_distance,
        lod_scale: p.lod_distance_scale,
        terrain_texture: p.terrain_texture,
        vfx_density: p.vfx_density,
        far: lod::FarView {
            far_m: p.structure_far_m,
            draw_m: p.structure_draw_m,
            fade: t.structure_fade,
        },
    }
}

impl Renderer {
    /// Creates a renderer drawing into `target`: a winit window
    /// (`Arc<Window>`) natively, or `SurfaceTarget::Canvas` in a browser.
    pub async fn new(
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        cfg: RenderConfig,
    ) -> Result<Self, RenderError> {
        let instance = make_instance(cfg.backend).await;
        let surface = instance.create_surface(target)?;
        Self::build(instance, Some(surface), cfg).await
    }

    /// A renderer with no window: frames render offscreen and are read back
    /// with [`Renderer::capture`]. Used by screenshot and capture tools.
    pub async fn headless(cfg: RenderConfig) -> Result<Self, RenderError> {
        let instance = make_instance(cfg.backend).await;
        Self::build(instance, None, cfg).await
    }

    async fn build(
        instance: wgpu::Instance,
        surface: Option<wgpu::Surface<'static>>,
        cfg: RenderConfig,
    ) -> Result<Self, RenderError> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: surface.as_ref(),
                apply_limit_buckets: false,
            })
            .await?;
        let info = adapter.get_info();
        let backend = map_backend(info.backend);
        let limits = if backend.is_gl() {
            wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits())
        } else {
            wgpu::Limits::default().using_resolution(adapter.limits())
        };
        let timing = adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        let indirect_first = !backend.is_gl()
            && adapter
                .features()
                .contains(wgpu::Features::INDIRECT_FIRST_INSTANCE);
        let multi_draw_indirect =
            indirect_first && matches!(backend, Backend::Metal | Backend::Vulkan | Backend::Dx12);
        let mut required_features = wgpu::Features::empty();
        if timing {
            required_features |= wgpu::Features::TIMESTAMP_QUERY;
        }
        if indirect_first {
            required_features |= wgpu::Features::INDIRECT_FIRST_INSTANCE;
        }
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("fate"),
                required_features,
                required_limits: limits,
                ..Default::default()
            })
            .await?;

        let (w, h) = (cfg.width.max(1), cfg.height.max(1));
        let present_mode = if cfg.vsync {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        let config = match &surface {
            Some(s) => {
                let caps = s.get_capabilities(&adapter);
                let format = caps
                    .formats
                    .iter()
                    .copied()
                    .find(|f| f.has_srgb_suffix())
                    .unwrap_or(caps.formats[0]);
                let c = wgpu::SurfaceConfiguration {
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    format,
                    width: w,
                    height: h,
                    present_mode,
                    desired_maximum_frame_latency: 2,
                    alpha_mode: caps.alpha_modes[0],
                    view_formats: vec![],
                    ..s.get_default_config(&adapter, w, h)
                        .expect("surface is supported by the adapter it was matched with")
                };
                s.configure(&device, &c);
                c
            }
            None => wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                width: w,
                height: h,
                present_mode,
                desired_maximum_frame_latency: 2,
                alpha_mode: wgpu::CompositeAlphaMode::Auto,
                view_formats: vec![],
                color_space: wgpu::SurfaceColorSpace::Auto,
            },
        };
        let manual_srgb = !config.format.has_srgb_suffix();
        let hdr = pick_hdr(&adapter);
        let hdr_ms = adapter
            .get_texture_format_features(hdr)
            .flags
            .sample_count_supported(4);
        let table = GraphicsTable::builtin();
        let msaa_cap = cfg.msaa;
        let eff = effective(table.preset(cfg.preset), table, backend, msaa_cap, hdr_ms);
        let feed = if backend.is_gl() {
            FeedMode::Cpu
        } else {
            FeedMode::Gpu
        };
        tracing::info!(
            backend = backend.name(),
            adapter = %info.name,
            format = ?config.format,
            ?hdr,
            samples = eff.samples,
            preset = cfg.preset.name(),
            timing,
            "renderer ready"
        );

        let layouts = Layouts::new(&device);
        let pipes = Pipelines::new(
            &device,
            &layouts,
            Formats {
                hdr,
                surface: config.format,
                samples: eff.samples,
            },
        );
        let uniform = |label, size: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let globals = uniform("globals", std::mem::size_of::<Globals>());
        let decals_buf = uniform(
            "decals",
            std::mem::size_of::<DecalRaw>() * MAX_DECALS as usize,
        );
        // One per cascade, and one for a far cascade map being drawn: its
        // light matrix, then the wind (FATE-128) so foliage shadows sway with
        // the foliage.
        let light_bufs: Vec<wgpu::Buffer> = (0..5).map(|_| uniform("light", 112)).collect();
        let water_buf = uniform("water", std::mem::size_of::<WaterParamsRaw>());
        queue.write_buffer(
            &water_buf,
            0,
            bytemuck::bytes_of(&WaterParamsRaw::from_params(
                fate_world::water::WaterParams::builtin(),
            )),
        );
        let water_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("water"),
            layout: &layouts.water,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: water_buf.as_entire_binding(),
            }],
        });
        let light_binds = light_bufs
            .iter()
            .map(|b| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("light"),
                    layout: &layouts.light,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: b.as_entire_binding(),
                    }],
                })
            })
            .collect();
        let post_bufs = (0..POST_SLOTS).map(|_| uniform("post", 64)).collect();
        let terrain_params = uniform("terrain params", 16 * TERRAIN_LAYERS as usize);
        let linear_clamp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let material_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("material"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let shadow = shadow_maps(&device, eff.shadow_size, eff.cascades);
        let dent_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("dents"),
            size: DENT_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let dent_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("dents"),
            layout: &layouts.dents,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: dent_buf.as_entire_binding(),
            }],
        });
        let probe_texture = ProbeTexture::new(&device, &linear_clamp);
        let scene_bind = scene_bind(
            &device,
            &layouts,
            &globals,
            &decals_buf,
            &shadow,
            &shadow_sampler,
            &probe_texture,
        );
        let targets = targets(&device, w, h, hdr, eff.samples, !backend.is_gl());
        let timer = timing.then(|| GpuTimer::new(&device, &queue));
        let culler =
            indirect_first.then(|| cull::GpuCuller::new(&device, multi_draw_indirect, w, h));
        let vertex = wgpu::BufferUsages::VERTEX;
        let vfx_layout = vfx::bind_layout(&device);
        let vfx_uniforms = Stream::new(&device, "vfx uniforms", wgpu::BufferUsages::UNIFORM);
        let mut r = Self {
            instances: Stream::new(&device, "instances", vertex),
            tread_instances: Stream::new(&device, "tread instances", vertex),
            terrain_instances: Stream::new(&device, "terrain instances", vertex),
            water_instances: Stream::new(&device, "water instances", vertex),
            ground_decal_instances: Stream::new(&device, "ground decal instances", vertex),
            frame_staging: Stream::new(&device, "frame staging", wgpu::BufferUsages::COPY_SRC),
            staging_cpu: Vec::new(),
            dent_scratch: Vec::new(),
            inst_scratch: Vec::new(),
            tinst_scratch: Vec::new(),
            trinst_scratch: Vec::new(),
            winst_scratch: Vec::new(),
            rects: Stream::new(&device, "overlay", vertex),
            particle_bufs: [
                Stream::new(&device, "particles additive", vertex),
                Stream::new(&device, "particles alpha", vertex),
            ],
            pools: [
                ParticlePool::new(eff.particles as usize / 2),
                ParticlePool::new(eff.particles as usize / 2),
            ],
            feed,
            decal_set: DecalSet::new(eff.decals as usize),
            surface,
            adapter,
            device,
            queue,
            config,
            backend,
            adapter_name: info.name,
            msaa_cap,
            manual_srgb,
            preset: cfg.preset,
            eff,
            layouts,
            pipes,
            targets,
            shadow,
            globals,
            decals_buf,
            scene_bind,
            probe_texture,
            dent_buf,
            dent_bind,
            light_bufs,
            light_binds,
            post_bufs,
            linear_clamp,
            material_sampler,
            shadow_sampler,
            textures: Vec::new(),
            terrain_bind: None,
            water_bind,
            terrain_job: None,
            #[cfg(target_arch = "wasm32")]
            terrain_flat: None,
            terrain_params,
            meshes: Vec::new(),
            materials: Vec::new(),
            sodium_materials: Vec::new(),
            groups: Vec::new(),
            retained_groups: Vec::new(),
            culler,
            dense_of: Default::default(),
            lod_memory: Default::default(),
            far_shadow: None,
            lod_time: 0.0,
            model_lods: true,
            far_structures: true,
            glb_uploads: Default::default(),
            post_effects: Vec::new(),
            timer,
            vfx: Vec::new(),
            vfx_textures: Default::default(),
            vfx_warm: Default::default(),
            vfx_layout,
            vfx_uniforms,
            impact: None,
            ui: None,
            time: 0.0,
            wind: crate::wind::WindState::default(),
            press: crate::press::PressState::default(),
            sky: crate::sky::SkyState::default(),
            last_dt: 0.0,
            exposure_idx: 0,
            exposure_ready: false,
            volumetric_idx: 0,
            volumetric_ready: false,
            stats: RenderStats::default(),
            lighting: Lighting::default(),
            weather: crate::WeatherLook::default(),
            post: PostConfig::for_preset(cfg.preset, eff.bloom),
            optics: OpticsController::default(),
            governor: QualityGovernor::new(cfg!(target_arch = "wasm32")),
        };
        let white = r.texture_bind(&TextureData::solid([255; 4]));
        r.textures.push(white);
        Ok(r)
    }

    /// The API in use.
    pub fn backend(&self) -> Backend {
        self.backend
    }

    /// The GPU's name as the driver reports it.
    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    /// MSAA samples per pixel (1 or 4).
    pub fn msaa_samples(&self) -> u32 {
        self.eff.samples
    }

    /// Drawable size in physical pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// The graphics preset in force.
    pub fn preset(&self) -> PresetId {
        self.preset
    }

    /// Active post-processing configuration.
    pub fn post(&self) -> &PostConfig {
        &self.post
    }

    /// Mutable post-processing configuration.
    pub fn post_mut(&mut self) -> &mut PostConfig {
        &mut self.post
    }

    /// Active post-processing quality tier.
    pub fn post_quality(&self) -> PostQuality {
        self.post.quality
    }

    /// Triggers a transient radial chromatic aberration spike (hits, explosions,
    /// wreck state) that decays exponentially over `decay_s` seconds.
    pub fn trigger_ca_spike(&mut self, amount: f32, decay_s: f32) {
        self.post.ca.trigger_spike(amount, decay_s);
    }

    /// Active camera optics controller.
    pub fn optics(&self) -> &OpticsController {
        &self.optics
    }

    /// Mutable access to the camera optics controller.
    pub fn optics_mut(&mut self) -> &mut OpticsController {
        &mut self.optics
    }

    /// Switches camera optics mode with a 0.3 s smooth blend.
    pub fn set_optics_mode(&mut self, mode: OpticsMode) {
        self.optics.set_mode(mode);
    }

    /// Feeds the latest GPU timestamps into the automatic quality governor
    /// when `self.post.auto_quality` is enabled.
    fn update_post_governor(&mut self) {
        if !self.post.auto_quality {
            return;
        }
        let (Some(post_ms), Some(frame_ms)) = (self.stats.post_ms(), self.stats.gpu_frame_ms)
        else {
            return;
        };
        if let Some(next) = self.governor.observe(self.post.quality, post_ms, frame_ms) {
            tracing::info!(
                from = self.post.quality.name(),
                to = next.name(),
                post_ms,
                frame_ms,
                "post quality tier adjusted by GPU governor"
            );
            self.post.set_quality(next);
        }
    }

    /// Shadow cascades in force (the preset, capped on WebGL2).
    pub fn cascades(&self) -> u32 {
        self.eff.cascades
    }

    /// Slots in each particle pool (additive and alpha), after the
    /// backend's cap.
    pub fn particle_pool_size(&self) -> u32 {
        self.eff.particles / 2
    }

    /// How particles reach the GPU on this backend.
    pub fn particle_feed(&self) -> FeedMode {
        self.feed
    }

    /// Whether GPU pass times are measured (timestamp queries).
    pub fn gpu_timing(&self) -> bool {
        self.timer.is_some()
    }

    /// What the last frame cost.
    pub fn stats(&self) -> &RenderStats {
        &self.stats
    }

    /// Seconds of renderer time (the particle clock).
    pub fn time(&self) -> f32 {
        self.time
    }

    /// Resizes the drawable; zero sizes (a minimised window) are ignored.
    pub fn resize(&mut self, w: u32, h: u32) {
        if w == 0 || h == 0 || (w, h) == self.size() {
            return;
        }
        self.config.width = w;
        self.config.height = h;
        if let Some(s) = &self.surface {
            s.configure(&self.device, &self.config);
        }
        self.targets = targets(
            &self.device,
            w,
            h,
            self.pipes.formats.hdr,
            self.eff.samples,
            !self.backend.is_gl(),
        );
        if let Some(c) = &mut self.culler {
            c.resize_hiz(&self.device, w, h);
        }
    }

    /// Switches graphics preset: shadow maps, MSAA, particle pools, decal
    /// slots and terrain texture size follow. Live particles are dropped.
    pub fn set_preset(&mut self, id: PresetId) {
        let table = GraphicsTable::builtin();
        let hdr = self.pipes.formats.hdr;
        let hdr_ms = self
            .adapter
            .get_texture_format_features(hdr)
            .flags
            .sample_count_supported(4);
        let eff = effective(table.preset(id), table, self.backend, self.msaa_cap, hdr_ms);
        self.preset = id;
        self.post = PostConfig::for_preset(id, eff.bloom);
        self.governor.reset();
        if eff == self.eff {
            return;
        }
        let old = std::mem::replace(&mut self.eff, eff);
        if (old.shadow_size, old.cascades) != (eff.shadow_size, eff.cascades) {
            self.shadow = shadow_maps(&self.device, eff.shadow_size, eff.cascades);
            self.scene_bind = scene_bind(
                &self.device,
                &self.layouts,
                &self.globals,
                &self.decals_buf,
                &self.shadow,
                &self.shadow_sampler,
                &self.probe_texture,
            );
        }
        if old.samples != eff.samples {
            self.pipes = Pipelines::new(
                &self.device,
                &self.layouts,
                Formats {
                    samples: eff.samples,
                    ..self.pipes.formats
                },
            );
            let (w, h) = self.size();
            self.targets = targets(&self.device, w, h, hdr, eff.samples, !self.backend.is_gl());
            if let Some(c) = &mut self.culler {
                c.invalidate_hiz();
            }
        }
        if old.particles != eff.particles {
            for p in &mut self.pools {
                p.resize(eff.particles as usize / 2);
            }
        }
        if old.decals != eff.decals {
            self.decal_set.resize(eff.decals as usize);
        }
        if old.terrain_texture != eff.terrain_texture && self.terrain_bind.is_some() {
            self.terrain_bind = None;
            self.terrain_job = None;
            #[cfg(target_arch = "wasm32")]
            {
                self.terrain_flat = None;
            }
            self.ensure_terrain();
        }
    }

    /// Sets the sun: direction towards it and radiance (linear RGB).
    pub fn set_sun(&mut self, dir: Vec3, color: Vec3) {
        self.lighting.sun_dir = dir;
        self.lighting.sun_color = color;
    }

    /// Advances renderer time by `dt` seconds: particles age and move.
    pub fn update(&mut self, dt: f32) {
        let dt = dt.max(0.0);
        self.time += dt;
        self.last_dt = dt;
        self.post.update(dt);
        self.optics.update(dt);
        self.wind.advance(dt);
        let w = self.wind.wind;
        self.sky.advance(w.dir(), w.speed_mps, dt);
    }

    /// Sets the cloud cover (FATE-128 sky), 0 clear to 1 overcast: the open
    /// world sets `SkyParams::BUILTIN`'s cover (the weather state's once it
    /// lands); without a call the sky stays clear. Read when a frame
    /// renders.
    pub fn set_cloud_cover(&mut self, cover: f32) {
        self.sky.cover = cover;
    }

    /// Sets the wind the foliage moves in (FATE-128 motion), from the
    /// weather state; until then `WindParams::BUILTIN`'s default blows.
    pub fn set_wind(&mut self, wind: crate::wind::Wind) {
        self.wind.wind = wind;
    }

    /// The wind the foliage moves in.
    pub fn wind(&self) -> crate::wind::Wind {
        self.wind.wind
    }

    /// This frame's circles pressing the grass and bushes (FATE-128
    /// motion): vehicles' wheels and bodies, in local coordinates. Where
    /// they were stays pressed for a moment and recovers
    /// (`MotionParams::BUILTIN`). Call once a frame, after [`Self::update`].
    pub fn press_foliage(&mut self, circles: &[crate::press::Presser]) {
        self.press.set(circles, self.time);
    }

    /// Turns the vehicles' pressing of the foliage on or off (on by
    /// default), for captures and frame-time comparisons. Read when a frame
    /// renders.
    pub fn set_foliage_press(&mut self, on: bool) {
        self.press.off = !on;
    }

    /// Emits a burst of particles now.
    pub fn emit_particles(&mut self, b: &ParticleBurst) {
        let i = match b.blend {
            Blend::Additive => 0,
            Blend::Alpha => 1,
        };
        self.pools[i].emit(b, self.time);
    }

    /// Drops every live particle.
    pub fn clear_particles(&mut self) {
        for p in &mut self.pools {
            p.clear();
        }
    }

    /// Adds a projected decal; the oldest is replaced when every slot is used.
    pub fn add_decal(&mut self, d: Decal) -> DecalId {
        self.decal_set.add(d)
    }

    /// Moves a decal (for one on a moving part).
    pub fn set_decal_transform(&mut self, id: DecalId, transform: Mat4) {
        self.decal_set.set_transform(id, transform);
    }

    /// Removes a decal.
    pub fn remove_decal(&mut self, id: DecalId) {
        self.decal_set.remove(id);
    }

    /// Removes every decal.
    pub fn clear_decals(&mut self) {
        self.decal_set.clear();
    }

    fn texture_bind(&self, t: &TextureData) -> wgpu::BindGroup {
        self.texture_bind_mips(t, &mip_chain(t))
    }

    /// [`Self::texture_bind`] with the mip chain already built (FATE-131:
    /// on a job, off the frame).
    fn texture_bind_mips(&self, t: &TextureData, mips: &[Vec<u8>]) -> wgpu::BindGroup {
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("material texture"),
            size: wgpu::Extent3d {
                width: t.width,
                height: t.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: mips.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: if t.srgb {
                wgpu::TextureFormat::Rgba8UnormSrgb
            } else {
                wgpu::TextureFormat::Rgba8Unorm
            },
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2),
        });
        let (mut w, mut h) = (t.width, t.height);
        for (level, data) in mips.iter().enumerate() {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * w),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            (w, h) = ((w / 2).max(1), (h / 2).max(1));
        }
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("material texture"),
            layout: &self.layouts.material,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.material_sampler),
                },
            ],
        })
    }

    /// Uploads a texture (mipmapped) for [`MaterialDesc::texture`].
    pub fn upload_texture(&mut self, t: &TextureData) -> TextureId {
        let _span = fate_core::prof::span("render upload texture");
        let b = self.texture_bind(t);
        self.textures.push(b);
        TextureId(self.textures.len() as u32 - 2)
    }

    /// [`Self::upload_texture`] with its mip chain ([`crate::textures::mip_chain`])
    /// built beforehand, for example on a job.
    pub fn upload_texture_mips(&mut self, t: &TextureData, mips: &[Vec<u8>]) -> TextureId {
        let _span = fate_core::prof::span("render upload texture");
        let b = self.texture_bind_mips(t, mips);
        self.textures.push(b);
        TextureId(self.textures.len() as u32 - 2)
    }

    /// Generates the terrain texture array on first use.
    /// Fills the web's flat terrain layers ahead of the first terrain mesh,
    /// a layer at a time until `slice` is over (FATE-65: all at once they
    /// took 11 ms of a frame); true once they are filled.
    #[cfg(target_arch = "wasm32")]
    pub fn prepare_terrain(&mut self, slice: &fate_core::Slice) -> bool {
        if self.terrain_bind.is_some() {
            return true;
        }
        let size = self.eff.terrain_texture;
        let (tex, mut layer) = self
            .terrain_flat
            .take()
            .unwrap_or_else(|| (self.terrain_texture(size), 0));
        while layer < TERRAIN_LAYERS {
            self.write_terrain_layer_flat(&tex, layer, terrain_layer_material(layer), size);
            layer += 1;
            if slice.over() {
                break;
            }
        }
        self.terrain_flat = Some((tex, layer));
        layer == TERRAIN_LAYERS
    }

    fn ensure_terrain(&mut self) {
        if self.terrain_bind.is_some() {
            return;
        }
        let size = self.eff.terrain_texture;
        #[cfg(target_arch = "wasm32")]
        while !self.prepare_terrain(&fate_core::Slice::WHOLE) {}
        #[cfg(target_arch = "wasm32")]
        let Some((tex, _)) = self.terrain_flat.take() else {
            return;
        };
        #[cfg(not(target_arch = "wasm32"))]
        let tex = self.terrain_texture(size);
        // Natively the layers are built at once. On the web, building them
        // took 2.4 s before the first frame (FATE-124): each layer starts as
        // its material's flat colour and the detail is built a band of rows
        // per frame ([`Self::pump_terrain_detail`]), with the same pixels.
        #[cfg(not(target_arch = "wasm32"))]
        for layer in 0..TERRAIN_LAYERS {
            let m = terrain_layer_material(layer);
            self.write_terrain_layer(&tex, layer, &crate::textures::terrain_layer(m, size));
        }
        // The detail goes into a second array that nothing draws from yet,
        // swapped in when every layer is done: writing into the array the GPU
        // was sampling stalled the page about a second per layer.
        #[cfg(target_arch = "wasm32")]
        {
            self.terrain_job = Some(TerrainJob {
                tex: self.terrain_texture(size),
                size,
                layer: 0,
                levels: vec![Vec::new()],
                written: None,
            });
        }
        // Tile sizes and roughness per material, and how it takes rain
        // (FATE-160): how readily puddles pool on it, and how much darker
        // it turns wet.
        let mut params = [[0f32; 4]; TERRAIN_LAYERS as usize];
        for (i, p) in params.iter_mut().enumerate() {
            let m = Material::ALL.get(i).copied().unwrap_or(Material::Dirt);
            *p = match m {
                Material::Asphalt | Material::Concrete => [3.0, 0.75, 1.0, 0.45],
                Material::Rock | Material::OreIron | Material::OreCopper => [6.0, 0.8, 0.35, 0.3],
                Material::Grass => [4.0, 0.95, 0.0, 0.25],
                Material::Mud | Material::LithiumBrine => [4.0, 0.55, 0.8, 0.35],
                Material::Sand | Material::SilicaSand => [5.0, 0.92, 0.05, 0.4],
                _ => [5.0, 0.92, 0.5, 0.4],
            };
        }
        self.queue
            .write_buffer(&self.terrain_params, 0, bytemuck::cast_slice(&params));
        self.terrain_bind = Some(self.terrain_bind_group(&tex));
    }

    /// An empty terrain layer array of `size` texels with a full mip chain.
    fn terrain_texture(&self, size: u32) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("terrain layers"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: TERRAIN_LAYERS,
            },
            mip_level_count: size.ilog2() + 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2Array),
        })
    }

    /// The terrain bind group for layer array `tex`.
    fn terrain_bind_group(&self, tex: &wgpu::Texture) -> wgpu::BindGroup {
        let view = tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("terrain"),
            layout: &self.layouts.terrain,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.material_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.terrain_params.as_entire_binding(),
                },
            ],
        })
    }

    /// Writes layer `layer` of the terrain array with `t` and its mip chain.
    #[cfg(not(target_arch = "wasm32"))]
    fn write_terrain_layer(&self, tex: &wgpu::Texture, layer: u32, t: &TextureData) {
        let levels = mip_chain(t);
        for level in 0..levels.len() as u32 {
            self.write_terrain_level(tex, layer, t.width, level, &levels);
        }
    }

    /// Writes layer `layer` as `m`'s flat colour at every mip level: the
    /// web's stand-in until the detail is built (no mip filtering needed).
    #[cfg(target_arch = "wasm32")]
    fn write_terrain_layer_flat(&self, tex: &wgpu::Texture, layer: u32, m: Material, size: u32) {
        let px = crate::textures::terrain_layer_flat(m, 1).rgba;
        let mut s = size;
        let mut level = 0;
        loop {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: tex,
                    mip_level: level,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &px.repeat((s * s) as usize),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * s),
                    rows_per_image: Some(s),
                },
                wgpu::Extent3d {
                    width: s,
                    height: s,
                    depth_or_array_layers: 1,
                },
            );
            if s == 1 {
                break;
            }
            s /= 2;
            level += 1;
        }
    }

    /// Builds the terrain layers' detail for up to `budget_ms` on `clock`
    /// (web, FATE-124): a layer's rows, then each of its mip levels, a few
    /// rows at a time; the layer's levels are written once all are built, and
    /// the finished array is swapped in after the last layer. Returns true
    /// once nothing is left (always true natively).
    pub fn pump_terrain_detail(&mut self, clock: fn() -> f64, budget_ms: f64) -> bool {
        let Some(mut job) = self.terrain_job.take() else {
            return true;
        };
        let t0 = clock();
        let size = job.size;
        let mip_count = size.ilog2() as usize + 1;
        while job.layer < TERRAIN_LAYERS && clock() - t0 < budget_ms {
            if let Some(level) = job.written {
                self.write_terrain_level(&job.tex, job.layer, size, level, &job.levels);
                if level as usize + 1 < mip_count {
                    job.written = Some(level + 1);
                } else {
                    job.written = None;
                    job.levels = vec![Vec::new()];
                    job.layer += 1;
                }
                continue;
            }
            let level = job.levels.len() - 1;
            let w = (size >> level).max(1);
            let done_rows = (job.levels[level].len() / (w as usize * 4)) as u32;
            // A few rows at a time keeps the clock reads cheap.
            let end = (done_rows + 4).min(w);
            if level == 0 {
                let m = terrain_layer_material(job.layer);
                crate::textures::terrain_layer_rows(m, size, done_rows..end, &mut job.levels[0]);
            } else {
                let (above, this) = job.levels.split_at_mut(level);
                let src_w = (size >> (level - 1)).max(1);
                crate::textures::mip_rows(
                    &above[level - 1],
                    src_w,
                    src_w,
                    true,
                    done_rows..end,
                    &mut this[0],
                );
            }
            if end < w {
                continue;
            }
            if job.levels.len() < mip_count {
                job.levels.push(Vec::new());
                continue;
            }
            // Every level of this layer is built: write them, one a step.
            job.written = Some(0);
        }
        if job.layer < TERRAIN_LAYERS {
            self.terrain_job = Some(job);
            false
        } else {
            self.terrain_bind = Some(self.terrain_bind_group(&job.tex));
            true
        }
    }

    /// Writes mip `level` of layer `layer` from `levels` (level 0 is `size`
    /// texels).
    fn write_terrain_level(
        &self,
        tex: &wgpu::Texture,
        layer: u32,
        size: u32,
        level: u32,
        levels: &[Vec<u8>],
    ) {
        let s = (size >> level).max(1);
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: level,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &levels[level as usize],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * s),
                rows_per_image: Some(s),
            },
            wgpu::Extent3d {
                width: s,
                height: s,
                depth_or_array_layers: 1,
            },
        );
    }

    fn insert_mesh(&mut self, gpu: GpuMesh) -> MeshId {
        if let Some(i) = self.meshes.iter().position(Option::is_none) {
            self.meshes[i] = Some(gpu);
            MeshId(i as u32)
        } else {
            self.meshes.push(Some(gpu));
            MeshId(self.meshes.len() as u32 - 1)
        }
    }

    fn buffers(&self, verts: &[u8], indices: &[u32]) -> (wgpu::Buffer, wgpu::Buffer) {
        let v = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mesh vertices"),
                contents: verts,
                usage: wgpu::BufferUsages::VERTEX,
            });
        let i = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mesh indices"),
                contents: bytemuck::cast_slice(indices),
                usage: wgpu::BufferUsages::INDEX,
            });
        (v, i)
    }

    fn upload_lit(
        &mut self,
        m: &MeshData,
        colors: Option<&[[u8; 4]]>,
        double_sided: bool,
    ) -> MeshId {
        let verts: Vec<Vertex> = (0..m.positions.len())
            .map(|i| Vertex {
                pos: m.positions[i],
                normal: m.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]),
                uv: m.uvs.get(i).copied().unwrap_or([0.0, 0.0]),
                color: colors.and_then(|c| c.get(i).copied()).unwrap_or([255; 4]),
            })
            .collect();
        let mut all = m.indices.clone();
        let lods = m
            .lods
            .iter()
            .map(|l| {
                let first = all.len() as u32;
                all.extend_from_slice(&l.indices);
                lod::LodRange {
                    first,
                    count: l.indices.len() as u32,
                    distance_m: l.distance_m,
                    deviation_m: l.deviation_m,
                    far: l.far,
                }
            })
            .collect();
        let (vertices, indices) = self.buffers(bytemuck::cast_slice(&verts), &all);
        let (mega_base_vertex, mega_first_index) = match &mut self.culler {
            Some(c) => {
                c.mark_meshes_dirty();
                c.mega.push(&self.device, &self.queue, &verts, &all)
            }
            None => (0, 0),
        };
        let (centre, radius) = crate::culling::bounding_sphere(&m.positions);
        let (min, max) = m.positions.iter().fold(
            (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
            |(lo, hi), p| (lo.min(Vec3::from(*p)), hi.max(Vec3::from(*p))),
        );
        self.insert_mesh(GpuMesh {
            vertices,
            indices,
            index_count: m.indices.len() as u32,
            lods,
            kind: MeshKind::Lit { double_sided },
            centre,
            radius,
            min,
            max,
            mega_base_vertex,
            mega_first_index,
        })
    }

    /// Uploads a mesh. The handle stays valid until [`Renderer::remove_mesh`].
    pub fn upload_mesh(&mut self, m: &MeshData) -> MeshId {
        self.upload_lit(m, None, false)
    }

    /// Uploads a mesh drawn from both sides (glTF `doubleSided`).
    pub fn upload_mesh_double_sided(&mut self, m: &MeshData) -> MeshId {
        self.upload_lit(m, None, true)
    }

    /// Uploads a terrain chunk mesh with its blend data (FATE-27
    /// [`MeshData::blend`]); a mesh without blend data shows dirt.
    pub fn upload_terrain_mesh(&mut self, m: &MeshData) -> MeshId {
        self.ensure_terrain();
        let dirt = Material::Dirt as u8;
        let verts: Vec<TerrainVertex> = (0..m.positions.len())
            .map(|i| TerrainVertex {
                pos: m.positions[i],
                normal: m.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]),
                blend: m
                    .blend
                    .as_ref()
                    .and_then(|b| b.get(i).copied())
                    .unwrap_or([dirt, dirt, 0, 0]),
            })
            .collect();
        // A coarser level for far away (FATE-128 noon perf), after the full
        // indices in the same buffer.
        let mut all = m.indices.clone();
        let lods = m
            .lods
            .iter()
            .map(|l| {
                let first = all.len() as u32;
                all.extend_from_slice(&l.indices);
                lod::LodRange {
                    first,
                    count: l.indices.len() as u32,
                    distance_m: l.distance_m,
                    deviation_m: l.deviation_m,
                    far: false,
                }
            })
            .collect();
        let (vertices, indices) = self.buffers(bytemuck::cast_slice(&verts), &all);
        let (centre, radius) = crate::culling::bounding_sphere(&m.positions);
        self.insert_mesh(GpuMesh {
            vertices,
            indices,
            index_count: m.indices.len() as u32,
            lods,
            kind: MeshKind::Terrain,
            centre,
            radius,
            min: Vec3::ZERO,
            max: Vec3::ZERO,
            mega_base_vertex: 0,
            mega_first_index: 0,
        })
    }

    /// Uploads a chunk's water surface (FATE-137), drawn with
    /// [`crate::Frame::draw_water`].
    pub fn upload_water_mesh(&mut self, m: &fate_world::water::WaterMesh) -> MeshId {
        let verts: Vec<WaterVertex> = (0..m.positions.len())
            .map(|i| WaterVertex {
                pos: m.positions[i],
                depth: m.depth[i],
                flow: m.flow[i],
                kind: f32::from(m.kind[i]),
                slope: m.slope.get(i).copied().unwrap_or(0.0),
            })
            .collect();
        let (vertices, indices) = self.buffers(bytemuck::cast_slice(&verts), &m.indices);
        let (centre, radius) = crate::culling::bounding_sphere(&m.positions);
        self.insert_mesh(GpuMesh {
            vertices,
            indices,
            index_count: m.indices.len() as u32,
            lods: Vec::new(),
            kind: MeshKind::Water,
            centre,
            // The waves lift the surface a little above its mesh.
            radius: radius + 1.0,
            min: Vec3::ZERO,
            max: Vec3::ZERO,
            mega_base_vertex: 0,
            mega_first_index: 0,
        })
    }

    /// Frees a mesh; its id may be reused by a later upload.
    pub fn remove_mesh(&mut self, id: MeshId) {
        if let Some(slot) = self.meshes.get_mut(id.0 as usize) {
            *slot = None;
        }
        if let Some(c) = &mut self.culler {
            c.mark_meshes_dirty();
        }
        // Its dent mesh goes too, so a new mesh in the slot builds its own.
        if let Some((d, _)) = self.dense_of.remove(&id)
            && d != id
            && let Some(slot) = self.meshes.get_mut(d.0 as usize)
        {
            *slot = None;
        }
    }

    /// Turns model LODs off or on (on by default): off draws every mesh in
    /// full at any distance, for before-and-after captures.
    pub fn set_model_lods(&mut self, on: bool) {
        self.model_lods = on;
    }

    /// Turns placed structures' far versions and draw distance off or on
    /// (FATE-128; on by default): off draws them at their usual levels at
    /// any distance, for before-and-after captures.
    pub fn set_far_structures(&mut self, on: bool) {
        self.far_structures = on;
    }

    /// Turns GPU-driven culling and indirect drawing on or off (on by default
    /// when the backend supports compute + indirect first instance).
    pub fn set_gpu_culling(&mut self, on: bool) {
        if let Some(c) = &mut self.culler
            && c.enabled != on
        {
            c.enabled = on;
            c.invalidate_hiz();
        }
    }

    /// Turns previous-frame Hi-Z occlusion culling on or off (on by default
    /// when GPU culling is active).
    pub fn set_hiz_culling(&mut self, on: bool) {
        if let Some(c) = &mut self.culler {
            c.hiz_enabled = on;
            if !on {
                c.invalidate_hiz();
            }
        }
    }

    /// Resets the previous-frame Hi-Z history (call on camera teleport/cut).
    pub fn reset_hiz(&mut self) {
        if let Some(c) = &mut self.culler {
            c.invalidate_hiz();
        }
    }

    /// Whether GPU-driven culling is currently active.
    pub fn gpu_culling(&self) -> bool {
        self.culler.as_ref().is_some_and(|c| c.enabled)
    }

    /// Whether desktop `multi_draw_indexed_indirect` is available.
    pub fn multi_draw_indirect(&self) -> bool {
        self.culler
            .as_ref()
            .is_some_and(|c| c.enabled && c.multi_draw_indirect)
    }

    /// Uploads a static group of lit instances (foliage, scatter, roadside
    /// props, landmark parts) retained in GPU memory for O(1) per-frame
    /// submission via [`Frame::draw_instance_group`].
    pub fn upload_instance_group(
        &mut self,
        instances: &[crate::StaticInstance],
    ) -> crate::InstanceGroupId {
        let g = cull::RetainedGroup {
            instances: instances.to_vec(),
        };
        let id = if let Some(i) = self.retained_groups.iter().position(Option::is_none) {
            self.retained_groups[i] = Some(g);
            crate::InstanceGroupId(i as u32)
        } else {
            self.retained_groups.push(Some(g));
            crate::InstanceGroupId(self.retained_groups.len() as u32 - 1)
        };
        if let Some(c) = &mut self.culler {
            c.mark_static_dirty();
        }
        id
    }

    /// Replaces the instances in an existing static instance group.
    pub fn update_instance_group(
        &mut self,
        id: crate::InstanceGroupId,
        instances: &[crate::StaticInstance],
    ) {
        if let Some(slot) = self.retained_groups.get_mut(id.0 as usize) {
            *slot = Some(cull::RetainedGroup {
                instances: instances.to_vec(),
            });
            if let Some(c) = &mut self.culler {
                c.mark_static_dirty();
            }
        }
    }

    /// Removes a static instance group; its handle may be reused.
    pub fn remove_instance_group(&mut self, id: crate::InstanceGroupId) {
        if let Some(slot) = self.retained_groups.get_mut(id.0 as usize) {
            *slot = None;
            if let Some(c) = &mut self.culler {
                c.mark_static_dirty();
            }
        }
    }

    /// Registers a material.
    pub fn upload_material(&mut self, m: &MaterialDesc) -> MaterialId {
        self.materials.push(*m);
        MaterialId(self.materials.len() as u32 - 1)
    }

    /// The description material `id` was registered with, to make a
    /// variant of it (a vehicle's finish, FATE-98).
    pub fn material(&self, id: MaterialId) -> Option<MaterialDesc> {
        self.materials.get(id.0 as usize).copied()
    }

    /// Loads a glb's drawable nodes: uploads its textures, materials and
    /// meshes, and returns each node's `(mesh, material)` draws by name, in
    /// node space.
    pub fn upload_glb(
        &mut self,
        model: &crate::GlbModel,
    ) -> std::collections::BTreeMap<String, Vec<(MeshId, MaterialId)>> {
        let mips: Vec<Vec<Vec<u8>>> = model.textures.iter().map(mip_chain).collect();
        self.upload_glb_prepared(model, &mips)
    }

    /// [`Self::upload_glb`] with each texture's mip chain built beforehand
    /// (`mips[i]` for `model.textures[i]`), so the frame only copies.
    pub fn upload_glb_prepared(
        &mut self,
        model: &crate::GlbModel,
        mips: &[Vec<Vec<u8>>],
    ) -> std::collections::BTreeMap<String, Vec<(MeshId, MaterialId)>> {
        let mut up = GlbUpload::new();
        self.step_glb_upload(&mut up, model, mips, || 0.0, f64::INFINITY);
        up.draws
    }

    /// Incrementally uploads a prepared glb keyed by `key` for up to
    /// `budget_ms` on `clock` (FATE-131). Returns `Some(draws)` once all
    /// textures, materials and meshes are uploaded; `None` while work
    /// remains (leaving the model in primer grey until ready).
    pub fn upload_glb_budgeted(
        &mut self,
        key: &str,
        model: &crate::GlbModel,
        mips: &[Vec<Vec<u8>>],
        clock: fn() -> f64,
        budget_ms: f64,
    ) -> Option<std::collections::BTreeMap<String, Vec<(MeshId, MaterialId)>>> {
        if budget_ms <= 0.0 {
            return None;
        }
        let mut up = self.glb_uploads.remove(key).unwrap_or_else(GlbUpload::new);
        if self.step_glb_upload(&mut up, model, mips, clock, budget_ms) {
            Some(up.draws)
        } else {
            self.glb_uploads.insert(key.to_string(), up);
            None
        }
    }

    fn step_glb_upload(
        &mut self,
        up: &mut GlbUpload,
        model: &crate::GlbModel,
        mips: &[Vec<Vec<u8>>],
        clock: fn() -> f64,
        budget_ms: f64,
    ) -> bool {
        let _span = fate_core::prof::span("render upload glb");
        let t0 = clock();
        while up.tex.len() < model.textures.len() {
            let i = up.tex.len();
            let id = self.upload_texture_mips(&model.textures[i], &mips[i]);
            up.tex.push(id);
            if clock() - t0 >= budget_ms {
                return false;
            }
        }
        if up.mats.is_none() {
            let mats: Vec<MaterialId> = model
                .materials
                .iter()
                .map(|m| {
                    let mut d = m.desc;
                    d.texture = m.texture.and_then(|i| up.tex.get(i).copied());
                    let id = self.upload_material(&d);
                    if d.emissive != [0.0; 3] && crate::day_night::sodium_material(&m.name) {
                        self.sodium_materials.push(id);
                    }
                    id
                })
                .collect();
            let fallback = self.upload_material(&MaterialDesc::default());
            up.mats = Some((mats, fallback));
        }
        let (mats, fallback) = up.mats.as_ref().expect("mats");
        let total = model.nodes.len();
        for (name, node) in model.nodes.iter().skip(up.node_index) {
            let draws = node
                .primitives
                .iter()
                .map(|(mesh, mat)| {
                    (
                        self.upload_mesh_double_sided(mesh),
                        mat.and_then(|i| mats.get(i).copied()).unwrap_or(*fallback),
                    )
                })
                .collect();
            up.draws.insert(name.clone(), draws);
            up.node_index += 1;
            if up.node_index < total && clock() - t0 >= budget_ms {
                return false;
            }
        }
        true
    }

    /// Registers a vehicle's parts for instanced drawing and distance LOD.
    /// `parts` gives each part's mesh (also as CPU data, to build the merged
    /// mesh), material, and rest pose relative to the vehicle root.
    pub fn register_part_group(
        &mut self,
        parts: &[(MeshId, &MeshData, MaterialId, Mat4)],
    ) -> PartGroupId {
        let inputs: Vec<lod::MergeInput<'_>> = parts
            .iter()
            .map(|(_, mesh, mat, local)| {
                let m = self
                    .materials
                    .get(mat.0 as usize)
                    .copied()
                    .unwrap_or_default();
                lod::MergeInput {
                    mesh,
                    local: *local,
                    albedo: m.base_color,
                    texture: m.texture.map_or(0, |t| t.0 + 1),
                }
            })
            .collect();
        let merged: Vec<lod::Merged> = lod::merge(&inputs);
        let n = parts.len().max(1) as f32;
        let (rough, metal) = parts.iter().fold((0.0, 0.0), |(r, m), (_, _, mat, _)| {
            let d = self
                .materials
                .get(mat.0 as usize)
                .copied()
                .unwrap_or_default();
            (r + d.roughness, m + d.metallic)
        });
        let merged = merged
            .iter()
            .map(|m| (self.upload_lit(&m.mesh, Some(&m.colors), true), m.texture))
            .collect();
        let n_parts = parts.len();
        let part_meshes = parts
            .iter()
            .map(|(_, mesh, ..)| Some((*mesh).clone()))
            .collect();
        self.groups.push(PartGroup {
            parts: parts.iter().map(|p| (p.0, p.2)).collect(),
            part_meshes,
            dense: vec![None; n_parts],
            merged,
            roughness: rough / n,
            metallic: metal / n,
        });
        PartGroupId(self.groups.len() as u32 - 1)
    }

    /// Ensures part `part` of `id` has its subdivided dent mesh built and
    /// uploaded, returning it. Called lazily on first dent so vehicle
    /// registration does not stall the frame (FATE-131).
    pub fn ensure_part_dent_mesh(&mut self, id: PartGroupId, part: usize) -> MeshId {
        let Some(g) = self.groups.get_mut(id.0 as usize) else {
            return MeshId(0);
        };
        if let Some(Some(d)) = g.dense.get(part) {
            return *d;
        }
        let Some(&(mesh_id, _)) = g.parts.get(part) else {
            return MeshId(0);
        };
        if let Some((d, users)) = self.dense_of.get_mut(&mesh_id) {
            let d = *d;
            *users += 1;
            g.dense[part] = Some(d);
            g.part_meshes[part] = None;
            return d;
        }
        let Some(mesh) = g.part_meshes.get_mut(part).and_then(Option::take) else {
            return mesh_id;
        };
        let table = GraphicsTable::builtin();
        let d = crate::dent::subdivide(&mesh, table.dent_edge_m, table.dent_mesh_max_tris);
        let d = if d.indices.len() == mesh.indices.len() {
            mesh_id
        } else {
            let double_sided = matches!(
                self.meshes.get(mesh_id.0 as usize),
                Some(Some(GpuMesh {
                    kind: MeshKind::Lit { double_sided: true },
                    ..
                }))
            );
            self.upload_lit(&d, None, double_sided)
        };
        self.dense_of.insert(mesh_id, (d, 1));
        if let Some(g) = self.groups.get_mut(id.0 as usize) {
            g.dense[part] = Some(d);
        }
        d
    }

    /// Frees a part group's merged meshes (its vehicle was rebuilt, for
    /// example by a garage swap). The id stays reserved and draws nothing.
    pub fn free_part_group(&mut self, id: PartGroupId) {
        let Some(g) = self.groups.get_mut(id.0 as usize) else {
            return;
        };
        let merged = std::mem::take(&mut g.merged);
        let own: Vec<MeshId> = g.parts.drain(..).map(|p| p.0).collect();
        let dense = std::mem::take(&mut g.dense);
        g.part_meshes.clear();
        for (mesh, _) in merged {
            self.remove_mesh(mesh);
        }
        for (id, d) in own.into_iter().zip(dense) {
            if d.is_none() {
                continue;
            }
            let Some((d, users)) = self.dense_of.get_mut(&id) else {
                continue;
            };
            *users -= 1;
            if *users == 0 {
                let d = *d;
                self.dense_of.remove(&id);
                if d != id {
                    self.remove_mesh(d);
                }
            }
        }
    }

    /// Each part's mesh to draw while it is dented (see [`crate::dent`]),
    /// in [`Renderer::register_part_group`] order.
    pub fn part_group_dent_meshes(&mut self, id: PartGroupId) -> Vec<MeshId> {
        let len = self.groups.get(id.0 as usize).map_or(0, |g| g.parts.len());
        (0..len)
            .map(|k| self.ensure_part_dent_mesh(id, k))
            .collect()
    }

    /// Registers a post-process effect from WGSL that defines
    /// `fn post_effect(uv: vec2<f32>) -> vec4<f32>` (see
    /// `shaders/post_prelude.wgsl` for what it may read).
    pub fn register_post_effect(&mut self, label: &str, wgsl: &str) -> PostEffectId {
        let p = pipelines::post_pipeline(&self.device, &self.layouts, label, wgsl);
        self.post_effects.push(p);
        PostEffectId(self.post_effects.len() as u32 - 1)
    }

    /// Starts a frame seen through `cam`.
    pub fn begin_frame(&mut self, cam: &Camera) -> Frame {
        let mut materials = self.materials.clone();
        if !self.sodium_materials.is_empty() {
            let scale = crate::day_night::sodium_emission(self.lighting.headlight);
            for id in &self.sodium_materials {
                let d = &mut materials[id.0 as usize];
                d.emissive = d.emissive.map(|channel| channel * scale);
            }
        }
        Frame::new(*cam, materials)
    }

    /// Renders and presents the frame. A lost or outdated surface is
    /// reconfigured and the frame skipped. Headless renderers render
    /// nothing; use [`Renderer::capture`].
    pub fn end_frame(&mut self, f: Frame) {
        let Some(surface) = &self.surface else {
            return;
        };
        let tex = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                surface.configure(&self.device, &self.config);
                return;
            }
            other => {
                tracing::debug!(?other, "skipping frame");
                return;
            }
        };
        let view = tex
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let cmd = self.encode(&f, &view);
        self.queue.submit([cmd]);
        if let Some(t) = &mut self.timer {
            t.after_submit();
        }
        self.queue.present(tex);
        if let Some(t) = &mut self.timer {
            let _ = self.device.poll(wgpu::PollType::Poll);
            t.collect();
            self.stats.gpu_ms = t.last.clone();
            self.stats.gpu_frame_ms = t.span;
            self.stats.gpu_post_ms = t.post_span;
        }
        self.update_post_governor();
    }

    /// Renders the frame offscreen and submits it, with no read-back (for
    /// throughput measurements); native only.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn render_offscreen(&mut self, f: Frame) {
        let (w, h) = self.size();
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let cmd = self.encode(&f, &view);
        self.queue.submit([cmd]);
        // GPU pass times, as `end_frame` keeps them (the frame profiler,
        // FATE-131): this frame's land a frame or two later.
        if let Some(t) = &mut self.timer {
            t.after_submit();
            let _ = self.device.poll(wgpu::PollType::Poll);
            t.collect();
            self.stats.gpu_ms = t.last.clone();
            self.stats.gpu_frame_ms = t.span;
            self.stats.gpu_post_ms = t.post_span;
        }
    }

    /// Blocks until the GPU has finished everything submitted; native only.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait_idle(&self) {
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
    }

    /// Renders the frame into an offscreen image instead of the surface and
    /// reads it back. Blocks until the GPU is done (and fills this frame's
    /// GPU times); native only.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn capture(&mut self, f: Frame) -> Image {
        let (w, h) = self.size();
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("capture"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let cmd = self.encode(&f, &view);
        let row = (w * 4).div_ceil(256) * 256;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("capture readback"),
            size: u64::from(row * h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([cmd, enc.finish()]);
        if let Some(t) = &mut self.timer {
            t.after_submit();
        }
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        if let Some(t) = &mut self.timer {
            t.wait(&self.device);
            self.stats.gpu_ms = t.last.clone();
            self.stats.gpu_frame_ms = t.span;
            self.stats.gpu_post_ms = t.post_span;
        }
        let data = slice
            .get_mapped_range()
            .expect("readback buffer is mapped after poll");
        let bgra = matches!(
            self.config.format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let start = (y * row) as usize;
            for px in data[start..start + (w * 4) as usize].as_chunks::<4>().0 {
                if bgra {
                    rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
                } else {
                    rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
            }
        }
        Image {
            width: w,
            height: h,
            rgba,
        }
    }
}

fn shadow_maps(device: &wgpu::Device, size: u32, cascades: u32) -> ShadowMaps {
    // A spare for the far cascade's next map (FATE-128 noon perf), and at
    // least 2 layers so every backend treats it as an array.
    let layers = (cascades + 1).max(2);
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shadow maps"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: layers,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: SHADOW,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2Array),
    });
    let array = tex.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    let layer_views = (0..layers)
        .map(|i| {
            tex.create_view(&wgpu::TextureViewDescriptor {
                label: Some("shadow cascade"),
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: i,
                array_layer_count: Some(1),
                ..Default::default()
            })
        })
        .collect();
    ShadowMaps {
        size,
        array,
        layer_views,
    }
}

const PROBE_EDGE: u32 = crate::irradiance::SIDE as u32;
const PROBE_EXTENT: wgpu::Extent3d = wgpu::Extent3d {
    width: PROBE_EDGE,
    height: PROBE_EDGE,
    depth_or_array_layers: PROBE_EDGE,
};

struct ProbeTexture {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    sampler: wgpu::Sampler,
}

impl ProbeTexture {
    fn new(device: &wgpu::Device, sampler: &wgpu::Sampler) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("irradiance probes"),
            size: PROBE_EXTENT,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D3),
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            texture,
            view,
            sampler: sampler.clone(),
        }
    }

    fn write(&self, queue: &wgpu::Queue, volume: &crate::irradiance::Volume) {
        queue.write_texture(
            self.texture.as_image_copy(),
            bytemuck::cast_slice(&volume.texels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * PROBE_EDGE),
                rows_per_image: Some(PROBE_EDGE),
            },
            PROBE_EXTENT,
        );
    }
}

fn scene_bind(
    device: &wgpu::Device,
    l: &Layouts,
    globals: &wgpu::Buffer,
    decals: &wgpu::Buffer,
    shadow: &ShadowMaps,
    sampler: &wgpu::Sampler,
    probe_texture: &ProbeTexture,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("scene"),
        layout: &l.scene,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: decals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&shadow.array),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(&probe_texture.view),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::Sampler(&probe_texture.sampler),
            },
        ],
    })
}

fn targets(
    device: &wgpu::Device,
    w: u32,
    h: u32,
    hdr: wgpu::TextureFormat,
    samples: u32,
    depth_sampled: bool,
) -> Targets {
    let make = |label, width: u32, height: u32, format, samples, usage| {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: width.max(1),
                    height: height.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&wgpu::TextureViewDescriptor::default())
    };
    let rt = wgpu::TextureUsages::RENDER_ATTACHMENT;
    let rt_tex = rt | wgpu::TextureUsages::TEXTURE_BINDING;
    let mut bloom = Vec::new();
    let (mut bw, mut bh) = (w / 2, h / 2);
    while bloom.len() < 6 && bw >= 8 && bh >= 8 {
        bloom.push((make("bloom", bw, bh, hdr, 1, rt_tex), bw, bh));
        bw /= 2;
        bh /= 2;
    }
    if bloom.is_empty() {
        bloom.push((make("bloom", 1, 1, hdr, 1, rt_tex), 1, 1));
    }
    Targets {
        width: w,
        height: h,
        hdr_ms: (samples > 1).then(|| make("hdr msaa", w, h, hdr, samples, rt)),
        hdr: make("hdr", w, h, hdr, 1, rt_tex),
        hdr2: make("hdr impact", w, h, hdr, 1, rt_tex),
        depth: make(
            "depth",
            w,
            h,
            DEPTH,
            samples,
            if depth_sampled { rt_tex } else { rt },
        ),
        ldr: [
            make("ldr a", w, h, LDR, 1, rt_tex),
            make("ldr b", w, h, LDR, 1, rt_tex),
        ],
        bloom,
        dof: [
            make("dof a", (w / 2).max(1), (h / 2).max(1), hdr, 1, rt_tex),
            make("dof b", (w / 2).max(1), (h / 2).max(1), hdr, 1, rt_tex),
        ],
        volumetric: [
            make(
                "volumetric a",
                (w / 6).max(1),
                (h / 6).max(1),
                hdr,
                1,
                rt_tex,
            ),
            make(
                "volumetric b",
                (w / 6).max(1),
                (h / 6).max(1),
                hdr,
                1,
                rt_tex,
            ),
        ],
        exposure: [
            make("exposure a", 1, 1, hdr, 1, rt_tex),
            make("exposure b", 1, 1, hdr, 1, rt_tex),
        ],
    }
}
