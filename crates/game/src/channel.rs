//! Channels (FATE-52, Mission 2 "Running Water"): a ditch the excavator
//! digs along a spline. A mission lists its channels (`channels:` in
//! `data/missions/*.ron`), and `DigChannel(id)` completes once enough of the
//! channel is dug.
//!
//! A channel is sampled every [`SPACING_M`] along its spline, each sample
//! at the untouched ground height there (the world generator's column, not
//! the edited terrain). A sample is dug when the point `depth_m` below it is
//! air and the point a metre under that is still ground (so unloaded
//! terrain, which reads as air, never counts). The channel's progress is
//! the share of samples dug, and the objective completes at `done_frac`.
//!
//! Once the camp has the Water utility, the running mission's channels
//! hold water ([`water_channels`], FATE-137): render only, read by the
//! client's terrain view.

use fate_core::{Vec3, WorldOrigin, WorldPos};
use fate_world::WorldData;
use serde::Deserialize;

/// Distance between samples along the spline, m.
pub const SPACING_M: f32 = 1.0;

/// One channel in a mission file.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelDef {
    /// Id, unique in the mission.
    pub id: String,
    /// The anchor its points are placed off.
    pub anchor: crate::mission::Anchor,
    /// The spline's points, m off the anchor: (right of the road, along it).
    /// The channel runs through them in straight segments.
    pub points: Vec<(f32, f32)>,
    /// How deep a sample must be dug, m below the untouched ground.
    pub depth_m: f32,
    /// Width, m (the HUD and docs; the samples are on the centre line).
    pub width_m: f32,
    /// Share of samples dug that completes `DigChannel`, 0 to 1.
    pub done_frac: f32,
}

impl ChannelDef {
    /// Checks the numbers.
    pub fn check(&self) -> Result<(), String> {
        if self.points.len() < 2 {
            return Err(format!("channel {}: needs at least two points", self.id));
        }
        if self.depth_m <= 0.0 || self.width_m <= 0.0 || !(0.0..=1.0).contains(&self.done_frac) {
            return Err(format!(
                "channel {}: depth_m and width_m must be positive and done_frac in 0..=1",
                self.id
            ));
        }
        Ok(())
    }
}

/// A channel placed in the world.
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    /// The samples, each on the untouched ground.
    pub samples: Vec<WorldPos>,
    /// Required depth, m.
    pub depth_m: f32,
    /// Share that completes it.
    pub done_frac: f32,
}

impl Channel {
    /// A channel through absolute `points` (x, z), sampled every
    /// [`SPACING_M`] (both ends included), each at `ground(x, z)`.
    pub fn along(
        points: &[(f32, f32)],
        ground: &dyn Fn(f32, f32) -> f32,
        depth_m: f32,
        done_frac: f32,
    ) -> Self {
        let mut samples = Vec::new();
        let mut push = |x: f32, z: f32| {
            samples.push(WorldPos::new(
                fate_core::math::I64Vec3::ZERO,
                Vec3::new(x, ground(x, z), z),
            ));
        };
        for w in points.windows(2) {
            let (a, b) = (w[0], w[1]);
            let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
            let n = (len / SPACING_M).ceil().max(1.0) as usize;
            for i in 0..n {
                let t = i as f32 / n as f32;
                push(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            }
        }
        if let Some(&(x, z)) = points.last() {
            push(x, z);
        }
        Self {
            samples,
            depth_m,
            done_frac,
        }
    }

    /// Whether sample `i` is dug.
    pub fn dug(&self, world: &WorldData, i: usize) -> bool {
        let p = self.samples[i];
        let at = |dy: f32| {
            let mut q = p;
            q.local.y += dy;
            world.sample_exact(q).0
        };
        at(-self.depth_m) > 0.0 && at(-self.depth_m - 1.0) < 0.0
    }

    /// The share of samples dug, 0 to 1.
    pub fn progress(&self, world: &WorldData) -> f32 {
        if self.samples.is_empty() {
            return 0.0;
        }
        let n = (0..self.samples.len())
            .filter(|&i| self.dug(world, i))
            .count();
        n as f32 / self.samples.len() as f32
    }

    /// Whether it is dug enough.
    pub fn done(&self, world: &WorldData) -> bool {
        self.progress(world) >= self.done_frac
    }

    /// The first sample not yet dug, local (the HUD's waypoint).
    pub fn next_undug(&self, world: &WorldData, origin: &WorldOrigin) -> Option<Vec3> {
        (0..self.samples.len())
            .find(|&i| !self.dug(world, i))
            .map(|i| origin.to_local(self.samples[i]))
    }
}

/// The channels holding water (FATE-137): the running mission's channels,
/// once the camp has the Water utility; none before. Render only: the
/// client's terrain view passes them to its mesh queue, and no system
/// reads them.
pub fn water_channels(
    world: &fate_core::bevy_ecs::world::World,
) -> Vec<fate_world::water::ChannelWater> {
    use crate::settlement::{Settlements, Utility};
    let watered = world
        .get_resource::<Settlements>()
        .is_some_and(|s| s.camp().has(Utility::Water));
    let Some(run) = world.get_resource::<crate::mission::MissionRun>() else {
        return Vec::new();
    };
    if !watered {
        return Vec::new();
    }
    run.def
        .channels
        .iter()
        .filter_map(|def| {
            let ch = run.channels.get(&def.id)?;
            Some(fate_world::water::ChannelWater {
                samples: ch
                    .samples
                    .iter()
                    .map(|p| p.chunk.as_vec3() * fate_core::CHUNK_SIZE + p.local)
                    .collect(),
                half_width_m: def.width_m * 0.5,
                depth_m: def.depth_m,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fate_world::source::LayeredFlatSource;
    use fate_world::{ChunkCoord, Edit, EditOp, Material};

    fn flat() -> WorldData {
        let mut w = WorldData::new(
            3,
            Box::new(LayeredFlatSource {
                height: 2.0,
                top: Material::Dirt,
                top_depth: 0.5,
                below: Material::Rock,
            }),
        );
        for x in -1..=1 {
            for z in -3..=1 {
                w.load(ChunkCoord::new(x, 0, z));
            }
        }
        w
    }

    #[test]
    fn a_channel_counts_its_dug_samples() {
        let mut w = flat();
        let c = Channel::along(&[(0.0, 0.0), (0.0, -20.0)], &|_, _| 2.0, 1.0, 0.7);
        assert_eq!(c.samples.len(), 21);
        assert_eq!(c.progress(&w), 0.0);
        // Dig the first 15 m 1.6 m deep.
        for k in 0..=30 {
            let z = -(k as f32) * 0.5;
            w.apply(&Edit::sphere(
                WorldPos::new(fate_core::math::I64Vec3::ZERO, Vec3::new(0.0, 2.0, z)),
                1.6,
                EditOp::Remove,
                Material::Air,
            ));
        }
        let p = c.progress(&w);
        assert!((0.70..0.85).contains(&p), "{p}");
        assert!(c.done(&w));
        let next = c.next_undug(&w, &WorldOrigin::default()).expect("undug");
        assert!(next.z < -15.0, "{next}");
        // Unloaded terrain reads as air but never counts as dug.
        let far = Channel::along(&[(500.0, 500.0), (510.0, 500.0)], &|_, _| 2.0, 1.0, 0.7);
        assert_eq!(far.progress(&w), 0.0);
    }
}
