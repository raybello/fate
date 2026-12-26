// Fate post-process slot (FATE-30). A registered effect's WGSL is appended
// to `fullscreen.wgsl` and this prelude. It must define
//
//     fn post_effect(uv: vec2<f32>) -> vec4<f32>
//
// returning the sRGB-encoded colour, and may read:
//
// - `src`, `samp`: the image so far (sRGB-encoded, luma in alpha);
// - `post.p[0]`, `post.p[1]`: the 8 parameters given to `Frame::post_effect`;
// - `post.p[2]`: x: renderer time in seconds, y, z: texel size, w: aspect.
//
// Alpha is rewritten with luma for FXAA.

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let c = post_effect(in.uv);
    return vec4<f32>(c.rgb, luma(c.rgb));
}
