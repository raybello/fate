//! Reference tables for solo world saves (FATE-47): the rules in
//! `data/world_saves.ron`, the edit record layout, and a chart of one
//! chunk's stored log as edits are made, with compaction.

use std::fmt::Write as _;
use std::path::Path;

use fate_world::persist::{RECORD_BYTES, SaveRules};

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

/// A chunk log's header, bytes ("FEDL", format, base seq).
const LOG_HEADER: usize = 13;

fn render_rules(r: &SaveRules) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/world_saves.ron -->\n\n");
    t.push_str("| Rule | Value |\n| --- | --- |\n");
    let rows = [
        (
            "Flush the journal at least every",
            format!("{} s", r.flush_every_s),
        ),
        (
            "...or once this many edits are waiting",
            format!("{}", r.flush_every_edits),
        ),
        (
            "Compact a chunk past",
            format!("{} edits since its snapshot", r.compact_after_edits),
        ),
        (
            "A server prunes compacted edits after",
            format!("{} h (a local store at once)", r.server_prune_after_h),
        ),
        ("Edit record", format!("{RECORD_BYTES} B")),
        (
            "Largest log before compaction",
            format!(
                "{} B ({} records)",
                LOG_HEADER + RECORD_BYTES * (r.compact_after_edits + r.flush_every_edits),
                r.compact_after_edits + r.flush_every_edits
            ),
        ),
    ];
    for (k, v) in rows {
        let _ = writeln!(t, "| {k} | {v} |");
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/world-saves-rules.md"),
        contents: t,
    }
}

/// One chunk's log as edits land on it, flushed in batches and compacted
/// past the limit.
fn render_chart(r: &SaveRules) -> GeneratedFile {
    let mut c = String::from(BANNER);
    c.push_str("<!-- Source: data/world_saves.ron -->\n\n```vegalite\n{\n");
    c.push_str("  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n");
    c.push_str("  \"description\": \"One chunk's stored edit log as edits land on it: flushed in batches, compacted into a snapshot past the limit (tunable)\",\n");
    c.push_str("  \"width\": \"container\",\n  \"height\": 220,\n");
    let mut pts = Vec::new();
    let mut log = 0usize;
    let total = r.compact_after_edits * 4;
    let mut made = 0usize;
    while made <= total {
        pts.push(format!(
            "{{\"edits\": {made}, \"bytes\": {}}}",
            LOG_HEADER + RECORD_BYTES * log
        ));
        made += r.flush_every_edits;
        log += r.flush_every_edits;
        pts.push(format!(
            "{{\"edits\": {made}, \"bytes\": {}}}",
            LOG_HEADER + RECORD_BYTES * log
        ));
        if log > r.compact_after_edits {
            log = 0;
        }
    }
    let _ = writeln!(c, "  \"data\": {{\"values\": [{}]}},", pts.join(", "));
    c.push_str(
        "  \"mark\": {\"type\": \"line\", \"interpolate\": \"step-after\", \"strokeWidth\": 2},\n",
    );
    c.push_str("  \"encoding\": {\n");
    c.push_str("    \"x\": {\"field\": \"edits\", \"type\": \"quantitative\", \"title\": \"Edits made in the chunk\"},\n");
    c.push_str("    \"y\": {\"field\": \"bytes\", \"type\": \"quantitative\", \"title\": \"Stored log (bytes)\"}\n");
    c.push_str("  }\n}\n```\n");
    GeneratedFile {
        path: format!("{GENERATED_DIR}/world-saves-chart.md"),
        contents: c,
    }
}

/// The world-save reference files.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let rel = root.join("data/world_saves.ron");
    let text = std::fs::read_to_string(&rel).map_err(|source| DocsGenError::Io {
        path: rel.clone(),
        source,
    })?;
    let rules = SaveRules::parse(&text).map_err(|message| DocsGenError::Data {
        path: rel.clone(),
        message,
    })?;
    Ok(vec![render_rules(&rules), render_chart(&rules)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_log_is_the_limit_plus_one_batch() {
        let f = render_rules(SaveRules::builtin());
        // 13 + 16 × (256 + 64).
        assert!(
            f.contents
                .contains("| Largest log before compaction | 5133 B (320 records) |"),
            "{}",
            f.contents
        );
    }
}
