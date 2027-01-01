// Fate gather-based bokeh Depth of Field:
// 1) `fs_coc_down`: half-resolution HDR downsample + signed thin-lens CoC_px
//    computed from linear view-space depth stored in `src.a` (metres).
// 2) `fs_bokeh`: half-resolution scatter-as-gather Vogel-disc bokeh separating
//    near-field (bleeds over sharp foreground) and far-field (occluded by sharp
//    foreground).
// 3) `fs_composite`: full-resolution blend between sharp HDR (`src`) and
//    half-res bokeh (`src2`), preserving `src.a` linear depth.
// `fullscreen.wgsl` is prepended.
//
// `fs_coc_down`:
//   p[0]: focal_mm, f_number, focus_m, sensor_width_mm
//   p[1]: render_width_px, near_field_mult, max_coc_px, unused
//   p[2]: src_texel_x, src_texel_y, unused, unused
//
// `fs_bokeh`:
//   p[0]: half_texel_x, half_texel_y, max_coc_px, tap_count (16 or 24)
//
// `fs_composite`:
//   p[0]: max_coc_px, unused, unused, unused

fn compute_signed_coc(depth_m: f32) -> f32 {
    let f = max(post.p[0].x, 1.0);
    let n = max(post.p[0].y, 0.5);
    let s1 = max(post.p[0].z * 1000.0, f + 1.0);
    let s2 = max(depth_m * 1000.0, 1.0);
    let sensor_w = max(post.p[0].w, 1.0);
    let render_w = max(post.p[1].x, 1.0);
    let near_mult = clamp(post.p[1].y, 0.0, 1.0);
    let max_coc = max(post.p[1].z, 0.0);

    let lens = (f * f) / (n * (s1 - f));
    let coc_mm = abs(lens * (s2 - s1) / s2);
    var coc_px = (coc_mm / sensor_w) * render_w;
    if s2 < s1 {
        coc_px = -min(coc_px * near_mult, max_coc);
    } else {
        coc_px = min(coc_px, max_coc);
    }
    return coc_px;
}

@fragment
fn fs_coc_down(in: VsOut) -> @location(0) vec4<f32> {
    let t = post.p[2].xy * 0.5;
    let s0 = textureSampleLevel(src, samp, in.uv + vec2<f32>(-t.x, -t.y), 0.0);
    let s1 = textureSampleLevel(src, samp, in.uv + vec2<f32>( t.x, -t.y), 0.0);
    let s2 = textureSampleLevel(src, samp, in.uv + vec2<f32>(-t.x,  t.y), 0.0);
    let s3 = textureSampleLevel(src, samp, in.uv + vec2<f32>( t.x,  t.y), 0.0);

    let c0 = compute_signed_coc(s0.a);
    let c1 = compute_signed_coc(s1.a);
    let c2 = compute_signed_coc(s2.a);
    let c3 = compute_signed_coc(s3.a);

    // Weight color by 1/(1 + luma) lightly for bokeh stability and pick the
    // strongest signed CoC (preferring foreground bleed when near).
    let col = (s0.rgb + s1.rgb + s2.rgb + s3.rgb) * 0.25;
    var coc = c0;
    if abs(c1) > abs(coc) { coc = c1; }
    if abs(c2) > abs(coc) { coc = c2; }
    if abs(c3) > abs(coc) { coc = c3; }
    return vec4<f32>(col, coc);
}

@fragment
fn fs_bokeh(in: VsOut) -> @location(0) vec4<f32> {
    let center = textureSampleLevel(src, samp, in.uv, 0.0);
    let center_coc = center.a;
    let texel = post.p[0].xy;
    let max_coc = max(post.p[0].z, 1.0);
    let taps = i32(clamp(post.p[0].w, 8.0, 24.0));
    let half_radius_px = max_coc * 0.5;

    var far_acc = vec3<f32>(0.0);
    var far_w = 0.0;
    var near_acc = vec3<f32>(0.0);
    var near_w = 0.0;
    var max_near_coc = max(-center_coc, 0.0);

    // Golden-angle Vogel spiral disc (isotropic circular bokeh with no grid artifacts).
    let golden_angle = 2.3999632;
    let inv_taps = 1.0 / f32(taps);

    for (var i = 0; i < 24; i = i + 1) {
        if i >= taps {
            break;
        }
        let r = sqrt((f32(i) + 0.5) * inv_taps);
        let theta = f32(i) * golden_angle;
        let offset = vec2<f32>(cos(theta), sin(theta)) * (r * half_radius_px) * texel;
        let sample_uv = clamp(in.uv + offset, vec2<f32>(0.0), vec2<f32>(1.0));
        let s = textureSampleLevel(src, samp, sample_uv, 0.0);
        let sample_coc = s.a;
        let dist_px = r * max_coc;

        // Far field: sample contributes only if it is behind focus and its CoC
        // reaches this pixel (prevents sharp foreground leaking into blurred bg).
        if sample_coc > 0.0 && center_coc > -1.0 {
            let eff_coc = min(sample_coc, max(center_coc, 0.0));
            let w = smoothstep(dist_px - 1.0, dist_px + 1.0, eff_coc);
            far_acc = far_acc + s.rgb * w;
            far_w = far_w + w;
        }

        // Near field: foreground pixels scatter over sharper pixels behind them.
        if sample_coc < 0.0 {
            let n_coc = -sample_coc;
            let w = smoothstep(dist_px - 1.0, dist_px + 1.0, n_coc);
            near_acc = near_acc + s.rgb * w;
            near_w = near_w + w;
            max_near_coc = max(max_near_coc, n_coc * w);
        }
    }

    let far_col = select(center.rgb, far_acc / max(far_w, 1e-4), far_w > 1e-3);
    let near_col = select(far_col, near_acc / max(near_w, 1e-4), near_w > 1e-3);
    let near_alpha = clamp(max_near_coc / max(max_coc * 0.35, 1.0), 0.0, 1.0);
    let blended = mix(far_col, near_col, near_alpha);
    let out_coc = select(center_coc, -max_near_coc, max_near_coc > abs(center_coc));
    return vec4<f32>(blended, out_coc);
}

@fragment
fn fs_composite(in: VsOut) -> @location(0) vec4<f32> {
    let sharp = textureSampleLevel(src, samp, in.uv, 0.0);
    let bokeh = textureSampleLevel(src2, samp, in.uv, 0.0);
    let coc = abs(bokeh.a);
    let blend = smoothstep(0.75, 3.0, coc);
    let col = mix(sharp.rgb, bokeh.rgb, blend);
    // Preserve linear depth in alpha for downstream passes.
    return vec4<f32>(col, sharp.a);
}
