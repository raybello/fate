// Fate lit meshes (FATE-30): instanced vehicle parts and props with a
// base-colour texture, vertex colour (merged LOD meshes), decals, cascaded
// shadows and PBR-lite. `common.wgsl` is prepended.

@group(1) @binding(0) var base_tex: texture_2d<f32>;
@group(1) @binding(1) var base_samp: sampler;

// Panel dents (FATE-31 DentMap): `info` holds the falloff radius, the most
// a surface is pushed in and the occlusion at that depth
// (data/graphics.ron); each dented part has 8
// dents of world-space centre (xyz) and depth (w), from `Frame::dents`.
// `primer.rgb` is the loading colour streamed-in models fade from
// (FATE-119, data/graphics.ron `loading_primer`).
struct Dents {
    info: vec4<f32>,
    primer: vec4<f32>,
    d: array<vec4<f32>, 512>,
};
@group(2) @binding(0) var<uniform> dents: Dents;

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
    // x: roughness, y: metallic, z: checker cell size in metres (0 = off),
    // w: dent tag (dent slot + 1; 0 = no dents).
    @location(9) params: vec4<f32>,
    // rgb: emitted radiance; w: how far the colour is still the loading
    // primer (FATE-119; 0 = the part's own).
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
    @location(6) fade: f32,
};

@vertex
fn vs_main(v: Vertex, i: Instance) -> VsOut {
    let model = mat4x4<f32>(i.m0, i.m1, i.m2, i.m3);
    var world = model * vec4<f32>(v.pos, 1.0);
    // Rigid transforms only, so the upper 3x3 is fine for normals.
    let normal = (model * vec4<f32>(v.normal, 0.0)).xyz;
    var n_out = normal;
    // Passed on in params.w: how much the dent darkens the surface.
    var occl = 0.0;
    if i.params.w > 0.5 {
        // Push the surface in along its normal near each dent: the full
        // depth at the centre, easing to nothing at the radius
        // (push = depth · (1 − smoothstep(0, R, d))). The normal tilts with
        // the push's slope, so the dent catches the light.
        let base = (u32(i.params.w + 0.5) - 1u) * 8u;
        let radius = dents.info.x;
        let n = normalize(normal);
        var push = 0.0;
        var grad = vec3<f32>(0.0);
        for (var k = 0u; k < 8u; k = k + 1u) {
            let dent = dents.d[base + k];
            if dent.w > 0.0 {
                let off = world.xyz - dent.xyz;
                let d = length(off);
                let t = clamp(d / radius, 0.0, 1.0);
                push = push + dent.w * (1.0 - t * t * (3.0 - 2.0 * t));
                if d > 1e-4 && t < 1.0 {
                    // d(push)/d(d) = −depth · 6t(1 − t) / R, along off / d.
                    grad = grad - off / d * (dent.w * 6.0 * t * (1.0 - t) / radius);
                }
            }
        }
        let cap = dents.info.y;
        let scale = select(1.0, cap / push, push > cap);
        world = vec4<f32>(world.xyz - n * push * scale, 1.0);
        // p' = p − n·push(p): the new normal leans along the tangential
        // slope of the push.
        let gt = (grad - n * dot(grad, n)) * scale;
        n_out = normalize(n + gt);
        // The floor of a dent sees less sky: darken with the push.
        occl = dents.info.z * min(push / cap, 1.0);
    }
    var out: VsOut;
    out.clip = g.view_proj * world;
    out.world = world.xyz;
    out.normal = n_out;
    out.albedo = i.albedo * v.color;
    out.params = vec4<f32>(i.params.xyz, occl);
    out.uv = v.uv;
    out.emissive = i.emissive.rgb;
    out.fade = i.emissive.w;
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
    albedo = albedo * (1.0 - in.params.w);
    albedo = mix(albedo, dents.primer.rgb, in.fade);
    var s = Surface(albedo, in.params.x, in.params.y);
    s = apply_decals(in.world, n, s);
    let color = shade(s, n, in.world, in.emissive);
    return vec4<f32>(color, 1.0);
}
