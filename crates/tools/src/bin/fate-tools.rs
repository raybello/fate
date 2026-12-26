//! `fate-tools`: developer commands.
//!
//! ```text
//! fate-tools docs-gen [--check] [--root <repo>]
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use fate_tools::docs_gen;

const USAGE: &str = "usage: fate-tools docs-gen [--check] [--root <repo>]";

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn run(args: Vec<String>) -> Result<ExitCode> {
    let mut it = args.into_iter();
    match it.next().as_deref() {
        Some("docs-gen") => {}
        Some("--version") => {
            println!("{}", fate_tools::version());
            return Ok(ExitCode::SUCCESS);
        }
        _ => bail!("{USAGE}"),
    }
    let mut check = false;
    // Default to the workspace this binary was built from.
    let mut root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--check" => check = true,
            "--root" => root = it.next().context("--root needs a path")?.into(),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }

    let files = docs_gen::generate(&root)?;
    if check {
        let stale = docs_gen::stale(&root, &files);
        if stale.is_empty() {
            println!("docs-gen: {} reference files are up to date", files.len());
            return Ok(ExitCode::SUCCESS);
        }
        for path in &stale {
            eprintln!("stale: {path}");
        }
        eprintln!("run `cargo run -p fate-tools -- docs-gen` and commit the result");
        return Ok(ExitCode::FAILURE);
    }
    let changed = docs_gen::write(&root, &files)?;
    for path in &changed {
        println!("wrote {path}");
    }
    println!("docs-gen: {} files, {} changed", files.len(), changed.len());
    Ok(ExitCode::SUCCESS)
}
