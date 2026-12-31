//! GPU-driven frustum culling, LOD selection, and indirect draw compaction.
//!
//! Architecture:
//! - All `MeshKind::Lit` meshes are mirrored into [`MegaGeometry`] (a unified
//!   vertex + index buffer pool) so a single `multi_draw_indexed_indirect` call
//!   can render every mesh sharing `(double_sided, texture)` on desktop, and
//!   every shadow-casting mesh across all textures in a single MDI call per
//!   cascade. On WebGPU (no `MULTI_DRAW_INDIRECT`), each `(mesh, lod)` slot
//!   issues a `draw_indexed_indirect` with zero CPU culling or sorting.
//! - Static world instances (foliage, scatter, roadside props, landmarks) can
//!   be uploaded once via [`crate::Renderer::upload_instance_group`] and
//!   activated per frame with [`crate::Frame::draw_instance_group`], keeping
//!   CPU submission O(1) as scatter density grows.
//! - Dynamic per-frame `Frame::draws` also route through the same compute pass.
//! - WebGL2 (`backend.is_gl()`) or adapters lacking `INDIRECT_FIRST_INSTANCE`
//!   stay on the existing CPU culling path seamlessly.

use std::collections::BTreeMap;

use fate_core::{Mat4, Vec3};

use super::{GpuMesh, MeshKind, Stream, Vertex};
use crate::{InstanceRaw, MeshId, StaticInstance};

/// Maximum LOD levels supported per mesh on the GPU (LOD 0 + up to 4 coarser).
pub(super) const MAX_GPU_LODS: usize = 5;

/// Maximum retained static instance groups tracked in the active-group bitset.
pub(super) const MAX_INSTANCE_GROUPS: usize = 2048;

/// Maximum shadow cascades + 1 main pass.
const MAX_CULL_PASSES: usize = 5;

pub(crate) const CULL_SHADER: &str = include_str!("../shaders/cull.wgsl");
pub(crate) const HIZ_1X_SHADER: &str = include_str!("../shaders/hiz.wgsl");
pub(crate) const HIZ_MS_SHADER: &str = include_str!("../shaders/hiz_ms.wgsl");
pub(crate) const HIZ_DOWN_SHADER: &str = include_str!("../shaders/hiz_down.wgsl");

/// Uniforms for a Hi-Z downsample dispatch.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct HizParamsRaw {
    dims: [u32; 4],
    extra: [u32; 4],
}

/// Previous-frame Hierarchical-Z max-depth pyramid (`R32Float`).
struct HizPyramid {
    width: u32,
    height: u32,
    mip_count: u32,
    /// Full mip-chain view sampled by `cull.wgsl`.
    full_view: wgpu::TextureView,
    /// Per-mip views used during pyramid generation.
    mip_views: Vec<wgpu::TextureView>,
    /// One uniform buffer per mip level.
    param_bufs: Vec<wgpu::Buffer>,
    /// True once at least one frame has populated the pyramid at this size.
    valid: bool,
}

impl HizPyramid {
    fn new(device: &wgpu::Device, screen_w: u32, screen_h: u32) -> Self {
        let width = (screen_w / 2).max(1);
        let height = (screen_h / 2).max(1);
        let mip_count = width.max(height).ilog2() + 1;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hiz depth pyramid"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: mip_count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2),
        });
        let full_view = tex.create_view(&wgpu::TextureViewDescriptor {
            label: Some("hiz full"),
            dimension: Some(wgpu::TextureViewDimension::D2),
            base_mip_level: 0,
            mip_level_count: Some(mip_count),
            ..Default::default()
        });
        let mip_views = (0..mip_count)
            .map(|mip| {
                tex.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("hiz mip"),
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_mip_level: mip,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let param_bufs = (0..mip_count)
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("hiz params"),
                    size: std::mem::size_of::<HizParamsRaw>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .collect();
        Self {
            width,
            height,
            mip_count,
            full_view,
            mip_views,
            param_bufs,
            valid: false,
        }
    }
}

/// Matches `wgpu::util::DrawIndexedIndirectArgs` (20 bytes).
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct DrawIndexedIndirectRaw {
    pub index_count: u32,
    pub instance_count: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub first_instance: u32,
}

/// One instance fed to `cull.wgsl` (128 bytes = 8 × vec4).
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct GpuCullInstance {
    pub raw: InstanceRaw,
    pub mesh_id: u32,
    pub batch_base: u32,
    /// `u32::MAX` for dynamic per-frame draws; otherwise `InstanceGroupId::0`.
    pub group_id: u32,
    /// Bit 0 = casts shadow.
    pub flags: u32,
}

/// Per-mesh culling & LOD metadata indexed by `MeshId::0` (112 bytes).
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct GpuMeshMeta {
    pub sphere: [f32; 4],
    pub info: [u32; 4],
    pub lod_params: [[f32; 4]; MAX_GPU_LODS],
}

/// Uniforms for one cull dispatch (main camera or shadow cascade).
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct CullUniforms {
    pub frustum_planes: [[f32; 4]; 6],
    pub prev_view_proj: [[f32; 4]; 4],
    pub eye_lod: [f32; 4],
    pub lod_far: [f32; 4],
    pub hiz_params: [f32; 4],
    pub counts: [u32; 4],
    pub active_groups: [[u32; 4]; 16],
}

impl Default for CullUniforms {
    fn default() -> Self {
        Self {
            frustum_planes: [[0.0; 4]; 6],
            prev_view_proj: Mat4::IDENTITY.to_cols_array_2d(),
            eye_lod: [0.0; 4],
            lod_far: [0.0; 4],
            hiz_params: [0.0; 4],
            counts: [0; 4],
            active_groups: [[0; 4]; 16],
        }
    }
}

/// Grow-only unified vertex and index buffers for `MeshKind::Lit` meshes so
/// `multi_draw_indexed_indirect` can draw many meshes in one call.
pub(super) struct MegaGeometry {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    vert_cap: u32,
    idx_cap: u32,
    vert_len: u32,
    idx_len: u32,
}

impl MegaGeometry {
    pub fn new(device: &wgpu::Device) -> Self {
        let vert_cap = 16 * 1024;
        let idx_cap = 64 * 1024;
        Self {
            vertices: Self::alloc_verts(device, vert_cap),
            indices: Self::alloc_indices(device, idx_cap),
            vert_cap,
            idx_cap,
            vert_len: 0,
            idx_len: 0,
        }
    }

    fn alloc_verts(device: &wgpu::Device, count: u32) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mega lit vertices"),
            size: u64::from(count) * std::mem::size_of::<Vertex>() as u64,
            usage: wgpu::BufferUsages::VERTEX
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    }

    fn alloc_indices(device: &wgpu::Device, count: u32) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mega lit indices"),
            size: u64::from(count) * std::mem::size_of::<u32>() as u64,
            usage: wgpu::BufferUsages::INDEX
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    }

    /// Appends `verts` and `indices`, growing via GPU copy if needed, and
    /// returns `(base_vertex, first_index)`.
    pub fn push(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        verts: &[Vertex],
        indices: &[u32],
    ) -> (i32, u32) {
        let need_v = self.vert_len + verts.len() as u32;
        let need_i = self.idx_len + indices.len() as u32;
        if need_v > self.vert_cap || need_i > self.idx_cap {
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("mega geometry grow"),
            });
            if need_v > self.vert_cap {
                let new_cap = need_v.next_power_of_two();
                let new_buf = Self::alloc_verts(device, new_cap);
                if self.vert_len > 0 {
                    enc.copy_buffer_to_buffer(
                        &self.vertices,
                        0,
                        &new_buf,
                        0,
                        u64::from(self.vert_len) * std::mem::size_of::<Vertex>() as u64,
                    );
                }
                self.vertices = new_buf;
                self.vert_cap = new_cap;
            }
            if need_i > self.idx_cap {
                let new_cap = need_i.next_power_of_two();
                let new_buf = Self::alloc_indices(device, new_cap);
                if self.idx_len > 0 {
                    enc.copy_buffer_to_buffer(
                        &self.indices,
                        0,
                        &new_buf,
                        0,
                        u64::from(self.idx_len) * std::mem::size_of::<u32>() as u64,
                    );
                }
                self.indices = new_buf;
                self.idx_cap = new_cap;
            }
            queue.submit(std::iter::once(enc.finish()));
        }
        let base_vertex = self.vert_len as i32;
        let first_index = self.idx_len;
        if !verts.is_empty() {
            let off = u64::from(self.vert_len) * std::mem::size_of::<Vertex>() as u64;
            queue.write_buffer(&self.vertices, off, bytemuck::cast_slice(verts));
            self.vert_len += verts.len() as u32;
        }
        if !indices.is_empty() {
            let off = u64::from(self.idx_len) * std::mem::size_of::<u32>() as u64;
            queue.write_buffer(&self.indices, off, bytemuck::cast_slice(indices));
            self.idx_len += indices.len() as u32;
        }
        (base_vertex, first_index)
    }
}

/// One retained static instance group uploaded via `Renderer::upload_instance_group`.
pub(super) struct RetainedGroup {
    pub instances: Vec<StaticInstance>,
}

/// A contiguous range of indirect draw slots sharing `(double_sided, tex)`.
#[derive(Copy, Clone, Debug)]
pub(super) struct DrawRun {
    pub double_sided: bool,
    pub tex: u32,
    /// First slot index in the pass's `draw_args` array.
    pub first_slot: u32,
    /// Number of consecutive `DrawIndexedIndirectRaw` slots in this run.
    pub slot_count: u32,
}

/// Per-pass compacted output buffers (1 for main pass, up to 4 for shadow cascades).
struct CullPassBuffers {
    static_uniforms: wgpu::Buffer,
    dynamic_uniforms: wgpu::Buffer,
    draw_args: Stream,
    compacted: Stream,
}

impl CullPassBuffers {
    fn new(device: &wgpu::Device, label: &'static str) -> Self {
        let make_uni = |l: &str| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(l),
                size: std::mem::size_of::<CullUniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let draw_args = Stream::new(
            device,
            "cull draw args",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT,
        );
        let compacted = Stream::new(
            device,
            "cull compacted instances",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::VERTEX,
        );
        Self {
            static_uniforms: make_uni(label),
            dynamic_uniforms: make_uni(label),
            draw_args,
            compacted,
        }
    }
}

/// Prepared indirect draw plan for one frame (main pass + shadow cascades).
pub(super) struct CullFramePlan {
    pub main_runs: Vec<DrawRun>,
    pub total_slots: u32,
    pub total_instances: u32,
    pub active_cascades: usize,
}

/// GPU-driven culling state owned by [`super::Renderer`].
pub(super) struct GpuCuller {
    pub mega: MegaGeometry,
    pub multi_draw_indirect: bool,
    pub enabled: bool,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    mesh_meta_buf: Stream,
    mesh_meta_dirty: bool,
    /// GPU-resident static instances (foliage, scatter, props, landmarks),
    /// rebuilt and uploaded ONLY when `static_dirty` is true.
    static_buf: Stream,
    static_count: u32,
    static_template_args: Vec<DrawIndexedIndirectRaw>,
    static_runs: Vec<DrawRun>,
    static_out_cursor: u32,
    static_dirty: bool,
    /// Per-frame dynamic instances (vehicles, moving props).
    dynamic_buf: Stream,
    passes: Vec<CullPassBuffers>,
    /// Previous frame's view-projection matrix (for Hi-Z reprojection).
    pub prev_view_proj: Option<Mat4>,
    /// Whether Hi-Z occlusion culling is enabled (true by default when GPU culling is on).
    pub hiz_enabled: bool,
    hiz: HizPyramid,
    hiz_1x_layout: wgpu::BindGroupLayout,
    hiz_ms_layout: wgpu::BindGroupLayout,
    hiz_down_layout: wgpu::BindGroupLayout,
    hiz_1x_pipe: wgpu::ComputePipeline,
    hiz_ms_pipe: wgpu::ComputePipeline,
    hiz_down_pipe: wgpu::ComputePipeline,
}

impl GpuCuller {
    pub fn new(device: &wgpu::Device, multi_draw_indirect: bool, w: u32, h: u32) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gpu cull"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cull"),
            source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(CULL_SHADER)),
        });
        let pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gpu cull"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("gpu cull"),
            layout: Some(&pipe_layout),
            module: &module,
            entry_point: Some("cs_cull"),
            compilation_options: Default::default(),
            cache: None,
        });

        let make_hiz_layout = |label, src_ty| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: src_ty,
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::StorageTexture {
                            access: wgpu::StorageTextureAccess::WriteOnly,
                            format: wgpu::TextureFormat::R32Float,
                            view_dimension: wgpu::TextureViewDimension::D2,
                        },
                        count: None,
                    },
                ],
            })
        };
        let hiz_1x_layout = make_hiz_layout(
            "hiz 1x",
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
        );
        let hiz_ms_layout = make_hiz_layout(
            "hiz ms",
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: true,
            },
        );
        let hiz_down_layout = make_hiz_layout(
            "hiz down",
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
        );
        let make_hiz_pipe = |label, layout: &wgpu::BindGroupLayout, src, entry| {
            let m = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(src)),
            });
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&pl),
                module: &m,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let hiz_1x_pipe = make_hiz_pipe(
            "hiz 1x",
            &hiz_1x_layout,
            HIZ_1X_SHADER,
            "cs_hiz_from_depth_1x",
        );
        let hiz_ms_pipe = make_hiz_pipe(
            "hiz ms",
            &hiz_ms_layout,
            HIZ_MS_SHADER,
            "cs_hiz_from_depth_ms",
        );
        let hiz_down_pipe =
            make_hiz_pipe("hiz down", &hiz_down_layout, HIZ_DOWN_SHADER, "cs_hiz_down");

        let passes = (0..MAX_CULL_PASSES)
            .map(|i| {
                let label = match i {
                    0 => "cull main uniforms",
                    _ => "cull shadow uniforms",
                };
                CullPassBuffers::new(device, label)
            })
            .collect();
        Self {
            mega: MegaGeometry::new(device),
            multi_draw_indirect,
            enabled: true,
            layout,
            pipeline,
            mesh_meta_buf: Stream::new(device, "cull mesh meta", wgpu::BufferUsages::STORAGE),
            mesh_meta_dirty: true,
            static_buf: Stream::new(device, "cull static inputs", wgpu::BufferUsages::STORAGE),
            static_count: 0,
            static_template_args: Vec::new(),
            static_runs: Vec::new(),
            static_out_cursor: 0,
            static_dirty: false,
            dynamic_buf: Stream::new(device, "cull dynamic inputs", wgpu::BufferUsages::STORAGE),
            passes,
            prev_view_proj: None,
            hiz_enabled: true,
            hiz: HizPyramid::new(device, w, h),
            hiz_1x_layout,
            hiz_ms_layout,
            hiz_down_layout,
            hiz_1x_pipe,
            hiz_ms_pipe,
            hiz_down_pipe,
        }
    }

    pub fn resize_hiz(&mut self, device: &wgpu::Device, w: u32, h: u32) {
        self.hiz = HizPyramid::new(device, w, h);
        self.prev_view_proj = None;
    }

    pub fn invalidate_hiz(&mut self) {
        self.hiz.valid = false;
        self.prev_view_proj = None;
    }

    /// Builds the Hi-Z max-depth pyramid from the just-rendered scene depth
    /// buffer so the next frame's cull compute pass can occlusion-cull.
    #[allow(clippy::too_many_arguments)]
    pub fn build_hiz(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        enc: &mut wgpu::CommandEncoder,
        timer: &mut Option<super::timer::GpuTimer>,
        depth_view: &wgpu::TextureView,
        screen_w: u32,
        screen_h: u32,
        samples: u32,
    ) {
        let mut mip_binds = Vec::with_capacity(self.hiz.mip_count as usize);

        // Mip 0: downsample/resolve scene depth buffer into hiz mip 0.
        let p0 = HizParamsRaw {
            dims: [screen_w, screen_h, self.hiz.width, self.hiz.height],
            extra: [samples.max(1), 0, 0, 0],
        };
        queue.write_buffer(&self.hiz.param_bufs[0], 0, bytemuck::bytes_of(&p0));
        let layout0 = if samples > 1 {
            &self.hiz_ms_layout
        } else {
            &self.hiz_1x_layout
        };
        let bg0 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hiz mip0"),
            layout: layout0,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.hiz.param_bufs[0].as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&self.hiz.mip_views[0]),
                },
            ],
        });
        mip_binds.push((bg0, self.hiz.width.div_ceil(8), self.hiz.height.div_ceil(8)));

        // Mips 1..N: 2x2 conservative max reduction.
        let (mut sw, mut sh) = (self.hiz.width, self.hiz.height);
        for mip in 1..self.hiz.mip_count as usize {
            let dw = (sw / 2).max(1);
            let dh = (sh / 2).max(1);
            let p = HizParamsRaw {
                dims: [sw, sh, dw, dh],
                extra: [1, 0, 0, 0],
            };
            queue.write_buffer(&self.hiz.param_bufs[mip], 0, bytemuck::bytes_of(&p));
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("hiz down"),
                layout: &self.hiz_down_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.hiz.param_bufs[mip].as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&self.hiz.mip_views[mip - 1]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&self.hiz.mip_views[mip]),
                    },
                ],
            });
            mip_binds.push((bg, dw.div_ceil(8), dh.div_ceil(8)));
            sw = dw;
            sh = dh;
        }

        // Mip 0: separate compute pass so wgpu inserts a barrier before mip 1 reads it.
        {
            let ts = timer.as_mut().and_then(|t| t.compute_pass("hiz"));
            let mut cpass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("hiz mip0"),
                timestamp_writes: ts,
            });
            cpass.set_pipeline(if samples > 1 {
                &self.hiz_ms_pipe
            } else {
                &self.hiz_1x_pipe
            });
            let (bg0, gx0, gy0) = &mip_binds[0];
            cpass.set_bind_group(0, bg0, &[]);
            cpass.dispatch_workgroups(*gx0, *gy0, 1);
        }

        // Mips 1..N: each mip in its own pass so mip k-1 writes are visible to mip k.
        for (bg, gx, gy) in &mip_binds[1..] {
            let mut cpass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("hiz down"),
                timestamp_writes: None,
            });
            cpass.set_pipeline(&self.hiz_down_pipe);
            cpass.set_bind_group(0, bg, &[]);
            cpass.dispatch_workgroups(*gx, *gy, 1);
        }
        self.hiz.valid = true;
    }

    pub fn mark_meshes_dirty(&mut self) {
        self.mesh_meta_dirty = true;
    }

    pub fn mark_static_dirty(&mut self) {
        self.static_dirty = true;
    }

    pub fn pass_draw_args(&self, pass_idx: usize) -> &wgpu::Buffer {
        &self.passes[pass_idx].draw_args.buf
    }

    pub fn pass_compacted(&self, pass_idx: usize) -> &wgpu::Buffer {
        &self.passes[pass_idx].compacted.buf
    }

    /// Uploads `GpuMeshMeta` for every uploaded mesh when dirty.
    fn sync_mesh_meta(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        meshes: &[Option<GpuMesh>],
    ) {
        if !self.mesh_meta_dirty {
            return;
        }
        self.mesh_meta_dirty = false;
        let mut meta = Vec::with_capacity(meshes.len().max(1));
        for slot in meshes {
            let Some(gm) = slot else {
                meta.push(GpuMeshMeta::default());
                continue;
            };
            let lod_count = (1 + gm.lods.len()).min(MAX_GPU_LODS);
            let mut far_lod_index = 0u32;
            let mut lod_params = [[0.0f32; 4]; MAX_GPU_LODS];
            for (i, l) in gm.lods.iter().take(MAX_GPU_LODS - 1).enumerate() {
                let idx = i + 1;
                if l.far && far_lod_index == 0 {
                    far_lod_index = idx as u32;
                }
                lod_params[idx] = [
                    l.distance_m,
                    l.deviation_m,
                    if l.far { 1.0 } else { 0.0 },
                    0.0,
                ];
            }
            meta.push(GpuMeshMeta {
                sphere: [gm.centre.x, gm.centre.y, gm.centre.z, gm.radius],
                info: [
                    lod_count as u32,
                    far_lod_index,
                    gm.mega_base_vertex as u32,
                    0,
                ],
                lod_params,
            });
        }
        if meta.is_empty() {
            meta.push(GpuMeshMeta::default());
        }
        self.mesh_meta_buf
            .write(device, queue, bytemuck::cast_slice(&meta));
    }

    /// Rebuilds and uploads the GPU-resident static instance buffer ONLY when
    /// groups changed. Steady-state frames do zero copies and zero uploads.
    fn sync_static_groups(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        groups: &[Option<RetainedGroup>],
        meshes: &[Option<GpuMesh>],
        materials: &[crate::MaterialDesc],
    ) {
        if !self.static_dirty {
            return;
        }
        self.static_dirty = false;
        self.static_template_args.clear();
        self.static_runs.clear();
        self.static_out_cursor = 0;
        self.static_count = 0;

        let mut counts: BTreeMap<(bool, u32, MeshId), u32> = BTreeMap::new();
        let mut raw_list: Vec<(bool, u32, MeshId, u32, InstanceRaw)> = Vec::new();

        for (gid, slot) in groups.iter().enumerate() {
            if gid >= MAX_INSTANCE_GROUPS {
                break;
            }
            let Some(g) = slot else {
                continue;
            };
            for inst in &g.instances {
                let Some(Some(gm)) = meshes.get(inst.mesh.0 as usize) else {
                    continue;
                };
                let MeshKind::Lit { double_sided } = gm.kind else {
                    continue;
                };
                let m = materials
                    .get(inst.material.0 as usize)
                    .copied()
                    .unwrap_or(crate::MaterialDesc::solid([1.0, 0.0, 1.0]));
                let tex = m.texture.map_or(0, |t| t.0 + 1);
                let albedo = [
                    m.base_color[0] * inst.tint[0],
                    m.base_color[1] * inst.tint[1],
                    m.base_color[2] * inst.tint[2],
                    if m.base_color[3] < 0.0 {
                        m.base_color[3]
                    } else {
                        0.0
                    },
                ];
                let sway = if inst.sway_m > 0.0 {
                    -inst.sway_m.max(1e-3)
                } else {
                    0.0
                };
                let raw = InstanceRaw {
                    model: inst.transform.to_cols_array_2d(),
                    albedo,
                    params: [m.roughness, m.metallic, m.checker, sway],
                    emissive: [m.emissive[0], m.emissive[1], m.emissive[2], 0.0],
                };
                *counts.entry((double_sided, tex, inst.mesh)).or_insert(0) += 1;
                raw_list.push((double_sided, tex, inst.mesh, gid as u32, raw));
            }
        }

        if raw_list.is_empty() {
            return;
        }

        let mut batch_bases: BTreeMap<(bool, u32, MeshId), u32> = BTreeMap::new();
        for (&(double_sided, tex, mesh), &count) in &counts {
            let Some(Some(gm)) = meshes.get(mesh.0 as usize) else {
                continue;
            };
            let first_slot = self.static_template_args.len() as u32;
            batch_bases.insert((double_sided, tex, mesh), first_slot);
            let lod_count = (1 + gm.lods.len()).min(MAX_GPU_LODS);
            for lod in 0..lod_count {
                let range = gm.range(lod as u8);
                self.static_template_args.push(DrawIndexedIndirectRaw {
                    index_count: range.len() as u32,
                    instance_count: 0,
                    first_index: gm.mega_first_index + range.start,
                    base_vertex: gm.mega_base_vertex,
                    first_instance: self.static_out_cursor,
                });
                self.static_out_cursor += count;
            }
            match self.static_runs.last_mut() {
                Some(r) if r.double_sided == double_sided && r.tex == tex => {
                    r.slot_count += lod_count as u32;
                }
                _ => self.static_runs.push(DrawRun {
                    double_sided,
                    tex,
                    first_slot,
                    slot_count: lod_count as u32,
                }),
            }
        }

        let gpu_instances: Vec<GpuCullInstance> = raw_list
            .into_iter()
            .filter_map(|(double_sided, tex, mesh, gid, raw)| {
                let &base = batch_bases.get(&(double_sided, tex, mesh))?;
                Some(GpuCullInstance {
                    raw,
                    mesh_id: mesh.0,
                    batch_base: base,
                    group_id: gid,
                    flags: 1,
                })
            })
            .collect();
        self.static_count = gpu_instances.len() as u32;
        self.static_buf
            .write(device, queue, bytemuck::cast_slice(&gpu_instances));
    }

    /// Prepares indirect draw slots and dispatches the GPU cull compute pass
    /// for the main view and each active shadow cascade.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_and_dispatch(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        enc: &mut wgpu::CommandEncoder,
        timer: &mut Option<super::timer::GpuTimer>,
        meshes: &[Option<GpuMesh>],
        materials: &[crate::MaterialDesc],
        retained: &[Option<RetainedGroup>],
        active_group_ids: &[crate::InstanceGroupId],
        dynamic_draws: &[(MeshId, u32, bool, InstanceRaw)],
        main_view_proj: Mat4,
        cascade_vps: &[Mat4],
        eye: Vec3,
        lod_scale: f32,
        clear_m: f32,
        far: crate::lod::FarView,
        model_lods: bool,
        far_structures: bool,
    ) -> CullFramePlan {
        self.sync_mesh_meta(device, queue, meshes);
        self.sync_static_groups(device, queue, retained, meshes, materials);

        // Build active-group bitset.
        let mut active_groups = [[0u32; 4]; 16];
        let mut has_active_static = false;
        for &gid in active_group_ids {
            let id = gid.0 as usize;
            if id < MAX_INSTANCE_GROUPS && retained.get(id).and_then(Option::as_ref).is_some() {
                let word = id >> 5;
                let bit = id & 31;
                active_groups[word >> 2][word & 3] |= 1u32 << bit;
                has_active_static = true;
            }
        }
        let dispatch_static = has_active_static && self.static_count > 0;

        // Start template_args and main_runs from cached static layout (O(unique meshes)).
        let mut template_args: Vec<DrawIndexedIndirectRaw> = if dispatch_static {
            self.static_template_args.clone()
        } else {
            Vec::new()
        };
        let mut main_runs: Vec<DrawRun> = if dispatch_static {
            self.static_runs.clone()
        } else {
            Vec::new()
        };
        let mut out_cursor = if dispatch_static {
            self.static_out_cursor
        } else {
            0
        };

        // Append dynamic per-frame draws (vehicles, moving props).
        let mut dyn_counts: BTreeMap<(bool, u32, MeshId), u32> = BTreeMap::new();
        for &(mesh, tex, double_sided, _) in dynamic_draws {
            if meshes
                .get(mesh.0 as usize)
                .and_then(Option::as_ref)
                .is_some()
            {
                *dyn_counts.entry((double_sided, tex, mesh)).or_insert(0) += 1;
            }
        }

        let mut dyn_bases: BTreeMap<(bool, u32, MeshId), u32> = BTreeMap::new();
        for (&(double_sided, tex, mesh), &count) in &dyn_counts {
            let Some(Some(gm)) = meshes.get(mesh.0 as usize) else {
                continue;
            };
            let first_slot = template_args.len() as u32;
            dyn_bases.insert((double_sided, tex, mesh), first_slot);
            let lod_count = (1 + gm.lods.len()).min(MAX_GPU_LODS);
            for lod in 0..lod_count {
                let range = gm.range(lod as u8);
                template_args.push(DrawIndexedIndirectRaw {
                    index_count: range.len() as u32,
                    instance_count: 0,
                    first_index: gm.mega_first_index + range.start,
                    base_vertex: gm.mega_base_vertex,
                    first_instance: out_cursor,
                });
                out_cursor += count;
            }
            match main_runs.last_mut() {
                Some(r) if r.double_sided == double_sided && r.tex == tex => {
                    r.slot_count += lod_count as u32;
                }
                _ => main_runs.push(DrawRun {
                    double_sided,
                    tex,
                    first_slot,
                    slot_count: lod_count as u32,
                }),
            }
        }

        let mut dyn_inputs: Vec<GpuCullInstance> = Vec::with_capacity(dynamic_draws.len());
        for &(mesh, tex, double_sided, raw) in dynamic_draws {
            if let Some(&base) = dyn_bases.get(&(double_sided, tex, mesh)) {
                dyn_inputs.push(GpuCullInstance {
                    raw,
                    mesh_id: mesh.0,
                    batch_base: base,
                    group_id: u32::MAX,
                    flags: 1,
                });
            }
        }
        let dyn_count = dyn_inputs.len() as u32;
        let dispatch_dyn = dyn_count > 0;
        if dispatch_dyn {
            self.dynamic_buf
                .write(device, queue, bytemuck::cast_slice(&dyn_inputs));
        }

        let total_instances = (if dispatch_static {
            self.static_count
        } else {
            0
        }) + dyn_count;
        if total_instances == 0 || template_args.is_empty() {
            self.prev_view_proj = Some(main_view_proj);
            return CullFramePlan {
                main_runs: Vec::new(),
                total_slots: 0,
                total_instances: 0,
                active_cascades: 0,
            };
        }

        let active_cascades = cascade_vps.len().min(MAX_CULL_PASSES - 1);
        let pass_count = 1 + active_cascades;
        let compacted_bytes =
            u64::from(out_cursor.max(1)) * std::mem::size_of::<InstanceRaw>() as u64;
        let args_bytes = bytemuck::cast_slice(&template_args);
        let prev_vp = self.prev_view_proj.unwrap_or(main_view_proj);

        // Upload per-pass uniforms and reset draw_args, then build bind groups.
        let mut dispatches: Vec<(wgpu::BindGroup, u32)> = Vec::with_capacity(pass_count * 2);
        for p in 0..pass_count {
            let is_shadow = p > 0;
            let vp = if is_shadow {
                cascade_vps[p - 1]
            } else {
                main_view_proj
            };
            let frustum = crate::culling::Frustum::from_view_proj(vp);
            let pb = &mut self.passes[p];
            pb.draw_args.write(device, queue, args_bytes);
            pb.compacted.reserve(device, compacted_bytes);

            let use_hiz =
                !is_shadow && self.hiz_enabled && self.hiz.valid && self.prev_view_proj.is_some();
            let base_uniforms = CullUniforms {
                frustum_planes: frustum.planes_raw(),
                prev_view_proj: prev_vp.to_cols_array_2d(),
                eye_lod: [eye.x, eye.y, eye.z, lod_scale],
                lod_far: [clear_m, far.far_m, far.draw_m, far.fade],
                hiz_params: [
                    self.hiz.width as f32,
                    self.hiz.height as f32,
                    self.hiz.mip_count as f32,
                    if use_hiz { 1.0 } else { 0.0 },
                ],
                counts: [
                    0,
                    u32::from(is_shadow),
                    u32::from(model_lods),
                    u32::from(far_structures),
                ],
                active_groups,
            };

            if dispatch_static {
                let mut u = base_uniforms;
                u.counts[0] = self.static_count;
                queue.write_buffer(&pb.static_uniforms, 0, bytemuck::bytes_of(&u));
                let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("gpu cull static"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: pb.static_uniforms.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: self.mesh_meta_buf.buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: self.static_buf.buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: pb.draw_args.buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: pb.compacted.buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::TextureView(&self.hiz.full_view),
                        },
                    ],
                });
                dispatches.push((bg, self.static_count.div_ceil(64)));
            }

            if dispatch_dyn {
                let mut u = base_uniforms;
                u.counts[0] = dyn_count;
                queue.write_buffer(&pb.dynamic_uniforms, 0, bytemuck::bytes_of(&u));
                let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("gpu cull dynamic"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: pb.dynamic_uniforms.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: self.mesh_meta_buf.buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: self.dynamic_buf.buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: pb.draw_args.buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: pb.compacted.buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::TextureView(&self.hiz.full_view),
                        },
                    ],
                });
                dispatches.push((bg, dyn_count.div_ceil(64)));
            }
        }

        // Dispatch all cull passes (main + shadow cascades) in one compute pass.
        let ts = timer.as_mut().and_then(|t| t.compute_pass("gpu_cull"));
        {
            let mut cpass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("gpu_cull"),
                timestamp_writes: ts,
            });
            cpass.set_pipeline(&self.pipeline);
            for (bg, wg) in &dispatches {
                cpass.set_bind_group(0, bg, &[]);
                cpass.dispatch_workgroups(*wg, 1, 1);
            }
        }

        self.prev_view_proj = Some(main_view_proj);
        CullFramePlan {
            main_runs,
            total_slots: template_args.len() as u32,
            total_instances,
            active_cascades,
        }
    }
}
