// Fate tone mapping (FATE-30): exposure, bloom composite and the ACES
// filmic curve (Narkowicz 2015 fit), then sRGB encoding into the LDR
// buffer, with luma in alpha for FXAA. `fullscreen.wgsl` is prepended.
//
// src: the HDR scene; src2: the top bloom level.
// p[0]: exposure, bloom intensity, 1 when bloom is on, unused.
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

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var c = textureSampleLevel(src, samp, in.uv, 0.0).rgb * post.p[0].x;
    let bloom = textureSampleLevel(src2, samp, in.uv, 0.0).rgb;
    c = c + bloom * post.p[0].y * post.p[0].z * post.p[0].x;
    let mapped = srgb_encode(aces(c * post.p[1].rgb));
    return vec4<f32>(mapped, luma(mapped));
}
