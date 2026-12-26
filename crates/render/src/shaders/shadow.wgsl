// Fate shadow casters (FATE-30): depth only, one pass per cascade. Lit meshes
// and terrain chunks share the light matrix; each has its own vertex layout.

struct Light {
    view_proj: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> light: Light;

struct LitIn {
    @location(0) pos: vec3<f32>,
    @location(4) m0: vec4<f32>,
    @location(5) m1: vec4<f32>,
    @location(6) m2: vec4<f32>,
    @location(7) m3: vec4<f32>,
};

@vertex
fn vs_lit(v: LitIn) -> @builtin(position) vec4<f32> {
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    return light.view_proj * model * vec4<f32>(v.pos, 1.0);
}

struct TerrainIn {
    @location(0) pos: vec3<f32>,
    @location(3) m0: vec4<f32>,
    @location(4) m1: vec4<f32>,
    @location(5) m2: vec4<f32>,
    @location(6) m3: vec4<f32>,
};

@vertex
fn vs_terrain(v: TerrainIn) -> @builtin(position) vec4<f32> {
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    return light.view_proj * model * vec4<f32>(v.pos, 1.0);
}

// WebGL2 needs a fragment stage; it writes nothing.
@fragment
fn fs_main() {}
