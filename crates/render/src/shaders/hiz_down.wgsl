// Hierarchical-Z (Hi-Z) 2x2 conservative max-depth downsample between R32Float mips.

struct HizParams {
    dims: vec4<u32>,
    extra: vec4<u32>,
};

@group(0) @binding(0) var<uniform> params: HizParams;
@group(0) @binding(1) var src_mip: texture_2d<f32>;
@group(0) @binding(2) var dst_mip: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8)
fn cs_hiz_down(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= params.dims.z || gid.y >= params.dims.w {
        return;
    }
    let sx = i32(gid.x * 2u);
    let sy = i32(gid.y * 2u);
    let max_x = i32(params.dims.x) - 1;
    let max_y = i32(params.dims.y) - 1;

    var d = textureLoad(src_mip, vec2<i32>(min(sx, max_x), min(sy, max_y)), 0).r;
    d = max(d, textureLoad(src_mip, vec2<i32>(min(sx + 1, max_x), min(sy, max_y)), 0).r);
    d = max(d, textureLoad(src_mip, vec2<i32>(min(sx, max_x), min(sy + 1, max_y)), 0).r);
    d = max(d, textureLoad(src_mip, vec2<i32>(min(sx + 1, max_x), min(sy + 1, max_y)), 0).r);

    // Conservative extra row/column when downsampling odd source dimensions.
    let odd_x = (params.dims.x & 1u) != 0u && gid.x + 1u == params.dims.z;
    let odd_y = (params.dims.y & 1u) != 0u && gid.y + 1u == params.dims.w;
    if odd_x {
        d = max(d, textureLoad(src_mip, vec2<i32>(max_x, min(sy, max_y)), 0).r);
        d = max(d, textureLoad(src_mip, vec2<i32>(max_x, min(sy + 1, max_y)), 0).r);
    }
    if odd_y {
        d = max(d, textureLoad(src_mip, vec2<i32>(min(sx, max_x), max_y), 0).r);
        d = max(d, textureLoad(src_mip, vec2<i32>(min(sx + 1, max_x), max_y), 0).r);
    }
    if odd_x && odd_y {
        d = max(d, textureLoad(src_mip, vec2<i32>(max_x, max_y), 0).r);
    }
    textureStore(dst_mip, vec2<i32>(i32(gid.x), i32(gid.y)), vec4<f32>(d, 0.0, 0.0, 0.0));
}
