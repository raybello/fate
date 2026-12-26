//! Fate native client for Windows, macOS and Linux.
//!
//! Phase 0 (FATE-17): opens a winit window, steps a scenario from
//! `fate-game` through `App::run_frame` and draws it with `fate-render`.
//!
//! ```text
//! fate-client-native --scene smoke.pickup1
//! fate-client-native --backend gl                       # force the GL fallback
//! fate-client-native --screenshot out.png --frames 240  # render, save, exit
//! fate-client-native --scene render.showcase --preset low --time dusk
//! fate-client-native --scene render.showcase --frames 600 --stats  # frame-time capture
//! ```
//!
//! Keys: `C` switches chase and orbit camera, `1` `2` `3` pick the Low,
//! Medium and High presets, `P` toggles the post-slot flash in the showcase,
//! drag orbits, scroll zooms, `Esc` quits.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result};
use clap::Parser;
use fate_render::{BackendPreference, Lighting, PresetId, RenderConfig, Renderer};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

#[path = "../../client-web/src/demo.rs"]
mod demo;

use demo::{CameraMode, Demo};

mod vfx_capture;

// Package names of the internal crates this crate depends on, in
// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
const INTERNAL_DEPS: &[&str] = &[
    fate_core::CRATE_NAME,
    fate_sim::CRATE_NAME,
    fate_world::CRATE_NAME,
    fate_game::CRATE_NAME,
    fate_net::CRATE_NAME,
    fate_render::CRATE_NAME,
    fate_audio::CRATE_NAME,
    fate_ui::CRATE_NAME,
];

/// Prints edit-to-screen latency for `terrain.dig` (FATE-27 budget: 50 ms).
fn print_terrain_latency(demo: &Demo) {
    let Some(t) = &demo.terrain else { return };
    let mut v = t.latencies.clone();
    if v.is_empty() {
        return;
    }
    v.sort_by(f64::total_cmp);
    println!(
        "terrain edits: {} visible; edit-to-screen median {:.2} ms, p95 {:.2} ms, max {:.2} ms; latencies_ms {:?}",
        v.len(),
        v[v.len() / 2],
        v[(v.len() - 1) * 95 / 100],
        v[v.len() - 1],
        v.iter()
            .map(|x| (x * 100.0).round() / 100.0)
            .collect::<Vec<_>>()
    );
}

fn version_line() -> String {
    format!(
        "{} {} (links {})",
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION"),
        INTERNAL_DEPS.join(", ")
    )
}

/// Command line.
#[derive(Parser, Debug, Clone)]
#[command(version, about = "Fate native client")]
struct Args {
    /// Scenario to show (see `fate-sim-run --list`).
    #[arg(long, default_value = "smoke.pickup1")]
    scene: String,
    /// World seed.
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// `auto` (Metal, Vulkan or DX12) or `gl` (force OpenGL; Linux and
    /// Windows only, wgpu has no native GL on macOS).
    #[arg(long, default_value = "auto")]
    backend: String,
    /// Render to this PNG after `--frames` frames, then exit. Frames advance
    /// by exactly 1/60 s, so the image is reproducible.
    #[arg(long)]
    screenshot: Option<PathBuf>,
    /// Frames to run before the screenshot (default 240), or before exiting
    /// with a frame-time summary when no screenshot is asked for.
    #[arg(long)]
    frames: Option<u32>,
    /// Window size in logical pixels, `WIDTHxHEIGHT`.
    #[arg(long, default_value = "1280x720")]
    size: String,
    /// Disable vsync.
    #[arg(long)]
    no_vsync: bool,
    /// Graphics preset: low, medium or high (data/graphics.ron).
    #[arg(long, default_value = "medium")]
    preset: String,
    /// Time of day from data/lighting.ron: noon or dusk.
    #[arg(long, default_value = "noon")]
    time: String,
    /// With `--frames`: print per-frame CPU and GPU times and render stats as
    /// JSON lines, then a summary (the frame-time capture).
    #[arg(long)]
    stats: bool,
    /// Showcase only: run the post-slot flash.
    #[arg(long)]
    flash: bool,
    /// Capture a ported effect's GIF, still and GPU cost headless, then exit
    /// (see `fate-tools vfx-capture`).
    #[arg(long, value_name = "ID")]
    vfx_capture: Option<String>,
    /// Output folder for `--vfx-capture`.
    #[arg(long, default_value = "docs/assets/vfx")]
    out: PathBuf,
    /// Print the version line and exit.
    #[arg(long)]
    print_version: bool,
}

struct Running {
    window: Arc<Window>,
    renderer: Renderer,
    demo: Demo,
    last: Instant,
    frames: u32,
    started: Instant,
    drag: Option<PhysicalPosition<f64>>,
    dragging: bool,
    title_at: f64,
    /// Per-frame (cpu ms, gpu ms) for `--stats`.
    samples: Vec<(f64, f32)>,
}

struct Client {
    args: Args,
    run: Option<Running>,
    error: Option<anyhow::Error>,
}

impl Client {
    fn start(&mut self, el: &ActiveEventLoop) -> Result<()> {
        let (w, h) = self
            .args
            .size
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .context("--size must be WIDTHxHEIGHT")?;
        let attrs = Window::default_attributes()
            .with_title("Fate")
            .with_inner_size(LogicalSize::new(w, h));
        let window = Arc::new(el.create_window(attrs)?);
        let size = window.inner_size();
        let mut cfg = RenderConfig::new(size.width, size.height);
        cfg.vsync = !self.args.no_vsync;
        cfg.backend = match self.args.backend.as_str() {
            "gl" => BackendPreference::Gl,
            _ => BackendPreference::Auto,
        };
        cfg.preset =
            PresetId::parse(&self.args.preset).context("--preset must be low, medium or high")?;
        let mut renderer = pollster::block_on(Renderer::new(window.clone(), cfg))?;
        renderer.lighting = Lighting::preset(&self.args.time).with_context(|| {
            format!(
                "no lighting preset {:?} in data/lighting.ron",
                self.args.time
            )
        })?;
        let mut demo = Demo::new(&mut renderer, &self.args.scene, self.args.seed)
            .map_err(anyhow::Error::msg)?;
        if let Some(s) = demo.showcase.as_mut() {
            s.flash_on = self.args.flash;
        }
        // Scenes with an inventory (test.scavenge) load and save save/slot0.ron;
        // captures never touch it.
        if self.args.screenshot.is_none() && !self.args.stats {
            match demo.attach_save(Box::new(fate_game::save::FileStore::default())) {
                Ok(true) => println!("fate-client-native: loaded save/slot0.ron"),
                Ok(false) => {}
                Err(e) => eprintln!("fate-client-native: save/slot0.ron not loaded: {e}"),
            }
        }
        println!(
            "fate-client-native: {} on {} ({}x MSAA, {} preset, {} cascades, GPU timing {})",
            renderer.backend(),
            renderer.adapter_name(),
            renderer.msaa_samples(),
            renderer.preset().name(),
            renderer.cascades(),
            if renderer.gpu_timing() { "on" } else { "off" }
        );
        self.run = Some(Running {
            window,
            renderer,
            demo,
            last: Instant::now(),
            frames: 0,
            started: Instant::now(),
            drag: None,
            dragging: false,
            title_at: 0.0,
            samples: Vec::new(),
        });
        Ok(())
    }

    fn redraw(&mut self, el: &ActiveEventLoop) -> Result<()> {
        let Some(r) = self.run.as_mut() else {
            return Ok(());
        };
        let now = Instant::now();
        let real_dt = now.duration_since(r.last).as_secs_f64();
        r.last = now;
        r.frames += 1;
        let shot = self.args.screenshot.clone();
        let shot = shot.as_ref();
        let dt = if shot.is_some() {
            fate_core::DT_F64
        } else {
            real_dt
        };
        let frame = r.demo.frame(&mut r.renderer, dt, "NATIVE");
        let limit = self.args.frames.unwrap_or(240);
        match shot {
            Some(path) if r.frames >= limit => {
                let img = r.renderer.capture(frame);
                save_png(path, &img)?;
                println!("saved {} ({}x{})", path.display(), img.width, img.height);
                print_terrain_latency(&r.demo);
                el.exit();
            }
            _ => r.renderer.end_frame(frame),
        }
        if self.args.stats {
            let st = r.renderer.stats();
            let gpu = st.gpu_total_ms().unwrap_or(0.0);
            // Skip the first frames: shader compilation and uploads.
            if r.frames > 30 {
                r.samples.push((real_dt * 1e3, gpu));
            }
            let passes: Vec<String> = st
                .gpu_ms
                .iter()
                .map(|(l, ms)| format!("\"{l}\":{ms:.3}"))
                .collect();
            println!(
                "{{\"frame\":{},\"cpu_ms\":{:.3},\"gpu_ms\":{gpu:.3},\"draws\":{},\"shadow_draws\":{},\"triangles\":{},\"instances\":{},\"culled\":{},\"merged\":{},\"particles\":{},\"decals\":{},\"passes\":{{{}}}}}",
                r.frames,
                real_dt * 1e3,
                st.draw_calls,
                st.shadow_draw_calls,
                st.triangles,
                st.instances,
                st.culled,
                st.merged_groups,
                st.particles,
                st.decals,
                passes.join(",")
            );
        }
        if shot.is_none() && self.args.frames.is_some_and(|n| r.frames >= n) {
            let wall = r.started.elapsed().as_secs_f64();
            println!(
                "{} frames in {:.2} s: {:.1} fps, {:.2} ms per frame",
                r.frames,
                wall,
                f64::from(r.frames) / wall,
                wall * 1e3 / f64::from(r.frames)
            );
            print_terrain_latency(&r.demo);
            if self.args.stats && !r.samples.is_empty() {
                let mut cpu: Vec<f64> = r.samples.iter().map(|s| s.0).collect();
                let mut gpu: Vec<f32> = r.samples.iter().map(|s| s.1).collect();
                cpu.sort_by(f64::total_cmp);
                gpu.sort_by(f32::total_cmp);
                let p = |n: usize, q: usize| (n - 1) * q / 100;
                println!(
                    "summary: preset {} frames {} cpu median {:.2} ms p95 {:.2} ms; gpu median {:.3} ms p95 {:.3} ms",
                    r.renderer.preset().name(),
                    cpu.len(),
                    cpu[p(cpu.len(), 50)],
                    cpu[p(cpu.len(), 95)],
                    gpu[p(gpu.len(), 50)],
                    gpu[p(gpu.len(), 95)]
                );
            }
            el.exit();
        }
        r.title_at += real_dt;
        if r.title_at > 0.25 {
            r.title_at = 0.0;
            r.window.set_title(&format!(
                "Fate · {} · {:.1} ms",
                r.renderer.backend(),
                r.demo.frame_ms()
            ));
        }
        Ok(())
    }
}

fn save_png(path: &std::path::Path, img: &fate_render::Image) -> Result<()> {
    let file = std::fs::File::create(path).with_context(|| format!("create {}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), img.width, img.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&img.rgba)?;
    Ok(())
}

impl ApplicationHandler for Client {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.run.is_none()
            && let Err(e) = self.start(el)
        {
            self.error = Some(e);
            el.exit();
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(s) => {
                if let Some(r) = self.run.as_mut() {
                    r.renderer.resize(s.width, s.height);
                }
            }
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.redraw(el) {
                    self.error = Some(e);
                    el.exit();
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                match event.logical_key {
                    Key::Named(NamedKey::Escape) => el.exit(),
                    Key::Character(c) if c.eq_ignore_ascii_case("c") => {
                        if let Some(r) = self.run.as_mut() {
                            r.demo.toggle_camera();
                        }
                    }
                    // Debug (FATE-32): load a cargo item into the bed, L loose, K strapped.
                    Key::Character(c)
                        if c.eq_ignore_ascii_case("l") || c.eq_ignore_ascii_case("k") =>
                    {
                        if let Some(r) = self.run.as_mut() {
                            r.demo.load_cargo(c.eq_ignore_ascii_case("k"));
                        }
                    }
                    Key::Character(c) if c.eq_ignore_ascii_case("p") => {
                        if let Some(s) = self.run.as_mut().and_then(|r| r.demo.showcase.as_mut()) {
                            s.flash_on = !s.flash_on;
                        }
                    }
                    Key::Character(c) if ["1", "2", "3"].contains(&c.as_str()) => {
                        if let Some(r) = self.run.as_mut() {
                            let id = PresetId::ALL[c.parse::<usize>().unwrap_or(2) - 1];
                            r.renderer.set_preset(id);
                        }
                    }
                    _ => {}
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(r) = self.run.as_mut() {
                    r.dragging = state == ElementState::Pressed;
                    r.drag = None;
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(r) = self.run.as_mut()
                    && r.dragging
                {
                    if let Some(p) = r.drag {
                        r.demo.mode = CameraMode::Orbit;
                        r.demo.orbit.rotate(
                            -(position.x - p.x) as f32 * 0.005,
                            (position.y - p.y) as f32 * 0.005,
                        );
                    }
                    r.drag = Some(position);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if let Some(r) = self.run.as_mut() {
                    let lines = match delta {
                        MouseScrollDelta::LineDelta(_, y) => y,
                        MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                    };
                    r.demo.orbit.zoom(0.9f32.powf(lines));
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
        if let Some(r) = self.run.as_ref() {
            r.window.request_redraw();
        }
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    if args.print_version {
        println!("{}", version_line());
        return Ok(());
    }
    if let Some(id) = &args.vfx_capture {
        return vfx_capture::run(id, &args.out);
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "warn,fate_render=info".into()),
        )
        .init();
    let el = EventLoop::new()?;
    el.set_control_flow(ControlFlow::Poll);
    let mut client = Client {
        args,
        run: None,
        error: None,
    };
    el.run_app(&mut client)?;
    if let Some(r) = client.run.as_mut()
        && let Err(e) = r.demo.save_now()
    {
        eprintln!("fate-client-native: saving failed: {e}");
    }
    match client.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_line_names_the_package() {
        assert!(version_line().starts_with("fate-client-native "));
    }

    #[test]
    fn defaults_show_the_pickup() {
        let a = Args::parse_from(["fate-client-native"]);
        assert_eq!(a.scene, "smoke.pickup1");
        assert_eq!(a.backend, "auto");
    }
}
