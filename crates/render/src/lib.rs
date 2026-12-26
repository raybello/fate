//! Fate renderer, built on wgpu, for WebGPU, WebGL2, Vulkan, Metal and DX12.
//!
//! This is the Phase 0 bootstrap (spec 06a §8, FATE-17): one lit, instanced
//! forward pass with a depth buffer, MSAA where the backend allows it, and a
//! bitmap-font debug overlay. Shadows, terrain materials and the rest arrive
//! in FATE-30.
//!
//! ```text
//! let mut r = Renderer::new(target, RenderConfig::new(w, h)).await?;
//! let cube = r.upload_mesh(&MeshData::cuboid(Vec3::ONE));
//! let red = r.upload_material(&MaterialDesc::solid([0.8, 0.1, 0.1]));
//! let mut f = r.begin_frame(&camera);
//! f.draw(cube, red, Mat4::IDENTITY);
//! f.text(8.0, 8.0, 2.0, "hello");
//! r.end_frame(f);
//! ```
//!
//! See `docs/architecture/render.md` for the frame diagram.

pub mod camera;
mod gpu;
pub mod text;

use fate_core::{Mat4, Vec3};

pub use camera::{Camera, ChaseCamera, OrbitCamera};
pub use fate_world::MeshData;
pub use gpu::{Image, Renderer};
pub use wgpu::SurfaceTarget;

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Package names of the internal crates this crate depends on, in
/// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
pub const INTERNAL_DEPS: &[&str] = &[fate_core::CRATE_NAME, fate_world::CRATE_NAME];

/// The graphics API a [`Renderer`] ended up on.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Backend {
    /// WebGPU in a browser.
    WebGpu,
    /// WebGL2 in a browser, the fallback when WebGPU is missing or forced off.
    WebGl2,
    /// Vulkan (Linux, Windows, Android).
    Vulkan,
    /// Metal (macOS, iOS).
    Metal,
    /// Direct3D 12 (Windows).
    Dx12,
    /// Desktop OpenGL or GLES, the native last resort.
    Gl,
}

impl Backend {
    /// Display name for overlays and logs.
    pub fn name(self) -> &'static str {
        match self {
            Backend::WebGpu => "WebGPU",
            Backend::WebGl2 => "WebGL2",
            Backend::Vulkan => "Vulkan",
            Backend::Metal => "Metal",
            Backend::Dx12 => "DX12",
            Backend::Gl => "GL",
        }
    }
}

impl std::fmt::Display for Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// Which backends the renderer may pick.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum BackendPreference {
    /// The best available: WebGPU then WebGL2 in a browser, the platform's
    /// primary API natively.
    #[default]
    Auto,
    /// Only GL: WebGL2 in a browser, OpenGL natively. Used to check the
    /// fallback path on machines that have WebGPU.
    Gl,
}

/// Renderer settings.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct RenderConfig {
    /// Initial drawable width in physical pixels.
    pub width: u32,
    /// Initial drawable height in physical pixels.
    pub height: u32,
    /// Backend choice.
    pub backend: BackendPreference,
    /// MSAA sample count wanted (1 or 4). WebGL2 always gets 1.
    pub msaa: u32,
    /// Wait for vertical blank.
    pub vsync: bool,
}

impl RenderConfig {
    /// Defaults for a `width` × `height` target: automatic backend, 4× MSAA,
    /// vsync on.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            backend: BackendPreference::Auto,
            msaa: 4,
            vsync: true,
        }
    }
}

/// Errors from creating a [`Renderer`].
#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    /// The window or canvas could not be turned into a surface.
    #[error("cannot create a surface: {0}")]
    Surface(#[from] wgpu::CreateSurfaceError),
    /// No adapter supports the surface with the allowed backends.
    #[error("no suitable GPU adapter: {0}")]
    Adapter(#[from] wgpu::RequestAdapterError),
    /// The adapter refused the device.
    #[error("cannot create a device: {0}")]
    Device(#[from] wgpu::RequestDeviceError),
}

/// Handle to an uploaded mesh.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MeshId(pub u32);

/// Handle to a material.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct MaterialId(pub u32);

/// A Phase 0 material: constant albedo and roughness, with an optional
/// world-space checker for ground planes.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct MaterialDesc {
    /// Linear RGB albedo and alpha.
    pub base_color: [f32; 4],
    /// GGX roughness, 0.05 to 1.
    pub roughness: f32,
    /// 0 for dielectrics, 1 for metals.
    pub metallic: f32,
    /// Checker cell size in metres, or 0 for none.
    pub checker: f32,
}

impl MaterialDesc {
    /// An opaque dielectric with roughness 0.6.
    pub fn solid(rgb: [f32; 3]) -> Self {
        Self {
            base_color: [rgb[0], rgb[1], rgb[2], 1.0],
            roughness: 0.6,
            metallic: 0.0,
            checker: 0.0,
        }
    }
}

/// Scene lighting: one directional light, hemisphere ambient and fog.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Lighting {
    /// Direction towards the sun (normalised on use).
    pub sun_dir: Vec3,
    /// Sun radiance, linear RGB.
    pub sun_color: Vec3,
    /// Ambient from straight above, linear RGB.
    pub sky: Vec3,
    /// Horizon colour: the clear colour and the fog colour.
    pub horizon: Vec3,
    /// Ambient from straight below.
    pub ground: Vec3,
    /// Fog density per metre.
    pub fog_density: f32,
}

impl Default for Lighting {
    fn default() -> Self {
        Self {
            sun_dir: Vec3::new(0.45, 0.8, 0.35),
            sun_color: Vec3::new(3.2, 3.0, 2.7),
            sky: Vec3::new(0.20, 0.27, 0.40),
            horizon: Vec3::new(0.55, 0.66, 0.82),
            ground: Vec3::new(0.10, 0.08, 0.06),
            fog_density: 0.0035,
        }
    }
}

/// Per-instance data: model matrix columns, albedo and material parameters.
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct InstanceRaw {
    model: [[f32; 4]; 4],
    albedo: [f32; 4],
    params: [f32; 4],
}

/// One overlay rectangle in pixels, sRGB colour.
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct RectRaw {
    rect: [f32; 4],
    color: [f32; 4],
}

/// The draws for one frame, from [`Renderer::begin_frame`] to
/// [`Renderer::end_frame`].
pub struct Frame {
    camera: Camera,
    draws: Vec<(MeshId, InstanceRaw)>,
    rects: Vec<RectRaw>,
    materials: Vec<MaterialDesc>,
}

impl Frame {
    fn instance(&self, mat: MaterialId, transform: Mat4) -> InstanceRaw {
        let m = self
            .materials
            .get(mat.0 as usize)
            .copied()
            .unwrap_or(MaterialDesc::solid([1.0, 0.0, 1.0]));
        InstanceRaw {
            model: transform.to_cols_array_2d(),
            albedo: m.base_color,
            params: [m.roughness, m.metallic, m.checker, 0.0],
        }
    }

    /// Draws `mesh` with `material` at `transform` (rigid: rotation and
    /// translation, so normals stay correct).
    pub fn draw(&mut self, mesh: MeshId, material: MaterialId, transform: Mat4) {
        let i = self.instance(material, transform);
        self.draws.push((mesh, i));
    }

    /// Draws `mesh` once per transform, in one instanced draw call.
    pub fn draw_instanced(&mut self, mesh: MeshId, material: MaterialId, transforms: &[Mat4]) {
        for t in transforms {
            self.draw(mesh, material, *t);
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

    /// Number of mesh instances queued.
    pub fn instance_count(&self) -> usize {
        self.draws.len()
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
        // lit.wgsl: 4 model columns + albedo + params = 6 vec4s.
        assert_eq!(std::mem::size_of::<InstanceRaw>(), 6 * 16);
        // overlay.wgsl: rect + colour.
        assert_eq!(std::mem::size_of::<RectRaw>(), 2 * 16);
    }

    #[test]
    fn text_queues_a_panel_then_pixels() {
        let mut f = Frame {
            camera: Camera::default(),
            draws: Vec::new(),
            rects: Vec::new(),
            materials: vec![MaterialDesc::solid([1.0; 3])],
        };
        f.text(0.0, 0.0, 1.0, "I");
        // Panel plus the 5 + 7 + ... lit pixels of 'I' (3 + 5 + 3 = 11).
        assert_eq!(f.rects.len(), 1 + 11);
        f.draw_instanced(MeshId(0), MaterialId(0), &[Mat4::IDENTITY; 3]);
        assert_eq!(f.instance_count(), 3);
    }
}
