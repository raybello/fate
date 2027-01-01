//! The egui painter (FATE-38): draws the HUD and menus from egui's clipped
//! meshes in the present pass, after the overlay.

use std::borrow::Cow;
use std::collections::BTreeMap;

use super::{Renderer, Stream};
use crate::Frame;

pub(super) struct UiPainter {
    pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    bind: wgpu::BindGroup,
    tex_layout: wgpu::BindGroupLayout,
    sampler_linear: wgpu::Sampler,
    sampler_nearest: wgpu::Sampler,
    sampler_repeat: wgpu::Sampler,
    textures: BTreeMap<egui::TextureId, (wgpu::Texture, wgpu::BindGroup)>,
    pending_free: Vec<egui::TextureId>,
    vertices: Stream,
    indices: Stream,
    verts_scratch: Vec<egui::epaint::Vertex>,
    idx_scratch: Vec<u32>,
    runs: Vec<(egui::Rect, egui::TextureId, u32, u32)>,
    last_uniform: [f32; 4],
    next_user: u64,
}

fn id_key(id: egui::TextureId) -> (u8, u64) {
    match id {
        egui::TextureId::Managed(n) => (0, n),
        egui::TextureId::User(n) => (1, n),
    }
}

impl UiPainter {
    pub fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Self {
        let ubl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ui"),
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
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ui texture"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ui uniforms"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ui"),
            layout: &ubl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ui"),
            bind_group_layouts: &[Some(&ubl), Some(&tex_layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ui"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("../shaders/ui.wgsl"))),
        });
        let attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ui"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<egui::epaint::Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attrs,
                })],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = |f, a| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("ui"),
                address_mode_u: a,
                address_mode_v: a,
                mag_filter: f,
                min_filter: f,
                ..Default::default()
            })
        };
        let clamp = wgpu::AddressMode::ClampToEdge;
        Self {
            pipeline,
            uniforms,
            bind,
            tex_layout,
            sampler_linear: sampler(wgpu::FilterMode::Linear, clamp),
            sampler_nearest: sampler(wgpu::FilterMode::Nearest, clamp),
            sampler_repeat: sampler(wgpu::FilterMode::Linear, wgpu::AddressMode::Repeat),
            textures: BTreeMap::new(),
            pending_free: Vec::new(),
            vertices: Stream::new(device, "ui vertices", wgpu::BufferUsages::VERTEX),
            indices: Stream::new(device, "ui indices", wgpu::BufferUsages::INDEX),
            verts_scratch: Vec::new(),
            idx_scratch: Vec::new(),
            runs: Vec::new(),
            last_uniform: [0.0; 4],
            next_user: 1,
        }
    }

    fn create(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        id: egui::TextureId,
        size: [usize; 2],
        pixels: &[u8],
        nearest: bool,
    ) {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ui texture"),
            size: wgpu::Extent3d {
                width: size[0] as u32,
                height: size[1] as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2),
        });
        write(queue, &tex, [0, 0], size, pixels);
        let view = tex.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ui texture"),
            layout: &self.tex_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    // egui's atlas clamps; our own images (icons, which
                    // have transparent margins, and the panel grain) tile.
                    resource: wgpu::BindingResource::Sampler(match id {
                        egui::TextureId::User(_) => &self.sampler_repeat,
                        _ if nearest => &self.sampler_nearest,
                        _ => &self.sampler_linear,
                    }),
                },
            ],
        });
        self.textures.insert(id, (tex, bind));
    }
}

/// Straight to premultiplied alpha, in gamma space as egui blends.
fn premultiply(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[r, g, b, a]| {
            let k = u16::from(a);
            let m = |c: u8| ((u16::from(c) * k + 127) / 255) as u8;
            [m(r), m(g), m(b), a]
        })
        .collect()
}

fn write(
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    origin: [usize; 2],
    size: [usize; 2],
    pixels: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: origin[0] as u32,
                y: origin[1] as u32,
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * size[0] as u32),
            rows_per_image: Some(size[1] as u32),
        },
        wgpu::Extent3d {
            width: size[0] as u32,
            height: size[1] as u32,
            depth_or_array_layers: 1,
        },
    );
}

impl Renderer {
    fn ui_painter(&mut self) -> &mut UiPainter {
        if self.ui.is_none() {
            self.ui = Some(UiPainter::new(&self.device, self.config.format));
        }
        self.ui.as_mut().expect("created above")
    }

    /// Applies egui's texture changes (call once per frame with
    /// `FullOutput::textures_delta`, before [`Renderer::end_frame`]).
    pub fn update_ui_textures(&mut self, delta: &egui::TexturesDelta) {
        let (device, queue) = (self.device.clone(), self.queue.clone());
        let p = self.ui_painter();
        for (id, d) in delta
            .set
            .iter()
            .flat_map(|(id, ds)| ds.iter().map(move |d| (id, d)))
        {
            let egui::ImageData::Color(img) = &d.image;
            let pixels: &[u8] = bytemuck::cast_slice(img.pixels());
            let nearest = d.options.magnification == egui::TextureFilter::Nearest;
            match d.pos {
                Some(pos) => {
                    if let Some((tex, _)) = p.textures.get(id) {
                        write(&queue, tex, pos, img.resolution(), pixels);
                    }
                }
                None => p.create(&device, &queue, *id, img.resolution(), pixels, nearest),
            }
        }
        p.pending_free.extend(delta.free.iter().copied());
    }

    /// Registers an image (an icon) for egui and returns its texture id.
    pub fn register_ui_image(&mut self, t: &crate::TextureData) -> egui::TextureId {
        let (device, queue) = (self.device.clone(), self.queue.clone());
        let p = self.ui_painter();
        let id = egui::TextureId::User(p.next_user);
        p.next_user += 1;
        // PNGs carry straight alpha; egui blends premultiplied (gamma space).
        let rgba = premultiply(&t.rgba);
        p.create(
            &device,
            &queue,
            id,
            [t.width as usize, t.height as usize],
            &rgba,
            false,
        );
        id
    }

    /// Replaces the pixels of an image from [`Self::register_ui_image`]
    /// (same id; the size may change).
    pub fn update_ui_image(&mut self, id: egui::TextureId, t: &crate::TextureData) {
        let (device, queue) = (self.device.clone(), self.queue.clone());
        let rgba = premultiply(&t.rgba);
        self.ui_painter().create(
            &device,
            &queue,
            id,
            [t.width as usize, t.height as usize],
            &rgba,
            false,
        );
    }

    /// Records the frame's UI meshes into the present pass.
    pub(super) fn ui_draw(&mut self, pass: &mut wgpu::RenderPass<'_>, f: &Frame) -> u32 {
        let (ppp, reuse) = match (&f.ui, f.ui_reuse) {
            (Some((_, ppp)), _) => (*ppp, false),
            (None, Some(ppp)) => (ppp, true),
            (None, None) => return 0,
        };
        let (w, h) = self.size();
        let manual = self.manual_srgb;
        let (device, queue) = (self.device.clone(), self.queue.clone());
        let Some(p) = self.ui.as_mut() else { return 0 };
        if !reuse {
            let Some((prims, _)) = &f.ui else { return 0 };
            p.verts_scratch.clear();
            p.idx_scratch.clear();
            p.runs.clear();
            for cp in prims {
                if let egui::epaint::Primitive::Mesh(m) = &cp.primitive {
                    let base = p.verts_scratch.len() as u32;
                    let first = p.idx_scratch.len() as u32;
                    p.verts_scratch.extend_from_slice(&m.vertices);
                    p.idx_scratch.extend(m.indices.iter().map(|i| i + base));
                    p.runs
                        .push((cp.clip_rect, m.texture_id, first, m.indices.len() as u32));
                }
            }
            if !p.runs.is_empty() {
                p.vertices
                    .write(&device, &queue, bytemuck::cast_slice(&p.verts_scratch));
                p.indices
                    .write(&device, &queue, bytemuck::cast_slice(&p.idx_scratch));
            }
        }
        if p.runs.is_empty() {
            return 0;
        }
        let u = [
            w as f32 / ppp,
            h as f32 / ppp,
            f32::from(u8::from(manual)),
            0.0,
        ];
        if u != p.last_uniform {
            p.last_uniform = u;
            queue.write_buffer(&p.uniforms, 0, bytemuck::cast_slice(&u));
        }
        pass.set_pipeline(&p.pipeline);
        pass.set_bind_group(0, &p.bind, &[]);
        pass.set_vertex_buffer(0, p.vertices.buf.slice(..));
        pass.set_index_buffer(p.indices.buf.slice(..), wgpu::IndexFormat::Uint32);
        let mut calls = 0;
        for &(clip, tex, first, n) in &p.runs {
            let x0 = (clip.min.x * ppp).round().clamp(0.0, w as f32) as u32;
            let y0 = (clip.min.y * ppp).round().clamp(0.0, h as f32) as u32;
            let x1 = (clip.max.x * ppp).round().clamp(0.0, w as f32) as u32;
            let y1 = (clip.max.y * ppp).round().clamp(0.0, h as f32) as u32;
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let Some((_, bind)) = p.textures.get(&tex) else {
                continue;
            };
            pass.set_scissor_rect(x0, y0, x1 - x0, y1 - y0);
            pass.set_bind_group(1, bind, &[]);
            pass.draw_indexed(first..first + n, 0, 0..1);
            calls += 1;
        }
        pass.set_scissor_rect(0, 0, w, h);
        let _ = id_key;
        calls
    }

    /// Frees textures egui released this frame (after it was drawn).
    pub(super) fn ui_end_frame(&mut self) {
        if let Some(p) = self.ui.as_mut() {
            for id in std::mem::take(&mut p.pending_free) {
                p.textures.remove(&id);
            }
        }
    }
}
