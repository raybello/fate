//! GPU resources for ported VFX (FATE-105): one pipeline and buffer set per
//! library draw, and one dynamic-offset uniform buffer per frame.

use std::borrow::Cow;

use wgpu::util::DeviceExt;

use super::{DEPTH, Renderer};
use crate::Frame;
use crate::vfx::{DrawDesc, PortedEffect, VfxDrawCmd, VfxManager};

pub(super) struct GpuDraw {
    pipeline: wgpu::RenderPipeline,
    buffers: Vec<wgpu::Buffer>,
    /// Attribute names, parallel to `buffers` (for per-frame writes).
    names: Vec<String>,
    /// Textures (group 1), when the draw samples any.
    textures: Option<wgpu::BindGroup>,
    index: Option<(wgpu::Buffer, u32)>,
    vertex_count: u32,
}

pub(super) struct GpuEffect {
    id: String,
    samples: u32,
    draws: Vec<GpuDraw>,
}

/// Uniform blocks are padded to this many bytes per draw (the WebGL2 and
/// WebGPU dynamic-offset alignment).
pub(super) const UNIFORM_STRIDE: u64 = 512;

pub(super) fn bind_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("vfx"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: None,
            },
            count: None,
        }],
    })
}

/// Three.js blend factor constants.
fn factor(c: u32) -> wgpu::BlendFactor {
    match c {
        200 => wgpu::BlendFactor::Zero,
        201 => wgpu::BlendFactor::One,
        202 => wgpu::BlendFactor::Src,
        203 => wgpu::BlendFactor::OneMinusSrc,
        204 => wgpu::BlendFactor::SrcAlpha,
        205 => wgpu::BlendFactor::OneMinusSrcAlpha,
        206 => wgpu::BlendFactor::DstAlpha,
        207 => wgpu::BlendFactor::OneMinusDstAlpha,
        208 => wgpu::BlendFactor::Dst,
        209 => wgpu::BlendFactor::OneMinusDst,
        _ => wgpu::BlendFactor::One,
    }
}

/// The blend state of a Three.js material (non-premultiplied).
pub(crate) fn blend(d: &DrawDesc) -> Option<wgpu::BlendState> {
    let comp = |src, dst| wgpu::BlendComponent {
        src_factor: src,
        dst_factor: dst,
        operation: wgpu::BlendOperation::Add,
    };
    use wgpu::BlendFactor as F;
    match d.blending {
        0 => None,
        2 => Some(wgpu::BlendState {
            color: comp(F::SrcAlpha, F::One),
            alpha: comp(F::One, F::One),
        }),
        5 => {
            let (s, t) = (
                factor(d.blend_src.unwrap_or(204)),
                factor(d.blend_dst.unwrap_or(205)),
            );
            Some(wgpu::BlendState {
                color: comp(s, t),
                alpha: comp(s, t),
            })
        }
        _ => Some(wgpu::BlendState {
            color: comp(F::SrcAlpha, F::OneMinusSrcAlpha),
            alpha: comp(F::One, F::OneMinusSrcAlpha),
        }),
    }
}

/// Draw `k` of `e`: its shader modules, pipeline and buffers. Its textures
/// come from the renderer's cache (see [`Renderer::vfx_texture_view`]).
/// What building an effect's draws needs from the renderer: cheap to clone
/// and, natively, sendable, so a job can compile the pipelines (FATE-131).
#[derive(Clone)]
pub(super) struct VfxBuild {
    device: wgpu::Device,
    queue: wgpu::Queue,
    vfx_layout: wgpu::BindGroupLayout,
    material_sampler: wgpu::Sampler,
    vfx_textures: std::collections::HashMap<MeteorTexture, wgpu::TextureView>,
    samples: u32,
    hdr: wgpu::TextureFormat,
}

impl VfxBuild {
    fn vfx_texture_view(&self, name: &str) -> Option<&wgpu::TextureView> {
        MeteorTexture::for_uniform(name).and_then(|k| self.vfx_textures.get(&k))
    }
}

/// Most effect draws [`Renderer::prewarm_vfx`] builds in one call.
const WEB_DRAWS_PER_FRAME: u32 = 2;

impl Renderer {
    fn vfx_build(&self) -> VfxBuild {
        VfxBuild {
            device: self.device.clone(),
            queue: self.queue.clone(),
            vfx_layout: self.vfx_layout.clone(),
            material_sampler: self.material_sampler.clone(),
            vfx_textures: self.vfx_textures.clone(),
            samples: self.eff.samples,
            hdr: self.pipes.formats.hdr,
        }
    }
}

fn build_draw(r: &VfxBuild, e: &PortedEffect, src: &crate::vfx::PortedSource, k: usize) -> GpuDraw {
    let _span = fate_core::prof::span("render vfx pipeline build");
    let device = &r.device;
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("vfx"),
        bind_group_layouts: &[Some(&r.vfx_layout)],
        immediate_size: 0,
    });
    let tex_layout = |n: usize| {
        let entries: Vec<wgpu::BindGroupLayoutEntry> = (0..n)
            .flat_map(|i| {
                [
                    wgpu::BindGroupLayoutEntry {
                        binding: (i * 2) as u32,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: (i * 2 + 1) as u32,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ]
            })
            .collect();
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vfx textures"),
            entries: &entries,
        })
    };
    let samples = r.samples;
    let (d, g, (vs, fs)) = (&e.draws[k], &e.geometry[k], src.shaders[k]);
    {
        {
            let module = |label: &str, s: &'static str| {
                device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(label),
                    source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(s)),
                })
            };
            let (vm, fm) = (module(&e.id, vs), module(&e.id, fs));
            // A mat4 attribute (instanceMatrix) is four vec4 locations in one
            // buffer.
            let attrs: Vec<Vec<wgpu::VertexAttribute>> = d
                .inputs
                .iter()
                .map(|i| {
                    if i.components == 16 {
                        (0..4)
                            .map(|c| wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x4,
                                offset: c * 16,
                                shader_location: i.location + c as u32,
                            })
                            .collect()
                    } else {
                        vec![wgpu::VertexAttribute {
                            format: match i.components {
                                1 => wgpu::VertexFormat::Float32,
                                2 => wgpu::VertexFormat::Float32x2,
                                3 => wgpu::VertexFormat::Float32x3,
                                _ => wgpu::VertexFormat::Float32x4,
                            },
                            offset: 0,
                            shader_location: i.location,
                        }]
                    }
                })
                .collect();
            let tl = (!d.textures.is_empty()).then(|| tex_layout(d.textures.len()));
            let own_layout = tl.as_ref().map(|t| {
                device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("vfx textured"),
                    bind_group_layouts: &[Some(&r.vfx_layout), Some(t)],
                    immediate_size: 0,
                })
            });
            let layouts: Vec<Option<wgpu::VertexBufferLayout<'_>>> = g
                .attributes
                .iter()
                .zip(&attrs)
                .map(|(a, at)| {
                    Some(wgpu::VertexBufferLayout {
                        array_stride: u64::from(a.components) * 4,
                        step_mode: if a.instanced {
                            wgpu::VertexStepMode::Instance
                        } else {
                            wgpu::VertexStepMode::Vertex
                        },
                        attributes: at.as_slice(),
                    })
                })
                .collect();
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(&e.id),
                layout: Some(own_layout.as_ref().unwrap_or(&layout)),
                vertex: wgpu::VertexState {
                    module: &vm,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    buffers: &layouts,
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode: match d.side {
                        0 => Some(wgpu::Face::Back),
                        1 => Some(wgpu::Face::Front),
                        _ => None,
                    },
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(d.depth_write),
                    depth_compare: Some(if d.depth_test {
                        wgpu::CompareFunction::LessEqual
                    } else {
                        wgpu::CompareFunction::Always
                    }),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: samples,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &fm,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: r.hdr,
                        blend: blend(d),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
            let buffers = g
                .attributes
                .iter()
                .map(|a| {
                    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("vfx attribute"),
                        contents: bytemuck::cast_slice(&a.data),
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    })
                })
                .collect();
            let index = (!g.indices.is_empty()).then(|| {
                (
                    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("vfx indices"),
                        contents: bytemuck::cast_slice(&g.indices),
                        usage: wgpu::BufferUsages::INDEX,
                    }),
                    g.indices.len() as u32,
                )
            });
            let textures = tl.as_ref().map(|t| {
                let views: Vec<wgpu::TextureView> = d
                    .textures
                    .iter()
                    .map(|n| {
                        if let Some(v) = r.vfx_texture_view(n) {
                            return v.clone();
                        }
                        // crimson-slash-hit's procedural atlas (FATE-130).
                        let td = if n == crate::vfx::crimson::ATLAS_UNIFORM {
                            crate::vfx::crimson::atlas().clone()
                        } else {
                            crate::TextureData::solid([255; 4])
                        };
                        let mips = crate::textures::mip_chain(&td);
                        let tex = device.create_texture(&wgpu::TextureDescriptor {
                            label: Some(n),
                            size: wgpu::Extent3d {
                                width: td.width,
                                height: td.height,
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: mips.len() as u32,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: if td.srgb {
                                wgpu::TextureFormat::Rgba8UnormSrgb
                            } else {
                                wgpu::TextureFormat::Rgba8Unorm
                            },
                            usage: wgpu::TextureUsages::TEXTURE_BINDING
                                | wgpu::TextureUsages::COPY_DST,
                            view_formats: &[],
                            texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2),
                        });
                        let (mut w, mut h) = (td.width, td.height);
                        for (level, data) in mips.iter().enumerate() {
                            r.queue.write_texture(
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
                        tex.create_view(&Default::default())
                    })
                    .collect();
                let entries: Vec<wgpu::BindGroupEntry<'_>> = views
                    .iter()
                    .enumerate()
                    .flat_map(|(i, v)| {
                        [
                            wgpu::BindGroupEntry {
                                binding: (i * 2) as u32,
                                resource: wgpu::BindingResource::TextureView(v),
                            },
                            wgpu::BindGroupEntry {
                                binding: (i * 2 + 1) as u32,
                                resource: wgpu::BindingResource::Sampler(&r.material_sampler),
                            },
                        ]
                    })
                    .collect();
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("vfx textures"),
                    layout: t,
                    entries: &entries,
                })
            });
            GpuDraw {
                pipeline,
                buffers,
                names: g.attributes.iter().map(|a| a.name.clone()).collect(),
                textures,
                index,
                vertex_count: g.vertex_count,
            }
        }
    }
}

/// Rows of a baked meteor texture decoded per prewarm slice, and of a mip
/// level built per slice: under 1.5 ms each in the browser (an sRGB mip row
/// of the 512² level costs about 0.34 ms in wasm).
const DECODE_ROWS: u32 = 64;
const MIP_ROWS: u32 = 4;

use crate::vfx::meteor::MeteorTexture;

/// A meteor texture on its way into the cache.
enum TexStage {
    /// Decoding the baked PNG a band of rows at a time.
    Decode {
        reader: Box<png::Reader<std::io::Cursor<Vec<u8>>>>,
        out: Vec<u8>,
        size: (u32, u32),
        rows: u32,
    },
    /// Building the mip chain a band at a time; `levels` holds the done ones.
    Mips {
        levels: Vec<Vec<u8>>,
        size: (u32, u32),
        next: Vec<u8>,
        row: u32,
    },
}

/// What one texture slice did.
#[derive(Copy, Clone, PartialEq, Eq)]
enum Slice {
    /// Some rows done.
    Progress,
    /// The texture is cached.
    Done,
    /// Its baked PNG has not been provided yet.
    Waiting,
}

/// The VFX prewarm's progress (FATE-37 playtest: the first meteor-strike
/// cost 1.08 s in one frame on the web, 1.33 s of it painting textures).
#[derive(Default)]
pub(super) struct VfxWarm {
    /// The texture being made, if any.
    tex: Option<(MeteorTexture, TexStage)>,
    /// Baked PNGs the client has provided, not yet decoded.
    sources: std::collections::HashMap<MeteorTexture, Vec<u8>>,
    /// Effect index, id, sample count and the draws built so far.
    partial: Option<(usize, String, u32, Vec<GpuDraw>)>,
    /// How long the last slice took, ms (to stop before overrunning).
    last_slice_ms: f64,
    /// Natively, effects whose pipelines are compiling on the job pool
    /// (FATE-131): index, id, sample count and the job.
    #[cfg(not(target_arch = "wasm32"))]
    jobs: Vec<(usize, String, u32, fate_core::JobHandle<Vec<GpuDraw>>)>,
}

impl Renderer {
    /// Hands the renderer a meteor texture's baked PNG
    /// ([`MeteorTexture::asset_path`]); the prewarm decodes it a band at a
    /// time. Without it, a meteor-strike paints its textures when first
    /// drawn (over a second).
    pub fn provide_vfx_texture(&mut self, kind: MeteorTexture, png: Vec<u8>) {
        if !self.vfx_textures.contains_key(&kind) {
            self.vfx_warm.sources.insert(kind, png);
        }
    }

    /// Uploads a finished meteor texture and its mips into the cache.
    fn cache_vfx_texture(
        &mut self,
        kind: MeteorTexture,
        srgb: bool,
        levels: &[Vec<u8>],
        size: (u32, u32),
    ) {
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vfx meteor texture"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: if srgb {
                wgpu::TextureFormat::Rgba8UnormSrgb
            } else {
                wgpu::TextureFormat::Rgba8Unorm
            },
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2),
        });
        let (mut w, mut h) = size;
        for (level, data) in levels.iter().enumerate() {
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
        self.vfx_textures
            .insert(kind, tex.create_view(&Default::default()));
    }

    /// The meteor textures `e` samples that are not cached yet.
    fn vfx_missing_textures(&self, e: &PortedEffect) -> Vec<MeteorTexture> {
        let mut out = Vec::new();
        for n in e.draws.iter().flat_map(|d| &d.textures) {
            if let Some(k) = MeteorTexture::for_uniform(n)
                && !self.vfx_textures.contains_key(&k)
                && !out.contains(&k)
            {
                out.push(k);
            }
        }
        out
    }

    /// Advances the texture `kind` by one slice.
    fn vfx_texture_slice(&mut self, kind: MeteorTexture) -> Slice {
        let _span = fate_core::prof::span("render vfx texture slice");
        let stage = match self.vfx_warm.tex.take() {
            Some((k, st)) if k == kind => st,
            other => {
                self.vfx_warm.tex = other;
                let Some(png) = self.vfx_warm.sources.remove(&kind) else {
                    return Slice::Waiting;
                };
                let reader = png::Decoder::new(std::io::Cursor::new(png)).read_info();
                match reader {
                    Ok(r) => {
                        let size = (r.info().width, r.info().height);
                        TexStage::Decode {
                            reader: Box::new(r),
                            out: Vec::with_capacity((size.0 * size.1 * 4) as usize),
                            size,
                            rows: 0,
                        }
                    }
                    Err(e) => {
                        tracing::warn!("{}: {e}; painting it", kind.asset_path());
                        self.vfx_texture_paint(kind);
                        return Slice::Done;
                    }
                }
            }
        };
        let next = match stage {
            TexStage::Decode {
                mut reader,
                mut out,
                size,
                mut rows,
            } => {
                let end = (rows + DECODE_ROWS).min(size.1);
                while rows < end {
                    let Ok(Some(row)) = reader.next_row() else {
                        tracing::warn!("{}: short PNG; painting it", kind.asset_path());
                        self.vfx_texture_paint(kind);
                        return Slice::Done;
                    };
                    out.extend_from_slice(row.data());
                    rows += 1;
                }
                if rows < size.1 {
                    TexStage::Decode {
                        reader,
                        out,
                        size,
                        rows,
                    }
                } else {
                    TexStage::Mips {
                        levels: vec![out],
                        size,
                        next: Vec::new(),
                        row: 0,
                    }
                }
            }
            TexStage::Mips {
                mut levels,
                size,
                mut next,
                row,
            } => {
                // The level being built is half the last one's size.
                let lw = (size.0 >> (levels.len() - 1)).max(1);
                let lh = (size.1 >> (levels.len() - 1)).max(1);
                let nh = (lh / 2).max(1);
                let end = (row + MIP_ROWS).min(nh);
                let src = levels.last().expect("level 0 exists");
                crate::textures::mip_rows(src, lw, lh, kind.srgb(), row..end, &mut next);
                if end < nh {
                    TexStage::Mips {
                        levels,
                        size,
                        next,
                        row: end,
                    }
                } else {
                    levels.push(std::mem::take(&mut next));
                    if lw <= 2 && lh <= 2 {
                        self.cache_vfx_texture(kind, kind.srgb(), &levels, size);
                        return Slice::Done;
                    }
                    TexStage::Mips {
                        levels,
                        size,
                        next,
                        row: 0,
                    }
                }
            }
        };
        self.vfx_warm.tex = Some((kind, next));
        Slice::Progress
    }

    /// Paints `kind` and caches it (no baked PNG: slow).
    fn vfx_texture_paint(&mut self, kind: MeteorTexture) {
        let t = kind.generate();
        let levels = crate::textures::mip_chain(&t);
        self.cache_vfx_texture(kind, t.srgb, &levels, (t.width, t.height));
    }

    /// Makes `kind` at once (asked for before the prewarm finished it):
    /// from the baked PNG when provided, carrying on from any progress, else
    /// painted.
    fn vfx_texture_now(&mut self, kind: MeteorTexture) {
        let _span = fate_core::prof::span("render vfx texture paint");
        loop {
            match self.vfx_texture_slice(kind) {
                Slice::Done => return,
                Slice::Progress => {}
                Slice::Waiting => {
                    self.vfx_texture_paint(kind);
                    return;
                }
            }
        }
    }

    /// Builds the GPU side of `m`'s loaded effects ahead of their first use,
    /// in slices (a band of a baked texture's rows, a mip band, one draw's
    /// shaders and pipeline) until `budget_ms` has passed by `clock` (ms;
    /// the client's, so it works in the browser). Returns true once
    /// everything is built. A slice is never cut short, so one may run a
    /// little over. An effect whose baked textures have not been provided
    /// yet waits while the others build. Effects asked for before the
    /// prewarm reaches them are finished by [`Self::queue_vfx`], from where
    /// the prewarm left off.
    ///
    /// With `draws_too` false only the textures are made: on native
    /// backends a pipeline compiles synchronously (Metal: up to 150 ms for
    /// some effects), so building every effect up front would add hitches
    /// for effects the scene may never use; in the browser compiling is
    /// asynchronous and a draw costs about 0.1 ms of the frame.
    pub fn prewarm_vfx(
        &mut self,
        m: &VfxManager,
        clock: impl Fn() -> f64,
        budget_ms: f64,
        draws_too: bool,
    ) -> bool {
        let t0 = clock();
        let spent = || clock() - t0;
        // The browser builds draws on this thread, a slice at a time.
        #[cfg(target_arch = "wasm32")]
        if !crate::vfx::crimson::prepare_atlas(|| spent() >= budget_ms) {
            return false;
        }
        let mut blocked: Vec<usize> = Vec::new();
        let mut built = 0;
        loop {
            // Its cost here is a tenth of a millisecond, but the browser's
            // GPU process then translates the shaders and makes the pipeline,
            // 2 to 3 ms that no clock on this thread shows (FATE-65).
            if built == WEB_DRAWS_PER_FRAME {
                return false;
            }
            let Some(i) = (0..m.effects.len())
                .find(|&i| !blocked.contains(&i) && self.vfx_stale(i, &m.effects[i]))
            else {
                // Done when nothing waits on a texture still to come.
                return blocked
                    .iter()
                    .all(|&i| self.vfx_missing_textures(&m.effects[i]).is_empty());
            };
            // Stop before a slice that would overrun the budget, judging it
            // by the last one (the first slice of a frame always runs).
            let used = spent();
            if used > 0.0 && used + self.vfx_warm.last_slice_ms > budget_ms {
                return false;
            }
            let e = &m.effects[i];
            let Some(src) = crate::vfx::ported(&e.id) else {
                blocked.push(i);
                continue;
            };
            if let Some(&k) = self.vfx_missing_textures(e).first() {
                let ts = clock();
                if self.vfx_texture_slice(k) == Slice::Waiting {
                    blocked.push(i);
                }
                self.vfx_warm.last_slice_ms = clock() - ts;
                continue;
            }
            if !draws_too {
                // Natively a pipeline compiles synchronously, so they compile
                // on the job pool and are installed when done (FATE-131).
                #[cfg(not(target_arch = "wasm32"))]
                self.start_vfx_job(i, e, src);
                blocked.push(i);
                continue;
            }
            let samples = self.eff.samples;
            let mut draws = match self.vfx_warm.partial.take() {
                Some((pi, id, ps, d)) if pi == i && id == e.id && ps == samples => d,
                _ => Vec::new(),
            };
            let ts = clock();
            draws.push(build_draw(&self.vfx_build(), e, src, draws.len()));
            built += 1;
            self.vfx_warm.last_slice_ms = clock() - ts;
            if draws.len() == e.draws.len() {
                self.install_vfx(
                    i,
                    GpuEffect {
                        id: e.id.clone(),
                        samples,
                        draws,
                    },
                );
            } else {
                self.vfx_warm.partial = Some((i, e.id.clone(), samples, draws));
            }
        }
    }

    /// Starts compiling effect `i`'s pipelines on the job pool, once.
    #[cfg(not(target_arch = "wasm32"))]
    fn start_vfx_job(
        &mut self,
        i: usize,
        e: &PortedEffect,
        src: &'static crate::vfx::PortedSource,
    ) {
        let samples = self.eff.samples;
        if self
            .vfx_warm
            .jobs
            .iter()
            .any(|(ji, id, s, _)| *ji == i && *id == e.id && *s == samples)
        {
            return;
        }
        let cx = self.vfx_build();
        let effect = e.clone();
        let job = fate_core::JobPool::global().spawn(move || {
            (0..effect.draws.len())
                .map(|k| build_draw(&cx, &effect, src, k))
                .collect()
        });
        self.vfx_warm.jobs.push((i, e.id.clone(), samples, job));
    }

    /// Installs the pipeline jobs that finished (all of them, waiting, when
    /// `wait`); drops jobs for effects that changed meanwhile.
    #[cfg(not(target_arch = "wasm32"))]
    fn poll_vfx_jobs(&mut self, m: &VfxManager, wait: bool) {
        let samples = self.eff.samples;
        for (i, id, s, job) in std::mem::take(&mut self.vfx_warm.jobs) {
            let valid = s == samples && m.effects.get(i).is_some_and(|e| e.id == id);
            let mut job = job;
            let (done, job) = if wait && valid {
                (Some(job.join()), None)
            } else {
                let d = job.try_take();
                (d, Some(job))
            };
            match done {
                Some(draws) if valid && m.effects.get(i).is_some_and(|e| self.vfx_stale(i, e)) => {
                    self.install_vfx(i, GpuEffect { id, samples, draws });
                }
                Some(_) => {}
                None if valid => {
                    if let Some(job) = job {
                        self.vfx_warm.jobs.push((i, id, s, job));
                    }
                }
                // Changed effect: let the job finish and drop the result.
                None => {}
            }
        }
    }

    fn vfx_stale(&self, i: usize, e: &PortedEffect) -> bool {
        self.vfx
            .get(i)
            .is_none_or(|g| g.id != e.id || g.samples != self.eff.samples)
            && crate::vfx::ported(&e.id).is_some()
    }

    fn install_vfx(&mut self, i: usize, g: GpuEffect) {
        if i < self.vfx.len() {
            self.vfx[i] = g;
        } else {
            // Effects are loaded in order, so the ones before `i` exist.
            while self.vfx.len() < i {
                self.vfx.push(GpuEffect {
                    id: String::new(),
                    samples: 0,
                    draws: Vec::new(),
                });
            }
            self.vfx.push(g);
        }
    }

    /// Queues `m`'s live effects into `f`, building the GPU side of any
    /// drawn for the first time (or finishing what the prewarm started).
    /// Effects only loaded, not drawn, are left to [`Self::prewarm_vfx`].
    pub fn queue_vfx(&mut self, f: &mut Frame, m: &VfxManager) {
        #[cfg(not(target_arch = "wasm32"))]
        self.poll_vfx_jobs(m, false);
        let (w, h) = self.size();
        let cmds = m.draws_scaled(&f.camera, w as f32 / h.max(1) as f32, self.eff.vfx_density);
        let mut drawn: Vec<usize> = cmds.iter().map(|c| c.effect).collect();
        drawn.sort_unstable();
        drawn.dedup();
        for i in drawn {
            let Some(e) = m.effects.get(i) else { continue };
            if !self.vfx_stale(i, e) {
                continue;
            }
            let Some(src) = crate::vfx::ported(&e.id) else {
                continue;
            };
            for k in self.vfx_missing_textures(e) {
                self.vfx_texture_now(k);
            }
            // A pipeline job already running for it: wait for that, which is
            // shorter than compiling again.
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.poll_vfx_jobs(m, true);
                if !self.vfx_stale(i, e) {
                    continue;
                }
            }
            let samples = self.eff.samples;
            let mut draws = match self.vfx_warm.partial.take() {
                Some((pi, id, ps, d)) if pi == i && id == e.id && ps == samples => d,
                other => {
                    self.vfx_warm.partial = other;
                    Vec::new()
                }
            };
            let cx = self.vfx_build();
            for k in draws.len()..e.draws.len() {
                draws.push(build_draw(&cx, e, src, k));
            }
            self.install_vfx(
                i,
                GpuEffect {
                    id: e.id.clone(),
                    samples,
                    draws,
                },
            );
        }
        f.vfx = cmds;
    }

    /// Writes the frame's VFX uniform blocks; returns the bind group.
    pub(super) fn vfx_prepare(&mut self, cmds: &[VfxDrawCmd]) -> Option<wgpu::BindGroup> {
        if cmds.is_empty() {
            return None;
        }
        let mut bytes = vec![0u8; cmds.len() * UNIFORM_STRIDE as usize];
        for (i, c) in cmds.iter().enumerate() {
            let o = i * UNIFORM_STRIDE as usize;
            let n = c.uniforms.len().min(UNIFORM_STRIDE as usize);
            bytes[o..o + n].copy_from_slice(&c.uniforms[..n]);
        }
        self.vfx_uniforms.write(&self.device, &self.queue, &bytes);
        // Per-instance data that changed this frame (meteor-strike).
        for c in cmds.iter().filter(|c| !c.dynamic.is_empty()) {
            let Some(d) = self.vfx.get(c.effect).and_then(|e| e.draws.get(c.draw)) else {
                continue;
            };
            for (name, data) in &c.dynamic {
                if let Some(i) = d.names.iter().position(|n| n == name) {
                    let room = d.buffers[i].size() as usize / 4;
                    let n = data.len().min(room);
                    self.queue
                        .write_buffer(&d.buffers[i], 0, bytemuck::cast_slice(&data[..n]));
                }
            }
        }
        Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vfx"),
            layout: &self.vfx_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &self.vfx_uniforms.buf,
                    offset: 0,
                    size: wgpu::BufferSize::new(UNIFORM_STRIDE),
                }),
            }],
        }))
    }

    /// Records the VFX draws into the scene pass; returns draw calls.
    pub(super) fn vfx_draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        cmds: &[VfxDrawCmd],
        bind: &wgpu::BindGroup,
    ) -> u32 {
        let mut calls = 0;
        let mut bound: Option<(usize, usize)> = None;
        for (i, c) in cmds.iter().enumerate() {
            let Some(d) = self.vfx.get(c.effect).and_then(|e| e.draws.get(c.draw)) else {
                continue;
            };
            let key = (c.effect, c.draw);
            if bound != Some(key) {
                pass.set_pipeline(&d.pipeline);
                if let Some(t) = &d.textures {
                    pass.set_bind_group(1, t, &[]);
                }
                for (slot, b) in d.buffers.iter().enumerate() {
                    pass.set_vertex_buffer(slot as u32, b.slice(..));
                }
                if let Some((ib, _)) = &d.index {
                    pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                }
                bound = Some(key);
            }
            pass.set_bind_group(0, bind, &[(i as u64 * UNIFORM_STRIDE) as u32]);
            let instances = c.instances.unwrap_or(1);
            match &d.index {
                Some((_, n)) => {
                    let count = c.count.map_or(*n, |k| k.min(*n));
                    pass.draw_indexed(0..count, 0, 0..instances);
                }
                None => {
                    let count = c.count.map_or(d.vertex_count, |k| k.min(d.vertex_count));
                    pass.draw(0..count, 0..instances);
                }
            }
            calls += 1;
        }
        calls
    }
}

/// The impact-frame passes (FATE-105).
pub(super) struct ImpactGpu {
    layout: wgpu::BindGroupLayout,
    pipelines: Vec<wgpu::RenderPipeline>,
    uniforms: wgpu::Buffer,
    subject: wgpu::TextureView,
}

impl ImpactGpu {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, hdr: wgpu::TextureFormat) -> Self {
        let tex = |b| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let smp = |b| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("impact frame"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex(1),
                smp(2),
                tex(3),
                smp(4),
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("impact frame"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let vs = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("impact vertex"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(crate::vfx::impact::VERTEX)),
        });
        let pipelines = crate::vfx::impact::SHADERS
            .iter()
            .map(|src| {
                let fs = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("impact frame"),
                    source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(src)),
                });
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("impact frame"),
                    layout: Some(&pl),
                    vertex: wgpu::VertexState {
                        module: &vs,
                        entry_point: Some("main"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &fs,
                        entry_point: Some("main"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: hdr,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            })
            .collect();
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("impact uniforms"),
            size: crate::vfx::impact::LAYOUT.size as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let subject = device
            .create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some("impact subject (none)"),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &[0, 0, 0, 255],
            )
            .create_view(&Default::default());
        Self {
            layout,
            pipelines,
            uniforms,
            subject,
        }
    }
}

impl Renderer {
    /// Runs the impact-frame pass from `src` into `dst`, if the frame has
    /// one; returns whether it ran.
    pub(super) fn impact_pass(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        f: &Frame,
        src: &wgpu::TextureView,
        dst: &wgpu::TextureView,
    ) -> bool {
        let Some(fx) = &f.impact else { return false };
        let Some(pass) = fx.pass() else { return false };
        if self.impact.is_none() {
            self.impact = Some(ImpactGpu::new(
                &self.device,
                &self.queue,
                self.pipes.formats.hdr,
            ));
        }
        let (w, h) = self.size();
        let ig = self.impact.as_ref().expect("built above");
        self.queue
            .write_buffer(&ig.uniforms, 0, &fx.write_block([w as f32, h as f32]));
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("impact frame"),
            layout: &ig.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: ig.uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(src),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.linear_clamp),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&ig.subject),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&self.linear_clamp),
                },
            ],
        });
        let pipe = &ig.pipelines[match pass {
            crate::vfx::impact::ImpactPass::Brush => 0,
            crate::vfx::impact::ImpactPass::Clean => 1,
            crate::vfx::impact::ImpactPass::Terminal => 2,
        }];
        let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("impact frame"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: dst,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rp.set_pipeline(pipe);
        rp.set_bind_group(0, &bind, &[]);
        rp.draw(0..3, 0..1);
        true
    }
}
