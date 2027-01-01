//! The VFX catalogue (FATE-105): `docs/reference/vfx.md`, generated from
//! `data/vfx/<id>.ron` and the captures that `fate-tools vfx-capture`
//! writes to `docs/assets/vfx/`.
//!
//! Each capture carries a source hash: the preset file plus the effect's
//! ported shaders and geometry. A missing GIF, or one whose hash no longer
//! matches, fails docs-gen (and so the CI docs check): run
//! `fate-tools vfx-capture <id>` and commit the new media.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fate_core::visual::VfxPreset;

use crate::docs_gen::{BANNER, DocsGenError, GeneratedFile};

/// Where captures live, relative to the repo root.
pub const ASSETS: &str = "docs/assets/vfx";

/// FNV-1a, 64-bit: stable across platforms and Rust versions.
fn fnv(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h ^= u64::from(*b);
        *h = h.wrapping_mul(0x0100_0000_01b3);
    }
}

/// The files a capture depends on: the preset, then every file of the
/// effect's ported sources (sorted), then its geometry.
pub fn sources(root: &Path, p: &VfxPreset) -> Vec<PathBuf> {
    let mut out = vec![root.join(format!("data/vfx/{}.ron", p.id))];
    let vfx = root.join("crates/render/src/vfx");
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&vfx)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|d| {
                    d.is_dir()
                        && d.file_name()
                            .is_some_and(|n| n.to_string_lossy().starts_with("ported"))
                })
                .map(|d| d.join(&p.source.id))
                .filter(|d| d.is_dir())
                .collect()
        })
        .unwrap_or_default();
    // impact-frame reuses fire-explosion as its subject in captures.
    if p.id == "impact-frame" {
        dirs.push(vfx.join("ported/fire-explosion"));
    }
    dirs.sort();
    for d in dirs {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&d)
            .map(|rd| rd.filter_map(Result::ok).map(|e| e.path()).collect())
            .unwrap_or_default();
        files.sort();
        out.extend(files);
    }
    let geo = root.join(format!("assets/vfx/{}.vfxgeo", p.source.id));
    if geo.exists() {
        out.push(geo);
    }
    out
}

/// The source hash of a preset's capture, as 16 hex digits.
pub fn source_hash(root: &Path, p: &VfxPreset) -> Result<String, DocsGenError> {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for f in sources(root, p) {
        let bytes = std::fs::read(&f).map_err(|source| DocsGenError::Io {
            path: f.clone(),
            source,
        })?;
        // Normalise line endings so Windows checkouts hash the same.
        let text: Vec<u8> = bytes.iter().copied().filter(|b| *b != b'\r').collect();
        let rel = f
            .strip_prefix(root)
            .unwrap_or(&f)
            .to_string_lossy()
            .replace('\\', "/");
        fnv(&mut h, rel.as_bytes());
        fnv(&mut h, &text);
    }
    Ok(format!("{h:016x}"))
}

/// What a capture recorded.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Capture {
    /// GPU ms per instance at 1080p, median.
    pub gpu_ms: f64,
    /// 95th percentile.
    pub gpu_ms_p95: f64,
    /// Whether timestamp queries measured it.
    pub gpu_timing: bool,
    /// Source hash at capture time.
    pub source_hash: String,
    /// Cycle length, s.
    pub cycle_s: f64,
}

/// Reads `docs/assets/vfx/<id>.json`.
pub fn read_capture(root: &Path, id: &str) -> Option<Capture> {
    let v: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join(format!("{ASSETS}/{id}.json"))).ok()?,
    )
    .ok()?;
    Some(Capture {
        gpu_ms: v["gpu_ms_median"].as_f64()?,
        gpu_ms_p95: v["gpu_ms_p95"].as_f64().unwrap_or(0.0),
        gpu_timing: v["gpu_method"].as_str().is_some(),
        source_hash: v["source_hash"].as_str().unwrap_or("").to_string(),
        cycle_s: v["cycle_s"].as_f64().unwrap_or(0.0),
    })
}

/// Every preset in `data/vfx/`, sorted by id.
pub fn presets(root: &Path) -> Result<Vec<VfxPreset>, DocsGenError> {
    let dir = root.join("data/vfx");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map_err(|source| DocsGenError::Io {
            path: dir.clone(),
            source,
        })?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "ron"))
        .collect();
    files.sort();
    files
        .iter()
        .map(|f| {
            let text = std::fs::read_to_string(f).map_err(|source| DocsGenError::Io {
                path: f.clone(),
                source,
            })?;
            VfxPreset::parse(&text).map_err(|message| DocsGenError::Data {
                path: f.clone(),
                message,
            })
        })
        .collect()
}

/// Problems with the captures: missing media or a stale hash.
pub fn capture_problems(root: &Path, presets: &[VfxPreset]) -> Result<Vec<String>, DocsGenError> {
    let mut out = Vec::new();
    for p in presets {
        for ext in ["gif", "png", "json"] {
            if !root.join(format!("{ASSETS}/{}.{ext}", p.id)).exists() {
                out.push(format!("{ASSETS}/{}.{ext} is missing", p.id));
            }
        }
        if let Some(c) = read_capture(root, &p.id) {
            let now = source_hash(root, p)?;
            if c.source_hash != now {
                out.push(format!(
                    "{ASSETS}/{}.gif is stale (captured from {}, sources are now {now})",
                    p.id, c.source_hash
                ));
            }
        }
    }
    Ok(out)
}

fn row(out: &mut String, k: &str, v: impl std::fmt::Display) {
    let _ = writeln!(out, "| {k} | {v} |");
}

/// Renders the catalogue page.
pub fn render(root: &Path, presets: &[VfxPreset]) -> GeneratedFile {
    let mut out = String::from(BANNER);
    out.push_str(
        "<!-- Source: data/vfx/*.ron and docs/assets/vfx/ -->\n\n# VFX catalogue\n\n\
         Every effect ported from the [00GameDevs VFX Library](https://github.com/00vchannel/00GameDevs-VFX-Library) \
         (MIT, credited in `assets/CREDITS.md`), as Fate draws it, recoloured to the alien-tech palette. \
         Each GIF loops the effect's whole lifecycle (start, loop, stop, end) and is regenerated by \
         `fate-tools vfx-capture <id>`; docs-gen fails when a capture is missing or older than its \
         preset and shaders. How the port works: [VFX architecture](../architecture/vfx.md).\n\n",
    );
    // GPU chart.
    let mut values = Vec::new();
    for p in presets {
        if let Some(c) = read_capture(root, &p.id) {
            values.push(format!(
                r#"{{"effect":"{}","ms":{:.3},"budget":{}}}"#,
                p.id, c.gpu_ms, p.gpu_budget_ms
            ));
        }
    }
    let _ = write!(
        out,
        "## GPU cost\n\nMedian GPU time per instance at 1920 × 1080 on the capture machine, framed as in the GIFs \
         (the effect fills about a third of the screen): at 8 points across the cycle, the same frame is \
         rendered 40 times and the GPU drained, with and without the effect; the cost is the difference in time per \
         frame (best of 3 runs), median across the points. Measured on a shared M1 Pro (Metal) under load from other \
         builds; treat differences under about 0.2 ms as noise until a GPU CI runner exists. The rule marks the 0.5 ms budget.\n\n```vegalite\n{{\n  \
         \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n  \"width\": \"container\",\n  \
         \"height\": 260,\n  \"data\": {{\"values\": [{}]}},\n  \"layer\": [\n    {{\"mark\": \"bar\", \"encoding\": {{\
         \"y\": {{\"field\": \"effect\", \"type\": \"nominal\", \"sort\": \"-x\", \"title\": null}}, \
         \"x\": {{\"field\": \"ms\", \"type\": \"quantitative\", \"title\": \"GPU ms per instance\"}}, \
         \"color\": {{\"condition\": {{\"test\": \"datum.ms > datum.budget\", \"value\": \"#e8743b\"}}, \"value\": \"#4c78a8\"}}}}}},\n    \
         {{\"mark\": {{\"type\": \"rule\", \"strokeDash\": [4, 4]}}, \"encoding\": {{\"x\": {{\"datum\": 0.5}}}}}}\n  ]\n}}\n```\n\n",
        values.join(",")
    );
    out.push_str("| Effect | Library effect | Fate features | GPU ms (budget) |\n| --- | --- | --- | --- |\n");
    for p in presets {
        let gpu = read_capture(root, &p.id).map_or("not captured".into(), |c| {
            format!("{:.2} ({})", c.gpu_ms, p.gpu_budget_ms)
        });
        let _ = writeln!(
            out,
            "| [`{0}`](#{0}) | [{1}]({2}) | {3} | {gpu} |",
            p.id,
            p.source.name,
            p.source.preview,
            p.features.join("; ")
        );
    }
    out.push('\n');
    for p in presets {
        let c = read_capture(root, &p.id).unwrap_or_default();
        let _ = write!(
            out,
            "## {id}\n\n![{id} lifecycle](../assets/vfx/{id}.gif)\n\n\
             | Library preview | Fate (still) |\n| --- | --- |\n\
             | ![{name} in the library](../assets/vfx/{id}-library.png) | ![{id} still](../assets/vfx/{id}.png) |\n\n\
             Library: [{name}]({url}) (`{lib}`), colour `{lc}`. Fate colour `{color}`.\n\n\
             | Parameter | Value |\n| --- | --- |\n",
            id = p.id,
            name = p.source.name,
            url = p.source.preview,
            lib = p.source.id,
            lc = p.source.color,
            color = p.color,
        );
        row(&mut out, "Colour (sRGB)", format!("`{}`", p.color));
        row(&mut out, "Size", p.size);
        row(&mut out, "Speed", p.speed);
        row(&mut out, "Detail", p.detail);
        row(&mut out, "Density", p.density);
        if let Some(q) = p.quantity {
            row(&mut out, "Quantity", q);
        }
        row(&mut out, "Start (s)", p.start);
        row(&mut out, "End (s)", p.end);
        row(
            &mut out,
            "Duration (s)",
            p.duration
                .map_or("loops until stopped".into(), |d| d.to_string()),
        );
        row(&mut out, "Scale (m per library unit)", p.scale);
        row(
            &mut out,
            "Anchor (library units)",
            format!("({}, {}, {})", p.anchor.0, p.anchor.1, p.anchor.2),
        );
        if p.source.kind > 0 {
            row(
                &mut out,
                "Library runtime",
                format!(
                    "`legacy.js` kind {} variant {}, {} particles",
                    p.source.kind, p.source.variant, p.source.max_particles
                ),
            );
        }
        row(
            &mut out,
            "GPU per instance, 1080p",
            format!(
                "{:.2} ms median, {:.2} ms p95 (budget {} ms)",
                c.gpu_ms, c.gpu_ms_p95, p.gpu_budget_ms
            ),
        );
        let _ = writeln!(out, "\nUsed by:\n");
        for f in &p.features {
            let _ = writeln!(out, "- {f}");
        }
        out.push('\n');
    }
    // Fate's own effects (FATE-158): the objective cues' ring and path,
    // drawn as emissive geometry rather than ported particles.
    out.push_str(
        "## Objective cues\n\nFate's own effects, not ports: the ground ring round a place to park or go, and the \
         path outline along a route to dig (FATE-158). Both are thin emissive boxes laid segment by segment on the \
         terrain, instanced per glow level, in the theme's objective colour, turning to its confirm colour when \
         the player is inside or a stretch is dug. Parameters come from `data/objective_cues.ron`; the design is in \
         [Objective cues](../design/objective-cues.md), which has every cue.\n\n\
         | Ground ring (Mission 1, the loading bay) | Path outline (Mission 2, the channel) |\n| --- | --- |\n\
         | ![objective ring](../assets/img/fate-158/m1-park.gif) | ![objective path](../assets/img/fate-158/m2-dig-path.gif) |\n\n\
         --8<-- \"reference/generated/objective-cues-look.md\"\n\n",
    );
    // Every game effect in one place (FATE-51): which of the effects above
    // each game event starts, from `data/vfx_events.ron`.
    out.push_str(
        "## Game events\n\nWhat the client shows for each `VfxEvent` the game sends: the effects above that \
         it starts, and their size. An event with no effect of its own (a combination, such as the EMP \
         burst's shockwave and energy burst) is documented here, with its effects' GIFs above.\n\n\
         --8<-- \"reference/generated/vfx-events.md\"\n",
    );
    out.push_str(&ambient_section(root));
    out.push_str(r#"
## World day/night lighting

The [world lighting clock](../architecture/world-rendering.md#day-and-night)
drives a sun and moon disc, sky and distance fog, exposure and colour grading.
At night the focused vehicle projects a forward beam over terrain and props.
The beam is part of the forward shader and uses no texture. It is a low beam:
its strength holds to mid range and falls as $(1 - (d/R)^2)^2$ to zero at the
range $R$, so the road stays lit at grazing angles 25 to 30 m ahead.

| Parameter | Default |
| --- | --- |
| Day length at 1× | 1,200 s |
| Moon lag | 12 h |
| Night headlight range | 70 m |
| Headlight downward pitch | 3° |
| Headlight cone cosines, inner and outer | 0.985 and 0.92 |
| Tunnel sodium emission, day and night | 0.20× and 2.30× |

The controls are the `CONFIG` constant in `crates/render/src/day_night.rs` and
the sky and fog profiles live in `data/lighting.ron`.

![Sun and moon cycle with the pickup headlight in the world sandbox](../assets/img/fate-128-light/world-day.gif)

The midnight drive below uses the low beam in the world sandbox. The stills
compare the earlier beam (8° pitch, 45 m) with it at the same Mission 1 tick.

![Midnight drive with the low beam in the world sandbox](../assets/img/fate-128-light/night-beam.gif)

| Earlier beam | Low beam |
| --- | --- |
| ![Mission 1 at midnight, earlier beam](../assets/img/fate-128-light/beam-before.jpg) | ![Mission 1 at midnight, low beam](../assets/img/fate-128-light/beam-after.jpg) |
"#);
    out.push_str(r#"
## Local sky bounce and occlusion

A local irradiance grid adds bounced sky colour and ambient occlusion near
static geometry. The [world rendering guide](../architecture/world-rendering.md#probe-lighting)
lists the tier sizes, trace distances and update budgets from
`CONFIG` in `crates/render/src/irradiance.rs`. This tunnel comparison alternates Off and High every
two seconds. The truck and its headlight stay at the same tick.

![Tunnel at midnight, alternating probe lighting Off and High](../assets/img/fate-128-irradiance/tunnel-compare.gif)
"#);
    out.push_str(r#"
## Local sky bounce and occlusion

A local irradiance grid adds bounced sky colour and ambient occlusion near
static geometry. The [world rendering guide](../architecture/world-rendering.md#probe-lighting)
lists the tier sizes, trace distances and update budgets from
`CONFIG` in `crates/render/src/irradiance.rs`. This tunnel comparison alternates Off and High every
two seconds. The truck and its headlight stay at the same tick.

![Tunnel at midnight, alternating probe lighting Off and High](../assets/img/fate-128-irradiance/tunnel-compare.gif)
"#);
    GeneratedFile {
        path: "docs/reference/vfx.md".into(),
        contents: out,
    }
}

/// The ambient effects (FATE-128) and their capture files.
pub const AMBIENT: [(&str, &str); 5] = [
    ("ambient-dust", "Wind-blown dust"),
    ("ambient-leaves", "Leaves"),
    ("ambient-birds", "Birds over high ground"),
    ("ambient-fireflies", "Fireflies"),
    ("ambient-spores", "Glowing spores"),
];

/// The ambient effects' captures that are missing.
pub fn ambient_problems(root: &Path) -> Vec<String> {
    AMBIENT
        .iter()
        .flat_map(|(id, _)| [format!("{id}.gif"), format!("{id}.png")])
        .filter(|f| !root.join(ASSETS).join(f).exists())
        .map(|f| format!("{ASSETS}/{f}: missing (run `fate-client-native --world-capture {ASSETS}`)"))
        .collect()
}

fn rgb(v: &[f32]) -> String {
    let c: Vec<String> = v.iter().map(|x| format!("{x}")).collect();
    format!("({})", c.join(", "))
}

/// One ambient effect's catalogue table: id, name and rows.
type AmbientTable = (&'static str, &'static str, Vec<(&'static str, String)>);

/// The "Ambient life" section from `data/ambient.ron`.
fn ambient_section(root: &Path) -> String {
    let text = std::fs::read_to_string(root.join("data/ambient.ron")).unwrap_or_default();
    let Ok(p) = fate_world::ambient::AmbientParams::parse(&text) else {
        return "\n## Ambient life (FATE-128)\n\n`data/ambient.ron` does not parse.\n".into();
    };
    let mut out = String::from(
        "\n## Ambient life (FATE-128)\n\n\
         Client-only life in the open world (`world.sandbox`, `test.roads.drive`): never in the simulation, so no replay \
         or golden changes. Dust, leaves and the night glow are bursts into the renderer's particle pools (instanced \
         billboards, moved by the vertex shader where the backend allows); the birds are one small procedural mesh in \
         three wing poses, instanced. Each is scaled by the preset's `ambient_density` (low 0.35, medium 0.7, high 1, \
         in `data/graphics.ron`; 0 turns it off). The numbers are `data/ambient.ron`; the GIFs come from \
         `fate-client-native --world-capture docs/assets/vfx` (480 × 270, 15 fps). How it works: \
         [World rendering](../architecture/world.md#roadside-props-and-ambient-life-fate-128).\n\n\
         | Effect | When and where | Draw |\n| --- | --- | --- |\n\
         | [Wind-blown dust](#ambient-dust) | always, coloured by the biome under the camera | alpha particles |\n\
         | [Leaves](#ambient-leaves) | over the plains | alpha streaks, spinning |\n\
         | [Birds over high ground](#ambient-birds) | by day, circling the highest ground near the camera | instanced mesh, 3 wing poses |\n\
         | [Fireflies](#ambient-fireflies) | by night, over the plains | additive glow (blooms) |\n\
         | [Glowing spores](#ambient-spores) | by night, over rocky hills and mesas | additive glow, rising |\n",
    );
    let (d, l, b, g) = (&p.dust, &p.leaves, &p.birds, &p.glow);
    let tables: [AmbientTable; 5] = [
        ("ambient-dust", "Wind-blown dust", vec![
            ("Rate at full density", format!("{} per s", d.rate_per_s)),
            ("Around the camera", format!("{} m, up to {} m high", d.radius_m, d.height_m)),
            ("Wind", format!("{} m/s, turning slowly", d.wind_mps)),
            ("Size", format!("{} to {} m", d.size_min_m, d.size_max_m)),
            ("Lifetime", format!("{} to {} s", d.life_min_s, d.life_max_s)),
            ("Colour (linear RGBA): plains, rocky, mesa", format!("{}, {}, {}", rgb(&d.plains), rgb(&d.rocky), rgb(&d.mesa))),
            ("At night", "40 % of the rate".into()),
        ]),
        ("ambient-leaves", "Leaves", vec![
            ("Rate at full density", format!("{} per s", l.rate_per_s)),
            ("Around the camera", format!("{} m, up to {} m high", l.radius_m, l.height_m)),
            ("Fall", format!("{} m/s, blown with the wind", l.fall_mps)),
            ("Size", format!("{} to {} m", l.size_min_m, l.size_max_m)),
            ("Lifetime", format!("{} to {} s", l.life_min_s, l.life_max_s)),
            ("Colours (linear RGBA)", format!("{} and {}", rgb(&l.color_a), rgb(&l.color_b))),
        ]),
        ("ambient-birds", "Birds over high ground", vec![
            ("Flocks at full density", format!("{}, {} to {} birds each", b.flocks, b.per_flock_min, b.per_flock_max)),
            ("High ground", format!("within {} m, {} m above the mean ground there", b.search_m, b.min_rise_m)),
            ("Height over it", format!("{} to {} m", b.height_min_m, b.height_max_m)),
            ("Circle radius", format!("{} to {} m", b.radius_min_m, b.radius_max_m)),
            ("Speed, wing beats", format!("{} m/s, {} per s", b.speed_mps, b.flap_hz)),
            ("Wingspan", format!("{} m", b.wingspan_m)),
        ]),
        ("ambient-fireflies", "Fireflies", vec![
            ("Rate at full density and full night", format!("{} per s", g.rate_per_s)),
            ("Around the camera", format!("{} m, up to {} m high", g.radius_m, g.height_m)),
            ("Size, lifetime", format!("{} m, {} to {} s", g.size_m, g.life_min_s, g.life_max_s)),
            ("Colour (HDR linear RGB)", rgb(&g.fireflies)),
            ("Night", format!("from the sun's direction y {} (none) to {} (full)", g.from_sun, g.full_sun)),
        ]),
        ("ambient-spores", "Glowing spores", vec![
            ("Rate, area, size", "as the fireflies".into()),
            ("Colour (HDR linear RGB)", rgb(&g.spores)),
            ("Motion", "rising slowly (gravity −0.12 m/s²)".into()),
        ]),
    ];
    for (id, name, rows) in tables {
        let _ = write!(
            out,
            "\n### {id}\n\n{name}.\n\n![{name}](../assets/vfx/{id}.gif)\n\n| Parameter | Value |\n| --- | --- |\n"
        );
        for (k, v) in rows {
            row(&mut out, k, v);
        }
    }
    out
}

/// The `VfxEvent` mapping table from `data/vfx_events.ron`.
pub fn render_events(t: &fate_core::visual::VfxEventTable) -> GeneratedFile {
    let mut out = String::from(BANNER);
    out.push_str("<!-- Source: data/vfx_events.ron -->\n\n| `VfxKind` | Effects started | Size at intensity 0 → 1 | Runs |\n| --- | --- | --- | --- |\n");
    let looping = [
        "RadiatorSteam",
        "EngineSmoke",
        "Fire",
        "Wreck",
        "TyreDust",
        "PossessSiphon",
    ];
    for e in &t.events {
        let fx: Vec<String> = e
            .effects
            .iter()
            .map(|x| format!("[`{x}`](../reference/vfx.md#{x})"))
            .collect();
        let _ = writeln!(
            out,
            "| `{}` | {} | {} → {} | {} |",
            e.kind,
            fx.join(", "),
            e.size.0,
            e.size.1,
            if looping.contains(&e.kind.as_str()) {
                "until `Stop` or the entity despawns"
            } else {
                "once"
            }
        );
    }
    GeneratedFile {
        path: format!("{}/vfx-events.md", crate::docs_gen::GENERATED_DIR),
        contents: out,
    }
}

/// The catalogue, failing on missing or stale captures.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let presets = presets(root)?;
    let mut problems = capture_problems(root, &presets)?;
    problems.extend(ambient_problems(root));
    if !problems.is_empty() {
        return Err(DocsGenError::Data {
            path: root.join(ASSETS),
            message: format!(
                "{}\nrun `cargo run -p fate-tools -- vfx-capture <id>` and commit docs/assets/vfx/",
                problems.join("\n")
            ),
        });
    }
    let rel = "data/vfx_events.ron";
    let text = std::fs::read_to_string(root.join(rel)).map_err(|source| DocsGenError::Io {
        path: root.join(rel),
        source,
    })?;
    let events =
        fate_core::visual::VfxEventTable::parse(&text).map_err(|message| DocsGenError::Data {
            path: root.join(rel),
            message,
        })?;
    Ok(vec![render(root, &presets), render_events(&events)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn hashes_change_with_the_preset_and_the_shaders() {
        let r = root();
        let ps = presets(&r).unwrap();
        let p = ps.iter().find(|p| p.id == "smoke-puff").unwrap();
        let files = sources(&r, p);
        assert!(
            files
                .iter()
                .any(|f| f.to_string_lossy().ends_with("0.vert.wgsl"))
        );
        assert!(
            files
                .iter()
                .any(|f| f.to_string_lossy().ends_with("smoke-puff.vfxgeo"))
        );
        let a = source_hash(&r, p).unwrap();
        let mut q = p.clone();
        q.id = "smoke-column".into();
        q.source.id = "smoke-column".into();
        assert_ne!(a, source_hash(&r, &q).unwrap());
    }

    #[test]
    fn every_capture_is_present_and_fresh() {
        let r = root();
        let ps = presets(&r).unwrap();
        assert_eq!(capture_problems(&r, &ps).unwrap(), Vec::<String>::new());
    }
}
