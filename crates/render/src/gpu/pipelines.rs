//! Shader modules, bind group layouts and render pipelines.

use std::borrow::Cow;

use super::{DEPTH, LDR, SHADOW, TerrainVertex, Vertex, WaterVertex};
use crate::particles::ParticleRaw;
use crate::{InstanceRaw, RectRaw, TerrainInstanceRaw, TreadInstanceRaw};

pub(super) const COMMON: &str = include_str!("../shaders/common.wgsl");
pub(super) const FULLSCREEN: &str = include_str!("../shaders/fullscreen.wgsl");
pub(super) const POST_PRELUDE: &str = include_str!("../shaders/post_prelude.wgsl");

/// Every shader as compiled: (label, source with its prelude).
pub(crate) fn sources() -> Vec<(&'static str, String)> {
    let scene = |s: &str| format!("{COMMON}\n{s}");
    let full = |s: &str| format!("{FULLSCREEN}\n{s}");
    vec![
        ("lit", scene(include_str!("../shaders/lit.wgsl"))),
        ("terrain", scene(include_str!("../shaders/terrain.wgsl"))),
        ("sky", scene(include_str!("../shaders/sky.wgsl"))),
        ("water", scene(include_str!("../shaders/water.wgsl"))),
        (
            "ground_decals",
            scene(include_str!("../shaders/ground_decals.wgsl")),
        ),
        (
            "particles",
            scene(include_str!("../shaders/particles.wgsl")),
        ),
        ("overlay", scene(include_str!("../shaders/overlay.wgsl"))),
        ("shadow", include_str!("../shaders/shadow.wgsl").to_string()),
        ("bloom", full(include_str!("../shaders/bloom.wgsl"))),
        ("dof", full(include_str!("../shaders/dof.wgsl"))),
        (
            "volumetric",
            scene(include_str!("../shaders/volumetric.wgsl")),
        ),
        ("exposure", full(include_str!("../shaders/exposure.wgsl"))),
        ("tonemap", full(include_str!("../shaders/tonemap.wgsl"))),
        ("present", full(include_str!("../shaders/present.wgsl"))),
        ("ui", include_str!("../shaders/ui.wgsl").to_string()),
    ]
}

/// The source of a registered post effect, with its preludes.
pub(crate) fn post_source(user: &str) -> String {
    format!("{FULLSCREEN}\n{POST_PRELUDE}\n{user}")
}

fn module(device: &wgpu::Device, label: &str, src: String) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(Cow::Owned(src)),
    })
}

pub(super) struct Layouts {
    pub scene: wgpu::BindGroupLayout,
    pub material: wgpu::BindGroupLayout,
    pub terrain: wgpu::BindGroupLayout,
    /// The water kinds' wave and colour parameters (FATE-137).
    pub water: wgpu::BindGroupLayout,
    pub light: wgpu::BindGroupLayout,
    pub fullscreen: wgpu::BindGroupLayout,
    /// Panel dents for the lit vertex shader (FATE-31) and the loading
    /// primer for its fragment shader (FATE-119).
    pub dents: wgpu::BindGroupLayout,
}

fn uniform(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn texture(binding: u32, dim: wgpu::TextureViewDimension) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: dim,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler(binding: u32, ty: wgpu::SamplerBindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(ty),
        count: None,
    }
}

impl Layouts {
    pub fn new(device: &wgpu::Device) -> Self {
        let vf = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let make = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let d2 = wgpu::TextureViewDimension::D2;
        Self {
            scene: make(
                "scene",
                &[
                    uniform(0, vf),
                    uniform(1, vf),
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2Array,
                            multisampled: false,
                        },
                        count: None,
                    },
                    sampler(3, wgpu::SamplerBindingType::Comparison),
                    texture(4, wgpu::TextureViewDimension::D3),
                    sampler(5, wgpu::SamplerBindingType::Filtering),
                ],
            ),
            material: make(
                "material",
                &[
                    texture(0, d2),
                    sampler(1, wgpu::SamplerBindingType::Filtering),
                ],
            ),
            terrain: make(
                "terrain",
                &[
                    texture(0, wgpu::TextureViewDimension::D2Array),
                    sampler(1, wgpu::SamplerBindingType::Filtering),
                    uniform(2, wgpu::ShaderStages::FRAGMENT),
                ],
            ),
            water: make("water", &[uniform(0, vf)]),
            light: make("light", &[uniform(0, wgpu::ShaderStages::VERTEX)]),
            dents: make(
                "dents",
                &[uniform(
                    0,
                    wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                )],
            ),
            fullscreen: make(
                "fullscreen",
                &[
                    texture(0, d2),
                    sampler(1, wgpu::SamplerBindingType::Filtering),
                    uniform(2, wgpu::ShaderStages::FRAGMENT),
                    texture(3, d2),
                    texture(4, d2),
                    texture(5, d2),
                ],
            ),
        }
    }
}

/// Formats and sample counts the pipelines are built for.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) struct Formats {
    pub hdr: wgpu::TextureFormat,
    pub surface: wgpu::TextureFormat,
    pub samples: u32,
}

pub(super) struct Pipelines {
    pub formats: Formats,
    pub lit: wgpu::RenderPipeline,
    pub lit_double: wgpu::RenderPipeline,
    /// See-through draws (FATE-158): the lit shader with a screen-door
    /// dither inside the frame's see-through circles.
    pub lit_cut: wgpu::RenderPipeline,
    pub lit_cut_double: wgpu::RenderPipeline,
    /// Tread meshes (FATE-135): the lit shader's tread entry points, with
    /// the wider tread instance.
    pub lit_tread: wgpu::RenderPipeline,
    pub terrain: wgpu::RenderPipeline,
    pub sky: wgpu::RenderPipeline,
    /// Water surfaces, alpha blended after the sky (FATE-137).
    pub water: wgpu::RenderPipeline,
    /// Water's first pass: the scene behind multiplied by what gets through
    /// the water (FATE-137 PR 3).
    pub water_tint: wgpu::RenderPipeline,
    pub particles_add: wgpu::RenderPipeline,
    pub particles_alpha: wgpu::RenderPipeline,
    /// Ground decals (FATE-161): instanced quads, alpha-blended over the
    /// opaque scene, depth-tested with a bias, never writing depth.
    pub ground_decals: wgpu::RenderPipeline,
    pub shadow_lit: wgpu::RenderPipeline,
    pub shadow_terrain: wgpu::RenderPipeline,
    pub bloom_prefilter: wgpu::RenderPipeline,
    pub bloom_down: wgpu::RenderPipeline,
    pub bloom_up: wgpu::RenderPipeline,
    pub dof_coc_down: wgpu::RenderPipeline,
    pub dof_bokeh: wgpu::RenderPipeline,
    pub dof_composite: wgpu::RenderPipeline,
    pub volumetric_march: wgpu::RenderPipeline,
    pub volumetric_godrays: wgpu::RenderPipeline,
    pub exposure: wgpu::RenderPipeline,
    pub tonemap: wgpu::RenderPipeline,
    pub present: wgpu::RenderPipeline,
    pub overlay: wgpu::RenderPipeline,
}

const VERTEX_ATTRS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Unorm8x4
];
const INSTANCE_ATTRS: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
    4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4,
    8 => Float32x4, 9 => Float32x4, 10 => Float32x4
];
const TREAD_INSTANCE_ATTRS: [wgpu::VertexAttribute; 10] = wgpu::vertex_attr_array![
    4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4,
    8 => Float32x4, 9 => Float32x4, 10 => Float32x4,
    11 => Float32x4, 12 => Float32x4, 13 => Float32x4
];
const TERRAIN_ATTRS: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Float32x3, 2 => Unorm8x4
];
const TERRAIN_INSTANCE_ATTRS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
    3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4
];
const WATER_ATTRS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Float32, 2 => Float32x2, 3 => Float32, 9 => Float32
];
const WATER_INSTANCE_ATTRS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
    4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Float32x4
];
const GROUND_DECAL_ATTRS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
    0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4
];
const PARTICLE_ATTRS: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
    0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4,
    4 => Float32x4, 5 => Float32x4
];
const RECT_ATTRS: [wgpu::VertexAttribute; 2] =
    wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4];

fn vb<'a>(
    stride: usize,
    step: wgpu::VertexStepMode,
    attrs: &'a [wgpu::VertexAttribute],
) -> Option<wgpu::VertexBufferLayout<'a>> {
    Some(wgpu::VertexBufferLayout {
        array_stride: stride as u64,
        step_mode: step,
        attributes: attrs,
    })
}

struct Desc<'a> {
    label: &'static str,
    layout: &'a wgpu::PipelineLayout,
    module: &'a wgpu::ShaderModule,
    vs: &'static str,
    fs: Option<&'static str>,
    buffers: &'a [Option<wgpu::VertexBufferLayout<'a>>],
    target: Option<wgpu::TextureFormat>,
    blend: Option<wgpu::BlendState>,
    cull: Option<wgpu::Face>,
    depth: Option<(bool, wgpu::CompareFunction, wgpu::DepthBiasState)>,
    depth_format: wgpu::TextureFormat,
    samples: u32,
}

fn build(device: &wgpu::Device, d: Desc<'_>) -> wgpu::RenderPipeline {
    let _span = fate_core::prof::span("render pipeline build");
    let targets = [d.target.map(|format| wgpu::ColorTargetState {
        format,
        blend: d.blend,
        write_mask: wgpu::ColorWrites::ALL,
    })];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(d.label),
        layout: Some(d.layout),
        vertex: wgpu::VertexState {
            module: d.module,
            entry_point: Some(d.vs),
            compilation_options: Default::default(),
            buffers: d.buffers,
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: d.cull,
            ..Default::default()
        },
        depth_stencil: d.depth.map(|(write, cmp, bias)| wgpu::DepthStencilState {
            format: d.depth_format,
            depth_write_enabled: Some(write),
            depth_compare: Some(cmp),
            stencil: Default::default(),
            bias,
        }),
        multisample: wgpu::MultisampleState {
            count: d.samples,
            ..Default::default()
        },
        fragment: d.fs.map(|fs| wgpu::FragmentState {
            module: d.module,
            entry_point: Some(fs),
            compilation_options: Default::default(),
            targets: if d.target.is_some() { &targets } else { &[] },
        }),
        multiview_mask: None,
        cache: None,
    })
}

const ADDITIVE: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

impl Pipelines {
    pub fn new(device: &wgpu::Device, l: &Layouts, formats: Formats) -> Self {
        let pl = |label, groups: &[&wgpu::BindGroupLayout]| {
            let groups: Vec<Option<&wgpu::BindGroupLayout>> =
                groups.iter().map(|g| Some(*g)).collect();
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &groups,
                immediate_size: 0,
            })
        };
        let scene_l = pl("scene", &[&l.scene]);
        let lit_l = pl("lit", &[&l.scene, &l.material, &l.dents]);
        let terrain_l = pl("terrain", &[&l.scene, &l.terrain]);
        let water_l = pl("water", &[&l.scene, &l.water]);
        let light_l = pl("shadow", &[&l.light]);
        let full_l = pl("fullscreen", &[&l.fullscreen]);
        let vol_l = pl("volumetric", &[&l.scene, &l.fullscreen]);
        let src = sources();
        let m = |name: &str| {
            let s = src
                .iter()
                .find(|s| s.0 == name)
                .expect("known shader")
                .1
                .clone();
            module(device, name, s)
        };
        let (lit_m, terrain_m, sky_m, particles_m, overlay_m, shadow_m) = (
            m("lit"),
            m("terrain"),
            m("sky"),
            m("particles"),
            m("overlay"),
            m("shadow"),
        );
        let (bloom_m, dof_m, vol_m, exposure_m, tonemap_m, present_m) = (
            m("bloom"),
            m("dof"),
            m("volumetric"),
            m("exposure"),
            m("tonemap"),
            m("present"),
        );
        let water_m = m("water");
        let ground_decals_m = m("ground_decals");

        let inst = wgpu::VertexStepMode::Instance;
        let vert = wgpu::VertexStepMode::Vertex;
        let lit_buffers = [
            vb(std::mem::size_of::<Vertex>(), vert, &VERTEX_ATTRS),
            vb(std::mem::size_of::<InstanceRaw>(), inst, &INSTANCE_ATTRS),
        ];
        let tread_buffers = [
            vb(std::mem::size_of::<Vertex>(), vert, &VERTEX_ATTRS),
            vb(
                std::mem::size_of::<TreadInstanceRaw>(),
                inst,
                &TREAD_INSTANCE_ATTRS,
            ),
        ];
        let terrain_buffers = [
            vb(std::mem::size_of::<TerrainVertex>(), vert, &TERRAIN_ATTRS),
            vb(
                std::mem::size_of::<TerrainInstanceRaw>(),
                inst,
                &TERRAIN_INSTANCE_ATTRS,
            ),
        ];
        let water_buffers = [
            vb(std::mem::size_of::<WaterVertex>(), vert, &WATER_ATTRS),
            vb(
                std::mem::size_of::<TerrainInstanceRaw>(),
                inst,
                &WATER_INSTANCE_ATTRS,
            ),
        ];
        let particle_buffers = [vb(
            std::mem::size_of::<ParticleRaw>(),
            inst,
            &PARTICLE_ATTRS,
        )];
        let rect_buffers = [vb(std::mem::size_of::<RectRaw>(), inst, &RECT_ATTRS)];
        let no_bias = wgpu::DepthBiasState::default();
        let shadow_bias = wgpu::DepthBiasState {
            constant: 2,
            slope_scale: 2.0,
            clamp: 0.0,
        };
        let s = formats.samples;
        let scene = |label, layout, module, buffers, cull, depth| Desc {
            label,
            layout,
            module,
            vs: "vs_main",
            fs: Some("fs_main"),
            buffers,
            target: Some(formats.hdr),
            blend: Some(wgpu::BlendState::REPLACE),
            cull,
            depth: Some(depth),
            depth_format: DEPTH,
            samples: s,
        };
        let opaque = (true, wgpu::CompareFunction::Less, no_bias);
        let lit = build(
            device,
            scene(
                "lit",
                &lit_l,
                &lit_m,
                &lit_buffers,
                Some(wgpu::Face::Back),
                opaque,
            ),
        );
        let lit_double = build(
            device,
            scene(
                "lit double-sided",
                &lit_l,
                &lit_m,
                &lit_buffers,
                None,
                opaque,
            ),
        );
        let lit_cut = build(
            device,
            Desc {
                fs: Some("fs_cut"),
                ..scene(
                    "lit see-through",
                    &lit_l,
                    &lit_m,
                    &lit_buffers,
                    Some(wgpu::Face::Back),
                    opaque,
                )
            },
        );
        let lit_cut_double = build(
            device,
            Desc {
                fs: Some("fs_cut"),
                ..scene(
                    "lit see-through double-sided",
                    &lit_l,
                    &lit_m,
                    &lit_buffers,
                    None,
                    opaque,
                )
            },
        );
        let lit_tread = build(
            device,
            Desc {
                vs: "vs_tread",
                fs: Some("fs_tread"),
                ..scene("lit tread", &lit_l, &lit_m, &tread_buffers, None, opaque)
            },
        );
        let terrain = build(
            device,
            scene(
                "terrain",
                &terrain_l,
                &terrain_m,
                &terrain_buffers,
                Some(wgpu::Face::Back),
                opaque,
            ),
        );
        let sky = build(
            device,
            scene(
                "sky",
                &scene_l,
                &sky_m,
                &[],
                None,
                (false, wgpu::CompareFunction::LessEqual, no_bias),
            ),
        );
        // Water in two passes, seen from above or below, tested against depth
        // but not writing it. First the scene behind is multiplied by what
        // gets through the water, per colour (WebGL2 has no dual-source
        // blending to do it in one); then the light the water sends back
        // (scattered, reflected, foam) is added.
        let water_tint = build(
            device,
            Desc {
                fs: Some("fs_tint"),
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::Src,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                }),
                ..scene(
                    "water tint",
                    &water_l,
                    &water_m,
                    &water_buffers,
                    None,
                    (false, wgpu::CompareFunction::Less, no_bias),
                )
            },
        );
        let water = build(
            device,
            Desc {
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::One,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                }),
                ..scene(
                    "water",
                    &water_l,
                    &water_m,
                    &water_buffers,
                    None,
                    (false, wgpu::CompareFunction::Less, no_bias),
                )
            },
        );
        let particles = |label, fs, blend| {
            build(
                device,
                Desc {
                    fs: Some(fs),
                    blend: Some(blend),
                    ..scene(
                        label,
                        &scene_l,
                        &particles_m,
                        &particle_buffers,
                        None,
                        (false, wgpu::CompareFunction::Less, no_bias),
                    )
                },
            )
        };
        let particles_add = particles("particles additive", "fs_additive", ADDITIVE);
        let particles_alpha = particles(
            "particles alpha",
            "fs_alpha",
            wgpu::BlendState {
                color: wgpu::BlendState::ALPHA_BLENDING.color,
                // Preserve opaque linear depth stored in HDR alpha.
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Zero,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
            },
        );
        // Ground decals (FATE-161) over the opaque scene: pulled towards the
        // camera by a small depth bias (they also sit `lift_m` above the
        // surface), so they win against the ground they lie on and lose
        // against anything standing on it.
        let ground_decal_buffers = [vb(
            std::mem::size_of::<TerrainInstanceRaw>(),
            inst,
            &GROUND_DECAL_ATTRS,
        )];
        let ground_decals = build(
            device,
            Desc {
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                ..scene(
                    "ground decals",
                    &scene_l,
                    &ground_decals_m,
                    &ground_decal_buffers,
                    None,
                    (
                        false,
                        wgpu::CompareFunction::LessEqual,
                        wgpu::DepthBiasState {
                            constant: -2,
                            slope_scale: -1.0,
                            clamp: 0.0,
                        },
                    ),
                )
            },
        );
        let shadow = |label, vs, buffers| {
            build(
                device,
                Desc {
                    label,
                    layout: &light_l,
                    module: &shadow_m,
                    vs,
                    fs: Some("fs_main"),
                    buffers,
                    target: None,
                    blend: None,
                    cull: None,
                    depth: Some((true, wgpu::CompareFunction::Less, shadow_bias)),
                    depth_format: SHADOW,
                    samples: 1,
                },
            )
        };
        let shadow_lit = shadow("shadow lit", "vs_lit", &lit_buffers);
        let shadow_terrain = shadow("shadow terrain", "vs_terrain", &terrain_buffers);
        let full = |label, module, fs, target, blend| {
            build(
                device,
                Desc {
                    label,
                    layout: &full_l,
                    module,
                    vs: "vs_main",
                    fs: Some(fs),
                    buffers: &[],
                    target: Some(target),
                    blend,
                    cull: None,
                    depth: None,
                    depth_format: DEPTH,
                    samples: 1,
                },
            )
        };
        let bloom_prefilter = full(
            "bloom prefilter",
            &bloom_m,
            "fs_prefilter",
            formats.hdr,
            None,
        );
        let bloom_down = full("bloom down", &bloom_m, "fs_down", formats.hdr, None);
        let bloom_up = full("bloom up", &bloom_m, "fs_up", formats.hdr, Some(ADDITIVE));
        let dof_coc_down = full("dof coc down", &dof_m, "fs_coc_down", formats.hdr, None);
        let dof_bokeh = full("dof bokeh", &dof_m, "fs_bokeh", formats.hdr, None);
        let dof_composite = full("dof composite", &dof_m, "fs_composite", formats.hdr, None);
        let volumetric_march = build(
            device,
            Desc {
                label: "volumetric march",
                layout: &vol_l,
                module: &vol_m,
                vs: "vs_main",
                fs: Some("fs_march"),
                buffers: &[],
                target: Some(formats.hdr),
                blend: None,
                cull: None,
                depth: None,
                depth_format: DEPTH,
                samples: 1,
            },
        );
        let volumetric_godrays = build(
            device,
            Desc {
                label: "volumetric godrays",
                layout: &vol_l,
                module: &vol_m,
                vs: "vs_main",
                fs: Some("fs_godrays"),
                buffers: &[],
                target: Some(formats.hdr),
                blend: None,
                cull: None,
                depth: None,
                depth_format: DEPTH,
                samples: 1,
            },
        );
        let exposure = full("exposure", &exposure_m, "fs_main", formats.hdr, None);
        let tonemap = full("tonemap", &tonemap_m, "fs_main", LDR, None);
        let present = full("present", &present_m, "fs_main", formats.surface, None);
        let overlay = build(
            device,
            Desc {
                label: "overlay",
                layout: &scene_l,
                module: &overlay_m,
                vs: "vs_main",
                fs: Some("fs_main"),
                buffers: &rect_buffers,
                target: Some(formats.surface),
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                cull: None,
                depth: None,
                depth_format: DEPTH,
                samples: 1,
            },
        );
        Self {
            formats,
            lit,
            lit_double,
            lit_cut,
            lit_cut_double,
            lit_tread,
            terrain,
            sky,
            water,
            water_tint,
            particles_add,
            particles_alpha,
            ground_decals,
            shadow_lit,
            shadow_terrain,
            bloom_prefilter,
            bloom_down,
            bloom_up,
            dof_coc_down,
            dof_bokeh,
            dof_composite,
            volumetric_march,
            volumetric_godrays,
            exposure,
            tonemap,
            present,
            overlay,
        }
    }
}

/// Builds a registered post effect's pipeline.
pub(super) fn post_pipeline(
    device: &wgpu::Device,
    l: &Layouts,
    label: &str,
    user: &str,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("post effect"),
        bind_group_layouts: &[Some(&l.fullscreen)],
        immediate_size: 0,
    });
    let module = module(device, label, post_source(user));
    build(
        device,
        Desc {
            label: "post effect",
            layout: &layout,
            module: &module,
            vs: "vs_main",
            fs: Some("fs_main"),
            buffers: &[],
            target: Some(LDR),
            blend: None,
            cull: None,
            depth: None,
            depth_format: DEPTH,
            samples: 1,
        },
    )
}
