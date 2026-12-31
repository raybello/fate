// GPU-driven frustum culling, LOD selection, and indirect draw compaction.
//
// Each invocation processes one instance from `inputs`:
// 1. Checks whether its static instance group is active this frame.
// 2. Transforms the mesh's object-space bounding sphere into world space and
//    tests it against the 6 frustum planes (main camera or shadow cascade).
// 3. Selects the LOD level from camera distance (matching `lod::select` and
//    `lod::far_draws` on the CPU path).
// 4. Atomically claims a slot in the target `(double_sided, texture, mesh, lod)`
//    indirect draw argument and writes the compacted `InstanceRaw`.

struct InstanceRaw {
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
    m3: vec4<f32>,
    albedo: vec4<f32>,
    params: vec4<f32>,
    emissive: vec4<f32>,
};

struct CullInstance {
    raw: InstanceRaw,
    mesh_id: u32,
    batch_base: u32,
    group_id: u32,
    flags: u32,
};

struct MeshMeta {
    // xyz = object-space centre, w = object-space radius
    sphere: vec4<f32>,
    // x = lod_count (1..=5), y = far_lod_index (0 = none), z = base_vertex, w = flags
    info: vec4<u32>,
    // Per LOD (0..5): x = distance_m, y = deviation_m, z = is_far (0 or 1), w = 0
    lod_params: array<vec4<f32>, 5>,
};

struct DrawIndirectArgs {
    index_count: u32,
    instance_count: atomic<u32>,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
};

struct CullUniforms {
    frustum_planes: array<vec4<f32>, 6>,
    prev_view_proj: mat4x4<f32>,
    // xyz = camera eye, w = lod_scale
    eye_lod: vec4<f32>,
    // x = clear_m, y = far_m, z = draw_m, w = far_fade
    lod_far: vec4<f32>,
    // x = hiz_width, y = hiz_height, z = hiz_mip_count, w = hiz_enabled
    hiz_params: vec4<f32>,
    // x = instance_count, y = is_shadow, z = model_lods_enabled, w = far_structures_enabled
    counts: vec4<u32>,
    // Bitset of active static instance groups (up to 2048 groups).
    active_groups: array<vec4<u32>, 16>,
};

@group(0) @binding(0) var<uniform> u: CullUniforms;
@group(0) @binding(1) var<storage, read> meshes: array<MeshMeta>;
@group(0) @binding(2) var<storage, read> inputs: array<CullInstance>;
@group(0) @binding(3) var<storage, read_write> draw_args: array<DrawIndirectArgs>;
@group(0) @binding(4) var<storage, read_write> compacted: array<InstanceRaw>;

fn group_is_active(group_id: u32) -> bool {
    if group_id == 0xffffffffu {
        return true;
    }
    if group_id >= 2048u {
        return false;
    }
    let word = group_id >> 5u;
    let bit = group_id & 31u;
    let vec_idx = word >> 2u;
    let lane = word & 3u;
    let v = u.active_groups[vec_idx];
    var bits = v.x;
    if lane == 1u {
        bits = v.y;
    } else if lane == 2u {
        bits = v.z;
    } else if lane == 3u {
        bits = v.w;
    }
    return ((bits >> bit) & 1u) != 0u;
}

fn frustum_sphere(centre: vec3<f32>, radius: f32) -> bool {
    for (var i = 0u; i < 6u; i = i + 1u) {
        let p = u.frustum_planes[i];
        if dot(p.xyz, centre) + p.w < -radius {
            return false;
        }
    }
    return true;
}

fn select_lod(mesh_info: MeshMeta, dist: f32) -> u32 {
    if u.counts.z == 0u || mesh_info.info.x <= 1u {
        return 0u;
    }
    let lod_count = min(mesh_info.info.x, 5u);
    let scale = u.eye_lod.w;
    let clear_m = u.lod_far.x;
    var i = lod_count - 1u;
    loop {
        if i == 0u {
            break;
        }
        let lp = mesh_info.lod_params[i];
        if lp.z < 0.5 {
            let from_d = max(lp.x * scale, lp.y * clear_m);
            if dist >= from_d {
                return i;
            }
        }
        i = i - 1u;
    }
    return 0u;
}

fn emit_instance(slot: u32, raw: InstanceRaw) {
    let idx = atomicAdd(&draw_args[slot].instance_count, 1u);
    let dst = draw_args[slot].first_instance + idx;
    compacted[dst] = raw;
}

@compute @workgroup_size(64)
fn cs_cull(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    if idx >= u.counts.x {
        return;
    }
    let inst = inputs[idx];
    if !group_is_active(inst.group_id) {
        return;
    }
    if u.counts.y != 0u && (inst.flags & 1u) == 0u {
        return;
    }

    let mesh_info = meshes[inst.mesh_id];
    let model = mat4x4<f32>(inst.raw.m0, inst.raw.m1, inst.raw.m2, inst.raw.m3);
    let world_centre = (model * vec4<f32>(mesh_info.sphere.xyz, 1.0)).xyz;
    let sx = length(inst.raw.m0.xyz);
    let sy = length(inst.raw.m1.xyz);
    let sz = length(inst.raw.m2.xyz);
    let world_radius = mesh_info.sphere.w * max(sx, max(sy, sz));

    if !frustum_sphere(world_centre, world_radius) {
        return;
    }

    let dist = max(distance(world_centre, u.eye_lod.xyz) - world_radius, 0.0);
    let near_lod = select_lod(mesh_info, dist);
    let far_lod = mesh_info.info.y;

    if u.counts.w != 0u && u.counts.z != 0u && far_lod > 0u && far_lod < 5u {
        let dev = mesh_info.lod_params[far_lod].y;
        let far_m = max(u.lod_far.y, dev * u.lod_far.x);
        let draw_m = u.lod_far.z;
        let fade = u.lod_far.w;
        let cut_band = max(fade * draw_m, 1e-3);
        let c = (dist - (draw_m - cut_band)) / cut_band;
        if c >= 1.0 {
            return;
        }
        if far_m >= draw_m {
            var r = inst.raw;
            if c > 0.0 {
                r.emissive.w = -(1.0 + clamp(c, 0.0, 0.999));
            }
            emit_instance(inst.batch_base + near_lod, r);
            return;
        }
        let band = max(fade * far_m, 1e-3);
        let t = (dist - (far_m - band * 0.5)) / band;
        if t <= 0.0 {
            emit_instance(inst.batch_base + near_lod, inst.raw);
            return;
        }
        if t < 1.0 {
            var r_out = inst.raw;
            r_out.emissive.w = -(1.0 + clamp(t, 0.0, 0.999));
            emit_instance(inst.batch_base + near_lod, r_out);
            // Only emit the incoming far version in the main pass (shadow casts once).
            if u.counts.y == 0u {
                var r_in = inst.raw;
                r_in.emissive.w = -(2.0 + clamp(t, 0.0, 0.999));
                emit_instance(inst.batch_base + far_lod, r_in);
            }
            return;
        }
        var r_far = inst.raw;
        if c > 0.0 {
            r_far.emissive.w = -(1.0 + clamp(c, 0.0, 0.999));
        }
        emit_instance(inst.batch_base + far_lod, r_far);
        return;
    }

    emit_instance(inst.batch_base + near_lod, inst.raw);
}
