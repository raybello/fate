//! Reference table of the activities in `data/activities` (FATE-56).

use std::fmt::Write as _;
use std::path::Path;

use fate_game::activity::{ACTIVITIES, ActivityDef};

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

fn render(defs: &[ActivityDef]) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/activities/*.ron -->\n\n");
    t.push_str("| Activity | Scene | Fewest players | Teams | Join wait | Countdown | Length | Results | Slot kept | Per wreck | To win | Aim logged over |\n");
    t.push_str("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n");
    let or_none = |v: Option<f32>, unit: &str| v.map_or("none".into(), |v| format!("{v}{unit}"));
    for d in defs {
        let _ = writeln!(
            t,
            "| {} (`{}`) | `{}` | {} | {} | {} s | {} s | {} | {} s | {} s | {} | {} | {}°/s for {} ticks |",
            d.name,
            d.id,
            d.scenario,
            d.min_players,
            d.teams,
            d.join_wait_s,
            d.countdown_s,
            or_none(d.duration_s, " s"),
            d.results_s,
            d.reconnect_s,
            d.score.wreck,
            or_none(d.score.to_win, ""),
            d.aim_snap.deg_per_s,
            d.aim_snap.window_ticks,
        );
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/activities.md"),
        contents: t,
    }
}

/// The activity reference file.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let mut defs = Vec::new();
    for (rel, _) in ACTIVITIES {
        let path = root.join(rel);
        let text = std::fs::read_to_string(&path).map_err(|source| DocsGenError::Io {
            path: path.clone(),
            source,
        })?;
        defs.push(
            ActivityDef::parse(&text).map_err(|message| DocsGenError::Data { path, message })?,
        );
    }
    Ok(vec![render(&defs)])
}
