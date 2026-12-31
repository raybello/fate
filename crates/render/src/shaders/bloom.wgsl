// Fate physically-based bloom: energy-conserving 13-tap downsample chain
// (Jimenez, "Next Generation Post Processing in Call of Duty: Advanced
// Warfare", 2014) with Karis average on the prefilter pass to suppress
// fireflies, threshold-free HDR scatter with an optional soft knee, and a
// 9-tap tent-filter upsample chain. `fullscreen.wgsl` is prepended.
//
// p[0]: threshold (0 = threshold-free), knee, source texel width, source texel height.
// p[1]: x: upsample radius in source texels, y: firefly radiance clamp.

fn karis_weight(c: vec3<f32>) -> f32 {
    // Gentle Karis weight: suppresses extreme sub-pixel fireflies while
    // preserving the energy of night lamps, sparks, crystals and muzzle flash.
    return 1.0 / (1.0 + luma(c) * 0.15);
}

fn down13_karis(uv: vec2<f32>, t: vec2<f32>, clamp_max: f32) -> vec3<f32> {
    let a = min(textureSampleLevel(src, samp, uv + t * vec2<f32>(-2.0, -2.0), 0.0).rgb, vec3<f32>(clamp_max));
    let b = min(textureSampleLevel(src, samp, uv + t * vec2<f32>(0.0, -2.0), 0.0).rgb, vec3<f32>(clamp_max));
    let c = min(textureSampleLevel(src, samp, uv + t * vec2<f32>(2.0, -2.0), 0.0).rgb, vec3<f32>(clamp_max));
    let d = min(textureSampleLevel(src, samp, uv + t * vec2<f32>(-2.0, 0.0), 0.0).rgb, vec3<f32>(clamp_max));
    let e = min(textureSampleLevel(src, samp, uv, 0.0).rgb, vec3<f32>(clamp_max));
    let f = min(textureSampleLevel(src, samp, uv + t * vec2<f32>(2.0, 0.0), 0.0).rgb, vec3<f32>(clamp_max));
    let gg = min(textureSampleLevel(src, samp, uv + t * vec2<f32>(-2.0, 2.0), 0.0).rgb, vec3<f32>(clamp_max));
    let h = min(textureSampleLevel(src, samp, uv + t * vec2<f32>(0.0, 2.0), 0.0).rgb, vec3<f32>(clamp_max));
    let i = min(textureSampleLevel(src, samp, uv + t * vec2<f32>(2.0, 2.0), 0.0).rgb, vec3<f32>(clamp_max));
    let j = min(textureSampleLevel(src, samp, uv + t * vec2<f32>(-1.0, -1.0), 0.0).rgb, vec3<f32>(clamp_max));
    let k = min(textureSampleLevel(src, samp, uv + t * vec2<f32>(1.0, -1.0), 0.0).rgb, vec3<f32>(clamp_max));
    let l = min(textureSampleLevel(src, samp, uv + t * vec2<f32>(-1.0, 1.0), 0.0).rgb, vec3<f32>(clamp_max));
    let m = min(textureSampleLevel(src, samp, uv + t * vec2<f32>(1.0, 1.0), 0.0).rgb, vec3<f32>(clamp_max));

    // Five 2x2 boxes weighted by Karis average (partial firefly suppression
    // without losing smooth-region energy).
    let g0 = (j + k + l + m) * 0.25;
    let g1 = (a + b + d + e) * 0.25;
    let g2 = (b + c + e + f) * 0.25;
    let g3 = (d + e + gg + h) * 0.25;
    let g4 = (e + f + h + i) * 0.25;

    let w0 = 0.5 * karis_weight(g0);
    let w1 = 0.125 * karis_weight(g1);
    let w2 = 0.125 * karis_weight(g2);
    let w3 = 0.125 * karis_weight(g3);
    let w4 = 0.125 * karis_weight(g4);
    let wsum = max(w0 + w1 + w2 + w3 + w4, 1e-5);
    return (g0 * w0 + g1 * w1 + g2 * w2 + g3 * w3 + g4 * w4) / wsum;
}

fn down13(uv: vec2<f32>, t: vec2<f32>) -> vec3<f32> {
    let a = textureSampleLevel(src, samp, uv + t * vec2<f32>(-2.0, -2.0), 0.0).rgb;
    let b = textureSampleLevel(src, samp, uv + t * vec2<f32>(0.0, -2.0), 0.0).rgb;
    let c = textureSampleLevel(src, samp, uv + t * vec2<f32>(2.0, -2.0), 0.0).rgb;
    let d = textureSampleLevel(src, samp, uv + t * vec2<f32>(-2.0, 0.0), 0.0).rgb;
    let e = textureSampleLevel(src, samp, uv, 0.0).rgb;
    let f = textureSampleLevel(src, samp, uv + t * vec2<f32>(2.0, 0.0), 0.0).rgb;
    let gg = textureSampleLevel(src, samp, uv + t * vec2<f32>(-2.0, 2.0), 0.0).rgb;
    let h = textureSampleLevel(src, samp, uv + t * vec2<f32>(0.0, 2.0), 0.0).rgb;
    let i = textureSampleLevel(src, samp, uv + t * vec2<f32>(2.0, 2.0), 0.0).rgb;
    let j = textureSampleLevel(src, samp, uv + t * vec2<f32>(-1.0, -1.0), 0.0).rgb;
    let k = textureSampleLevel(src, samp, uv + t * vec2<f32>(1.0, -1.0), 0.0).rgb;
    let l = textureSampleLevel(src, samp, uv + t * vec2<f32>(-1.0, 1.0), 0.0).rgb;
    let m = textureSampleLevel(src, samp, uv + t * vec2<f32>(1.0, 1.0), 0.0).rgb;
    return e * 0.125 + (a + c + gg + i) * 0.03125 + (b + d + f + h) * 0.0625
        + (j + k + l + m) * 0.125;
}

@fragment
fn fs_prefilter(in: VsOut) -> @location(0) vec4<f32> {
    let clamp_max = max(post.p[1].y, 1.0);
    let c = max(down13_karis(in.uv, post.p[0].zw, clamp_max), vec3<f32>(0.0));
    let th = post.p[0].x;
    if th <= 1e-4 {
        // Threshold-free physically-based HDR bloom: all linear radiance scatters.
        return vec4<f32>(c, 1.0);
    }
    let br = max(c.r, max(c.g, c.b));
    let knee = max(th * post.p[0].y, 1e-4);
    var soft = clamp(br - th + knee, 0.0, 2.0 * knee);
    soft = soft * soft / (4.0 * knee + 1e-4);
    let w = max(soft, br - th) / max(br, 1e-4);
    return vec4<f32>(c * w, 1.0);
}

@fragment
fn fs_down(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(down13(in.uv, post.p[0].zw), 1.0);
}

@fragment
fn fs_up(in: VsOut) -> @location(0) vec4<f32> {
    let t = post.p[0].zw * post.p[1].x;
    var c = textureSampleLevel(src, samp, in.uv, 0.0).rgb * 4.0;
    c = c + (textureSampleLevel(src, samp, in.uv + vec2<f32>(-t.x, 0.0), 0.0).rgb
        + textureSampleLevel(src, samp, in.uv + vec2<f32>(t.x, 0.0), 0.0).rgb
        + textureSampleLevel(src, samp, in.uv + vec2<f32>(0.0, -t.y), 0.0).rgb
        + textureSampleLevel(src, samp, in.uv + vec2<f32>(0.0, t.y), 0.0).rgb) * 2.0;
    c = c + textureSampleLevel(src, samp, in.uv + vec2<f32>(-t.x, -t.y), 0.0).rgb
        + textureSampleLevel(src, samp, in.uv + vec2<f32>(t.x, -t.y), 0.0).rgb
        + textureSampleLevel(src, samp, in.uv + vec2<f32>(-t.x, t.y), 0.0).rgb
        + textureSampleLevel(src, samp, in.uv + vec2<f32>(t.x, t.y), 0.0).rgb;
    return vec4<f32>(c / 16.0, 1.0);
}
