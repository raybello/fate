//! FATE-107 acceptance: Ackermann steering, the bump course and steady-state
//! cornering on the art pickup. Set `FATE_CHART_DIR` to write the chart data
//! as CSV files there.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::content;
use fate_game::scenarios::{
    COURSE_END, HUMP, HUMP_AT, KERB, PICKUP, POTHOLE, POTHOLES, PickupProbe, PickupTest,
    PickupTestKind, Scenario, WASHBOARD,
};
use fate_game::vehicle::Vehicles;
use fate_sim::vehicle::VehicleDef;

fn run(kind: PickupTestKind, def: Option<VehicleDef>) -> (App, PickupProbe) {
    let mut s = PickupTest(kind);
    let mut app = App::new();
    s.build_with(&mut app, 1, None, def);
    for t in 0..s.default_ticks() {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    let probe = app.world.resource::<PickupProbe>().clone();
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

/// Mean absolute front slip angle (deg) over the steady part of the turn,
/// and the frame path's turning diameter (m) from a least-squares circle.
fn turn_metrics(p: &PickupProbe) -> (f32, f32, f32) {
    let w = 700..p.pos.len();
    let n = w.len() as f32;
    let mut slip = [0.0_f32; 2];
    for t in w.clone() {
        for (k, s) in slip.iter_mut().enumerate() {
            *s += p.wheels[t][k].tan_alpha.atan().abs().to_degrees() / n;
        }
    }
    // Kåsa circle fit: x² + z² + a x + b z + c = 0.
    let (mut sxx, mut sxz, mut szz, mut sx, mut sz) = (0.0f64, 0.0, 0.0, 0.0, 0.0);
    let (mut sxr, mut szr, mut sr) = (0.0f64, 0.0, 0.0);
    for t in w.clone() {
        let (x, z) = (p.pos[t].x as f64, p.pos[t].z as f64);
        let r = x * x + z * z;
        sxx += x * x;
        sxz += x * z;
        szz += z * z;
        sx += x;
        sz += z;
        sxr += x * r;
        szr += z * r;
        sr += r;
    }
    let nn = n as f64;
    // Normal equations for (a, b, c).
    let m = [[sxx, sxz, sx], [sxz, szz, sz], [sx, sz, nn]];
    let rhs = [-sxr, -szr, -sr];
    let det = |m: [[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(m);
    let solve = |col: usize| {
        let mut mm = m;
        for (row, r) in mm.iter_mut().enumerate() {
            r[col] = rhs[row];
        }
        det(mm) / d
    };
    let (a, b, c) = (solve(0), solve(1), solve(2));
    let radius = ((a * a + b * b) / 4.0 - c).sqrt() as f32;
    (slip[0], slip[1], 2.0 * radius)
}

fn with_ackermann(pct: f32) -> VehicleDef {
    let mut def = content::vehicle(PICKUP).expect("pickup");
    def.controller
        .as_mut()
        .expect("controller")
        .steering
        .ackermann_pct = pct;
    def
}

/// Turn circle: at 2.5 m/s and full lock, the front tyres slip at most 1°
/// with full Ackermann, against several degrees with parallel steering.
#[test]
fn turn_circle_ackermann() {
    let mut rows = Vec::new();
    let mut at = std::collections::BTreeMap::new();
    for pct in [-50.0, 0.0, 25.0, 50.0, 75.0, 100.0, 125.0] {
        let (_app, p) = run(PickupTestKind::TurnCircle, Some(with_ackermann(pct)));
        let (fl, fr, dia) = turn_metrics(&p);
        let err = p.joint_error.iter().copied().fold(0.0, f32::max);
        eprintln!(
            "turn circle: Ackermann {pct:>4}%: slip fl {fl:.2}° fr {fr:.2}°, frame path diameter {dia:.2} m, max joint error {:.2} mm",
            err * 1e3
        );
        rows.push(format!("{pct},{fl:.3},{fr:.3},{dia:.3}"));
        at.insert(pct as i32, (fl.max(fr), dia));
        assert!(err < 0.02);
    }
    chart(
        "turn_circle.csv",
        "ackermann_pct,slip_fl_deg,slip_fr_deg,diameter_m",
        rows,
    );
    let (full, _) = at[&100];
    let (parallel, _) = at[&0];
    assert!(full <= 1.0, "front slip {full}° at 100% Ackermann");
    assert!(
        parallel > full,
        "parallel {parallel}° should scrub more than Ackermann {full}°"
    );
}

/// Distance along the course (m) of the frame on tick `t`.
fn dist(p: &PickupProbe, t: usize) -> f32 {
    p.pos[0].z - p.pos[t].z
}

/// Seconds after the frame passes `exit` until the body's pitch and roll
/// rates, over 0.1 s, stay below 3°/s. The window ends 2 s after the exit
/// or 3 m before the next feature's front-wheel contact, whichever is first.
fn settle_s(p: &PickupProbe, exit: f32, next: f32) -> f32 {
    let t1 = (0..p.pos.len())
        .find(|&t| dist(p, t) >= exit)
        .expect("passed feature");
    let end = (t1..p.pos.len() - 6)
        .find(|&t| dist(p, t) >= next - 3.0 || t >= t1 + 120)
        .unwrap_or(p.pos.len() - 6);
    let mut last_bad = t1;
    for t in t1..end {
        let rate = |v: &[f32]| ((v[t + 6] - v[t]) * 10.0).abs().to_degrees();
        if rate(&p.roll) > 3.0 || rate(&p.pitch) > 3.0 {
            last_bad = t + 1;
        }
    }
    (last_bad - t1) as f32 / 60.0
}

fn bump_course(kind: PickupTestKind, label: &str) {
    let (app, p) = run(kind, None);
    let wheelbase = app.world.resource::<Vehicles>().0[0].steer_geometry.0;
    // Contact over the course, from 10 m before the hump to past the end.
    let on_course: Vec<usize> = (0..p.pos.len())
        .filter(|&t| (HUMP_AT - 10.0..COURSE_END + 10.0).contains(&dist(&p, t)))
        .collect();
    assert!(
        dist(&p, p.pos.len() - 1) > COURSE_END + 10.0,
        "{label}: did not finish the course"
    );
    let contact: Vec<f32> = (0..4)
        .map(|k| {
            on_course
                .iter()
                .filter(|&&t| p.wheels[t][k].contact)
                .count() as f32
                / on_course.len() as f32
        })
        .collect();
    // Bottoming: an arm at its 0.35 rad limit with no end stop touching.
    let mut hard = 0;
    let mut stops = 0;
    let mut peak_c = 0.0_f32;
    for w in &p.wheels {
        for s in w {
            let sp = &s.susp;
            peak_c = peak_c.max(sp.compression_m);
            if sp.bump_stop || sp.droop_stop {
                stops += 1;
            }
            if sp.arm_angle.abs() >= 0.345 && !(sp.bump_stop || sp.droop_stop) {
                hard += 1;
            }
        }
    }
    // Rear axle clear of each feature: its end plus the wheelbase and 1 m.
    let clear = wheelbase + 1.0;
    let settles = [
        ("hump", HUMP_AT + HUMP.0 + clear, KERB.0),
        ("kerb", KERB.1 + clear, WASHBOARD.0),
        ("washboard", WASHBOARD.1 + clear, POTHOLES[0]),
        ("pothole left", POTHOLES[0] + POTHOLE.0 + clear, POTHOLES[1]),
        (
            "pothole right",
            POTHOLES[1] + POTHOLE.0 + clear,
            COURSE_END + 100.0,
        ),
    ]
    .map(|(n, exit, next)| (n, settle_s(&p, exit, next)));
    let err = p.joint_error.iter().copied().fold(0.0, f32::max);
    eprintln!(
        "{label}: contact fl {:.1}% fr {:.1}% rl {:.1}% rr {:.1}%, max joint error {:.2} mm, end-stop ticks {stops}, hard-limit ticks {hard}, peak compression {:.3} m, settle {}",
        contact[0] * 100.0,
        contact[1] * 100.0,
        contact[2] * 100.0,
        contact[3] * 100.0,
        err * 1e3,
        peak_c,
        settles
            .iter()
            .map(|(n, s)| format!("{n} {s:.2} s"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    // Chart data: front-left travel and body vertical acceleration by distance.
    chart(
        &format!("{label}.csv"),
        "distance_m,travel_fl_m,travel_rr_m,accel_y_g,contact,pitch_deg,roll_deg",
        (1..p.pos.len() - 1)
            .filter(|&t| (HUMP_AT - 20.0..COURSE_END + 20.0).contains(&dist(&p, t)))
            .map(|t| {
                let ay = (p.vel[t + 1].y - p.vel[t - 1].y) * 30.0 / 9.81;
                let contact: String = p.wheels[t]
                    .iter()
                    .map(|w| if w.contact { '1' } else { '0' })
                    .collect();
                format!(
                    "{:.2},{:.4},{:.4},{:.3},{contact},{:.3},{:.3}",
                    dist(&p, t),
                    p.wheels[t][0].susp.travel_m,
                    p.wheels[t][3].susp.travel_m,
                    ay,
                    p.pitch[t].to_degrees(),
                    p.roll[t].to_degrees()
                )
            }),
    );
    // At least 95% contact, except the kerb-side (right) wheels at 90 km/h:
    // a rigid tyre striking the sharp 10 cm kerb at 25 m/s is briefly
    // airborne, as a real pickup is, so those need 93% (decided on FATE-107).
    for (k, c) in contact.iter().enumerate() {
        let kerb_side = k == 1 || k == 3;
        let bar = if kind == PickupTestKind::Bumps90 && kerb_side {
            0.93
        } else {
            0.95
        };
        assert!(*c >= bar, "{label}: wheel {k} in contact {c}, below {bar}");
    }
    assert!(err <= 0.02, "{label}: joint error {err}");
    assert_eq!(hard, 0, "{label}: bottomed without an end stop");
    for (n, s) in settles {
        assert!(s <= 1.0, "{label}: {n} took {s} s to settle");
    }
}

/// Bump course at 30 km/h.
#[test]
fn bump_course_30() {
    bump_course(PickupTestKind::Bumps30, "bumps_30");
}

/// Bump course at 60 km/h.
#[test]
fn bump_course_60() {
    bump_course(PickupTestKind::Bumps60, "bumps_60");
}

/// Bump course at 90 km/h.
#[test]
fn bump_course_90() {
    bump_course(PickupTestKind::Bumps90, "bumps_90");
}

/// Least-squares slope of `y` against `x`.
fn slope(pts: &[(f32, f32)]) -> f32 {
    let n = pts.len() as f32;
    let mx = pts.iter().map(|p| p.0).sum::<f32>() / n;
    let my = pts.iter().map(|p| p.1).sum::<f32>() / n;
    let sxy: f32 = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let sxx: f32 = pts.iter().map(|p| (p.0 - mx) * (p.0 - mx)).sum();
    sxy / sxx
}

/// Steady-state cornering on the skidpad: the roll gradient is 4–6°/g, and
/// the lateral load transfer matches `m a_y h / T` within 25%.
#[test]
fn steady_cornering() {
    let (app, p) = run(PickupTestKind::Skidpad, None);
    let v = app.world.resource::<Vehicles>();
    let e = &v.0[0];
    // Mass and centre-of-mass height above the ground (body origins, from
    // the rest poses and the settled frame height), and the wheel track.
    let a = &e.assembly;
    let frame_y = a.parts[0].pose_vs.pos.y;
    let (mut m, mut my) = (0.0_f32, 0.0_f32);
    for part in a.parts.iter().filter(|p| p.attached) {
        m += part.mass;
        my += part.mass * (part.pose_vs.pos.y - frame_y);
    }
    let h = p.pos[100].y + my / m;
    let wheel_x = |i: usize| a.parts[a.wheels[i].part].pose_vs.pos.x;
    let track = 0.5 * ((wheel_x(1) - wheel_x(0)) + (wheel_x(3) - wheel_x(2)));
    let mut roll_pts = Vec::new();
    let mut us_pts = Vec::new();
    let mut lt_pts = Vec::new();
    let mut rows = Vec::new();
    // Up to the limit: stop when a rear tyre first slides past 6°, or (an
    // understeering car, whose rear never slides) once the lateral
    // acceleration has fallen 5% below its peak.
    let ay_at = |t: usize| (p.vel[t].length() * p.yaw_rate[t]).abs() / 9.81;
    let mut peak = 0.0_f32;
    let limit = (120..p.pos.len())
        .find(|&t| {
            peak = peak.max(ay_at(t));
            (2..4).any(|i| p.wheels[t][i].tan_alpha.atan().abs() > 6f32.to_radians())
                || (peak > 0.3 && ay_at(t) < 0.95 * peak)
        })
        .unwrap_or(p.pos.len());
    for t in (120..limit).step_by(6) {
        let speed = p.vel[t].length();
        let r = p.yaw_rate[t];
        let ay = (speed * r).abs() / 9.81;
        if !(0.05..0.65).contains(&ay) {
            continue;
        }
        let roll = p.roll[t].abs().to_degrees();
        let w = &p.wheels[t];
        // Understeer: mean front slip angle minus mean rear, deg.
        let alpha = |i: usize| w[i].tan_alpha.atan().abs().to_degrees();
        let us = 0.5 * (alpha(0) + alpha(1)) - 0.5 * (alpha(2) + alpha(3));
        // Turning right: the left wheels are outside.
        let dfz = 0.5 * ((w[0].fz + w[2].fz) - (w[1].fz + w[3].fz));
        let theory = m * ay * 9.81 * h / track;
        roll_pts.push((ay, roll));
        us_pts.push((ay, us));
        lt_pts.push((theory, dfz));
        rows.push(format!("{ay:.3},{roll:.3},{us:.3},{dfz:.1},{theory:.1}"));
    }
    let roll_grad = slope(&roll_pts);
    let us_grad = slope(&us_pts);
    let lt = slope(&lt_pts);
    eprintln!(
        "steady cornering: roll gradient {roll_grad:.2}°/g, understeer gradient {us_grad:.2}°/g, load transfer {lt:.2} of m a_y h / T (m {m:.0} kg, h {h:.3} m, T {track:.3} m), {} points up to {:.1} s",
        roll_pts.len(),
        limit as f32 / 60.0
    );
    chart(
        "cornering.csv",
        "ay_g,roll_deg,understeer_deg,dfz_n,dfz_theory_n",
        rows,
    );
    assert!(
        (4.0..=6.0).contains(&roll_grad),
        "roll gradient {roll_grad}°/g"
    );
    assert!((0.75..=1.25).contains(&lt), "load transfer ratio {lt}");
    assert!(us_grad > 0.0, "oversteer: understeer gradient {us_grad}°/g");
}
