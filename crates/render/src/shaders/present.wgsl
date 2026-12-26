// Fate presentation (FATE-30): FXAA (a compact take on Lottes' FXAA 3.11
// quality preset) or a plain copy from the sRGB-encoded LDR buffer to the
// swapchain. `fullscreen.wgsl` is prepended.
//
// p[0]: 1 when FXAA is on, texel width, texel height, 1 when the target is
// an sRGB format (so the encoded colour is decoded before the hardware
// encodes it again).

fn srgb_decode(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

fn fxaa(uv: vec2<f32>, t: vec2<f32>) -> vec3<f32> {
    let m = textureSampleLevel(src, samp, uv, 0.0);
    let n = textureSampleLevel(src, samp, uv + vec2<f32>(0.0, -t.y), 0.0).a;
    let s = textureSampleLevel(src, samp, uv + vec2<f32>(0.0, t.y), 0.0).a;
    let e = textureSampleLevel(src, samp, uv + vec2<f32>(t.x, 0.0), 0.0).a;
    let w = textureSampleLevel(src, samp, uv + vec2<f32>(-t.x, 0.0), 0.0).a;
    let lo = min(m.a, min(min(n, s), min(e, w)));
    let hi = max(m.a, max(max(n, s), max(e, w)));
    let range = hi - lo;
    if range < max(0.0312, hi * 0.125) {
        return m.rgb;
    }
    let nw = textureSampleLevel(src, samp, uv + vec2<f32>(-t.x, -t.y), 0.0).a;
    let ne = textureSampleLevel(src, samp, uv + vec2<f32>(t.x, -t.y), 0.0).a;
    let sw = textureSampleLevel(src, samp, uv + vec2<f32>(-t.x, t.y), 0.0).a;
    let se = textureSampleLevel(src, samp, uv + vec2<f32>(t.x, t.y), 0.0).a;
    let horiz = abs(n + s - 2.0 * m.a) * 2.0 + abs(ne + se - 2.0 * e) + abs(nw + sw - 2.0 * w);
    let vert = abs(e + w - 2.0 * m.a) * 2.0 + abs(ne + nw - 2.0 * n) + abs(se + sw - 2.0 * s);
    let is_h = horiz >= vert;
    let p1 = select(e, s, is_h);
    let p0 = select(w, n, is_h);
    let g1 = abs(p1 - m.a);
    let g0 = abs(p0 - m.a);
    var step = select(t.x, t.y, is_h);
    if g0 >= g1 {
        step = -step;
    }
    // Sub-pixel blend amount from the neighbourhood contrast.
    let avg = (2.0 * (n + s + e + w) + nw + ne + sw + se) / 12.0;
    let sub = clamp(abs(avg - m.a) / range, 0.0, 1.0);
    let blend = smoothstep(0.0, 1.0, sub) * smoothstep(0.0, 1.0, sub) * 0.75;
    let off = select(vec2<f32>(step, 0.0), vec2<f32>(0.0, step), is_h);
    let other = textureSampleLevel(src, samp, uv + off * 0.5, 0.0).rgb;
    return mix(m.rgb, other, max(blend, 0.5));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var c = textureSampleLevel(src, samp, in.uv, 0.0).rgb;
    if post.p[0].x > 0.5 {
        c = fxaa(in.uv, post.p[0].yz);
    }
    if post.p[0].w > 0.5 {
        c = srgb_decode(c);
    }
    return vec4<f32>(c, 1.0);
}
