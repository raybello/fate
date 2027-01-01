//! Building a pak: which files go in, and the bytes that come out. The same
//! inputs always give the same bytes.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

use crate::{Codec, Entry, HEAD_LEN, Index, MAGIC, VERSION, Volume};

/// The zstd level: the packs are built once per release and read many times.
pub const LEVEL: i32 = 19;

/// A file to pack: the path clients ask for, and its bytes.
pub type Input = (String, Vec<u8>);

/// A built pak.
pub struct Built {
    /// The pak: head and index, then the data when it is one file.
    pub pak: Vec<u8>,
    /// The volume files that go beside it.
    pub volumes: Vec<(String, Vec<u8>)>,
    /// The index, as a reader sees it.
    pub index: Index,
}

/// Packs `inputs`. With `volume_bytes`, entries fill volumes of about that
/// size in path order, a larger entry getting its own; without it, the data
/// follows the index in one file.
pub fn build(mut inputs: Vec<Input>, volume_bytes: Option<usize>, level: i32) -> Result<Built> {
    inputs.sort();
    let mut data: Vec<Vec<u8>> = vec![Vec::new()];
    let mut entries = Vec::new();
    for (path, raw) in &inputs {
        let packed = zstd::bulk::compress(raw, level).with_context(|| format!("packing {path}"))?;
        // Under 5% smaller is not worth unpacking in the browser.
        let (codec, stored) = if packed.len() * 20 <= raw.len() * 19 {
            (Codec::Zstd, &packed)
        } else {
            (Codec::Raw, raw)
        };
        let full = data.last().expect("one volume");
        if volume_bytes.is_some_and(|max| !full.is_empty() && full.len() + stored.len() > max) {
            data.push(Vec::new());
        }
        let volume = u16::try_from(data.len() - 1).context("too many volumes")?;
        let vol = data.last_mut().expect("one volume");
        entries.push(Entry {
            path: path.clone(),
            volume,
            codec,
            offset: vol.len() as u64,
            stored: u32::try_from(stored.len()).with_context(|| format!("{path} is too big"))?,
            raw: u32::try_from(raw.len()).with_context(|| format!("{path} is too big"))?,
            hash: xxhash_rust::xxh3::xxh3_64(raw),
        });
        vol.extend_from_slice(stored);
    }
    let volumes = data
        .iter()
        .map(|d| Volume {
            name: match volume_bytes {
                Some(_) => format!("fate-vol.{}.pak", content_hash(d)),
                None => String::new(),
            },
            size: d.len() as u64,
        })
        .collect();
    let mut pak = write_index(&volumes, &entries)?;
    let files = if volume_bytes.is_some() {
        volumes.iter().map(|v| v.name.clone()).zip(data).collect()
    } else {
        pak.append(&mut data[0]);
        Vec::new()
    };
    // Also catches a duplicate path.
    let index = Index::parse(&pak)?;
    Ok(Built {
        pak,
        volumes: files,
        index,
    })
}

/// The hash file names carry: 16 hex digits of xxh3-64.
pub fn content_hash(bytes: &[u8]) -> String {
    format!("{:016x}", xxhash_rust::xxh3::xxh3_64(bytes))
}

fn write_index(volumes: &Vec<Volume>, entries: &[Entry]) -> Result<Vec<u8>> {
    let mut b = Vec::new();
    b.extend(u16::try_from(volumes.len())?.to_le_bytes());
    for v in volumes {
        b.push(u8::try_from(v.name.len())?);
        b.extend(v.name.as_bytes());
        b.extend(v.size.to_le_bytes());
    }
    b.extend(u32::try_from(entries.len())?.to_le_bytes());
    for e in entries {
        b.extend(u16::try_from(e.path.len())?.to_le_bytes());
        b.extend(e.path.as_bytes());
        b.extend(e.volume.to_le_bytes());
        b.push(match e.codec {
            Codec::Raw => 0,
            Codec::Zstd => 1,
        });
        b.extend(e.offset.to_le_bytes());
        b.extend(e.stored.to_le_bytes());
        b.extend(e.raw.to_le_bytes());
        b.extend(e.hash.to_le_bytes());
    }
    let mut out = Vec::with_capacity(HEAD_LEN + b.len());
    out.extend(MAGIC);
    out.extend(VERSION.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out.extend(u32::try_from(b.len())?.to_le_bytes());
    out.extend(xxhash_rust::xxh3::xxh3_64(&b).to_le_bytes());
    out.append(&mut b);
    Ok(out)
}

/// The files the clients load on demand instead of compiling in (FATE-119),
/// as sorted repo paths, and the models `data/` names that are not in the
/// repo yet:
///
/// - every glb a file under `data/` references (`"assets/….glb"`), so a new
///   feature's models need no line here (FATE-134), and the impostor atlas
///   beside one (`<id>.impostor.ron` and its colour image, FATE-128);
/// - every UI image marked `stream: true` in `data/icons.ron`;
/// - the HUD's damage-silhouette masks (FATE-138);
/// - the meteor strike's baked textures (FATE-37) and every ported effect's
///   geometry (FATE-132).
pub fn streamed(root: &Path) -> Result<(Vec<String>, Vec<String>)> {
    let mut texts = Vec::new();
    read_texts(&root.join("data"), &mut texts)?;
    let models: BTreeSet<String> = texts.iter().flat_map(|t| glb_paths(t)).collect();
    let (mut files, missing): (Vec<_>, Vec<_>) =
        models.into_iter().partition(|p| root.join(p).is_file());
    ensure!(!files.is_empty(), "no models referenced under data/");
    // A model's impostor atlas beside it (FATE-128 noon perf): the
    // description and its colour image (the normal atlas is not drawn).
    let mut impostors = Vec::new();
    for glb in &files {
        let Some(stem) = glb.strip_suffix(".glb") else {
            continue;
        };
        let ron = format!("{stem}.impostor.ron");
        let Ok(text) = std::fs::read_to_string(root.join(&ron)) else {
            continue;
        };
        let colour = text
            .lines()
            .map(|l| l.split("//").next().unwrap_or(l).trim())
            .find_map(|l| {
                l.strip_prefix("colour:")?
                    .split('"')
                    .nth(1)
                    .map(str::to_owned)
            })
            .with_context(|| format!("{ron}: no colour"))?;
        let dir = stem.rsplit_once('/').map_or("", |(d, _)| d);
        impostors.push(format!("{dir}/{colour}"));
        impostors.push(ron);
    }
    files.extend(impostors);

    let icons = std::fs::read_to_string(root.join("data/icons.ron")).context("data/icons.ron")?;
    let code = icons.lines().map(|l| l.split("//").next().unwrap_or(l));
    for line in code.filter(|l| l.contains("stream: true")) {
        let id = line
            .split_once("id:")
            .and_then(|(_, r)| r.split('"').nth(1))
            .with_context(|| format!("no id in {line}"))?;
        files.push(format!("assets/ui/{id}.png"));
    }
    for (dir, prefix, suffix) in [
        ("assets/ui", "vehicle_topdown_", "_regions.png"),
        ("assets/vfx", "meteor-", ".png"),
        ("assets/vfx", "", ".vfxgeo"),
    ] {
        let before = files.len();
        for f in std::fs::read_dir(root.join(dir)).with_context(|| dir.to_string())? {
            let name = f?.file_name().to_string_lossy().into_owned();
            if name.starts_with(prefix) && name.ends_with(suffix) {
                files.push(format!("{dir}/{name}"));
            }
        }
        ensure!(files.len() > before, "no {dir}/{prefix}*{suffix}");
    }
    files.sort();
    files.dedup();
    Ok((files, missing))
}

/// Reads `paths` under `root`.
pub fn read_files(root: &Path, paths: &[String]) -> Result<Vec<Input>> {
    paths
        .iter()
        .map(|p| {
            let bytes = std::fs::read(root.join(p)).with_context(|| format!("reading {p}"))?;
            Ok((p.clone(), bytes))
        })
        .collect()
}

/// Every file under `dir`, as `<prefix>/<path in dir>`.
pub fn read_tree(dir: &Path, prefix: &str) -> Result<Vec<Input>> {
    walk(dir)?
        .into_iter()
        .map(|p| {
            let rel: Vec<_> = p
                .strip_prefix(dir)?
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect();
            Ok((format!("{prefix}/{}", rel.join("/")), std::fs::read(&p)?))
        })
        .collect()
}

fn walk(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).with_context(|| format!("listing {}", dir.display()))? {
        let e = e?;
        if e.file_type()?.is_dir() {
            out.extend(walk(&e.path())?);
        } else {
            out.push(e.path());
        }
    }
    Ok(out)
}

fn read_texts(dir: &Path, out: &mut Vec<String>) -> Result<()> {
    for p in walk(dir)? {
        // Anything that is not text names no models.
        out.extend(String::from_utf8(std::fs::read(&p)?).ok());
    }
    Ok(())
}

/// The quoted `assets/….glb` paths in `text`, without the `#node` some have.
fn glb_paths(text: &str) -> Vec<String> {
    text.split('"')
        .filter(|s| s.starts_with("assets/") && !s.contains('\n'))
        .filter_map(|s| Some(format!("{}.glb", s.rsplit_once(".glb")?.0)))
        .collect()
}
