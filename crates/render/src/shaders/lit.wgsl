// Fate lit meshes (FATE-30): instanced vehicle parts and props with a
// base-colour texture, vertex colour (merged LOD meshes), decals, cascaded
// shadows and PBR-lite. `common.wgsl` is prepended.

@group(1) @binding(0) var base_tex: texture_2d<f32>;
@group(1) @binding(1) var base_samp: sampler;

struct Vertex {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
};

struct Instance {
    @location(4) m0: vec4<f32>,
    @location(5) m1: vec4<f32>,
    @location(6) m2: vec4<f32>,
    @location(7) m3: vec4<f32>,
    // Linear RGB albedo and alpha.
    @location(8) albedo: vec4<f32>,
    // x: roughness, y: metallic, z: checker cell size in metres (0 = off).
    @location(9) params: vec4<f32>,
    // rgb: emitted radiance.
    @location(10) emissive: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) albedo: vec4<f32>,
    @location(3) params: vec4<f32>,
    @location(4) uv: vec2<f32>,
    @location(5) emissive: vec3<f32>,
};

@vertex
fn vs_main(v: Vertex, i: Instance) -> VsOut {
    let model = mat4x4<f32>(i.m0, i.m1, i.m2, i.m3);
    let world = model * vec4<f32>(v.pos, 1.0);
    var out: VsOut;
    out.clip = g.view_proj * world;
    out.world = world.xyz;
    // Rigid transforms only, so the upper 3x3 is fine for normals.
    out.normal = (model * vec4<f32>(v.normal, 0.0)).xyz;
    out.albedo = i.albedo * v.color;
    out.params = i.params;
    out.uv = v.uv;
    out.emissive = i.emissive.rgb;
    return out;
}

@fragment
fn fs_main(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let tex = textureSample(base_tex, base_samp, in.uv);
    var albedo = in.albedo.rgb * tex.rgb;
    let cell = in.params.z;
    if cell > 0.0 {
        let c = floor(in.world.x / cell) + floor(in.world.z / cell);
        if c - 2.0 * floor(c / 2.0) > 0.5 {
            albedo = albedo * 0.72;
        }
    }
    var n = normalize(in.normal);
    if !front {
        n = -n;
    }
    var s = Surface(albedo, in.params.x, in.params.y);
    s = apply_decals(in.world, n, s);
    let color = shade(s, n, in.world, in.emissive);
    return vec4<f32>(color, 1.0);
}
