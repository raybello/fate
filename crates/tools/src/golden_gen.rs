//! The golden replay table (FATE-134), from `tests/golden/` instead of a
//! hand-kept list: each `<name>.fatereplay`'s scenario and seed from its
//! header, its length from the last line of `<name>.hashes`, and what it
//! covers from `<name>.md` beside it, or else the scenario's description.

use std::fmt::Write as _;
use std::path::Path;

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

/// The table page.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let dir = root.join("tests/golden");
    let io = |path: &Path| {
        let path = path.to_path_buf();
        move |source| DocsGenError::Io { path, source }
    };
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map_err(io(&dir))?
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix(".fatereplay").map(str::to_string))
        .collect();
    names.sort();
    let registry = crate::scenarios::registry();
    let mut out = String::from(BANNER);
    out.push_str("<!-- Source: tests/golden/*.fatereplay, *.hashes and *.md -->\n\n");
    out.push_str("| File | Scenario | Seed | Ticks | What it covers |\n| --- | --- | --- | --- | --- |\n");
    for n in &names {
        let replay_path = dir.join(format!("{n}.fatereplay"));
        let bytes = std::fs::read(&replay_path).map_err(io(&replay_path))?;
        let replay = crate::replay::Replay::from_bytes(&bytes).map_err(|e| DocsGenError::Data {
            path: replay_path.clone(),
            message: e.to_string(),
        })?;
        let hashes_path = dir.join(format!("{n}.hashes"));
        let ticks = std::fs::read_to_string(&hashes_path)
            .ok()
            .and_then(|t| crate::replay::parse_hashes(&t).ok())
            .and_then(|h| h.last().map(|l| l.tick.to_string()))
            .unwrap_or_else(|| "–".into());
        let note = std::fs::read_to_string(dir.join(format!("{n}.md")))
            .ok()
            .map(|t| t.trim().replace('\n', " "))
            .or_else(|| {
                registry
                    .iter()
                    .find(|(id, _, _)| *id == replay.header.scenario)
                    .map(|(_, d, _)| d.to_string())
            })
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "| `{n}` | `{}` | {} | {ticks} | {note} |",
            replay.header.scenario, replay.header.seed
        );
    }
    Ok(vec![GeneratedFile {
        path: format!("{GENERATED_DIR}/golden.md"),
        contents: out,
    }])
}
