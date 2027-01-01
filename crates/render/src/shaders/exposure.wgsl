// Fate temporal auto-exposure: 1x1 GPU pass reading the smallest bloom mip
// (src) and the previous frame's 1x1 adapted exposure (src2), writing the new
// adapted exposure multiplier in `.r` and log-average luminance in `.g`.
// `fullscreen.wgsl` is prepended.
//
// p[0]: key_value, min_exposure, max_exposure, dt
// p[1]: speed_up, speed_down, is_initialized (0 on first frame, 1 after), unused

@fragment
fn fs_main(_in: VsOut) -> @location(0) vec4<f32> {
    var log_sum = 0.0;
    for (var y = 0; y < 4; y = y + 1) {
        for (var x = 0; x < 4; x = x + 1) {
            let uv = vec2<f32>((f32(x) + 0.5) * 0.25, (f32(y) + 0.5) * 0.25);
            let c = textureSampleLevel(src, samp, uv, 0.0).rgb;
            let lum = max(luma(c), 1e-4);
            log_sum = log_sum + log(lum);
        }
    }
    let avg_lum = exp(log_sum / 16.0);
    let key = post.p[0].x;
    let min_exp = post.p[0].y;
    let max_exp = post.p[0].z;
    let dt = max(post.p[0].w, 0.0);
    let desired = clamp(key / max(avg_lum, 1e-4), min_exp, max_exp);

    let initialized = post.p[1].z > 0.5;
    var adapted = desired;
    if initialized && dt > 0.0 {
        let prev = clamp(textureSampleLevel(src2, samp, vec2<f32>(0.5, 0.5), 0.0).r, min_exp, max_exp);
        let speed = select(post.p[1].y, post.p[1].x, desired < prev);
        let k = 1.0 - exp(-dt * speed);
        adapted = mix(prev, desired, k);
    }
    return vec4<f32>(adapted, avg_lum, 0.0, 1.0);
}
