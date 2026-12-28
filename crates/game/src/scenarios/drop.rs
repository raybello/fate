//! `smoke.drop`: a dozen balls and boxes dropped onto a fixed ground slab.
//! The smallest scene that exercises contacts, sleeping and the hash.

use fate_core::rng::{self, Rng};
use fate_core::{App, InputFrame, Tick, Vec3};
use fate_sim::{BodyDesc, BodyKind, ColliderDesc, Isometry, PhysicsWorld, Shape};

use super::{Scenario, uniform};
use crate::physics::{self, Physics};

/// See the module docs.
#[derive(Default)]
pub struct SmokeDrop;

impl Scenario for SmokeDrop {
    fn id(&self) -> &'static str {
        "smoke.drop"
    }
    fn description(&self) -> &'static str {
        "12 balls and boxes dropped on a slab; contacts and sleeping"
    }
    fn default_ticks(&self) -> u32 {
        600
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        physics::install(app);
        let mut r = rng::stream(seed, rng::SCENARIO);
        let mut seen = Vec::new();
        let mut p = app.world.resource_mut::<Physics>();
        let w = &mut p.world;

        let ground = w.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos: Vec3::new(0.0, -0.5, 0.0),
            ..Default::default()
        });
        let slab = Shape::Cuboid(Vec3::new(20.0, 0.5, 20.0));
        w.add_collider(ground, &ColliderDesc::new(slab.clone()));
        seen.push((ground, BodyKind::Fixed, slab));

        for i in 0..12u64 {
            let pos = Vec3::new(
                uniform(r.next_u64(), -3.0, 3.0),
                2.0 + 0.75 * i as f32,
                uniform(r.next_u64(), -3.0, 3.0),
            );
            let size = uniform(r.next_u64(), 0.2, 0.5);
            let shape = if i % 2 == 0 {
                Shape::Ball(size)
            } else {
                Shape::Cuboid(Vec3::splat(size))
            };
            let b = w.add_body(&BodyDesc {
                pos,
                user: i,
                ..Default::default()
            });
            let mut c = ColliderDesc::new(shape.clone());
            c.restitution = 0.2;
            w.add_collider(b, &c);
            seen.push((b, BodyKind::Dynamic, shape));
        }
        for (b, kind, shape) in seen {
            let _ = physics::track(app, b, kind, vec![(shape, Isometry::IDENTITY)]);
        }
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        vec![InputFrame::default()]
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(SmokeDrop),
    ]
}
