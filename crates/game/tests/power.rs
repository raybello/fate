//! FATE-97 acceptance (spec 07a §8; the owner's rule: an empty cell slows
//! the vehicle but never strands it). The art pickup on a long flat road:
//! driven empty it keeps 18 km/h or more for 5 minutes; limp mode starts at
//! 10%; a grid point charges at 50 kW within 1%; the range estimate lands
//! within 15% of the distance actually driven; a derelict generator tops the
//! cell up once by 25%.

use fate_core::{App, CurrentInputs, InputFrame, Quat, Vec3, WorldOrigin};
use fate_game::power::{self, PowerFile, PowerState};
use fate_game::vehicle::{self, DriverInput, Vehicles};
use fate_game::{garage, physics, possess};
use fate_sim::energy::CapAt;
use fate_sim::vehicle::Surface;
use fate_sim::{Isometry, PhysicsWorld};

/// The pickup on a flat 8 km square, heading towards −z.
fn scene() -> App {
    let mut app = App::new();
    physics::install(&mut app);
    vehicle::install(&mut app);
    let _ = fate_game::scenarios::fixed_box(
        &mut app,
        Vec3::new(4000.0, 0.5, 4000.0),
        Vec3::new(0.0, -0.5, -3800.0),
        Quat::IDENTITY,
        Surface::Asphalt,
    );
    let def = fate_game::content::vehicle("vehicle.pickup_4x4_art").unwrap();
    let e = vehicle::spawn_vehicle(
        &mut app,
        &def,
        garage::library(),
        Isometry::from_pos(Vec3::new(0.0, 0.05, 0.0)),
    )
    .unwrap();
    app.world.entity_mut(e).insert(DriverInput(0));
    app.world.init_resource::<CurrentInputs>();
    for _ in 0..30 {
        app.step_ticks(1);
    }
    app
}

fn throttle(t: f32) -> InputFrame {
    InputFrame {
        throttle: InputFrame::axis(t),
        ..Default::default()
    }
}

fn parked() -> InputFrame {
    InputFrame {
        brake: 255,
        buttons: vehicle::BUTTON_HANDBRAKE,
        ..Default::default()
    }
}

fn step(app: &mut App, f: InputFrame) {
    app.world.insert_resource(CurrentInputs(vec![f]));
    app.step_ticks(1);
}

fn tel(app: &App) -> fate_sim::drivetrain::DrivetrainTelemetry {
    let v = &app.world.resource::<Vehicles>().0[0];
    let (def, st) = v.drivetrain.as_ref().unwrap();
    st.telemetry(def)
}

fn speed_kmh(app: &App) -> f32 {
    let root = app.world.resource::<Vehicles>().0[0].assembly.root;
    app.world
        .resource::<physics::Physics>()
        .world
        .body_state(root)
        .lin_vel
        .length()
        * 3.6
}

fn pos(app: &App) -> Vec3 {
    let root = app.world.resource::<Vehicles>().0[0].assembly.root;
    app.world
        .resource::<physics::Physics>()
        .world
        .body_state(root)
        .pos
}

fn empty_cell_speed(seconds: usize) {
    let mut app = scene();
    garage::set_charge(&mut app.world, 0, 0.002);
    // Drain the last of it and get rolling.
    for _ in 0..10 * 60 {
        step(&mut app, throttle(1.0));
    }
    assert!(tel(&app).empty, "not empty yet: {:?}", tel(&app));
    let (mut slowest, mut fastest) = (f32::MAX, 0.0f32);
    for t in 0..seconds * 60 {
        step(&mut app, throttle(1.0));
        let v = speed_kmh(&app);
        slowest = slowest.min(v);
        if t > 60 * 60 {
            fastest = fastest.max(v);
        }
    }
    eprintln!(
        "empty: {slowest:.1} to {fastest:.1} km/h over {seconds} s, at {:.0} m",
        -pos(&app).z
    );
    assert!(slowest >= 18.0, "slowed to {slowest} km/h");
    // The governor: no faster than empty_top_kmh (22) and a little.
    assert!(fastest <= 23.0, "{fastest} km/h empty");
}

#[test]
fn an_empty_cell_keeps_18_km_h() {
    empty_cell_speed(65);
}

#[test]
#[ignore = "five-minute endurance acceptance runs in the weekly soak"]
fn an_empty_cell_keeps_18_km_h_for_five_minutes() {
    empty_cell_speed(300);
}

#[test]
fn limp_mode_starts_at_10_percent() {
    let mut app = scene();
    garage::set_charge(&mut app.world, 0, 0.102);
    assert!(!tel(&app).limp);
    let rated = {
        let v = &app.world.resource::<Vehicles>().0[0];
        v.drivetrain.as_ref().unwrap().0.engine.rated_kw()
    };
    let mut seen = None;
    for t in 0..60 * 60 {
        step(&mut app, throttle(1.0));
        let x = tel(&app);
        if x.limp {
            seen = Some((t, x.charge_frac));
            break;
        }
        assert!(x.charge_frac >= 0.1 - 1e-4, "no limp at {}", x.charge_frac);
    }
    let (_, frac) = seen.expect("limp mode started");
    assert!((0.099..0.1).contains(&frac), "limp at {frac}");
    // Then the engine's power stays within 15% of rated.
    for _ in 0..120 {
        step(&mut app, throttle(1.0));
        let x = tel(&app);
        assert!(
            x.wheel_kw <= 0.15 * rated + 0.01,
            "{} kW in limp mode",
            x.wheel_kw
        );
    }
}

#[test]
fn a_grid_point_charges_at_50_kw() {
    let mut app = scene();
    garage::set_charge(&mut app.world, 0, 0.5);
    for _ in 0..60 {
        step(&mut app, parked());
    }
    let at = WorldOrigin::default().to_world(pos(&app));
    power::spawn_grid_point(&mut app.world, at);
    step(&mut app, parked());
    let before = tel(&app).charge_kwh;
    let mut drawn_kwh = 0.0;
    let dt = 1.0 / 60.0;
    for _ in 0..60 * 60 {
        step(&mut app, parked());
        drawn_kwh += tel(&app).drain_kw * dt / 3600.0;
    }
    let gained = tel(&app).charge_kwh - before + drawn_kwh;
    let kw = gained * 60.0;
    eprintln!(
        "grid point: {kw:.3} kW (net {:.3} kWh in 60 s)",
        gained - drawn_kwh
    );
    let want = PowerFile::builtin().grid.charge_kw;
    assert!((kw - want).abs() <= 0.01 * want, "{kw} kW, want {want}");
    let r = app
        .world
        .resource::<PowerState>()
        .readout(app.world.resource::<Vehicles>().0[0].entity)
        .unwrap();
    assert_eq!(r.charging_kw, want);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "full drive runs in PR release acceptance")]
fn the_range_estimate_is_within_15_percent() {
    let mut app = scene();
    // Two minutes of steady driving: the averaging window (the last minute)
    // holds cruising only, not the pull away.
    for _ in 0..120 * 60 {
        step(&mut app, throttle(0.3));
    }
    let cap = {
        let v = &app.world.resource::<Vehicles>().0[0];
        v.drivetrain.as_ref().unwrap().0.battery.capacity_kwh
    };
    garage::set_charge(&mut app.world, 0, 0.03);
    step(&mut app, throttle(0.3));
    let e = app.world.resource::<Vehicles>().0[0].entity;
    let estimate = app
        .world
        .resource::<PowerState>()
        .readout(e)
        .unwrap()
        .range_km(tel(&app).charge_kwh)
        .expect("an estimate");
    let start = pos(&app);
    let mut ticks = 0;
    while !tel(&app).empty && ticks < 30 * 60 * 60 {
        step(&mut app, throttle(0.3));
        ticks += 1;
    }
    let actual = (pos(&app) - start).length() / 1000.0;
    eprintln!(
        "range: estimate {estimate:.2} km, actual {actual:.2} km ({:.1} min, cell {cap} kWh)",
        ticks as f32 / 3600.0
    );
    assert!(tel(&app).empty, "never emptied");
    assert!(
        (estimate - actual).abs() <= 0.15 * actual,
        "estimate {estimate} km, actual {actual} km"
    );
}

#[test]
fn a_derelict_generator_tops_up_once_by_25_percent() {
    let mut app = scene();
    let e = app.world.resource::<Vehicles>().0[0].entity;
    possess::install(&mut app, e);
    let g = power::spawn_generator(&mut app, Vec3::new(0.0, 0.0, -8.0));
    garage::set_charge(&mut app.world, 0, 0.3);
    let hold = InputFrame {
        buttons: possess::BUTTON_POSSESS,
        brake: 255,
        ..Default::default()
    };
    for _ in 0..70 {
        step(&mut app, hold);
    }
    assert_eq!(
        app.world.resource::<possess::Possession>().host,
        g,
        "not possessed"
    );
    let frac = tel(&app).charge_frac;
    assert!((frac - 0.55).abs() < 0.005, "charge {frac}");
    assert!(app.world.get::<power::GeneratorSpent>(g).is_some());
    // Once only: after it lets go, possessing it again gives nothing.
    for _ in 0..4 * 60 {
        step(&mut app, parked());
    }
    let before = tel(&app).charge_frac;
    for _ in 0..70 {
        step(&mut app, hold);
    }
    assert!(tel(&app).charge_frac <= before + 1e-4);
}

/// The steepest grade (rise over run) of Mission 1's settlement road over
/// any 4 m, across world seeds 1 to 10: the climb an empty cell must still
/// make.
fn steepest_road_grade() -> f32 {
    use fate_world::worldgen::Generator;
    let mut worst = 0.0f32;
    for seed in 1..=10 {
        let g = Generator::new(seed);
        let s = WorldOrigin::default().to_local(g.settlement());
        let (ex, ez) = (s.x, s.z);
        let len = (ex * ex + ez * ez).sqrt();
        let n = len as usize;
        let h = |d: f32| g.column(ex * d / len, ez * d / len).height;
        for i in 0..n.saturating_sub(4) {
            let d = i as f32;
            worst = worst.max((h(d + 4.0) - h(d)).abs() / 4.0);
        }
    }
    worst
}

/// The empty pickup's steady speed on a ramp of `grade`, km/h (1 = flat
/// means grade 0), after 40 s at full throttle from a standstill.
fn empty_speed_on(grade: f32, floor: f32, cap_at: CapAt) -> f32 {
    let mut app = App::new();
    physics::install(&mut app);
    vehicle::install(&mut app);
    let angle = libm::atanf(grade);
    // A ramp rising towards −z.
    let rot = Quat::from_rotation_x(angle);
    // The ramp's surface passes through the origin, rising along −z.
    let _ = fate_game::scenarios::fixed_box(
        &mut app,
        Vec3::new(30.0, 0.5, 400.0),
        rot * Vec3::new(0.0, -0.5, -380.0),
        rot,
        Surface::Asphalt,
    );
    let def = fate_game::content::vehicle("vehicle.pickup_4x4_art").unwrap();
    let e = vehicle::spawn_vehicle(
        &mut app,
        &def,
        garage::library(),
        Isometry {
            pos: Vec3::new(0.0, 0.3, 0.0),
            rot,
        },
    )
    .unwrap();
    app.world.entity_mut(e).insert(DriverInput(0));
    app.world.init_resource::<CurrentInputs>();
    {
        let mut vs = app.world.resource_mut::<Vehicles>();
        let (def, st) = vs.0[0].drivetrain.as_mut().unwrap();
        def.power.empty_power_frac = floor;
        def.power.cap_at = cap_at;
        st.charge_kwh = 0.0;
    }
    for t in 0..60 * 60 {
        step(&mut app, throttle(1.0));
        if std::env::var("FATE_TRACE").is_ok() && t % 600 == 0 {
            let tl = tel(&app);
            eprintln!(
                "  grade {grade} t {} s: {:.1} km/h at {:?}, gear {}, rpm {:.0}, kW {:.1}",
                t / 60,
                speed_kmh(&app),
                pos(&app),
                tl.gear,
                tl.rpm,
                tl.wheel_kw
            );
        }
    }
    let mut sum = 0.0;
    for _ in 0..5 * 60 {
        step(&mut app, throttle(1.0));
        sum += speed_kmh(&app);
    }
    sum / 300.0
}

/// Tiny's FATE-97 follow-up: the empty pickup climbs the steepest grade
/// on the road from the spawn to the settlement (Mission 1's drive and
/// Mission 2's camp), over ten world seeds.
#[test]
fn an_empty_pickup_climbs_the_steepest_road() {
    let g = steepest_road_grade();
    let v = empty_speed_on(g, 0.03, CapAt::Wheels);
    assert!(v >= 5.0, "{v:.1} km/h on the {:.1}% road", g * 100.0);
}

/// The steepest grade an empty pickup still climbs (documented in
/// `docs/design/power.md`: it moves up to 26% and stalls at 28%). At 24% it
/// still makes 2 km/h; the first model, capped at the engine, is stranded
/// there (and on anything over 2%).
#[test]
fn an_empty_pickup_climbs_24_percent_where_the_engine_cap_stalled() {
    let wheels = empty_speed_on(0.24, 0.03, CapAt::Wheels);
    assert!(wheels >= 2.0, "{wheels:.1} km/h at 24%");
    let engine = empty_speed_on(0.24, 0.03, CapAt::Engine);
    assert!(engine < 0.5, "the engine cap moved at {engine:.1} km/h");
}

#[test]
#[ignore = "a tuning sweep: cargo test --release --test power sweep -- --ignored --nocapture"]
fn sweep_the_empty_floor() {
    let g = steepest_road_grade();
    eprintln!("steepest road grade: {g:.3}");
    for floor in [0.02f32, 0.025, 0.03, 0.035, 0.04] {
        let flat = empty_speed_on(0.0, floor, CapAt::Wheels);
        let climb = empty_speed_on(g, floor, CapAt::Wheels);
        let c10 = empty_speed_on(0.10, floor, CapAt::Wheels);
        eprintln!(
            "floor {floor}: flat {flat:.1} km/h, road grade {climb:.1} km/h, 10% {c10:.1} km/h"
        );
    }
}

/// Speed against slope at the 3% floor, capped at the wheels and at the
/// engine: the chart in `docs/design/power.md`.
#[test]
#[ignore = "chart data: cargo test --release --test power slope_chart -- --ignored --nocapture"]
fn slope_chart() {
    eprintln!("grade,wheels_kmh,engine_kmh");
    for i in 0..=15 {
        let g = i as f32 * 0.02;
        let w = empty_speed_on(g, 0.03, CapAt::Wheels);
        let e = empty_speed_on(g, 0.03, CapAt::Engine);
        eprintln!("{g:.2},{w:.2},{e:.2}");
    }
}
