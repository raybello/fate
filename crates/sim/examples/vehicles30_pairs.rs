//! Contact-pair census for `bench.vehicles30` (FATE-13): which collider kinds the
//! narrow phase is working on, sampled every 60 ticks over the first 30 s. Input
//! for the Rapier optimisation pass; see docs/specs/physics-benchmark.md.
//!
//! `cargo run -p fate-sim --release --example vehicles30_pairs`
//!
//! Reaches into rapier through `RapierWorld::raw`, so it is Rapier-only.

use std::collections::BTreeMap;

use fate_sim::bench::{SceneParams, vehicles30};
use fate_sim::{PhysicsWorld, RapierWorld, StepConfig};
use rapier3d::prelude::{Collider, ShapeType};

/// A coarse label for a collider from its shape and collision group.
fn kind(c: &Collider) -> &'static str {
    let g = c.collision_groups().memberships.bits();
    match c.shape().shape_type() {
        ShapeType::TriMesh => "terrain-trimesh",
        ShapeType::Cylinder => "wheel-cyl",
        ShapeType::ConvexPolyhedron => "ramp",
        ShapeType::Cuboid if g & 1 != 0 => "wall",
        ShapeType::Cuboid if g & 4 != 0 => "cargo",
        ShapeType::Cuboid => "chassis-box",
        ShapeType::Ball => "hub-ball",
        _ => "other",
    }
}
fn main() {
    let mut w = RapierWorld::new();
    let mut sc = vehicles30(&mut w, &SceneParams::default());
    let cfg = StepConfig::default();
    let mut ev = Vec::new();
    let mut acc: BTreeMap<(String, bool), (u64, u64, u64)> = BTreeMap::new();
    let mut samples = 0;
    for t in 0..1800 {
        sc.drive(&mut w, t);
        w.step(&cfg, &mut ev);
        if t % 60 == 59 {
            samples += 1;
            let raw = w.raw();
            for p in raw.narrow_phase.contact_pairs() {
                let (a, b) = (&raw.colliders[p.collider1], &raw.colliders[p.collider2]);
                let (mut ka, mut kb) = (kind(a), kind(b));
                if ka > kb {
                    std::mem::swap(&mut ka, &mut kb);
                }
                let same_body = a.parent().is_some() && a.parent() == b.parent();
                let pts: usize = p.manifolds().iter().map(|m| m.points.len()).sum();
                let e = acc.entry((format!("{ka} × {kb}"), same_body)).or_default();
                e.0 += 1;
                e.1 += p.has_any_active_contact() as u64;
                e.2 += pts as u64;
            }
        }
    }
    println!(
        "per-sample averages over {samples} samples (ticks 60..1800); pairs = narrow-phase pairs, touching = with an active contact, points = contact points"
    );
    println!(
        "{:<34} {:>9} {:>9} {:>9}",
        "pair", "pairs", "touching", "points"
    );
    for ((k, same), (n, act, pts)) in acc {
        println!(
            "{:<34} {:>9.0} {:>9.0} {:>9.0}{}",
            k,
            n as f64 / samples as f64,
            act as f64 / samples as f64,
            pts as f64 / samples as f64,
            if same { "  (same body)" } else { "" }
        );
    }
}
