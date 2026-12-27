//! Audio events (FATE-39): what game code tells the client to play.
//!
//! Data only, like [`crate::vfx`]: game systems write [`AudioEvent`]s and
//! the client drains `Messages<AudioEvent>` each frame into `fate-audio`.
//! Nothing in the fixed step reads them, so they never touch the state hash.
//! Continuous sounds (engines, tyres, wind) are not events: the client reads
//! them from the vehicles every frame.

use bevy_ecs::message::{Message, Messages};
use bevy_ecs::prelude::*;
use glam::Vec3;

use crate::{App, TickStart};

/// What to play.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AudioEventKind {
    /// A hit; `intensity` is the impulse in N·s (the tier comes from it).
    Impact,
    /// A part broke off.
    PartBreak,
    /// Scavenging started at `pos` (a loop until [`Self::ScavengeStop`]).
    ScavengeStart,
    /// Scavenging stopped (finished or cancelled).
    ScavengeStop,
    /// Something was picked up.
    Pickup,
    /// A possession jump: the whoosh.
    PossessWhoosh,
    /// A menu or HUD click (not positional).
    UiClick,
    /// A cutscene stinger (not positional; music bus).
    Stinger,
    /// A gun fired (FATE-49); `intensity` is the round's weight, 0 to 1.
    Gunshot,
}

/// One sound request.
#[derive(Message, Clone, Debug, PartialEq)]
pub struct AudioEvent {
    /// What to play.
    pub kind: AudioEventKind,
    /// World position, floating-origin local, metres.
    pub pos: Vec3,
    /// Kind-specific strength (impulse for impacts, 0 to 1 otherwise).
    pub intensity: f32,
    /// The tick it happened on.
    pub tick: u32,
}

/// Unread events kept when no client drains them (headless runs), at most.
pub const MAX_UNREAD: usize = 1024;

fn bound_unread(mut m: ResMut<Messages<AudioEvent>>) {
    if m.len() > MAX_UNREAD {
        m.update();
    }
}

/// Registers the message. The client drains `Messages<AudioEvent>` each frame.
pub fn install(app: &mut App) {
    if app.world.contains_resource::<Messages<AudioEvent>>() {
        return;
    }
    app.world.init_resource::<Messages<AudioEvent>>();
    app.fixed.add_systems(bound_unread.in_set(TickStart));
}

/// Writes `ev` if the app has the message registered.
pub fn send(world: &mut World, ev: AudioEvent) {
    if let Some(mut m) = world.get_resource_mut::<Messages<AudioEvent>>() {
        m.write(ev);
    }
}
