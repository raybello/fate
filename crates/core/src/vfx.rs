//! Visual-effect events (FATE-105): what game code tells the client to show.
//!
//! Data only. Sim and game systems write [`VfxEvent`]s with a
//! `MessageWriter<VfxEvent>` in `FixedPostUpdate`; the client drains them each
//! frame and maps each [`VfxKind`] to a ported library effect through
//! `data/vfx_events.ron`. Nothing in the fixed step reads them, so they never
//! touch the state hash or golden replays.

use bevy_ecs::entity::Entity;
use bevy_ecs::message::{Message, Messages};
use bevy_ecs::prelude::*;
use glam::Vec3;

use crate::{App, TickStart};

/// What happened.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum VfxKind {
    /// Metal on metal or rock: a spark burst.
    Sparks,
    /// A hit on soil or sand: a dust puff.
    ImpactDust,
    /// A part broke off.
    PartBreak,
    /// A holed radiator venting (looping).
    RadiatorSteam,
    /// A damaged engine smoking (looping).
    EngineSmoke,
    /// A burning part (looping).
    Fire,
    /// A blast.
    Explosion,
    /// A wrecked vehicle smouldering (looping).
    Wreck,
    /// Dust behind a spinning or sliding wheel (looping).
    TyreDust,
    /// Ends the looping effects attached to `attach`.
    Stop,
    /// Possession charging while Possess is held: the host draws in power
    /// (looping, at the host; FATE-36).
    PossessSiphon,
    /// Possession transfer: a spark leaves the host towards the target;
    /// `normal` points at the target and `intensity` is the distance / range.
    PossessSpark,
    /// Possession arrival: a gate opens at the new host.
    PossessGate,
    /// Mission 1 (FATE-37): the alien spark falling out of the sky towards
    /// `pos` (meteor-strike, scaled down).
    SparkFall,
    /// Mission 1: the spark hits the ground at `pos` (the impact flash).
    SparkImpact,
    /// Mission 1: the spark wakes inside the pickup it hit (looping on
    /// `attach` until a `Stop`; astral-convergence).
    SparkWake,
    /// Low ground fog around `pos` (looping on `attach`).
    GroundFog,
    /// Mission 1: the crystal seed at the settlement site glowing (looping
    /// on `attach`).
    CrystalSeed,
    /// A gun fired (FATE-49): the flash at the muzzle; `normal` is the
    /// barrel's direction and `intensity` the round's weight, 0 to 1.
    MuzzleFlash,
    /// A tracer round (FATE-49) leaving the muzzle along `normal`.
    Tracer,
    /// The EMP burst (FATE-51, Conduit's Pulse) at `pos`.
    EmpBurst,
    /// The Magnetic dash (FATE-51, Conduit's Surge) on `attach`; `normal`
    /// is the dash direction.
    Dash,
    /// One Storm Host strike (FATE-51) on the enemy at `pos`; `intensity` is
    /// the damage over a full strike's (a chain strike is weaker).
    StormStrike,
    /// Storm Host active around `attach` (looping until a `Stop`).
    StormHostAura,
}

impl VfxKind {
    /// Whether the effect runs until a [`VfxKind::Stop`] (or its entity goes).
    pub fn looping(self) -> bool {
        matches!(
            self,
            Self::RadiatorSteam
                | Self::EngineSmoke
                | Self::Fire
                | Self::Wreck
                | Self::TyreDust
                | Self::PossessSiphon
                | Self::SparkWake
                | Self::GroundFog
                | Self::CrystalSeed
                | Self::StormHostAura
        )
    }
}

/// One visual-effect request.
#[derive(Message, Clone, Debug, PartialEq)]
pub struct VfxEvent {
    /// What happened.
    pub kind: VfxKind,
    /// World position, floating-origin local, metres.
    pub pos: Vec3,
    /// Unit surface normal or direction; `Vec3::Y` when there is none.
    pub normal: Vec3,
    /// Strength, 0 to 1 (for example `(impulse − 1500 N·s) / 10000`, clamped).
    pub intensity: f32,
    /// The part to follow; `None` stays in the world.
    pub attach: Option<Entity>,
    /// The tick it happened on.
    pub tick: u32,
}

/// Unread events kept when no client drains them (headless runs), at most.
pub const MAX_UNREAD: usize = 4096;

fn bound_unread(mut m: ResMut<Messages<VfxEvent>>) {
    if m.len() > MAX_UNREAD {
        m.update();
    }
}

/// Registers the message. The client drains `Messages<VfxEvent>` each frame.
pub fn install(app: &mut App) {
    if app.world.contains_resource::<Messages<VfxEvent>>() {
        return;
    }
    app.world.init_resource::<Messages<VfxEvent>>();
    app.fixed.add_systems(bound_unread.in_set(TickStart));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(app: &mut App, n: usize) {
        let mut m = app.world.resource_mut::<Messages<VfxEvent>>();
        for i in 0..n {
            m.write(VfxEvent {
                kind: VfxKind::Sparks,
                pos: Vec3::ZERO,
                normal: Vec3::Y,
                intensity: 1.0,
                attach: None,
                tick: i as u32,
            });
        }
    }

    #[test]
    fn clients_drain_events_and_headless_runs_stay_bounded() {
        let mut app = App::new();
        install(&mut app);
        install(&mut app);
        write(&mut app, 3);
        let got: Vec<_> = app
            .world
            .resource_mut::<Messages<VfxEvent>>()
            .drain()
            .collect();
        assert_eq!(got.len(), 3);
        for _ in 0..10 {
            write(&mut app, MAX_UNREAD);
            app.step_ticks(1);
        }
        assert!(app.world.resource::<Messages<VfxEvent>>().len() <= 3 * MAX_UNREAD);
        assert!(VfxKind::Fire.looping() && !VfxKind::Sparks.looping());
        assert!(VfxKind::SparkWake.looping() && !VfxKind::SparkFall.looping());
    }
}
