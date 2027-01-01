//! Ground decals of the open world (FATE-161): where the faded lane paint,
//! cracks, potholes, oil stains, tyre skid marks and scorch marks go, from
//! the seed (`data/ground_decals.ron`).
//!
//! Each decal is a flat rectangle laid on its own patch of road or ground: a
//! centre, a direction, a size and the slope of the surface under it along
//! and across. On the asphalt the road's profile gives the slope (a road is
//! level across), elsewhere the generated ground does. The client draws
//! them all as instances of one quad. Decals are presentation only: no sim
//! system reads them, so no replay or golden moves.
//!
//! The layout is a pure function of the seed and the generator version,
//! built once per world and cached like the roadside props'.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

use fate_core::{Vec2, Vec3};
use serde::Deserialize;

use crate::foliage::FoliageParams;
use crate::roads::Road;
use crate::roadside::RoadsideParams;
use crate::worldgen::Generator;

/// `paint` in `data/ground_decals.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaintParams {
    /// Centre-line dash length, m.
    pub dash_m: f32,
    /// One dash every this, m.
    pub period_m: f32,
    /// Centre-line width, m.
    pub width_m: f32,
    /// Edge lines this far in from the asphalt's edge, m.
    pub edge_inset_m: f32,
    /// Edge line width, m.
    pub edge_width_m: f32,
    /// Share of the dashes worn away.
    pub missing: f32,
    /// Share of the edge pieces worn away.
    pub edge_missing: f32,
    /// Share of the roads whose centre line is yellow.
    pub yellow_share: f32,
    /// How much paint is left, [min, max].
    pub alpha: Vec<f32>,
}

/// `cracks`, `potholes` and `oil` in `data/ground_decals.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScatterParams {
    /// Per kilometre of road.
    pub per_km: f32,
    /// Size, [min, max], m.
    pub size_m: Vec<f32>,
    /// Strength, [min, max].
    pub alpha: Vec<f32>,
}

/// `skids` in `data/ground_decals.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkidParams {
    /// Per kilometre of straight road.
    pub per_km: f32,
    /// Up to this many times more on bends.
    pub bend_boost: f32,
    /// Length, [min, max], m.
    pub length_m: Vec<f32>,
    /// Across both tracks, m.
    pub width_m: f32,
    /// Longest piece, m.
    pub piece_m: f32,
    /// Strength, [min, max].
    pub alpha: Vec<f32>,
}

/// `scorch` in `data/ground_decals.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScorchParams {
    /// Chance of a scorch at each wreck.
    pub at_wreck: f32,
    /// Its size, [min, max], m.
    pub wreck_size_m: Vec<f32>,
    /// Chance at each outpost shack or tower.
    pub at_outpost: f32,
    /// Its size, [min, max], m.
    pub outpost_size_m: Vec<f32>,
    /// Scorches around each point of interest.
    pub per_poi: u32,
    /// Within this of it, m.
    pub poi_radius_m: f32,
    /// Their size, [min, max], m.
    pub poi_size_m: Vec<f32>,
    /// Strength, [min, max].
    pub alpha: Vec<f32>,
}

/// `data/ground_decals.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundDecalParams {
    /// Format version (1).
    pub version: u32,
    /// Cell size, m.
    pub cell_m: f32,
    /// Draw distance per preset [low, medium, high], m.
    pub distance_m: Vec<f32>,
    /// Most decals drawn per preset [low, medium, high].
    pub max: Vec<u32>,
    /// Height above the surface, m.
    pub lift_m: f32,
    /// Lane paint.
    pub paint: PaintParams,
    /// Cracks.
    pub cracks: ScatterParams,
    /// Potholes.
    pub potholes: ScatterParams,
    /// Oil stains.
    pub oil: ScatterParams,
    /// Skid marks.
    pub skids: SkidParams,
    /// Scorch marks.
    pub scorch: ScorchParams,
}

impl GroundDecalParams {
    /// Parses and validates the file.
    pub fn parse(src: &str) -> Result<Self, String> {
        let p: GroundDecalParams = ron::from_str(src).map_err(|e| e.to_string())?;
        if p.version != 1 {
            return Err(format!("unsupported version {}", p.version));
        }
        if p.distance_m.len() != 3 || p.max.len() != 3 {
            return Err("distance_m and max need [low, medium, high]".into());
        }
        for (name, r) in [
            ("paint.alpha", &p.paint.alpha),
            ("cracks.size_m", &p.cracks.size_m),
            ("cracks.alpha", &p.cracks.alpha),
            ("potholes.size_m", &p.potholes.size_m),
            ("potholes.alpha", &p.potholes.alpha),
            ("oil.size_m", &p.oil.size_m),
            ("oil.alpha", &p.oil.alpha),
            ("skids.length_m", &p.skids.length_m),
            ("skids.alpha", &p.skids.alpha),
            ("scorch.wreck_size_m", &p.scorch.wreck_size_m),
            ("scorch.outpost_size_m", &p.scorch.outpost_size_m),
            ("scorch.poi_size_m", &p.scorch.poi_size_m),
            ("scorch.alpha", &p.scorch.alpha),
        ] {
            if r.len() != 2 || r[0] > r[1] {
                return Err(format!("{name}: [min, max] expected"));
            }
        }
        if p.cell_m <= 0.0 || p.paint.period_m <= p.paint.dash_m || p.skids.piece_m <= 0.0 {
            return Err("cell_m and piece_m must be positive, period_m past dash_m".into());
        }
        Ok(p)
    }

    /// The compiled-in file (generated as code on wasm32).
    pub fn builtin() -> &'static GroundDecalParams {
        static P: OnceLock<GroundDecalParams> = OnceLock::new();
        P.get_or_init(|| {
            #[cfg(target_arch = "wasm32")]
            {
                generated()
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                GroundDecalParams::parse(include_str!("../../../data/ground_decals.ron"))
                    .expect("data/ground_decals.ron is valid")
            }
        })
    }
}

/// `data/ground_decals.ron` as code, from `build.rs`.
#[allow(clippy::all)]
pub fn generated() -> GroundDecalParams {
    include!(concat!(env!("OUT_DIR"), "/ground_decals_data.rs"))
}

/// What a decal shows. The code is what the shader reads.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum GroundDecalKind {
    /// White lane paint.
    PaintWhite = 0,
    /// Yellow lane paint.
    PaintYellow = 1,
    /// Cracked asphalt.
    Crack = 2,
    /// A pothole.
    Pothole = 3,
    /// An oil stain.
    Oil = 4,
    /// A pair of tyre skid tracks.
    Skid = 5,
    /// A burn mark.
    Scorch = 6,
}

impl GroundDecalKind {
    /// Every kind, by code.
    pub const ALL: [GroundDecalKind; 7] = [
        Self::PaintWhite,
        Self::PaintYellow,
        Self::Crack,
        Self::Pothole,
        Self::Oil,
        Self::Skid,
        Self::Scorch,
    ];
}

/// One decal: a rectangle `length` × `width` centred on `centre` (on the
/// surface), its length along `dir`, on a plane that rises `grade` per metre
/// along `dir` and `cross` per metre along `dir` turned a quarter left.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct GroundDecal {
    /// What it shows.
    pub kind: GroundDecalKind,
    /// Centre, on the surface, m.
    pub centre: Vec3,
    /// Unit direction of its length (x, z).
    pub dir: Vec2,
    /// Length, m.
    pub length: f32,
    /// Width, m.
    pub width: f32,
    /// Rise per metre along `dir`.
    pub grade: f32,
    /// Rise per metre across.
    pub cross: f32,
    /// Strength, 0 to 1.
    pub alpha: f32,
    /// Pattern seed.
    pub seed: u32,
}

/// A cell of [`GroundDecalParams::cell_m`].
pub type DecalCell = (i32, i32);

/// Every decal of a world, by cell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DecalLayout {
    /// Decals by cell, each list in a fixed order.
    pub cells: BTreeMap<DecalCell, Vec<GroundDecal>>,
    /// How many of each kind, by code.
    pub counts: [usize; 7],
}

impl DecalLayout {
    /// Every decal.
    pub fn len(&self) -> usize {
        self.counts.iter().sum()
    }

    /// No decals (a world without roads).
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The cell holding `(x, z)`.
pub fn cell_of(p: &GroundDecalParams, x: f32, z: f32) -> DecalCell {
    (
        libm::floorf(x / p.cell_m) as i32,
        libm::floorf(z / p.cell_m) as i32,
    )
}

/// A splitmix64 draw to 0..1 from the seed and two keys.
fn unit(seed: u64, a: u64, b: u64) -> f32 {
    let mut h = seed
        ^ a.wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ b.wrapping_mul(0xbf58_476d_1ce4_e5b9)
        ^ 0x6a09_e667_f3bc_c908;
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    (h >> 40) as f32 / (1u64 << 24) as f32
}

/// A stream of draws.
struct Draws {
    seed: u64,
    key: u64,
    n: u64,
}

impl Draws {
    fn next(&mut self) -> f32 {
        self.n += 1;
        unit(self.seed, self.key, self.n)
    }

    fn range(&mut self, r: &[f32]) -> f32 {
        r[0] + (r[1] - r[0]) * self.next()
    }

    /// How many of something at `rate` per unit over `amount`.
    fn count(&mut self, rate: f32, amount: f32) -> u32 {
        let want = rate * amount;
        libm::floorf(want) as u32 + u32::from(self.next() < want - libm::floorf(want))
    }

    fn seed32(&mut self) -> u32 {
        (self.next() * 16_777_216.0) as u32
    }
}

/// A road measured along its length: cumulative distance at each point.
struct Walk<'a> {
    road: &'a Road,
    s: Vec<f32>,
}

/// A place on a road.
#[derive(Copy, Clone)]
struct OnRoad {
    pos: Vec2,
    h: f32,
    dir: Vec2,
    grade: f32,
    /// Turn between this segment and the next, rad.
    bend: f32,
    tunnel: bool,
}

impl<'a> Walk<'a> {
    fn new(road: &'a Road) -> Self {
        let mut s = Vec::with_capacity(road.points.len());
        let mut acc = 0.0;
        for (i, p) in road.points.iter().enumerate() {
            if i > 0 {
                acc += (p.pos - road.points[i - 1].pos).length();
            }
            s.push(acc);
        }
        Self { road, s }
    }

    fn length(&self) -> f32 {
        self.s.last().copied().unwrap_or(0.0)
    }

    /// The place `d` m along.
    fn at(&self, d: f32) -> Option<OnRoad> {
        let pts = &self.road.points;
        if pts.len() < 2 {
            return None;
        }
        let i = self.s.partition_point(|&x| x <= d).clamp(1, pts.len() - 1) - 1;
        let (a, b) = (&pts[i], &pts[i + 1]);
        let len = (self.s[i + 1] - self.s[i]).max(1e-3);
        let t = ((d - self.s[i]) / len).clamp(0.0, 1.0);
        let dir = (b.pos - a.pos) / len;
        let bend = pts.get(i + 2).map_or(0.0, |c| {
            let next = (c.pos - b.pos).normalize_or(dir);
            libm::acosf(dir.dot(next).clamp(-1.0, 1.0))
        });
        Some(OnRoad {
            pos: a.pos.lerp(b.pos, t),
            h: a.h + (b.h - a.h) * t,
            dir,
            grade: (b.h - a.h) / len,
            bend,
            tunnel: a.tunnel || b.tunnel,
        })
    }
}

fn left(v: Vec2) -> Vec2 {
    Vec2::new(-v.y, v.x)
}

fn turn(v: Vec2, a: f32) -> Vec2 {
    let (s, c) = (libm::sinf(a), libm::cosf(a));
    Vec2::new(v.x * c - v.y * s, v.x * s + v.y * c)
}

/// Grid cell of [`Segments`], m.
const SEG_CELL_M: f32 = 16.0;

/// A road segment: the road's index and its two ends.
type Segment = (usize, Vec2, Vec2);

/// Every road segment by grid cell, to find where roads meet.
#[derive(Default)]
struct Segments {
    cells: BTreeMap<(i32, i32), Vec<Segment>>,
}

impl Segments {
    fn key(p: Vec2) -> (i32, i32) {
        (
            libm::floorf(p.x / SEG_CELL_M) as i32,
            libm::floorf(p.y / SEG_CELL_M) as i32,
        )
    }

    fn new(roads: &[Road]) -> Self {
        let mut s = Segments::default();
        for (ri, road) in roads.iter().enumerate() {
            for w in road.points.windows(2) {
                let (a, b) = (w[0].pos, w[1].pos);
                let (ka, kb) = (Self::key(a.min(b)), Self::key(a.max(b)));
                for x in ka.0..=kb.0 {
                    for z in ka.1..=kb.1 {
                        s.cells.entry((x, z)).or_default().push((ri, a, b));
                    }
                }
            }
        }
        s
    }

    /// Whether a road other than `ri` has its centre line within `reach`
    /// of `p`: a junction, or two roads sharing a corridor.
    fn other_within(&self, ri: usize, p: Vec2, reach: f32) -> bool {
        let n = libm::ceilf(reach / SEG_CELL_M) as i32;
        let k = Self::key(p);
        for x in k.0 - n..=k.0 + n {
            for z in k.1 - n..=k.1 + n {
                for (rj, a, b) in self.cells.get(&(x, z)).into_iter().flatten() {
                    if *rj == ri {
                        continue;
                    }
                    let ab = *b - *a;
                    let t = ((p - *a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
                    if (p - (*a + ab * t)).length() < reach {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// The builder: the layout so far.
struct Builder<'a> {
    g: &'a Generator,
    p: &'a GroundDecalParams,
    out: DecalLayout,
    segments: Segments,
}

impl Builder<'_> {
    fn put(&mut self, d: GroundDecal) {
        let c = cell_of(self.p, d.centre.x, d.centre.z);
        self.out.counts[d.kind as usize] += 1;
        self.out.cells.entry(c).or_default().push(d);
    }

    /// A decal on the road at `at`, `lat` m to the left of the centre line,
    /// its length along the road turned by `yaw`.
    #[allow(clippy::too_many_arguments)]
    fn on_road(
        &mut self,
        kind: GroundDecalKind,
        at: OnRoad,
        lat: f32,
        yaw: f32,
        length: f32,
        width: f32,
        alpha: f32,
        seed: u32,
    ) {
        let dir = turn(at.dir, yaw);
        let pos = at.pos + left(at.dir) * lat;
        self.put(GroundDecal {
            kind,
            centre: Vec3::new(pos.x, at.h, pos.y),
            dir,
            length,
            width,
            // The road rises along its own direction and is level across.
            grade: at.grade * dir.dot(at.dir),
            cross: at.grade * left(dir).dot(at.dir),
            alpha,
            seed,
        });
    }

    /// A decal on the generated ground at `(x, z)`.
    fn on_ground(
        &mut self,
        kind: GroundDecalKind,
        at: Vec2,
        dir: Vec2,
        size: f32,
        alpha: f32,
        seed: u32,
    ) {
        let h = |p: Vec2| self.g.column(p.x, p.y).height;
        let side = left(dir);
        let e = (size * 0.4).max(0.5);
        let grade = (h(at + dir * e) - h(at - dir * e)) / (2.0 * e);
        let cross = (h(at + side * e) - h(at - side * e)) / (2.0 * e);
        let y = h(at);
        self.put(GroundDecal {
            kind,
            centre: Vec3::new(at.x, y, at.y),
            dir,
            length: size,
            width: size,
            grade,
            cross,
            alpha,
            seed,
        });
    }

    fn road(&mut self, ri: usize, road: &Road, width: f32) {
        let p = self.p;
        let w = Walk::new(road);
        let total = w.length();
        let mut r = Draws {
            seed: self.g.seed,
            key: ri as u64,
            n: 0,
        };
        let half = width * 0.5;
        // Lane paint: centre dashes.
        let pp = &p.paint;
        let yellow = r.next() < pp.yellow_share;
        let centre_kind = if yellow {
            GroundDecalKind::PaintYellow
        } else {
            GroundDecalKind::PaintWhite
        };
        let mut d = pp.period_m * r.next();
        while d + pp.dash_m < total {
            let keep = r.next() >= pp.missing;
            let alpha = r.range(&pp.alpha);
            let seed = r.seed32();
            if let Some(at) = w.at(d + pp.dash_m * 0.5)
                && keep
                && !at.tunnel
                && !self.segments.other_within(ri, at.pos, width + pp.dash_m)
            {
                self.on_road(
                    centre_kind,
                    at,
                    0.0,
                    0.0,
                    pp.dash_m,
                    pp.width_m,
                    alpha,
                    seed,
                );
            }
            d += pp.period_m;
        }
        // Edge lines, a piece per road step each side.
        let lat = half - pp.edge_inset_m;
        for k in 0..road.points.len().saturating_sub(1) {
            let len = w.s[k + 1] - w.s[k];
            for side in [1.0, -1.0] {
                let keep = r.next() >= pp.edge_missing;
                let alpha = r.range(&pp.alpha) * 0.8;
                let seed = r.seed32();
                if let Some(at) = w.at(w.s[k] + len * 0.5)
                    && keep
                    && !at.tunnel
                    && !self.segments.other_within(ri, at.pos, width + len * 0.5)
                {
                    self.on_road(
                        GroundDecalKind::PaintWhite,
                        at,
                        side * lat,
                        0.0,
                        len,
                        pp.edge_width_m,
                        alpha,
                        seed,
                    );
                }
            }
        }
        // Cracks, potholes and oil, scattered along the asphalt.
        let km = total / 1000.0;
        for (kind, sp, spread) in [
            (GroundDecalKind::Crack, &p.cracks, 0.85),
            (GroundDecalKind::Pothole, &p.potholes, 0.8),
            (GroundDecalKind::Oil, &p.oil, 0.5),
        ] {
            for _ in 0..r.count(sp.per_km, km) {
                let s = r.next() * total;
                let size = r.range(&sp.size_m);
                let mut off = (r.next() * 2.0 - 1.0) * (half - size * 0.5).max(0.0) * spread;
                if kind == GroundDecalKind::Oil {
                    // Near the middle of a lane, where engines drip.
                    off = (if r.next() < 0.5 { 1.0 } else { -1.0 }) * half * 0.5 + off * 0.3;
                }
                let yaw = r.next() * core::f32::consts::TAU;
                let alpha = r.range(&sp.alpha);
                let seed = r.seed32();
                let aspect = if kind == GroundDecalKind::Crack {
                    0.55 + 0.45 * r.next()
                } else {
                    0.75 + 0.25 * r.next()
                };
                if let Some(at) = w.at(s)
                    && !at.tunnel
                {
                    self.on_road(kind, at, off, yaw, size, size * aspect, alpha, seed);
                }
            }
        }
        // Skid marks: more on bends, in a lane, in pieces along the road.
        let sk = &p.skids;
        let tries = r.count(sk.per_km * sk.bend_boost, km);
        for _ in 0..tries {
            let s = r.next() * total;
            let accept = r.next();
            let length = r.range(&sk.length_m);
            let lane = if r.next() < 0.5 { 1.0 } else { -1.0 } * half * 0.5;
            let alpha = r.range(&sk.alpha);
            let wobble = (r.next() - 0.5) * 0.08;
            let Some(at) = w.at(s) else { continue };
            // A bend of 0.2 rad over one step counts fully; straight road
            // keeps 1 / bend_boost of the tries.
            let keep = (1.0 / sk.bend_boost + at.bend / 0.2).min(1.0);
            if accept >= keep || at.tunnel {
                continue;
            }
            let pieces = libm::ceilf(length / sk.piece_m).max(1.0) as u32;
            let piece = length / pieces as f32;
            for k in 0..pieces {
                let Some(pa) = w.at(s + piece * (k as f32 + 0.5)) else {
                    break;
                };
                if pa.tunnel || self.segments.other_within(ri, pa.pos, width) {
                    break;
                }
                // The tracks fade in and out at the ends.
                let ends = if k == 0 || k + 1 == pieces { 0.6 } else { 1.0 };
                let seed = r.seed32();
                let drift = lane + wobble * piece * k as f32;
                self.on_road(
                    GroundDecalKind::Skid,
                    pa,
                    drift,
                    wobble,
                    piece * 1.05,
                    sk.width_m,
                    alpha * ends,
                    seed,
                );
            }
        }
    }

    fn scorch(&mut self) {
        let p = self.p;
        let sc = &p.scorch;
        let rp = RoadsideParams::builtin();
        let fp = FoliageParams::builtin();
        let id = |name: &str| {
            fp.species
                .iter()
                .position(|s| s.id == name)
                .map(|i| i as u16)
        };
        let (wreck, shack, tower) = (
            id(&rp.wrecks.wreck),
            id(&rp.outposts.shack),
            id(&rp.outposts.tower),
        );
        let mut r = Draws {
            seed: self.g.seed,
            key: 0x5c0_7c4,
            n: 0,
        };
        let props = crate::roadside::layout(self.g);
        for inst in props.cells.values().flatten() {
            let sp = Some(inst.species);
            let (chance, size) = if sp == wreck {
                (sc.at_wreck, &sc.wreck_size_m)
            } else if sp == shack || sp == tower {
                (sc.at_outpost, &sc.outpost_size_m)
            } else {
                continue;
            };
            let roll = r.next();
            let s = r.range(size);
            let off = Vec2::new(r.next() - 0.5, r.next() - 0.5) * 2.0;
            let yaw = r.next() * core::f32::consts::TAU;
            let alpha = r.range(&sc.alpha);
            let seed = r.seed32();
            if roll >= chance {
                continue;
            }
            let at = inst.pos.chunk.as_vec3() * fate_core::CHUNK_SIZE + inst.pos.local;
            let at = Vec2::new(at.x, at.z) + off;
            self.on_ground(
                GroundDecalKind::Scorch,
                at,
                turn(Vec2::X, yaw),
                s,
                alpha,
                seed,
            );
        }
        let Some(net) = self.g.roads() else { return };
        for poi in &net.pois {
            for _ in 0..sc.per_poi {
                let a = r.next() * core::f32::consts::TAU;
                let d = libm::sqrtf(r.next()) * sc.poi_radius_m;
                let s = r.range(&sc.poi_size_m);
                let yaw = r.next() * core::f32::consts::TAU;
                let alpha = r.range(&sc.alpha);
                let seed = r.seed32();
                let at = *poi + turn(Vec2::X, a) * d;
                self.on_ground(
                    GroundDecalKind::Scorch,
                    at,
                    turn(Vec2::X, yaw),
                    s,
                    alpha,
                    seed,
                );
            }
        }
    }
}

/// Builds the layout of `g`'s world (empty without roads).
pub fn build(g: &Generator, p: &GroundDecalParams) -> DecalLayout {
    let Some(net) = g.roads() else {
        return DecalLayout::default();
    };
    let mut b = Builder {
        g,
        p,
        out: DecalLayout::default(),
        segments: Segments::new(&net.roads),
    };
    let width = net.params.width_m;
    for (ri, road) in net.roads.iter().enumerate() {
        b.road(ri, road, width);
    }
    b.scorch();
    b.out
}

/// The layout of `g`'s world, built once per seed and generator version.
pub fn layout(g: &Generator) -> Arc<DecalLayout> {
    static CACHE: Mutex<Vec<(u64, u32, Arc<DecalLayout>)>> = Mutex::new(Vec::new());
    let key = (g.seed, g.gen_version());
    if g.roads().is_none() {
        return Arc::new(DecalLayout::default());
    }
    {
        let c = CACHE.lock().expect("decal cache");
        if let Some((_, _, l)) = c.iter().find(|(s, v, _)| (*s, *v) == key) {
            return l.clone();
        }
    }
    let l = Arc::new(build(g, GroundDecalParams::builtin()));
    let mut c = CACHE.lock().expect("decal cache");
    if c.len() >= 4 {
        c.remove(0);
    }
    c.push((key.0, key.1, l.clone()));
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generated_data_matches_the_file() {
        assert_eq!(&generated(), GroundDecalParams::builtin());
    }

    #[test]
    fn the_layout_is_a_function_of_the_seed_and_has_every_kind() {
        let g = Generator::open_world(26);
        let p = GroundDecalParams::builtin();
        let a = build(&g, p);
        assert_eq!(a, build(&g, p));
        for k in GroundDecalKind::ALL {
            assert!(a.counts[k as usize] > 0, "no {k:?}");
        }
        for (cell, ds) in &a.cells {
            for d in ds {
                assert_eq!(cell_of(p, d.centre.x, d.centre.z), *cell);
                assert!((d.dir.length() - 1.0).abs() < 1e-3);
                assert!(d.length > 0.0 && d.width > 0.0 && (0.0..=1.0).contains(&d.alpha));
                assert!(d.grade.is_finite() && d.cross.is_finite() && d.centre.y.is_finite());
            }
        }
    }

    #[test]
    fn road_decals_lie_on_the_asphalt() {
        let g = Generator::open_world(26);
        let p = GroundDecalParams::builtin();
        let l = build(&g, p);
        let net = g.roads().unwrap();
        let half = net.params.width_m * 0.5;
        let mut checked = 0;
        for d in l.cells.values().flatten() {
            if matches!(d.kind, GroundDecalKind::Scorch) {
                continue;
            }
            // The centre is within the asphalt of some road, at its height.
            let c = Vec2::new(d.centre.x, d.centre.z);
            let near = net.roads.iter().flat_map(|r| r.points.windows(2)).any(|w| {
                let ab = w[1].pos - w[0].pos;
                let t = ((c - w[0].pos).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
                let q = w[0].pos + ab * t;
                let h = w[0].h + (w[1].h - w[0].h) * t;
                (c - q).length() <= half + 0.5 && (d.centre.y - h).abs() < 0.3
            });
            assert!(near, "{d:?} is off the road");
            checked += 1;
            if checked > 3000 {
                break;
            }
        }
        assert!(checked > 100);
    }
}
