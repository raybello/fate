// Fate sky (FATE-30): a full-screen triangle at the far plane, drawn after
// the opaque meshes where nothing else wrote depth. The gradient and sun
// glow come from `sky_color` in `common.wgsl`, which the fog also uses, so
// distant terrain fades into the sky; this adds the sun disc, the moon
// with its phase, stars at night and the drifting cloud layer (FATE-128).

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    let ndc = uv * 2.0 - vec2<f32>(1.0);
    var out: VsOut;
    out.clip = vec4<f32>(ndc, 1.0, 1.0);
    out.ndc = ndc;
    return out;
}

// Stars (FATE-128): one star at most per cell of a grid over the sphere's
// direction, brighter ones rarer, twinkling a little. 0 by day.
fn stars(dir: vec3<f32>, t: f32) -> vec3<f32> {
    let bright = g.sky[1].z * smoothstep(0.02, -0.16, g.sun_dir.y);
    if bright <= 0.0 || dir.y < -0.05 {
        return vec3<f32>(0.0);
    }
    // Longitude and latitude cells, about 0.35 degrees.
    let lon = atan2(dir.z, dir.x);
    let lat = asin(clamp(dir.y, -1.0, 1.0));
    let cells = vec2<f32>(1024.0, 512.0);
    let uv = vec2<f32>(lon / (2.0 * PI) + 0.5, lat / PI + 0.5) * cells;
    let cell = floor(uv);
    let h = hash21(cell);
    if h > g.sky[2].x {
        return vec3<f32>(0.0);
    }
    let centre = cell + vec2<f32>(hash21(cell + 7.1), hash21(cell + 3.7)) * 0.6 + 0.2;
    // Cells narrow towards the poles; keep stars round.
    let d = (uv - centre) * vec2<f32>(cos(lat), 1.0);
    let core = smoothstep(0.35, 0.0, length(d));
    let mag = pow(h / g.sky[2].x, 3.0);
    let twinkle = 0.75 + 0.25 * sin(t * (2.0 + 5.0 * hash21(cell + 1.3)) + h * 40.0);
    let tint = mix(vec3<f32>(0.75, 0.85, 1.0), vec3<f32>(1.0, 0.9, 0.75), hash21(cell + 9.9));
    // Stars thin out into the horizon haze.
    let haze = smoothstep(-0.02, 0.25, dir.y);
    return tint * (0.25 + 3.0 * mag) * core * twinkle * bright * haze;
}

// The moon's disc lit by the sun: the phase follows the angle between them.
fn moon_disc(dir: vec3<f32>) -> vec3<f32> {
    let m = g.moon_dir.xyz;
    let c = dot(dir, m);
    let radius = 0.0045;
    if c < cos(radius * 1.3) {
        return vec3<f32>(0.0);
    }
    // A point on the disc as a sphere normal facing the viewer.
    let right = normalize(cross(m, vec3<f32>(0.0, 1.0, 0.0001)));
    let up = cross(right, m);
    let off = vec2<f32>(dot(dir, right), dot(dir, up)) / radius;
    let r2 = dot(off, off);
    let edge = smoothstep(1.0, 0.9, sqrt(r2));
    let nrm = normalize(right * off.x + up * off.y - m * sqrt(max(1.0 - r2, 0.0)));
    let lit = smoothstep(-0.05, 0.15, dot(nrm, g.sun_dir.xyz));
    // Maria: a little dark noise on the face.
    let maria = 0.75 + 0.25 * noise2(off * 2.3 + 11.0);
    return g.moon_color.rgb * 2.5 * edge * (0.04 + 0.96 * lit) * maria;
}

// The cloud layer along `dir` (FATE-128): premultiplied colour and
// opacity. Lit from the sun (or the moon at night) by how much thinner the
// cloud is towards the light; the far layer fades into the horizon.
fn clouds(dir: vec3<f32>) -> vec4<f32> {
    if g.sky[0].x < 0.001 || dir.y < 0.015 {
        return vec4<f32>(0.0);
    }
    let h = g.sky[0].y - g.eye.y;
    let t = h / dir.y;
    let p = g.eye.xz + dir.xz * t;
    let d = cloud_density(p, 3);
    if d <= 0.001 {
        return vec4<f32>(0.0);
    }
    let day = smoothstep(-0.12, 0.08, g.sun_dir.y);
    let light_dir = normalize(mix(g.moon_dir.xyz, g.sun_dir.xyz, day));
    let light = mix(g.moon_color.rgb * 1.6, g.sun_color.rgb, day);
    // Towards the light along the layer: thinner there means lit here.
    let step_m = 0.35 / g.sky[0].z;
    let toward = light_dir.xz / max(length(light_dir.xz), 1e-3);
    let ahead = cloud_density(p + toward * step_m, 2);
    let lit = clamp(1.0 - (ahead - d * 0.6) * 1.4, 0.15, 1.0);
    // A silver edge where thin cloud lies in front of the light.
    let silver = pow(max(dot(dir, light_dir), 0.0), 8.0) * (1.0 - d) * 1.5;
    let sky_mid = mix(g.horizon.rgb, g.zenith.rgb, 0.5);
    let shade_col = sky_mid * 0.75 + g.ground.rgb * 0.2;
    let col = shade_col * (1.0 - 0.4 * d) + light * (0.18 * lit + silver * 0.12);
    // Fade with distance into the horizon colour.
    let far = smoothstep(0.0, 1.0, t * g.sky[0].z * 0.08);
    let a = d * g.sky[0].w * (1.0 - far);
    let c = mix(col, g.horizon.rgb, far * 0.6);
    return vec4<f32>(c * a, a);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let far = g.inv_view_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    let dir = normalize(far.xyz / far.w - g.eye.xyz);
    var c = sky_color(dir);
    // Stars only where the sky has gone dark, so dusk shows none.
    let luma = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    c = c + stars(dir, g.eye.w) * smoothstep(0.06, 0.015, luma);
    // A sun disc about 0.6 degrees across, bright enough to bloom.
    let s = dot(dir, g.sun_dir.xyz);
    c = c + g.sun_color.rgb * 12.0 * smoothstep(0.99990, 0.99996, s);
    let m = dot(dir, g.moon_dir.xyz);
    c += moon_disc(dir) + g.moon_color.rgb * 0.18 * pow(max(m, 0.0), 64.0);
    // Clouds over everything in the sky.
    let cl = clouds(dir);
    c = c * (1.0 - cl.a) + cl.rgb;
    return vec4<f32>(c, 65000.0);
}
