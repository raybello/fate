// Hierarchical-Z (Hi-Z) depth pyramid generation (conservative max-depth).
//
// Depth convention: 0.0 = near, 1.0 = far (standard wgpu Less compare).
// Every mip stores the MAXIMUM (furthest) depth of all covered source pixels
// and MSAA samples so occlusion tests (`min_z > hiz_max + eps`) are strictly
// conservative and never produce false negatives.

struct HizParams {
    // x = src_w, y = src_h, z = dst_w, w = dst_h
    dims: vec4<u32>,
    // x = sample_count (1 or 4)
    extra: vec4<u32>,
};

@group(0) @binding(0) var<uniform> params: HizParams;
@group(0) @binding(1) var depth_1x: texture_depth_2d;
@group(0) @binding(2) var dst_mip: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8)
fn cs_hiz_from_depth_1x(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= params.dims.z || gid.y >= params.dims.w {
        return;
    }
    let max_x = i32(params.dims.x) - 1;
    let max_y = i32(params.dims.y) - 1;
    let sx = i32(gid.x * 2u);
    let sy = i32(gid.y * 2u);

    var d = textureLoad(depth_1x, vec2<i32>(min(sx, max_x), min(sy, max_y)), 0);
    d = max(d, textureLoad(depth_1x, vec2<i32>(min(sx + 1, max_x), min(sy, max_y)), 0));
    d = max(d, textureLoad(depth_1x, vec2<i32>(min(sx, max_x), min(sy + 1, max_y)), 0));
    d = max(d, textureLoad(depth_1x, vec2<i32>(min(sx + 1, max_x), min(sy + 1, max_y)), 0));
    textureStore(dst_mip, vec2<i32>(i32(gid.x), i32(gid.y)), vec4<f32>(d, 0.0, 0.0, 0.0));
}
