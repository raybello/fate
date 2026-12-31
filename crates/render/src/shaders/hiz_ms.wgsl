// Hierarchical-Z (Hi-Z) mip 0 generation from a multisampled depth buffer (4x MSAA).

struct HizParams {
    dims: vec4<u32>,
    extra: vec4<u32>,
};

@group(0) @binding(0) var<uniform> params: HizParams;
@group(0) @binding(1) var depth_ms: texture_depth_multisampled_2d;
@group(0) @binding(2) var dst_mip: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8)
fn cs_hiz_from_depth_ms(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= params.dims.z || gid.y >= params.dims.w {
        return;
    }
    let max_x = i32(params.dims.x) - 1;
    let max_y = i32(params.dims.y) - 1;
    let sx = i32(gid.x * 2u);
    let sy = i32(gid.y * 2u);
    let samples = max(params.extra.x, 1u);

    let p00 = vec2<i32>(min(sx, max_x), min(sy, max_y));
    let p10 = vec2<i32>(min(sx + 1, max_x), min(sy, max_y));
    let p01 = vec2<i32>(min(sx, max_x), min(sy + 1, max_y));
    let p11 = vec2<i32>(min(sx + 1, max_x), min(sy + 1, max_y));

    var d = 0.0;
    for (var s = 0u; s < samples; s = s + 1u) {
        let si = i32(s);
        d = max(d, textureLoad(depth_ms, p00, si));
        d = max(d, textureLoad(depth_ms, p10, si));
        d = max(d, textureLoad(depth_ms, p01, si));
        d = max(d, textureLoad(depth_ms, p11, si));
    }
    textureStore(dst_mip, vec2<i32>(i32(gid.x), i32(gid.y)), vec4<f32>(d, 0.0, 0.0, 0.0));
}
