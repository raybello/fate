// Fate sky (FATE-30): a full-screen triangle at the far plane, drawn after
// the opaque meshes where nothing else wrote depth. The gradient and sun
// glow come from `sky_color` in `common.wgsl`, which the fog also uses, so
// distant terrain fades into the sky; this adds the sun disc.

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    let ndc = uv * 2.0 - vec2<f32>(1.0);
    var out: VsOut;
    out.clip = vec4<f32>(ndc, 1.0, 1.0);
    out.ndc = ndc;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let far = g.inv_view_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    let dir = normalize(far.xyz / far.w - g.eye.xyz);
    var c = sky_color(dir);
    // A sun disc about 0.6 degrees across, bright enough to bloom.
    let s = dot(dir, g.sun_dir.xyz);
    c = c + g.sun_color.rgb * 12.0 * smoothstep(0.99990, 0.99996, s);
    let m = dot(dir, g.moon_dir.xyz);
    c += g.moon_color.rgb * (2.5 * smoothstep(0.99989, 0.99996, m) + 0.18 * pow(max(m, 0.0), 64.0));
    return vec4<f32>(c, 65000.0);
}
