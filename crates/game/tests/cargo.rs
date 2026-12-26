//! FATE-32 acceptance: cargo in the art pickup's bed (spec 06b §11 and the
//! owner's additions on FATE-32). Set `FATE_CHART_DIR` to write chart data.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::scenarios::{CargoProbe, CargoTest, CargoTestKind, Scenario};

fn run(kind: CargoTestKind) -> (App, CargoProbe) {
    let mut s = CargoTest(kind);
    let mut app = App::new();
    s.build(&mut app, 1);
    for t in 0..s.default_ticks() {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    let probe = app.world.resource::<CargoProbe>().clone();
    (app, probe)
}

fn chart(name: &str, header: &str, rows: impl IntoIterator<Item = String>) {
    let Ok(dir) = std::env::var("FATE_CHART_DIR") else {
        return;
    };
    let mut out = String::from(header);
    out.push('\n');
    for r in rows {
        out.push_str(&r);
        out.push('\n');
    }
    std::fs::write(std::path::Path::new(&dir).join(name), out).expect("write chart data");
}

/// Off-road (06b §11): 10 crates for 2 minutes at 40 km/h. Strapped crates
/// stay in, and at least 80% of the crates in the bed are welded while cruising.
#[test]
fn offroad() {
    let (_app, p) = run(CargoTestKind::Offroad);
    let cruise = p
        .speed
        .iter()
        .position(|&v| v >= 0.95 * 40.0 / 3.6)
        .expect("reached 40 km/h");
    let (mut welded, mut live) = (0u64, 0u64);
    for t in cruise..p.speed.len() {
        welded += p.welded[t] as u64;
        live += p.live[t] as u64;
    }
    let share = welded as f32 / live.max(1) as f32;
    let last = p.speed.len() - 1;
    eprintln!(
        "offroad: cruising from {:.1} s, welded {:.1}% of item-ticks, strapped {} → {}, fallen {}, live at the end {}",
        cruise as f32 / 60.0,
        share * 100.0,
        p.strapped[0],
        p.strapped[last],
        p.fallen[last],
        p.live[last]
    );
    chart(
        "cargo_offroad.csv",
        "t_s,welded,live",
        (0..p.speed.len())
            .step_by(30)
            .map(|t| format!("{:.1},{},{}", t as f32 / 60.0, p.welded[t], p.live[t])),
    );
    assert_eq!(p.strapped[last], p.strapped[0], "a strap broke");
    assert!(share >= 0.8, "welded share {share}");
}

/// Hard braking from 60 km/h: the loose crates slide forward, the front pair
/// into the headboard.
#[test]
fn brake() {
    let (_app, p) = run(CargoTestKind::Brake);
    let first = &p.local[0];
    let last = p.local.last().expect("ticks");
    let dz: Vec<f32> = first.iter().zip(last).map(|(a, b)| b.z - a.z).collect();
    eprintln!(
        "brake: slide along the bed {dz:?} m, final z {:?}",
        last.iter().map(|v| v.z).collect::<Vec<_>>()
    );
    chart(
        "cargo_brake.csv",
        "t_s,speed_kmh,crate_z_m",
        (600..p.speed.len()).step_by(3).map(|t| {
            format!(
                "{:.2},{:.1},{:.3}",
                t as f32 / 60.0,
                p.speed[t] * 3.6,
                p.local[t][0].z
            )
        }),
    );
    // The headboard's inner face is at z −1.218 in the bed frame; a small
    // crate is 0.5 m long.
    for (k, end) in last.iter().enumerate().take(2) {
        assert!(end.z < -0.9, "front crate {k} stopped at z {}", end.z);
    }
    for (k, d) in dz.iter().enumerate().skip(2) {
        assert!(*d < -0.3, "back crate {k} slid only {d} m");
    }
}

/// Full lock at 50 km/h: the loose crates slide sideways.
#[test]
fn turn() {
    let (_app, p) = run(CargoTestKind::Turn);
    let first = &p.local[0];
    let peak: Vec<f32> = (0..first.len())
        .map(|k| {
            p.local
                .iter()
                .filter(|l| l.len() == first.len())
                .map(|l| (l[k].x - first[k].x).abs())
                .fold(0.0, f32::max)
        })
        .collect();
    eprintln!("turn: largest sideways slide {peak:?} m");
    for (k, d) in peak.iter().enumerate() {
        assert!(*d > 0.2, "crate {k} slid {d} m sideways");
    }
}

/// Over a 6 cm hump at 60 km/h the loose crates leave the floor.
#[test]
fn bump() {
    let (_app, p) = run(CargoTestKind::Bump);
    let first = &p.local[0];
    let lift: Vec<f32> = (0..first.len())
        .map(|k| {
            p.local
                .iter()
                .map(|l| l[k].y - first[k].y)
                .fold(0.0, f32::max)
        })
        .collect();
    let last = p.speed.len() - 1;
    eprintln!(
        "bump: largest lift {lift:?} m, welded at the end {} of {}",
        p.welded[last], p.live[last]
    );
    for (k, d) in lift.iter().enumerate() {
        assert!(*d > 0.01, "crate {k} lifted {d} m");
    }
}

/// Tilt (FATE-32): with the tailgate off, loose crates (μ 0.6) start to slide
/// near 31° and fall out; strapped crates stay.
#[test]
fn tilt() {
    let (_app, p) = run(CargoTestKind::Tilt);
    let first = p.local[0].clone();
    let mut onset = vec![None; first.len()];
    for t in 0..p.local.len() {
        if p.local[t].len() != first.len() {
            break;
        }
        for k in 0..first.len() {
            if onset[k].is_none() && p.local[t][k].distance(first[k]) > 0.02 {
                onset[k] = Some(p.tilt_deg[t]);
            }
        }
    }
    let last = p.local.len() - 1;
    eprintln!(
        "tilt: slide onset {onset:?} deg, fallen {}, strapped left {}",
        p.fallen[last], p.strapped[last]
    );
    chart(
        "cargo_tilt.csv",
        "tilt_deg,loose_z_m,strapped_z_m",
        (0..p.local.len())
            .step_by(30)
            .filter(|&t| p.local[t].len() == first.len())
            .map(|t| {
                format!(
                    "{:.1},{:.3},{:.3}",
                    p.tilt_deg[t], p.local[t][2].z, p.local[t][0].z
                )
            }),
    );
    for (k, a) in onset.iter().enumerate().skip(2) {
        let a = a.expect("loose crate slid");
        assert!((29.0..=34.5).contains(&a), "loose crate {k} slid at {a}°");
    }
    // Strapped crates take up the 5 cm of slack, and no more.
    for k in 0..2 {
        let moved = p.local[last][k].distance(first[k]);
        assert!(moved < 0.12, "strapped crate {k} moved {moved} m");
    }
    assert_eq!(p.fallen[last], 2, "both loose crates fall out");
    assert_eq!(p.strapped[last], 2);
}

/// The manifest round-trips through stowing and respawning within 1 cm.
#[test]
fn stow_round_trip() {
    let (_app, p) = run(CargoTestKind::Stow);
    let stow = p.stowed.iter().position(|&s| s).expect("stowed");
    let respawn = (stow..p.stowed.len())
        .find(|&t| !p.stowed[t])
        .expect("respawned");
    let before = &p.local[stow - 1];
    let after = &p.local[respawn];
    let err = before
        .iter()
        .zip(after)
        .map(|(a, b)| a.distance(*b))
        .fold(0.0, f32::max);
    eprintln!(
        "stow: stowed at {:.1} s, respawned at {:.1} s, {} items, largest move {:.2} mm",
        stow as f32 / 60.0,
        respawn as f32 / 60.0,
        after.len(),
        err * 1e3
    );
    assert_eq!(before.len(), after.len());
    assert!(err < 0.01, "moved {err} m through stow and respawn");
}
