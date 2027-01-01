//! `fate-tools`: developer commands.
//!
//! ```text
//! fate-tools docs-gen [--check] [--root <repo>]
//! fate-tools asset-check <file.glb> <manifest.ron> [--budgets <asset_budgets.ron>]
//! fate-tools credits-check [--root <repo>]
//! fate-tools asset-check --all [--root <repo>] [--budgets <asset_budgets.ron>]
//! fate-tools vfx-capture <id>... | --all   (needs a GPU; runs fate-client-native)
//! fate-tools cutscene-preview <id> [--at <s>] [--screenshot <png>]   (FATE-37)
//! fate-tools mission-capture [--out <dir>]   (FATE-37; Mission 1 GIFs and stills)
//! fate-tools balance loot --table <source> [--runs N] [--pity] [--score S]   (FATE-44)
//! fate-tools balance craft --archetype <id> [--rarity <tier>]   (FATE-45)
//! fate-tools admin audit --account <N> [--since <ms>] | revert --request-id <R> | dupe-scan
//!            --url <server> --db <database> --token <publisher token>   (FATE-48)
//! fate-tools pak <out-dir> [--volume-kib <N>] [--sim <dir>] [--root <repo>] [--list]   (FATE-65)
//! fate-tools perf-check <report.json>... <perf-budgets.toml> [--wasm <file.wasm>]
//!            [--docs-build-s <s>] [--baseline <perf-result.json>] [--out <perf-result.json>]
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use fate_tools::{asset_check, docs_gen, perf};

const USAGE: &str = "usage: fate-tools docs-gen [--check] [--root <repo>]\n       fate-tools credits-check [--root <repo>]\n       fate-tools credits-gen [--root <repo>]\n       fate-tools vfx-capture <id>... | --all\n       fate-tools cutscene-preview <id> [--at <s>] [--screenshot <png>]\n       fate-tools mission-capture [--out <dir>]\n       fate-tools icon-import [--src <dir>]\n       fate-tools visual-check <frames-dir> [--refs <dir>] [--diffs <dir>]\n       fate-tools budget-check <json> <perf-budgets.toml> <section.key>[=field]...\n       fate-tools asset-check <file.glb> <manifest.ron> [--budgets <asset_budgets.ron>]\n       fate-tools asset-check --all [--root <repo>] [--budgets <asset_budgets.ron>] [--pak-sizes]\n       fate-tools mesh-opt (--all | <file.glb>...) [--root <repo>] [--budgets <asset_budgets.ron>]\n       fate-tools perf-check <report.json>... <perf-budgets.toml> [--wasm <file>] [--docs-build-s <s>] [--mesh-json <json>] [--mesh-wasm-json <json>] [--dig-json <json>] [--gen-json <json>] [--cargo-json <json>] [--hollow-json <json>] [--abilities-json <json>] [--fleet30-json <json>]... [--brawl30-json <json>]... [--projectiles-json <json>] [--garage-json <json>] [--water-json <json>] [--calib-json <json>] [--baseline <json>] [--out <json>]\n       fate-tools pak <out-dir> [--volume-kib <N>] [--sim <dir>] [--root <repo>] [--list]\n       fate-tools calibrate [--out <json>]\n       fate-tools balance loot --table <source> [--runs N] [--pity] [--score S]\n       fate-tools balance craft --archetype <id> [--rarity <tier>]\n       fate-tools admin (audit --account <N> [--since <ms>] | revert --request-id <R> | dupe-scan | register-server --server-id <N> --role activity|world|orchestrator --key <file> | allow-issuer --issuer <url> (--audience <client id>)... [--refuse]) --url <server> --db <database> --token <token>\n       fate-tools admin replay-report <report.bin>... --url <server> --db <database>\n       fate-tools orchestrator --server-id <N> --key <file> --activity-server-id <N> [--report-key <file> --spool <dir>] --host <address> --url <server> --db <database> [--cert <pem> --cert-key <pem>] [--server-bin <path>] [--min-players <N>]\n       fate-tools dev-match [--lobby <addr>] [--rival <activity>] [--server-bin <path>] [--dir <dir>]\n       fate-tools replay verify <match.fatereplay>";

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
        Some("perf-check") => return perf_check(it.collect()),
        Some("calibrate") => return calibrate(it.collect()),
        Some("asset-check") => return asset_check_cmd(it.collect()),
        Some("mesh-opt") => return mesh_opt_cmd(it.collect()),
        Some("credits-check") => return credits_check_cmd(it.collect()),
        Some("credits-gen") => return credits_gen_cmd(it.collect()),
        Some("vfx-capture") => return vfx_capture(it.collect()),
        Some("cutscene-preview") => return cutscene_preview(it.collect()),
        Some("mission-capture") => return mission_capture(it.collect()),
        Some("icon-import") => return icon_import(it.collect()),
        Some("visual-check") => return visual_check(it.collect()),
        Some("budget-check") => return budget_check(it.collect()),
        Some("balance") => return balance(it.collect()),
        Some("admin") => return admin(it.collect()),
        Some("orchestrator") => return orchestrator(it.collect()),
        Some("pak") => return fate_pak::cli::run(it.collect()).map(|()| ExitCode::SUCCESS),
        Some("replay") => return replay_cmd(it.collect()),
        Some("dev-match") => return dev_match(it.collect()),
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
    // Binary outputs: the icon contact sheets.
    let sheets = fate_tools::icons::sheets(&root)?;
    if check {
        let mut stale = docs_gen::stale(&root, &files);
        for (path, bytes) in &sheets {
            if std::fs::read(root.join(path)).ok().as_deref() != Some(bytes.as_slice()) {
                stale.push(path.clone());
            }
        }
        if stale.is_empty() {
            let n = files
                .iter()
                .filter(|f| docs_gen::committed(&f.path))
                .count();
            println!(
                "docs-gen: {} committed generated files are up to date ({} reference snippets are generated by the docs build)",
                n + sheets.len(),
                files.len() - n
            );
            return Ok(ExitCode::SUCCESS);
        }
        for path in &stale {
            eprintln!("stale: {path}");
        }
        eprintln!("run `cargo run -p fate-tools -- docs-gen` and commit the result");
        return Ok(ExitCode::FAILURE);
    }
    let mut changed = docs_gen::write(&root, &files)?;
    for (path, bytes) in &sheets {
        let full = root.join(path);
        if std::fs::read(&full).ok().as_deref() != Some(bytes.as_slice()) {
            if let Some(dir) = full.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&full, bytes).with_context(|| format!("writing {path}"))?;
            changed.push(path.clone());
        }
    }
    for path in &changed {
        println!("wrote {path}");
    }
    println!(
        "docs-gen: {} files, {} changed",
        files.len() + sheets.len(),
        changed.len()
    );
    Ok(ExitCode::SUCCESS)
}

/// Number `key` from a JSON file written by a benchmark.
fn json_f64(path: &str, key: &str) -> Result<f64> {
    let v: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(path).with_context(|| format!("reading {path}"))?,
    )
    .with_context(|| format!("parsing {path}"))?;
    v[key]
        .as_f64()
        .with_context(|| format!("{path} has no {key}"))
}

/// `fate-tools budget-check <json> <perf-budgets.toml> <section.key>[=field]...`
/// (FATE-137): checks numbers a job measured outside the perf job (the
/// visual job's water GPU time on lavapipe) against `perf-budgets.toml`, with
/// the same tolerance and `enforce` rule as `perf-check`. `field` is the JSON
/// key, by default the budget's key. Writes a table to the job summary;
/// fails only on an enforced budget exceeded beyond the tolerance.
fn budget_check(args: Vec<String>) -> Result<ExitCode> {
    let mut it = args.into_iter();
    let json = it.next().context("budget-check needs the JSON file")?;
    let toml = it.next().context("budget-check needs perf-budgets.toml")?;
    let keys: Vec<String> = it.collect();
    if keys.is_empty() {
        bail!("budget-check needs at least one section.key\n{USAGE}");
    }
    let b = perf::Budgets::parse(
        &std::fs::read_to_string(&toml).with_context(|| format!("reading {toml}"))?,
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut table =
        String::from("| Budget | Measured | Budget | Status |\n| --- | --- | --- | --- |\n");
    let mut failed = false;
    for k in &keys {
        let (path, field) = k
            .split_once('=')
            .unwrap_or((k, k.rsplit('.').next().unwrap_or(k)));
        let (section, key) = path
            .split_once('.')
            .with_context(|| format!("{path}: not section.key"))?;
        let (budget, enforce) = b
            .budget(section, key)
            .with_context(|| format!("no [{section}] {key} in {toml}"))?;
        let v = json_f64(&json, field)?;
        let over = v > budget * (1.0 + b.fail_over_pct / 100.0);
        let status = match (over, enforce) {
            (false, _) => "ok",
            (true, true) => {
                failed = true;
                "FAIL"
            }
            (true, false) => "over (not enforced)",
        };
        table.push_str(&format!(
            "| `{section}.{key}` | {v:.3} | {budget} | {status} |\n"
        ));
    }
    print!("{table}");
    if let Ok(p) = std::env::var("GITHUB_STEP_SUMMARY") {
        use std::io::Write as _;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(p)?;
        writeln!(f, "{table}")?;
    }
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

/// `mesh_lod0_ms` from a `fate-world` mesh benchmark JSON file.
fn mesh_ms(path: &str) -> Result<f64> {
    json_f64(path, "mesh_lod0_ms")
}

/// `credits-check`: every asset is credited or in-house (FATE-96).
/// Writes `assets/CREDITS.md` from the row files (FATE-134), for reading
/// and packaging; it is not committed.
fn credits_gen_cmd(args: Vec<String>) -> Result<ExitCode> {
    let mut root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--root" => root = it.next().context("--root needs a path")?.into(),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    let text = fate_core::credits_files::assemble(&root).map_err(anyhow::Error::msg)?;
    std::fs::write(root.join("assets/CREDITS.md"), text).context("writing assets/CREDITS.md")?;
    println!("credits-gen: wrote assets/CREDITS.md");
    Ok(ExitCode::SUCCESS)
}

fn credits_check_cmd(args: Vec<String>) -> Result<ExitCode> {
    let mut root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--root" => root = it.next().context("--root needs a path")?.into(),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    let r = fate_tools::credits_check::check(&root).map_err(anyhow::Error::msg)?;
    for f in &r.uncovered {
        eprintln!(
            "  UNCREDITED {f}: add a <name>.credit.md row file beside it, or a glob to assets/ORIGINAL.md if it is in-house"
        );
    }
    for g in &r.stale {
        eprintln!("  STALE {g}: matches no file; fix or remove it");
    }
    for p in &r.policy {
        eprintln!("  POLICY {p}");
    }
    println!(
        "credits-check: {} files; rows cleared {}, prototype-only {}, replace-before-release {}",
        r.files, r.statuses.0, r.statuses.1, r.statuses.2
    );
    if r.passed() {
        println!("credits-check: pass");
        Ok(ExitCode::SUCCESS)
    } else {
        eprintln!(
            "credits-check: {} uncredited, {} stale, {} policy problems",
            r.uncovered.len(),
            r.stale.len(),
            r.policy.len()
        );
        Ok(ExitCode::FAILURE)
    }
}

fn asset_check_cmd(args: Vec<String>) -> Result<ExitCode> {
    let mut pos = Vec::new();
    let mut root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut budgets = None;
    let mut all = false;
    let mut pak_sizes = false;
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--pak-sizes" => pak_sizes = true,
            "--budgets" => {
                budgets = Some(PathBuf::from(it.next().context("--budgets needs a path")?))
            }
            "--root" => root = it.next().context("--root needs a path")?.into(),
            "--all" => all = true,
            other if other.starts_with("--") => bail!("unknown argument {other}\n{USAGE}"),
            _ => pos.push(a),
        }
    }
    let budgets = budgets.unwrap_or_else(|| root.join("data/asset_budgets.ron"));
    if all {
        let mut failed = 0;
        let reports = asset_check::check_all(&root, &budgets)?;
        for (name, report) in &reports {
            if !print_report(name, report) {
                failed += 1;
            }
        }
        println!(
            "asset-check --all: {} vehicles, {failed} failed",
            reports.len()
        );
        // The mesh review (FATE-127): every model has been through the flow.
        let text = std::fs::read_to_string(&budgets)?;
        let b = asset_check::parse_budgets(&text, &budgets.display().to_string())?;
        let reviews = asset_check::check_meshes(&root, &b);
        let mut mesh_failed = 0;
        println!(
            "| Model | Triangles | Vertices | ACMR | MB | Meshes / hulls / anchors | LODs: triangles (deviation, mm) |"
        );
        println!("| --- | --- | --- | --- | --- | --- | --- |");
        for (name, r) in &reviews {
            println!(
                "| {name} | {} -> {} | {} -> {} | {:.2} -> {:.2} | {:.2} | {} / {} / {} | {} |",
                r.triangles.0,
                r.triangles.1,
                r.vertices.0,
                r.vertices.1,
                r.acmr.0,
                r.acmr.1,
                r.bytes as f64 / 1_048_576.0,
                r.tree.0,
                r.tree.1,
                r.tree.2,
                lod_cells(&r.lods)
            );
            for f in &r.findings {
                eprintln!("  FAIL {name}: {f}");
            }
            if !r.findings.is_empty() {
                mesh_failed += 1;
            }
        }
        // Every streamed model is one the review saw, so has its chain.
        let unreviewed = asset_check::unreviewed_models(&root);
        for p in &unreviewed {
            eprintln!(
                "  FAIL {p}: a model outside the model folders ({}), so with no class and no LOD chain",
                asset_check::MODEL_DIRS.map(|(d, _)| d).join(", ")
            );
        }
        mesh_failed += unreviewed.len();
        print_mesh_totals(&root, &reviews, pak_sizes)?;
        println!(
            "asset-check --all: {} models through the mesh flow, {mesh_failed} failed",
            reviews.len()
        );
        failed += mesh_failed;
        return Ok(if failed == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }
    let [glb, manifest] = pos.as_slice() else {
        bail!("{USAGE}");
    };
    let report = asset_check::check_files(glb.as_ref(), manifest.as_ref(), &budgets)?;
    Ok(if print_report(glb, &report) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// `fate-tools mesh-opt (--all | <file.glb>...)`: the mesh optimisation
/// step of the import flow (FATE-127), in place.
fn mesh_opt_cmd(args: Vec<String>) -> Result<ExitCode> {
    let mut files = Vec::new();
    let mut root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut budgets = None;
    let mut all = false;
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--budgets" => {
                budgets = Some(PathBuf::from(it.next().context("--budgets needs a path")?))
            }
            "--root" => root = it.next().context("--root needs a path")?.into(),
            "--all" => all = true,
            other if other.starts_with("--") => bail!("unknown argument {other}\n{USAGE}"),
            _ => files.push(PathBuf::from(a)),
        }
    }
    let budgets = budgets.unwrap_or_else(|| root.join("data/asset_budgets.ron"));
    let text = std::fs::read_to_string(&budgets)?;
    let b = asset_check::parse_budgets(&text, &budgets.display().to_string())?;
    let mut jobs: Vec<(PathBuf, &str)> = if all {
        asset_check::model_files(&root)
    } else {
        Vec::new()
    };
    for f in files {
        let class = asset_check::MODEL_DIRS
            .iter()
            .find(|(d, _)| f.to_string_lossy().contains(d))
            .map_or("prop", |(_, c)| c);
        jobs.push((f, class));
    }
    if jobs.is_empty() {
        bail!("{USAGE}");
    }
    let lods = fate_core::lods::ModelLods::builtin();
    println!(
        "| Model | Triangles | Vertices | ACMR | Vertex bytes | File bytes | LODs: triangles (deviation, mm) |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- |");
    // Each model on its own, a few at a time, reported in order.
    let run = |(glb, class): &(PathBuf, &str)| {
        let budget = b.for_model(glb, class).max_triangles as u64;
        let fit = b.model(glb).map(|m| m.error_m);
        // The class's levels, and a structure's far version (FATE-128).
        let steps = lods.steps(&glb.to_string_lossy());
        fate_tools::mesh_opt::optimise_file(glb, Some(budget), fit, &b.mesh_opt, &steps, lods)
    };
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::Mutex::new(std::collections::BTreeMap::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(job) = jobs.get(i) else { break };
                    let r = run(job);
                    done.lock().expect("results").insert(i, r);
                }
            });
        }
    });
    let done = done.into_inner().expect("results");
    for ((glb, _), s) in jobs.iter().zip(done.into_values()) {
        let s = s.map_err(|e| anyhow::anyhow!(e))?;
        let (t, v, a) = (s.tris(), s.verts(), s.acmr());
        let vb = s.prims.iter().fold((0, 0), |x, p| {
            (x.0 + p.vertex_bytes.0, x.1 + p.vertex_bytes.1)
        });
        println!(
            "| {} | {} -> {} | {} -> {} | {:.2} -> {:.2} | {} -> {} | {} -> {} | {} |",
            glb.strip_prefix(&root).unwrap_or(glb).display(),
            t.0,
            t.1,
            v.0,
            v.1,
            a.0,
            a.1,
            vb.0,
            vb.1,
            s.bytes.0,
            s.bytes.1,
            lod_cells(&s.lods)
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// Each coarser level's triangles and deviation.
/// The review's totals: triangles at each level and download size with
/// and without the LOD chains; with `pak` also as packed in fate.pak
/// (zstd at the release level, which takes a while).
fn print_mesh_totals(
    root: &std::path::Path,
    reviews: &[(String, asset_check::MeshReview)],
    pak: bool,
) -> Result<()> {
    let t = asset_check::mesh_totals(reviews);
    let mb = |b: u64| b as f64 / 1_048_576.0;
    let pct = |a: u64, b: u64| (b as f64 / a.max(1) as f64 - 1.0) * 100.0;
    println!();
    println!("Totals over {} models:", t.models);
    println!(
        "- triangles, full level: {} imported, {} after the flow",
        t.triangles.0, t.triangles.1
    );
    let levels: Vec<String> = t
        .levels
        .iter()
        .enumerate()
        .map(|(i, n)| {
            format!(
                "{} {n} ({:.0} %)",
                match i {
                    0 => "full".to_string(),
                    // Past the class's three: far versions, and the
                    // models with levels of their own (the yard's six).
                    i if i > 3 => format!("LOD{i} (far versions and own levels)"),
                    i => format!("LOD{i}"),
                },
                *n as f64 / t.levels[0].max(1) as f64 * 100.0
            )
        })
        .collect();
    println!("- triangles by level: {}", levels.join(", "));
    println!(
        "- glb bytes: {:.2} MB without LOD chains, {:.2} MB with ({:+.1} %)",
        mb(t.bytes.0),
        mb(t.bytes.1),
        pct(t.bytes.0, t.bytes.1)
    );
    if pak {
        let (mut without, mut with) = (0u64, 0u64);
        let packed = |path: &str, raw: Vec<u8>| -> Result<u64> {
            let b = fate_pak::build::build(
                vec![(path.to_string(), raw)],
                None,
                fate_pak::build::LEVEL,
            )?;
            Ok(b.index.entries.iter().map(|e| u64::from(e.stored)).sum())
        };
        let lods = fate_core::lods::ModelLods::builtin();
        for (name, _) in reviews {
            let bytes = std::fs::read(root.join(name))?;
            let bare = fate_tools::mesh_opt::add_lods(&bytes, &[], lods, 1.05)
                .map_err(anyhow::Error::msg)?;
            without += packed(name, bare)?;
            with += packed(name, bytes)?;
        }
        println!(
            "- download (fate.pak, zstd {}): {:.2} MB without LOD chains, {:.2} MB with ({:+.1} %)",
            fate_pak::build::LEVEL,
            mb(without),
            mb(with),
            pct(without, with)
        );
    }
    println!();
    Ok(())
}

fn lod_cells(lods: &[fate_tools::mesh_opt::LodStats]) -> String {
    lods.iter()
        .skip(1)
        .map(|l| format!("{} ({:.0})", l.triangles, l.deviation_m * 1e3))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Prints one report; true when it passed.
fn print_report(glb: &str, report: &asset_check::Report) -> bool {
    let m = &report.measured;
    println!(
        "asset-check {glb}: {} triangles, {} hulls (largest {} verts), {} anchors, textures <= {} px, {:.2} MB",
        m.triangles,
        m.hulls,
        m.max_hull_verts,
        m.anchors,
        m.max_texture_px,
        m.glb_bytes as f64 / 1_048_576.0
    );
    for f in &report.findings {
        eprintln!("  FAIL {f}");
    }
    if report.passed() {
        println!("asset-check: pass");
    } else {
        eprintln!("asset-check: {} problems", report.findings.len());
    }
    report.passed()
}

/// `fate-tools calibrate [--out <json>]`: the runner-speed kernel's time.
fn calibrate(args: Vec<String>) -> Result<ExitCode> {
    let mut out = None;
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => out = Some(it.next().context("--out needs a value")?),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    let c = fate_tools::calib::measure_ms();
    let json = format!(
        "{{\"calib_ms\": {:.3}, \"springs_ms\": {:.3}, \"grid_ms\": {:.3}, \"repeats\": {}, \"checksum\": {}}}\n",
        c.ms,
        c.springs_ms,
        c.grid_ms,
        fate_tools::calib::REPEATS,
        c.checksum
    );
    print!("{json}");
    if let Some(p) = out {
        std::fs::write(&p, json).with_context(|| format!("writing {p}"))?;
    }
    Ok(ExitCode::SUCCESS)
}

fn perf_check(args: Vec<String>) -> Result<ExitCode> {
    let mut pos = Vec::new();
    let mut extra = perf::Extra::default();
    let mut fleet30 = Vec::new();
    let mut brawl30 = Vec::new();
    let (mut cargo_pct, mut hollow_tick, mut hollow_nav) = (Vec::new(), Vec::new(), Vec::new());
    let (mut baseline, mut out) = (None, None);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let mut val = |name: &str| it.next().with_context(|| format!("{name} needs a value"));
        match a.as_str() {
            "--wasm" => {
                let path = val("--wasm")?;
                let bytes = std::fs::read(&path).with_context(|| format!("reading {path}"))?;
                extra.wasm_gz_mb = Some(gzip_len(&bytes)? as f64 / 1_048_576.0);
            }
            "--docs-build-s" => extra.docs_build_s = Some(val("--docs-build-s")?.parse()?),
            "--mesh-json" => extra.mesh_lod0_ms = Some(mesh_ms(&val("--mesh-json")?)?),
            "--mesh-wasm-json" => {
                extra.mesh_lod0_wasm_ms = Some(mesh_ms(&val("--mesh-wasm-json")?)?)
            }
            "--dig-json" => {
                let path = val("--dig-json")?;
                extra.collider_ms_max = Some(json_f64(&path, "collider_ms_max")?);
                extra.dig_spike_p99_ms = Some(json_f64(&path, "dig_spike_p99_ms")?);
                // Present when dig_bench ran with --realtime.
                extra.collider_wait_realtime_ms =
                    json_f64(&path, "collider_wait_realtime_ms_max").ok();
            }
            "--cargo-json" => {
                // Repeatable: a ratio of two sub-millisecond p50s, checked on
                // the median of the runs (FATE-131: one slow runner read 14.9 %).
                let path = val("--cargo-json")?;
                cargo_pct.push(json_f64(&path, "cargo_overhead_pct")?);
            }
            "--abilities-json" => {
                let path = val("--abilities-json")?;
                extra.abilities30_p99_ms = Some(json_f64(&path, "abilities30_p99_ms")?);
            }
            "--hollow-json" => {
                // Repeatable, like --cargo-json: the drones' cost is the
                // difference of two sub-millisecond means.
                let path = val("--hollow-json")?;
                hollow_tick.push(json_f64(&path, "hollow24_tick_ms")?);
                hollow_nav.push(json_f64(&path, "nav_tile_ms")?);
            }
            "--water-json" => {
                let path = val("--water-json")?;
                extra.water_mesh_ms = Some(json_f64(&path, "water_mesh_ms")?);
                extra.water_resident_chunks = Some(json_f64(&path, "water_draws")?);
            }
            "--garage-json" => {
                let path = val("--garage-json")?;
                extra.garage_open_ms = Some(json_f64(&path, "garage_open_ms")?);
                extra.garage_frame_ms = Some(json_f64(&path, "garage_frame_ms")?);
            }
            "--projectiles-json" => {
                let path = val("--projectiles-json")?;
                extra.projectiles500_p99_ms = Some(json_f64(&path, "projectiles500_p99_ms")?);
            }
            "--calib-json" => {
                let path = val("--calib-json")?;
                extra.calib_ms = Some(json_f64(&path, "calib_ms")?);
            }
            "--fleet30-json" => {
                // Repeatable: the budget is checked on the median p99.
                let path = val("--fleet30-json")?;
                fleet30.push(json_f64(&path, "p99_ms")?);
            }
            "--brawl30-json" => {
                // Repeatable, like the fleet's.
                let path = val("--brawl30-json")?;
                brawl30.push(json_f64(&path, "p99_ms")?);
            }
            "--gen-json" => {
                let path = val("--gen-json")?;
                extra.gen_chunk_ms = Some(json_f64(&path, "gen_chunk_ms")?);
                extra.spawn_region_s = Some(json_f64(&path, "spawn_region_s")?);
            }
            "--baseline" => baseline = Some(val("--baseline")?),
            "--out" => out = Some(val("--out")?),
            other if other.starts_with("--") => bail!("unknown argument {other}\n{USAGE}"),
            _ => pos.push(a),
        }
    }
    // One or more run reports of the same scenario, then the budgets: the
    // budget is checked on the median p99 of the runs.
    let Some((budgets_path, report_paths)) = pos.split_last() else {
        bail!("{USAGE}");
    };
    if report_paths.is_empty() {
        bail!("{USAGE}");
    }
    let mut runs = Vec::new();
    for p in report_paths {
        runs.push(
            serde_json::from_str::<perf::RunReport>(
                &std::fs::read_to_string(p).with_context(|| format!("reading {p}"))?,
            )
            .with_context(|| format!("parsing {p}"))?,
        );
    }
    let report = perf::merge_runs(&runs)?;
    extra.fleet30_p99_ms = perf::median(&fleet30);
    extra.cargo_overhead_pct = perf::median(&cargo_pct);
    extra.hollow24_tick_ms = perf::median(&hollow_tick);
    extra.nav_tile_ms = perf::median(&hollow_nav);
    extra.fleet30_runs = fleet30.len();
    extra.brawl30_p99_ms = perf::median(&brawl30);
    extra.brawl30_runs = brawl30.len();
    let budgets = perf::Budgets::parse(
        &std::fs::read_to_string(budgets_path)
            .with_context(|| format!("reading {budgets_path}"))?,
    )?;
    let base: Option<perf::PerfResult> = match &baseline {
        Some(p) => match std::fs::read_to_string(p) {
            Ok(t) => Some(serde_json::from_str(&t).with_context(|| format!("parsing {p}"))?),
            Err(_) => {
                eprintln!("no baseline at {p}; skipping regression check");
                None
            }
        },
        None => None,
    };

    let result = perf::collect(&report, extra, &budgets)?;
    let outcome = perf::check(&result, &budgets, base.as_ref());
    println!("{}", outcome.table);
    for a in &outcome.annotations {
        println!("{a}");
    }
    if let Ok(summary) = std::env::var("GITHUB_STEP_SUMMARY") {
        use std::io::Write as _;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(summary)?;
        writeln!(f, "{}", outcome.table)?;
    }
    if let Some(p) = out {
        std::fs::write(&p, serde_json::to_string_pretty(&result)?)
            .with_context(|| format!("writing {p}"))?;
    }
    Ok(if outcome.failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

/// Length of `bytes` after `gzip -9`, using the system gzip so the number
/// matches `scripts/ci/wasm-size.sh`.
fn gzip_len(bytes: &[u8]) -> Result<usize> {
    use std::io::Write as _;
    let mut child = std::process::Command::new("gzip")
        .args(["-9", "-c"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .context("running gzip")?;
    // Feed stdin from a thread so a large input can't deadlock on a full pipe.
    let mut stdin = child.stdin.take().context("gzip stdin")?;
    let input = bytes.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let out = child.wait_with_output()?;
    writer
        .join()
        .map_err(|_| anyhow::anyhow!("gzip writer panicked"))??;
    anyhow::ensure!(out.status.success(), "gzip failed");
    Ok(out.stdout.len())
}

/// `vfx-capture`: renders each effect's catalogue GIF, still and GPU cost
/// with `fate-client-native --vfx-capture` (this crate never links the
/// renderer), then stamps the capture with its source hash.
/// `icon-import [--src <dir>]`: imports the image worker's icons (default
/// source: the shared art folder next to the repository's checkout).
/// `visual-check`: compares `--visual-smoke` frames with `tests/visual/`
/// (FATE-37 follow-up) and fails on a wrong picture.
fn visual_check(args: Vec<String>) -> Result<ExitCode> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut frames: Option<PathBuf> = None;
    let mut refs = root.join("tests/visual");
    let mut diffs = PathBuf::from("visual-diffs");
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--refs" => refs = it.next().context("--refs needs a folder")?.into(),
            "--diffs" => diffs = it.next().context("--diffs needs a folder")?.into(),
            other if frames.is_none() && !other.starts_with("--") => frames = Some(other.into()),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    let frames = frames.context("visual-check needs the frames folder")?;
    let out = fate_tools::visual::check(&frames, &refs, &diffs).map_err(anyhow::Error::msg)?;
    let mut ok = true;
    for o in &out {
        match &o.result {
            Ok(c) => println!(
                "{} {}: {} of {} cells changed ({:.2} %, limit {:.2} %), worst {:.3}",
                if c.passes() { "pass" } else { "FAIL" },
                o.name,
                c.changed,
                c.cells,
                100.0 * c.changed_fraction(),
                100.0 * fate_tools::visual::MAX_CHANGED,
                c.worst
            ),
            Err(e) => println!("FAIL {}: {e}", o.name),
        }
        ok &= o.passes();
    }
    println!("diff images in {}", diffs.display());
    Ok(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn icon_import(args: Vec<String>) -> Result<ExitCode> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut src = PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join("Github/Fate-refs/generated-art/batch-01");
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--src" => src = it.next().context("--src needs a folder")?.into(),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    let rep = fate_tools::icons::import(&root, &src).map_err(anyhow::Error::msg)?;
    println!(
        "icon-import: {} imported from {}",
        rep.imported.len(),
        src.display()
    );
    if !rep.no_prompt.is_empty() {
        println!("  without a prompt file: {}", rep.no_prompt.join(", "));
    }
    if !rep.unknown.is_empty() {
        println!(
            "  not in data/icons.ron (skipped): {}",
            rep.unknown.join(", ")
        );
    }
    println!("  still to come: {}", rep.missing.len());
    println!("run `fate-tools docs-gen` for the contact sheets and the clients' icon table");
    Ok(ExitCode::SUCCESS)
}

fn vfx_capture(args: Vec<String>) -> Result<ExitCode> {
    use fate_tools::vfx_gen;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let presets = vfx_gen::presets(&root)?;
    let ids: Vec<String> = if args.iter().any(|a| a == "--all") {
        presets.iter().map(|p| p.id.clone()).collect()
    } else if args.is_empty() {
        bail!("{USAGE}")
    } else {
        args
    };
    let client = native_client(&root)?;
    let out = root.join(vfx_gen::ASSETS);
    for id in &ids {
        let p = presets
            .iter()
            .find(|p| &p.id == id)
            .with_context(|| format!("no data/vfx/{id}.ron"))?;
        let ok = std::process::Command::new(&client)
            .current_dir(&root)
            .args(["--vfx-capture", id, "--out"])
            .arg(&out)
            .status()?
            .success();
        if !ok {
            bail!("capturing {id} failed");
        }
        let path = out.join(format!("{id}.json"));
        let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
        v["source_hash"] = vfx_gen::source_hash(&root, p)?.into();
        std::fs::write(&path, serde_json::to_string_pretty(&v)? + "\n")?;
    }
    println!(
        "vfx-capture: {} captured; now run `fate-tools docs-gen`",
        ids.len()
    );
    Ok(ExitCode::SUCCESS)
}

/// Builds `fate-client-native` in this binary's profile and returns its path.
fn native_client(root: &std::path::Path) -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().context("no binary dir")?;
    let client = dir.join(format!(
        "fate-client-native{}",
        std::env::consts::EXE_SUFFIX
    ));
    let release = dir.ends_with("release");
    let mut build = std::process::Command::new(env!("CARGO"));
    build
        .current_dir(root)
        .args(["build", "-p", "fate-client-native"]);
    if release {
        build.arg("--release");
    }
    if !build.status()?.success() {
        bail!("building fate-client-native failed");
    }
    Ok(client)
}

/// `cutscene-preview <id> [--at <s>] [--screenshot <png>]` (FATE-37): opens
/// Mission 1 in the native client at the beat that plays timeline `id`,
/// frozen, with the timeline scrubbed: Left / Right step half a second,
/// Space plays and pauses, Home restarts. With `--screenshot`, renders the
/// moment `--at` and exits.
fn cutscene_preview(args: Vec<String>) -> Result<ExitCode> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut it = args.into_iter();
    let id = it.next().context(USAGE)?;
    let t = fate_game::cutscene::get(&id).with_context(|| {
        let known: Vec<&str> = fate_game::cutscene::library()
            .iter()
            .map(|t| t.id.as_str())
            .collect();
        format!("no data/cutscenes/{id}.ron; known: {}", known.join(", "))
    })?;
    let mut at = 0.0f32;
    let mut shot: Option<PathBuf> = None;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--at" => at = it.next().context("--at needs seconds")?.parse()?,
            "--screenshot" => shot = Some(it.next().context("--screenshot needs a file")?.into()),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    println!(
        "cutscene-preview {id}: {:.1} s, {} camera keys, {} events, {} subtitles",
        t.duration_s,
        t.cameras.len(),
        t.events.len(),
        t.subtitles.len()
    );
    let client = native_client(&root)?;
    let mut cmd = std::process::Command::new(&client);
    cmd.current_dir(&root).args([
        "--scene",
        "m1.first_host",
        "--cutscene",
        &id,
        "--cutscene-at",
        &at.to_string(),
    ]);
    if let Some(p) = &shot {
        // Time for the terrain around the anchor to mesh.
        cmd.arg("--screenshot").arg(p).args(["--frames", "120"]);
    }
    Ok(if cmd.status()?.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// `mission-capture [--out <dir>]` (FATE-37): the Mission 1 cutscene and
/// playthrough GIFs and the beat stills, headless (default
/// `docs/assets/missions`).
fn mission_capture(args: Vec<String>) -> Result<ExitCode> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut out = root.join("docs/assets/missions");
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => out = it.next().context("--out needs a folder")?.into(),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    let client = native_client(&root)?;
    let ok = std::process::Command::new(&client)
        .current_dir(&root)
        .arg("--mission-capture")
        .arg(&out)
        .status()?
        .success();
    Ok(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// `fate-tools balance loot --table <source> [--runs N] [--pity] [--score S]`.
fn balance(args: Vec<String>) -> Result<ExitCode> {
    let mut it = args.into_iter();
    match it.next().as_deref() {
        Some("loot") => {}
        Some("craft") => {
            let (mut archetype, mut rarity) = (String::new(), fate_meta::Rarity::Rare);
            let mut root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--archetype" => archetype = it.next().context("--archetype needs an id")?,
                    "--rarity" => {
                        rarity = ron::from_str(&it.next().context("--rarity needs a tier")?)?
                    }
                    "--root" => root = it.next().context("--root needs a path")?.into(),
                    other => bail!("unknown argument {other}\n{USAGE}"),
                }
            }
            if archetype.is_empty() {
                bail!("--archetype is required\n{USAGE}");
            }
            print!(
                "{}",
                fate_tools::balance::craft_cmd(&root, &archetype, rarity)
                    .map_err(anyhow::Error::msg)?
            );
            return Ok(ExitCode::SUCCESS);
        }
        _ => bail!("{USAGE}"),
    }
    let mut run = fate_tools::balance::LootRun {
        table: String::new(),
        runs: 100_000,
        pity: false,
        score: 0,
    };
    let mut root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    while let Some(a) = it.next() {
        match a.as_str() {
            "--table" => run.table = it.next().context("--table needs a source id")?,
            "--runs" => run.runs = it.next().context("--runs needs a number")?.parse()?,
            "--score" => run.score = it.next().context("--score needs a number")?.parse()?,
            "--pity" => run.pity = true,
            "--root" => root = it.next().context("--root needs a path")?.into(),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    if run.table.is_empty() {
        bail!("--table is required\n{USAGE}");
    }
    let report = fate_tools::balance::loot_cmd(&root, &run).map_err(anyhow::Error::msg)?;
    print!("{report}");
    Ok(ExitCode::SUCCESS)
}

/// `fate-tools replay verify <file>` (FATE-64): re-simulates a match replay
/// and compares its stored checkpoints; exits 1 at the first divergence,
/// naming its tick and the objects that differ.
fn replay_cmd(args: Vec<String>) -> Result<ExitCode> {
    use fate_tools::replay_check::{Verdict, verify};
    let [cmd, file] = args.as_slice() else {
        bail!("{USAGE}");
    };
    if cmd != "verify" {
        bail!("unknown replay command {cmd}\n{USAGE}");
    }
    let bytes = std::fs::read(file).with_context(|| format!("reading {file}"))?;
    let replay = fate_tools::replay::Replay::from_bytes(&bytes)?;
    if let Some(l) = &replay.match_log {
        println!(
            "match {} of {} ({}, seed {}): {} checkpoints, {} joins and leaves",
            l.match_id,
            l.activity,
            replay.header.scenario,
            replay.header.seed,
            l.checkpoints.len(),
            l.sessions.len()
        );
        if let Some(def) = fate_game::activity::find(&l.activity) {
            let now = fate_core::hash::state_hash(format!("{def:?}").as_bytes());
            if now != l.config_hash {
                println!(
                    "note: {} has changed since this match was recorded",
                    l.activity
                );
            }
        }
    }
    match verify(replay, &mut |_, _| {})? {
        Verdict::Clean { checkpoints, ticks } => {
            println!("ok: {checkpoints} checkpoints over {ticks} ticks match");
            Ok(ExitCode::SUCCESS)
        }
        Verdict::Diverged {
            tick,
            expected,
            actual,
            objects,
        } => {
            println!(
                "diverged at tick {tick}: state hash {expected:016x} stored, {actual:016x} now"
            );
            if objects.is_empty() {
                println!(
                    "  no replicated object differs: the difference is elsewhere in the state"
                );
            }
            let h = |x: Option<u64>| x.map_or("none".to_string(), |v| format!("{v:016x}"));
            for o in objects {
                println!(
                    "  net id {}: {} (stored {}, now {})",
                    o.net_id,
                    o.what,
                    h(o.expected),
                    h(o.actual)
                );
            }
            Ok(ExitCode::from(1))
        }
    }
}

/// The server key in `file`: 64 hexadecimal digits, the 32 secret bytes
/// (`openssl rand -hex 32 > key; chmod 600 key`).
fn server_key(
    server_id: u32,
    role: fate_meta::ServerRole,
    file: &std::path::Path,
) -> Result<fate_meta_spacetime::ServerKey> {
    let text = std::fs::read_to_string(file).with_context(|| file.display().to_string())?;
    let hex = text.trim();
    let mut secret = [0u8; 32];
    if hex.len() != 64 || !hex.is_ascii() {
        bail!("{} must hold 64 hexadecimal digits", file.display());
    }
    for (i, b) in secret.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16)
            .with_context(|| format!("{} must hold hexadecimal digits", file.display()))?;
    }
    Ok(fate_meta_spacetime::ServerKey::from_secret(
        server_id, role, secret,
    ))
}

/// `fate-tools admin replay-report` (FATE-61): sends spooled match reports
/// again. A report the store already has changes nothing (the match id is
/// its idempotency key), so sending one twice is safe. A delivered file is
/// removed.
fn replay_reports(store: &dyn fate_meta::MetaStore, files: &[PathBuf]) -> Result<ExitCode> {
    if files.is_empty() {
        bail!("replay-report needs a report file\n{USAGE}");
    }
    let mut failed = 0;
    for f in files {
        let bytes = std::fs::read(f).with_context(|| format!("reading {}", f.display()))?;
        let signed = fate_meta::SignedReport::from_bytes(&bytes)
            .map_err(|e| anyhow::anyhow!("{}: {e}", f.display()))?;
        let id = signed.report.match_id;
        match pollster::block_on(store.report_match_result(&signed.auth, signed.report)) {
            Ok(r) => {
                println!("match {id}: delivered, {} players", r.len());
                std::fs::remove_file(f).with_context(|| format!("removing {}", f.display()))?;
            }
            Err(e) => {
                println!("match {id}: {e}");
                failed += 1;
            }
        }
    }
    Ok(if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// `fate-tools orchestrator ...` (FATE-60): starts activity servers on this
/// machine for the players in the queue, until it is stopped.
fn orchestrator(args: Vec<String>) -> Result<ExitCode> {
    use fate_tools::orchestrator::{Orchestrator, ThisMachine, Tuning};
    let mut it = args.into_iter();
    let (mut server_id, mut key, mut host) = (None, None, None);
    let (mut url, mut db, mut activity_server_id) = (None, None, None);
    let (mut cert, mut cert_key) = (None, None);
    let (mut report_key, mut spool) = (None, None);
    let mut min_players = None;
    // Next to this binary by default.
    let mut binary = std::env::current_exe()?.with_file_name("fate-server-activity");
    while let Some(a) = it.next() {
        let mut value = || it.next().with_context(|| format!("{a} needs a value"));
        match a.as_str() {
            "--server-id" => server_id = Some(value()?.parse::<u32>()?),
            "--key" => key = Some(PathBuf::from(value()?)),
            "--activity-server-id" => activity_server_id = Some(value()?.parse::<u32>()?),
            "--host" => host = Some(value()?),
            "--cert" => cert = Some(PathBuf::from(value()?)),
            "--cert-key" => cert_key = Some(PathBuf::from(value()?)),
            "--report-key" => report_key = Some(PathBuf::from(value()?)),
            "--spool" => spool = Some(PathBuf::from(value()?)),
            "--url" => url = Some(value()?),
            "--db" => db = Some(value()?),
            "--server-bin" => binary = value()?.into(),
            "--min-players" => min_players = Some(value()?.parse::<usize>()?.max(1)),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let key = server_key(
        server_id.context("--server-id is required")?,
        fate_meta::ServerRole::Orchestrator,
        &key.context("--key is required")?,
    )?;
    let activity_server_id = activity_server_id.context("--activity-server-id is required")?;
    // Read here only to refuse a bad file now, not at the end of a match. The
    // servers get the file's path, never the key.
    let report = match (report_key, spool) {
        (Some(file), Some(spool)) => {
            server_key(activity_server_id, fate_meta::ServerRole::Activity, &file)?;
            Some((file, spool))
        }
        (None, None) => {
            tracing::warn!("no --report-key: the servers cannot sign their match reports");
            None
        }
        _ => bail!("--report-key and --spool go together"),
    };
    let (url, db) = (
        url.context("--url is required")?,
        db.context("--db is required")?,
    );
    let store = fate_meta_spacetime::SpacetimeStore::new(&url, &db);
    let tuning = Tuning::load().map_err(anyhow::Error::msg)?;
    let every = std::time::Duration::from_secs_f32(tuning.poll_s);
    // A playtest of 12 wants one match of 12, not one that starts at the
    // activity's own minimum and leaves the rest behind.
    let mut activities = fate_game::activity::library().to_vec();
    if let Some(n) = min_players {
        for a in &mut activities {
            a.min_players = n;
        }
    }
    let mut o = Orchestrator::new(
        &store,
        key,
        tuning,
        activities,
        vec![ThisMachine {
            binary,
            host: host.context("--host is required")?,
            tls: match (cert, cert_key) {
                (Some(c), Some(k)) => Some((c, k)),
                (None, None) => None,
                _ => bail!("--cert and --cert-key go together"),
            },
            server_id: activity_server_id,
            report,
            store: Some((url, db)),
        }],
    );
    let closed = pollster::block_on(o.recover()).map_err(anyhow::Error::msg)?;
    tracing::info!(closed, "orchestrator ready");
    loop {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis() as u64;
        if let Err(e) = pollster::block_on(o.poll(now)) {
            tracing::error!("{e}");
        }
        std::thread::sleep(every);
    }
}

/// `fate-tools dev-match ...` (FATE-60, FATE-61): the whole match loop on
/// this machine, for development: a memory store with the game's rules and
/// loot, its player calls on `--lobby` (127.0.0.1:7400) for the clients, the
/// orchestrator, the match reports delivered from the servers' spool, and a
/// rival that queues `--rival`'s activity whenever someone else does.
fn dev_match(args: Vec<String>) -> Result<ExitCode> {
    use fate_tools::dev_match::{DevMatch, Rival, now_ms, orchestrator_key, serve_lobby};
    use fate_tools::orchestrator::{Orchestrator, Tuning};
    let mut it = args.into_iter();
    let mut lobby: std::net::SocketAddr = "127.0.0.1:7400".parse()?;
    let mut rival = None;
    let mut dir = std::env::temp_dir().join(format!("fate-dev-match-{}", std::process::id()));
    let mut binary = std::env::current_exe()?.with_file_name("fate-server-activity");
    while let Some(a) = it.next() {
        let mut value = || it.next().with_context(|| format!("{a} needs a value"));
        match a.as_str() {
            "--lobby" => lobby = value()?.parse()?,
            "--rival" => rival = Some(value()?),
            "--dir" => dir = value()?.into(),
            "--server-bin" => binary = value()?.into(),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let mut dev = DevMatch::new(&dir)?;
    let at = serve_lobby(dev.store.clone(), lobby)?;
    let hash = fate_transport::native::hash_hex(&dev.cert_hash);
    eprintln!("dev match: lobby on {at}, servers' certificate SHA-256 {hash}");
    eprintln!("  fate-client-native --menu --lobby {at} --join-hash {hash} --join-token <name>");
    let tuning = Tuning::load().map_err(anyhow::Error::msg)?;
    let machine = dev.machine(binary, "127.0.0.1");
    let store = dev.store.clone();
    let mut o = Orchestrator::new(
        &*store,
        orchestrator_key(),
        tuning,
        fate_game::activity::library().to_vec(),
        vec![machine],
    );
    let mut rival = match rival {
        Some(a) => Some(Rival::new(&dev, "Rival", &a).map_err(anyhow::Error::msg)?),
        None => None,
    };
    let mut last_poll = 0;
    loop {
        let now = now_ms();
        if now - last_poll >= 500 {
            last_poll = now;
            if let Err(e) = pollster::block_on(o.poll(now)) {
                tracing::error!("{e}");
            }
            for (id, r) in dev.deliver() {
                match r {
                    Ok(()) => tracing::info!(match_id = id, "match report delivered"),
                    Err(e) => tracing::error!(match_id = id, "match report refused: {e}"),
                }
            }
        }
        match &mut rival {
            Some(r) => {
                r.step(&dev);
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            None => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
}

/// `fate-tools admin ...` (FATE-48): the audit log, reverts and the dupe
/// scan, run as the database's publisher. `dupe-scan` exits 1 with a report
/// when an invariant fails, for the nightly job.
fn admin(args: Vec<String>) -> Result<ExitCode> {
    use fate_meta::MetaAdmin;
    let mut it = args.into_iter();
    let cmd = it.next().context(USAGE)?;
    let (mut url, mut db, mut token) =
        (None, None, std::env::var("FATE_SPACETIME_OWNER_TOKEN").ok());
    let (mut account, mut since, mut request) = (None, 0u64, None);
    let (mut server_id, mut role, mut key) = (None, None, None);
    let mut files = vec![];
    let (mut issuer, mut refuse) = (None::<String>, false);
    let mut audiences = vec![];
    while let Some(a) = it.next() {
        match a.as_str() {
            "--url" => url = it.next(),
            "--db" => db = it.next(),
            "--token" => token = it.next(),
            "--account" => {
                account = Some(it.next().context("--account needs an id")?.parse::<u64>()?)
            }
            "--since" => since = it.next().context("--since needs ms")?.parse()?,
            "--issuer" => issuer = it.next(),
            "--audience" => audiences.push(it.next().context("--audience needs a client id")?),
            "--refuse" => refuse = true,
            "--request-id" => {
                request = Some(
                    it.next()
                        .context("--request-id needs an id")?
                        .parse::<u128>()?,
                )
            }
            "--server-id" => {
                server_id = Some(
                    it.next()
                        .context("--server-id needs a number")?
                        .parse::<u32>()?,
                )
            }
            "--role" => {
                role = Some(match it.next().as_deref() {
                    Some("activity") => fate_meta::ServerRole::Activity,
                    Some("world") => fate_meta::ServerRole::World,
                    Some("orchestrator") => fate_meta::ServerRole::Orchestrator,
                    _ => bail!("--role is activity, world or orchestrator"),
                })
            }
            "--key" => key = it.next().map(PathBuf::from),
            f if cmd == "replay-report" && !f.starts_with("--") => files.push(PathBuf::from(f)),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    if cmd == "replay-report" {
        // A signed call: it needs no owner token.
        let store = fate_meta_spacetime::SpacetimeStore::new(
            url.context("--url is required")?,
            db.context("--db is required")?,
        );
        return replay_reports(&store, &files);
    }
    let store = fate_meta_spacetime::SpacetimeStore::new(
        url.context("--url is required")?,
        db.context("--db is required")?,
    )
    .with_service_token(token.context("--token (or FATE_SPACETIME_OWNER_TOKEN) is required")?);
    let show = |rows: &[fate_meta::AuditRow]| {
        for r in rows {
            println!(
                "{:>8} {:>13} actor {:>6} owner {:>6} req {:#034x}/{:<3} {:?} item {:?} material {:?} {:+} {}",
                r.id,
                r.at_ms,
                r.actor,
                r.owner,
                r.request_id,
                r.seq,
                r.kind,
                r.item,
                r.material,
                r.delta,
                r.note
            );
        }
    };
    match cmd.as_str() {
        "register-server" => {
            let key = server_key(
                server_id.context("--server-id is required")?,
                role.context("--role is required")?,
                &key.context("--key is required")?,
            )?;
            pollster::block_on(store.register_server(&key)).map_err(anyhow::Error::msg)?;
            println!("registered server {} as {:?}", key.server_id, key.role);
        }
        "allow-issuer" => {
            // The issuer, then each audience: a token counts only with its
            // issuer and one of its audiences allowed (FATE-99), the
            // provider's client ids of the game's applications.
            let issuer = issuer.context("--issuer is required")?;
            if audiences.is_empty() && !refuse {
                bail!("--audience is required: the client id of each of the game's applications");
            }
            let verb = if refuse { "refused" } else { "allowed" };
            for aud in &audiences {
                pollster::block_on(store.allow_issuer(&format!("{issuer}\n{aud}"), !refuse))
                    .map_err(anyhow::Error::msg)?;
                println!("{verb} {issuer} for {aud}");
            }
            if !refuse || audiences.is_empty() {
                pollster::block_on(store.allow_issuer(&issuer, !refuse))
                    .map_err(anyhow::Error::msg)?;
                println!("{verb} {issuer}");
            }
        }
        "audit" => {
            let rows =
                pollster::block_on(store.audit(account, since)).map_err(anyhow::Error::msg)?;
            show(&rows);
            println!("{} rows", rows.len());
        }
        "revert" => {
            let r = request.context("--request-id is required")?;
            let rows = pollster::block_on(store.revert(r)).map_err(anyhow::Error::msg)?;
            show(&rows);
            println!("reverted {r:#x}: {} compensating rows", rows.len());
        }
        "dupe-scan" => {
            let v = pollster::block_on(store.dupe_scan()).map_err(anyhow::Error::msg)?;
            if v.is_empty() {
                println!("dupe-scan: clean");
            } else {
                for x in &v {
                    eprintln!("violation: {x}");
                }
                eprintln!("dupe-scan: {} violations", v.len());
                return Ok(ExitCode::from(1));
            }
        }
        other => bail!("unknown admin command {other}\n{USAGE}"),
    }
    Ok(ExitCode::SUCCESS)
}
