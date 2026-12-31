// Fate volumetric lighting: quarter-resolution ray-marched sun shafts (using
// the cascaded shadow maps) and night headlight/lamp cones with temporal
// interleaved-gradient jitter and history blending, plus a cheap screen-space
// radial god-rays fallback (`fs_godrays`) for Low settings.
// `common.wgsl` is prepended (group 0 = scene globals + shadow map).
// Group 1 uses the shared fullscreen layout:
//   binding 0 (`v_src`): HDR scene (linear depth in `.a`)
//   binding 1 (`v_samp`): linear clamp sampler
//   binding 2 (`v_post`): Post params
//   binding 3 (`v_hist`): previous frame's quarter-res volumetric buffer
//   binding 4 (`v_unused`): unused
//
// v_post.p[0]: intensity, anisotropy (g), steps, max_distance_m
// v_post.p[1]: headlight_intensity, temporal_blend, history_valid (0/1), time_s
// v_post.p[2]: quarter_texel_x, quarter_texel_y, sun_screen_u, sun_screen_v
// v_post.p[3]: sun_in_front (1/0), unused, unused, unused

struct VolPost {
    p: array<vec4<f32>, 4>,
};

@group(1) @binding(0) var v_src: texture_2d<f32>;
@group(1) @binding(1) var v_samp: sampler;
@group(1) @binding(2) var<uniform> v_post: VolPost;
@group(1) @binding(3) var v_hist: texture_2d<f32>;
@group(1) @binding(4) var v_unused: texture_2d<f32>;
@group(1) @binding(5) var v_unused2: texture_2d<f32>;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) ndc: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    var out: VsOut;
    let ndc = uv * 2.0 - vec2<f32>(1.0);
    out.clip = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = vec2<f32>(uv.x, 1.0 - uv.y);
    out.ndc = ndc;
    return out;
}

// Henyey-Greenstein phase function (normalized to ~1 at moderate forward scatter).
fn hg_phase(cos_theta: f32, g_aniso: f32) -> f32 {
    let g2 = g_aniso * g_aniso;
    let denom = max(1.0 + g2 - 2.0 * g_aniso * cos_theta, 0.05);
    return (1.0 - g2) / (4.0 * PI * pow(denom, 1.5));
}

// Temporal blue-noise-like interleaved gradient jitter in [0, 1).
fn temporal_jitter(pixel: vec2<f32>, t: f32) -> f32 {
    let frame = fract(t * 7.13) * 31.7;
    let p = pixel + vec2<f32>(frame, frame * 1.618);
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

// Fast 1-tap shadow test in pre-projected light clip space for a single
// uniform cascade slice (avoids per-step matrix multiplies and divergent
// cascade indexing inside the volumetric ray-march loop).
fn shadow_clip(lp: vec3<f32>, c: i32) -> f32 {
    let uv = lp.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
    if any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || lp.z > 1.0 {
        return 1.0;
    }
    return textureSampleCompareLevel(shadow_map, shadow_samp, uv, c, lp.z - 0.0015);
}

// Volumetric headlight / night lamp spotlight contribution at world point `wp`.
fn headlight_scatter(wp: vec3<f32>, ray_dir: vec3<f32>) -> vec3<f32> {
    let inv_range = g.headlight[0].w;
    if inv_range <= 0.0 {
        return vec3<f32>(0.0);
    }
    let to_pt = wp - g.headlight[0].xyz;
    let dist = length(to_pt);
    let norm_d = dist * inv_range;
    if norm_d >= 1.0 || dist < 0.25 {
        return vec3<f32>(0.0);
    }
    let dir = to_pt / dist;
    let cos_angle = dot(dir, g.headlight[1].xyz);
    let cone = smoothstep(g.headlight[1].w, g.headlight[2].w, cos_angle);
    if cone <= 0.001 {
        return vec3<f32>(0.0);
    }
    let atten = (1.0 - norm_d) * (1.0 - norm_d) / (1.0 + 0.04 * dist * dist);
    let phase = 0.35 + 0.65 * hg_phase(dot(ray_dir, dir), 0.55);
    return g.headlight[2].rgb * (cone * atten * phase);
}

@fragment
fn fs_march(in: VsOut) -> @location(0) vec4<f32> {
    let intensity = v_post.p[0].x;
    let g_aniso = clamp(v_post.p[0].y, 0.0, 0.92);
    let steps = i32(clamp(v_post.p[0].z, 4.0, 20.0));
    let max_dist = max(v_post.p[0].w, 10.0);
    let hl_str = v_post.p[1].x;
    let blend = clamp(v_post.p[1].y, 0.05, 1.0);
    let hist_valid = v_post.p[1].z > 0.5;
    let time_s = v_post.p[1].w;

    let far_clip = g.inv_view_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    let ray_dir = normalize(far_clip.xyz / far_clip.w - g.eye.xyz);
    let scene_depth = max(textureSampleLevel(v_src, v_samp, in.uv, 0.0).a, 0.1);
    let cos_view = max(dot(ray_dir, g.cam_fwd.xyz), 0.1);
    let ray_max = min(scene_depth / cos_view, max_dist);

    let step_len = ray_max / f32(steps);
    let jitter = temporal_jitter(in.clip.xy, time_s);
    let shadow_count = i32(g.shadow.x);
    let sun_up = g.sun_dir.y > 0.01;
    let use_shadow = sun_up && shadow_count > 0;
    let vol_cascade = max(shadow_count - 1, 0);
    let sun_term = g.sun_color.rgb * (hg_phase(dot(ray_dir, g.sun_dir.xyz), g_aniso) * intensity);
    let has_hl = hl_str > 0.001 && g.headlight[0].w > 0.0;
    let hl_scale = hl_str * 1.4;
    let hf = g.height_fog;
    let inv_hf_z = 1.0 / max(hf.z, 0.5);

    // Pre-project ray start and step into light clip space once (orthographic).
    var lp = vec3<f32>(0.0);
    var lp_step = vec3<f32>(0.0);
    if use_shadow {
        let vp = g.cascade_vp[vol_cascade];
        lp = (vp * vec4<f32>(g.eye.xyz + ray_dir * (jitter * step_len), 1.0)).xyz;
        lp_step = (vp * vec4<f32>(ray_dir * step_len, 0.0)).xyz;
    }

    var accum = vec3<f32>(0.0);
    var transmittance = 1.0;

    for (var i = 0; i < 20; i = i + 1) {
        if i >= steps {
            break;
        }
        let d = (f32(i) + jitter) * step_len;
        let wp = g.eye.xyz + ray_dir * d;

        // Atmospheric dust + height fog scattering density.
        let h_exp = exp(clamp(-(wp.y - hf.y) * inv_hf_z, -12.0, 4.0));
        let density = max(g.horizon.w + hf.x * h_exp, 0.0012);
        let seg_scatter = density * step_len;

        var inscatter = vec3<f32>(0.0);
        if sun_up {
            let lit = select(1.0, shadow_clip(lp, vol_cascade), use_shadow);
            inscatter = inscatter + sun_term * lit;
            lp = lp + lp_step;
        }
        if has_hl && d < 50.0 {
            inscatter = inscatter + headlight_scatter(wp, ray_dir) * hl_scale;
        }

        accum = accum + inscatter * (seg_scatter * transmittance);
        transmittance = transmittance * max(1.0 - seg_scatter * 0.5, 0.0);
    }

    // Clamp peak scattering so bright sun shafts remain balanced.
    accum = min(accum, vec3<f32>(2.5));

    // Temporal accumulation with previous quarter-res buffer for smooth, noise-free shafts.
    if hist_valid {
        let hist = textureSampleLevel(v_hist, v_samp, in.uv, 0.0).rgb;
        accum = mix(hist, accum, blend);
    }

    return vec4<f32>(accum, 1.0);
}

// Cheap 8-tap screen-space radial god rays fallback for Low settings / WebGL2.
@fragment
fn fs_godrays(in: VsOut) -> @location(0) vec4<f32> {
    let intensity = v_post.p[0].x;
    let sun_in_front = v_post.p[3].x > 0.5;
    if !sun_in_front || g.sun_dir.y <= 0.01 || intensity <= 1e-4 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let sun_uv = v_post.p[2].zw;
    let delta = (sun_uv - in.uv) * (1.0 / 8.0) * 0.85;
    let jitter = temporal_jitter(in.clip.xy, v_post.p[1].w);
    var uv = in.uv + delta * jitter;
    var accum = 0.0;
    var decay = 1.0;
    for (var i = 0; i < 8; i = i + 1) {
        let clamped = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0));
        let depth = textureSampleLevel(v_src, v_samp, clamped, 0.0).a;
        let sky_mask = select(0.0, 1.0, depth > 10000.0);
        accum = accum + sky_mask * decay;
        decay = decay * 0.86;
        uv = uv + delta;
    }
    let radial = 1.0 - smoothstep(0.0, 1.2, length(in.uv - sun_uv));
    let rays = g.sun_color.rgb * (accum * (1.0 / 8.0) * radial * intensity * 0.25);
    return vec4<f32>(min(rays, vec3<f32>(1.5)), 1.0);
}
