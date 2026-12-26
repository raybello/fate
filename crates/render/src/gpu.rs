//! The wgpu side of the renderer: device setup, pipelines and the frame pass.

use std::borrow::Cow;

use fate_core::Vec3;
use wgpu::util::DeviceExt;

use crate::{
    Backend, BackendPreference, Camera, Frame, InstanceRaw, Lighting, MaterialDesc, MaterialId,
    MeshData, MeshId, RectRaw, RenderConfig, RenderError,
};

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    eye: [f32; 4],
    sun_dir: [f32; 4],
    sun_color: [f32; 4],
    sky: [f32; 4],
    ground: [f32; 4],
    fog: [f32; 4],
    viewport: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    pos: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
}

/// A grow-only GPU buffer for per-frame instance data.
struct Stream {
    buf: wgpu::Buffer,
    cap: u64,
    label: &'static str,
}

impl Stream {
    fn new(device: &wgpu::Device, label: &'static str) -> Self {
        let cap = 64 * 1024;
        Self {
            buf: Self::alloc(device, label, cap),
            cap,
            label,
        }
    }

    fn alloc(device: &wgpu::Device, label: &'static str, size: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn write(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, bytes: &[u8]) {
        let need = bytes.len() as u64;
        if need > self.cap {
            self.cap = need.next_power_of_two();
            self.buf = Self::alloc(device, self.label, self.cap);
        }
        if need > 0 {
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

/// The renderer: a surface, a device and the Phase 0 pipelines.
pub struct Renderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    backend: Backend,
    adapter_name: String,
    samples: u32,
    manual_srgb: bool,
    depth: wgpu::TextureView,
    msaa: Option<wgpu::TextureView>,
    lit: wgpu::RenderPipeline,
    overlay: wgpu::RenderPipeline,
    globals: wgpu::Buffer,
    bind: wgpu::BindGroup,
    meshes: Vec<Option<GpuMesh>>,
    materials: Vec<MaterialDesc>,
    instances: Stream,
    rects: Stream,
    /// Scene lighting, read every frame.
    pub lighting: Lighting,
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

impl Renderer {
    /// Creates a renderer drawing into `target`: a winit window
    /// (`Arc<Window>`) natively, or `SurfaceTarget::Canvas` in a browser.
    pub async fn new(
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        cfg: RenderConfig,
    ) -> Result<Self, RenderError> {
        let instance = make_instance(cfg.backend).await;
        let surface = instance.create_surface(target)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: Some(&surface),
                apply_limit_buckets: false,
            })
            .await?;
        let info = adapter.get_info();
        let backend = map_backend(info.backend);
        let limits = wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits());
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("fate"),
                required_features: wgpu::Features::empty(),
                required_limits: limits,
                ..Default::default()
            })
            .await?;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.has_srgb_suffix())
            .unwrap_or(caps.formats[0]);
        let manual_srgb = !format.has_srgb_suffix();
        let present_mode = if cfg.vsync {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: cfg.width.max(1),
            height: cfg.height.max(1),
            present_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            ..surface
                .get_default_config(&adapter, cfg.width.max(1), cfg.height.max(1))
                .expect("surface is supported by the adapter it was matched with")
        };
        surface.configure(&device, &config);

        let flags = adapter.get_texture_format_features(format).flags;
        let samples = if backend == Backend::WebGl2 || cfg.msaa < 4 {
            1
        } else if flags.sample_count_supported(4) {
            4
        } else {
            1
        };
        tracing::info!(
            backend = backend.name(),
            adapter = %info.name,
            ?format,
            samples,
            "renderer ready"
        );

        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &bind_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fate"),
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });
        let lit = lit_pipeline(&device, &layout, format, samples);
        let overlay = overlay_pipeline(&device, &layout, format, samples);
        let (depth, msaa) = targets(&device, &config, samples);

        Ok(Self {
            instances: Stream::new(&device, "instances"),
            rects: Stream::new(&device, "overlay"),
            surface,
            device,
            queue,
            config,
            backend,
            adapter_name: info.name,
            samples,
            manual_srgb,
            depth,
            msaa,
            lit,
            overlay,
            globals,
            bind,
            meshes: Vec::new(),
            materials: Vec::new(),
            lighting: Lighting::default(),
        })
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
        self.samples
    }

    /// Drawable size in physical pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// Resizes the drawable; zero sizes (a minimised window) are ignored.
    pub fn resize(&mut self, w: u32, h: u32) {
        if w == 0 || h == 0 || (w, h) == self.size() {
            return;
        }
        self.config.width = w;
        self.config.height = h;
        self.surface.configure(&self.device, &self.config);
        (self.depth, self.msaa) = targets(&self.device, &self.config, self.samples);
    }

    /// Uploads a mesh. The handle stays valid until [`Renderer::remove_mesh`].
    pub fn upload_mesh(&mut self, m: &MeshData) -> MeshId {
        let verts: Vec<Vertex> = (0..m.positions.len())
            .map(|i| Vertex {
                pos: m.positions[i],
                normal: m.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]),
                uv: m.uvs.get(i).copied().unwrap_or([0.0, 0.0]),
            })
            .collect();
        let vertices = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mesh vertices"),
                contents: bytemuck::cast_slice(&verts),
                usage: wgpu::BufferUsages::VERTEX,
            });
        let indices = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mesh indices"),
                contents: bytemuck::cast_slice(&m.indices),
                usage: wgpu::BufferUsages::INDEX,
            });
        let gpu = GpuMesh {
            vertices,
            indices,
            index_count: m.indices.len() as u32,
        };
        if let Some(i) = self.meshes.iter().position(Option::is_none) {
            self.meshes[i] = Some(gpu);
            MeshId(i as u32)
        } else {
            self.meshes.push(Some(gpu));
            MeshId(self.meshes.len() as u32 - 1)
        }
    }

    /// Frees a mesh; its id may be reused by a later upload.
    pub fn remove_mesh(&mut self, id: MeshId) {
        if let Some(slot) = self.meshes.get_mut(id.0 as usize) {
            *slot = None;
        }
    }

    /// Registers a material.
    pub fn upload_material(&mut self, m: &MaterialDesc) -> MaterialId {
        self.materials.push(*m);
        MaterialId(self.materials.len() as u32 - 1)
    }

    /// Starts a frame seen through `cam`.
    pub fn begin_frame(&mut self, cam: &Camera) -> Frame {
        Frame {
            camera: *cam,
            draws: Vec::new(),
            rects: Vec::new(),
            materials: self.materials.clone(),
        }
    }

    /// Renders and presents the frame. A lost or outdated surface is
    /// reconfigured and the frame skipped.
    pub fn end_frame(&mut self, f: Frame) {
        let tex = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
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
        self.queue.present(tex);
    }

    /// Renders the frame into an offscreen image instead of the surface and
    /// reads it back. Blocks until the GPU is done; native only.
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
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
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

    fn encode(&mut self, f: &Frame, target: &wgpu::TextureView) -> wgpu::CommandBuffer {
        let (w, h) = self.size();
        let l = self.lighting;
        let globals = Globals {
            view_proj: f.camera.view_proj(w as f32 / h as f32).to_cols_array_2d(),
            eye: f.camera.eye.extend(1.0).to_array(),
            sun_dir: l
                .sun_dir
                .try_normalize()
                .unwrap_or(Vec3::Y)
                .extend(0.0)
                .to_array(),
            sun_color: l.sun_color.extend(0.0).to_array(),
            sky: l.sky.extend(0.0).to_array(),
            ground: l.ground.extend(0.0).to_array(),
            fog: l.horizon.extend(l.fog_density).to_array(),
            viewport: [
                w as f32,
                h as f32,
                f32::from(u8::from(self.manual_srgb)),
                0.0,
            ],
        };
        self.queue
            .write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));

        // Group draws by mesh so each mesh is one instanced call.
        let mut draws: Vec<&(MeshId, InstanceRaw)> = f.draws.iter().collect();
        draws.sort_by_key(|(m, _)| *m);
        let raw: Vec<InstanceRaw> = draws.iter().map(|(_, i)| *i).collect();
        self.instances
            .write(&self.device, &self.queue, bytemuck::cast_slice(&raw));
        self.rects
            .write(&self.device, &self.queue, bytemuck::cast_slice(&f.rects));

        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        {
            let clear = {
                // The clear colour is the fog colour, so the horizon blends.
                let c = l.horizon / (l.horizon + Vec3::ONE);
                let c = if self.manual_srgb {
                    c.powf(1.0 / 2.2)
                } else {
                    c
                };
                wgpu::Color {
                    r: f64::from(c.x),
                    g: f64::from(c.y),
                    b: f64::from(c.z),
                    a: 1.0,
                }
            };
            let (view, resolve) = match &self.msaa {
                Some(m) => (m, Some(target)),
                None => (target, None),
            };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: resolve,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: if resolve.is_some() {
                            wgpu::StoreOp::Discard
                        } else {
                            wgpu::StoreOp::Store
                        },
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.bind, &[]);
            pass.set_pipeline(&self.lit);
            pass.set_vertex_buffer(1, self.instances.buf.slice(..));
            let mut start = 0usize;
            while start < draws.len() {
                let mesh = draws[start].0;
                let end = start
                    + draws[start..]
                        .iter()
                        .take_while(|(m, _)| *m == mesh)
                        .count();
                if let Some(Some(gm)) = self.meshes.get(mesh.0 as usize) {
                    pass.set_vertex_buffer(0, gm.vertices.slice(..));
                    pass.set_index_buffer(gm.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..gm.index_count, 0, start as u32..end as u32);
                }
                start = end;
            }
            if !f.rects.is_empty() {
                pass.set_pipeline(&self.overlay);
                pass.set_vertex_buffer(0, self.rects.buf.slice(..));
                pass.draw(0..6, 0..f.rects.len() as u32);
            }
        }
        enc.finish()
    }
}

fn targets(
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
    samples: u32,
) -> (wgpu::TextureView, Option<wgpu::TextureView>) {
    let size = wgpu::Extent3d {
        width: config.width,
        height: config.height,
        depth_or_array_layers: 1,
    };
    let make = |label, format, usage| {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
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
    let depth = make("depth", DEPTH, wgpu::TextureUsages::RENDER_ATTACHMENT);
    let msaa = (samples > 1).then(|| {
        make(
            "msaa colour",
            config.format,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        )
    });
    (depth, msaa)
}

fn shader(device: &wgpu::Device, label: &str, src: &'static str) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(src)),
    })
}

fn lit_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    samples: u32,
) -> wgpu::RenderPipeline {
    let module = shader(device, "lit", include_str!("shaders/lit.wgsl"));
    let vertex_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2];
    let instance_attrs = wgpu::vertex_attr_array![
        3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
        7 => Float32x4, 8 => Float32x4
    ];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("lit"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &vertex_attrs,
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<InstanceRaw>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &instance_attrs,
                }),
            ],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn overlay_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    samples: u32,
) -> wgpu::RenderPipeline {
    let module = shader(device, "overlay", include_str!("shaders/overlay.wgsl"));
    let attrs = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("overlay"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<RectRaw>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &attrs,
            })],
        },
        primitive: wgpu::PrimitiveState::default(),
        // The overlay draws in the same pass, so it must match the depth
        // attachment; it never tests or writes depth.
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}
