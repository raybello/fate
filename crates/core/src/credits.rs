//! Asset credits (FATE-96): the tables in `assets/CREDITS.md` and the
//! in-house globs in `assets/ORIGINAL.md`, parsed for `fate-tools
//! credits-check` and for the in-game credits screen.
//!
//! A CREDITS row's first cell lists one or more backticked repo paths or
//! globs (`*` matches within a path segment, `**` across segments). ORIGINAL
//! lists one backticked glob per bullet.

/// Release status of a credited asset.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Cleared for public releases.
    Cleared,
    /// Development builds only; never in a public release.
    PrototypeOnly,
    /// Must be replaced before a public release.
    ReplaceBeforeRelease,
}

impl Status {
    fn parse(s: &str) -> Option<Self> {
        match s.trim().trim_matches('`') {
            "cleared" => Some(Self::Cleared),
            "prototype-only" => Some(Self::PrototypeOnly),
            "replace-before-release" => Some(Self::ReplaceBeforeRelease),
            _ => None,
        }
    }
}

/// One row of the assets table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditRow {
    /// Paths or globs the row covers.
    pub paths: Vec<String>,
    /// Title.
    pub title: String,
    /// Author.
    pub author: String,
    /// SPDX licence id (or `LicenseRef-*`).
    pub licence: String,
    /// Source (markdown).
    pub source: String,
    /// Date added.
    pub added: String,
    /// Release status.
    pub status: Status,
    /// Notes.
    pub notes: String,
}

impl CreditRow {
    /// Whether the licence forbids commercial use or changes, or the
    /// provenance is unknown, so the asset may never be `Cleared`.
    pub fn restricted(&self) -> bool {
        let l = self.licence.to_ascii_uppercase();
        l.contains("-NC") || l.contains("-ND") || l.contains("UNKNOWN") || l.is_empty()
    }
}

/// The backticked items in a markdown cell.
fn ticked(cell: &str) -> Vec<String> {
    cell.split('`')
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, s)| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Splits a markdown table row into its cells.
fn cells(line: &str) -> Vec<String> {
    let t = line.trim().trim_start_matches('|').trim_end_matches('|');
    t.split('|').map(|c| c.trim().to_string()).collect()
}

/// Parses the table under `## Assets` in `assets/CREDITS.md`.
pub fn parse_credits(md: &str) -> Result<Vec<CreditRow>, String> {
    let mut rows = Vec::new();
    let mut in_assets = false;
    let mut header_seen = false;
    for (n, line) in md.lines().enumerate() {
        let n = n + 1;
        if line.starts_with("## ") {
            in_assets = line.trim() == "## Assets";
            continue;
        }
        if !in_assets || !line.trim_start().starts_with('|') {
            continue;
        }
        let c = cells(line);
        if !header_seen {
            if c.first().map(String::as_str) != Some("Asset path") || c.len() != 8 {
                return Err(format!(
                    "line {n}: the table header must have the 8 columns, starting with \"Asset path\""
                ));
            }
            header_seen = true;
            continue;
        }
        if c.iter().all(|x| x.chars().all(|ch| ch == '-' || ch == ':')) {
            continue;
        }
        if c.len() != 8 {
            return Err(format!("line {n}: {} cells, expected 8", c.len()));
        }
        let paths = ticked(&c[0]);
        if paths.is_empty() {
            return Err(format!("line {n}: no backticked path in the first cell"));
        }
        let status = Status::parse(&c[6]).ok_or_else(|| {
            format!(
                "line {n}: status {:?} is not cleared, prototype-only or replace-before-release",
                c[6]
            )
        })?;
        rows.push(CreditRow {
            paths,
            title: c[1].clone(),
            author: c[2].clone(),
            licence: c[3].trim_matches('`').to_string(),
            source: c[4].clone(),
            added: c[5].clone(),
            status,
            notes: c[7].clone(),
        });
    }
    if !header_seen {
        return Err("no table under \"## Assets\"".into());
    }
    Ok(rows)
}

/// Parses the backticked globs in the bullets of `assets/ORIGINAL.md`.
pub fn parse_original(md: &str) -> Vec<String> {
    md.lines()
        .filter(|l| l.trim_start().starts_with("- "))
        .filter_map(|l| ticked(l).into_iter().next())
        .collect()
}

/// Whether `path` (forward slashes) matches `pattern`: `*` within one
/// segment, `**` any number of segments, `?` one character.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let p: Vec<&str> = pattern.split('/').collect();
    let s: Vec<&str> = path.split('/').collect();
    match_segments(&p, &s)
}

fn match_segments(p: &[&str], s: &[&str]) -> bool {
    match p.first() {
        None => s.is_empty(),
        Some(&"**") => (0..=s.len()).any(|i| match_segments(&p[1..], &s[i..])),
        Some(seg) => {
            !s.is_empty()
                && match_one(seg.as_bytes(), s[0].as_bytes())
                && match_segments(&p[1..], &s[1..])
        }
    }
}

fn match_one(p: &[u8], s: &[u8]) -> bool {
    match p.first() {
        None => s.is_empty(),
        Some(b'*') => (0..=s.len()).any(|i| match_one(&p[1..], &s[i..])),
        Some(b'?') => !s.is_empty() && match_one(&p[1..], &s[1..]),
        Some(c) => s.first() == Some(c) && match_one(&p[1..], &s[1..]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MD: &str = "# Credits\n\n## Assets\n\n| Asset path | Title | Author | Licence (SPDX) | Source | Added | Status | Notes |\n| --- | --- | --- | --- | --- | --- | --- | --- |\n| `assets/a/*.glb`, `assets/b.png` | A | Me | CC-BY-4.0 | [x](y) | 2026-12-26 | cleared | ok |\n| `assets/c.ogg` | C | You | CC-BY-NC-4.0 | z | 2026-12-26 | prototype-only | nc |\n\n## Attribution text\n\n| not | a | row |\n";

    #[test]
    fn rows_parse() {
        let r = parse_credits(MD).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].paths, vec!["assets/a/*.glb", "assets/b.png"]);
        assert_eq!(r[1].status, Status::PrototypeOnly);
        assert!(r[1].restricted() && !r[0].restricted());
    }

    #[test]
    fn bad_rows_are_rejected() {
        let bad = MD.replace("| cleared |", "| fine |");
        assert!(parse_credits(&bad).unwrap_err().contains("status"));
        let short = MD.replace("| ok |", "");
        assert!(parse_credits(&short).is_err());
    }

    #[test]
    fn globs() {
        assert!(glob_match("assets/*.md", "assets/README.md"));
        assert!(!glob_match("assets/*.md", "assets/x/README.md"));
        assert!(glob_match(
            "assets/**/*.prompt.md",
            "assets/icons/super/a.prompt.md"
        ));
        assert!(glob_match(
            "assets/vehicles/*/*.ron",
            "assets/vehicles/sedan/sedan.ron"
        ));
        assert!(glob_match(
            "assets/ui/vehicle_topdown_pickup?.png",
            "assets/ui/vehicle_topdown_pickup1.png"
        ));
        assert!(!glob_match("assets/vfx/*.vfxgeo", "assets/vfx/a.ron"));
    }

    #[test]
    fn original_globs() {
        let md = "# In-house\n\n- `assets/*.md`: the docs\n- `assets/ui/panel_grain.png`: grain\nnot a bullet `x`\n";
        assert_eq!(
            parse_original(md),
            vec!["assets/*.md", "assets/ui/panel_grain.png"]
        );
    }
}
