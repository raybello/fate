//! FATE-98 acceptance: the garage screen opens in 200 ms or less with 20
//! vehicles and 500 items, in store mode. Headless and natively, through
//! the client's real code: the garage at the pad (`test.garage`) holding 20
//! vehicles and 500 items, `StoreMode` on (the projection the store fills,
//! and the store's repair rule for each card). "Open" is the first frame:
//! the roster's view (`garage_roster::build`), its egui pass and
//! tessellation, and the focus event that puts the first vehicle on the pad
//! (`garage::swap_in`). The renderer's model upload is not counted (no GPU
//! here). Also reports the steady cost of a frame with the roster open.
//!
//! cargo run --release -p fate-client-web --example garage_open_bench -- [--out garage.json]

use std::time::Instant;

use fate_client_web::demo::garage_roster::{self, ViewCache};
use fate_core::App;
use fate_game::garage::roster::{self, Context};
use fate_game::garage::store::StoreMode;
use fate_game::garage::{self, Garage, GarageRules};
use fate_game::items::Inventory;
use fate_game::scenarios::{GaragePad, Scenario};
use fate_ui::input::ActionState;
use fate_ui::roster::{RosterMode, RosterScreen};
use fate_ui::theme::Theme;

const VEHICLES: usize = 20;
const ITEMS: usize = 500;
/// The settlement tier whose capacity holds 20 (6 + 2 per tier).
const TIER: u8 = 7;
/// Frames timed with the roster open, after the first.
const FRAMES: usize = 30;

const KINDS: [&str; 6] = [
    "vehicle.sedan",
    "vehicle.panel_van",
    "vehicle.ambulance",
    "vehicle.police_sedan",
    "vehicle.box_truck",
    "vehicle.pickup_4x4_art",
];

/// The scene's garage replaced by 20 vehicles (some with worn tyres, so the
/// cards carry repair bills) and an inventory of 500 items.
fn fill(app: &mut App) {
    let cx = Context {
        rules: GarageRules::builtin(),
        lib: garage::library(),
        tier: TIER,
    };
    let w = &mut app.world;
    let mut g = w.resource::<Garage>().clone();
    let mut inv = w.resource::<Inventory>().clone();
    let mut k = 0;
    while g.vehicles.len() < VEHICLES {
        let kind = KINDS[k % KINDS.len()];
        roster::grant_stock(&mut g, &mut inv, cx, &format!("Rig {k}"), kind).expect("room");
        k += 1;
    }
    for (i, v) in g.vehicles.iter_mut().enumerate() {
        if i % 2 == 0 {
            for item in v.loadout.fitted.values_mut() {
                if item.archetype.starts_with("tire.") {
                    item.health = 0.6;
                }
            }
        }
    }
    let parts: Vec<_> = g
        .vehicles
        .iter()
        .flat_map(|v| v.loadout.fitted.values().cloned())
        .collect();
    let mut i = 0;
    while inv.items.len() < ITEMS {
        let mut item = parts[i % parts.len()].clone();
        inv.next_instance += 1;
        item.instance_id = inv.next_instance;
        item.flags = 0;
        inv.items.push(item);
        i += 1;
    }
    w.insert_resource(g);
    w.insert_resource(inv);
    w.insert_resource(StoreMode(true));
}

/// One egui pass of the roster, tessellated, as the client draws it.
fn frame(
    ctx: &egui::Context,
    screen: &mut RosterScreen,
    view: &fate_ui::roster::RosterView,
    theme: &Theme,
) -> Vec<fate_ui::roster::RosterEvent> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1600.0, 900.0),
        )),
        ..Default::default()
    };
    let mut events = Vec::new();
    let out = ctx.run_pass(raw, |ctx| {
        events = screen.draw(ctx, &ActionState::default(), view, theme, &|_| None);
    });
    let _ = ctx.tessellate(out.shapes, out.pixels_per_point);
    events
}

/// One run: the open time and the median steady frame, ms.
fn run() -> (f64, f64) {
    let mut app = App::new();
    GaragePad(false).build(&mut app, 1);
    app.step_ticks(30);
    fill(&mut app);
    assert_eq!(app.world.resource::<Garage>().vehicles.len(), VEHICLES);
    assert_eq!(app.world.resource::<Inventory>().items.len(), ITEMS);
    let ctx = egui::Context::default();
    let theme = Theme::default();
    fate_ui::theme::install(&ctx, &theme);
    let mut screen = RosterScreen::default();
    let mut cache = ViewCache::default();

    // The first frame: the view from scratch, drawn, and the focus swap.
    let t0 = Instant::now();
    let view = garage_roster::build_cached(&mut app.world, &mut cache, RosterMode::Manage, None);
    for e in frame(&ctx, &mut screen, &view, &theme) {
        garage_roster::apply(&mut app.world, 0, &e, None).expect("focus");
    }
    let open = t0.elapsed().as_secs_f64() * 1e3;
    assert_eq!(view.cards.len(), VEHICLES);

    // Then frames with the roster open; the sim steps between them (not
    // timed), as in play, so a system that touched the garage or the
    // inventory every tick would show here as a rebuild each frame.
    let mut ms: Vec<f64> = (0..FRAMES)
        .map(|_| {
            app.step_ticks(1);
            let t = Instant::now();
            let view =
                garage_roster::build_cached(&mut app.world, &mut cache, RosterMode::Manage, None);
            frame(&ctx, &mut screen, &view, &theme);
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    ms.sort_by(f64::total_cmp);
    (open, ms[FRAMES / 2])
}

fn main() {
    let out = std::env::args().skip_while(|a| a != "--out").nth(1);
    let mut runs: Vec<(f64, f64)> = (0..3).map(|_| run()).collect();
    runs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (open, _) = runs[1];
    let mut frames: Vec<f64> = runs.iter().map(|r| r.1).collect();
    frames.sort_by(f64::total_cmp);
    let r4 = |v: f64| (v * 1e4).round() / 1e4;
    let json = format!(
        "{{\"garage_open_ms\": {:.4}, \"runs_open_ms\": {:?}, \"garage_frame_ms\": {:.4}, \"vehicles\": {VEHICLES}, \"items\": {ITEMS}, \"platform\": \"{}-{}\"}}",
        open,
        runs.iter().map(|r| r4(r.0)).collect::<Vec<_>>(),
        frames[1],
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("{json}");
    if let Some(p) = out {
        std::fs::write(p, json + "\n").expect("write --out");
    }
}
