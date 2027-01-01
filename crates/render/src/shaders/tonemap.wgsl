// Fate tone mapping and fused lens pass: auto-exposure, radial chromatic
// aberration, energy-conserving physically-based bloom composite (with optional
// procedural lens dirt), ACES filmic curve (Narkowicz 2015 fit), vignette,
// sRGB encoding and shadow-weighted film grain, with luma in alpha for FXAA.
// `fullscreen.wgsl` is prepended.
//
// src: the HDR scene; src2: the top bloom level (sum of N mip levels);
// src3: 1x1 adapted exposure texture (`.r`); src4: quarter-res volumetric buffer.
// p[0]: base exposure, bloom scatter (0..1), 1 / active_bloom_mips (0 when off), lens dirt intensity.
// p[1]: rgb = linear color grade, w = bitflags (bit 0 = auto-exposure, bit 1 = volumetric).
// p[2]: x = radial CA strength, y = vignette intensity, z = vignette smoothness, w = aspect.
// p[3]: x = grain intensity, y = grain shadow response, z = time (s), w = vignette roundness.

fn aces(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn srgb_encode(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

fn lens_dirt(uv: vec2<f32>) -> f32 {
    let d = uv - vec2<f32>(0.5);
    let r2 = dot(d, d);
    let p = uv * vec2<f32>(11.0, 7.0);
    let n = sin(p.x * 1.7 + cos(p.y * 2.3)) * 0.5 + 0.5;
    let n2 = sin(p.x * 3.1 - p.y * 2.9) * 0.5 + 0.5;
    return clamp((n * 0.6 + n2 * 0.4) * smoothstep(0.05, 0.45, r2), 0.0, 1.0);
}

// Fast temporal interleaved gradient noise for photographic film grain.
fn film_noise(pixel: vec2<f32>, t: f32) -> f32 {
    let frame_seed = fract(t * 17.31) * 53.7;
    let p = pixel + vec2<f32>(frame_seed, frame_seed * 1.37);
    let ign = fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
    return ign * 2.0 - 1.0;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let flags = u32(post.p[1].w + 0.5);
    let auto_exp_on = (flags & 1u) != 0u;
    let vol_on = (flags & 2u) != 0u;
    let auto_exp = select(1.0, textureSampleLevel(src3, samp, vec2<f32>(0.5, 0.5), 0.0).r, auto_exp_on);
    let exposure = post.p[0].x * auto_exp;
    let scatter = post.p[0].y;
    let inv_mips = post.p[0].z;
    let dirt_str = post.p[0].w;
    let ca_str = post.p[2].x;

    // Radial chromatic aberration: zero at centre, grows quadratically toward edges.
    var c = textureSampleLevel(src, samp, in.uv, 0.0).rgb;
    if ca_str > 1e-5 {
        let delta = in.uv - vec2<f32>(0.5);
        let r2 = dot(delta, delta);
        let shift = delta * (ca_str * r2 * 4.0);
        let uv_r = clamp(in.uv + shift, vec2<f32>(0.0), vec2<f32>(1.0));
        let uv_b = clamp(in.uv - shift, vec2<f32>(0.0), vec2<f32>(1.0));
        c.r = textureSampleLevel(src, samp, uv_r, 0.0).r;
        c.b = textureSampleLevel(src, samp, uv_b, 0.0).b;
    }
    if vol_on {
        c = c + textureSampleLevel(src4, samp, in.uv, 0.0).rgb;
    }
    c = c * exposure;

    if inv_mips > 0.0 && scatter > 0.0 {
        let bloom_avg = textureSampleLevel(src2, samp, in.uv, 0.0).rgb * inv_mips * exposure;
        let dirt = select(1.0, 1.0 + lens_dirt(in.uv) * dirt_str, dirt_str > 0.0);
        let k = clamp(scatter * dirt, 0.0, 0.5);
        c = mix(c, bloom_avg, k);
    }

    var graded = c * post.p[1].rgb;

    // Physical lens vignette (applied in linear space before tone mapping).
    let vig_str = post.p[2].y;
    if vig_str > 1e-4 {
        let aspect = max(post.p[2].w, 0.1);
        let roundness = max(post.p[3].w, 0.1);
        let d = (in.uv - vec2<f32>(0.5)) * vec2<f32>(mix(1.0, aspect, roundness), 1.0);
        let dist = length(d) * 1.4142135;
        let smooth_w = max(post.p[2].z, 0.05);
        let vig = 1.0 - smoothstep(1.0 - smooth_w, 1.0 + smooth_w * 0.5, dist) * vig_str;
        graded = graded * max(vig, 0.0);
    }

    var mapped = srgb_encode(aces(graded));

    // Shadow-weighted photographic film grain in sRGB space.
    let grain_str = post.p[3].x;
    if grain_str > 1e-4 {
        let lum = luma(mapped);
        let weight = pow(clamp(1.0 - lum, 0.0, 1.0), max(post.p[3].y, 0.1));
        let n = film_noise(in.clip.xy, post.p[3].z);
        mapped = clamp(mapped + vec3<f32>(n * grain_str * (0.25 + 0.75 * weight)), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    return vec4<f32>(mapped, luma(mapped));
}
