// Debug overlay: solid screen-space rectangles, used for the bitmap-font text
// and its backing panel. One instance per rectangle.

struct Globals {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    sky: vec4<f32>,
    ground: vec4<f32>,
    fog: vec4<f32>,
    viewport: vec4<f32>,
};

@group(0) @binding(0) var<uniform> g: Globals;

struct Rect {
    // x, y, width, height in pixels from the top-left corner.
    @location(0) rect: vec4<f32>,
    // sRGB colour and alpha.
    @location(1) color: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, r: Rect) -> VsOut {
    // Two triangles: corners 0,1,2 and 2,1,3.
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let c = corners[vi];
    let px = r.rect.xy + c * r.rect.zw;
    let ndc = vec2<f32>(px.x / g.viewport.x * 2.0 - 1.0, 1.0 - px.y / g.viewport.y * 2.0);
    var out: VsOut;
    out.clip = vec4<f32>(ndc, 0.0, 1.0);
    out.color = r.color;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // Colours are given in sRGB. An sRGB target encodes on write, so decode
    // first; a non-sRGB target takes them as they are.
    if g.viewport.z > 0.5 {
        return in.color;
    }
    return vec4<f32>(pow(in.color.rgb, vec3<f32>(2.2)), in.color.a);
}
