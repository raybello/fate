//! `fate-tools perf-check`: compares a run report (and wasm and docs
//! measurements) against `perf-budgets.toml`, prints a table and fails on a
//! breach. See `docs/guides/ci.md`, "Performance budgets".

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

/// Errors reading budgets or reports.
#[derive(Debug, thiserror::Error)]
pub enum PerfError {
    /// The budgets file did not parse or lacks a key.
    #[error("perf-budgets.toml: {0}")]
    Budgets(String),
    /// The report did not parse.
    #[error("report: {0}")]
    Report(String),
}

/// The run report fields perf-check reads (a subset of `runner::Report`).
#[derive(Debug, Clone, Deserialize)]
pub struct RunReport {
    /// Scenario id.
    pub scenario: String,
    /// Ticks run.
    pub ticks: u32,
    /// 99th percentile step time, ms.
    pub p99_ms: f64,
    /// Peak RSS, MB.
    pub rss_mb: Option<f64>,
    /// Commit.
    #[serde(default)]
    pub git_sha: String,
    /// `os-arch`.
    #[serde(default)]
    pub platform: String,
    /// How many runs `p99_ms` is the median of (1 for one report).
    #[serde(skip, default = "one")]
    pub runs: usize,
}

fn one() -> usize {
    1
}

/// The median of `xs` (the mean of the middle two for an even count).
pub fn median(xs: &[f64]) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    let mut v = xs.to_vec();
    v.sort_by(f64::total_cmp);
    let n = v.len();
    Some(if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    })
}

/// Several runs of one scenario as one report: the median p99 and the
/// largest RSS. Shared CI runners put a tail spike in one run in a few; the
/// median of three drops it (FATE-37 perf noise).
pub fn merge_runs(reports: &[RunReport]) -> Result<RunReport, PerfError> {
    let first = reports
        .first()
        .ok_or_else(|| PerfError::Report("no run report".into()))?;
    if let Some(r) = reports.iter().find(|r| r.scenario != first.scenario) {
        return Err(PerfError::Report(format!(
            "runs of different scenarios: {} and {}",
            first.scenario, r.scenario
        )));
    }
    let p99: Vec<f64> = reports.iter().map(|r| r.p99_ms).collect();
    Ok(RunReport {
        p99_ms: median(&p99).unwrap_or(first.p99_ms),
        rss_mb: reports
            .iter()
            .filter_map(|r| r.rss_mb)
            .fold(None, |m: Option<f64>, x| Some(m.map_or(x, |m| m.max(x)))),
        runs: reports.len(),
        ..first.clone()
    })
}

/// " (median of N runs)" for more than one run.
fn runs_note(n: usize) -> String {
    if n > 1 {
        format!(", median of {n} runs")
    } else {
        String::new()
    }
}

/// Parsed budgets.
#[derive(Debug, Clone, PartialEq)]
pub struct Budgets {
    /// A budget fails only above `budget × (1 + fail_over_pct/100)`.
    pub fail_over_pct: f64,
    /// Warn when worse than the baseline by more than this percentage.
    pub warn_regression_pct: f64,
    table: toml::Table,
}

fn num(v: &toml::Value) -> Option<f64> {
    v.as_float().or_else(|| v.as_integer().map(|i| i as f64))
}

impl Budgets {
    /// Parses `perf-budgets.toml` text.
    pub fn parse(text: &str) -> Result<Self, PerfError> {
        let table: toml::Table = text
            .parse()
            .map_err(|e: toml::de::Error| PerfError::Budgets(e.to_string()))?;
        let mut b = Self {
            fail_over_pct: 15.0,
            warn_regression_pct: 10.0,
            table,
        };
        if let Some(v) = b.get("tolerance", "fail_over_pct") {
            b.fail_over_pct = v;
        }
        if let Some(v) = b.get("tolerance", "warn_regression_pct") {
            b.warn_regression_pct = v;
        }
        Ok(b)
    }

    /// A numeric budget `[section] key`, ignoring `enforce`.
    pub fn get(&self, section: &str, key: &str) -> Option<f64> {
        self.budget(section, key).map(|b| b.0)
    }

    /// A budget and whether it is enforced. The value is either a number
    /// (enforced) or an inline table `{ value = N, enforce = bool }`, where
    /// `enforce` defaults to true.
    pub fn budget(&self, section: &str, key: &str) -> Option<(f64, bool)> {
        let v = self.table.get(section)?.as_table()?.get(key)?;
        match v.as_table() {
            Some(t) => {
                let value = t.get("value").and_then(num)?;
                let enforce = t
                    .get("enforce")
                    .and_then(toml::Value::as_bool)
                    .unwrap_or(true);
                Some((value, enforce))
            }
            None => num(v).map(|n| (n, true)),
        }
    }

    /// The p99 budget key for a scenario: `bench.vehicles30` →
    /// `bench_vehicles30_p99_ms`.
    pub fn sim_key(scenario: &str) -> String {
        format!("{}_p99_ms", scenario.replace(['.', '-'], "_"))
    }
}

/// One checked metric.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Metric {
    /// Stable id, for example `sim.smoke_pickup1_p99_ms`.
    pub id: String,
    /// Human label.
    pub label: String,
    /// Unit.
    pub unit: String,
    /// Measured value.
    pub value: f64,
    /// Budget.
    pub budget: f64,
    /// Whether a breach fails the job. A non-enforced breach only warns.
    #[serde(default = "enforced")]
    pub enforce: bool,
    /// The value as measured, when `value` is normalised to the reference
    /// runner (the sim step times).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<f64>,
}

fn enforced() -> bool {
    true
}

/// Verdict for one metric.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// At or under budget.
    Ok,
    /// Over budget but within the noise tolerance.
    WithinTolerance,
    /// Over budget by more than the tolerance.
    Fail,
}

impl Metric {
    /// Value as a percentage of budget.
    pub fn pct_of_budget(&self) -> f64 {
        100.0 * self.value / self.budget
    }
    /// The verdict under a tolerance.
    pub fn verdict(&self, fail_over_pct: f64) -> Verdict {
        if self.value <= self.budget {
            Verdict::Ok
        } else if self.value <= self.budget * (1.0 + fail_over_pct / 100.0) {
            Verdict::WithinTolerance
        } else {
            Verdict::Fail
        }
    }
}

/// The stored result of one perf-check: kept as a CI artefact on main and used
/// as the next run's baseline.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PerfResult {
    /// Commit measured.
    pub git_sha: String,
    /// `os-arch` of the runner.
    pub platform: String,
    /// Scenario used for the step-time budget.
    pub scenario: String,
    /// Every metric checked.
    pub metrics: Vec<Metric>,
    /// The runner-speed kernel on this runner and on the reference one, ms,
    /// when calibrated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration: Option<(f64, f64)>,
}

/// Extra measurements from outside the run report.
#[derive(Debug, Clone, Copy, Default)]
pub struct Extra {
    /// gzip -9 size of the wasm, MB.
    pub wasm_gz_mb: Option<f64>,
    /// `mkdocs build --strict` wall time, s.
    pub docs_build_s: Option<f64>,
    /// Median LOD 0 chunk meshing time natively, ms (`cargo bench -p fate-world --bench mesh`).
    pub mesh_lod0_ms: Option<f64>,
    /// The same benchmark on wasm32 (WASI under Node), ms.
    pub mesh_lod0_wasm_ms: Option<f64>,
    /// Most collider work in one tick of `test.dig.drive`, ms
    /// (`cargo run -p fate-game --example dig_bench`).
    pub collider_ms_max: Option<f64>,
    /// p99 step time digging minus p99 without digging, same drive, ms.
    pub dig_spike_p99_ms: Option<f64>,
    /// Largest collider job wait when `test.dig.drive` runs at real time, ms.
    pub collider_wait_realtime_ms: Option<f64>,
    /// Median time to generate one LOD 0 chunk, ms.
    pub gen_chunk_ms: Option<f64>,
    /// Time to generate the 512 m spawn region on the job pool, s.
    pub spawn_region_s: Option<f64>,
    /// Step-time increase of 10 crates in the bed over an empty bed, %
    /// (`cargo run -p fate-game --example cargo_bench`).
    pub cargo_overhead_pct: Option<f64>,
    /// Step-time cost of 24 Hollow drones chasing a pickup, mean, ms
    /// (FATE-50; `cargo run -p fate-game --example hollow_bench`).
    pub hollow24_tick_ms: Option<f64>,
    /// Median time to build one nav-grid tile (a terrain chunk), ms.
    pub nav_tile_ms: Option<f64>,
    /// p99 time of the ability systems for 30 players, ms, the median of
    /// five runs (FATE-51; `cargo run -p fate-game --example ability_bench`).
    pub abilities30_p99_ms: Option<f64>,
    /// p99 step time of `bench.fleet30`, 30 mixed part-level vehicles, ms
    /// (FATE-109; a second `fate-sim-run` report): the median over
    /// `fleet30_runs` runs.
    pub fleet30_p99_ms: Option<f64>,
    /// How many `bench.fleet30` runs `fleet30_p99_ms` is the median of.
    pub fleet30_runs: usize,
    /// p99 step time of `bench.brawl30`, 30 bots fighting on the Scrapyard
    /// Brawl's yard, ms (FATE-62): the median over `brawl30_runs` runs.
    pub brawl30_p99_ms: Option<f64>,
    /// How many `bench.brawl30` runs `brawl30_p99_ms` is the median of.
    pub brawl30_runs: usize,
    /// p99 time of the projectile step with 500 rounds in flight, ms
    /// (FATE-49; `cargo run --release -p fate-game --example
    /// projectile_bench`, the median of five runs).
    pub projectiles500_p99_ms: Option<f64>,
    /// The runner-speed kernel's time on this runner, ms (`fate-tools
    /// calibrate`).
    pub calib_ms: Option<f64>,
    /// The garage screen opening with 20 vehicles and 500 items in store
    /// mode, ms, the median of three (FATE-98; `cargo run --release -p
    /// fate-client-web --example garage_open_bench`).
    pub garage_open_ms: Option<f64>,
    /// A frame with that garage screen open, ms (the same bench).
    pub garage_frame_ms: Option<f64>,
    /// Median time to build one chunk's water mesh, ms (FATE-137; `cargo
    /// run --release -p fate-world --example water_bench`).
    pub water_mesh_ms: Option<f64>,
    /// Chunks holding water around the ford (the same bench): an upper
    /// bound on a frame's water draws.
    pub water_resident_chunks: Option<f64>,
}

/// Collects every metric that has both a measurement and a budget.
pub fn collect(report: &RunReport, extra: Extra, b: &Budgets) -> Result<PerfResult, PerfError> {
    let key = Budgets::sim_key(&report.scenario);
    let (sim_budget, sim_enforce) = b.budget("sim", &key).ok_or_else(|| {
        PerfError::Budgets(format!("no [sim] {key} for scenario {}", report.scenario))
    })?;
    let mut metrics = vec![Metric {
        id: format!("sim.{key}"),
        label: format!(
            "{} p99 step ({} ticks{})",
            report.scenario,
            report.ticks,
            runs_note(report.runs)
        ),
        unit: "ms".into(),
        value: report.p99_ms,
        budget: sim_budget,
        enforce: sim_enforce,
        raw: None,
    }];
    let mut push =
        |id: &str, label: &str, unit: &str, value: Option<f64>, section: &str, k: &str| {
            if let (Some(value), Some((budget, enforce))) = (value, b.budget(section, k)) {
                metrics.push(Metric {
                    id: id.into(),
                    label: label.into(),
                    unit: unit.into(),
                    value,
                    budget,
                    enforce,
                    raw: None,
                });
            }
        };
    push(
        "web.wasm_gz_mb",
        "client-web wasm (gzip)",
        "MB",
        extra.wasm_gz_mb,
        "web",
        "wasm_gz_mb",
    );
    push(
        "mem.runner_rss_mb",
        "runner peak RSS",
        "MB",
        report.rss_mb,
        "mem",
        "runner_rss_mb",
    );
    push(
        "docs.build_s",
        "mkdocs build --strict",
        "s",
        extra.docs_build_s,
        "docs",
        "build_s",
    );
    push(
        "world.mesh_lod0_ms",
        "LOD 0 chunk meshing, native (median)",
        "ms",
        extra.mesh_lod0_ms,
        "world",
        "mesh_lod0_ms",
    );
    push(
        "world.mesh_lod0_wasm_ms",
        "LOD 0 chunk meshing, wasm32 (median)",
        "ms",
        extra.mesh_lod0_wasm_ms,
        "world",
        "mesh_lod0_wasm_ms",
    );
    push(
        "world.collider_ms_max",
        "terrain collider work per tick, max (test.dig.drive)",
        "ms",
        extra.collider_ms_max,
        "world",
        "collider_ms_max",
    );
    push(
        "world.dig_spike_p99_ms",
        "p99 step-time spike while digging, over baseline",
        "ms",
        extra.dig_spike_p99_ms,
        "world",
        "dig_spike_p99_ms",
    );
    push(
        "world.collider_wait_realtime_ms",
        "collider job wait at real time, max (test.dig.drive)",
        "ms",
        extra.collider_wait_realtime_ms,
        "world",
        "collider_wait_realtime_ms",
    );
    push(
        "world.gen_chunk_ms",
        "world generation per LOD 0 chunk (median)",
        "ms",
        extra.gen_chunk_ms,
        "world",
        "gen_chunk_ms",
    );
    push(
        "sim.cargo_overhead_pct",
        "10 crates in the bed over an empty bed, p50 step (test.cargo.offroad, median of 3)",
        "%",
        extra.cargo_overhead_pct,
        "sim",
        "cargo_overhead_pct",
    );
    push(
        "sim.hollow24_tick_ms",
        "24 Hollow drones chasing a pickup, step-time cost (bench.hollow24, median of 3)",
        "ms",
        extra.hollow24_tick_ms,
        "sim",
        "hollow24_tick_ms",
    );
    push(
        "sim.abilities30_p99_ms",
        "ability systems for 30 players, p99 per tick (bench.abilities30, median of 5)",
        "ms",
        extra.abilities30_p99_ms,
        "sim",
        "abilities30_p99_ms",
    );
    push(
        "sim.nav_tile_ms",
        "nav grid: one tile (terrain chunk) built, median",
        "ms",
        extra.nav_tile_ms,
        "sim",
        "nav_tile_ms",
    );
    let fleet30_label = format!(
        "bench.fleet30 p99 step (30 mixed part-level vehicles, 1,800 ticks{})",
        runs_note(extra.fleet30_runs)
    );
    push(
        "sim.bench_fleet30_p99_ms",
        &fleet30_label,
        "ms",
        extra.fleet30_p99_ms,
        "sim",
        "bench_fleet30_p99_ms",
    );
    let brawl30_label = format!(
        "bench.brawl30 p99 step (30 bots fighting on the Brawl yard, 1,800 ticks{})",
        runs_note(extra.brawl30_runs)
    );
    push(
        "sim.bench_brawl30_p99_ms",
        &brawl30_label,
        "ms",
        extra.brawl30_p99_ms,
        "sim",
        "bench_brawl30_p99_ms",
    );
    push(
        "world.water_mesh_ms",
        "water mesh of one chunk, median (water_bench)",
        "ms",
        extra.water_mesh_ms,
        "world",
        "water_mesh_ms",
    );
    push(
        "world.water_resident_chunks",
        "chunks holding water around the ford (upper bound on water draws)",
        "chunks",
        extra.water_resident_chunks,
        "world",
        "water_resident_chunks",
    );
    push(
        "ui.garage_open_ms",
        "garage screen open, 20 vehicles and 500 items, store mode (median of 3)",
        "ms",
        extra.garage_open_ms,
        "ui",
        "garage_open_ms",
    );
    push(
        "ui.garage_frame_ms",
        "a frame with the garage screen open, 20 vehicles and 500 items",
        "ms",
        extra.garage_frame_ms,
        "ui",
        "garage_frame_ms",
    );
    push(
        "sim.projectiles500_p99_ms",
        "projectile step, 500 rounds in flight, p99 (median of 5 runs)",
        "ms",
        extra.projectiles500_p99_ms,
        "sim",
        "projectiles500_p99_ms",
    );
    push(
        "world.spawn_region_s",
        "spawn region (512 m) generation on the pool",
        "s",
        extra.spawn_region_s,
        "world",
        "spawn_region_s",
    );
    // Runner speed (FATE-37): the step times scale by the reference
    // runner's kernel time over this one's, so the budgets are checked as if
    // on the reference runner. Ratios (the cargo overhead) need no scaling.
    let calibration = match (extra.calib_ms, b.get("calibration", "reference_ms")) {
        (Some(here), Some(reference)) if here > 0.0 => {
            let k = reference / here;
            for m in &mut metrics {
                if m.id.starts_with("sim.") && m.id.ends_with("_p99_ms") {
                    m.raw = Some(m.value);
                    m.value *= k;
                }
            }
            Some((here, reference))
        }
        _ => None,
    };
    Ok(PerfResult {
        git_sha: report.git_sha.clone(),
        platform: report.platform.clone(),
        scenario: report.scenario.clone(),
        metrics,
        calibration,
    })
}

/// Outcome of a check: the Markdown table, warning lines and whether it failed.
#[derive(Debug, Clone)]
pub struct Outcome {
    /// Markdown table for the job summary and stdout.
    pub table: String,
    /// GitHub annotation lines (`::warning::` / `::error::`).
    pub annotations: Vec<String>,
    /// True if any metric failed.
    pub failed: bool,
}

/// Checks a result against its budgets and an optional baseline.
pub fn check(result: &PerfResult, b: &Budgets, baseline: Option<&PerfResult>) -> Outcome {
    let mut table = format!(
        "### Performance budgets\n\nTolerance: fail above budget + {}%. Warn on a regression of more than {}% against main ({}).\n\n| Metric | Value | Budget | % of budget | vs main | Status |\n| --- | --- | --- | --- | --- | --- |\n",
        b.fail_over_pct,
        b.warn_regression_pct,
        baseline.map_or("no baseline yet".to_string(), |r| r
            .git_sha
            .chars()
            .take(12)
            .collect()),
    );
    if let Some((here, reference)) = result.calibration {
        let _ = writeln!(
            table,
            "\nRunner speed: the calibration kernel took {here:.1} ms against {reference:.1} ms on the reference runner, so the step times are scaled by {:.3} (raw values in brackets).\n",
            reference / here
        );
    }
    let mut annotations = Vec::new();
    let mut failed = false;
    for m in &result.metrics {
        let base = baseline.and_then(|r| r.metrics.iter().find(|x| x.id == m.id));
        let delta = base
            .filter(|x| x.value > 0.0)
            .map(|x| 100.0 * (m.value - x.value) / x.value);
        let verdict = m.verdict(b.fail_over_pct);
        let status = match (verdict, m.enforce) {
            (Verdict::Ok, true) => "✅ ok",
            (Verdict::Ok, false) => "✅ ok (not enforced)",
            (Verdict::WithinTolerance, true) => "⚠️ over, within tolerance",
            (Verdict::WithinTolerance, false) => "⚠️ over (not enforced)",
            (Verdict::Fail, true) => "❌ over budget",
            (Verdict::Fail, false) => "⚠️ over budget (not enforced)",
        };
        if verdict == Verdict::Fail {
            if m.enforce {
                failed = true;
                annotations.push(format!(
                    "::error::Perf budget exceeded: {} = {:.3} {} (budget {} {}, +{}% tolerance)",
                    m.label, m.value, m.unit, m.budget, m.unit, b.fail_over_pct
                ));
            } else {
                annotations.push(format!(
                    "::warning::Perf budget exceeded but not enforced: {} = {:.3} {} (budget {} {}). See the comment in perf-budgets.toml.",
                    m.label, m.value, m.unit, m.budget, m.unit
                ));
            }
        }
        if let Some(d) = delta.filter(|d| *d > b.warn_regression_pct) {
            annotations.push(format!(
                "::warning::Perf regression: {} is {:.1}% worse than main ({:.3} → {:.3} {})",
                m.label,
                d,
                base.map_or(0.0, |x| x.value),
                m.value,
                m.unit
            ));
        }
        let value = match m.raw {
            Some(raw) => format!("{:.3} {} (raw {:.3})", m.value, m.unit, raw),
            None => format!("{:.3} {}", m.value, m.unit),
        };
        let _ = writeln!(
            table,
            "| {} | {} | {} {} | {:.1}% | {} | {} |",
            m.label,
            value,
            m.budget,
            m.unit,
            m.pct_of_budget(),
            delta.map_or("—".to_string(), |d| format!("{d:+.1}%")),
            status
        );
    }
    Outcome {
        table,
        annotations,
        failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUDGETS: &str = include_str!("../../../perf-budgets.toml");

    fn report(scenario: &str, p99: f64, rss: f64) -> RunReport {
        RunReport {
            scenario: scenario.into(),
            ticks: 600,
            p99_ms: p99,
            rss_mb: Some(rss),
            git_sha: "abc".into(),
            platform: "linux-x86_64".into(),
            runs: 1,
        }
    }

    #[test]
    fn calibration_scales_the_step_times_and_keeps_the_raw_values() {
        let b = Budgets::parse(
            "[sim]\nbench_vehicles30_p99_ms = 8.0\nbench_fleet30_p99_ms = 8.0\nbench_brawl30_p99_ms = 16.7\ncargo_overhead_pct = 10.0\n[calibration]\nreference_ms = 100.0\n",
        )
        .unwrap();
        // A runner 1.5 times slower than the reference.
        let extra = Extra {
            fleet30_p99_ms: Some(9.0),
            fleet30_runs: 3,
            brawl30_p99_ms: Some(12.0),
            brawl30_runs: 5,
            cargo_overhead_pct: Some(5.0),
            calib_ms: Some(150.0),
            ..Default::default()
        };
        let r = collect(&report("bench.vehicles30", 6.0, 20.0), extra, &b).unwrap();
        let get = |id: &str| r.metrics.iter().find(|m| m.id == id).unwrap();
        let v = get("sim.bench_vehicles30_p99_ms");
        assert!((v.value - 4.0).abs() < 1e-9 && v.raw == Some(6.0));
        let f = get("sim.bench_fleet30_p99_ms");
        assert!((f.value - 6.0).abs() < 1e-9 && f.raw == Some(9.0));
        let w = get("sim.bench_brawl30_p99_ms");
        assert!((w.value - 8.0).abs() < 1e-9 && w.raw == Some(12.0));
        // A ratio is not scaled.
        assert_eq!(get("sim.cargo_overhead_pct").raw, None);
        assert_eq!(r.calibration, Some((150.0, 100.0)));
        assert!(check(&r, &b, None).table.contains("scaled by 0.667"));
    }

    #[test]
    fn the_ability_budget_is_scaled_like_the_step_times() {
        let b = Budgets::parse(BUDGETS).unwrap();
        let extra = Extra {
            abilities30_p99_ms: Some(0.06),
            calib_ms: Some(113.6),
            ..Default::default()
        };
        let r = collect(&report("bench.vehicles30", 6.0, 20.0), extra, &b).unwrap();
        let m = r
            .metrics
            .iter()
            .find(|m| m.id == "sim.abilities30_p99_ms")
            .unwrap();
        // A runner twice as slow as the reference: halved, raw kept.
        assert_eq!(m.raw, Some(0.06));
        assert!((m.value - 0.03).abs() < 1e-9, "{}", m.value);
    }

    #[test]
    fn the_hollow_budgets_are_checked_unscaled() {
        let b = Budgets::parse(BUDGETS).unwrap();
        let extra = Extra {
            hollow24_tick_ms: Some(0.7),
            nav_tile_ms: Some(0.1),
            calib_ms: Some(113.6),
            ..Default::default()
        };
        let r = collect(&report("bench.vehicles30", 6.0, 20.0), extra, &b).unwrap();
        let get = |id: &str| r.metrics.iter().find(|m| m.id == id).unwrap();
        assert_eq!(get("sim.hollow24_tick_ms").raw, None);
        assert_eq!(get("sim.hollow24_tick_ms").value, 0.7);
        assert_eq!(get("sim.nav_tile_ms").value, 0.1);
        // 0.7 ms is more than 15 % over the 0.5 ms budget.
        assert!(check(&r, &b, None).failed);
    }

    #[test]
    fn the_garage_budgets_are_checked_unscaled() {
        let b = Budgets::parse(BUDGETS).unwrap();
        assert_eq!(b.get("ui", "garage_open_ms"), Some(200.0));
        assert_eq!(b.get("ui", "garage_frame_ms"), Some(16.7));
        let extra = |open, frame| Extra {
            garage_open_ms: Some(open),
            garage_frame_ms: Some(frame),
            calib_ms: Some(113.6),
            ..Default::default()
        };
        let r = collect(&report("bench.vehicles30", 6.0, 20.0), extra(30.0, 0.1), &b).unwrap();
        let get = |id: &str| r.metrics.iter().find(|m| m.id == id).unwrap().clone();
        assert_eq!(get("ui.garage_open_ms").raw, None);
        assert_eq!(get("ui.garage_open_ms").value, 30.0);
        assert!(!check(&r, &b, None).failed);
        // The first build of this check: 432 ms to open, 426 ms a frame.
        let r = collect(
            &report("bench.vehicles30", 6.0, 20.0),
            extra(432.0, 426.0),
            &b,
        )
        .unwrap();
        assert!(check(&r, &b, None).failed);
    }

    #[test]
    fn the_water_budgets_parse_and_the_gpu_one_only_reports() {
        let b = Budgets::parse(BUDGETS).unwrap();
        assert_eq!(b.get("world", "water_mesh_ms"), Some(0.05));
        assert_eq!(b.get("world", "water_resident_chunks"), Some(300.0));
        // Measured on lavapipe in the visual job: not enforced until a stable
        // median exists (FATE-137).
        assert_eq!(b.budget("gpu", "water_ms_metal"), Some((1.0, true)));
        assert_eq!(b.budget("gpu", "water_ratio_lavapipe"), Some((1.2, false)));
        assert_eq!(b.budget("gpu", "water_draws"), Some((60.0, true)));
        let extra = Extra {
            water_mesh_ms: Some(0.006),
            water_resident_chunks: Some(222.0),
            calib_ms: Some(113.6),
            ..Default::default()
        };
        let r = collect(&report("bench.vehicles30", 6.0, 20.0), extra, &b).unwrap();
        let get = |id: &str| r.metrics.iter().find(|m| m.id == id).unwrap().clone();
        assert_eq!(get("world.water_mesh_ms").value, 0.006);
        assert_eq!(get("world.water_resident_chunks").value, 222.0);
        assert!(!check(&r, &b, None).failed);
    }

    #[test]
    fn the_median_of_runs_drops_one_spike() {
        assert_eq!(median(&[4.1, 6.9, 4.3]), Some(4.3));
        assert_eq!(median(&[4.0, 5.0]), Some(4.5));
        assert_eq!(median(&[]), None);
        let runs = [
            report("bench.fleet30", 4.9, 30.0),
            report("bench.fleet30", 7.4, 31.0),
            report("bench.fleet30", 5.1, 29.0),
        ];
        let m = merge_runs(&runs).unwrap();
        assert_eq!((m.p99_ms, m.rss_mb, m.runs), (5.1, Some(31.0), 3));
        let mixed = [
            report("bench.fleet30", 4.9, 30.0),
            report("smoke.drop", 1.0, 1.0),
        ];
        assert!(merge_runs(&mixed).is_err());
    }

    #[test]
    fn repo_budgets_parse_with_the_spec_values() {
        let b = Budgets::parse(BUDGETS).unwrap();
        assert_eq!(b.get("sim", "bench_vehicles30_p99_ms"), Some(8.0));
        // Below the spec's 20 MB ceiling, to catch regressions early (6.4
        // after FATE-132 part 2, the wasm diet; 6.8 since FATE-136 part 3a,
        // the solo store on the web, 6.9 since FATE-57, the netcode on the
        // web, 7.0 since FATE-57's client perf work, 7.2 since FATE-60, the
        // browser lobby, both owner-approved).
        assert_eq!(b.get("web", "wasm_gz_mb"), Some(7.2));
        assert_eq!(b.get("sim", "projectiles500_p99_ms"), Some(0.3));
        assert_eq!(b.get("mem", "runner_rss_mb"), Some(1024.0));
        assert_eq!(b.get("docs", "build_s"), Some(60.0));
        assert_eq!(b.get("world", "mesh_lod0_ms"), Some(1.0));
        assert_eq!(b.get("world", "mesh_lod0_wasm_ms"), Some(2.5));
        assert_eq!(b.get("world", "collider_ms_max"), Some(1.5));
        assert_eq!(b.get("world", "dig_spike_p99_ms"), Some(4.0));
        assert_eq!(b.get("world", "collider_wait_realtime_ms"), Some(1.0));
        assert_eq!(b.get("world", "gen_chunk_ms"), Some(2.0));
        assert_eq!(b.get("world", "spawn_region_s"), Some(3.0));
        assert_eq!((b.fail_over_pct, b.warn_regression_pct), (15.0, 10.0));
    }

    #[test]
    fn mesh_budgets_are_checked() {
        let b = Budgets::parse(BUDGETS).unwrap();
        let extra = Extra {
            mesh_lod0_ms: Some(0.45),
            mesh_lod0_wasm_ms: Some(3.5),
            ..Extra::default()
        };
        let r = collect(&report("smoke.pickup1", 0.1, 20.0), extra, &b).unwrap();
        let m = |id: &str| r.metrics.iter().find(|m| m.id == id).unwrap().clone();
        assert_eq!(m("world.mesh_lod0_ms").verdict(15.0), Verdict::Ok);
        assert_eq!(m("world.mesh_lod0_wasm_ms").verdict(15.0), Verdict::Fail);
    }

    #[test]
    fn verdicts_respect_the_tolerance() {
        let b = Budgets::parse(BUDGETS).unwrap();
        let extra = Extra {
            wasm_gz_mb: Some(0.01),
            docs_build_s: Some(1.0),
            ..Extra::default()
        };
        let ok = collect(&report("smoke.pickup1", 0.1, 20.0), extra, &b).unwrap();
        assert!(!check(&ok, &b, None).failed);
        assert_eq!(ok.metrics.len(), 4);
        let close = collect(&report("smoke.pickup1", 2.2, 20.0), extra, &b).unwrap();
        assert_eq!(close.metrics[0].verdict(15.0), Verdict::WithinTolerance);
        assert!(!check(&close, &b, None).failed);
        // A 5 ms stall per tick blows the 2 ms stand-in budget.
        let slow = collect(&report("smoke.pickup1", 5.1, 20.0), extra, &b).unwrap();
        let out = check(&slow, &b, None);
        assert!(out.failed);
        assert!(out.annotations[0].starts_with("::error::"));
    }

    #[test]
    fn regressions_against_baseline_warn() {
        let b = Budgets::parse(BUDGETS).unwrap();
        let base = collect(&report("smoke.pickup1", 0.10, 20.0), Extra::default(), &b).unwrap();
        let now = collect(&report("smoke.pickup1", 0.12, 20.5), Extra::default(), &b).unwrap();
        let out = check(&now, &b, Some(&base));
        assert!(!out.failed);
        assert_eq!(out.annotations.len(), 1, "{:?}", out.annotations);
        assert!(out.annotations[0].contains("20.0% worse"));
        assert!(out.table.contains("+20.0%"));
    }

    #[test]
    fn non_enforced_budgets_warn_but_never_fail() {
        let b = Budgets::parse(
            "[tolerance]\nfail_over_pct = 15\nwarn_regression_pct = 10\n\
             [sim]\nbench_vehicles30_p99_ms = { value = 8.0, enforce = false }\n\
             smoke_pickup1_p99_ms = 2.0\n\
             [web]\nwasm_gz_mb = 20\n[mem]\nrunner_rss_mb = 1024\n[docs]\nbuild_s = 60\n",
        )
        .unwrap();
        assert_eq!(
            b.budget("sim", "bench_vehicles30_p99_ms"),
            Some((8.0, false))
        );
        assert_eq!(b.budget("sim", "smoke_pickup1_p99_ms"), Some((2.0, true)));
        // FATE-13's measured p99 on CI Linux.
        let r = collect(
            &report("bench.vehicles30", 13.4, 300.0),
            Extra::default(),
            &b,
        )
        .unwrap();
        assert!(!r.metrics[0].enforce);
        let out = check(&r, &b, None);
        assert!(!out.failed, "a non-enforced budget must not fail");
        assert!(out.annotations[0].starts_with("::warning::Perf budget exceeded but not enforced"));
        assert!(out.table.contains("not enforced"));
    }

    #[test]
    fn enforce_defaults_to_true_in_inline_tables() {
        let b = Budgets::parse("[sim]\nx_p99_ms = { value = 1.0 }\n").unwrap();
        assert_eq!(b.budget("sim", "x_p99_ms"), Some((1.0, true)));
        let legacy: Metric =
            serde_json::from_str(r#"{"id":"a","label":"a","unit":"ms","value":1.0,"budget":2.0}"#)
                .unwrap();
        assert!(
            legacy.enforce,
            "old baselines without the field count as enforced"
        );
    }

    #[test]
    fn unknown_scenario_needs_a_budget() {
        let b = Budgets::parse(BUDGETS).unwrap();
        assert!(collect(&report("smoke.nothing", 0.1, 1.0), Extra::default(), &b).is_err());
    }
}
