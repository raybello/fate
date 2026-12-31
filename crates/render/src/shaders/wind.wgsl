// The wind (FATE-128 motion), prepended to the lit and shadow shaders so a
// plant and its shadow move together. The three vec4s are
// `WindState::raw` (crates/render/src/wind.rs):
//   w0: (dir x, dir z, speed over the reference speed, gust 0..1)
//   w1: (idle, lean, 1 / gust patch size m, flutter m)
//   w2: (gust offset x, z m, flutter rad/s, time s)
// Cosmetic only. An impostor card can call `wind_offset` with its own
// height above the base and no distance from the trunk.

const WIND_MAX_FORCE: f32 = 6.0;

fn wind_hash(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(127.1, 311.7));
    let r = q + dot(q, q + 19.19);
    return fract(r.x * r.y);
}

fn wind_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = wind_hash(i);
    let b = wind_hash(i + vec2<f32>(1.0, 0.0));
    let c = wind_hash(i + vec2<f32>(0.0, 1.0));
    let d = wind_hash(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// The gust at ground point `p` (x, z): 0 between gusts, up to w0.w at a
// gust's core. Patches of noise drift downwind with the offset in w2.
fn wind_gust(p: vec2<f32>, w0: vec4<f32>, w1: vec4<f32>, w2: vec4<f32>) -> f32 {
    let n = wind_noise((p - w2.xy) * w1.z);
    return w0.w * smoothstep(0.35, 0.85, n);
}

// How far a plant's vertex moves in the wind, world metres.
//   base: where the plant stands (x, z), its phase and its gust.
//   local: the vertex in the model's space, times `scale` for metres.
//   sway_m: the species' bend at the top of a 10 m tree in the reference
//   wind (data/foliage.ron).
// The trunk bends with the square of the height (a cantilever), part lean
// downwind and part swing; branches and leaves flutter in proportion to
// their distance from the trunk axis and their height; the vertex drops as
// it bends so the trunk keeps its length.
fn wind_offset(
    base: vec2<f32>,
    local: vec3<f32>,
    scale: f32,
    sway_m: f32,
    w0: vec4<f32>,
    w1: vec4<f32>,
    w2: vec4<f32>,
) -> vec3<f32> {
    let t = w2.w;
    let dir = w0.xy;
    let side = vec2<f32>(-dir.y, dir.x);
    let s = w0.z * (1.0 + wind_gust(base, w0, w1, w2));
    let force = clamp(s * s, w1.x, WIND_MAX_FORCE);
    let h = max(local.y, 0.0) * scale;
    let up = h * 0.1;
    // Never past 70 % of the height: a tuft of grass leans, it does not lie flat.
    let bend = min(sway_m * up * up * force, 0.7 * h);
    // Phase from where the plant stands, plus a wave travelling downwind,
    // so a field of grass ripples and a wood does not sway in step.
    let phase = dot(base, vec2<f32>(0.37, 0.71)) - dot(base, dir) * 0.12;
    let swing = sin(t * 1.3 + phase) + 0.35 * sin(t * 2.9 + phase * 1.7);
    let lean = w1.y;
    let along = bend * (lean + (1.0 - lean) * swing);
    let across = bend * (1.0 - lean) * 0.45 * cos(t * 1.1 + phase * 1.3);
    var off = vec3<f32>(dir.x, 0.0, dir.y) * along + vec3<f32>(side.x, 0.0, side.y) * across;
    // Branch and leaf flutter: faster, from the vertex's own place.
    let r = length(local.xz) * scale;
    let fl = w1.w * r * up * sqrt(force);
    let a = t * w2.z + dot(local, vec3<f32>(3.1, 2.3, 2.7)) * scale + phase;
    off = off + vec3<f32>(sin(a) * dir.x, 0.6 * sin(a * 1.31 + 1.7), sin(a) * dir.y) * fl
        + vec3<f32>(side.x, 0.0, side.y) * (0.5 * fl * cos(a * 0.77));
    // Keep the trunk's length: drop by about bend² / (2h).
    let lat = length(off.xz);
    off.y = off.y - min(0.5 * lat * lat / max(h, 0.25), h * 0.5);
    return off;
}
