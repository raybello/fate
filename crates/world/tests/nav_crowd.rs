//! Swarms on the navmesh (FATE-126).

use fate_core::Vec3;
use fate_world::nav::{self, AgentParams, Crowd, Goal, NavMesh, TileCoord, TileInput, move_along};
use fate_world::voxel::quantise;

const DT: f32 = 1.0 / 60.0;
/// A Skitter.
const SKITTER: AgentParams = AgentParams {
    radius_m: 0.6,
    speed_mps: 14.0,
    accel_mps2: 20.0,
};

fn mesh(r: i64, f: impl Fn(Vec3) -> f32) -> NavMesh {
    let mut m = NavMesh::new();
    for z in -r..r {
        for x in -r..r {
            m.insert(tile(x, z, &f));
        }
    }
    m
}

fn tile(x: i64, z: i64, f: &impl Fn(Vec3) -> f32) -> std::sync::Arc<nav::NavTile> {
    let c = nav::config();
    let i = TileInput::from_fn(TileCoord::new(x, z), -1..=0, c, |x, y, z| {
        quantise(f(Vec3::new(x as f32, y as f32, z as f32) * 0.5) / 0.5)
    });
    nav::build_tile(&i, c).into()
}

fn open(p: Vec3) -> f32 {
    p.y - 1.0
}

/// A 3 m high wall along x = 0 with a 6 m gap (4 m of mesh) at z = 0.
fn gap(p: Vec3) -> f32 {
    let w = (p.x.abs() - 1.0).max(3.0 - p.z.abs()).max(p.y - 4.0);
    (p.y - 1.0).min(w)
}

/// `n` agents in a block around `(x, z)`, all going to `to`.
fn pack(m: &NavMesh, n: u32, x: f32, z: f32, to: Vec3) -> Crowd {
    let mut c = Crowd::new(nav::config().crowd);
    let side = (n as f32).sqrt().ceil() as u32;
    for i in 0..n {
        let p = Vec3::new(
            x + ((i % side) as f32 - side as f32 * 0.5) * 1.6,
            1.0,
            z + ((i / side) as f32 - side as f32 * 0.5) * 1.6,
        );
        assert!(c.add(m, i, p, SKITTER));
        c.get_mut(i).expect("added").goal = Goal::Go(to);
    }
    c
}

fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

/// The deepest overlap of any two agents, m.
fn overlap(c: &Crowd) -> f32 {
    let p: Vec<Vec3> = c.agents().map(|(_, a)| a.at.pos).collect();
    let mut worst: f32 = 0.0;
    for i in 0..p.len() {
        for j in 0..i {
            worst = worst.max(1.2 - flat(p[i] - p[j]).length());
        }
    }
    worst
}

#[test]
fn one_agent_walks_to_its_target_and_stops() {
    let m = mesh(3, gap);
    let to = Vec3::new(20.0, 1.0, -20.0);
    let mut c = pack(&m, 1, -20.0, -20.0, to);
    let mut ticks = 0;
    while flat(c.get(0).expect("there").at.pos - to).length() > 0.3 {
        c.update(&m, DT);
        ticks += 1;
        assert!(ticks < 600, "{:?}", c.get(0));
    }
    // About 57 m around the wall at 14 m/s, plus getting going and braking.
    assert!((240..330).contains(&ticks), "{ticks} ticks");
    for _ in 0..60 {
        c.update(&m, DT);
    }
    let a = c.get(0).expect("there");
    assert!(flat(a.at.pos - to).length() < 0.3 && a.vel.length() < 0.5);
}

#[test]
fn a_swarm_squeezes_through_a_gap_without_overlapping() {
    let m = mesh(4, gap);
    let mut c = pack(&m, 60, -30.0, 0.0, Vec3::new(35.0, 1.0, 0.0));
    let mut worst: f32 = 0.0;
    let mut through = 0;
    for _ in 0..900 {
        c.update(&m, DT);
        worst = worst.max(overlap(&c));
        through = c.agents().filter(|(_, a)| a.at.pos.x > 2.0).count();
        for (i, a) in c.agents() {
            assert!(near_edge(&m, a), "{i} off the mesh");
            assert!(gap(a.at.pos + Vec3::Y) > 0.5, "{i} is in the wall");
        }
    }
    assert_eq!(through, 60, "everyone got through");
    assert!(worst < 0.45, "overlapped by {worst} m");
}

/// On its polygon's edge, give or take rounding.
fn near_edge(m: &NavMesh, a: &nav::Agent) -> bool {
    m.closest(a.at.poly, a.at.pos)
        .is_some_and(|c| flat(c - a.at.pos).length() < 1e-3)
}

#[test]
fn two_groups_pass_through_each_other() {
    let m = mesh(4, open);
    let mut c = pack(&m, 20, -30.0, 0.0, Vec3::new(30.0, 1.0, 0.0));
    let other = pack(&m, 20, 30.0, 0.0, Vec3::ZERO);
    for (i, a) in other.agents() {
        c.add(&m, 100 + i, a.at.pos, SKITTER);
        c.get_mut(100 + i).expect("added").goal = Goal::Go(Vec3::new(-30.0, 1.0, 0.0));
    }
    let mut worst: f32 = 0.0;
    for _ in 0..480 {
        c.update(&m, DT);
        worst = worst.max(overlap(&c));
        for (i, a) in c.agents() {
            let side = if i < 100 { 1.0 } else { -1.0 };
            // On the way, traffic slows an agent and moves it aside, but never
            // pushes it back faster than `push_mps`.
            if a.at.pos.x * side < 15.0 {
                let way = flat(Vec3::new(30.0 * side, 1.0, 0.0) - a.at.pos).normalize();
                assert!(
                    a.vel.dot(way) >= -c.cfg.push_mps,
                    "{i} at {:?} runs back at {:?}: {a:?}",
                    a.at.pos,
                    a.vel
                );
            }
        }
    }
    for (i, a) in c.agents() {
        let side = if i < 100 { 1.0 } else { -1.0 };
        assert!(a.at.pos.x * side > 20.0, "{i} is at {:?}", a.at.pos);
    }
    assert!(worst < 0.45, "overlapped by {worst} m");
}

#[test]
fn moving_into_a_wall_slides_along_it() {
    let m = mesh(2, gap);
    let from = m
        .nearest(Vec3::new(-5.0, 1.0, -10.0), Vec3::ONE)
        .expect("ground");
    let mut seen = Vec::new();
    let to = Vec3::new(5.0, 1.0, -6.5);
    let at = move_along(&m, from, to, &mut seen).expect("fresh");
    assert!((at.pos.x + 2.0).abs() < 0.3, "{at:?}");
    assert!((at.pos.z - to.z).abs() < 0.3, "{at:?}");
    assert_eq!((seen[0], *seen.last().expect("some")), (from.poly, at.poly));
}

#[test]
fn a_swarm_replans_when_the_ground_changes() {
    let mut m = mesh(3, open);
    let mut c = pack(&m, 24, -30.0, 0.0, Vec3::new(30.0, 1.0, 0.0));
    for _ in 0..60 {
        c.update(&m, DT);
    }
    // A wall with a gap goes up in front of them.
    for z in -3..3 {
        for x in -1..1 {
            m.insert(tile(x, z, &gap));
        }
    }
    for _ in 0..720 {
        assert!(c.update(&m, DT).is_empty());
    }
    assert!(c.agents().all(|(_, a)| a.at.pos.x > 20.0));
}

#[test]
fn runs_repeat_exactly_wherever_the_origin_is() {
    let run = || {
        let m = mesh(4, gap);
        let mut c = pack(&m, 40, -25.0, 5.0, Vec3::new(30.0, 1.0, -10.0));
        for _ in 0..300 {
            c.update(&m, DT);
        }
        c.agents().map(|(_, a)| (a.at, a.vel)).collect::<Vec<_>>()
    };
    assert_eq!(run(), run());
    // After a shift, everyone carries on.
    let mut m = mesh(4, gap);
    let mut c = pack(&m, 10, -25.0, 5.0, Vec3::new(30.0, 1.0, -10.0));
    for t in 0..480 {
        if t == 100 {
            m.set_origin(fate_core::math::I64Vec3::new(-1, 0, 2));
            c.shift(Vec3::new(16.0, 0.0, -32.0));
        }
        assert!(c.update(&m, DT).is_empty());
    }
    let to = Vec3::new(46.0, 1.0, -42.0);
    assert!(c.agents().all(|(_, a)| flat(a.at.pos - to).length() < 8.0));
}
