// Fate Phase 0 lit shader: Lambert diffuse plus a GGX specular lobe, one
// directional light, hemisphere ambient and distance fog. Instanced: each
// instance carries its model matrix and material.

struct Globals {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    // xyz: unit direction towards the sun.
    sun_dir: vec4<f32>,
    // rgb: sun radiance.
    sun_color: vec4<f32>,
    sky: vec4<f32>,
    ground: vec4<f32>,
    // rgb: fog colour, w: density per metre.
    fog: vec4<f32>,
    // x, y: viewport in pixels; z: 1 when the target needs manual sRGB
    // encoding (a non-sRGB swapchain format).
    viewport: vec4<f32>,
};

@group(0) @binding(0) var<uniform> g: Globals;

struct Vertex {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

struct Instance {
    @location(3) m0: vec4<f32>,
    @location(4) m1: vec4<f32>,
    @location(5) m2: vec4<f32>,
    @location(6) m3: vec4<f32>,
    // Linear RGB albedo and alpha.
    @location(7) albedo: vec4<f32>,
    // x: roughness, y: metallic, z: checker cell size in metres (0 = off).
    @location(8) params: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) albedo: vec4<f32>,
    @location(3) params: vec4<f32>,
    @location(4) uv: vec2<f32>,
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
    out.albedo = i.albedo;
    out.params = i.params;
    out.uv = v.uv;
    return out;
}

const PI: f32 = 3.14159265;

fn ggx_specular(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, rough: f32, f0: vec3<f32>) -> vec3<f32> {
    let h = normalize(l + v);
    let ndl = max(dot(n, l), 0.0);
    let ndv = max(dot(n, v), 1e-4);
    let ndh = max(dot(n, h), 0.0);
    let a = rough * rough;
    let a2 = a * a;
    let d_denom = ndh * ndh * (a2 - 1.0) + 1.0;
    let d = a2 / (PI * d_denom * d_denom);
    let k = (rough + 1.0) * (rough + 1.0) / 8.0;
    let gv = ndv / (ndv * (1.0 - k) + k);
    let gl = ndl / (ndl * (1.0 - k) + k);
    let f = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - max(dot(h, v), 0.0), 5.0);
    return d * gv * gl * f / (4.0 * ndl * ndv + 1e-4);
}

fn encode(c: vec3<f32>) -> vec3<f32> {
    // Reinhard tone map, then sRGB encoding when the target needs it.
    let mapped = c / (c + vec3<f32>(1.0));
    if g.viewport.z > 0.5 {
        return pow(mapped, vec3<f32>(1.0 / 2.2));
    }
    return mapped;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var albedo = in.albedo.rgb;
    let cell = in.params.z;
    if cell > 0.0 {
        let c = floor(in.world.x / cell) + floor(in.world.z / cell);
        if c - 2.0 * floor(c / 2.0) > 0.5 {
            albedo = albedo * 0.72;
        }
    }
    let rough = clamp(in.params.x, 0.05, 1.0);
    let metallic = clamp(in.params.y, 0.0, 1.0);

    let n = normalize(in.normal);
    let v = normalize(g.eye.xyz - in.world);
    let l = g.sun_dir.xyz;
    let ndl = max(dot(n, l), 0.0);

    let f0 = mix(vec3<f32>(0.04), albedo, metallic);
    let spec = ggx_specular(n, v, l, rough, f0);
    let diffuse = (1.0 - metallic) * albedo / PI;
    var color = (diffuse + spec) * g.sun_color.rgb * ndl;
    let hemi = mix(g.ground.rgb, g.sky.rgb, n.y * 0.5 + 0.5);
    color = color + hemi * albedo * (1.0 - 0.5 * metallic);

    let dist = length(g.eye.xyz - in.world);
    let fog = 1.0 - exp(-dist * g.fog.w);
    color = mix(color, g.fog.rgb, fog);
    return vec4<f32>(encode(color), in.albedo.a);
}
