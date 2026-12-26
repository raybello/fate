//! `fate-sim-run`: the headless simulation runner (spec 06a §6).
//!
//! Exit codes: 0 success, 1 golden hash mismatch, 2 usage or I/O error.

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use fate_tools::replay::{self, Replay};
use fate_tools::runner::{self, Report, RunOptions};
use fate_tools::scenarios;

#[derive(Copy, Clone, Debug, ValueEnum)]
enum ReportKind {
    Text,
    Json,
}

/// Run a Fate scenario headless: record, replay, hash and check.
#[derive(Parser, Debug)]
#[command(name = "fate-sim-run", version)]
struct Cli {
    /// Scenario id (see --list). Optional with --replay.
    #[arg(long)]
    scenario: Option<String>,
    /// World seed.
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// Ticks to run (default: replay length, or the scenario's default).
    #[arg(long)]
    ticks: Option<u32>,
    /// Record the inputs to this .fatereplay file.
    #[arg(long, value_name = "OUT")]
    record: Option<PathBuf>,
    /// Play back this .fatereplay file instead of the scenario's script.
    #[arg(long, value_name = "IN")]
    replay: Option<PathBuf>,
    /// Hash interval in ticks.
    #[arg(long, default_value_t = 60)]
    hash_every: u32,
    /// Print a report on stdout.
    #[arg(long, value_enum)]
    report: Option<ReportKind>,
    /// Compare hashes against this .hashes file; exit 1 on mismatch.
    #[arg(long, value_name = "HASHES")]
    check: Option<PathBuf>,
    /// Write hashes. With no path, writes next to --replay (or --record) as `<name>.hashes`.
    #[arg(long, value_name = "HASHES", num_args = 0..=1)]
    write_hashes: Option<Option<PathBuf>>,
    /// Replay a client play-mode input log (`*.fateinputs.ron`, FATE-38) and
    /// check every hash it recorded; exit 1 on mismatch.
    #[arg(long, value_name = "LOG")]
    inputs: Option<PathBuf>,
    /// List scenarios and exit.
    #[arg(long)]
    list: bool,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    if cli.list {
        for (id, desc, _) in scenarios::registry() {
            println!("{id:<16} {desc}");
        }
        return Ok(ExitCode::SUCCESS);
    }
    let log = match &cli.inputs {
        Some(p) => {
            let text = fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?;
            Some(fate_core::InputLog::from_ron(&text).map_err(anyhow::Error::msg)?)
        }
        None => None,
    };
    if cli.scenario.is_none() && cli.replay.is_none() && log.is_none() {
        bail!("give --scenario <id>, --replay <file> or --inputs <log> (see --list)");
    }
    let replay = match (&cli.replay, &log) {
        (None, Some(l)) => Some(replay::from_input_log(l)),
        _ => match &cli.replay {
            Some(p) => {
                let bytes = fs::read(p).with_context(|| format!("reading {}", p.display()))?;
                Some(
                    Replay::from_bytes(&bytes)
                        .with_context(|| format!("decoding {}", p.display()))?,
                )
            }
            None => None,
        },
    };

    let out = runner::run(RunOptions {
        scenario: cli.scenario.clone(),
        seed: cli.seed,
        ticks: cli.ticks,
        hash_every: cli.hash_every,
        replay,
        record: cli.record.is_some(),
    })?;

    if let Some(l) = &log {
        let expected: Vec<replay::HashLine> = l
            .hashes
            .iter()
            .map(|(tick, hash)| replay::HashLine {
                tick: *tick,
                hash: *hash,
            })
            .collect();
        match replay::first_divergence(&expected, &out.hashes) {
            Some(d) => {
                eprintln!("input log diverged: {d:?}");
                return Ok(ExitCode::FAILURE);
            }
            None => eprintln!(
                "input log ok: {} ticks, {} hashes match the client's",
                l.ticks,
                expected.len()
            ),
        }
    }

    if let (Some(path), Some(rec)) = (&cli.record, &out.recording) {
        fs::write(path, rec.to_bytes()?).with_context(|| format!("writing {}", path.display()))?;
        eprintln!("recorded {} ({} frames)", path.display(), rec.frames.len());
    }

    if let Some(dest) = &cli.write_hashes {
        let path = match dest {
            Some(p) => p.clone(),
            None => cli
                .replay
                .as_ref()
                .or(cli.record.as_ref())
                .map(|p| p.with_extension("hashes"))
                .context("--write-hashes without a path needs --replay or --record")?,
        };
        fs::write(&path, replay::format_hashes(&out.hashes))
            .with_context(|| format!("writing {}", path.display()))?;
        eprintln!("wrote {} ({} hashes)", path.display(), out.hashes.len());
    }

    let mut code = ExitCode::SUCCESS;
    let check = match &cli.check {
        Some(path) => {
            let text =
                fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
            let expected = replay::parse_hashes(&text).map_err(anyhow::Error::msg)?;
            let div = replay::first_divergence(&expected, &out.hashes);
            if let Some((tick, want, got)) = div {
                let show =
                    |h: Option<u64>| h.map_or("(missing)".to_string(), |h| format!("{h:016x}"));
                eprintln!(
                    "GOLDEN MISMATCH: {} diverges at tick {tick}: expected {}, got {}.",
                    path.display(),
                    show(want),
                    show(got)
                );
                eprintln!(
                    "Changing golden hashes needs owner review. If the change is intended, regenerate with\n  fate-sim-run --replay <file>.fatereplay --write-hashes\nand add the needs-owner label to the Plane item and the PR."
                );
                code = ExitCode::from(1);
            } else {
                eprintln!("golden ok: {} ({} hashes)", path.display(), expected.len());
            }
            Some(div.map(|d| d.0))
        }
        None => None,
    };

    match cli.report {
        Some(ReportKind::Json) => println!(
            "{}",
            serde_json::to_string_pretty(&Report::new(&out, check))?
        ),
        Some(ReportKind::Text) => print!("{}", Report::new(&out, check).text()),
        None => {}
    }
    Ok(code)
}
