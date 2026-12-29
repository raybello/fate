//! The UI fonts cover every character the game can draw (FATE-159).
//!
//! `assets/fonts/Inter-*.ttf` are subset (`scripts/subset-fonts.sh`) to keep
//! the web build small. These tests fail if a character the game can show is
//! missing from either face:
//!
//! - a floor every UI font must keep whatever the game shows today: printable
//!   ASCII, all of Latin-1 and Latin Extended-A (names and chat once players
//!   type them; the game has no text field yet), and the symbols the HUD and
//!   menus use (degree, micro, multiplication sign, arrows, bullets, dashes);
//! - every string literal in `data/**/*.ron` (item, part, mission and UI
//!   text, and the labels the reference tables are generated from);
//! - every string literal in the crates that draw text: fate-ui (the HUD,
//!   menus and garage), fate-client-web, fate-client-native and fate-game
//!   (messages, prompts and names built in code). Comments are skipped.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use egui::{FontFamily, FontId};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A context with the game's fonts installed, as `fate_ui::theme::install`
/// does in the clients.
fn ctx() -> egui::Context {
    let ctx = egui::Context::default();
    fate_ui::theme::install(&ctx, &fate_ui::theme::Theme::new(1.0));
    // Fonts take effect at the start of a pass.
    let mut out = ctx.run_pass(egui::RawInput::default(), |_| {});
    out.textures_delta.clear();
    ctx
}

/// The characters each face is missing, of `chars`.
fn missing(
    ctx: &egui::Context,
    chars: impl IntoIterator<Item = char> + Clone,
) -> Vec<(char, &'static str)> {
    let faces = [
        (FontFamily::Proportional, "Inter-Regular"),
        (FontFamily::Name("semibold".into()), "Inter-SemiBold"),
    ];
    let mut out = Vec::new();
    ctx.fonts_mut(|f| {
        for (family, face) in &faces {
            let id = FontId::new(14.0, family.clone());
            for c in chars.clone() {
                if !f.has_glyph(&id, c) {
                    out.push((c, *face));
                }
            }
        }
    });
    out
}

fn report(missing: &[(char, &'static str)], wherefrom: &BTreeMap<char, String>) -> String {
    missing
        .iter()
        .map(|(c, face)| {
            format!(
                "U+{:04X} {c:?} missing from {face}{}",
                *c as u32,
                wherefrom
                    .get(c)
                    .map(|w| format!(" (in {w})"))
                    .unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The string literals in Rust or RON source, comments skipped. Handles
/// `"…"` with escapes, `r"…"` and `r#"…"#` raw strings, and char literals
/// (so `'"'` does not open a string). Escapes are kept as written: an
/// escape is ASCII, which the floor covers.
fn literals(src: &str) -> Vec<String> {
    let b: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let next = b.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                i += 1;
            }
            i += 2;
        } else if c == 'r'
            && (next == Some('"') || next == Some('#'))
            && (i == 0 || !b[i - 1].is_alphanumeric() && b[i - 1] != '_')
        {
            let mut j = i + 1;
            let mut hashes = 0;
            while b.get(j) == Some(&'#') {
                hashes += 1;
                j += 1;
            }
            if b.get(j) != Some(&'"') {
                i += 1;
                continue;
            }
            j += 1;
            let start = j;
            loop {
                if j >= b.len() {
                    break;
                }
                if b[j] == '"' && (0..hashes).all(|k| b.get(j + 1 + k) == Some(&'#')) {
                    break;
                }
                j += 1;
            }
            out.push(b[start..j.min(b.len())].iter().collect());
            i = j + 1 + hashes;
        } else if c == '"' {
            let mut j = i + 1;
            let mut s = String::new();
            while j < b.len() && b[j] != '"' {
                if b[j] == '\\' {
                    j += 1;
                } else {
                    s.push(b[j]);
                }
                j += 1;
            }
            out.push(s);
            i = j + 1;
        } else if c == '\'' {
            // A char literal ('x', '\n', '\u{..}') or a lifetime ('a).
            if next == Some('\\') {
                let mut j = i + 2;
                while j < b.len() && b[j] != '\'' {
                    j += 1;
                }
                i = j + 1;
            } else if b.get(i + 2) == Some(&'\'') {
                out.push(b[i + 1].to_string());
                i += 3;
            } else {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    out
}

fn files(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            files(&p, ext, out);
        } else if p.extension().is_some_and(|x| x == ext) {
            out.push(p);
        }
    }
}

/// Every non-ASCII character in the literals of `files`, with the first
/// file it was seen in.
///
/// Characters the unmodified Inter 4.1 never had are left out, so the test
/// checks what the subset could have dropped: U+258F (left one-eighth
/// block, the caret in `fate_ui::feedback`) is drawn as egui's missing-glyph
/// box today, before and after the subset.
const NOT_IN_INTER: &[char] = &['\u{258F}'];

fn shown_chars(paths: &[PathBuf]) -> BTreeMap<char, String> {
    let root = root();
    let mut seen = BTreeMap::new();
    for p in paths {
        let src = std::fs::read_to_string(p).unwrap_or_default();
        for lit in literals(&src) {
            for c in lit
                .chars()
                .filter(|c| !c.is_ascii() && !c.is_control() && !NOT_IN_INTER.contains(c))
            {
                seen.entry(c)
                    .or_insert_with(|| p.strip_prefix(&root).unwrap_or(p).display().to_string());
            }
        }
    }
    seen
}

#[test]
fn the_fonts_keep_latin_1_latin_extended_a_and_the_ui_symbols() {
    // U+00AD (soft hyphen, never drawn) and U+0149 (deprecated) are not in
    // Inter 4.1 itself.
    let floor = (0x20u32..=0x7e)
        .chain(0xa0..=0x17f)
        .filter(|&c| c != 0xad && c != 0x149)
        .filter_map(char::from_u32)
        // Degree, micro, multiplication, middle dot, bullet, dashes,
        // ellipsis, minus, arrows.
        .chain([
            '°', 'µ', '×', '÷', '±', '·', '•', '–', '—', '…', '−', '←', '↑', '→', '↓', '↔',
        ])
        .collect::<Vec<_>>();
    let m = missing(&ctx(), floor);
    assert!(
        m.is_empty(),
        "the UI fonts lack characters they must keep:\n{}",
        report(&m, &BTreeMap::new())
    );
}

#[test]
fn the_fonts_cover_every_character_in_the_data_files() {
    let mut paths = Vec::new();
    files(&root().join("data"), "ron", &mut paths);
    assert!(paths.len() > 10, "found only {} data files", paths.len());
    let seen = shown_chars(&paths);
    let m = missing(&ctx(), seen.keys().copied().collect::<Vec<_>>());
    assert!(
        m.is_empty(),
        "text in data/ the UI fonts cannot draw:\n{}",
        report(&m, &seen)
    );
}

#[test]
fn the_fonts_cover_every_character_in_the_ui_source() {
    let mut paths = Vec::new();
    for c in ["ui", "client-web", "client-native", "game"] {
        files(&root().join("crates").join(c).join("src"), "rs", &mut paths);
    }
    assert!(paths.len() > 50, "found only {} source files", paths.len());
    let seen = shown_chars(&paths);
    let m = missing(&ctx(), seen.keys().copied().collect::<Vec<_>>());
    assert!(
        m.is_empty(),
        "string literals the UI fonts cannot draw:\n{}",
        report(&m, &seen)
    );
}

/// The check can fail: a Cyrillic letter, which the subset drops, is
/// reported missing (and the literal scanner skips comments).
#[test]
fn the_check_sees_a_dropped_script() {
    assert_eq!(missing(&ctx(), ['Ж']).len(), 2);
    let lits = literals("let a = \"x°\"; // \"Ж\"\n/* \"Ж\" */ let b = r#\"µ\"#; let c = '\"';");
    assert_eq!(
        lits,
        vec!["x°".to_string(), "µ".to_string(), "\"".to_string()]
    );
}
