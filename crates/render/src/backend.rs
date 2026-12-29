//! Backend selection and renderer configuration.

use crate::PresetId;

/// The graphics API a [`crate::Renderer`] ended up on.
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

    /// Whether this is a GL backend, which gets the WebGL2 caps: fewer
    /// cascades, smaller particle pools and CPU-fed particles.
    pub fn is_gl(self) -> bool {
        matches!(self, Backend::WebGl2 | Backend::Gl)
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
    /// MSAA cap (1 or 4); the preset picks below it. WebGL2 always gets 1.
    pub msaa: u32,
    /// Wait for vertical blank.
    pub vsync: bool,
    /// Graphics preset at start.
    pub preset: PresetId,
}

impl RenderConfig {
    /// Defaults for a `width` × `height` target: automatic backend, 4× MSAA
    /// cap, vsync on, the Medium preset.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            backend: BackendPreference::Auto,
            msaa: 4,
            vsync: true,
            preset: PresetId::Medium,
        }
    }
}

/// Errors from creating a [`crate::Renderer`].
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
