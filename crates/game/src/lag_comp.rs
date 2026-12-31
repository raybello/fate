//! Where every vehicle part was over the last 200 ms (FATE-56, spec 07b §6),
//! for hits judged where the shooter saw the target (FATE-59).
//!
//! A server adds [`LagHistory`] and calls [`LagHistory::record`] after each
//! tick. It only reads the simulation and is not in the state hash. It keeps
//! poses; the boxes on them never change and stay in
//! [`crate::weapons::Hitboxes`].

use std::collections::{BTreeMap, VecDeque};

use bevy_ecs::prelude::*;
use fate_core::origin::chunk_offset;
use fate_core::{Vec3, WorldOrigin};
use fate_sim::{Isometry, PhysicsWorld};

use crate::physics::Physics;
use crate::vehicle::Vehicles;

/// How far back a shot can be judged: 12 ticks, 200 ms.
pub const HISTORY_TICKS: u32 = 12;

/// Part poses after one tick.
#[derive(Clone, Debug)]
pub struct HistoryFrame {
    /// Completed ticks.
    pub tick: u32,
    origin: WorldOrigin,
    parts: BTreeMap<Entity, Vec<Option<Isometry>>>,
}

impl HistoryFrame {
    /// The pose part `part` of `vehicle` had, in the frame of the floating
    /// origin `now`. `None` if the part was off, or the vehicle was gone or
    /// below LOD tier 1.
    pub fn part(&self, vehicle: Entity, part: usize, now: WorldOrigin) -> Option<Isometry> {
        let p = (*self.parts.get(&vehicle)?.get(part)?)?;
        let shift: Vec3 = chunk_offset(self.origin.0 - now.0);
        Some(Isometry {
            pos: p.pos + shift,
            rot: p.rot,
        })
    }

    /// The vehicles recorded.
    pub fn vehicles(&self) -> impl Iterator<Item = Entity> + '_ {
        self.parts.keys().copied()
    }
}

/// Lag compensation for the coming tick (FATE-59): for each shooting
/// vehicle, the history tick its new rounds are judged against (the
/// shooter's view time, already clamped by the server). Only servers add it;
/// without it every round is judged against the vehicles as they are.
#[derive(Resource, Clone, Debug, Default, PartialEq, Eq)]
pub struct LagRewind(pub BTreeMap<Entity, u32>);

/// Sets the coming tick's [`LagRewind`] from (player slot, view tick) pairs:
/// each slot's vehicle (its `DriverInput`) judges its new rounds at that
/// tick. No pairs removes it. The server and replay playback (FATE-64) both
/// set it through here, so a replay rebuilds the very map the server used.
pub fn apply_rewinds(world: &mut World, slots: &[(usize, u32)]) {
    let mut map = BTreeMap::new();
    if !slots.is_empty() {
        let mut q = world.query::<(Entity, &crate::vehicle::DriverInput)>();
        for (e, d) in q.iter(world) {
            if let Some(&(_, t)) = slots.iter().find(|(s, _)| *s == d.0) {
                map.insert(e, t);
            }
        }
    }
    if map.is_empty() {
        world.remove_resource::<LagRewind>();
    } else {
        world.insert_resource(LagRewind(map));
    }
}

/// The last [`HISTORY_TICKS`] ticks and the current one.
#[derive(Resource, Clone, Debug, Default)]
pub struct LagHistory {
    frames: VecDeque<HistoryFrame>,
}

impl LagHistory {
    /// Records `world` after `completed` ticks: every vehicle at LOD tier 0
    /// or 1.
    pub fn record(world: &mut World, completed: u32) {
        world.init_resource::<LagHistory>();
        let origin = world
            .get_resource::<WorldOrigin>()
            .copied()
            .unwrap_or_default();
        let mut parts = BTreeMap::new();
        if let (Some(vs), Some(p)) = (
            world.get_resource::<Vehicles>(),
            world.get_resource::<Physics>(),
        ) {
            for v in vs.0.iter().filter(|v| v.full_sim()) {
                let poses = v
                    .assembly
                    .parts
                    .iter()
                    .map(|part| {
                        (part.attached && p.world.body_exists(part.body)).then(|| {
                            let s = p.world.body_state(part.body);
                            Isometry {
                                pos: s.pos,
                                rot: s.rot,
                            }
                        })
                    })
                    .collect();
                parts.insert(v.entity, poses);
            }
        }
        world.resource_mut::<LagHistory>().push(HistoryFrame {
            tick: completed,
            origin,
            parts,
        });
    }

    fn push(&mut self, frame: HistoryFrame) {
        self.frames.push_back(frame);
        while self.frames.len() > HISTORY_TICKS as usize + 1 {
            self.frames.pop_front();
        }
    }

    /// The frame for `tick`, held to what is kept: a tick more than 200 ms
    /// back gives the oldest frame, and one still to come the newest.
    /// `None` before the first record.
    pub fn at(&self, tick: u32) -> Option<&HistoryFrame> {
        let i = self.frames.partition_point(|f| f.tick < tick);
        self.frames.get(i).or_else(|| self.frames.back())
    }
}

#[cfg(test)]
mod tests {
    use fate_core::{IVec3, Quat};

    use super::*;

    fn frame(tick: u32, vehicle: Entity, x: f32, origin: i32) -> HistoryFrame {
        let pose = Isometry {
            pos: Vec3::new(x, 0.0, 0.0),
            rot: Quat::IDENTITY,
        };
        HistoryFrame {
            tick,
            origin: WorldOrigin(IVec3::new(origin, 0, 0)),
            parts: BTreeMap::from([(vehicle, vec![Some(pose), None])]),
        }
    }

    #[test]
    fn it_keeps_200_ms_and_holds_requests_to_it() {
        let e = World::new().spawn_empty().id();
        let mut h = LagHistory::default();
        assert!(h.at(5).is_none());
        for t in 1..=40 {
            h.push(frame(t, e, t as f32, 0));
        }
        assert_eq!(h.at(35).map(|f| f.tick), Some(35));
        assert_eq!(h.at(28).map(|f| f.tick), Some(28), "exactly 200 ms");
        assert_eq!(h.at(3).map(|f| f.tick), Some(28), "no further back");
        assert_eq!(h.at(99).map(|f| f.tick), Some(40));
    }

    #[test]
    fn old_poses_follow_a_floating_origin_shift() {
        let e = World::new().spawn_empty().id();
        let f = frame(1, e, 1030.0, 0);
        // The origin has since moved 64 chunks (1,024 m) toward +X.
        let now = WorldOrigin(IVec3::new(64, 0, 0));
        assert_eq!(f.part(e, 0, now).expect("kept").pos.x, 6.0);
        assert!(f.part(e, 1, now).is_none(), "a part that was off");
    }
}
