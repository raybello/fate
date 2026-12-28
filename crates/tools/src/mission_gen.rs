//! Reference snippets for the story missions and their cutscenes (FATE-37):
//! `data/missions/*.ron` and `data/cutscenes/*.ron`.
//!
//! - `mission-<id>-beats.md`: the beat sheet table;
//! - `mission-<id>-objectives.md`: the numbered objective list;
//! - `mission-<id>-diagram.md`: a Mermaid beat diagram;
//! - `mission-<id>-rules.md`: the mission's tuning;
//! - `cutscene-<id>.md`: a timeline's camera, event and subtitle tracks;
//! - `cutscene-<id>-chart.md`: the camera's height and field of view over
//!   time, sampled from the spline.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::cutscene::{Attach, Cue, Timeline};
use fate_game::mission::{EventDef, MissionDef, ObjectiveKind, SpawnKind, Trigger};

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

fn read(root: &Path, rel: &str) -> Result<String, DocsGenError> {
    let path = root.join(rel);
    std::fs::read_to_string(&path).map_err(|source| DocsGenError::Io { path, source })
}

fn files(root: &Path, dir: &str) -> Result<Vec<String>, DocsGenError> {
    let path = root.join(dir);
    let mut names: Vec<String> = std::fs::read_dir(&path)
        .map_err(|source| DocsGenError::Io {
            path: path.clone(),
            source,
        })?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".ron"))
        .collect();
    names.sort();
    Ok(names.into_iter().map(|n| format!("{dir}/{n}")).collect())
}

/// One objective as a short phrase.
pub fn objective_kind(k: &ObjectiveKind) -> String {
    match k {
        ObjectiveKind::ReachArea(a) => format!("ReachArea(`{a}`)"),
        ObjectiveKind::DriveDistance(m) => format!("DriveDistance({m} m)"),
        ObjectiveKind::Scavenge(n) => format!("Scavenge({n})"),
        ObjectiveKind::Craft(r) => format!("Craft(`{r}`)"),
        ObjectiveKind::EquipPart(p, n) => format!("EquipPart(`{p}` × {n})"),
        ObjectiveKind::Possess(p) => format!("Possess(`{p}`)"),
        ObjectiveKind::Load(t) => format!("Load(`{t}`)"),
        ObjectiveKind::Deliver(t, a) => format!("Deliver(`{t}`, `{a}`)"),
        ObjectiveKind::DigChannel(c) => format!("DigChannel(`{c}`)"),
        ObjectiveKind::Haul(i, n, to, depot) => format!("Haul(`{i}`, {n}, `{to}`, from `{depot}`)"),
        ObjectiveKind::Hold(h) => format!("Hold(`{h}`)"),
        ObjectiveKind::Contribute(p, r) => format!(
            "Contribute(`{p}`, reward {})",
            r.iter()
                .map(|(s, n)| format!("`{s}` × {n}"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// One event as a short phrase.
pub fn event(e: &EventDef) -> String {
    match e {
        EventDef::Cutscene(id) => format!("🎬 Cutscene(`{id}`)"),
        EventDef::Spawn(s) => {
            let what = match &s.what {
                SpawnKind::Prefab(p) => format!("`{p}`"),
                SpawnKind::Forklift => "forklift".into(),
                SpawnKind::Vehicle(v) => format!("`{v}`"),
                SpawnKind::Crate(c) => format!("`{}`", c.item),
                SpawnKind::Workbench => "workbench".into(),
                SpawnKind::Pickups(i, n) => format!("{n} × `{i}` pickups"),
                SpawnKind::PumpStation => "pump station".into(),
                SpawnKind::Excavator => "excavator".into(),
            };
            format!("Spawn({what} at `{}`)", s.at)
        }
        EventDef::Subtitle(s) => format!("Subtitle(“{}”)", s.text),
        EventDef::Waypoint(Some(a)) => format!("Waypoint(`{a}`)"),
        EventDef::Waypoint(None) => "Waypoint(off)".into(),
        EventDef::Unlock(f) => format!("🔓 Unlock(`{f}`)"),
        EventDef::Checkpoint(a) => format!("💾 Checkpoint(`{a}`)"),
        EventDef::FieldToolkit(on) => format!("FieldToolkit({})", if *on { "on" } else { "off" }),
        EventDef::Audio(c) => format!("🔊 Audio(`{c}`)"),
        EventDef::GrantUtility(u) => format!("💧 GrantUtility({u:?})"),
    }
}

fn cell(list: &[String]) -> String {
    if list.is_empty() {
        "—".into()
    } else {
        list.join("<br>")
    }
}

/// Renders one mission's snippets.
pub fn render_mission(rel: &str, m: &MissionDef) -> Vec<GeneratedFile> {
    let src = format!("<!-- Source: {rel} -->\n\n");

    let mut beats = format!(
        "{BANNER}{src}| # | Beat | Trigger | When it starts | Objectives (in order) | When it ends |\n| --- | --- | --- | --- | --- | --- |\n"
    );
    for (i, b) in m.beats.iter().enumerate() {
        let trigger = match &b.trigger {
            Trigger::Start => "start".to_string(),
            Trigger::Previous => "previous beat".to_string(),
            Trigger::EnterArea(a) => format!("enter `{a}`"),
        };
        let start: Vec<String> = b.events.iter().map(event).collect();
        let objectives: Vec<String> = b
            .objectives
            .iter()
            .map(|o| format!("{} — {}", o.text, objective_kind(&o.kind)))
            .collect();
        let done: Vec<String> = b.done.iter().map(event).collect();
        let _ = writeln!(
            beats,
            "| {} | **{}** (`{}`) | {trigger} | {} | {} | {} |",
            i + 1,
            b.title,
            b.id,
            cell(&start),
            cell(&objectives),
            cell(&done)
        );
    }

    let mut objectives = format!("{BANNER}{src}");
    let mut n = 0;
    for b in &m.beats {
        for o in &b.objectives {
            n += 1;
            let hint = o
                .hint
                .as_ref()
                .map_or(String::new(), |h| format!(" *Prompt: {h}*"));
            let _ = writeln!(
                objectives,
                "{n}. **{}** — {} ({}).{hint}",
                o.text,
                objective_kind(&o.kind),
                b.title
            );
        }
    }

    let mut diagram = format!("{BANNER}{src}```mermaid\nflowchart TD\n");
    for (i, b) in m.beats.iter().enumerate() {
        let cut = b.events.iter().find_map(|e| match e {
            EventDef::Cutscene(id) => Some(id.as_str()),
            _ => None,
        });
        let body: Vec<String> = b.objectives.iter().map(|o| o.text.clone()).collect();
        let label = match (cut, body.is_empty()) {
            (Some(c), _) => format!("🎬 {}<br/><i>{c}</i>", b.title),
            (None, true) => b.title.clone(),
            (None, false) => format!("{}<br/><small>{}</small>", b.title, body.join("<br/>")),
        };
        let shape = if cut.is_some() {
            ("([", "])")
        } else {
            ("[", "]")
        };
        let _ = writeln!(diagram, "  b{i}{}\"{label}\"{}", shape.0, shape.1);
        if i > 0 {
            let edge = match &b.trigger {
                Trigger::EnterArea(a) => format!(" -- enter {a} --> "),
                _ => " --> ".to_string(),
            };
            let _ = writeln!(diagram, "  b{}{edge}b{i}", i - 1);
        }
        let saves = b
            .events
            .iter()
            .any(|e| matches!(e, EventDef::Checkpoint(_)));
        if saves {
            let _ = writeln!(diagram, "  class b{i} checkpoint");
        }
    }
    let unlocks: Vec<String> = m
        .beats
        .iter()
        .flat_map(|b| b.events.iter().chain(&b.done))
        .filter_map(|e| match e {
            EventDef::Unlock(f) => Some(f.clone()),
            _ => None,
        })
        .collect();
    if !unlocks.is_empty() {
        let last = m.beats.len() - 1;
        let _ = writeln!(
            diagram,
            "  b{last} --> u{{{{\"🔓 {}\"}}}}",
            unlocks.join("<br/>🔓 ")
        );
    }
    diagram.push_str("  classDef checkpoint stroke:#36d6e7,stroke-width:3px\n```\n\nBeats with a cyan outline save a checkpoint; rounded beats play a cutscene.\n");

    let r = &m.rules;
    let mut rules = format!("{BANNER}{src}| Rule | Value |\n| --- | --- |\n");
    let _ = writeln!(
        rules,
        "| Hold Interact for a mission action (craft, fit) | {} s |",
        r.action_hold_s
    );
    let _ = writeln!(
        rules,
        "| Hold Interact to skip a cutscene | {} s |",
        r.skip_hold_s
    );
    let _ = writeln!(
        rules,
        "| Flipped (up axis y below {}) for this long is wrecked | {} s |",
        r.flip_up_y, r.flip_respawn_s
    );
    let _ = writeln!(
        rules,
        "| Throttle held without moving (below {} m/s) this long is stuck: respawn | {} s |",
        r.stuck_mps, r.stuck_respawn_s
    );
    let _ = writeln!(
        rules,
        "| A loaded item must rest in the bed | {} s, below {} m/s |",
        r.load_settle_s, r.load_rest_mps
    );
    let _ = writeln!(
        rules,
        "| Deliver needs the vehicle at most | {} m/s |",
        r.deliver_max_mps
    );
    let _ = writeln!(
        rules,
        "| Areas reach above and below their centre | {} m |",
        r.area_height_m
    );
    let _ = writeln!(
        rules,
        "| Starting vehicle | `{}` on `{}` at {:.0} % health |",
        m.start.vehicle,
        m.start.tires,
        m.start.tire_health * 100.0
    );
    rules.push_str(
        "\n| Area | Anchor | Offset (right, along road) | Radius |\n| --- | --- | --- | --- |\n",
    );
    for a in &m.areas {
        let _ = writeln!(
            rules,
            "| `{}` | {:?} | ({}, {}) m | {} m |",
            a.id, a.anchor, a.offset.0, a.offset.1, a.radius_m
        );
    }

    let id = &m.id;
    vec![
        GeneratedFile {
            path: format!("{GENERATED_DIR}/mission-{id}-beats.md"),
            contents: beats,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/mission-{id}-objectives.md"),
            contents: objectives,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/mission-{id}-diagram.md"),
            contents: diagram,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/mission-{id}-rules.md"),
            contents: rules,
        },
    ]
}

fn v3(v: fate_core::Vec3) -> String {
    format!("({}, {}, {})", v.x, v.y, v.z)
}

/// Renders one timeline's tracks and camera chart.
pub fn render_cutscene(rel: &str, t: &Timeline) -> Vec<GeneratedFile> {
    let src = format!("<!-- Source: {rel} -->\n\n");
    let mut md = format!(
        "{BANNER}{src}**{}**: {} s, positions in the frame of area `{}`.\n\n| t (s) | Camera at | Looks at | FOV |\n| --- | --- | --- | --- |\n",
        t.id, t.duration_s, t.anchor
    );
    for k in &t.cameras {
        let _ = writeln!(
            md,
            "| {} | {} | {} | {}° |",
            k.t,
            v3(k.pos),
            v3(k.look_at),
            k.fov_deg
        );
    }
    md.push_str("\n| t (s) | Event |\n| --- | --- |\n");
    for e in &t.events {
        let what = match &e.cue {
            Cue::Vfx(v) => {
                let on = match &v.attach {
                    Attach::World => "in the world".to_string(),
                    Attach::Host => "on the pickup".to_string(),
                    Attach::Tag(t) => format!("on `{t}`"),
                };
                format!(
                    "✨ `{}` at {} {on}, intensity {}",
                    v.kind,
                    v3(v.at),
                    v.intensity
                )
            }
            Cue::StopVfx(_) => "✨ stop the looping effects".into(),
            Cue::Audio(c) => format!("🔊 `{c}`"),
            Cue::Headlights(on) => format!("💡 headlights {}", if *on { "on" } else { "off" }),
        };
        let _ = writeln!(md, "| {} | {what} |", e.t);
    }
    md.push_str("\n| From (s) | To (s) | Subtitle |\n| --- | --- | --- |\n");
    for s in &t.subtitles {
        let _ = writeln!(md, "| {} | {} | {} |", s.t, s.until, s.text);
    }

    // The camera's height above the anchor and its FOV, every 0.25 s.
    let mut values = Vec::new();
    let steps = (t.duration_s / 0.25).round() as u32;
    for i in 0..=steps {
        let at = i as f32 * 0.25;
        let s = t.camera_at(at);
        values.push(format!(
            "{{\"t\":{at:.2},\"value\":{:.2},\"series\":\"height (m)\"}}",
            s.pos.y
        ));
        values.push(format!(
            "{{\"t\":{at:.2},\"value\":{:.2},\"series\":\"FOV (°)\"}}",
            s.fov_deg
        ));
        let d = (s.pos - s.look_at).length();
        values.push(format!(
            "{{\"t\":{at:.2},\"value\":{d:.2},\"series\":\"distance to target (m)\"}}"
        ));
    }
    let marks: Vec<String> = t
        .events
        .iter()
        .filter(|e| matches!(e.cue, Cue::Vfx(_)))
        .map(|e| format!("{{\"t\":{}}}", e.t))
        .collect();
    let chart = format!(
        "{BANNER}{src}```vegalite\n{{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n  \"description\": \"{} camera over time\",\n  \"width\": \"container\",\n  \"height\": 220,\n  \"layer\": [\n    {{\n      \"data\": {{\"values\": [{}]}},\n      \"mark\": {{\"type\": \"line\", \"tooltip\": true}},\n      \"encoding\": {{\n        \"x\": {{\"field\": \"t\", \"type\": \"quantitative\", \"title\": \"time (s)\"}},\n        \"y\": {{\"field\": \"value\", \"type\": \"quantitative\", \"title\": null}},\n        \"color\": {{\"field\": \"series\", \"type\": \"nominal\", \"title\": null}}\n      }}\n    }},\n    {{\n      \"data\": {{\"values\": [{}]}},\n      \"mark\": {{\"type\": \"rule\", \"strokeDash\": [4, 4], \"opacity\": 0.5}},\n      \"encoding\": {{\"x\": {{\"field\": \"t\", \"type\": \"quantitative\"}}}}\n    }}\n  ]\n}}\n```\n\nDashed lines mark the effect keys.\n",
        t.id,
        values.join(","),
        marks.join(",")
    );
    vec![
        GeneratedFile {
            path: format!("{GENERATED_DIR}/cutscene-{}.md", t.id),
            contents: md,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/cutscene-{}-chart.md", t.id),
            contents: chart,
        },
    ]
}

/// Generates every mission and cutscene snippet from the data under `root`.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let mut out = Vec::new();
    for rel in files(root, "data/cutscenes")? {
        let t = Timeline::parse(&read(root, &rel)?).map_err(|message| DocsGenError::Data {
            path: root.join(&rel),
            message,
        })?;
        out.extend(render_cutscene(&rel, &t));
    }
    for rel in files(root, "data/missions")? {
        let m = MissionDef::parse(&read(root, &rel)?).map_err(|message| DocsGenError::Data {
            path: root.join(&rel),
            message,
        })?;
        out.extend(render_mission(&rel, &m));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mission_1_renders_every_beat_and_objective() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let files = generate(&root).expect("generate");
        let get = |name: &str| {
            files
                .iter()
                .find(|f| f.path.ends_with(name))
                .unwrap_or_else(|| panic!("{name}"))
                .contents
                .clone()
        };
        let beats = get("mission-m1_first_host-beats.md");
        assert_eq!(beats.lines().filter(|l| l.starts_with("| ")).count(), 12);
        let objectives = get("mission-m1_first_host-objectives.md");
        assert!(objectives.contains("10. **Deliver the crate to the camp pad**"));
        assert!(get("mission-m1_first_host-diagram.md").contains("```mermaid"));
        assert!(get("cutscene-m1_intro.md").contains("| 9 | ✨ `SparkImpact`"));
        assert!(get("cutscene-m1_intro-chart.md").contains("vegalite"));
    }
}
