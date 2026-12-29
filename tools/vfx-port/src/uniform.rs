//! Derivatives in uniform control flow (FATE-105).
//!
//! WebGPU requires `fwidth`, `dpdx` and `dpdy` to run in control flow every
//! fragment of a quad takes; in a branch on a varying, or after an early
//! `return` that depends on one, their values are undefined on some GPUs
//! (mobile, some AMD and Intel drivers) and Chrome rejects the shader. GLSL
//! on WebGL, which the library targets, does not check. naga accepts it too.
//!
//! So the port does two things:
//!
//! - [`patch`] rewrites the library's GLSL where it takes a derivative in
//!   such flow, hoisting the derivative to the top of `main` with the same
//!   value: the patches in [`PATCHES`], each written for one effect;
//! - [`check`] scans every translated fragment shader and fails the port if a
//!   derivative (or a function that takes one) is still reached from
//!   divergent flow, naming the line, so a new effect needs a patch before it
//!   can ship rather than a silenced check.

/// One rewrite of a library fragment shader before translation.
pub struct Patch {
    /// Library effect id.
    pub effect: &'static str,
    /// Draw index, or `None` for every draw or pass of the effect.
    pub draw: Option<usize>,
    /// Text to find (must be present).
    pub find: &'static str,
    /// What replaces it.
    pub replace: &'static str,
}

/// The patches. Each keeps the derivative's value exactly.
pub const PATCHES: &[Patch] = &[
    // dust-devil's column (draw 1): the ink contour's `fwidth` came after the
    // volume branch's `return` on `vVolume`, a varying. The contour depends
    // only on the UV, time and seed, so its width is taken first, by the same
    // expressions.
    Patch {
        effect: "dust-devil",
        draw: Some(1),
        find: "void main(){\n",
        replace: "void main(){\n        #if TOON == 1\n          // FATE-105: the contour's screen-space width, before any branch (WebGPU\n          // takes derivatives only in uniform control flow). Same expressions as below.\n          float fateS=vUv.x,fateW=vUv.y;\n          float fateWarp=noise2(vec2(fateS+fateW*0.28,fateW+fateS*0.16)*vec2(8.0,3.0)+vec2(-uTime*0.55,vSeed*2.3));\n          float fateN=noise2(vec2(fateS*7.0-uTime*.95,fateW*2.1+vSeed*3.7+fateWarp*.6));\n          float fateContour=min(.65+fateN*.28-abs(fateW*2.0-1.0),min(fateS*5.0,(1.0-fateS)*2.0));\n          float fatePixel=max(fwidth(fateContour),.002);\n          // The lights styleColor shades by in the volume and the column, and their widths.\n          vec2 fateQ=vUv*2.0-1.0;float fateSpin=-uTime*.8+vSeed*.7;fateQ=mat2(cos(fateSpin),-sin(fateSpin),sin(fateSpin),cos(fateSpin))*fateQ;\n          vec3 fateNg=noiseGradient(fateQ*2.4+vec2(vSeed*9.0,-uTime*.45));\n          vec2 fateOptics=smokeOptics(fateQ,fateNg.yz*2.4,fateNg.x,vec3(-.45,.8,.55));\n          float fateFwVolume=fwidth(.20+fateOptics.x*.44+fateNg.x*.10);\n          float fateCrest=exp(-pow((fateW-0.68-(fateN-0.5)*0.32)*18.0,2.0));\n          float fateFwColumn=fwidth(.20+vLight*.37+fateN*.12+fateCrest*.08);\n        #endif\n",
    },
    // styleColor's styleStep takes fwidth of the light; from the branches it
    // takes the width computed above instead (styleColorAa).
    Patch {
        effect: "dust-devil",
        draw: Some(1),
        find: "vec3 styleHeat(vec3 tint,float heat){",
        replace: "float styleStepAa(float edge,float value,float fw){float aa=max(fw,.012);return smoothstep(edge-aa,edge+aa,value);}\n    vec3 styleColorAa(vec3 tint,float light,float fw){\n      vec3 c=mix(tint*.22,tint*.72,styleStepAa(.38,light,fw));\n      return mix(c,mix(tint,vec3(1.0),.38)*1.04,styleStepAa(.70,light,fw));\n    }\n    vec3 styleHeat(vec3 tint,float heat){",
    },
    Patch {
        effect: "dust-devil",
        draw: Some(1),
        find: "vec3 c=styleColor(uColor*.8,.20+optics.x*.44+n.x*.10);",
        replace: "vec3 c=styleColorAa(uColor*.8,.20+optics.x*.44+n.x*.10,fateFwVolume);",
    },
    Patch {
        effect: "dust-devil",
        draw: Some(1),
        find: "c=styleColor(uColor*.82,.20+vLight*.37+n*.12+crest*.08);",
        replace: "c=styleColorAa(uColor*.82,.20+vLight*.37+n*.12+crest*.08,fateFwColumn);",
    },
    // The generic toon colour is overwritten by the variant-1 one right
    // after it: drop the dead call (it would shade from divergent flow).
    Patch {
        effect: "dust-devil",
        draw: Some(1),
        find: "c=styleColor(uColor,.15+vLight*.6+n*.18+crest*.16);",
        replace: "// (variant 1 sets c below)",
    },
    Patch {
        effect: "dust-devil",
        draw: Some(1),
        find: "c=styleColor(uColor,.82);",
        replace: "c=styleColorAa(uColor,.82,0.0);",
    },
    Patch {
        effect: "dust-devil",
        draw: Some(1),
        find: "float pixel=max(fwidth(contour),.002);",
        replace: "float pixel=fatePixel;",
    },
    // impact-frame: fourPoint took fwidth(p) of its argument, which the
    // clean pass reaches after a `return` on subject(vUv). Its argument is
    // vUv·scale − anchor over (max(w, .1), 1) with scale, anchor and w
    // uniform, so fwidth(p) = fwidth(vUv)·scale / (max(w, .1), 1): the UV's
    // width is taken at the top of main and passed in.
    Patch {
        effect: "impact-frame",
        draw: None,
        find: "float fourPoint(vec2 p,float span,float phase,float inkWeight,float compact){\n        vec2 dp=fwidth(p);",
        replace: "float fourPoint(vec2 p,vec2 dp,float span,float phase,float inkWeight,float compact){",
    },
    Patch {
        effect: "impact-frame",
        draw: None,
        find: "void main(){\n",
        replace: "void main(){\n        vec2 fateUvWidth=fwidth(vUv); // FATE-105: before any branch\n",
    },
    Patch {
        effect: "impact-frame",
        draw: None,
        find: "fourPoint(p/vec2(max(stars[0].w,.1),1.0),",
        replace: "fourPoint(p/vec2(max(stars[0].w,.1),1.0),fateUvWidth*scale/vec2(max(stars[0].w,.1),1.0),",
    },
    Patch {
        effect: "impact-frame",
        draw: None,
        find: "fourPoint(p/vec2(max(stars[i].w,.1),1.0),",
        replace: "fourPoint(p/vec2(max(stars[i].w,.1),1.0),fateUvWidth*scale/vec2(max(stars[i].w,.1),1.0),",
    },
    Patch {
        effect: "crimson-slash-hit",
        draw: Some(0),
        find: "vec4 tA = texture2D(uAtlas, vec2(u * 1.6 - outDir * uTime * 1.2 + seed * 0.29, v * 0.95 + seed * 0.17));",
        replace: "vec4 tA = fateAtlas0;",
    },
    Patch {
        effect: "crimson-slash-hit",
        draw: Some(0),
        find: "vec4 tB = texture2D(uAtlas, vec2(u * 2.8 - outDir * uTime * 1.8 + seed * 0.51, v * 1.35));",
        replace: "vec4 tB = fateAtlas1;",
    },
    Patch {
        effect: "crimson-slash-hit",
        draw: Some(0),
        find: "vec4 sA = texture2D(uAtlas, vec2(u * 4.2 - outDir * uTime * 0.95 + seed * 0.29, v * 1.15 + seed * 0.17));",
        replace: "vec4 sA = fateAtlas2;",
    },
    Patch {
        effect: "crimson-slash-hit",
        draw: Some(0),
        find: "vec4 sB = texture2D(uAtlas, vec2(u * 7.6 - outDir * uTime * 1.45 + seed * 0.51, v * 1.85 + 0.31));",
        replace: "vec4 sB = fateAtlas3;",
    },
    // crimson-slash-hit draw 0: its atlas samples (implicit derivatives) sat in
    // branches on `vMeta.z`, a varying. They are taken
    // at the top of `main` with the same coordinates (patches above swap
    // the branches' samples for these).
    Patch {
        effect: "crimson-slash-hit",
        draw: Some(0),
        find: "float ends = smoothstep(0.0, 0.24, u) * (1.0 - smoothstep(0.76, 1.0, u));\n",
        replace: "float ends = smoothstep(0.0, 0.24, u) * (1.0 - smoothstep(0.76, 1.0, u));\n  // FATE-130: every atlas sample, before any branch (WebGPU takes implicit\n  // derivatives only in uniform control flow). Same coordinates as below.\n  vec4 fateAtlas0 = texture2D(uAtlas, vec2(u * 1.6 - outDir * uTime * 1.2 + seed * 0.29, v * 0.95 + seed * 0.17));\n  vec4 fateAtlas1 = texture2D(uAtlas, vec2(u * 2.8 - outDir * uTime * 1.8 + seed * 0.51, v * 1.35));\n  vec4 fateAtlas2 = texture2D(uAtlas, vec2(u * 4.2 - outDir * uTime * 0.95 + seed * 0.29, v * 1.15 + seed * 0.17));\n  vec4 fateAtlas3 = texture2D(uAtlas, vec2(u * 7.6 - outDir * uTime * 1.45 + seed * 0.51, v * 1.85 + 0.31));\n",
    },
    Patch {
        effect: "crimson-slash-hit",
        draw: Some(1),
        find: "vec4 tex = texture2D(uAtlas, vec2(u * 1.8 - uTime * 1.2 + seed * 0.37, 0.32 + v * 0.14));",
        replace: "vec4 tex = fateAtlas0;",
    },
    Patch {
        effect: "crimson-slash-hit",
        draw: Some(1),
        find: "vec4 tA = texture2D(uAtlas, vec2(u * 2.0 - uTime * 2.8 + seed * 0.31, v * 1.05 + seed * 0.23));",
        replace: "vec4 tA = fateAtlas1;",
    },
    Patch {
        effect: "crimson-slash-hit",
        draw: Some(1),
        find: "vec4 tB = texture2D(uAtlas, vec2(u * 3.6 - uTime * 4.0 + seed * 0.59, v * 1.55));",
        replace: "vec4 tB = fateAtlas2;",
    },
    Patch {
        effect: "crimson-slash-hit",
        draw: Some(1),
        find: "vec4 tA = texture2D(uAtlas, vec2(u * 2.0 - uTime * 2.4 + seed * 0.33, v * 1.05 + seed * 0.21));",
        replace: "vec4 tA = fateAtlas3;",
    },
    Patch {
        effect: "crimson-slash-hit",
        draw: Some(1),
        find: "vec4 tB = texture2D(uAtlas, vec2(u * 3.4 - uTime * 3.2 + seed * 0.61, v * 1.50));",
        replace: "vec4 tB = fateAtlas4;",
    },
    // crimson-slash-hit draw 1: its atlas samples (implicit derivatives) sat in
    // branches on `vMeta.z`, a varying. They are taken
    // at the top of `main` with the same coordinates (patches above swap
    // the branches' samples for these).
    Patch {
        effect: "crimson-slash-hit",
        draw: Some(1),
        find: "float sub = vMeta.z;\n",
        replace: "float sub = vMeta.z;\n  // FATE-130: every atlas sample, before any branch (WebGPU takes implicit\n  // derivatives only in uniform control flow). Same coordinates as below.\n  vec4 fateAtlas0 = texture2D(uAtlas, vec2(u * 1.8 - uTime * 1.2 + seed * 0.37, 0.32 + v * 0.14));\n  vec4 fateAtlas1 = texture2D(uAtlas, vec2(u * 2.0 - uTime * 2.8 + seed * 0.31, v * 1.05 + seed * 0.23));\n  vec4 fateAtlas2 = texture2D(uAtlas, vec2(u * 3.6 - uTime * 4.0 + seed * 0.59, v * 1.55));\n  vec4 fateAtlas3 = texture2D(uAtlas, vec2(u * 2.0 - uTime * 2.4 + seed * 0.33, v * 1.05 + seed * 0.21));\n  vec4 fateAtlas4 = texture2D(uAtlas, vec2(u * 3.4 - uTime * 3.2 + seed * 0.61, v * 1.50));\n",
    },
    Patch {
        effect: "crimson-slash-hit",
        draw: Some(2),
        find: "vec4 tA = texture2D(uAtlas, vec2(u * 2.6 - uTime * 3.8 + seed * 0.27, v * 1.2));",
        replace: "vec4 tA = fateAtlas0;",
    },
    Patch {
        effect: "crimson-slash-hit",
        draw: Some(2),
        find: "vec4 tA = texture2D(uAtlas, vec2(u * 2.1 - outDir * uTime * 3.4 + seed * 0.31, v * 1.05 + seed * 0.19));",
        replace: "vec4 tA = fateAtlas1;",
    },
    Patch {
        effect: "crimson-slash-hit",
        draw: Some(2),
        find: "vec4 tB = texture2D(uAtlas, vec2(u * 3.6 - outDir * uTime * 4.8 + seed * 0.43, v * 1.65));",
        replace: "vec4 tB = fateAtlas2;",
    },
    // crimson-slash-hit draw 2: its atlas samples (implicit derivatives) sat in
    // branches on `vMeta.z`, a varying, and after a divergent `return`. They are taken
    // at the top of `main` with the same coordinates (patches above swap
    // the branches' samples for these).
    Patch {
        effect: "crimson-slash-hit",
        draw: Some(2),
        find: "float sub = vMeta.z;\n",
        replace: "float sub = vMeta.z;\n  // FATE-130: every atlas sample, before any branch (WebGPU takes implicit\n  // derivatives only in uniform control flow). Same coordinates as below.\n  float fateOutDir = clamp((u - 0.44) * 5.0, -1.0, 1.0);\n  vec4 fateAtlas0 = texture2D(uAtlas, vec2(u * 2.6 - uTime * 3.8 + seed * 0.27, v * 1.2));\n  vec4 fateAtlas1 = texture2D(uAtlas, vec2(u * 2.1 - fateOutDir * uTime * 3.4 + seed * 0.31, v * 1.05 + seed * 0.19));\n  vec4 fateAtlas2 = texture2D(uAtlas, vec2(u * 3.6 - fateOutDir * uTime * 4.8 + seed * 0.43, v * 1.65));\n",
    },
];

/// Applies the patches for draw `draw` of `effect` to fragment GLSL `fs`.
/// A patch whose `find` is absent from a shader that has the derivative it
/// fixes is an error (the library changed); others are skipped (an effect's
/// passes do not all contain every patched function).
pub fn patch(effect: &str, draw: usize, fs: &str) -> Result<String, String> {
    let mut out = fs.to_string();
    for p in PATCHES
        .iter()
        .filter(|p| p.effect == effect && p.draw.is_none_or(|d| d == draw))
    {
        if out.contains(p.find) {
            out = out.replacen(p.find, p.replace, 1);
        } else if p.draw.is_some() {
            return Err(format!(
                "{effect} draw {draw}: patch text not found (the library changed?): {:?}",
                p.find
            ));
        }
    }
    Ok(out)
}

/// Builtins that take a derivative: the explicit ones, and the texture
/// samples that pick their mip level from implicit derivatives (FATE-130:
/// crimson-slash-hit sampled its atlas inside a branch on a varying, which
/// this list missed). `textureSampleLevel` and `textureSampleGrad` take no
/// derivative and are not listed (their names do not contain these with the
/// bracket).
const DERIVATIVES: [&str; 12] = [
    "textureSample(",
    "textureSampleBias(",
    "textureSampleCompare(",
    "fwidth(",
    "dpdx(",
    "dpdy(",
    "fwidthCoarse(",
    "fwidthFine(",
    "dpdxCoarse(",
    "dpdxFine(",
    "dpdyCoarse(",
    "dpdyFine(",
];

/// The functions of a WGSL module: (name, body lines).
fn functions(wgsl: &str) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    let mut cur: Option<(String, Vec<String>, i32)> = None;
    for line in wgsl.lines() {
        if let Some((name, body, depth)) = cur.as_mut() {
            body.push(line.to_string());
            *depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
            if *depth <= 0 {
                out.push((name.clone(), std::mem::take(body)));
                cur = None;
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("fn ") {
            let name = rest.split('(').next().unwrap_or("").trim().to_string();
            let depth = line.matches('{').count() as i32 - line.matches('}').count() as i32;
            cur = Some((name, vec![line.to_string()], depth));
        }
    }
    out
}

/// Identifiers in `text` (WGSL names: letters, digits, `_`).
fn idents(text: &str) -> Vec<&str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty() && !w.starts_with(|c: char| c.is_ascii_digit()))
        .collect()
}

/// Fails if a derivative, or a call to a function that takes one, is
/// reached from divergent control flow in the fragment entry (`main_1`), as
/// WebGPU's uniformity analysis sees it: inside a branch whose condition
/// depends on a varying, or after a `return` inside one. A value is
/// non-uniform if its expression mentions a varying (the module-scope copies
/// `main` makes of its inputs), a non-uniform value, or a call to a function
/// that reads a varying. Uniforms, literals and loop counters are uniform;
/// loops count as uniform.
pub fn check(wgsl: &str) -> Result<(), String> {
    let fns = functions(wgsl);
    let derivative = |l: &str| DERIVATIVES.iter().any(|d| l.contains(d));
    // Functions that take a derivative, directly or through a call.
    let mut takes: Vec<String> = fns
        .iter()
        .filter(|(_, b)| b.iter().any(|l| derivative(l)))
        .map(|(n, _)| n.clone())
        .collect();
    loop {
        let more: Vec<String> = fns
            .iter()
            .filter(|(n, _)| !takes.contains(n))
            .filter(|(_, b)| {
                b.iter()
                    .any(|l| takes.iter().any(|t| l.contains(&format!("{t}("))))
            })
            .map(|(n, _)| n.clone())
            .collect();
        if more.is_empty() {
            break;
        }
        takes.extend(more);
    }
    // Varyings: `name_1 = name;` in `main` for each of its inputs.
    let mut tainted: Vec<String> = Vec::new();
    if let Some((_, body)) = fns.iter().find(|(n, _)| n == "main") {
        let params: Vec<String> = body[0]
            .split_once('(')
            .map(|(_, rest)| rest)
            .unwrap_or("")
            .split(',')
            .filter_map(|p| p.split(':').next())
            .map(|p| p.split_whitespace().last().unwrap_or("").to_string())
            .collect();
        for l in &body[1..] {
            if let Some((lhs, rhs)) = l.trim().trim_end_matches(';').split_once(" = ")
                && params.iter().any(|p| p == rhs.trim())
            {
                tainted.push(lhs.trim().to_string());
            }
        }
    }
    // Functions that read a varying.
    let mut reads: Vec<String> = fns
        .iter()
        .filter(|(n, _)| n != "main" && n != "main_1")
        .filter(|(_, b)| {
            b.iter()
                .skip(1)
                .any(|l| idents(l).iter().any(|w| tainted.iter().any(|t| t == w)))
        })
        .map(|(n, _)| n.clone())
        .collect();
    loop {
        let more: Vec<String> = fns
            .iter()
            .filter(|(n, _)| n != "main" && n != "main_1" && !reads.contains(n))
            .filter(|(_, b)| {
                b.iter()
                    .skip(1)
                    .any(|l| reads.iter().any(|r| l.contains(&format!("{r}("))))
            })
            .map(|(n, _)| n.clone())
            .collect();
        if more.is_empty() {
            break;
        }
        reads.extend(more);
    }
    let Some((_, body)) = fns.iter().find(|(n, _)| n == "main_1") else {
        return Ok(());
    };
    let non_uniform = |text: &str, tainted: &[String]| {
        idents(text)
            .iter()
            .any(|w| tainted.iter().any(|t| t == w) || reads.iter().any(|r| r == w))
    };
    // Taint, to a fixed point (loops can carry it backwards).
    loop {
        let before = tainted.len();
        for l in body.iter().skip(1) {
            let t = l.trim().trim_end_matches(';');
            let assign = t
                .strip_prefix("let ")
                .or_else(|| t.strip_prefix("var "))
                .unwrap_or(t);
            if let Some((lhs, rhs)) = assign.split_once(" = ") {
                let name = lhs.split(':').next().unwrap_or("").trim().to_string();
                if !name.is_empty()
                    && !name.contains(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    && !tainted.contains(&name)
                    && non_uniform(rhs, &tainted)
                {
                    tainted.push(name);
                }
            }
        }
        if tainted.len() == before {
            break;
        }
    }
    // Walk the blocks: each brace level is divergent or not.
    let mut stack: Vec<bool> = Vec::new();
    let mut last_if = false;
    let mut diverged = false;
    for line in body {
        let t = line.trim();
        let closes = t.matches('}').count();
        for _ in 0..closes.min(stack.len()) {
            stack.pop();
        }
        let here = stack.last().copied().unwrap_or(false);
        let uses = derivative(t) || takes.iter().any(|f| t.contains(&format!("{f}(")));
        if uses && !t.starts_with("fn ") && (here || diverged) {
            return Err(format!(
                "derivative in divergent control flow (WebGPU rejects it; add a patch in uniform.rs): {t}"
            ));
        }
        if t.starts_with("return") && here {
            diverged = true;
        }
        let opens = t.matches('{').count();
        for _ in 0..opens {
            let div = if let Some(cond) = t
                .split_once("if ")
                .map(|(_, c)| c.rsplit_once('{').map_or(c, |(c, _)| c))
            {
                let d = here || non_uniform(cond, &tainted);
                last_if = d;
                d
            } else if t.contains("else") {
                here || last_if
            } else {
                here
            };
            stack.push(div);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: &str =
        "fn main(@location(0) v: f32) -> FragmentOutput {\n    v_1 = v;\n    main_1();\n}\n";
    const BAD: &str = "fn helper(x: f32) -> f32 {\n    return fwidth(x);\n}\n\nfn main_1() {\n    if (v_1 > 0.5f) {\n        return;\n    }\n    let a = helper(v_1);\n}\n";
    const OK: &str = "fn helper(x: f32) -> f32 {\n    return fwidth(x);\n}\n\nfn main_1() {\n    let a = helper(v_1);\n    if (v_1 > 0.5f) {\n        return;\n    }\n}\n";
    const UNIFORM: &str = "fn helper(x: f32) -> f32 {\n    return fwidth(x);\n}\n\nfn main_1() {\n    let f = global.frame;\n    if (f > 0.5f) {\n        let a = helper(v_1);\n    }\n}\n";

    /// Every committed fragment shader passes (FATE-105: 0 WebGPU errors).
    #[test]
    fn the_committed_shaders_take_derivatives_in_uniform_flow() {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/render/src/vfx");
        let mut n = 0;
        let mut bad = Vec::new();
        for top in ["ported", "ported_post"] {
            for d in std::fs::read_dir(root.join(top)).unwrap().flatten() {
                if !d.path().is_dir() {
                    continue;
                }
                for f in std::fs::read_dir(d.path()).unwrap().flatten() {
                    let p = f.path();
                    if p.to_string_lossy().ends_with(".frag.wgsl") {
                        n += 1;
                        if let Err(e) = check(&std::fs::read_to_string(&p).unwrap()) {
                            bad.push(format!("{}: {e}", p.display()));
                        }
                    }
                }
            }
        }
        assert!(n > 60, "found {n} shaders");
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// Shaders WebGPU rejected must fail too: `FATE_UNIFORM_BAD` lists files
    /// (`:`-separated) that must fail (skipped when unset; see the README).
    #[test]
    fn known_bad_shaders_fail() {
        let Ok(list) = std::env::var("FATE_UNIFORM_BAD") else {
            return;
        };
        for f in list.split(':') {
            let e = check(&std::fs::read_to_string(f).unwrap());
            assert!(e.is_err(), "{f} passed");
            eprintln!("{f}: {}", e.unwrap_err());
        }
    }

    #[test]
    fn a_derivative_after_a_divergent_return_fails() {
        let with = |s: &str| format!("{s}\n{MAIN}");
        assert!(check(&with(BAD)).is_err());
        assert!(check(&with(OK)).is_ok());
        let inside = "fn main_1() {\n    let x = v_1;\n    if (x > 0.5f) {\n        let w = fwidth(x);\n    }\n}\n";
        assert!(
            check(&with(inside)).is_err(),
            "a branch on a value from a varying"
        );
        assert!(
            check(&with(UNIFORM)).is_ok(),
            "a branch on a uniform is fine"
        );
    }
}
