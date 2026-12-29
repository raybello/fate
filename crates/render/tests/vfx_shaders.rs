//! Every VFX shader the renderer compiles, checked for both web backends
//! without a GPU (FATE-130 follow-up).
//!
//! `shader_tests` in `lib.rs` already validates each shader with naga and
//! translates it to GLSL ES 3.00 for WebGL2. Two gaps let crimson-slash-hit
//! ship broken on the web:
//!
//! - **WebGPU's uniformity rule.** Chrome rejects a derivative, including a
//!   `textureSample`'s implicit one, in control flow that depends on a
//!   varying; naga does not check this. `tools/vfx-port`'s `uniform::check`
//!   does, but that crate is outside the workspace, so CI never ran it. It
//!   is compiled in here.
//! - **WebGL2's downlevel limits.** `wgpu::Limits::downlevel_webgl2_defaults`
//!   allows no storage buffers or storage textures, 16 sampled textures and
//!   16 samplers and 11 uniform buffers per stage, and 4 bind groups.

#[allow(dead_code)]
#[path = "../../../tools/vfx-port/src/uniform.rs"]
mod uniform;

use naga::{AddressSpace, ImageClass, TypeInner};

/// Every ported effect's draws, the impact-frame passes and their vertex
/// stage: (label, WGSL, is a fragment shader).
fn vfx_shaders() -> Vec<(String, &'static str, bool)> {
    let mut out = vec![];
    for src in fate_render::vfx::ported::PORTED {
        for (k, (vs, fs)) in src.shaders.iter().enumerate() {
            out.push((format!("{}/{k}.vert", src.id), *vs, false));
            out.push((format!("{}/{k}.frag", src.id), *fs, true));
        }
    }
    for (k, fs) in fate_render::vfx::impact::SHADERS.iter().enumerate() {
        out.push((format!("impact-frame/{k}.frag"), *fs, true));
    }
    out.push((
        "impact-frame/vertex".into(),
        fate_render::vfx::impact::VERTEX,
        false,
    ));
    out
}

#[test]
fn every_vfx_fragment_shader_takes_derivatives_in_uniform_flow() {
    let all = vfx_shaders();
    let mut bad = vec![];
    let mut n = 0;
    for (label, src, frag) in &all {
        if *frag {
            n += 1;
            if let Err(e) = uniform::check(src) {
                bad.push(format!("{label}: {e}"));
            }
        }
    }
    assert!(n > 60, "found {n} fragment shaders");
    assert!(bad.is_empty(), "WebGPU would reject: {bad:#?}");
}

#[test]
fn every_vfx_shader_fits_the_webgl2_downlevel_limits() {
    let limits = wgpu_downlevel_webgl2();
    for (label, src, _) in vfx_shaders() {
        let module = naga::front::wgsl::parse_str(src)
            .unwrap_or_else(|e| panic!("{label}: {}", e.emit_to_string(src)));
        let (mut textures, mut samplers, mut uniforms) = (0, 0, 0);
        let mut groups = std::collections::BTreeSet::new();
        for (_, g) in module.global_variables.iter() {
            if let Some(b) = &g.binding {
                groups.insert(b.group);
            }
            match (g.space, &module.types[g.ty].inner) {
                (AddressSpace::Storage { .. }, _) => {
                    panic!("{label}: a storage buffer (WebGL2 has none)")
                }
                (_, TypeInner::Image { class, .. }) => {
                    assert!(
                        !matches!(class, ImageClass::Storage { .. }),
                        "{label}: a storage texture (WebGL2 has none)"
                    );
                    textures += 1;
                }
                (_, TypeInner::Sampler { .. }) => samplers += 1,
                (AddressSpace::Uniform, _) => uniforms += 1,
                _ => {}
            }
        }
        assert!(
            textures <= limits.textures
                && samplers <= limits.samplers
                && uniforms <= limits.uniforms
                && groups.len() <= limits.groups
                && groups.iter().all(|g| *g < limits.groups as u32),
            "{label}: {textures} textures, {samplers} samplers, {uniforms} uniform \
             buffers, groups {groups:?} (WebGL2 allows {limits:?})"
        );
    }
}

/// The limits that bind a shader, from `wgpu::Limits::downlevel_webgl2_defaults()`.
#[derive(Debug)]
struct Downlevel {
    textures: usize,
    samplers: usize,
    uniforms: usize,
    groups: usize,
}

fn wgpu_downlevel_webgl2() -> Downlevel {
    let l = wgpu::Limits::downlevel_webgl2_defaults();
    Downlevel {
        textures: l.max_sampled_textures_per_shader_stage as usize,
        samplers: l.max_samplers_per_shader_stage as usize,
        uniforms: l.max_uniform_buffers_per_shader_stage as usize,
        groups: l.max_bind_groups as usize,
    }
}

/// The check catches the shaders WebGPU rejected: crimson-slash-hit's
/// first draw as ported before the fix, its atlas sampled in a branch on
/// `vMeta.z`.
#[test]
fn a_texture_sample_in_a_branch_on_a_varying_fails() {
    let bad = r#"@group(1) @binding(0) var uAtlas_tex: texture_2d<f32>;
@group(1) @binding(1) var uAtlas_smp: sampler;
var<private> vMeta_1: vec4<f32>;
var<private> fxFragColor: vec4<f32>;

fn main_1() {
    let _e69 = vMeta_1;
    if (_e69.z > 0.5f) {
        let _e97 = textureSample(uAtlas_tex, uAtlas_smp, vec2<f32>(0.5f, 0.5f));
        fxFragColor = _e97;
    }
}

@fragment
fn main(@location(1) vMeta: vec4<f32>) -> @location(0) vec4<f32> {
    vMeta_1 = vMeta;
    main_1();
    let _e1 = fxFragColor;
    return _e1;
}
"#;
    assert!(
        uniform::check(bad).is_err(),
        "a sample in a divergent branch"
    );
    let good = bad.replace(
        "    let _e69 = vMeta_1;\n",
        "    let _e97 = textureSample(uAtlas_tex, uAtlas_smp, vec2<f32>(0.5f, 0.5f));\n    let _e69 = vMeta_1;\n",
    )
    .replace(
        "        let _e97 = textureSample(uAtlas_tex, uAtlas_smp, vec2<f32>(0.5f, 0.5f));\n",
        "",
    );
    assert_eq!(uniform::check(&good), Ok(()), "hoisted before the branch");
    // `textureSampleLevel` takes no derivative.
    let level = bad.replace(
        "textureSample(uAtlas_tex, uAtlas_smp, vec2<f32>(0.5f, 0.5f))",
        "textureSampleLevel(uAtlas_tex, uAtlas_smp, vec2<f32>(0.5f, 0.5f), 0f)",
    );
    assert_eq!(uniform::check(&level), Ok(()));
}
