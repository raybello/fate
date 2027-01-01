// Shared by build.rs and the shader tests in src/lib.rs.

/// WGSL without `//` comments, indentation or blank lines. WGSL has no
/// string literals, so `//` always starts a comment; the shaders use no
/// block comments (a `/*` would be left as written).
fn strip_wgsl(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        if !code.is_empty() {
            out.push_str(code);
            out.push('\n');
        }
    }
    out
}
