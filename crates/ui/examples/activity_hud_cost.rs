//! The activity HUD's CPU cost per frame (FATE-63): the egui pass and its
//! tessellation at 1920 × 1080, for the driving HUD alone and with each
//! activity HUD over it. Medians of 600 frames after 60 warm-up frames.
//!
//! ```text
//! cargo run --release -p fate-ui --example activity_hud_cost
//! cargo build --release -p fate-ui --example activity_hud_cost --target wasm32-wasip1
//! node scripts/wasi-run.mjs target/wasm32-wasip1/release/examples/activity_hud_cost.wasm
//! ```

use std::time::Instant;

use egui::{Pos2, Rect, vec2};
use fate_ui::activity::{self, ActivityHud};
use fate_ui::hud::{self, HudState};
use fate_ui::theme::{self, Theme};

const WARM: usize = 60;
const FRAMES: usize = 600;

fn frame_us(hud: &HudState, act: Option<&ActivityHud>) -> (f64, usize) {
    let ctx = egui::Context::default();
    let t = Theme::default();
    theme::install(&ctx, &t);
    let mut times = Vec::with_capacity(FRAMES);
    let mut prims = 0;
    for i in 0..WARM + FRAMES {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0))),
            time: Some(i as f64 / 60.0),
            ..Default::default()
        };
        let start = Instant::now();
        let out = ctx.run_pass(input, |ctx| {
            hud::draw(ctx, hud, &t, &|_| None);
            if let Some(a) = act {
                activity::draw(ctx, a, &t, &|_| None);
            }
        });
        let p = ctx.tessellate(out.shapes, 1.0);
        let us = start.elapsed().as_secs_f64() * 1e6;
        if i >= WARM {
            times.push(us);
            prims = p
                .iter()
                .map(|c| match &c.primitive {
                    egui::epaint::Primitive::Mesh(m) => m.indices.len() / 3,
                    _ => 0,
                })
                .sum();
        }
    }
    times.sort_by(f64::total_cmp);
    (times[times.len() / 2], prims)
}

fn main() {
    let base = hud::demo_state(0.0);
    let cases: [(&str, Option<ActivityHud>); 5] = [
        ("driving HUD only", None),
        ("+ Quarry Rush", Some(activity::demo_quarry(0.0))),
        ("+ Scrapyard Brawl", Some(activity::demo_brawl(0.0, false))),
        (
            "+ Brawl, scoreboard held",
            Some(activity::demo_brawl(0.0, true)),
        ),
        ("+ Brawl, end screen", Some(activity::demo_brawl_end(0.0))),
    ];
    // Warm the engine (a JIT, on wasm) before the first timed case.
    frame_us(&base, None);
    let mut base_us = None;
    println!("| Case | Median µs per frame | Activity HUD µs | Triangles |");
    println!("| --- | --- | --- | --- |");
    for (name, act) in &cases {
        let (us, tris) = frame_us(&base, act.as_ref());
        let base_us = *base_us.get_or_insert(us);
        println!(
            "| {name} | {us:.0} | {:.0} | {tris} |",
            (us - base_us).max(0.0)
        );
    }
}
