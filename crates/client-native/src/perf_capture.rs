//! `--perf-capture <dir>` (FATE-131): the frame profiler. Plays the
//! reference scenes headless and writes, per scene, every frame's cost
//! broken down by phase and by ECS system, as JSON for
//! `scripts/perf-report.py`.
//!
//! - Each frame advances exactly one fixed tick (1/60 s), so a run repeats
//!   and two builds compare frame for frame.
//! - The CPU side is timed with tracing spans: bevy_ecs's per-system spans
//!   (its `trace` feature, on in this binary only) and the phases of
//!   `Demo::frame` (`demo` spans). Spans on job-pool threads are kept apart
//!   (`worker` totals): they are off the main thread's critical path.
//! - The GPU side is the renderer's timestamp queries, when the adapter has
//!   them. The frame is rendered offscreen and the GPU is drained after
//!   each frame, so the GPU time is measured alone; a presented frame
//!   overlaps CPU and GPU, so its cost is about the larger of the two.
//!
//! The scenes: Mission 1 and Mission 2 (their autoplays, start to finish),
//! the camp, the 30-vehicle fleet, a drone fight, the dig drive, and the
//! dig drive with a crater blasted every two seconds (`perf.craters`), and
//! Storm Host striking four Skitters (`storm`: the first use of each
//! strike's effects, FATE-130).

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;

use anyhow::{Context, Result};
use fate_render::{RenderConfig, Renderer};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id};
use tracing::{Metadata, Subscriber, subscriber::Interest};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context as LayerCtx;
use tracing_subscriber::prelude::*;
use tracing_subscriber::registry::LookupSpan;

use crate::demo::Demo;

/// The reference scenes: `(name, scenario, frames)`. `None` frames runs a
/// mission autoplay until it completes.
pub const SCENES: &[(&str, &str, Option<u32>)] = &[
    ("m1", "test.m1.autoplay", None),
    ("m2", "test.m2.autoplay", None),
    ("camp", "test.camp", Some(1800)),
    ("fleet", "bench.fleet30", Some(1800)),
    ("drones", "test.hollow.gunfight", Some(1800)),
    ("dig", "test.dig.drive", Some(1800)),
    ("craters", "test.dig.drive", Some(1800)),
    ("storm", "test.abilities.storm_host", Some(600)),
    // The river and its ford, water across much of the view (FATE-137).
    ("ford", "world.ford", Some(1800)),
    // The open world: shaped hills, valleys and mesas (FATE-128).
    ("sandbox", "world.sandbox", Some(1800)),
    // The same at midnight, its clock stopped: lamps and night glow
    // (FATE-127's LOD timings).
    ("night", "world.sandbox", Some(1800)),
    // Scrapyard Brawl, 12 bots in the yard (FATE-62).
    ("brawl", "test.brawl.bots12", Some(1800)),
];

/// The lighting clock a scene runs on, if not its scenario's.
fn scene_time(name: &str) -> Option<fate_render::day_night::TimeOption> {
    match name {
        "night" => fate_render::day_night::TimeOption::parse("0"),
        _ => None,
    }
}

/// The longest a mission autoplay runs.
const MISSION_CAP: u32 = 30_000;
/// Frames between craters in `craters`.
const CRATER_EVERY: u32 = 120;

/// Accumulated span time this frame, ms, by key.
static ACC: Mutex<BTreeMap<String, f64>> = Mutex::new(BTreeMap::new());

thread_local! {
    static MAIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The span's key, kept in its extensions.
struct Key(String);
/// When the span was last entered.
struct Entered(Instant);

#[derive(Default)]
struct Fields {
    name: Option<String>,
    phase: Option<String>,
}

impl Visit for Fields {
    fn record_debug(&mut self, f: &Field, v: &dyn std::fmt::Debug) {
        match f.name() {
            "name" => self.name = Some(format!("{v:?}").trim_matches('"').to_string()),
            "phase" => self.phase = Some(format!("{v:?}").trim_matches('"').to_string()),
            _ => {}
        }
    }
    fn record_str(&mut self, f: &Field, v: &str) {
        match f.name() {
            "name" => self.name = Some(v.to_string()),
            "phase" => self.phase = Some(v.to_string()),
            _ => {}
        }
    }
}

/// Times spans into [`ACC`].
struct Timing;

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for Timing {
    fn register_callsite(&self, m: &'static Metadata<'static>) -> Interest {
        let t = m.target();
        if m.is_span() && (t.starts_with("bevy_ecs") || t.starts_with("fate")) {
            Interest::always()
        } else {
            Interest::never()
        }
    }

    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: LayerCtx<'_, S>) {
        let mut f = Fields::default();
        attrs.record(&mut f);
        let name = attrs.metadata().name();
        let key = match (name, f.name, f.phase) {
            ("system", Some(n), _) => format!("sys {}", short(&n)),
            ("prof", _, Some(p)) => p,
            ("schedule", Some(n), _) => format!("schedule {n}"),
            (other, _, _) => other.to_string(),
        };
        if let Some(s) = ctx.span(id) {
            s.extensions_mut().insert(Key(key));
        }
    }

    fn on_enter(&self, id: &Id, ctx: LayerCtx<'_, S>) {
        if let Some(s) = ctx.span(id) {
            s.extensions_mut().replace(Entered(Instant::now()));
        }
    }

    fn on_exit(&self, id: &Id, ctx: LayerCtx<'_, S>) {
        let Some(s) = ctx.span(id) else { return };
        let ext = s.extensions();
        let (Some(k), Some(e)) = (ext.get::<Key>(), ext.get::<Entered>()) else {
            return;
        };
        let ms = e.0.elapsed().as_secs_f64() * 1e3;
        let key = if MAIN.with(|m| m.get()) {
            k.0.clone()
        } else {
            format!("worker {}", k.0)
        };
        *ACC.lock().expect("acc").entry(key).or_default() += ms;
    }
}

/// A system's path without its crate and module prefixes:
/// `fate_game::terrain::terrain_pre` is `terrain::terrain_pre`.
fn short(path: &str) -> String {
    let p: Vec<&str> = path.split("::").collect();
    if p.len() > 2 {
        p[p.len() - 2..].join("::")
    } else {
        path.to_string()
    }
}

/// Runs the capture; see the module docs. `only` picks scenes by name.
///
/// `model_lods` off draws every model in full (FATE-127).
pub fn run(out: &Path, only: Option<&str>, preset: &str, model_lods: bool) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    tracing_subscriber::registry().with(Timing).init();
    // Models prepare off the frame, as in play.
    crate::demo::showcase::WAIT_FOR_MODELS.store(false, std::sync::atomic::Ordering::Relaxed);
    MAIN.with(|m| m.set(true));
    let pick: Option<Vec<&str>> = only.map(|s| s.split(',').collect());
    let mut index = vec![];
    for &(name, scene, frames) in SCENES {
        if pick.as_ref().is_some_and(|p| !p.contains(&name)) {
            continue;
        }
        let path = out.join(format!("{name}.json"));
        let summary = capture(name, scene, frames, preset, model_lods, &path)?;
        println!("{summary}");
        index.push(summary);
    }
    let mut f = std::fs::File::create(out.join("index.json"))?;
    writeln!(f, "[{}]", index.join(",\n"))?;
    Ok(())
}

/// Captures `frames` real-time 60 Hz frames of a networked match joined via
/// `connect`, writing `net30.json` and `index.json` into `out`.
pub fn run_net(
    out: &Path,
    preset: &str,
    frames: u32,
    connect: impl FnOnce(&mut Renderer) -> Result<Demo>,
) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    tracing_subscriber::registry().with(Timing).init();
    crate::demo::showcase::WAIT_FOR_MODELS.store(false, std::sync::atomic::Ordering::Relaxed);
    MAIN.with(|m| m.set(true));

    let mut cfg = RenderConfig::new(1920, 1080);
    cfg.vsync = false;
    cfg.preset =
        fate_render::PresetId::parse(preset).context("--preset must be low, medium or high")?;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let load = Instant::now();
    let mut d = connect(&mut r)?;
    let load_ms = load.elapsed().as_secs_f64() * 1e3;

    let mut rows = String::new();
    let wall = Instant::now();
    let frame_budget = std::time::Duration::from_secs_f64(fate_core::DT_F64);
    let mut next_due = Instant::now();
    let mut prev_start = next_due;
    for k in 0..frames {
        let now = Instant::now();
        if now < next_due {
            std::thread::sleep(next_due - now);
        }
        let start = Instant::now();
        let interval_ms = (start - prev_start).as_secs_f64() * 1e3;
        prev_start = start;
        next_due = if start > next_due + frame_budget * 2 {
            start + frame_budget
        } else {
            next_due + frame_budget
        };

        // Drive forward with a gentle weave so prediction, reconciliation and
        // remote interpolation all stay active.
        let phase = (k % 360) as f32 / 360.0;
        let live = fate_core::InputFrame {
            throttle: if k >= 30 {
                fate_core::InputFrame::axis(1.0)
            } else {
                0
            },
            steer: if k >= 60 {
                fate_core::InputFrame::axis(0.1 * (phase * std::f32::consts::TAU).sin())
            } else {
                0
            },
            ..Default::default()
        };
        d.app.world.insert_resource(crate::demo::LiveInput(live));

        ACC.lock().expect("acc").clear();
        let t0 = Instant::now();
        let f = d.frame(&mut r, fate_core::DT_F64, "");
        let t1 = Instant::now();
        r.render_offscreen(f);
        let t2 = Instant::now();
        r.wait_idle();
        let t3 = Instant::now();
        let ms = |a: Instant, b: Instant| (b - a).as_secs_f64() * 1e3;
        let st = r.stats();
        let mut spans = std::mem::take(&mut *ACC.lock().expect("acc"));
        spans.insert("render encode+submit".into(), ms(t1, t2));
        spans.insert("frame interval".into(), interval_ms);
        let row = Row {
            frame: k,
            tick: d.app.world.resource::<fate_core::Tick>().0,
            cpu_ms: ms(t0, t2),
            demo_ms: ms(t0, t1),
            gpu_wait_ms: ms(t2, t3),
            gpu_ms: st.gpu_total_ms().unwrap_or(0.0),
            draws: st.draw_calls,
            triangles: st.triangles,
            shadow_triangles: st.shadow_triangles,
            spans,
            gpu_passes: gpu_passes(st),
        };
        rows.push_str(&row.json());
        rows.push('\n');
    }
    let wall_s = wall.elapsed().as_secs_f64();
    std::fs::write(out.join("net30.json"), rows)?;
    let summary = format!(
        "{{\"name\":\"net30\",\"scene\":\"server.yard30\",\"frames\":{frames},\"load_ms\":{load_ms:.1},\"wall_s\":{wall_s:.2},\"preset\":\"{preset}\",\"backend\":\"{}\",\"adapter\":\"{}\",\"threads\":{}}}",
        r.backend(),
        r.adapter_name().replace('"', "'"),
        fate_core::JobPool::global().threads()
    );
    println!("{summary}");
    let mut f = std::fs::File::create(out.join("index.json"))?;
    writeln!(f, "[{summary}]")?;
    Ok(())
}

fn capture(
    name: &str,
    scene: &str,
    frames: Option<u32>,
    preset: &str,
    model_lods: bool,
    path: &Path,
) -> Result<String> {
    let mut cfg = RenderConfig::new(1920, 1080);
    cfg.vsync = false;
    cfg.preset =
        fate_render::PresetId::parse(preset).context("--preset must be low, medium or high")?;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    r.set_model_lods(model_lods);
    let load = Instant::now();
    let mut d = Demo::new(&mut r, scene, 1).map_err(anyhow::Error::msg)?;
    if let Some(t) = scene_time(name) {
        d.set_time(t);
    }
    let load_ms = load.elapsed().as_secs_f64() * 1e3;
    let mission = frames.is_none();
    let cap = frames.unwrap_or(MISSION_CAP);
    let mut rows = String::new();
    let wall = Instant::now();
    let mut n = 0;
    for k in 0..cap {
        ACC.lock().expect("acc").clear();
        if name == "craters" && k > 0 && k % CRATER_EVERY == 0 {
            crater_ahead(&mut d);
        }
        let t0 = Instant::now();
        let f = d.frame(&mut r, fate_core::DT_F64, "");
        let t1 = Instant::now();
        r.render_offscreen(f);
        let t2 = Instant::now();
        r.wait_idle();
        let t3 = Instant::now();
        let ms = |a: Instant, b: Instant| (b - a).as_secs_f64() * 1e3;
        let st = r.stats();
        let mut spans = std::mem::take(&mut *ACC.lock().expect("acc"));
        spans.insert("render encode+submit".into(), ms(t1, t2));
        let row = Row {
            frame: k,
            tick: d.app.world.resource::<fate_core::Tick>().0,
            cpu_ms: ms(t0, t2),
            demo_ms: ms(t0, t1),
            gpu_wait_ms: ms(t2, t3),
            gpu_ms: st.gpu_total_ms().unwrap_or(0.0),
            draws: st.draw_calls,
            triangles: st.triangles,
            shadow_triangles: st.shadow_triangles,
            spans,
            gpu_passes: gpu_passes(st),
        };
        rows.push_str(&row.json());
        rows.push('\n');
        n += 1;
        if mission && mission_done(&d) {
            break;
        }
    }
    let wall_s = wall.elapsed().as_secs_f64();
    std::fs::write(path, rows)?;
    Ok(format!(
        "{{\"name\":\"{name}\",\"scene\":\"{scene}\",\"frames\":{n},\"load_ms\":{load_ms:.1},\"wall_s\":{wall_s:.2},\"preset\":\"{preset}\",\"backend\":\"{}\",\"adapter\":\"{}\",\"threads\":{}}}",
        r.backend(),
        r.adapter_name().replace('"', "'"),
        fate_core::JobPool::global().threads()
    ))
}

/// Whether the scene's mission has completed.
fn mission_done(d: &Demo) -> bool {
    d.app
        .world
        .get_resource::<fate_game::mission::MissionRun>()
        .is_some_and(|m| m.complete)
}

/// Blasts a crater 12 m ahead of the player's vehicle.
fn crater_ahead(d: &mut Demo) {
    let Some(v) = d
        .app
        .world
        .get_resource::<fate_game::vehicle::Vehicles>()
        .and_then(|v| v.0.first())
        .map(|v| v.assembly.root)
    else {
        return;
    };
    let t = {
        use fate_sim::PhysicsWorld as _;
        d.app
            .world
            .resource::<fate_game::physics::Physics>()
            .world
            .body_state(v)
    };
    let ahead = t.rot * fate_core::Vec3::NEG_Z;
    let at = t.pos + fate_core::Vec3::new(ahead.x, 0.0, ahead.z).normalize_or_zero() * 12.0;
    let _ = fate_game::terrain::blast(&mut d.app.world, at, 400.0);
}

struct Row {
    frame: u32,
    tick: u32,
    cpu_ms: f64,
    demo_ms: f64,
    gpu_wait_ms: f64,
    gpu_ms: f32,
    draws: u32,
    triangles: u64,
    shadow_triangles: u64,
    spans: BTreeMap<String, f64>,
    /// GPU time per pass group, ms, summed over passes of the same name
    /// (the shadow cascades are one pass each). Apple GPUs overlap passes,
    /// so these can add up to more than `gpu_ms`.
    gpu_passes: BTreeMap<&'static str, f32>,
}

/// [`fate_render::RenderStats::gpu_ms`] summed by pass name.
fn gpu_passes(st: &fate_render::RenderStats) -> BTreeMap<&'static str, f32> {
    let mut out = BTreeMap::new();
    for (k, v) in &st.gpu_ms {
        *out.entry(*k).or_insert(0.0) += *v;
    }
    out
}

impl Row {
    fn json(&self) -> String {
        let spans: Vec<String> = self
            .spans
            .iter()
            .filter(|(_, v)| **v >= 0.001)
            .map(|(k, v)| format!("{}:{v:.3}", json_str(k)))
            .collect();
        let passes: Vec<String> = self
            .gpu_passes
            .iter()
            .map(|(k, v)| format!("{}:{v:.3}", json_str(k)))
            .collect();
        format!(
            "{{\"frame\":{},\"tick\":{},\"cpu_ms\":{:.3},\"demo_ms\":{:.3},\"gpu_wait_ms\":{:.3},\"gpu_ms\":{:.3},\"draws\":{},\"triangles\":{},\"shadow_triangles\":{},\"gpu_passes\":{{{}}},\"spans\":{{{}}}}}",
            self.frame,
            self.tick,
            self.cpu_ms,
            self.demo_ms,
            self.gpu_wait_ms,
            self.gpu_ms,
            self.draws,
            self.triangles,
            self.shadow_triangles,
            passes.join(","),
            spans.join(",")
        )
    }
}

fn json_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}
