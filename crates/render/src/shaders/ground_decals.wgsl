// Ground decals (FATE-161): lane paint, cracks, potholes, oil, skid marks and
// scorch, drawn as instances of one quad after the opaque scene, blended over
// it without writing depth. Each instance places the unit quad (x along the
// decal's length, z across, both −0.5..0.5) on its patch of road or ground;
// the fragment shader draws the kind's pattern in world metres, so every
// decal of a kind shares one scale whatever its size, lights it like the
// surface under it, and fades it out with distance. `common.wgsl` is
// prepended.

struct Instance {
    @location(0) m0: vec4<f32>,
    @location(1) m1: vec4<f32>,
    @location(2) m2: vec4<f32>,
    @location(3) m3: vec4<f32>,
    // kind, seed, strength, distance where it has faded out (m).
    @location(4) params: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    // Position on the decal in metres from its centre (along, across).
    @location(2) local: vec2<f32>,
    // Half length and half width, m.
    @location(3) @interpolate(flat) half_size: vec2<f32>,
    @location(4) @interpolate(flat) params: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, i: Instance) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-0.5, -0.5), vec2<f32>(0.5, -0.5), vec2<f32>(-0.5, 0.5),
        vec2<f32>(-0.5, 0.5), vec2<f32>(0.5, -0.5), vec2<f32>(0.5, 0.5),
    );
    let c = corners[vi];
    let model = mat4x4<f32>(i.m0, i.m1, i.m2, i.m3);
    let world = model * vec4<f32>(c.x, 0.0, c.y, 1.0);
    let len = length(i.m0.xyz);
    let wid = length(i.m2.xyz);
    var out: VsOut;
    out.clip = g.view_proj * world;
    out.world = world.xyz;
    // The quad's up: across × along, whatever its scale.
    out.normal = normalize(cross(i.m2.xyz, i.m0.xyz));
    out.local = vec2<f32>(c.x * len, c.y * wid);
    out.half_size = vec2<f32>(len, wid) * 0.5;
    out.params = i.params;
    return out;
}

// Soft rectangle edge: 1 inside, 0 outside, over `soft` m.
fn box_edge(p: vec2<f32>, half: vec2<f32>, soft: f32) -> f32 {
    let d = half - abs(p);
    return smoothstep(0.0, soft, min(d.x, d.y));
}

// A thin dark line where a noise field crosses its middle: crack networks.
fn ridge(p: vec2<f32>, width: f32) -> f32 {
    let n = fbm2(p);
    return 1.0 - smoothstep(0.0, width, abs(n - 0.5));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let kind = in.params.x;
    let seed = in.params.y * 0.173;
    let p = in.local;
    let half = in.half_size;
    // Radius from the centre, 0 at the centre and 1 at the edge of the
    // decal's ellipse.
    let r = length(p / max(half, vec2<f32>(1e-3)));
    let wp = in.world.xz;
    var albedo = vec3<f32>(0.0);
    var rough = 0.9;
    var m = 0.0;
    if kind < 1.5 {
        // Lane paint: worn in patches, with crisp long edges.
        var paint = vec3<f32>(0.62, 0.62, 0.58);
        if kind > 0.5 {
            paint = vec3<f32>(0.62, 0.45, 0.08);
        }
        let wear = smoothstep(0.32, 0.6, fbm2(wp * 2.3 + seed) + 0.25 * noise2(wp * 11.0 + seed));
        m = box_edge(p, half, 0.03) * wear;
        albedo = paint;
        rough = 0.65;
    } else if kind < 2.5 {
        // Cracks: a network of thin lines, thinning to the decal's edge.
        let s = wp * 0.9 + seed;
        let a = ridge(s, 0.035);
        let b = ridge(s * 2.1 + 9.0, 0.03) * 0.7;
        m = max(a, b) * (1.0 - smoothstep(0.55, 1.0, r));
        albedo = vec3<f32>(0.018, 0.017, 0.016);
        rough = 0.95;
    } else if kind < 3.5 {
        // Pothole: a ragged hole, darker towards its bottom, with a ring of
        // broken asphalt round it. It holds water when the ground is wet.
        let edge = r + (noise2(p * 3.0 + seed) - 0.5) * 0.35;
        let hole = 1.0 - smoothstep(0.68, 0.78, edge);
        let rim = smoothstep(0.62, 0.78, edge) * (1.0 - smoothstep(0.85, 1.0, edge));
        let depth = 1.0 - smoothstep(0.0, 0.75, edge);
        albedo = mix(vec3<f32>(0.05, 0.048, 0.045), vec3<f32>(0.012, 0.011, 0.010), depth);
        albedo = mix(albedo, vec3<f32>(0.16, 0.15, 0.14), rim * (1.0 - hole));
        m = max(hole, rim * 0.7 * step(0.45, noise2(p * 8.0 + seed)));
        rough = 0.9;
    } else if kind < 4.5 {
        // Oil: an irregular dark stain with a glossy middle.
        let edge = r + (fbm2(p * 1.6 + seed) - 0.5) * 0.6;
        m = (1.0 - smoothstep(0.45, 0.9, edge)) * (0.7 + 0.3 * noise2(p * 5.0 + seed));
        albedo = vec3<f32>(0.012, 0.011, 0.012);
        // Nearly matte: any sheen caught the sky at grazing angles and
        // read as a pale blob, not a stain.
        rough = mix(0.72, 0.88, smoothstep(0.2, 0.8, edge));
    } else if kind < 5.5 {
        // Skid marks: two tyre tracks along the decal, rubber streaked
        // along their length, fading at the piece's ends.
        let track = abs(abs(p.y) - half.y * 0.62) / max(half.y * 0.22, 1e-3);
        let band = 1.0 - smoothstep(0.6, 1.0, track);
        let streak = 0.6 + 0.4 * noise2(vec2<f32>(p.x * 0.6, p.y * 14.0) + seed);
        let ends = 1.0 - smoothstep(0.75, 1.0, abs(p.x) / max(half.x, 1e-3));
        m = band * streak * ends;
        albedo = vec3<f32>(0.014, 0.013, 0.013);
        rough = 0.7;
    } else {
        // Scorch: soot, densest at the middle, a ragged edge.
        // A charred core, streaks of soot thrown out from it, and a
        // ragged rim.
        let edge = r + (fbm2(p * 0.9 + seed) - 0.5) * 0.5;
        let ang = atan2(p.y, p.x);
        let rays = 0.55 + 0.45 * noise2(vec2<f32>(ang * 3.0, seed));
        let soot = 1.0 - smoothstep(0.2 * rays + 0.15, 0.6 + 0.35 * rays, edge);
        let core = 1.0 - smoothstep(0.1, 0.4, edge);
        m = clamp(soot * (0.8 + 0.2 * noise2(p * 4.0 + seed)) + core, 0.0, 1.0);
        albedo = mix(vec3<f32>(0.03, 0.022, 0.016), vec3<f32>(0.004, 0.0035, 0.003), max(core, soot * 0.6));
        rough = 0.97;
    }
    let dist = length(in.world - g.eye.xyz);
    let fade = 1.0 - smoothstep(in.params.w * 0.75, in.params.w, dist);
    let a = clamp(m * in.params.z * fade, 0.0, 1.0);
    if a <= 0.002 {
        discard;
    }
    let s = Surface(albedo, rough, 0.0);
    // Under the same cloud shadow as the ground (FATE-128 sky).
    let color = shade(s, in.normal, in.world, vec3<f32>(0.0), cloud_shadow(in.world));
    return vec4<f32>(color, a);
}
