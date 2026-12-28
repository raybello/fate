//! The old pump station (FATE-52, Mission 2 "Running Water"): a fixed
//! machine the alien possesses and switches on (`data/pump_station.ron`).
//!
//! A station is a fixed body (the housing) with a [`Machine::Pump`] and a
//! [`Possessable`] (`possess.pump_station`): possessed, verb 1 (PumpOn)
//! switches it on and verb 2 (PumpOff) off, through the possession
//! module's machine control. Its handwheel and lever are kinematic bodies
//! with no colliders, posed each tick by [`animate_pumps`]: the lever
//! throws over `lever_s` to its on angle, and the wheel spins while the
//! pump runs. Each draws its node of `pump_station.glb`.

use std::sync::OnceLock;

use bevy_ecs::prelude::*;
use fate_core::{App, FixedUpdate, Quat, Vec3};
use fate_sim::{BodyDesc, BodyHandle, BodyKind, ColliderDesc, Isometry, PhysicsWorld, Shape};
use serde::Deserialize;

use crate::excavator::Hull;
use crate::physics::Physics;
use crate::possess::{Machine, Possessable};

/// `data/pump_station.ron`.
pub const PUMP_STATION: (&str, &str) = (
    "data/pump_station.ron",
    include_str!("../../../data/pump_station.ron"),
);

/// Pump station tuning (`data/pump_station.ron`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PumpRules {
    /// Format version (1).
    pub version: u32,
    /// The glb (streamed for drawing).
    pub model: String,
    /// The housing's collision box.
    pub body: Hull,
    /// The handwheel's pivot, m.
    pub wheel_at: (f32, f32, f32),
    /// Its spin while running, rad/s.
    pub wheel_rad_s: f32,
    /// The lever's pivot, m.
    pub lever_at: (f32, f32, f32),
    /// The lever's angle off and on, degrees about +X.
    pub lever_deg: (f32, f32),
    /// A throw's time, s.
    pub lever_s: f32,
}

impl PumpRules {
    /// Parses and checks `data/pump_station.ron`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let r: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if r.version != 1 {
            return Err(format!("unsupported version {}", r.version));
        }
        if r.lever_s <= 0.0 {
            return Err("lever_s must be positive".into());
        }
        Ok(r)
    }

    /// The built-in rules.
    pub fn builtin() -> &'static Self {
        static R: OnceLock<PumpRules> = OnceLock::new();
        R.get_or_init(|| Self::parse(PUMP_STATION.1).expect("data/pump_station.ron"))
    }

    /// The wheel's and the lever's poses in the station's frame, for the
    /// wheel's turn and the lever's throw (0 off, 1 on).
    pub fn parts(&self, wheel: f32, throw: f32) -> (Isometry, Isometry) {
        let (off, on) = self.lever_deg;
        let lever = (off + (on - off) * throw.clamp(0.0, 1.0)).to_radians();
        (
            Isometry {
                pos: Vec3::from(self.wheel_at),
                rot: Quat::from_rotation_z(wheel),
            },
            Isometry {
                pos: Vec3::from(self.lever_at),
                rot: Quat::from_rotation_x(lever),
            },
        )
    }
}

/// A pump station's moving parts.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct PumpStation {
    /// The housing (fixed).
    pub body: BodyHandle,
    /// The handwheel (kinematic, no collider).
    pub wheel: BodyHandle,
    /// The lever (kinematic, no collider).
    pub lever: BodyHandle,
    /// The wheel's turn, rad.
    pub wheel_angle: f32,
    /// The lever's throw, 0 (off) to 1 (on).
    pub throw: f32,
}

fn kinematic_part(world: &mut World, pose: Isometry, model: &str, node: &str) -> BodyHandle {
    let body = world.resource_mut::<Physics>().world.add_body(&BodyDesc {
        kind: BodyKind::Kinematic,
        pos: pose.pos,
        rot: pose.rot,
        ..Default::default()
    });
    // A small stand-in shape until the glb streams in; no collider.
    let e = crate::physics::track_in(
        world,
        body,
        BodyKind::Kinematic,
        vec![(Shape::Cuboid(Vec3::splat(0.08)), Isometry::IDENTITY)],
    );
    world
        .entity_mut(e)
        .insert(crate::structure::StructureModel {
            model: model.into(),
            node: node.into(),
            local: Isometry::IDENTITY,
        });
    body
}

/// Spawns a pump station at `at` (on the ground, front towards its -Z),
/// switched off. Returns its entity, a [`Possessable`]
/// (`possess.pump_station`) with a [`Machine::Pump`].
pub fn spawn_in(world: &mut World, at: Isometry) -> Entity {
    let r = PumpRules::builtin();
    let half = Vec3::from(r.body.half);
    let centre = Vec3::from(r.body.centre);
    let body = {
        let mut p = world.resource_mut::<Physics>();
        let b = p.world.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos: at.pos,
            rot: at.rot,
            ..Default::default()
        });
        let mut c = ColliderDesc::new(Shape::Cuboid(half));
        c.offset = centre;
        p.world.add_collider(b, &c);
        b
    };
    let e = crate::physics::track_in(
        world,
        body,
        BodyKind::Fixed,
        vec![(
            Shape::Cuboid(half),
            Isometry {
                pos: centre,
                rot: Quat::IDENTITY,
            },
        )],
    );
    world
        .entity_mut(e)
        .insert(crate::structure::StructureModel {
            model: r.model.clone(),
            node: "pump_station".into(),
            local: Isometry::IDENTITY,
        });
    let (w, l) = r.parts(0.0, 0.0);
    let wheel = kinematic_part(
        world,
        fate_sim::vehicle::iso_mul(&at, &w),
        &r.model,
        "wheel",
    );
    let lever = kinematic_part(
        world,
        fate_sim::vehicle::iso_mul(&at, &l),
        &r.model,
        "lever",
    );
    world.entity_mut(e).insert((
        Possessable {
            def: "possess.pump_station".into(),
            body,
            radius: 1.2,
        },
        Machine::Pump { on: false },
        PumpStation {
            body,
            wheel,
            lever,
            wheel_angle: 0.0,
            throw: 0.0,
        },
    ));
    e
}

/// Whether the station `e` is running.
pub fn is_on(world: &World, e: Entity) -> bool {
    matches!(world.get::<Machine>(e), Some(Machine::Pump { on: true }))
}

/// Throws each station's lever towards its state and spins the wheels of
/// the running ones, after the machines read their input.
pub fn animate_pumps(mut physics: ResMut<Physics>, mut q: Query<(&Machine, &mut PumpStation)>) {
    let r = PumpRules::builtin();
    let dt = physics.cfg.dt;
    for (m, mut s) in &mut q {
        let on = matches!(m, Machine::Pump { on: true });
        let target = if on { 1.0 } else { 0.0 };
        let step = dt / r.lever_s;
        s.throw += (target - s.throw).clamp(-step, step);
        if on && s.throw >= 1.0 {
            s.wheel_angle = (s.wheel_angle + r.wheel_rad_s * dt) % std::f32::consts::TAU;
        }
        let base = physics.world.body_state(s.body);
        let at = Isometry {
            pos: base.pos,
            rot: base.rot,
        };
        let (w, l) = r.parts(s.wheel_angle, s.throw);
        for (b, local) in [(s.wheel, w), (s.lever, l)] {
            let pose = fate_sim::vehicle::iso_mul(&at, &local);
            let mut st = physics.world.body_state(b);
            st.pos = pose.pos;
            st.rot = pose.rot;
            st.lin_vel = Vec3::ZERO;
            st.ang_vel = Vec3::ZERO;
            st.sleeping = false;
            physics.world.set_body_state(b, &st);
        }
    }
}

/// Adds [`animate_pumps`] to the fixed step, after machine control and
/// before the physics step.
pub fn install(app: &mut App) {
    app.fixed.add_systems(
        animate_pumps
            .in_set(FixedUpdate)
            .in_set(crate::physics::PreStep::Machines)
            .after(crate::possess::drive_machines)
            .after(crate::crane::CraneSet)
            .after(crate::excavator::excavator_control),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lever_throws_from_off_to_on() {
        let r = PumpRules::builtin();
        let (_, off) = r.parts(0.0, 0.0);
        let (_, on) = r.parts(0.0, 1.0);
        assert!(off.rot.dot(on.rot).abs() < 0.999);
        assert_eq!(off.pos, on.pos);
    }
}
