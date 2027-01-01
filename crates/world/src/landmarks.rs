//! Landmarks of the open world (FATE-128): hand-authored set pieces (a
//! crashed airliner, a half-collapsed apartment block, ...) that tell the
//! story of a fallen world, placed as a pure function of the seed
//! (`data/landmarks.ron`) so every open world has them.
//!
//! A landmark is a few parts, each a foliage species of kind
//! [`FoliageKind::Prop`](crate::foliage::FoliageKind), laid out in the
//! landmark's own frame and turned with it, plus strewn debris. They are
//! placed with the roadside props ([`crate::roadside::build`] calls
//! [`place`] last), so they collide, stream, LOD and are dug away like any
//! prop, with no new machinery in the simulation. Big landmarks are split
//! into parts so each streams and LODs on its own.
//!
//! The sites ([`LandmarkSite`]) are kept in the roadside layout for the
//! game's loot caches, the client's lighting moments and the docs' map.

use std::sync::OnceLock;

use fate_core::Vec2;
use fate_core::rng::{self, Rng};
use serde::Deserialize;

use crate::roads::RoadNetwork;
use crate::roadside::Builder;

/// A part of a landmark: one prop in the landmark's frame.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LandmarkPart {
    /// The prop species.
    pub species: String,
    /// `[x, z]` in the landmark's frame, m.
    pub at: Vec<f32>,
    /// Its turn on top of the landmark's, deg.
    pub yaw_deg: f32,
    /// How far it is sunk into the ground, m.
    pub sink_m: f32,
}

/// Debris strewn around a landmark.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LandmarkScatter {
    /// The prop species.
    pub species: String,
    /// How many.
    pub count: u32,
    /// Centre of the strewn disc, `[x, z]` in the landmark's frame, m.
    pub at: Vec<f32>,
    /// Radius of the disc, m.
    pub radius_m: f32,
}

/// A loot cache at a landmark.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LandmarkLoot {
    /// The cache prefab (`data/caches/<cache>.ron`).
    pub cache: String,
    /// The store table it rolls.
    pub table: String,
    /// `[x, z]` in the landmark's frame, m.
    pub at: Vec<f32>,
}

/// A lighting moment at a landmark (the client's alone).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LandmarkMoment {
    /// `smoke`, `flicker` or `dust`.
    pub kind: String,
    /// `[x, z]` in the landmark's frame, m.
    pub at: Vec<f32>,
    /// Height above the ground, m.
    pub height_m: f32,
}

/// One kind of landmark.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LandmarkKind {
    /// Its id.
    pub id: String,
    /// Its name in the docs.
    pub name: String,
    /// How many per world.
    pub count: u32,
    /// Its disc, m.
    pub radius_m: f32,
    /// Most the ground may rise across the disc, m.
    pub max_relief_m: f32,
    /// No trees or rocks within this of its centre, m.
    pub clear_m: f32,
    /// If above 0, its centre is within this of a road's centre line (a
    /// gas station or an overpass belongs beside a road), m.
    pub near_road_m: f32,
    /// Its parts.
    pub parts: Vec<LandmarkPart>,
    /// Debris strewn around it.
    pub scatter: Vec<LandmarkScatter>,
    /// Its loot caches.
    pub loot: Vec<LandmarkLoot>,
    /// Its lighting moments.
    pub moments: Vec<LandmarkMoment>,
}

/// `data/landmarks.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LandmarkParams {
    /// Format version (1).
    pub version: u32,
    /// Nearest a landmark stands to the town (the spawn), m.
    pub min_from_spawn_m: f32,
    /// Farthest, m.
    pub max_from_spawn_m: f32,
    /// Nearest to the settlement, m.
    pub min_from_settlement_m: f32,
    /// Gap to a point of interest beyond the landmark's disc, m.
    pub poi_gap_m: f32,
    /// Gap from a road's shoulder to the disc, m.
    pub road_gap_m: f32,
    /// Gap from the mission route to the disc, m.
    pub route_gap_m: f32,
    /// Gap between two landmarks' discs, m.
    pub min_gap_m: f32,
    /// Spacing of the disc's test points, m.
    pub sample_m: f32,
    /// Sites drawn per landmark before giving up.
    pub tries: u32,
    /// The kinds.
    pub kinds: Vec<LandmarkKind>,
}

impl LandmarkParams {
    /// Parses and validates the file.
    pub fn parse(src: &str) -> Result<Self, String> {
        let p: LandmarkParams = ron::from_str(src).map_err(|e| e.to_string())?;
        if p.version != 1 {
            return Err(format!("unsupported version {}", p.version));
        }
        if p.sample_m <= 0.0 || p.min_from_spawn_m >= p.max_from_spawn_m {
            return Err("sample_m must be positive and the ring not empty".into());
        }
        for k in &p.kinds {
            let xz = k
                .parts
                .iter()
                .map(|v| &v.at)
                .chain(k.scatter.iter().map(|v| &v.at))
                .chain(k.loot.iter().map(|v| &v.at))
                .chain(k.moments.iter().map(|v| &v.at));
            for at in xz {
                if at.len() != 2 {
                    return Err(format!("{}: `at` takes [x, z]", k.id));
                }
            }
            for m in &k.moments {
                if !matches!(m.kind.as_str(), "smoke" | "flicker" | "dust") {
                    return Err(format!("{}: unknown moment `{}`", k.id, m.kind));
                }
            }
        }
        Ok(p)
    }

    /// The compiled-in file: parsed natively, and on wasm32 built by code
    /// `build.rs` generates from it (no deserializer in the browser build).
    pub fn builtin() -> &'static LandmarkParams {
        static P: OnceLock<LandmarkParams> = OnceLock::new();
        P.get_or_init(|| {
            #[cfg(target_arch = "wasm32")]
            {
                generated()
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                LandmarkParams::parse(include_str!("../../../data/landmarks.ron"))
                    .expect("data/landmarks.ron is valid")
            }
        })
    }
}

/// `data/landmarks.ron` as code, from `build.rs`.
#[allow(clippy::all)]
pub fn generated() -> LandmarkParams {
    include!(concat!(env!("OUT_DIR"), "/landmarks_data.rs"))
}

/// A placed landmark.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LandmarkSite {
    /// Index into [`LandmarkParams::kinds`].
    pub kind: usize,
    /// Its centre, `(x, z)`.
    pub centre: Vec2,
    /// The turn of its frame about +Y, rad.
    pub yaw: f32,
    /// The ground at its centre, m.
    pub ground: f32,
}

impl LandmarkSite {
    /// The world `(x, z)` of `[x, z]` in its frame.
    pub fn to_world(&self, at: &[f32]) -> Vec2 {
        frame(self.centre, self.yaw, at[0], at[1])
    }
}

/// `(u, v)` in a frame at `c` turned by `yaw` about +Y, in world `(x, z)`.
/// A turn of `yaw` about +Y takes +X to (cos, −sin) and +Z to (sin, cos).
fn frame(c: Vec2, yaw: f32, u: f32, v: f32) -> Vec2 {
    let (sn, cs) = (libm::sinf(yaw), libm::cosf(yaw));
    Vec2::new(c.x + u * cs + v * sn, c.y - u * sn + v * cs)
}

/// The stream id of landmark draws.
const LANDMARK_STREAM: u64 = 0x1a4d_3a2c_0128;

/// A uniform draw in [0, 1) from 24 bits.
fn unit01(r: &mut impl Rng) -> f32 {
    (r.next_u64() >> 40) as f32 / (1u32 << 24) as f32
}

/// Places every landmark of `p` in `b`'s world and returns the sites, in
/// kind order. Each landmark draws from its own stream, so one kind's sites
/// never shift another's draws; a landmark whose `tries` all fail is left
/// out.
pub(crate) fn place(b: &mut Builder, net: &RoadNetwork, p: &LandmarkParams) -> Vec<LandmarkSite> {
    let g = b.g;
    let settle = g.settlement();
    let settle = settle.chunk.as_vec3() * fate_core::CHUNK_SIZE + settle.local;
    let settle = Vec2::new(settle.x, settle.z);
    let mut sites: Vec<LandmarkSite> = Vec::new();
    for (ki, k) in p.kinds.iter().enumerate() {
        for n in 0..k.count {
            let mut r = rng::stream(
                g.seed ^ ((ki as u64) << 48 | (n as u64) << 32),
                LANDMARK_STREAM,
            );
            for _ in 0..p.tries {
                // Every try draws the same three numbers, kept or not.
                let (a, d, y) = (unit01(&mut r), unit01(&mut r), unit01(&mut r));
                let (c, yaw) = if k.near_road_m > 0.0 {
                    // Beside a road: a point along a random road, set back
                    // just past the road gap, the frame's +z pointing away
                    // from the road (its front towards it).
                    let Some((c, yaw)) = beside_road(net, p, k, a, d, y) else {
                        continue;
                    };
                    (c, yaw)
                } else {
                    let (r0, r1) = (p.min_from_spawn_m, p.max_from_spawn_m);
                    // Uniform over the ring's area.
                    let rad = libm::sqrtf(r0 * r0 + d * (r1 * r1 - r0 * r0));
                    let ang = a * core::f32::consts::TAU;
                    let c = Vec2::new(rad * libm::cosf(ang), rad * libm::sinf(ang));
                    (c, y * core::f32::consts::TAU)
                };
                if let Some(ground) = site_ok(b, net, p, k, c, &settle, &sites) {
                    sites.push(LandmarkSite {
                        kind: ki,
                        centre: c,
                        yaw,
                        ground,
                    });
                    build(b, k, sites.last().expect("just pushed"), &mut r);
                    break;
                }
            }
        }
    }
    sites
}

/// A site beside a road for landmark `k` from three draws: which road
/// point (`a`, over every road's points, about uniform in length), which
/// side (`d`) and the set-back (`y`, from just clear of the road to
/// `near_road_m`). `None` if `k` cannot fit within `near_road_m`.
fn beside_road(
    net: &RoadNetwork,
    p: &LandmarkParams,
    k: &LandmarkKind,
    a: f32,
    d: f32,
    y: f32,
) -> Option<(Vec2, f32)> {
    let band = net.params.width_m * 0.5 + net.params.shoulder_m;
    let near = band + p.road_gap_m + k.radius_m + 1.0;
    if near > k.near_road_m {
        return None;
    }
    let total: usize = net
        .roads
        .iter()
        .map(|r| r.points.len().saturating_sub(1))
        .sum();
    if total == 0 {
        return None;
    }
    let mut i = ((a * total as f32) as usize).min(total - 1);
    let road = net.roads.iter().find(|r| {
        let n = r.points.len().saturating_sub(1);
        if i < n {
            true
        } else {
            i -= n;
            false
        }
    })?;
    let (p0, p1) = (road.points[i], road.points[i + 1]);
    if p0.tunnel || p1.tunnel {
        return None;
    }
    let dir = (p1.pos - p0.pos).normalize_or(Vec2::X);
    let side = if d < 0.5 { 1.0 } else { -1.0 };
    let n = Vec2::new(-dir.y, dir.x) * side;
    let off = near + y * (k.near_road_m - near);
    let c = (p0.pos + p1.pos) * 0.5 + n * off;
    // The frame's +z is (sin ψ, cos ψ): away from the road.
    Some((c, libm::atan2f(n.x, n.y)))
}

/// Whether landmark `k` fits at `c`; the ground at `c` if it does.
fn site_ok(
    b: &Builder,
    net: &RoadNetwork,
    p: &LandmarkParams,
    k: &LandmarkKind,
    c: Vec2,
    settle: &Vec2,
    sites: &[LandmarkSite],
) -> Option<f32> {
    let g = b.g;
    if !(p.min_from_spawn_m..=p.max_from_spawn_m).contains(&c.length()) {
        return None;
    }
    if (c - *settle).length() < p.min_from_settlement_m + k.radius_m {
        return None;
    }
    if net
        .pois
        .iter()
        .any(|q| (c - *q).length() < p.poi_gap_m + k.radius_m)
    {
        return None;
    }
    if sites
        .iter()
        .any(|s| (c - s.centre).length() < p.min_gap_m + k.radius_m + p.kinds[s.kind].radius_m)
    {
        return None;
    }
    // Cheap tests at the centre first.
    if g.route_clearance(c) < p.route_gap_m + k.radius_m || !b.dry(c.x, c.y) {
        return None;
    }
    if k.near_road_m > 0.0
        && net
            .nearest(c)
            .is_none_or(|h| h.dist > k.near_road_m || h.tunnel)
    {
        return None;
    }
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    let steps = (k.radius_m / p.sample_m).ceil() as i32;
    for j in -steps..=steps {
        for i in -steps..=steps {
            let o = Vec2::new(i as f32, j as f32) * p.sample_m;
            if o.length() > k.radius_m {
                continue;
            }
            let q = c + o;
            if !b.dry(q.x, q.y) || !b.off_roads(net, q, p.road_gap_m) {
                return None;
            }
            let h = g.column(q.x, q.y).height;
            lo = lo.min(h);
            hi = hi.max(h);
            if hi - lo > k.max_relief_m {
                return None;
            }
        }
    }
    Some(g.column(c.x, c.y).height)
}

/// Puts landmark `k`'s parts and debris at `s`.
fn build(b: &mut Builder, k: &LandmarkKind, s: &LandmarkSite, r: &mut impl Rng) {
    for part in &k.parts {
        let q = s.to_world(&part.at);
        let h = b.g.column(q.x, q.y).height - part.sink_m;
        b.put(
            &part.species,
            q.x,
            q.y,
            Some(h),
            s.yaw + part.yaw_deg.to_radians(),
        );
    }
    for sc in &k.scatter {
        for _ in 0..sc.count {
            // Every piece draws the same three numbers, placed or not.
            let (a, d, y) = (unit01(r), unit01(r), unit01(r));
            let rad = sc.radius_m * libm::sqrtf(d);
            let ang = a * core::f32::consts::TAU;
            let q = s.to_world(&[
                sc.at[0] + rad * libm::cosf(ang),
                sc.at[1] + rad * libm::sinf(ang),
            ]);
            if b.dry(q.x, q.y) {
                b.put(&sc.species, q.x, q.y, None, y * core::f32::consts::TAU);
            }
        }
    }
    b.clear(s.centre, k.clear_m);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generated_data_matches_the_file() {
        assert_eq!(&generated(), LandmarkParams::builtin());
    }

    #[test]
    fn frame_turns_like_a_yaw() {
        let c = Vec2::new(10.0, 20.0);
        let q = frame(c, core::f32::consts::FRAC_PI_2, 1.0, 0.0);
        assert!((q - Vec2::new(10.0, 19.0)).length() < 1e-5);
    }
}
