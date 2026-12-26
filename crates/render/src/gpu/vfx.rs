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
    pub(super) half_res: bool,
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

/// Premultiplied-compatible blend state for the half-resolution VFX target.
fn blend_half(d: &DrawDesc) -> Option<wgpu::BlendState> {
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
            alpha: comp(F::Zero, F::One),
        }),
        5 => {
            let (s, t) = (
                factor(d.blend_src.unwrap_or(204)),
                factor(d.blend_dst.unwrap_or(205)),
            );
            let alpha = if t == F::One {
                comp(F::Zero, F::One)
            } else {
                comp(s, t)
            };
            Some(wgpu::BlendState {
                color: comp(s, t),
                alpha,
            })
        }
        _ => Some(wgpu::BlendState {
            color: comp(F::SrcAlpha, F::OneMinusSrcAlpha),
            alpha: comp(F::One, F::OneMinusSrcAlpha),
        }),
    }
}

/// A library texture by uniform name (only meteor-strike has any).
fn texture_for(name: &str) -> crate::TextureData {
    match name {
        "uMap" => crate::vfx::meteor::rune_texture(1024),
        "uCraterMap" => crate::vfx::meteor::crater_texture(1024),
        _ => crate::TextureData::solid([255; 4]),
    }
}

fn build(r: &Renderer, e: &PortedEffect, src: &crate::vfx::PortedSource) -> GpuEffect {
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
    let half_res = crate::vfx::is_half_res(&e.id);
    let samples = if half_res { 1 } else { r.eff.samples };
    let draws = e
        .draws
        .iter()
        .zip(&e.geometry)
        .zip(src.shaders)
        .map(|((d, g), (vs, fs))| {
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
                        format: r.pipes.formats.hdr,
                        blend: if half_res { blend_half(d) } else { blend(d) },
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
                        let td = texture_for(n);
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
        })
        .collect();
    GpuEffect {
        id: e.id.clone(),
        samples: r.eff.samples,
        half_res,
        draws,
    }
}

impl Renderer {
    /// Queues `m`'s live effects into `f`, building GPU resources for
    /// effects drawn for the first time.
    pub fn queue_vfx(&mut self, f: &mut Frame, m: &VfxManager) {
        for (i, e) in m.effects.iter().enumerate() {
            let stale = self
                .vfx
                .get(i)
                .is_none_or(|g| g.id != e.id || g.samples != self.eff.samples);
            if stale && let Some(src) = crate::vfx::ported(&e.id) {
                let g = build(self, e, src);
                if i < self.vfx.len() {
                    self.vfx[i] = g;
                } else {
                    self.vfx.push(g);
                }
            }
        }
        let (w, h) = self.size();
        f.vfx = m.draws_scaled(&f.camera, w as f32 / h.max(1) as f32, self.eff.vfx_density);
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

    /// Records VFX draws into a pass (`want_half` selects half-res vs full-res
    /// effects); returns draw calls.
    pub(super) fn vfx_draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        cmds: &[VfxDrawCmd],
        bind: &wgpu::BindGroup,
        want_half: bool,
    ) -> u32 {
        let mut calls = 0;
        let mut bound: Option<(usize, usize)> = None;
        for (i, c) in cmds.iter().enumerate() {
            let Some(eff) = self.vfx.get(c.effect) else {
                continue;
            };
            if eff.half_res != want_half {
                continue;
            }
            let Some(d) = eff.draws.get(c.draw) else {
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
