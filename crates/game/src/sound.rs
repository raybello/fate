//! Game events as sounds (FATE-39): after the physics step, turns contacts,
//! broken joints, scavenging, pickups and possession jumps into
//! `fate_core::audio::AudioEvent`s for the client's mixer.
//!
//! Opt-in ([`install`]): the clients add it; headless scenarios and golden
//! replays never run it, and nothing in the simulation reads the events.

use bevy_ecs::prelude::*;
use fate_core::audio::{self, AudioEvent, AudioEventKind};
use fate_core::{App, FixedUpdate, Tick, Vec3};
use fate_sim::{PhysicsEvent, PhysicsWorld};

use crate::physics::{Physics, PhysicsStep};
use crate::possess::{Possession, PossessionEvent, PossessionEvents};
use crate::scavenge::{ScavengeEvent, ScavengeEvents, ScavengePost};
use crate::vehicle::Vehicles;

/// Contacts weaker than this are not sent, N·s (the mixer's lightest tier
/// starts higher; see `data/audio.ron`).
pub const MIN_IMPACT_NS: f32 = 800.0;

/// Whether a scavenge loop is playing.
#[derive(Resource, Default)]
struct Scavenging(bool);

/// Registers `AudioEvent` and schedules [`emit`] after the physics step
/// (and after scavenging, when the scene has it).
pub fn install(app: &mut App) {
    audio::install(app);
    app.world.init_resource::<Scavenging>();
    app.fixed.add_systems(
        emit.after(PhysicsStep)
            .after(ScavengePost)
            .in_set(FixedUpdate),
    );
}

fn emit(world: &mut World) {
    let tick = world.resource::<Tick>().0;
    let mut out = Vec::new();
    let ev = |kind, pos, intensity| AudioEvent {
        kind,
        pos,
        intensity,
        tick,
    };
    {
        let p = world.resource::<Physics>();
        for e in &p.events {
            match e {
                PhysicsEvent::Contact { impulse, point, .. } if *impulse >= MIN_IMPACT_NS => {
                    out.push(ev(AudioEventKind::Impact, *point, *impulse));
                }
                PhysicsEvent::JointBroken { joint, .. } => {
                    // Where it broke: the joint's child body, if a vehicle owns it.
                    let pos = world.get_resource::<Vehicles>().and_then(|vs| {
                        vs.0.iter().find_map(|v| {
                            let j = v.assembly.joints.iter().find(|j| j.joint == *joint)?;
                            Some(j.b)
                        })
                    });
                    let pos = pos
                        .filter(|b| p.world.body_exists(*b))
                        .map_or(Vec3::ZERO, |b| p.world.body_state(b).pos);
                    out.push(ev(AudioEventKind::PartBreak, pos, 1.0));
                }
                _ => {}
            }
        }
    }
    let mut scav = world.resource::<Scavenging>().0;
    if let Some(se) = world.get_resource::<ScavengeEvents>() {
        let host = world
            .get_resource::<crate::scavenge::Player>()
            .map(|p| world.resource::<Physics>().world.body_state(p.body).pos)
            .unwrap_or(Vec3::ZERO);
        for e in &se.events {
            match e {
                ScavengeEvent::Progress { .. } if !scav => {
                    scav = true;
                    out.push(ev(AudioEventKind::ScavengeStart, host, 1.0));
                }
                ScavengeEvent::Looted { .. } | ScavengeEvent::Cancelled { .. } if scav => {
                    scav = false;
                    out.push(ev(AudioEventKind::ScavengeStop, host, 1.0));
                }
                ScavengeEvent::Collected { .. } | ScavengeEvent::CollectedItem { .. } => {
                    out.push(ev(AudioEventKind::Pickup, host, 1.0));
                }
                _ => {}
            }
        }
    }
    world.resource_mut::<Scavenging>().0 = scav;
    if let (Some(pe), Some(st)) = (
        world.get_resource::<PossessionEvents>(),
        world.get_resource::<Possession>(),
    ) {
        for e in &pe.events {
            if let PossessionEvent::Possessed { .. } = e {
                let pos = st.transition.map_or(Vec3::ZERO, |t| t.0);
                out.push(ev(AudioEventKind::PossessWhoosh, pos, 1.0));
            }
        }
    }
    for e in out {
        audio::send(world, e);
    }
}
