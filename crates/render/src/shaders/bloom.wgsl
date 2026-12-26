// Fate bloom (FATE-30): a soft-threshold prefilter, a 13-tap downsample
// chain and a tent-filter upsample chain added back level by level (the
// approach of Jimenez, "Next Generation Post Processing in Call of Duty:
// Advanced Warfare", 2014). `fullscreen.wgsl` is prepended.
//
// p[0]: threshold, knee, source texel width, source texel height.
// p[1]: x: upsample radius in source texels.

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
    var c = down13(in.uv, post.p[0].zw);
    // Guard against NaN and fireflies from tiny bright sparks.
    c = min(c, vec3<f32>(64.0));
    let br = max(c.r, max(c.g, c.b));
    let th = post.p[0].x;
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

@fragment
fn fs_vfx_composite(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(src, samp, in.uv, 0.0);
    return vec4<f32>(c.rgb, clamp(c.a, 0.0, 1.0));
}
