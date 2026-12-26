// Fate UI painter (FATE-38): egui's tessellated meshes, in points, with
// premultiplied gamma-space colours and textures (the approach of
// egui-wgpu, which tracks an older wgpu).

struct Ui {
    // x, y: screen size in points; z: 1 when the target needs manual sRGB
    // encoding.
    screen: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Ui;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

@vertex
fn vs_main(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) color: vec4<f32>) -> VsOut {
    var out: VsOut;
    out.clip = vec4<f32>(2.0 * pos.x / u.screen.x - 1.0, 1.0 - 2.0 * pos.y / u.screen.y, 0.0, 1.0);
    out.uv = uv;
    out.color = color;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // egui works in gamma space with premultiplied alpha: the vertex
    // colour and the texture (uploaded as plain Rgba8Unorm) multiply there.
    let c = in.color * textureSample(tex, samp, in.uv);
    if u.screen.z > 0.5 {
        // A non-sRGB target takes gamma values as they are.
        return c;
    }
    // An sRGB target encodes on write: hand it linear values.
    return vec4<f32>(srgb_to_linear(c.rgb), c.a);
}
