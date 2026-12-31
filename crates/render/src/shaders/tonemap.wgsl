// Fate tone mapping: exposure, energy-conserving physically-based bloom
// composite (with optional procedural lens dirt), ACES filmic curve
// (Narkowicz 2015 fit), then sRGB encoding into the LDR buffer with luma in
// alpha for FXAA. `fullscreen.wgsl` is prepended.
//
// src: the HDR scene; src2: the top bloom level (sum of N mip levels).
// p[0]: exposure, bloom scatter (0..1), 1 / active_bloom_mips (0 when off), lens dirt intensity.
// p[1].rgb: linear color grade.

fn aces(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn srgb_encode(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

fn lens_dirt(uv: vec2<f32>) -> f32 {
    let d = uv - vec2<f32>(0.5);
    let r2 = dot(d, d);
    let p = uv * vec2<f32>(11.0, 7.0);
    let n = sin(p.x * 1.7 + cos(p.y * 2.3)) * 0.5 + 0.5;
    let n2 = sin(p.x * 3.1 - p.y * 2.9) * 0.5 + 0.5;
    return clamp((n * 0.6 + n2 * 0.4) * smoothstep(0.05, 0.45, r2), 0.0, 1.0);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let exposure = post.p[0].x;
    let scatter = post.p[0].y;
    let inv_mips = post.p[0].z;
    let dirt_str = post.p[0].w;

    var c = textureSampleLevel(src, samp, in.uv, 0.0).rgb * exposure;
    if inv_mips > 0.0 && scatter > 0.0 {
        let bloom_avg = textureSampleLevel(src2, samp, in.uv, 0.0).rgb * inv_mips * exposure;
        let dirt = select(1.0, 1.0 + lens_dirt(in.uv) * dirt_str, dirt_str > 0.0);
        let k = clamp(scatter * dirt, 0.0, 0.5);
        // Energy-conserving physically-based blend: uniform radiance is preserved,
        // while high-radiance emitters (lamps, sparks, muzzle flash, alien glow)
        // scatter a natural wide halo.
        c = mix(c, bloom_avg, k);
    }
    let mapped = srgb_encode(aces(c * post.p[1].rgb));
    return vec4<f32>(mapped, luma(mapped));
}
