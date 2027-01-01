// Fate water (FATE-137): a sum of sines with fractional Brownian motion
// (GPU Gems 1, chapter 1, "Effective Water Simulation from Physical
// Models"), shaded with Cook-Torrance GGX for the sun, the analytic sky as
// the reflected environment, Schlick Fresnel (F0 0.02), the bed tinted by
// what gets through the water and foam at the shallows and the ford's
// edges. Depth comes from the bed height each vertex carries, not the depth
// buffer. `common.wgsl` is prepended.
//
// Two passes over the same mesh (WebGL2 has no dual-source blending):
// `fs_tint` multiplies the scene behind by the transmittance, then
// `fs_main` adds the light the water sends back.

struct WaterKind {
    // amplitude m, wavelength m, phase speed m/s, octaves.
    wave0: vec4<f32>,
    // vertex octaves, lacunarity, persistence, direction turn per octave.
    wave1: vec4<f32>,
    // downstream drift m/s, absorption depth m, foam depth m, roughness.
    look: vec4<f32>,
    shallow: vec4<f32>,
    deep: vec4<f32>,
    // What gets through 1 m of water, per colour.
    transmit: vec4<f32>,
};

struct WaterParams {
    kinds: array<WaterKind, 4>,
};

@group(1) @binding(0) var<uniform> wp: WaterParams;

struct Vertex {
    @location(0) pos: vec3<f32>,
    // Surface minus bed, m (negative just past the waterline).
    @location(1) depth: f32,
    // Downhill along the surface.
    @location(2) flow: vec2<f32>,
    @location(3) kind: f32,
    // How steeply the bed falls away, m per m.
    @location(9) slope: f32,
};

struct Instance {
    @location(4) m0: vec4<f32>,
    @location(5) m1: vec4<f32>,
    @location(6) m2: vec4<f32>,
    @location(7) m3: vec4<f32>,
    @location(8) tint: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) depth: f32,
    @location(2) flow: vec2<f32>,
    @location(3) @interpolate(flat) kind: u32,
    @location(4) slope: f32,
};

// The flow's direction, leaning on a tiny constant drift so it stays
// continuous where the ground is flat.
fn flow_dir(f: vec2<f32>) -> vec2<f32> {
    return normalize(f + vec2<f32>(2e-4, 1e-4));
}

// The direction of the first octave, radians from +x: a steady wind, the
// same everywhere, so the wave fronts stay straight where a river bends
// (the flow only drifts the pattern; see `flowing`).
const WIND: f32 = 0.6;

// The wave sum at `p` (m, horizontal) for `n` octaves at time `t`: x the
// height, y and z its slopes along x and z. Octave i: amplitude a·pⁱ,
// wavelength λ/lⁱ, direction turned i·θ from the wind, phase speed scaled
// by sqrt(wavelength) (deeper-water dispersion), so short waves are slower.
// Octaves shorter than about four pixels (`footprint`, m per pixel) fade
// out, so distant water does not alias into streaks.
fn waves(p: vec2<f32>, k: WaterKind, n: u32, t: f32, footprint: f32) -> vec3<f32> {
    var a = k.wave0.x;
    var lambda = k.wave0.y;
    let base = WIND;
    var out = vec3<f32>(0.0);
    for (var i = 0u; i < n; i = i + 1u) {
        // Each octave is shorter than the last: once one is below two
        // pixels, so is every one after it, and they all fade to nothing.
        if lambda < 2.0 * footprint {
            break;
        }
        let th = base + f32(i) * k.wave1.w;
        let d = vec2<f32>(cos(th), sin(th));
        let kk = 6.2831853 / lambda;
        let c = k.wave0.z * sqrt(lambda / k.wave0.y);
        let ph = kk * (dot(d, p) - c * t) + f32(i) * 1.7;
        let keep = smoothstep(2.0 * footprint, 4.0 * footprint, lambda);
        out.x = out.x + a * keep * sin(ph);
        let s = a * keep * kk * cos(ph);
        out.y = out.y + s * d.x;
        out.z = out.z + s * d.y;
        a = a * k.wave1.z;
        lambda = lambda / k.wave1.y;
    }
    return out;
}

// The waves drifted downstream by the flow, as a two-phase flow map: each
// phase drifts for FLOW_PERIOD seconds and starts again, and the two are
// cross-faded half a period apart, so the drift never stretches the
// pattern however long the game runs.
const FLOW_PERIOD: f32 = 6.0;

fn flowing(p: vec2<f32>, dir: vec2<f32>, k: WaterKind, n: u32, t: f32, footprint: f32) -> vec3<f32> {
    let ph0 = fract(t / FLOW_PERIOD);
    let ph1 = fract(t / FLOW_PERIOD + 0.5);
    let drift = dir * k.look.x * FLOW_PERIOD;
    let w = abs(1.0 - 2.0 * ph0);
    // The phases depend on time only, so every pixel takes the same branch:
    // near either end of the cross-fade only one sample counts.
    if w < 0.02 {
        return waves(p - drift * ph0, k, n, t, footprint);
    }
    if w > 0.98 {
        return waves(p - drift * ph1, k, n, t, footprint);
    }
    let a = waves(p - drift * ph0, k, n, t, footprint);
    let b = waves(p - drift * ph1, k, n, t, footprint);
    return mix(a, b, w);
}

// Waves die out over the last 0.6 m towards the bank.
fn calm(depth: f32) -> f32 {
    return smoothstep(0.0, 0.6, depth);
}

@vertex
fn vs_main(v: Vertex, i: Instance) -> VsOut {
    let model = mat4x4<f32>(i.m0, i.m1, i.m2, i.m3);
    var world = (model * vec4<f32>(v.pos, 1.0)).xyz;
    let kind = u32(round(v.kind));
    let k = wp.kinds[kind];
    let t = g.eye.w;
    let dir = flow_dir(v.flow);
    let w = flowing(world.xz, dir, k, u32(k.wave1.x), t, 0.0);
    world.y = world.y + w.x * calm(v.depth);
    var out: VsOut;
    out.clip = g.view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    out.depth = v.depth;
    out.flow = v.flow;
    out.kind = kind;
    out.slope = v.slope;
    return out;
}

// What both passes share: what gets through, the foam, the bank edge and
// the fog, for a pixel of water.
struct WaterPixel {
    // transmit^depth per colour: the bed behind, tinted.
    through: vec3<f32>,
    foam: f32,
    edge: f32,
    fog: f32,
};

// Foam where the water is shallow, and where the bed falls away steeply
// under shallow water (the ford's lip, the banks), broken into streaks that
// run along the flow and drift downstream.
fn foam_at(in: VsOut, k: WaterKind, dir: vec2<f32>, t: f32) -> f32 {
    let depth = in.depth;
    let shallow = 1.0 - smoothstep(0.0, k.look.z, depth);
    let lip = smoothstep(0.25, 0.8, in.slope) * (1.0 - smoothstep(0.05, 0.45, depth));
    let across = vec2<f32>(-dir.y, dir.x);
    let q = vec2<f32>(dot(in.world.xz, dir) * 0.45 - t * 0.6, dot(in.world.xz, across) * 3.2);
    let streak = smoothstep(0.58, 0.85, noise2(q) * 0.65 + noise2(q * 2.3 + 11.0) * 0.35);
    let breakup = smoothstep(0.55, 0.85, noise2(in.world.xz * 1.6 - dir * t * 0.7));
    return clamp(0.5 * shallow * breakup + lip * streak, 0.0, 1.0) * step(0.0, depth);
}

fn surface(in: VsOut, k: WaterKind, dir: vec2<f32>, t: f32) -> WaterPixel {
    var s: WaterPixel;
    let d = max(in.depth, 0.0);
    s.through = pow(max(k.transmit.rgb, vec3<f32>(1e-3)), vec3<f32>(d));
    s.foam = foam_at(in, k, dir, t);
    // The surface fades out where it meets the bank.
    s.edge = smoothstep(-0.02, 0.06, in.depth);
    s.fog = fog_amount(in.world);
    return s;
}

// How much a fully foamed pixel is foam (the rest is still water).
const FOAM: f32 = 0.6;

fn schlick(ndv: f32) -> f32 {
    return 0.02 + 0.98 * pow(1.0 - max(ndv, 1e-4), 5.0);
}

// Pass 1: the scene behind times what gets through. Light reflected at the
// surface (Fresnel, from the flat surface; the waves only move the
// highlights) and foam does not get through. Faded towards 1 by the fog,
// which the scene behind already carries.
@fragment
fn fs_tint(in: VsOut) -> @location(0) vec4<f32> {
    let k = wp.kinds[in.kind];
    let t = g.eye.w;
    let s = surface(in, k, flow_dir(in.flow), t);
    let v = normalize(g.eye.xyz - in.world);
    let f = schlick(abs(v.y));
    var through = s.through * (1.0 - f) * (1.0 - FOAM * s.foam);
    through = mix(vec3<f32>(1.0), through, s.edge * (1.0 - s.fog));
    return vec4<f32>(through, 1.0);
}

// Pass 2, added: light scattered back out of the water body (what did not
// get through), the sky reflected, the sun's highlight and the foam.
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let k = wp.kinds[in.kind];
    let t = g.eye.w;
    let dir = flow_dir(in.flow);
    let depth = in.depth;
    let s = surface(in, k, dir, t);
    // The normal from every octave, per pixel, so a coarse far chunk still
    // shades finely.
    let footprint = length(fwidth(in.world.xz));
    let w = flowing(in.world.xz, dir, k, u32(k.wave0.w), t, footprint) * calm(depth);
    let n = normalize(vec3<f32>(-w.y, 1.0, -w.z));
    let v = normalize(g.eye.xyz - in.world);
    let l = g.sun_dir.xyz;
    let fresnel = schlick(dot(n, v));
    let sh = shadow_factor(in.world, n) * cloud_shadow(in.world);
    // The sky in the mirror direction: the environment light.
    let reflected = sky_color(reflect(-v, n)) * (0.35 + 0.65 * sh);
    let sun = ggx_specular(n, v, l, k.look.w, vec3<f32>(0.02)) * g.sun_color.rgb
        * max(dot(n, l), 0.0) * sh;
    // Scattered light, coloured from shallow to deep, as strong as the bed
    // is hidden.
    let absorbed = 1.0 - exp(-max(depth, 0.0) / max(k.look.y, 0.01));
    let body = mix(k.shallow.rgb, k.deep.rgb, absorbed);
    let sky_mid = mix(g.horizon.rgb, g.zenith.rgb, 0.5);
    let lit = g.sun_color.rgb * max(l.y, 0.0) * (0.3 + 0.7 * sh) / PI + sky_mid * 0.6;
    let hidden = 1.0 - dot(s.through, vec3<f32>(1.0 / 3.0));
    var color = body * lit * (1.0 - fresnel) * hidden + reflected * fresnel + sun;
    color = color * (1.0 - FOAM * s.foam) + vec3<f32>(0.8) * lit * FOAM * s.foam;
    return vec4<f32>(color * s.edge * (1.0 - s.fog), 0.0);
}
