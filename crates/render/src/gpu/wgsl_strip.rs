//! Smaller WGSL for the wasm32 build, used by `build.rs` (FATE-160, wasm
//! size): the engine's shaders lose their comments (about 11 KB of the
//! client's gzip) and the ported ones their indentation (about 20 KB).
//! Native builds keep the files verbatim, so shader errors there still point
//! at the source lines; unit tests check every web shader still validates.

/// `src` without `//` and (nested) `/* */` comments, line indentation,
/// trailing spaces and blank lines. WGSL has no string literals, so a `//`
/// or `/*` always starts a comment.
pub fn strip(src: &str) -> String {
    let b = src.as_bytes();
    let mut code = String::with_capacity(src.len());
    let (mut i, mut depth, mut from) = (0, 0u32, 0);
    while i < b.len() {
        if depth == 0 && b[i..].starts_with(b"//") {
            code.push_str(&src[from..i]);
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            from = i;
        } else if b[i..].starts_with(b"/*") {
            if depth == 0 {
                code.push_str(&src[from..i]);
            }
            depth += 1;
            i += 2;
        } else if depth > 0 && b[i..].starts_with(b"*/") {
            depth -= 1;
            i += 2;
            if depth == 0 {
                // A block comment separates tokens.
                code.push(' ');
                from = i;
            }
        } else {
            i += 1;
        }
    }
    if depth == 0 {
        code.push_str(&src[from..]);
    }
    trim_lines(&code)
}

/// `src` without line indentation, trailing spaces and blank lines, its
/// comments kept: for the ported library shaders, whose notices stay with
/// the code.
pub fn trim_lines(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    for line in src.lines().map(str::trim).filter(|l| !l.is_empty()) {
        out.push_str(line);
        out.push('\n');
    }
    out
}
