//! `fate-tools credits-check` (FATE-96): every file under `assets/` (except
//! `assets/source/previews/`) must be covered by a credits row or an
//! `assets/ORIGINAL.md` glob; every row and glob must still match a file;
//! restricted licences (NC, ND, unknown) may not be `cleared`. Since FATE-134
//! the rows are the `*.credit.md` files beside the assets, assembled with
//! `assets/CREDITS.base.md` into the table (`fate_core::credits_files`).

use std::path::Path;

use fate_core::credits::{CreditRow, Status, glob_match, parse_credits, parse_original};

/// Paths that are never checked (preview renders, not shipped).
pub const SKIP: &[&str] = &["assets/source/previews/"];

/// The credits files themselves: the row files, the base and the assembled
/// table (generated, not committed).
fn is_credits_file(f: &str) -> bool {
    f.ends_with(fate_core::credits_files::ROW_SUFFIX)
        || f == fate_core::credits_files::BASE
        || f == "assets/CREDITS.md"
}

/// What the check found. Empty lists mean it passed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Files checked.
    pub files: usize,
    /// Files covered by neither a row nor a glob.
    pub uncovered: Vec<String>,
    /// Row paths or ORIGINAL globs that match no file.
    pub stale: Vec<String>,
    /// Policy breaches (a restricted licence marked cleared).
    pub policy: Vec<String>,
    /// Rows by status: cleared, prototype-only, replace-before-release.
    pub statuses: (usize, usize, usize),
}

impl Report {
    /// True when nothing is wrong.
    pub fn passed(&self) -> bool {
        self.uncovered.is_empty() && self.stale.is_empty() && self.policy.is_empty()
    }
}

/// Every file under `root/dir`, as repo-relative forward-slash paths, sorted.
fn walk(root: &Path, dir: &str) -> std::io::Result<Vec<String>> {
    let mut out = Vec::new();
    let mut stack = vec![root.join(dir)];
    while let Some(d) = stack.pop() {
        if !d.is_dir() {
            continue;
        }
        for e in std::fs::read_dir(&d)? {
            let p = e?.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                let rel = p
                    .strip_prefix(root)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                if !rel.ends_with(".DS_Store") {
                    out.push(rel);
                }
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The directory a glob's files live under: everything before its first
/// wildcard segment.
fn base_dir(glob: &str) -> String {
    glob.split('/')
        .take_while(|s| !s.contains('*') && !s.contains('?'))
        .collect::<Vec<_>>()
        .join("/")
}

/// Checks the tree under `root` against its CREDITS and ORIGINAL files.
pub fn check(root: &Path) -> Result<Report, String> {
    let read =
        |rel: &str| std::fs::read_to_string(root.join(rel)).map_err(|e| format!("{rel}: {e}"));
    let table = fate_core::credits_files::assemble(root)?;
    let rows: Vec<CreditRow> =
        parse_credits(&table).map_err(|e| format!("assets/CREDITS.md (assembled): {e}"))?;
    let original = parse_original(&read("assets/ORIGINAL.md")?);
    let files: Vec<String> = walk(root, "assets")
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|f| !SKIP.iter().any(|s| f.starts_with(s)) && !is_credits_file(f))
        .collect();
    let mut r = Report {
        files: files.len(),
        ..Default::default()
    };
    let row_globs: Vec<&str> = rows
        .iter()
        .flat_map(|row| row.paths.iter().map(String::as_str))
        .collect();
    for f in &files {
        let covered = row_globs
            .iter()
            .copied()
            .chain(original.iter().map(String::as_str))
            .any(|g| glob_match(g, f));
        if !covered {
            r.uncovered.push(f.clone());
        }
    }
    // Stale entries: a row path or glob that matches nothing on disk. Paths
    // outside assets/ (ported VFX code) are checked against their own tree.
    for g in row_globs
        .iter()
        .copied()
        .chain(original.iter().map(String::as_str))
    {
        let pool = if g.starts_with("assets/") {
            files.clone()
        } else if root.join(g).is_file() {
            vec![g.to_string()]
        } else {
            walk(root, &base_dir(g)).map_err(|e| e.to_string())?
        };
        if !pool.iter().any(|f| glob_match(g, f)) {
            r.stale.push(g.to_string());
        }
    }
    for row in &rows {
        if row.restricted() && row.status == Status::Cleared {
            r.policy.push(format!(
                "{}: licence {} may not be cleared (prototype-only or replace-before-release)",
                row.paths.join(", "),
                row.licence
            ));
        }
        match row.status {
            Status::Cleared => r.statuses.0 += 1,
            Status::PrototypeOnly => r.statuses.1 += 1,
            Status::ReplaceBeforeRelease => r.statuses.2 += 1,
        }
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn the_repo_passes() {
        let r = check(&repo()).expect("check");
        assert!(r.passed(), "{r:#?}");
        assert!(r.files > 50, "{}", r.files);
    }

    fn fixture(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fate-credits-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("assets/models")).unwrap();
        std::fs::create_dir_all(d.join("assets/source/previews")).unwrap();
        std::fs::write(
            d.join("assets/CREDITS.base.md"),
            format!(
                "## Assets\n\n| Asset path | Title | Author | Licence (SPDX) | Source | Added | Status | Notes |\n| --- | --- | --- | --- | --- | --- | --- | --- |\n{}\n",
                fate_core::credits_files::MARKER
            ),
        )
        .unwrap();
        std::fs::write(
            d.join("assets/models/car.credit.md"),
            "| `assets/models/car.glb` | Car | A | CC0-1.0 | x | 2026-12-26 | cleared | |\n",
        )
        .unwrap();
        std::fs::write(d.join("assets/ORIGINAL.md"), "- `assets/*.md`: docs\n").unwrap();
        std::fs::write(d.join("assets/models/car.glb"), b"glb").unwrap();
        std::fs::write(d.join("assets/source/previews/01.png"), b"png").unwrap();
        d
    }

    #[test]
    fn an_uncredited_file_fails() {
        let d = fixture("uncredited");
        assert!(check(&d).unwrap().passed(), "the clean fixture passes");
        std::fs::write(d.join("assets/models/truck.glb"), b"glb").unwrap();
        let r = check(&d).unwrap();
        assert_eq!(r.uncovered, vec!["assets/models/truck.glb"]);
        assert!(!r.passed());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_row_file_must_hold_one_row() {
        let d = fixture("rowfile");
        std::fs::write(d.join("assets/models/two.credit.md"), "| a |\n| b |\n").unwrap();
        assert!(check(&d).unwrap_err().contains("exactly one table row"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn stale_rows_and_restricted_licences_fail() {
        let d = fixture("policy");
        std::fs::write(
            d.join("assets/models/gone.credit.md"),
            "| `assets/models/gone.glb` | Gone | B | CC-BY-NC-4.0 | x | 2026-12-26 | cleared | |\n",
        )
        .unwrap();
        let r = check(&d).unwrap();
        assert_eq!(r.stale, vec!["assets/models/gone.glb"]);
        assert_eq!(r.policy.len(), 1, "{r:?}");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
