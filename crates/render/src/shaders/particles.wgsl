// Fate particles (FATE-30): camera-facing billboards, one instance per
// particle. GPU-fed particles carry their start state and move here in
// closed form (gravity and linear drag, see `particles.rs`); CPU-fed ones
// (WebGL2) arrive already moved. `common.wgsl` is prepended.

struct Particle {
    // xyz: position, w: birth time.
    @location(0) pos_t0: vec4<f32>,
    // xyz: velocity, w: lifetime.
    @location(1) vel_life: vec4<f32>,
    @location(2) color0: vec4<f32>,
    @location(3) color1: vec4<f32>,
    // size at birth, size at death, gravity, drag.
    @location(4) size_phys: vec4<f32>,
    // shape (0 soft, 1 spark, 2 streak), rotation, spin, 1 when CPU-fed.
    @location(5) misc: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) shape: u32,
};

const MIN_DRAG: f32 = 0.01;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, p: Particle) -> VsOut {
    var out: VsOut;
    let life = p.vel_life.w;
    var age = g.eye.w - p.pos_t0.w;
    if p.misc.w > 0.5 {
        age = clamp(age, 0.0, life);
    }
    if age < 0.0 || age >= life {
        // Dead or not yet born: outside the clip volume.
        out.clip = vec4<f32>(0.0, 0.0, 2.0, 1.0);
        return out;
    }
    var pos = p.pos_t0.xyz;
    var vel = p.vel_life.xyz;
    if p.misc.w < 0.5 {
        let k = max(p.size_phys.w, MIN_DRAG);
        let grav = vec3<f32>(0.0, -p.size_phys.z, 0.0);
        let term = grav / k;
        let e = exp(-k * age);
        vel = term + (p.vel_life.xyz - term) * e;
        pos = p.pos_t0.xyz + term * age + (p.vel_life.xyz - term) * (1.0 - e) / k;
    }
    let x = age / life;
    let size = mix(p.size_phys.x, p.size_phys.y, x);
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(-1.0, 1.0),
        vec2<f32>(-1.0, 1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
    );
    let c = corners[vi];
    var right = g.cam_right.xyz;
    var up = g.cam_up.xyz;
    var ext = vec2<f32>(size, size);
    if p.misc.x > 0.5 {
        // Spark: stretch along the velocity as seen from the camera.
        let to_eye = normalize(g.eye.xyz - pos);
        let along = vel - to_eye * dot(vel, to_eye);
        let speed = length(along);
        if speed > 1e-3 {
            up = along / speed;
            right = normalize(cross(up, to_eye));
            ext = vec2<f32>(size * 0.35, size * (1.0 + speed * 0.06));
            if p.misc.x > 1.5 {
                // Streak (FATE-160): `size` wide, 0.06 s of motion long.
                ext = vec2<f32>(size * 0.5, size * 0.5 + speed * 0.03);
            }
        }
    } else {
        let a = p.misc.y + p.misc.z * age;
        let cs = cos(a);
        let sn = sin(a);
        let r = right * cs + up * sn;
        up = up * cs - right * sn;
        right = r;
    }
    let world = pos + right * c.x * ext.x + up * c.y * ext.y;
    out.clip = g.view_proj * vec4<f32>(world, 1.0);
    var col = mix(p.color0, p.color1, x);
    // Fog thins distant particles.
    col.a = col.a * (1.0 - fog_amount(world));
    out.color = col;
    out.uv = c;
    out.shape = u32(p.misc.x);
    return out;
}

fn mask(in: VsOut) -> f32 {
    if in.shape >= 1u {
        let d = abs(in.uv);
        return (1.0 - smoothstep(0.2, 1.0, d.x)) * (1.0 - smoothstep(0.3, 1.0, d.y));
    }
    let r = length(in.uv);
    let m = 1.0 - smoothstep(0.0, 1.0, r);
    return m * m;
}

// Additive: premultiplied light, blend One + One.
@fragment
fn fs_additive(in: VsOut) -> @location(0) vec4<f32> {
    let m = mask(in) * in.color.a;
    return vec4<f32>(in.color.rgb * m, 0.0);
}

// Alpha: straight alpha, blend SrcAlpha + OneMinusSrcAlpha. Lit by the sun
// and sky so dust matches the scene.
@fragment
fn fs_alpha(in: VsOut) -> @location(0) vec4<f32> {
    let m = mask(in) * in.color.a;
    let light = g.sun_color.rgb * max(g.sun_dir.y, 0.1) * 0.25 + mix(g.horizon.rgb, g.zenith.rgb, 0.5);
    return vec4<f32>(in.color.rgb * light, m);
}
