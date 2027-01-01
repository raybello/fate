//! Reference snippets for the renderer (FATE-30): the graphics presets from
//! `data/graphics.ron`, the lighting presets from `data/lighting.ron`, and a
//! chart of each preset's cascade splits.

use std::fmt::Write as _;
use std::path::Path;

use fate_core::lods::ModelLods;
use fate_core::visual::{GraphicsTable, LightingTable};

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

fn parse<T>(
    root: &Path,
    rel: &str,
    f: impl Fn(&str) -> Result<T, String>,
) -> Result<T, DocsGenError> {
    let text = std::fs::read_to_string(root.join(rel)).map_err(|source| DocsGenError::Io {
        path: root.join(rel),
        source,
    })?;
    f(&text).map_err(|message| DocsGenError::Data {
        path: root.join(rel),
        message,
    })
}

/// The practical split scheme, as in `fate_render::cascades`.
fn splits(near: f32, far: f32, n: u32, lambda: f32) -> Vec<f32> {
    (0..=n)
        .map(|i| {
            let s = i as f32 / n as f32;
            lambda * near * (far / near).powf(s) + (1.0 - lambda) * (near + (far - near) * s)
        })
        .collect()
}

fn yes(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

/// Renders the preset table and the cascade chart.
pub fn render_graphics(t: &GraphicsTable) -> Vec<GeneratedFile> {
    let mut table = String::from(BANNER);
    table.push_str("<!-- Source: data/graphics.ron -->\n\n| Setting | ");
    let names: Vec<String> = t.presets.iter().map(|p| format!("{:?}", p.id)).collect();
    let _ = writeln!(table, "{} |", names.join(" | "));
    let _ = writeln!(table, "| --- |{}", " --- |".repeat(names.len()));
    let row = |table: &mut String,
               name: &str,
               f: &dyn Fn(&fate_core::visual::GraphicsPreset) -> String| {
        let cells: Vec<String> = t.presets.iter().map(f).collect();
        let _ = writeln!(table, "| {name} | {} |", cells.join(" | "));
    };
    row(&mut table, "Shadow map per cascade", &|p| {
        format!("{0}×{0}", p.shadow_size)
    });
    row(&mut table, "Shadow cascades", &|p| p.cascades.to_string());
    row(&mut table, "Shadow distance (m)", &|p| {
        format!("{}", p.shadow_distance)
    });
    row(&mut table, "Terrain texture per material", &|p| {
        format!("{0}×{0}", p.terrain_texture)
    });
    row(&mut table, "Particle pool", &|p| p.particles.to_string());
    row(&mut table, "Decal slots", &|p| p.decals.to_string());
    row(&mut table, "Bloom", &|p| yes(p.bloom).into());
    row(&mut table, "FXAA", &|p| yes(p.fxaa).into());
    row(&mut table, "MSAA", &|p| format!("{}×", p.msaa));
    row(&mut table, "Merged vehicle LOD beyond (m)", &|p| {
        format!("{}", p.part_lod_distance)
    });
    row(&mut table, "Model LOD distances", &|p| {
        format!("×{}", p.lod_distance_scale)
    });
    row(&mut table, "VFX particle density", &|p| {
        format!("{}%", (p.vfx_density * 100.0).round() as u32)
    });
    row(&mut table, "Structures' far version from (m)", &|p| {
        format!("{}", p.structure_far_m)
    });
    row(&mut table, "Structures drawn to (m)", &|p| {
        format!("{}", p.structure_draw_m)
    });
    let _ = writeln!(
        table,
        "\nWebGL2 caps: at most {} cascades and {} particles, CPU-fed particles, no MSAA. \
         Cascade split λ = {}. Bloom threshold {}, knee {}, intensity {}. \
         A structure dithers to its far version across {:.0} % of its switch distance, and out \
         across the same share before its draw distance. With two or more cascades the farthest \
         draws into {:.0} % of the map's side and is redrawn every {} frames (sooner when the \
         view or sun moves), over {} of them; casters under {} m cast into the first cascade \
         only, and each caster draws the coarsest LOD level within {} of its cascade's texels.",
        t.webgl2_max_cascades,
        t.webgl2_max_particles,
        t.cascade_lambda,
        t.bloom_threshold,
        t.bloom_knee,
        t.bloom_intensity,
        t.structure_fade * 100.0,
        t.shadow_far_scale * 100.0,
        t.shadow_far_every,
        t.shadow_far_parts,
        t.shadow_small_m,
        t.shadow_lod_texels
    );

    // Cascade ranges as a Vega-Lite bar chart, one row per preset.
    let mut values = Vec::new();
    for p in &t.presets {
        let s = splits(0.1, p.shadow_distance, p.cascades, t.cascade_lambda);
        for (i, w) in s.windows(2).enumerate() {
            values.push(format!(
                r#"{{"preset":"{:?}","cascade":"{}","from":{:.1},"to":{:.1}}}"#,
                p.id, i, w[0], w[1]
            ));
        }
    }
    let mut chart = String::from(BANNER);
    let _ = write!(
        chart,
        "<!-- Source: data/graphics.ron -->\n\n```vegalite\n{{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n  \"description\": \"Cascade depth ranges per preset\",\n  \"width\": \"container\",\n  \"height\": 120,\n  \"data\": {{\"values\": [{}]}},\n  \"mark\": {{\"type\": \"bar\", \"stroke\": \"white\"}},\n  \"encoding\": {{\n    \"y\": {{\"field\": \"preset\", \"type\": \"nominal\", \"sort\": [\"Low\", \"Medium\", \"High\"], \"title\": null}},\n    \"x\": {{\"field\": \"from\", \"type\": \"quantitative\", \"title\": \"distance from the camera (m)\"}},\n    \"x2\": {{\"field\": \"to\"}},\n    \"color\": {{\"field\": \"cascade\", \"type\": \"nominal\", \"title\": \"cascade\"}},\n    \"tooltip\": [{{\"field\": \"preset\"}}, {{\"field\": \"cascade\"}}, {{\"field\": \"from\"}}, {{\"field\": \"to\"}}]\n  }}\n}}\n```\n",
        values.join(",")
    );
    vec![
        GeneratedFile {
            path: format!("{GENERATED_DIR}/render-presets.md"),
            contents: table,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/render-cascades-chart.md"),
            contents: chart,
        },
        render_dents(t),
    ]
}

/// The panel dent settings (FATE-31) and the profile of one dent at
/// FATE-31's deepest (0.08 m) and at half that.
fn render_dents(t: &GraphicsTable) -> GeneratedFile {
    let mut s = String::from(BANNER);
    s.push_str(
        "<!-- Source: data/graphics.ron -->\n\n| Setting | Value | Meaning |\n|---|---|---|\n",
    );
    let _ = writeln!(
        s,
        "| `dent_radius_m` | {} m | distance from a dent's centre at which the push reaches 0 |",
        t.dent_radius_m
    );
    let _ = writeln!(
        s,
        "| `dent_max_m` | {} m | the deepest push where dents overlap |",
        t.dent_max_m
    );
    let _ = writeln!(
        s,
        "| `dent_occlusion` | {} | how much a push of `dent_max_m` darkens the surface |",
        t.dent_occlusion
    );
    let _ = writeln!(
        s,
        "| `dent_edge_m` | {} m | the longest edge in a part's dent mesh |",
        t.dent_edge_m
    );
    let _ = writeln!(
        s,
        "| `dent_mesh_max_tris` | {} | the most triangles in one part's dent mesh |",
        t.dent_mesh_max_tris
    );
    let mut values = Vec::new();
    for depth in [0.08_f32, 0.04] {
        for k in 0..=24 {
            let d = t.dent_radius_m * 1.2 * k as f32 / 24.0;
            let x = (d / t.dent_radius_m).clamp(0.0, 1.0);
            let push = depth * (1.0 - x * x * (3.0 - 2.0 * x));
            values.push(format!(
                r#"{{"d":{d:.3},"push_cm":{:.2},"dent":"depth {} cm"}}"#,
                -push * 100.0,
                depth * 100.0
            ));
        }
    }
    let _ = write!(
        s,
        "\n```vegalite\n{{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n  \"description\": \"Panel surface across one dent\",\n  \"width\": \"container\",\n  \"height\": 160,\n  \"data\": {{\"values\": [{}]}},\n  \"mark\": {{\"type\": \"line\", \"strokeWidth\": 2}},\n  \"encoding\": {{\n    \"x\": {{\"field\": \"d\", \"type\": \"quantitative\", \"title\": \"distance from the dent's centre (m)\"}},\n    \"y\": {{\"field\": \"push_cm\", \"type\": \"quantitative\", \"title\": \"surface offset (cm)\"}},\n    \"color\": {{\"field\": \"dent\", \"type\": \"nominal\", \"title\": null}}\n  }}\n}}\n```\n",
        values.join(",")
    );
    GeneratedFile {
        path: format!("{GENERATED_DIR}/render-dents.md"),
        contents: s,
    }
}

/// Renders the lighting preset table.
pub fn render_lighting(t: &LightingTable) -> GeneratedFile {
    let rgb = |c: (f32, f32, f32)| format!("({:.2}, {:.2}, {:.2})", c.0, c.1, c.2);
    let mut out = String::from(BANNER);
    out.push_str("<!-- Source: data/lighting.ron -->\n\n| Preset | Sun elevation / azimuth | Sun colour × intensity | Zenith | Horizon (fog) | Ground | Fog /m | Height fog /m, base, falloff | Exposure |\n| --- | --- | --- | --- | --- | --- | --- | --- | --- |\n");
    for p in &t.presets {
        let _ = writeln!(
            out,
            "| `{}` | {}° / {}° | {} × {} | {} | {} | {} | {} | {}, {} m, {} m | {} |",
            p.id,
            p.sun_elevation,
            p.sun_azimuth,
            rgb(p.sun_color),
            p.sun_intensity,
            rgb(p.zenith),
            rgb(p.horizon),
            rgb(p.ground),
            p.fog_density,
            p.height_fog_density,
            p.height_fog_base,
            p.height_fog_falloff,
            p.exposure
        );
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/render-lighting.md"),
        contents: out,
    }
}

/// Renders the model LOD table (FATE-127).
fn render_model_lods(t: &ModelLods) -> GeneratedFile {
    let mut out = format!(
        "{BANNER}<!-- Source: data/model_lods.ron -->\n\n\
         | Class | Level | Triangles aimed for | Strays at most (`error_m`) | Draws from (`distance_m`) |\n\
         | --- | --- | --- | --- | --- |\n"
    );
    for (class, steps) in t.classes() {
        for (i, s) in steps.iter().enumerate() {
            let _ = writeln!(
                out,
                "| {class} | {} | {:.0} % | {:.0} mm | {} m |",
                i + 1,
                s.triangles * 100.0,
                s.error_m * 1000.0,
                s.distance_m
            );
        }
    }
    let _ = writeln!(
        out,
        "| far version | {} | {:.0} % | {:.0} mm | the preset's `structure_far_m` (Medium {} m) |",
        t.prop.len() + 1,
        t.far.triangles * 100.0,
        t.far.error_m * 1000.0,
        t.far.distance_m
    );
    let _ = writeln!(
        out,
        "\nThe far version is for {}.",
        t.far_models
            .iter()
            .map(|m| format!("`{m}`"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = writeln!(
        out,
        "\nA mesh under {} triangles gets no chain, and a level is kept only with at most {:.0} % of the triangles of the one before it.",
        t.min_triangles,
        t.keep_below * 100.0
    );
    GeneratedFile {
        path: format!("{GENERATED_DIR}/model-lods.md"),
        contents: out,
    }
}

/// Every renderer snippet.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let g = parse(root, "data/graphics.ron", GraphicsTable::parse)?;
    let l = parse(root, "data/lighting.ron", LightingTable::parse)?;
    let mut out = render_graphics(&g);
    out.push(render_lighting(&l));
    let m = parse(root, "data/model_lods.ron", ModelLods::parse)?;
    out.push(render_model_lods(&m));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_render_a_column_each() {
        let files = render_graphics(GraphicsTable::builtin());
        assert!(
            files[0]
                .contents
                .contains("| Setting | Low | Medium | High |")
        );
        assert!(
            files[1]
                .contents
                .contains("\"preset\":\"High\",\"cascade\":\"3\"")
        );
        let l = render_lighting(LightingTable::builtin());
        assert!(l.contents.contains("`dusk`"));
        // The dent profile starts at the full depth and reaches 0 by the radius.
        assert!(files[2].contents.contains(r#"{"d":0.000,"push_cm":-8.00"#));
        assert!(files[2].contents.contains("| `dent_radius_m` |"));
    }
}
