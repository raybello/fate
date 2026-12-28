//! FATE-134: the `mod` lines in each crate's `lib.rs` stay sorted, so two
//! PRs that each add a module add different lines instead of both appending
//! to the end (which conflicts). A run of consecutive `mod`/`pub mod` lines is
//! checked as one block; a blank line or comment starts a new block.

use std::path::Path;

fn blocks(text: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        let name = t
            .strip_prefix("pub mod ")
            .or_else(|| t.strip_prefix("pub(crate) mod "))
            .or_else(|| t.strip_prefix("mod "))
            .and_then(|r| r.strip_suffix(';'));
        match name {
            Some(n) if !line.starts_with(' ') => cur.push(n.to_string()),
            _ => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[test]
fn mod_lines_in_every_lib_rs_are_sorted() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut checked = 0;
    let mut bad = Vec::new();
    let mut dirs: Vec<_> = std::fs::read_dir(&crates)
        .expect("crates/")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    dirs.sort();
    for d in dirs {
        let lib = d.join("src/lib.rs");
        let Ok(text) = std::fs::read_to_string(&lib) else {
            continue;
        };
        for b in blocks(&text) {
            checked += 1;
            let mut sorted = b.clone();
            sorted.sort();
            if b != sorted {
                bad.push(format!("{}: {:?}", lib.display(), b));
            }
        }
    }
    assert!(checked > 5, "found {checked} blocks");
    assert!(bad.is_empty(), "sort these mod lines:\n{}", bad.join("\n"));
}
