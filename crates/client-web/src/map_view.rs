//! The map screen's data (FATE-146), shared by both clients like `demo.rs`:
//! the markers read from the game world, and the terrain chart drawn from
//! the world generator.
//!
//! Read only: nothing here writes the world, so the sim and its goldens do
//! not change. Positions are absolute world metres (x east, z south), so
//! the floating origin does not move the map.

use bevy_ecs::prelude::*;
use fate_core::{CHUNK_SIZE, Transform, Vec3, WorldOrigin, WorldPos};
use fate_ui::map::{Marker, MarkerKind};
use fate_world::voxel::Material;
use fate_world::worldgen::Generator;

/// A world position in absolute metres.
pub fn abs(p: WorldPos) -> Vec3 {
    p.chunk.as_vec3() * CHUNK_SIZE + p.local
}

/// A sim-space position in absolute metres.
fn abs_local(origin: &WorldOrigin, v: Vec3) -> Vec3 {
    v + origin.0.as_vec3() * CHUNK_SIZE
}

fn at(kind: MarkerKind, p: Vec3) -> Marker {
    Marker {
        kind,
        x: p.x,
        z: p.z,
    }
}

/// Every map site in `world`, in absolute metres: the camp, garages, grid
/// points, the pipe depot, pump stations and Hollow nests. The objective
/// and the vehicle come from the HUD (see `Demo::map_view`).
pub fn sites(world: &World) -> Vec<Marker> {
    let origin = world
        .get_resource::<WorldOrigin>()
        .copied()
        .unwrap_or_default();
    let mut out = Vec::new();
    // The camp: the middle of its slots (placed off the settlement anchor in
    // absolute metres, `settlement::camp_site`).
    if let Some(site) = world.get_resource::<fate_game::settlement::CampSite>() {
        let pts: Vec<Vec3> = site
            .slots
            .values()
            .flat_map(|b| b.iter().map(|(_, p, _)| *p))
            .collect();
        if !pts.is_empty() {
            let c = pts.iter().copied().sum::<Vec3>() / pts.len() as f32;
            out.push(at(MarkerKind::Camp, c));
        }
    }
    // Garage bays that stand (their fixed bodies).
    if let Some(mut q) = world.try_query::<(&fate_game::structure::GaragePad, &Transform)>() {
        for (_, t) in q.iter(world) {
            out.push(at(MarkerKind::Garage, abs_local(&origin, t.pos)));
        }
    }
    // Grid points (absolute already).
    if let Some(p) = world.get_resource::<fate_game::power::PowerState>() {
        for g in &p.grid {
            out.push(at(MarkerKind::GridPoint, abs(g.at)));
        }
    }
    // The mission's sites: the depot its haul starts from, and its pump
    // stations (where they stand, or where they will be spawned).
    let standing: Vec<Vec3> = world
        .try_query::<(&fate_game::pump::PumpStation, &Transform)>()
        .map(|mut q| {
            q.iter(world)
                .map(|(_, t)| abs_local(&origin, t.pos))
                .collect()
        })
        .unwrap_or_default();
    if let Some(run) = world.get_resource::<fate_game::mission::MissionRun>() {
        use fate_game::mission::{EventDef, ObjectiveKind, SpawnDef, SpawnKind};
        let area = |id: &str| run.areas.get(id).map(|a| abs(a.frame.pos));
        let mut depots = Vec::new();
        let mut planned = Vec::new();
        for b in &run.def.beats {
            for o in &b.objectives {
                if let ObjectiveKind::Haul(_, _, _, depot) = &o.kind
                    && !depots.contains(depot)
                {
                    depots.push(depot.clone());
                }
            }
            for e in &b.events {
                if let EventDef::Spawn(SpawnDef {
                    what: SpawnKind::PumpStation,
                    at,
                    ..
                }) = e
                {
                    planned.push(at.clone());
                }
            }
        }
        out.extend(
            depots
                .iter()
                .filter_map(|d| area(d))
                .map(|p| at(MarkerKind::PipeDepot, p)),
        );
        if standing.is_empty() {
            out.extend(
                planned
                    .iter()
                    .filter_map(|d| area(d))
                    .map(|p| at(MarkerKind::PumpStation, p)),
            );
        }
    }
    out.extend(standing.into_iter().map(|p| at(MarkerKind::PumpStation, p)));
    // Hollow nests.
    if let Some(n) = world.get_resource::<fate_game::ai::Nests>() {
        for nest in &n.0 {
            out.push(at(MarkerKind::HollowNest, abs_local(&origin, nest.pos)));
        }
    }
    out
}

/// Side of the chart image, pixels.
pub const CHART_PX: usize = 768;

/// The terrain chart: the generator's columns seen from above, drawn a few
/// rows per frame so opening the map never stalls a frame.
pub struct Chart {
    /// The world seed it is of.
    pub seed: u64,
    generator: Generator,
    /// North-west corner (min x, min z), m.
    pub min: (f32, f32),
    /// Side, m.
    pub size_m: f32,
    px: usize,
    rows: usize,
    height: Vec<f32>,
    base: Vec<[u8; 3]>,
    water: Vec<bool>,
    /// The image, and how many of its rows are shaded: once every row is
    /// charted, since the slope needs its neighbours.
    image: Vec<u8>,
    shaded: usize,
}

impl Chart {
    /// A chart of world `seed` at the default size, covering the Dead Town,
    /// the settlement road and the settlement, with a margin.
    pub fn new(seed: u64) -> Self {
        Self::with_px(seed, CHART_PX)
    }

    /// A chart `px` pixels square.
    pub fn with_px(seed: u64, px: usize) -> Self {
        let generator = Generator::new(seed);
        let settle = abs(generator.settlement());
        let centre = (settle.x * 0.5, settle.z * 0.5);
        let reach = (settle.x * settle.x + settle.z * settle.z).sqrt();
        let size_m = (reach + 1400.0).max(2400.0);
        Self {
            seed,
            generator,
            min: (centre.0 - size_m * 0.5, centre.1 - size_m * 0.5),
            size_m,
            px,
            rows: 0,
            height: vec![0.0; px * px],
            base: vec![[0; 3]; px * px],
            water: vec![false; px * px],
            image: vec![0; px * px * 4],
            shaded: 0,
        }
    }

    /// Charted so far, 0 to 1.
    pub fn progress(&self) -> f32 {
        self.rows as f32 / self.px as f32
    }

    /// Every row is charted and shaded.
    pub fn done(&self) -> bool {
        self.shaded >= self.px
    }

    /// Charts rows until `budget_ms` of `clock` has passed (at least one).
    pub fn step(&mut self, budget_ms: f64, clock: &dyn Fn() -> f64) {
        let start = clock();
        while !self.done() {
            self.row();
            if clock() - start >= budget_ms {
                break;
            }
        }
    }

    /// Charts the next row, or shades it once all are charted.
    fn row(&mut self) {
        if self.rows >= self.px {
            self.shade(self.shaded);
            self.shaded += 1;
            if self.done() {
                self.blocks();
            }
            return;
        }
        let k = self.size_m / self.px as f32;
        let z = self.min.1 + (self.rows as f32 + 0.5) * k;
        for i in 0..self.px {
            let x = self.min.0 + (i as f32 + 0.5) * k;
            let c = self.generator.column(x, z);
            let n = self.rows * self.px + i;
            self.height[n] = c.height;
            self.water[n] = c.water.is_some_and(|w| w.level > c.height + 0.05);
            self.base[n] = match c.surface {
                Material::Asphalt => [98, 100, 106],
                Material::Dirt => [138, 112, 76],
                Material::Rock => [92, 90, 86],
                Material::Mud => [72, 62, 48],
                Material::Sand => [132, 120, 92],
                Material::Concrete => [120, 120, 118],
                _ if c.biome == fate_world::worldgen::Biome::RockyHills => [78, 80, 70],
                _ => [58, 74, 52],
            };
        }
        self.rows += 1;
    }

    /// Shades row `j`: the surface colours by the slope (light from the
    /// north-west), 10 m contours and water.
    fn shade(&mut self, j: usize) {
        let px = self.px;
        let k = self.size_m / px as f32;
        let h = |i: usize, j: usize| -> f32 { self.height[j.min(px - 1) * px + i.min(px - 1)] };
        for i in 0..px {
            let n = j * px + i;
            let (l, r) = (h(i.saturating_sub(1), j), h(i + 1, j));
            let (u, d) = (h(i, j.saturating_sub(1)), h(i, j + 1));
            // Light from the north-west: brighter on slopes that face it.
            let gx = (r - l) / (2.0 * k);
            let gz = (d - u) / (2.0 * k);
            let shade = (1.0 - (gx + gz) * 0.9).clamp(0.55, 1.35);
            let band = |v: f32| (v / 10.0).floor();
            let contour = band(h(i, j)) != band(r) || band(h(i, j)) != band(d);
            let mut c = self.base[n].map(|v| f32::from(v) * shade);
            if self.water[n] {
                c = [38.0, 96.0, 128.0];
            } else if contour {
                c = c.map(|v| v * 0.86);
            }
            self.image[n * 4..n * 4 + 4].copy_from_slice(&[
                c[0].clamp(0.0, 255.0) as u8,
                c[1].clamp(0.0, 255.0) as u8,
                c[2].clamp(0.0, 255.0) as u8,
                255,
            ]);
        }
    }

    /// Buildings and other prefabs (not wrecks) as light blocks.
    fn blocks(&mut self) {
        let px = self.px;
        let k = self.size_m / px as f32;
        for p in self.generator.placements() {
            if p.prefab_id.starts_with("wreck") {
                continue;
            }
            let at = abs(p.pos);
            let half = (if p.prefab_id == "gas_station" {
                9.0
            } else {
                5.0
            }) / k;
            let ci = (at.x - self.min.0) / k;
            let cj = (at.z - self.min.1) / k;
            let (i0, i1) = (
                (ci - half).max(0.0) as usize,
                ((ci + half) as usize).min(px),
            );
            let (j0, j1) = (
                (cj - half).max(0.0) as usize,
                ((cj + half) as usize).min(px),
            );
            for j in j0..j1 {
                for i in i0..i1 {
                    let n = (j * px + i) * 4;
                    self.image[n..n + 3].copy_from_slice(&[150, 146, 138]);
                }
            }
        }
    }

    /// The finished chart as sRGB RGBA: the surface colours, shaded by the
    /// slope (light from the north-west), 10 m contours, water, and the
    /// town's buildings as blocks.
    pub fn rgba(&self) -> Vec<u8> {
        self.image.clone()
    }

    /// Side, pixels.
    pub fn px(&self) -> usize {
        self.px
    }

    /// The pixel `(i, j)` covering world `(x, z)`, if on the chart.
    #[cfg(test)]
    pub fn pixel(&self, x: f32, z: f32) -> Option<(usize, usize)> {
        let k = self.size_m / self.px as f32;
        let (i, j) = ((x - self.min.0) / k, (z - self.min.1) / k);
        (i >= 0.0 && j >= 0.0 && (i as usize) < self.px && (j as usize) < self.px)
            .then_some((i as usize, j as usize))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small chart covers the town, the road and the settlement, shows
    /// the town's asphalt grey and the dirt road brown, and the water where
    /// the generator puts it.
    #[test]
    fn the_chart_shows_the_town_the_road_and_the_river() {
        let mut c = Chart::with_px(1, 256);
        let clock = || 0.0;
        while !c.done() {
            c.step(0.0, &clock);
        }
        let img = c.rgba();
        assert_eq!(img.len(), 256 * 256 * 4);
        let g = Generator::new(1);
        // The pixels around world `p` (a 7 m road can fall between two
        // pixel centres 10 m apart).
        let around = |p: Vec3| {
            let (i, j) = c.pixel(p.x, p.z).expect("on the chart");
            let mut out = Vec::new();
            for dj in 0..3 {
                for di in 0..3 {
                    let n = ((j + dj - 1) * 256 + i + di - 1) * 4;
                    out.push([img[n], img[n + 1], img[n + 2]]);
                }
            }
            out
        };
        let settle = abs(g.settlement());
        assert!(c.pixel(0.0, 0.0).is_some() && c.pixel(settle.x, settle.z).is_some());
        // Halfway along the dirt road (before the ford), the road is brown.
        let mid = settle * 0.3;
        let road = around(Vec3::new(mid.x, 0.0, mid.z));
        assert!(
            road.iter().any(|[r, g, b]| r > g && g > b && r > &100),
            "dirt road brown: {road:?}"
        );
        // The ford's river is water blue a little way off the road.
        let ford = abs(g.ford());
        let across = Vec3::new(-settle.z, 0.0, settle.x).normalize() * 40.0;
        let river = around(ford + across);
        assert!(
            river.iter().any(|[r, g, b]| b > r && g > r),
            "river blue: {river:?}"
        );
        // The town's asphalt grid at the origin: grey.
        let town = around(Vec3::ZERO);
        assert!(
            town.iter().any(|[r, g, b]| r.abs_diff(*b) < 20 && g > &80),
            "town grey: {town:?}"
        );
    }
}
