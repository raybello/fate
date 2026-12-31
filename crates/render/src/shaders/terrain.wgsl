// Fate terrain (FATE-30): triplanar texturing from a texture array with one
// layer per voxel material, blending the two materials each triangle carries
// (FATE-27 meshing), then decals, shadows and PBR-lite. `common.wgsl` is
// prepended.

struct TerrainParams {
    // Per material id: x: metres per texture tile, y: roughness, z: how
    // readily puddles pool on it, w: how much darker it turns wet (FATE-160).
    layers: array<vec4<f32>, 16>,
};

@group(1) @binding(0) var layers_tex: texture_2d_array<f32>;
@group(1) @binding(1) var layers_samp: sampler;
@group(1) @binding(2) var<uniform> tp: TerrainParams;

struct Vertex {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    // a, b, weight of b, unused (unorm: ids are value / 255).
    @location(2) blend: vec4<f32>,
};

struct Instance {
    @location(3) m0: vec4<f32>,
    @location(4) m1: vec4<f32>,
    @location(5) m2: vec4<f32>,
    @location(6) m3: vec4<f32>,
    @location(7) tint: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) @interpolate(flat) ids: vec2<u32>,
    @location(3) weight: f32,
    @location(4) tint: vec4<f32>,
};

@vertex
fn vs_main(v: Vertex, i: Instance) -> VsOut {
    let model = mat4x4<f32>(i.m0, i.m1, i.m2, i.m3);
    let world = model * vec4<f32>(v.pos, 1.0);
    var out: VsOut;
    out.clip = g.view_proj * world;
    out.world = world.xyz;
    out.normal = (model * vec4<f32>(v.normal, 0.0)).xyz;
    out.ids = vec2<u32>(u32(round(v.blend.x * 255.0)), u32(round(v.blend.y * 255.0)));
    out.weight = v.blend.z;
    out.tint = i.tint;
    return out;
}

fn triplanar(layer: u32, world: vec3<f32>, w: vec3<f32>) -> vec3<f32> {
    let scale = 1.0 / max(tp.layers[layer].x, 0.1);
    let x = textureSample(layers_tex, layers_samp, world.zy * scale, layer).rgb;
    let y = textureSample(layers_tex, layers_samp, world.xz * scale, layer).rgb;
    let z = textureSample(layers_tex, layers_samp, world.xy * scale, layer).rgb;
    return x * w.x + y * w.y + z * w.z;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    var w = pow(abs(n), vec3<f32>(4.0));
    w = w / (w.x + w.y + w.z);
    let a = min(in.ids.x, 15u);
    let b = min(in.ids.y, 15u);
    let ca = triplanar(a, in.world, w);
    let cb = triplanar(b, in.world, w);
    // Sharpen the blend a little so the two materials read as patches.
    let t = smoothstep(0.2, 0.8, in.weight);
    var albedo = mix(ca, cb, t);
    albedo = mix(albedo, in.tint.rgb, in.tint.a);
    let rough = mix(tp.layers[a].y, tp.layers[b].y, t);
    var s = Surface(albedo, rough, 0.0);
    s = apply_decals(in.world, n, s);
    let pool = mix(tp.layers[a].z, tp.layers[b].z, t);
    let soak = mix(tp.layers[a].w, tp.layers[b].w, t);
    s = apply_weather(in.world, n, s, pool, soak);
    let color = shade(s, n, in.world, vec3<f32>(0.0));
    return vec4<f32>(color, 1.0);
}
