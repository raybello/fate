//! The headless run loop behind `fate-sim-run`: build a scenario, feed it
//! scripted or replayed inputs tick by tick, record, hash and time it.

use std::time::Instant;

use fate_core::{App, InputFrame, TICK_HZ};
use fate_game::sim_host::SimHost;
use serde::Serialize;

use crate::replay::{HashLine, Header, Recorder, Replay};
use crate::scenarios;

/// Errors starting a run.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    /// A vehicle in the replay does not build here (FATE-60).
    #[error(transparent)]
    Replay(#[from] fate_replay::ReplayError),
    /// No scenario with that id.
    #[error("unknown scenario {0:?} (try --list)")]
    UnknownScenario(String),
    /// `--scenario` disagrees with the replay header.
    #[error("replay was recorded for scenario {replay:?}, not {asked:?}")]
    ScenarioMismatch {
        /// Scenario in the replay.
        replay: String,
        /// Scenario asked for.
        asked: String,
    },
    /// The replay has a different player count than the scenario.
    #[error("replay has {replay} players, scenario {scenario} expects {expected}")]
    Players {
        /// Players in the replay.
        replay: u8,
        /// Scenario id.
        scenario: String,
        /// Players the scenario expects.
        expected: u8,
    },
}

/// What to run.
#[derive(Debug, Default)]
pub struct RunOptions {
    /// Scenario id; taken from the replay when one is given.
    pub scenario: Option<String>,
    /// World seed; taken from the replay when one is given.
    pub seed: u64,
    /// Ticks to run; defaults to the replay length or the scenario default.
    pub ticks: Option<u32>,
    /// Hash every N ticks (60).
    pub hash_every: u32,
    /// Play these inputs back instead of the scenario's script.
    pub replay: Option<Replay>,
    /// Record the inputs used.
    pub record: bool,
}

/// What a run produced.
#[derive(Debug)]
pub struct RunOutput {
    /// Scenario id.
    pub scenario: String,
    /// World seed.
    pub seed: u64,
    /// Ticks run.
    pub ticks: u32,
    /// One hash every `hash_every` ticks.
    pub hashes: Vec<HashLine>,
    /// Wall time of each tick, in milliseconds.
    pub step_ms: Vec<f64>,
    /// Total wall time, in seconds.
    pub wall_s: f64,
    /// The recording, if asked for.
    pub recording: Option<Replay>,
    /// Hash after the last tick.
    pub final_hash: u64,
}

/// The commit this binary is reporting for: `GITHUB_SHA`, else `git
/// rev-parse HEAD`, else all zeros.
pub fn git_sha() -> String {
    std::env::var("GITHUB_SHA")
        .ok()
        .or_else(|| {
            std::process::Command::new("git")
                .args(["rev-parse", "HEAD"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| String::from_utf8(o.stdout).ok())
        })
        .map(|s| s.trim().to_string())
        .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .unwrap_or_else(|| "0".repeat(40))
}

fn sha_bytes(hex: &str) -> [u8; 20] {
    let mut out = [0u8; 20];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap_or(0);
    }
    out
}

/// The store a headless run drains its requests against (FATE-136): a fresh
/// in-memory store per run, signed in as one profile, on a clock that
/// follows the ticks (so the plausibility checks see sim time).
pub struct HeadlessMeta {
    store: fate_meta_memory::MemoryStore,
    clock: std::sync::Arc<fate_meta_memory::ManualClock>,
    session: fate_meta::Session,
}

/// The headless clock's start: 2026-12-26 00:00 UTC.
const HEADLESS_START_MS: u64 = 1_798_243_200_000;

impl HeadlessMeta {
    /// A fresh store seeded with the run's seed.
    pub fn new(seed: u64) -> Self {
        use fate_meta::MetaStore as _;
        let (rules, catalog, roller) = fate_game::meta_bridge::solo_parts();
        let clock = std::sync::Arc::new(fate_meta_memory::ManualClock::new(HEADLESS_START_MS));
        let store = fate_meta_memory::MemoryStore::new(fate_meta_memory::MemoryConfig {
            rules,
            catalog,
            roller,
            verifier: std::sync::Arc::new(fate_meta_memory::TestVerifier::default()),
            clock: clock.clone(),
            seed,
            allow_sandbox: false,
        });
        let session = pollster::block_on(store.sign_in(fate_meta::Credential::Dev {
            subject: "headless".into(),
            display_name: "Headless".into(),
        }))
        .expect("a fresh store signs in");
        Self {
            store,
            clock,
            session,
        }
    }

    /// Drains `app`'s requests after tick `done` (ticks completed).
    pub fn drain(&mut self, app: &mut App, done: u32) {
        let now = HEADLESS_START_MS + u64::from(done) * 1000 / u64::from(TICK_HZ);
        let ahead = now.saturating_sub(fate_meta::rules::Clock::now_ms(&*self.clock));
        self.clock.advance_ms(ahead);
        fate_game::meta_bridge::drain_blocking(&mut app.world, &self.store, &self.session);
    }
}

/// Runs a scenario headless.
pub fn run(opts: RunOptions) -> Result<RunOutput, RunError> {
    run_with(opts, &mut |_, _| std::ops::ControlFlow::Continue(()))
}

/// [`run`], calling `after(done, host)` after each tick with the ticks
/// completed: `replay verify` reads the state there (FATE-64), and a test
/// can change it to inject a divergence. `Break` ends the run early.
pub fn run_with(
    opts: RunOptions,
    after: &mut dyn FnMut(u32, &mut SimHost) -> std::ops::ControlFlow<()>,
) -> Result<RunOutput, RunError> {
    let (id, seed) = match &opts.replay {
        Some(r) => {
            if let Some(asked) = &opts.scenario
                && *asked != r.header.scenario
            {
                return Err(RunError::ScenarioMismatch {
                    replay: r.header.scenario.clone(),
                    asked: asked.clone(),
                });
            }
            (r.header.scenario.clone(), r.header.seed)
        }
        None => (opts.scenario.clone().unwrap_or_default(), opts.seed),
    };
    let scenario = scenarios::make(&id).ok_or_else(|| RunError::UnknownScenario(id.clone()))?;
    if let Some(r) = &opts.replay
        && r.header.player_count != scenario.players()
    {
        return Err(RunError::Players {
            replay: r.header.player_count,
            scenario: id,
            expected: scenario.players(),
        });
    }
    let ticks = opts.ticks.unwrap_or_else(|| {
        opts.replay
            .as_ref()
            .map_or(scenario.default_ticks(), Replay::ticks)
    });
    let hash_every = opts.hash_every.max(1);

    let mut host = SimHost::from_scenario(scenario, seed);
    let swaps = opts.replay.as_ref().map(Replay::swaps).unwrap_or_default();
    let mut recorder = opts.record.then(|| {
        Recorder::new(Header {
            build_hash: sha_bytes(&git_sha()),
            seed,
            scenario: id.clone(),
            tick_rate: TICK_HZ as u16,
            start_tick: 0,
            player_count: host.players(),
        })
    });

    // A scene that talks to the store (FATE-136) is drained after every
    // tick against a fresh in-memory store, so it replays exactly.
    let mut meta = host
        .app
        .world
        .contains_resource::<fate_game::meta_bridge::MetaRequests>()
        .then(|| HeadlessMeta::new(seed));
    let mut hashes = Vec::new();
    let mut step_ms = Vec::with_capacity(ticks as usize);
    let start = Instant::now();
    for t in 0..ticks {
        let inputs: Vec<InputFrame> = match &opts.replay {
            Some(r) => r.inputs_at(t),
            None => host.scripted_inputs(),
        };
        if let Some(rec) = recorder.as_mut() {
            rec.record(t, &inputs);
        }
        if let Some(r) = &opts.replay {
            fate_game::terrain::feed_replay(&mut host.app, &swaps, &r.events_at(t));
            r.apply_clock(&mut host.app.world, t);
            r.apply_loadouts(&mut host.app.world, t)?;
        }
        // A match replay's lag-compensation rewinds (FATE-64 part 2), set
        // before the tick as the server set them, with the history the
        // server kept after each tick.
        let rewound = opts.replay.as_ref().is_some_and(|r| !r.rewinds.is_empty());
        if let Some(r) = opts.replay.as_ref().filter(|_| rewound) {
            fate_game::lag_comp::apply_rewinds(&mut host.app.world, &r.rewinds_at(t));
        }
        let t0 = Instant::now();
        host.step(inputs);
        if rewound {
            fate_game::lag_comp::LagHistory::record(&mut host.app.world, t + 1);
        }
        if let Some(rec) = recorder.as_mut()
            && let Some(terrain) = host.app.world.get_resource::<fate_game::terrain::Terrain>()
        {
            rec.record_events(t, terrain.events_at(t));
        }
        step_ms.push(t0.elapsed().as_secs_f64() * 1e3);
        if let Some(m) = meta.as_mut() {
            m.drain(&mut host.app, t + 1);
        }
        let stop = after(t + 1, &mut host).is_break();
        if (t + 1) % hash_every == 0 {
            hashes.push(HashLine {
                tick: t + 1,
                hash: host.hash(),
            });
        }
        if stop {
            break;
        }
    }
    let wall_s = start.elapsed().as_secs_f64();

    Ok(RunOutput {
        scenario: id,
        seed,
        ticks,
        hashes,
        step_ms,
        wall_s,
        recording: recorder.map(Recorder::finish),
        final_hash: host.hash(),
    })
}

/// Machine-readable run report (`--report json`). The field set is shared
/// with the perf budgets in FATE-20.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    /// Scenario id.
    pub scenario: String,
    /// World seed.
    pub seed: u64,
    /// Ticks run.
    pub ticks: u32,
    /// Median step time, ms.
    pub p50_ms: f64,
    /// 95th percentile step time, ms.
    pub p95_ms: f64,
    /// 99th percentile step time, ms.
    pub p99_ms: f64,
    /// Slowest step, ms.
    pub max_ms: f64,
    /// Total wall time, s.
    pub wall_s: f64,
    /// Simulated time divided by wall time.
    pub speed_x: f64,
    /// Peak resident memory in MB, when measured.
    pub rss_mb: Option<f64>,
    /// Result of `--check`, if one ran.
    pub hashes_ok: Option<bool>,
    /// First diverging tick, if `--check` failed.
    pub first_divergence_tick: Option<u32>,
    /// Hash after the last tick, hex.
    pub final_hash: String,
    /// `os-arch`, for example `linux-x86_64`.
    pub platform: String,
    /// Commit reported by [`git_sha`].
    pub git_sha: String,
}

/// Peak resident memory of this process in MB. On Linux this is `VmHWM`
/// from `/proc/self/status`. Elsewhere it falls back to the current RSS from
/// `ps`, which is a lower bound. `None` if neither works.
pub fn peak_rss_mb() -> Option<f64> {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        let kb = status
            .lines()
            .find(|l| l.starts_with("VmHWM:"))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<f64>().ok());
        if let Some(kb) = kb {
            return Some(kb / 1024.0);
        }
    }
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()?;
    let kb: f64 = String::from_utf8(out.stdout).ok()?.trim().parse().ok()?;
    Some(kb / 1024.0)
}

/// Nearest-rank percentile of unsorted samples; 0 when empty.
pub fn percentile(samples: &[f64], p: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut v = samples.to_vec();
    v.sort_by(f64::total_cmp);
    let rank = ((p / 100.0) * v.len() as f64).ceil() as usize;
    v[rank.clamp(1, v.len()) - 1]
}

impl Report {
    /// Builds a report from a run and an optional check result.
    pub fn new(out: &RunOutput, check: Option<Option<u32>>) -> Self {
        let sim_s = f64::from(out.ticks) / f64::from(TICK_HZ);
        Self {
            scenario: out.scenario.clone(),
            seed: out.seed,
            ticks: out.ticks,
            p50_ms: percentile(&out.step_ms, 50.0),
            p95_ms: percentile(&out.step_ms, 95.0),
            p99_ms: percentile(&out.step_ms, 99.0),
            max_ms: out.step_ms.iter().copied().fold(0.0, f64::max),
            wall_s: out.wall_s,
            speed_x: if out.wall_s > 0.0 {
                sim_s / out.wall_s
            } else {
                f64::INFINITY
            },
            rss_mb: peak_rss_mb(),
            hashes_ok: check.map(|d| d.is_none()),
            first_divergence_tick: check.flatten(),
            final_hash: format!("{:016x}", out.final_hash),
            platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            git_sha: git_sha(),
        }
    }

    /// Human-readable summary.
    pub fn text(&self) -> String {
        let check = match (self.hashes_ok, self.first_divergence_tick) {
            (None, _) => "not checked".to_string(),
            (Some(true), _) => "match".to_string(),
            (Some(false), Some(t)) => format!("DIVERGED at tick {t}"),
            (Some(false), None) => "DIVERGED".to_string(),
        };
        format!(
            "scenario   {}\nseed       {}\nticks      {} ({:.1} s simulated)\nstep ms    p50 {:.3}  p95 {:.3}  p99 {:.3}  max {:.3}\nspeed      {:.0}x real time ({:.2} s wall)\nmemory     {}\nfinal hash {}\nhashes     {}\nplatform   {} @ {}\n",
            self.scenario,
            self.seed,
            self.ticks,
            f64::from(self.ticks) / f64::from(TICK_HZ),
            self.p50_ms,
            self.p95_ms,
            self.p99_ms,
            self.max_ms,
            self.speed_x,
            self.wall_s,
            self.rss_mb.map_or("not measured".to_string(), |m| format!(
                "{m:.1} MB peak RSS"
            )),
            self.final_hash,
            check,
            self.platform,
            &self.git_sha[..12.min(self.git_sha.len())],
        )
    }
}

#[cfg(test)]
mod tests {
    use fate_core::{CurrentInputs, Tick};

    use super::*;

    fn opts(id: &str, ticks: u32) -> RunOptions {
        RunOptions {
            scenario: Some(id.into()),
            seed: 7,
            ticks: Some(ticks),
            hash_every: 60,
            replay: None,
            record: true,
        }
    }

    #[test]
    fn record_then_replay_gives_identical_hashes() {
        for id in ["smoke.drop", "smoke.pickup1"] {
            let first = run(opts(id, 360)).unwrap();
            let replay =
                Replay::from_bytes(&first.recording.clone().unwrap().to_bytes().unwrap()).unwrap();
            let second = run(RunOptions {
                scenario: None,
                ticks: None,
                replay: Some(replay),
                record: false,
                hash_every: 60,
                ..Default::default()
            })
            .unwrap();
            assert_eq!(second.ticks, 360);
            assert_eq!(first.hashes.len(), 6);
            assert_eq!(first.hashes, second.hashes, "{id}");
        }
    }

    #[test]
    fn different_seeds_diverge() {
        let a = run(opts("smoke.drop", 120)).unwrap();
        let mut o = opts("smoke.drop", 120);
        o.seed = 8;
        let b = run(o).unwrap();
        assert_ne!(a.final_hash, b.final_hash);
    }

    #[test]
    fn the_pickup_drives_forward() {
        let mut o = opts("smoke.pickup1", 300);
        o.record = false;
        let mut s = scenarios::make("smoke.pickup1").unwrap();
        let mut app = App::new();
        s.build(&mut app, 7);
        for t in 0..300 {
            app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
            app.step_ticks(1);
        }
        let p = app.world.resource::<crate::physics::Physics>();
        // Body 1 is the frame (body 0 is the ground).
        use fate_sim::PhysicsWorld;
        let frame = p.world.body_state(fate_sim::BodyHandle(1));
        let dist = frame.pos.x.hypot(frame.pos.z);
        assert!(dist > 20.0, "pickup only moved {dist} m in 5 s");
        assert!(
            frame.pos.y > 0.3 && frame.pos.y < 2.0,
            "frame height {}",
            frame.pos.y
        );
        drop(o);
    }

    #[test]
    fn unknown_scenario_and_mismatch_are_errors() {
        assert!(matches!(
            run(opts("nope", 1)),
            Err(RunError::UnknownScenario(_))
        ));
        let rec = run(opts("smoke.drop", 10)).unwrap().recording.unwrap();
        let err = run(RunOptions {
            scenario: Some("smoke.pickup1".into()),
            replay: Some(rec),
            hash_every: 60,
            ..Default::default()
        });
        assert!(matches!(err, Err(RunError::ScenarioMismatch { .. })));
    }

    #[test]
    fn percentiles_use_nearest_rank() {
        let v: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(percentile(&v, 50.0), 50.0);
        assert_eq!(percentile(&v, 99.0), 99.0);
        assert_eq!(percentile(&[3.0], 99.0), 3.0);
    }
}
