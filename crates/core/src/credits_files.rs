//! Assembles `assets/CREDITS.md` (FATE-134). The table rows live in
//! `*.credit.md` files beside the assets they credit, one row each, so two
//! PRs that add assets add different files instead of both editing one
//! table. `assets/CREDITS.base.md` holds the rest (the policy, the table
//! header and the attribution text) with a marker line where the rows go.
//! The rows are joined in path order (byte order, as `LC_ALL=C sort`).
//!
//! Plain `std` only: the `fate-ui` and `fate-client-web` build scripts
//! include this file with `#[path]` to embed the assembled table, and
//! `scripts/package-desktop.sh` does the same join in shell.

use std::path::{Path, PathBuf};

/// The file with everything but the rows.
pub const BASE: &str = "assets/CREDITS.base.md";
/// The line in [`BASE`] that the rows replace.
pub const MARKER: &str = "<!-- credit rows: assembled from assets/**/*.credit.md -->";
/// A row file's suffix.
pub const ROW_SUFFIX: &str = ".credit.md";

/// Every row file under `root/assets`, as repo-relative forward-slash paths
/// in byte order.
pub fn row_files(root: &Path) -> std::io::Result<Vec<String>> {
    let mut out = Vec::new();
    let mut stack: Vec<PathBuf> = vec![root.join("assets")];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d)? {
            let p = e?.path();
            if p.is_dir() {
                stack.push(p);
            } else if p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(ROW_SUFFIX))
            {
                let rel = p
                    .strip_prefix(root)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push(rel);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// `assets/CREDITS.md` for the tree at `root`.
pub fn assemble(root: &Path) -> Result<String, String> {
    let base_path = root.join(BASE);
    let base =
        std::fs::read_to_string(&base_path).map_err(|e| format!("{}: {e}", base_path.display()))?;
    let mut rows = Vec::new();
    for rel in row_files(root).map_err(|e| format!("assets/: {e}"))? {
        let text = std::fs::read_to_string(root.join(&rel)).map_err(|e| format!("{rel}: {e}"))?;
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        match lines.as_slice() {
            [row] if row.trim_start().starts_with('|') => rows.push(row.trim().to_string()),
            _ => return Err(format!("{rel}: must hold exactly one table row")),
        }
    }
    let mut out = String::new();
    let mut placed = false;
    for line in base.lines() {
        if line.trim() == MARKER {
            for r in &rows {
                out.push_str(r);
                out.push('\n');
            }
            placed = true;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !placed {
        return Err(format!("{BASE}: no `{MARKER}` line"));
    }
    Ok(out)
}
