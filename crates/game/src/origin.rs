//! The floating-origin system (spec 06a §10, FATE-19).
//!
//! After each physics step, in `FixedPostUpdate` (a deterministic tick boundary),
//! the focus body's position is checked against [`FloatingOrigin`]. Past the
//! threshold, the system:
//!
//! - shifts the physics world (`PhysicsWorld::shift_origin`, in handle order);
//! - shifts every [`Transform`] and [`PrevTransform`] by the same offset, so render
//!   interpolation does not jump;
//! - advances [`WorldOrigin`] and records the shift in [`LastShift`].
//!
//! Systems that keep sim-space positions of their own (cameras, chunk transforms)
//! read [`LastShift`] and subtract its offset on the tick it changes. The offset is
//! always whole chunks, so fixed geometry stays exactly aligned.

use bevy_ecs::prelude::*;
use fate_core::{
    App, FixedPostUpdate, FloatingOrigin, PrevTransform, Tick, Transform, WorldOrigin, chunk_offset,
};
use fate_sim::{BodyHandle, PhysicsWorld};
use glam::{IVec3, Vec3};

use crate::physics::Physics;

/// The body the origin follows, usually the player's vehicle frame.
#[derive(Resource, Copy, Clone, Debug, PartialEq, Eq)]
pub struct Focus(pub BodyHandle);

/// The most recent origin shift.
#[derive(Resource, Copy, Clone, Debug, Default, PartialEq)]
pub struct LastShift {
    /// The tick count after the step that triggered it.
    pub tick: Tick,
    /// Shift in chunks.
    pub chunks: IVec3,
    /// Shift in metres; everything in sim space moved by minus this.
    pub offset: Vec3,
    /// Shifts so far.
    pub count: u32,
}

pub(crate) fn floating_origin(
    rule: Res<FloatingOrigin>,
    focus: Option<Res<Focus>>,
    mut origin: ResMut<WorldOrigin>,
    mut last: ResMut<LastShift>,
    mut physics: ResMut<Physics>,
    mut poses: Query<(&mut Transform, Option<&mut PrevTransform>)>,
    tick: Res<Tick>,
) {
    let Some(focus) = focus else { return };
    let pos = physics.world.body_state(focus.0).pos;
    let Some(chunks) = rule.shift_for(pos) else {
        return;
    };
    let offset = chunk_offset(chunks);
    physics.world.shift_origin(offset);
    for (mut t, prev) in &mut poses {
        t.pos -= offset;
        if let Some(mut p) = prev {
            p.0.pos -= offset;
        }
    }
    origin.0 += chunks;
    *last = LastShift {
        // The tick being simulated (the counter advances after the schedule).
        tick: Tick(tick.0 + 1),
        chunks,
        offset,
        count: last.count + 1,
    };
}

/// Adds the origin resources and schedules the shift after the physics step.
/// Set [`Focus`] to turn it on.
pub fn install(app: &mut App) {
    app.world.init_resource::<WorldOrigin>();
    app.world.init_resource::<FloatingOrigin>();
    app.world.init_resource::<LastShift>();
    app.fixed
        .add_systems(floating_origin.in_set(FixedPostUpdate));
}
