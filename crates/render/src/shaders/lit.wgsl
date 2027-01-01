// Fate lit meshes (FATE-30): instanced vehicle parts and props with a
// base-colour texture, vertex colour (merged LOD meshes), decals, cascaded
// shadows and PBR-lite. `common.wgsl` is prepended.

@group(1) @binding(0) var base_tex: texture_2d<f32>;
@group(1) @binding(1) var base_samp: sampler;

// Panel dents (FATE-31 DentMap): `info` holds the falloff radius, the most
// a surface is pushed in and the occlusion at that depth
// (data/graphics.ron); each dented part has 8
// dents of world-space centre (xyz) and depth (w), from `Frame::dents`.
// `primer.rgb` is the loading colour streamed-in models fade from
// (FATE-119, data/graphics.ron `loading_primer`).
struct Dents {
    info: vec4<f32>,
    primer: vec4<f32>,
    d: array<vec4<f32>, 512>,
};
@group(2) @binding(0) var<uniform> dents: Dents;

struct Vertex {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
};

struct Instance {
    @location(4) m0: vec4<f32>,
    @location(5) m1: vec4<f32>,
    @location(6) m2: vec4<f32>,
    @location(7) m3: vec4<f32>,
    // Linear RGB albedo and alpha.
    @location(8) albedo: vec4<f32>,
    // x: roughness, y: metallic, z: checker cell size in metres (0 = off;
    // −1 on foliage: pressed by vehicles, FATE-128 motion),
    // w: dent tag (dent slot + 1; 0 = no dents), or minus the wind sway of
    // foliage in metres at 10 m up (FATE-128).
    @location(9) params: vec4<f32>,
    // rgb: emitted radiance; w: how far the colour is still the loading
    // primer (FATE-119; 0 = the part's own).
    @location(10) emissive: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) albedo: vec4<f32>,
    @location(3) params: vec4<f32>,
    @location(4) uv: vec2<f32>,
    @location(5) emissive: vec3<f32>,
    // x: loading-primer fade (see lit_fs); y: sunlight past the clouds
    // (FATE-128 sky), found per vertex since the clouds are kilometres
    // across.
    @location(6) fade: vec2<f32>,
};

@vertex
fn vs_main(v: Vertex, i: Instance) -> VsOut {
    return lit_vs(v, i);
}

fn lit_vs(v: Vertex, i: Instance) -> VsOut {
    let model = mat4x4<f32>(i.m0, i.m1, i.m2, i.m3);
    var world = model * vec4<f32>(v.pos, 1.0);
    // Rigid transforms only, so the upper 3x3 is fine for normals.
    let normal = (model * vec4<f32>(v.normal, 0.0)).xyz;
    var n_out = normal;
    // Passed on in params.w: how much the dent darkens the surface.
    var occl = 0.0;
    if i.params.w > 0.5 {
        // Push the surface in along its normal near each dent: the full
        // depth at the centre, easing to nothing at the radius
        // (push = depth · (1 − smoothstep(0, R, d))). The normal tilts with
        // the push's slope, so the dent catches the light.
        let base = (u32(i.params.w + 0.5) - 1u) * 8u;
        let radius = dents.info.x;
        let n = normalize(normal);
        var push = 0.0;
        var grad = vec3<f32>(0.0);
        for (var k = 0u; k < 8u; k = k + 1u) {
            let dent = dents.d[base + k];
            if dent.w > 0.0 {
                let off = world.xyz - dent.xyz;
                let d = length(off);
                let t = clamp(d / radius, 0.0, 1.0);
                push = push + dent.w * (1.0 - t * t * (3.0 - 2.0 * t));
                if d > 1e-4 && t < 1.0 {
                    // d(push)/d(d) = −depth · 6t(1 − t) / R, along off / d.
                    grad = grad - off / d * (dent.w * 6.0 * t * (1.0 - t) / radius);
                }
            }
        }
        let cap = dents.info.y;
        let scale = select(1.0, cap / push, push > cap);
        world = vec4<f32>(world.xyz - n * push * scale, 1.0);
        // p' = p − n·push(p): the new normal leans along the tangential
        // slope of the push.
        let gt = (grad - n * dot(grad, n)) * scale;
        n_out = normalize(n + gt);
        // The floor of a dent sees less sky: darken with the push.
        occl = dents.info.z * min(push / cap, 1.0);
    }
    // Foliage (FATE-128): bend and flutter in the wind (`wind.wgsl`), and
    // bend under and around vehicles; a pressed plant barely moves in the
    // wind.
    if i.params.w < -0.0005 {
        let scale = length(i.m1.xyz);
        let off = wind_offset(
            i.m3.xz,
            v.pos,
            scale,
            -i.params.w,
            g.wind[0],
            g.wind[1],
            g.wind[2],
        );
        var pressed = vec4<f32>(0.0);
        // params.z of -2 marks pressable foliage (`PRESSABLE_CELL`).
        if i.params.z < -1.5 {
            pressed = press_offset(world.xyz, max(v.pos.y, 0.0) * scale);
        }
        world = vec4<f32>(world.xyz + off * (1.0 - 0.8 * pressed.w) + pressed.xyz, 1.0);
    }
    var out: VsOut;
    out.clip = g.view_proj * world;
    out.world = world.xyz;
    out.normal = n_out;
    out.albedo = i.albedo * v.color;
    out.params = vec4<f32>(i.params.xyz, occl);
    out.uv = v.uv;
    out.emissive = i.emissive.rgb;
    out.fade = vec2<f32>(i.emissive.w, cloud_shadow(world.xyz));
    return out;
}

// How far a plant's vertex at world `p`, `h` m above the plant's base, is
// pushed by the vehicles pressing the foliage (FATE-128 motion): down and
// out from the nearest circles, full inside 70 % of a circle's radius and
// fading to nothing half the vertex's height outside it (so a tall bush
// leans away before the wheel reaches it). w: how pressed (0..1).
fn press_offset(p: vec3<f32>, h: f32) -> vec4<f32> {
    let n = u32(g.press_params.w);
    let b = g.press_box;
    if n == 0u || h <= 0.0 || h > g.press_params.z || p.x < b.x || p.z < b.y || p.x > b.z
        || p.z > b.w {
        return vec4<f32>(0.0);
    }
    var k = 0.0;
    var out = vec2<f32>(0.0);
    for (var j = 0u; j < n; j = j + 1u) {
        let c = g.press[j];
        let v = p.xz - c.xy;
        let d = length(v);
        let a = c.w * (1.0 - smoothstep(c.z * 0.7, c.z + h * 0.5, d));
        if a > 0.0 {
            k = max(k, a);
            if d > 1e-3 {
                out = out + v / d * a;
            }
        }
    }
    // Tree crowns are out of reach.
    k = k * (1.0 - smoothstep(g.press_params.z * 0.6, g.press_params.z, h));
    let len = length(out);
    var dir = vec2<f32>(0.0);
    if len > 1e-4 {
        dir = out / len;
    }
    let side = k * h * g.press_params.y;
    return vec4<f32>(dir.x * side, -k * h * g.press_params.x, dir.y * side, k);
}

@fragment
fn fs_main(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let tex = textureSample(base_tex, base_samp, in.uv);
    // An alpha-tested cutout (FATE-128): a negative albedo alpha holds the
    // cutoff, and texels under it are not drawn.
    if in.albedo.a < 0.0 && tex.a < -in.albedo.a {
        discard;
    }
    if in.fade.x <= -1.0 && !dither_keep(in.clip.xy, in.fade.x) {
        discard;
    }
    return lit_fs(in, front, tex.rgb);
}

// See-through draws (FATE-158): the player's own vehicle, dithered away
// around the reticle and the locked target so it never hides what is aimed
// at. A 4×4 ordered (Bayer) screen-door pattern removes a share of pixels
// that is the circle's strength inside 55 % of its radius, easing to none
// at its edge; the depth stays exact where pixels remain.
fn cut_share(c: vec4<f32>, p: vec2<f32>) -> f32 {
    if c.w <= 0.0 || c.z <= 0.0 {
        return 0.0;
    }
    let d = length(p - c.xy) / c.z;
    return c.w * (1.0 - smoothstep(0.55, 1.0, d));
}

// The 2×2 Bayer value at a pixel's low bits: 0 2 / 3 1.
fn bayer2(x: u32, y: u32) -> u32 {
    return ((x ^ y) << 1u) | y;
}

// The 4×4 Bayer threshold for pixel `p`, in (0, 1).
fn bayer4(p: vec2<f32>) -> f32 {
    let x = u32(p.x);
    let y = u32(p.y);
    let v = 4u * bayer2(x & 1u, y & 1u) + bayer2((x >> 1u) & 1u, (y >> 1u) & 1u);
    return (f32(v) + 0.5) / 16.0;
}

@fragment
fn fs_cut(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    // Sample before any discard: textureSample needs uniform control flow.
    let tex = textureSample(base_tex, base_samp, in.uv).rgb;
    let share = max(cut_share(g.cut0, in.clip.xy), cut_share(g.cut1, in.clip.xy));
    if share > bayer4(in.clip.xy) {
        discard;
    }
    return lit_fs(in, front, tex);
}

// A placed structure crossing to its far version, or leaving at its draw
// distance (FATE-128), as a screen-door dither: `code` −(1 + a) keeps the
// pixels whose noise is at least a (going out), −(2 + a) those under a
// (coming in), so the two versions share the pixels exactly. The noise is
// interleaved gradient noise on the pixel grid.
fn dither_keep(px: vec2<f32>, code: f32) -> bool {
    let n = fract(52.9829189 * fract(dot(floor(px), vec2<f32>(0.06711056, 0.00583715))));
    let c = -code;
    if c < 2.0 {
        return n >= c - 1.0;
    }
    return n < c - 2.0;
}

fn lit_fs(in: VsOut, front: bool, tex: vec3<f32>) -> vec4<f32> {
    var albedo = in.albedo.rgb * tex;
    let cell = in.params.z;
    if cell > 0.0 {
        let c = floor(in.world.x / cell) + floor(in.world.z / cell);
        if c - 2.0 * floor(c / 2.0) > 0.5 {
            albedo = albedo * 0.72;
        }
    }
    var n = normalize(in.normal);
    if !front {
        n = -n;
    }
    albedo = albedo * (1.0 - in.params.w);
    albedo = mix(albedo, dents.primer.rgb, max(in.fade.x, 0.0));
    var s = Surface(albedo, in.params.x, in.params.y);
    s = apply_decals(in.world, n, s);
    // Meshes get wet but hold no puddles (vehicle roofs, crates).
    s = apply_weather(in.world, n, s, 0.0, 0.25);
    let color = shade(s, n, in.world, in.emissive, in.fade.y);
    let depth_m = max(dot(in.world - g.eye.xyz, g.cam_fwd.xyz), 0.05);
    return vec4<f32>(color, depth_m);
}

// Treads (FATE-135): a belt of grooves running around a tread mesh's loop.
// The loop is a stadium in the plane of the mesh's long axis and +Y: two
// straight runs of half-length L joined by half circles of radius r about
// `centre`. A point's place along it, s, runs forward along the bottom run,
// up the front arc, back along the top and down the rear arc; the grooves
// (each pitch one track shoe) sit at fract((s + scroll) / pitch), so as `scroll` grows (the
// track runs forward, toward −axis) they move to lower s: rearward along
// the bottom, which stays still against the ground, and forward along the
// top.

struct TreadInstance {
    @location(4) m0: vec4<f32>,
    @location(5) m1: vec4<f32>,
    @location(6) m2: vec4<f32>,
    @location(7) m3: vec4<f32>,
    @location(8) albedo: vec4<f32>,
    @location(9) params: vec4<f32>,
    @location(10) emissive: vec4<f32>,
    // scroll (m), pitch (m), groove depth, flatten.
    @location(11) tread: vec4<f32>,
    // axis (0 = x, 2 = z), half run L, end radius r, the links' grey.
    @location(12) shape: vec4<f32>,
    // The loop's centre in the mesh's space.
    @location(13) centre: vec4<f32>,
};

struct TreadOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) albedo: vec4<f32>,
    @location(3) params: vec4<f32>,
    @location(4) uv: vec2<f32>,
    @location(5) emissive: vec3<f32>,
    @location(6) fade: vec2<f32>,
    // (along the axis, up) from the loop's centre, mesh space.
    @location(7) loop_pos: vec2<f32>,
    @location(8) tread: vec4<f32>,
    @location(9) shape: vec4<f32>,
};

@vertex
fn vs_tread(v: Vertex, t: TreadInstance) -> TreadOut {
    let o = lit_vs(v, Instance(t.m0, t.m1, t.m2, t.m3, t.albedo, t.params, t.emissive));
    let q = v.pos - t.centre.xyz;
    let along = select(q.z, q.x, t.shape.x < 1.0);
    return TreadOut(
        o.clip, o.world, o.normal, o.albedo, o.params, o.uv, o.emissive, o.fade,
        vec2<f32>(along, q.y), t.tread, t.shape,
    );
}

/// The place along the loop of a point `p` (along, up) from its centre.
fn tread_s(p: vec2<f32>, half_run: f32, r: f32) -> f32 {
    let a = p.x;
    let y = p.y;
    if abs(a) <= half_run {
        // The bottom run goes forward (−axis) first, then the top comes back.
        if y < 0.0 {
            return half_run - a;
        }
        return 3.0 * half_run + PI * r + a;
    }
    if a < -half_run {
        // The front arc, from the bottom (−π/2) up to the top (+π/2).
        let th = atan2(y, -half_run - a);
        return 2.0 * half_run + r * (th + 0.5 * PI);
    }
    // The rear arc, from the top down to the bottom.
    let th = atan2(-y, a - half_run);
    return 4.0 * half_run + PI * r + r * (th + 0.5 * PI);
}

@fragment
fn fs_tread(in: TreadOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let half_run = in.shape.y;
    let r = in.shape.z;
    let perimeter = 4.0 * half_run + 2.0 * PI * r;
    // A whole number of grooves around the loop, so the belt has no seam.
    let pitch = perimeter / max(round(perimeter / max(in.tread.y, 1e-3)), 1.0);
    let s = tread_s(in.loop_pos, half_run, r);
    let phase = fract((s + in.tread.x) / pitch);
    // Each pitch is one track shoe: a dark joint gap at the shoe's ends, a
    // light grouser ridge across its middle and its shadow behind it, the
    // edges softened by a pixel's worth of s, and the pattern faded out
    // where a pitch is under two pixels.
    let px = max(fwidth(s) / pitch, 1e-4);
    let e = px + 0.02;
    let joint = 1.0 - smoothstep(0.0, 0.06 + e, phase) + smoothstep(0.96 - e, 1.0, phase);
    let ridge = smoothstep(0.40 - e, 0.44, phase) * (1.0 - smoothstep(0.54, 0.58 + e, phase));
    let shadow = smoothstep(0.56 - e, 0.60, phase) * (1.0 - smoothstep(0.66, 0.70 + e, phase));
    let visible = clamp(1.0 / (2.0 * px) - 0.5, 0.0, 1.0);
    let g = in.tread.z * visible;
    let shoe = 1.0 - g * (0.85 * joint + 0.45 * shadow) + g * 0.55 * ridge;
    // The texture's own detail smoothed away towards the links' worn
    // steel (`flatten`), so its baked lines do not fight the moving
    // grooves, which then darken the links.
    // A tread mesh whose `u` runs along the loop over its perimeter
    // (tools/blender/repair_treads.py) slides its texture with the belt.
    let sharp = textureSample(base_tex, base_samp, in.uv + vec2<f32>(in.tread.x / perimeter, 0.0)).rgb;
    let steel = vec3<f32>(in.shape.w) / max(in.albedo.rgb, vec3<f32>(1e-3));
    let tex = mix(sharp, steel, in.tread.w) * shoe;
    let lit = VsOut(in.clip, in.world, in.normal, in.albedo, in.params, in.uv, in.emissive, in.fade);
    return lit_fs(lit, front, tex);
}
