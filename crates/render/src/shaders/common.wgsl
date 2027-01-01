// Fate shared scene code (FATE-30), prepended to every scene shader: the
// globals, decals and shadow bindings (group 0), the sky gradient, distance
// and height fog, cascaded shadow lookup, projected decals and PBR-lite
// shading. Outputs are linear HDR radiance; tone mapping happens later.

struct Globals {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    cascade_vp: array<mat4x4<f32>, 4>,
    // xyz: eye, w: time in seconds (particles).
    eye: vec4<f32>,
    // xyz: camera forward, w: near plane.
    cam_fwd: vec4<f32>,
    cam_right: vec4<f32>,
    cam_up: vec4<f32>,
    // xyz: unit direction towards the sun.
    sun_dir: vec4<f32>,
    moon_dir: vec4<f32>,
    moon_color: vec4<f32>,
    // Position and inverse range, direction and outer cone cosine,
    // linear radiance and inner cone cosine.
    headlight: array<vec4<f32>, 3>,
    // xyz: grid lower corner, w: inverse spacing (zero disables).
    irradiance_min: vec4<f32>,
    // x: ambient floor, y: normal bias in cells, z: number of cells per side.
    irradiance_params: vec4<f32>,
    // rgb: sun radiance, w: exposure.
    sun_color: vec4<f32>,
    zenith: vec4<f32>,
    // rgb: horizon and fog colour, w: distance fog density per metre.
    horizon: vec4<f32>,
    ground: vec4<f32>,
    // x: density at the base, y: base height, z: e-folding height.
    height_fog: vec4<f32>,
    // Far depth of each cascade, metres along the view axis.
    splits: vec4<f32>,
    // x: cascade count, y: 1 / shadow size, z: shadow distance, w: unused.
    shadow: vec4<f32>,
    // x, y: viewport in pixels; z: live decals; w: 1 when the final target
    // needs manual sRGB encoding.
    viewport: vec4<f32>,
    // See-through circles (FATE-158): xy centre in pixels, z radius in
    // pixels, w strength (0 = off). The reticle, then the locked target.
    cut0: vec4<f32>,
    cut1: vec4<f32>,
    // The wind field (FATE-128 motion), as `wind.wgsl` reads it.
    wind: array<vec4<f32>, 3>,
    // Foliage pressed by vehicles (FATE-128 motion, `press.rs`): 48 circles of
    // (x, z, radius, strength), the box around them (min x, z, max x, z) and
    // (flatten, push, max height m, count).
    press: array<vec4<f32>, 48>,
    press_box: vec4<f32>,
    press_params: vec4<f32>,
    // The sky (FATE-128, `sky.rs`): (cover, cloud layer y, 1 / scale m,
    // opacity), (drift x, drift z, stars, shadow), (star density, 0, 0, 0).
    sky: array<vec4<f32>, 3>,
    // The sunlight left past the clouds on a 24 × 24 grid around the camera,
    // four cells to a vec4 (`SkyState::shadow_grid`), and (origin x, z,
    // 1 / cell m, cells on a side).
    cloud_grid: array<vec4<f32>, 144>,
    cloud_grid_at: vec4<f32>,
    // Weather (FATE-160): x wetness, y puddle share, z rain, w unused.
    weather: vec4<f32>,
    // Per cascade, the share of the shadow map's side it draws into
    // (FATE-128 noon perf: the farthest may use less).
    shadow_scale: vec4<f32>,
    // Per cascade, its layer in the shadow array (the farthest one swaps
    // between its own and a spare).
    shadow_layers: vec4<f32>,
};

struct DecalRaw {
    inv: mat4x4<f32>,
    color: vec4<f32>,
    // x: kind (0 dirt, 1 scorch, 2 scratch), y: seed.
    params: vec4<f32>,
};

struct Decals {
    items: array<DecalRaw, 64>,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var<uniform> decals: Decals;
@group(0) @binding(2) var shadow_map: texture_depth_2d_array;
@group(0) @binding(3) var shadow_samp: sampler_comparison;
@group(0) @binding(4) var irradiance_tex: texture_3d<f32>;
@group(0) @binding(5) var irradiance_samp: sampler;

const PI: f32 = 3.14159265;

fn hash21(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(123.34, 456.21));
    let r = q + dot(q, q + 45.32);
    return fract(r.x * r.y);
}

fn noise2(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash21(i);
    let b = hash21(i + vec2<f32>(1.0, 0.0));
    let c = hash21(i + vec2<f32>(0.0, 1.0));
    let d = hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn fbm2(p: vec2<f32>) -> f32 {
    return 0.5 * noise2(p) + 0.3 * noise2(p * 2.07 + 17.0) + 0.2 * noise2(p * 4.13 + 31.0);
}

// Cloud density at ground point `p` (x, z) of the cloud layer, 0..1:
// `octaves` of value noise drifting with the wind, cut by the cover.
fn cloud_density(p: vec2<f32>, octaves: i32) -> f32 {
    let q = (p + g.sky[1].xy) * g.sky[0].z;
    var n = 0.0;
    var amp = 0.5;
    var f = 1.0;
    var norm = 0.0;
    for (var i = 0; i < octaves; i = i + 1) {
        n = n + amp * noise2(q * f + vec2<f32>(f32(i) * 17.3, f32(i) * 7.1));
        norm = norm + amp;
        amp = amp * 0.5;
        f = f * 2.03;
    }
    n = n / norm;
    let cover = g.sky[0].x;
    // Cover 0: nothing passes; 1: everything does.
    let cut = 1.0 - cover;
    return smoothstep(cut - 0.08, cut + 0.22, n) * step(0.001, cover);
}

// How much sunlight reaches `world` past the clouds (FATE-128 sky): 1 in
// the clear, down to 1 − shadow under a thick cloud, found where the ray to
// the sun meets the cloud layer. The volumetric pass can multiply its sun
// term by this for shafts through the gaps.
// The CPU fills a grid around the camera with the same noise each frame,
// so this is one bilinear lookup (all 1 at night or with no cloud).
fn cloud_grid_cell(i: i32, j: i32) -> f32 {
    let n = i32(g.cloud_grid_at.w);
    let k = u32(clamp(j, 0, n - 1) * n + clamp(i, 0, n - 1));
    return g.cloud_grid[k >> 2u][k & 3u];
}

fn cloud_shadow(world: vec3<f32>) -> f32 {
    if g.sky[0].x < 0.001 || g.sun_dir.y < 0.02 {
        return 1.0;
    }
    let uv = (world.xz - g.cloud_grid_at.xy) * g.cloud_grid_at.z - 0.5;
    let i = floor(uv);
    let f = uv - i;
    let x = i32(i.x);
    let z = i32(i.y);
    let a = mix(cloud_grid_cell(x, z), cloud_grid_cell(x + 1, z), f.x);
    let b = mix(cloud_grid_cell(x, z + 1), cloud_grid_cell(x + 1, z + 1), f.x);
    return mix(a, b, f.y);
}

// The sky gradient seen along unit direction `dir`, without the sun disc.
fn sky_color(dir: vec3<f32>) -> vec3<f32> {
    let up = dir.y;
    var c = mix(g.horizon.rgb, g.zenith.rgb, pow(clamp(up, 0.0, 1.0), 0.45));
    if up < 0.0 {
        let below = g.ground.rgb * 1.5 + g.horizon.rgb * 0.35;
        c = mix(g.horizon.rgb, below, clamp(-up * 3.0, 0.0, 1.0));
    }
    let s = max(dot(dir, g.sun_dir.xyz), 0.0);
    c = c + g.sun_color.rgb * (0.025 * pow(s, 6.0) + 0.05 * pow(s, 48.0));
    return c;
}

// Fraction of light lost to fog between the eye and `world`: exponential
// distance fog plus height fog integrated along the ray in closed form.
fn fog_amount(world: vec3<f32>) -> f32 {
    let d = world - g.eye.xyz;
    let dist = length(d);
    let hf = g.height_fog;
    let k = clamp(d.y / hf.z, -30.0, 30.0);
    let start = hf.x * exp(min(-(g.eye.y - hf.y) / hf.z, 20.0)) * dist;
    var height = start;
    if abs(k) > 1e-3 {
        height = start * (1.0 - exp(-k)) / k;
    }
    return 1.0 - exp(-(g.horizon.w * dist + height));
}

fn apply_fog(color: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    let dir = normalize(world - g.eye.xyz);
    let f = fog_amount(world);
    // Fog takes the sky's colour just above the horizon in that direction.
    let fc = sky_color(normalize(vec3<f32>(dir.x, max(dir.y, 0.0) * 0.3 + 0.02, dir.z)));
    return mix(color, fc, f);
}

// 0 (shadowed) to 1 (lit) from the cascaded shadow maps.
fn shadow_factor(world: vec3<f32>, n: vec3<f32>) -> f32 {
    let count = i32(g.shadow.x);
    if count == 0 {
        return 1.0;
    }
    let depth = dot(world - g.eye.xyz, g.cam_fwd.xyz);
    var c = count;
    for (var i = 0; i < count; i = i + 1) {
        if depth < g.splits[i] {
            c = i;
            break;
        }
    }
    if c >= count {
        return 1.0;
    }
    // Normal offset grows with the cascade's texel size.
    let ndl = clamp(dot(n, g.sun_dir.xyz), 0.0, 1.0);
    let scale = g.shadow_scale[c];
    let texel_world = 2.0 * g.splits[c] * g.shadow.y * 1.2 / scale;
    let offset = n * texel_world * (1.0 - 0.5 * ndl) + g.sun_dir.xyz * texel_world * 0.5;
    let p = g.cascade_vp[c] * vec4<f32>(world + offset, 1.0);
    let uv01 = p.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
    if any(uv01 < vec2<f32>(0.0)) || any(uv01 > vec2<f32>(1.0)) || p.z > 1.0 {
        return 1.0;
    }
    // Kept a texel inside the cascade's square, so no tap reads past it.
    let uv = clamp(uv01 * scale, vec2<f32>(g.shadow.y), vec2<f32>(scale - g.shadow.y));
    // Four bilinear compares half a texel and more apart: each filters
    // 2 × 2 texels, so the four cover about the 3 × 3 the nine point taps
    // did, in under half the samples (FATE-128 noon perf).
    let ts = g.shadow.y;
    let layer = i32(g.shadow_layers[c]);
    let o = ts * 0.75;
    let z = p.z - 0.0005;
    var lit = textureSampleCompareLevel(shadow_map, shadow_samp, uv + vec2<f32>(-o, -o), layer, z);
    lit += textureSampleCompareLevel(shadow_map, shadow_samp, uv + vec2<f32>(o, -o), layer, z);
    lit += textureSampleCompareLevel(shadow_map, shadow_samp, uv + vec2<f32>(-o, o), layer, z);
    lit += textureSampleCompareLevel(shadow_map, shadow_samp, uv + vec2<f32>(o, o), layer, z);
    lit = lit * 0.25;
    // Fade out over the last 10% of the shadow distance.
    let fade = smoothstep(g.shadow.z * 0.9, g.shadow.z, depth);
    return mix(lit, 1.0, fade);
}

struct Surface {
    albedo: vec3<f32>,
    rough: f32,
    metal: f32,
};

// Tints `s` with every decal box `world` is inside.
fn apply_decals(world: vec3<f32>, n: vec3<f32>, s: Surface) -> Surface {
    var o = s;
    let count = u32(g.viewport.z);
    for (var i = 0u; i < count; i = i + 1u) {
        let d = decals.items[i];
        let l = (d.inv * vec4<f32>(world, 1.0)).xyz;
        if any(abs(l) > vec3<f32>(0.5)) {
            continue;
        }
        let axis = normalize(vec3<f32>(d.inv[0].y, d.inv[1].y, d.inv[2].y));
        let facing = dot(n, axis);
        if facing < 0.15 {
            continue;
        }
        let uv = l.xz + vec2<f32>(0.5);
        let seed = d.params.y * 0.137;
        let edge = 1.0 - smoothstep(0.3, 0.5, max(abs(l.x), abs(l.z)));
        let fade = (1.0 - smoothstep(0.3, 0.5, abs(l.y))) * smoothstep(0.15, 0.5, facing);
        let r = length(l.xz) * 2.0;
        let kind = d.params.x;
        if kind < 0.5 {
            // Dirt: noisy splatter thinning towards the rim.
            let nz = fbm2(uv * 5.0 + seed) * 0.7 + noise2(uv * 23.0 + seed) * 0.3;
            let m = smoothstep(0.38, 0.62, nz + 0.38 - r * 0.5) * edge * fade * d.color.a;
            o.albedo = mix(o.albedo, d.color.rgb * (0.8 + 0.4 * nz), m);
            o.rough = mix(o.rough, 0.95, m);
            o.metal = mix(o.metal, 0.0, m);
        } else if kind < 1.5 {
            // Scorch: dark radial burn with a ragged edge.
            let nz = fbm2(uv * 5.0 + seed);
            let m = (1.0 - smoothstep(0.15, 0.95, r + (nz - 0.5) * 0.5)) * fade * d.color.a;
            o.albedo = mix(o.albedo, d.color.rgb, m);
            o.rough = mix(o.rough, 0.9, m);
            o.metal = mix(o.metal, 0.0, m * 0.7);
        } else {
            // Scratch: thin streaks of bare metal across the box.
            let row = floor(uv.y * 26.0);
            let jitter = hash21(vec2<f32>(row, seed));
            let along = smoothstep(jitter * 0.6, jitter * 0.6 + 0.1, uv.x)
                * (1.0 - smoothstep(0.4 + jitter * 0.6, 0.5 + jitter * 0.6, uv.x));
            let line = 1.0 - smoothstep(0.0, 0.18, abs(fract(uv.y * 26.0) - 0.5));
            let m = line * along * step(0.45, jitter) * edge * fade * d.color.a;
            o.albedo = mix(o.albedo, d.color.rgb, m);
            o.rough = mix(o.rough, 0.3, m);
            o.metal = mix(o.metal, 1.0, m);
        }
    }
    return o;
}

// Weather on a surface (FATE-160). Wetness (g.weather.x) darkens a surface
// open to the sky by `soak` and makes it glossy; undersides stay dry. On
// flat ground, puddles pool where a slow noise field passes the puddle share
// (g.weather.y) times `pool`, how readily the material holds water: dark,
// nearly mirror-smooth patches that the sky ambient reflects, flecked by
// raindrops while it rains (g.weather.z).
fn apply_weather(world: vec3<f32>, n: vec3<f32>, s: Surface, pool: f32, soak: f32) -> Surface {
    let wet = g.weather.x;
    if wet <= 0.0 {
        return s;
    }
    var o = s;
    let w = wet * smoothstep(-0.2, 0.6, n.y);
    o.albedo = o.albedo * (1.0 - soak * w);
    o.rough = mix(o.rough, o.rough * 0.35, w);
    let share = g.weather.y * pool * smoothstep(0.93, 0.985, n.y);
    if share > 0.0 {
        let nz = fbm2(world.xz * 0.22) * 0.75 + noise2(world.xz * 1.3 + 7.0) * 0.25;
        let t = 0.76 - share * 0.5;
        let m = smoothstep(t - 0.025, t + 0.025, nz);
        var still = 0.05;
        if g.weather.z > 0.0 {
            // Drops: cells that flick rough for a moment, re-drawn 10 times
            // a second.
            let frame = floor(g.eye.w * 10.0);
            let drop = step(1.0 - 0.03 * g.weather.z, hash21(floor(world.xz * 14.0) + frame * 0.731));
            still = mix(0.05, 0.14, drop);
        }
        o.albedo = mix(o.albedo, o.albedo * 0.45, m);
        o.rough = mix(o.rough, still, m);
    }
    return o;
}

fn ggx_specular(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, rough: f32, f0: vec3<f32>) -> vec3<f32> {
    let h = normalize(l + v);
    let ndl = max(dot(n, l), 0.0);
    let ndv = max(dot(n, v), 1e-4);
    let ndh = max(dot(n, h), 0.0);
    let a = rough * rough;
    let a2 = a * a;
    let d_denom = ndh * ndh * (a2 - 1.0) + 1.0;
    let d = a2 / (PI * d_denom * d_denom);
    let k = (rough + 1.0) * (rough + 1.0) / 8.0;
    let gv = ndv / (ndv * (1.0 - k) + k);
    let gl = ndl / (ndl * (1.0 - k) + k);
    let f = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - max(dot(h, v), 0.0), 5.0);
    return d * gv * gl * f / (4.0 * ndl * ndv + 1e-4);
}

// PBR-lite: Lambert plus GGX for the sun (shadowed), hemisphere ambient, a
// sky-coloured specular ambient, emission and fog. Linear HDR out.
// `cloud`: the sunlight left past the clouds (`cloud_shadow`, found per
// vertex by the callers).
fn shade(s: Surface, n_in: vec3<f32>, world: vec3<f32>, emissive: vec3<f32>, cloud: f32) -> vec3<f32> {
    let n = normalize(n_in);
    let v = normalize(g.eye.xyz - world);
    let l = g.sun_dir.xyz;
    let rough = clamp(s.rough, 0.05, 1.0);
    let metal = clamp(s.metal, 0.0, 1.0);
    let ndl = max(dot(n, l), 0.0);
    let sh = shadow_factor(world, n) * cloud;
    let f0 = mix(vec3<f32>(0.04), s.albedo, metal);
    let spec = ggx_specular(n, v, l, rough, f0);
    let diffuse = (1.0 - metal) * s.albedo / PI;
    var color = (diffuse + spec) * g.sun_color.rgb * ndl * sh;
    let sky_mid = mix(g.horizon.rgb, g.zenith.rgb, 0.5);
    let hemi = mix(g.ground.rgb, sky_mid, n.y * 0.5 + 0.5);
    var ambient = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    if g.irradiance_min.w > 0.0 {
        let cells = g.irradiance_params.z;
        let p = (world - g.irradiance_min.xyz) * g.irradiance_min.w
            + n * g.irradiance_params.y;
        let edge = min(p, vec3<f32>(cells) - p);
        let fade = clamp(min(min(edge.x, edge.y), edge.z), 0.0, 1.0);
        if fade > 0.0 {
            let probe = textureSampleLevel(irradiance_tex, irradiance_samp, p / cells, 0.0);
            ambient = mix(ambient, probe, fade);
        }
    }
    let ao = mix(g.irradiance_params.x, 1.0, ambient.a);
    color = color + (hemi * ao + sky_mid * ambient.rgb) * s.albedo * (1.0 - metal);
    let ndv = max(dot(n, v), 0.0);
    let fr = f0 + (max(vec3<f32>(1.0 - rough), f0) - f0) * pow(1.0 - ndv, 5.0);
    let r = reflect(-v, n);
    color = color + sky_color(r) * fr * (1.0 - rough * 0.7) * (0.35 + 0.65 * sh) * ao;
    color += diffuse * g.moon_color.rgb * max(dot(n, g.moon_dir.xyz), 0.0) * ao;
    if g.headlight[0].w > 0.0 {
        let to_light = g.headlight[0].xyz - world;
        let dist = length(to_light);
        let light = to_light / max(dist, 0.01);
        let cone = smoothstep(g.headlight[1].w, g.headlight[2].w, -dot(light, g.headlight[1].xyz));
        // Flat to mid range, then down to zero at the range: the road ahead
        // lights at grazing angles as far as a low beam throws.
        let reach = dist * g.headlight[0].w;
        let falloff = max(1.0 - reach * reach, 0.0);
        color += diffuse * g.headlight[2].rgb * max(dot(n, light), 0.0) * cone * falloff * falloff;
    }
    color += emissive;
    return apply_fog(color, world);
}
