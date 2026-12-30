//! `fate-tools pak`, also built on its own as `fate-pak`, so the packaging
//! jobs need not compile the rest of `fate-tools`.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};

use crate::{Codec, build};

/// The arguments of [`run`].
pub const USAGE: &str = "pak <out-dir> [--volume-kib <N>] [--sim <dir>] [--root <repo>] [--list]";

/// Builds `<out-dir>/fate.pak` from the streamed assets.
///
/// `--volume-kib N` splits the data into content-hashed volumes of about N
/// KiB beside it (the web build). `--sim <dir>` adds the sim's geometry-only
/// models from that folder as `assets/sim/…` (the web build; native embeds
/// them). `--list` prints each entry.
pub fn run(args: Vec<String>) -> Result<()> {
    let mut root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (mut out, mut sim, mut volume, mut list) = (None, None, None, false);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--root" => root = it.next().context("--root needs a path")?.into(),
            "--sim" => sim = Some(PathBuf::from(it.next().context("--sim needs a path")?)),
            "--volume-kib" => {
                let n: usize = it.next().context("--volume-kib needs a number")?.parse()?;
                volume = Some(n << 10);
            }
            "--list" => list = true,
            _ if out.is_none() && !a.starts_with('-') => out = Some(PathBuf::from(a)),
            _ => bail!("unknown argument {a}\nusage: {USAGE}"),
        }
    }
    let out = out.with_context(|| format!("usage: {USAGE}"))?;

    let (paths, missing) = build::streamed(&root)?;
    for p in &missing {
        eprintln!("skipped {p}: referenced in data/ but not in the repo yet");
    }
    let mut inputs = build::read_files(&root, &paths)?;
    if let Some(dir) = &sim {
        inputs.extend(build::read_tree(dir, "assets/sim")?);
    }
    let raw: usize = inputs.iter().map(|(_, b)| b.len()).sum();
    let built = build::build(inputs, volume, build::LEVEL)?;

    std::fs::create_dir_all(&out)?;
    // Volumes of an earlier build have other names: do not ship them too.
    for f in std::fs::read_dir(&out)? {
        let f = f?;
        let name = f.file_name().to_string_lossy().into_owned();
        if name.starts_with("fate-vol.") && name.ends_with(".pak") {
            std::fs::remove_file(f.path())?;
        }
    }
    for (name, bytes) in &built.volumes {
        std::fs::write(out.join(name), bytes)?;
    }
    std::fs::write(out.join("fate.pak"), &built.pak)?;

    if list {
        for e in &built.index.entries {
            let codec = match e.codec {
                Codec::Raw => "raw",
                Codec::Zstd => "zstd",
            };
            println!(
                "{:>3} {codec:>4} {:>9} {:>9} {}",
                e.volume, e.raw, e.stored, e.path
            );
        }
    }
    let stored = built.pak.len() + built.volumes.iter().map(|(_, b)| b.len()).sum::<usize>();
    let mib = |n: usize| n as f64 / f64::from(1 << 20);
    println!(
        "packed {} files, {:.2} MB, into {}: {:.2} MB in {} file(s), largest {:.2} MB",
        built.index.entries.len(),
        mib(raw),
        out.join("fate.pak").display(),
        mib(stored),
        built.volumes.len() + 1,
        mib(built
            .volumes
            .iter()
            .map(|(_, b)| b.len())
            .chain([built.pak.len()])
            .max()
            .unwrap_or(0)),
    );
    Ok(())
}
