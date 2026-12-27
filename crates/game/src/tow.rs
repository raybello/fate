//! Towing (FATE-109): a trailer's kingpin locked onto a tractor's hitch.
//!
//! The semi carries a fifth-wheel plate that rocks fore and aft on a hinge
//! (part data). [`couple`] joins the trailer's frame to that plate with a
//! revolute joint about the plate's up axis, limited to the hitch's yaw
//! angle and breakable above its impulse. While coupled the trailer brakes
//! with the tractor; once the coupling breaks its spring brakes come on.

use bevy_ecs::prelude::*;
use fate_core::Vec3;
use fate_sim::vehicle::{PartLibrary, VehicleDef, VehicleError, iso_mul};
use fate_sim::{Isometry, JointDesc, JointHandle, JointKind, PhysicsWorld};

use crate::physics::Physics;
use crate::vehicle::{self, Vehicles};

/// One tractor and trailer pair.
#[derive(Clone, Debug, PartialEq)]
pub struct Coupling {
    /// The towing vehicle's entity.
    pub tractor: Entity,
    /// The towed vehicle's entity.
    pub trailer: Entity,
    /// The swivel joint, plate to trailer frame.
    pub joint: JointHandle,
    /// The trailer's brake command, lagging the tractor's (air brakes).
    pub brake: f32,
}

/// Air-brake lag (FATE-109): the trailer's brakes follow the tractor's with
/// this time constant, s, as compressed air takes time to reach them.
pub const AIR_BRAKE_LAG_S: f32 = 0.3;

/// Every coupling in the world.
#[derive(Resource, Clone, Debug, Default)]
pub struct Couplings(pub Vec<Coupling>);

impl Couplings {
    /// Steps each trailer's brake command `dt` seconds toward its target
    /// (FATE-109): the tractor's while the coupling holds, after the air
    /// brakes' lag; full brake at once when it breaks (spring brakes).
    pub fn step_brakes(
        &mut self,
        world: &dyn PhysicsWorld,
        dt: f32,
        brake_of: impl Fn(Entity) -> f32,
    ) {
        let k = (dt / AIR_BRAKE_LAG_S).min(1.0);
        for c in &mut self.0 {
            if world.joint_exists(c.joint) {
                c.brake += (brake_of(c.tractor) - c.brake) * k;
            } else {
                c.brake = 1.0;
            }
        }
    }

    /// The brake command a towed vehicle `e` gets, `None` if not towed.
    pub fn brake_for(&self, e: Entity) -> Option<f32> {
        self.0.iter().find(|c| c.trailer == e).map(|c| c.brake)
    }
}

/// The hitch's pose in vehicle space, from the tractor's entry.
fn hitch_vs(e: &vehicle::VehicleEntry) -> Option<Isometry> {
    let (i, local, _) = e.hitch.as_ref()?;
    Some(iso_mul(&e.assembly.parts[*i].pose_vs, local))
}

/// Locks vehicle `trailer`'s kingpin onto vehicle `tractor`'s hitch, both
/// indices into [`Vehicles`], where they are now. Returns the joint.
pub fn couple(world: &mut World, tractor: usize, trailer: usize) -> Result<JointHandle, String> {
    let (desc, te, re) = {
        let vs = world.resource::<Vehicles>();
        let t = vs.0.get(tractor).ok_or("no tractor")?;
        let r = vs.0.get(trailer).ok_or("no trailer")?;
        let (i, local, def) = t.hitch.clone().ok_or("the tractor has no hitch")?;
        let kingpin = r.kingpin.ok_or("the trailer has no kingpin")?;
        let kind = match def.kind {
            fate_sim::vehicle::HitchKind::Swivel => JointKind::Revolute {
                axis: Vec3::X,
                limits: Some((-def.yaw_limit_rad, def.yaw_limit_rad)),
            },
            fate_sim::vehicle::HitchKind::Fixed => JointKind::Fixed,
        };
        let mut d = JointDesc::new(
            t.assembly.parts[i].body,
            r.assembly.root,
            local,
            kingpin,
            kind,
        );
        d.break_impulse = Some(def.break_impulse_ns);
        d.break_window_s = def.break_window_s;
        (d, t.entity, r.entity)
    };
    let joint = world.resource_mut::<Physics>().world.add_joint(&desc);
    world.init_resource::<Couplings>();
    world.resource_mut::<Couplings>().0.push(Coupling {
        tractor: te,
        trailer: re,
        joint,
        brake: 0.0,
    });
    Ok(joint)
}

/// Spawns a tractor at `at` and its trailer behind it with the kingpin on
/// the hitch, and couples them. Returns (tractor, trailer).
pub fn spawn_rig(
    world: &mut World,
    tractor: &VehicleDef,
    trailer: &VehicleDef,
    lib: &PartLibrary,
    at: Isometry,
) -> Result<(Entity, Entity), VehicleError> {
    let err = |message: String| VehicleError::Assembly {
        vehicle: trailer.id.clone(),
        message,
    };
    let t = vehicle::spawn_vehicle_in(world, tractor, lib, at)?;
    let (ti, hitch) = {
        let vs = world.resource::<Vehicles>();
        let ti = vs.0.len() - 1;
        let h = hitch_vs(&vs.0[ti]).ok_or_else(|| err("the tractor has no hitch".into()))?;
        (ti, h)
    };
    // Where the kingpin sits in the trailer's vehicle space.
    let kingpin_vs = {
        let model = trailer
            .model
            .as_ref()
            .and_then(|m| lib.models.get(m))
            .ok_or_else(|| err("the trailer has no model".into()))?;
        let name = &trailer
            .towed
            .as_ref()
            .ok_or_else(|| err("the trailer is not towed".into()))?
            .kingpin;
        model
            .node(name)
            .ok_or_else(|| err(format!("no {name} in the trailer model")))?
            .world
            .pos
    };
    let offset = Isometry::from_pos(hitch.pos - kingpin_vs);
    let r = vehicle::spawn_vehicle_in(world, trailer, lib, iso_mul(&at, &offset))?;
    let ri = world.resource::<Vehicles>().0.len() - 1;
    couple(world, ti, ri).map_err(err)?;
    Ok((t, r))
}

/// Articulation angle, rad: the trailer frame's heading relative to the
/// tractor's, about the vertical (positive: trailer swung to the left).
pub fn articulation(world: &World, c: &Coupling) -> Option<f32> {
    let vs = world.resource::<Vehicles>();
    let p = world.resource::<Physics>();
    let root = |e: Entity| vs.0.iter().find(|v| v.entity == e).map(|v| v.assembly.root);
    let (a, b) = (root(c.tractor)?, root(c.trailer)?);
    let fa = p.world.body_state(a).rot * Vec3::NEG_Z;
    let fb = p.world.body_state(b).rot * Vec3::NEG_Z;
    let cross = fa.x * fb.z - fa.z * fb.x;
    Some(libm::atan2f(cross, fa.x * fb.x + fa.z * fb.z))
}
