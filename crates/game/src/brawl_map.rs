//! Scrapyard Brawl's yard (FATE-62): its ground, what stands in it and the
//! bots' way round it, all from `brawl.map` in
//! `data/activities/scrapyard_brawl.ron` ([`BrawlMap`]).
//!
//! The file lists one half of the yard, team 0's (+Z). The other half is the
//! same turned half a turn about the middle, so neither team has the better
//! side. The ground is voxel terrain ([`YardSource`]): rough dirt with
//! ditches, berms and mounds ([`Earthwork`]), roads, and a raised concrete
//! pad in the middle whose slope is the way up from every side.
//!
//! The pieces ([`PieceKind`]) are plain shapes of the size the file gives
//! until their models land.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use fate_core::{Quat, Vec3};
use fate_sim::{Isometry, Shape};
use fate_world::noise::{fbm2, smoothstep};
use fate_world::voxel::{Chunk, ChunkCoord, Material, SAMPLES, index};
use fate_world::world_data::{ChunkSource, sample_index};
use serde::Deserialize;

/// The yard, as the file has it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrawlMap {
    /// The square's side, m.
    pub size_m: f32,
    /// The front spawn rows' distance from the centre, m.
    pub spawn_z: f32,
    /// How far the ground rises and falls, m either way.
    pub rough_m: f32,
    /// The size of its bumps, m.
    pub rough_scale_m: f32,
    /// The raised pad the hold zone is on.
    pub pad: Pad,
    /// Ditches, berms and mounds of one half.
    pub earth: Vec<Earthwork>,
    /// Roads of one half.
    pub roads: Vec<Road>,
    /// The size of each kind of piece.
    pub sizes: Vec<PieceSize>,
    /// The pieces of one half.
    pub pieces: Vec<Piece>,
    /// Loose, breakable wrecks of one half: (x, z), m.
    pub wrecks: Vec<(f32, f32)>,
}

/// A round raised pad in the middle.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pad {
    /// The flat top's radius, m.
    pub radius_m: f32,
    /// Its height, m.
    pub height_m: f32,
    /// The slope round it, m from its top to the ground.
    pub slope_m: f32,
}

/// Earth heaped up or dug out along a line.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Earthwork {
    /// One end of its middle line, (x, z), m.
    pub from: (f32, f32),
    /// The other end.
    pub to: (f32, f32),
    /// How far its sides reach from the line, m.
    pub half_width_m: f32,
    /// Its height, m; below 0 it is a ditch.
    pub height_m: f32,
}

/// A straight road.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Road {
    /// One end, (x, z), m.
    pub from: (f32, f32),
    /// The other end.
    pub to: (f32, f32),
    /// Half its width, m.
    pub half_width_m: f32,
}

/// What a piece is.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
pub enum PieceKind {
    /// A shipping container.
    Container,
    /// Crushed cars on top of each other.
    CarStack,
    /// A mound of scrap.
    ScrapPile,
    /// A yard crane.
    Crane,
    /// A panel of the fence round the yard.
    Fence,
    /// The weigh station's gantry over the hold zone.
    Gantry,
    /// A low concrete barrier.
    Barrier,
}

impl PieceKind {
    /// Every kind.
    pub const ALL: [Self; 7] = [
        Self::Container,
        Self::CarStack,
        Self::ScrapPile,
        Self::Crane,
        Self::Fence,
        Self::Gantry,
        Self::Barrier,
    ];

    /// Its name for people.
    pub fn name(self) -> &'static str {
        match self {
            Self::Container => "shipping container",
            Self::CarStack => "car stack",
            Self::ScrapPile => "scrap pile",
            Self::Crane => "yard crane",
            Self::Fence => "fence panel",
            Self::Gantry => "weigh-station gantry",
            Self::Barrier => "low barrier",
        }
    }
}

/// The room a kind of piece takes up.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PieceSize {
    /// Which kind.
    pub kind: PieceKind,
    /// Its length, height and depth, m.
    pub size_m: (f32, f32, f32),
}

/// A piece in the yard.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Piece {
    /// What it is.
    pub kind: PieceKind,
    /// The middle of its footprint, (x, z), m.
    pub at: (f32, f32),
    /// Turned this far about +Y, degrees. 0 is long along X.
    #[serde(default)]
    pub yaw_deg: f32,
    /// This many on top of each other.
    #[serde(default = "one")]
    pub high: u32,
}

fn one() -> u32 {
    1
}

/// Legs of the gantry and tower of the crane, m across.
const LEG_M: f32 = 1.2;
const TOWER_M: f32 = 2.0;
/// The flat ground of a spawn area: half its size, and how far it blends into
/// the rough, m.
const SPAWN_FLAT: (f32, f32) = (42.0, 18.0);
const FLAT_BLEND_M: f32 = 8.0;
/// Vehicles in a spawn row, the room each has, and from row to row, m.
const ROW: usize = 6;
const ROW_STEP_M: f32 = 9.0;
/// Ground noise's own seed: the yard is the same in every match.
const GROUND_SEED: u32 = 62;

/// The distance from `(x, z)` to the line from `a` to `b`.
fn line_distance(x: f32, z: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dz) = (b.0 - a.0, b.1 - a.1);
    let (px, pz) = (x - a.0, z - a.1);
    let len2 = dx * dx + dz * dz;
    let t = if len2 > 0.0 {
        ((px * dx + pz * dz) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (ex, ez) = (px - dx * t, pz - dz * t);
    libm::sqrtf(ex * ex + ez * ez)
}

/// A turn of `deg` about +Y, from libm (the same bits everywhere).
fn about_y(deg: f32) -> Quat {
    let a = deg.to_radians() * 0.5;
    Quat::from_xyzw(0.0, libm::sinf(a), 0.0, libm::cosf(a))
}

impl BrawlMap {
    /// Checks the numbers.
    pub fn check(&self) -> Result<(), String> {
        let half = self.size_m * 0.5;
        if self.size_m <= 0.0 || self.spawn_z <= 0.0 || self.spawn_z >= half {
            return Err("brawl: the spawns must lie inside the yard".into());
        }
        if self.pad.radius_m <= 0.0 || self.pad.slope_m <= 0.0 || self.rough_scale_m <= 0.0 {
            return Err("brawl: the pad needs a radius and a slope, the ground a scale".into());
        }
        if self.earth.iter().any(|e| e.half_width_m <= 0.0)
            || self.roads.iter().any(|r| r.half_width_m <= 0.0)
        {
            return Err("brawl: earthworks and roads need a width".into());
        }
        for k in PieceKind::ALL {
            let mut of = self.sizes.iter().filter(|s| s.kind == k);
            let (Some(s), None) = (of.next(), of.next()) else {
                return Err(format!("brawl: {k:?} needs one size"));
            };
            if s.size_m.0 <= 0.0 || s.size_m.1 <= 0.0 || s.size_m.2 <= 0.0 {
                return Err(format!("brawl: {k:?}'s size must be above 0"));
            }
        }
        let inside = |(x, z): (f32, f32)| x.abs() < half && z.abs() < half;
        if !self.pieces.iter().all(|p| inside(p.at) && p.high > 0)
            || !self.wrecks.iter().all(|w| inside(*w))
        {
            return Err("brawl: pieces and wrecks must stand inside the yard".into());
        }
        Ok(())
    }

    /// The length, height and depth of `kind`, m.
    pub fn size(&self, kind: PieceKind) -> Vec3 {
        self.sizes
            .iter()
            .find(|s| s.kind == kind)
            .map_or(Vec3::ONE, |s| Vec3::new(s.size_m.0, s.size_m.1, s.size_m.2))
    }

    /// The ground's height at `(x, z)`, m.
    pub fn height(&self, x: f32, z: f32) -> f32 {
        let r = libm::sqrtf(x * x + z * z);
        let on_pad = 1.0 - smoothstep(self.pad.radius_m, self.pad.radius_m + self.pad.slope_m, r);
        let out = |v: f32, half: f32| (v.abs() - half).max(0.0);
        let (sx, sz) = (
            out(x, SPAWN_FLAT.0),
            out(z.abs() - self.spawn_z - 9.0, SPAWN_FLAT.1),
        );
        let spawn = 1.0 - smoothstep(0.0, FLAT_BLEND_M, libm::sqrtf(sx * sx + sz * sz));
        // The same both ways round.
        let noise = |x, z| fbm2(x, z, self.rough_scale_m, 2, GROUND_SEED);
        let rough = 0.5 * (noise(x, z) + noise(-x, -z)) * self.rough_m;
        let mut h = rough * (1.0 - on_pad) * (1.0 - spawn) + self.pad.height_m * on_pad;
        for e in &self.earth {
            for (x, z) in [(x, z), (-x, -z)] {
                let d = line_distance(x, z, e.from, e.to);
                if d < e.half_width_m {
                    h += e.height_m * (1.0 - smoothstep(0.25 * e.half_width_m, e.half_width_m, d));
                }
            }
        }
        h
    }

    /// What the ground's surface is made of at `(x, z)`.
    pub fn surface(&self, x: f32, z: f32) -> Material {
        let both = [(x, z), (-x, -z)];
        if x * x + z * z <= self.pad.radius_m * self.pad.radius_m {
            return Material::Concrete;
        }
        let dug = |e: &Earthwork| {
            e.height_m < 0.0
                && both
                    .iter()
                    .any(|p| line_distance(p.0, p.1, e.from, e.to) < e.half_width_m * 0.6)
        };
        if self.earth.iter().any(dug) {
            return Material::Sand;
        }
        let road = |r: &Road| {
            both.iter()
                .any(|p| line_distance(p.0, p.1, r.from, r.to) < r.half_width_m)
        };
        if self.roads.iter().any(road) {
            return Material::Asphalt;
        }
        Material::Dirt
    }

    /// The lowest and highest the ground gets, m.
    fn bounds(&self) -> (f32, f32) {
        let (mut lo, mut hi) = (-self.rough_m, self.rough_m + self.pad.height_m.max(0.0));
        for e in &self.earth {
            lo += e.height_m.min(0.0);
            hi += e.height_m.max(0.0);
        }
        (lo, hi)
    }

    /// The spawn point of player `k` of `team`: rows of six abreast, team 0
    /// on +Z facing −Z, team 1 on −Z facing +Z.
    pub fn spawn(&self, team: u8, k: usize) -> Isometry {
        let x = ((k % ROW) as f32 - (ROW as f32 - 1.0) * 0.5) * ROW_STEP_M;
        let z = self.spawn_z + (k / ROW) as f32 * ROW_STEP_M;
        let (x, z, rot) = if team == 0 {
            (x, z, Quat::IDENTITY)
        } else {
            // Half a turn about +Y, exactly.
            (-x, -z, Quat::from_xyzw(0.0, 1.0, 0.0, 0.0))
        };
        Isometry {
            pos: Vec3::new(x, self.height(x, z) + 0.05, z),
            rot,
        }
    }

    /// The loose wrecks of both halves, on the ground.
    pub fn wreck_poses(&self) -> Vec<Isometry> {
        self.wrecks
            .iter()
            .flat_map(|(x, z)| [(*x, *z), (-x, -z)])
            .map(|(x, z)| Isometry::from_pos(Vec3::new(x, self.height(x, z) + 0.2, z)))
            .collect()
    }

    /// Everything that stands in the yard, both halves and the bounds.
    pub fn placed(&self) -> Vec<Placed> {
        let mut out = Vec::new();
        let mut put = |kind, x: f32, z: f32, yaw: f32, high: u32| {
            let half = self.size(kind) * 0.5;
            let rot = about_y(yaw);
            // On the lowest ground under it, so no corner floats.
            let ground = [
                (-1.0, -1.0),
                (1.0, -1.0),
                (-1.0, 1.0),
                (1.0, 1.0),
                (0.0, 0.0),
            ]
            .map(|(a, b)| rot * Vec3::new(half.x * a, 0.0, half.z * b))
            .map(|c| self.height(x + c.x, z + c.z))
            .into_iter()
            .fold(f32::MAX, f32::min);
            for n in 0..high {
                out.push(Placed {
                    kind,
                    at: Isometry {
                        pos: Vec3::new(x, ground + n as f32 * half.y * 2.0, z),
                        rot,
                    },
                });
            }
        };
        for p in &self.pieces {
            put(p.kind, p.at.0, p.at.1, p.yaw_deg, p.high);
            // A piece in the very middle is its own other half.
            if p.at != (0.0, 0.0) {
                put(p.kind, -p.at.0, -p.at.1, p.yaw_deg + 180.0, p.high);
            }
        }
        // The bounds: fences along the flanks, containers behind the spawns.
        let half = self.size_m * 0.5;
        for (kind, flank) in [(PieceKind::Fence, true), (PieceKind::Container, false)] {
            let s = self.size(kind);
            let n = libm::ceilf(self.size_m / s.x) as i32;
            let step = self.size_m / n as f32;
            for k in 0..n {
                let along = (k as f32 + 0.5) * step - half;
                let off = half + s.z * 0.5;
                for side in [1.0, -1.0] {
                    if flank {
                        put(kind, off * side, along * side, 90.0, 1);
                    } else {
                        put(kind, along * side, off * side, 0.0, 1);
                    }
                }
            }
        }
        out
    }

    /// The shapes of a piece of `kind`, from the middle of its footprint, and
    /// their colours. All are boxes: the clients draw no other kind of solid.
    pub fn shapes(&self, kind: PieceKind) -> Vec<(Shape, Isometry, [f32; 3])> {
        let s = self.size(kind);
        let cuboid = |x: f32, y: f32, z: f32, at: Vec3, c| {
            (
                Shape::Cuboid(Vec3::new(x, y, z) * 0.5),
                Isometry::from_pos(at),
                c,
            )
        };
        let whole = |c| vec![cuboid(s.x, s.y, s.z, Vec3::Y * s.y * 0.5, c)];
        match kind {
            PieceKind::Container => whole([0.36, 0.10, 0.05]),
            PieceKind::Fence => whole([0.22, 0.24, 0.25]),
            PieceKind::Barrier => whole([0.60, 0.58, 0.52]),
            // Three cars, the middle one a little narrower.
            PieceKind::CarStack => [
                ([0.10, 0.17, 0.30], 1.0),
                ([0.42, 0.30, 0.08], 0.9),
                ([0.34, 0.34, 0.33], 1.0),
            ]
            .into_iter()
            .zip(0..)
            .map(|((c, w), k)| {
                let h = s.y / 3.0;
                cuboid(s.x * w, h, s.z * w, Vec3::Y * h * (k as f32 + 0.5), c)
            })
            .collect(),
            // A heap: slabs that get smaller and higher toward the middle.
            PieceKind::ScrapPile => [
                ((1.0, 0.3, 0.62), 0.0, [0.26, 0.15, 0.08]),
                ((0.62, 0.36, 1.0), 0.0, [0.30, 0.17, 0.09]),
                ((0.62, 0.62, 0.62), 45.0, [0.22, 0.20, 0.19]),
                ((0.4, 1.0, 0.36), 15.0, [0.36, 0.17, 0.07]),
            ]
            .into_iter()
            .map(|((x, y, z), yaw, c)| {
                let (shape, mut at, c) =
                    cuboid(s.x * x, s.y * y, s.z * z, Vec3::Y * s.y * y * 0.5, c);
                at.rot = about_y(yaw);
                (shape, at, c)
            })
            .collect(),
            PieceKind::Crane => {
                let (yellow, jib) = ([0.70, 0.42, 0.04], s.y - 1.0);
                vec![
                    cuboid(s.x, 1.0, s.z, Vec3::Y * 0.5, [0.45, 0.44, 0.42]),
                    cuboid(
                        TOWER_M,
                        s.y - 1.0,
                        TOWER_M,
                        Vec3::Y * (s.y + 1.0) * 0.5,
                        yellow,
                    ),
                    cuboid(20.0, 1.0, 1.0, Vec3::new(5.0, jib, 0.0), yellow),
                ]
            }
            PieceKind::Gantry => {
                let (leg, beam, c) = ((s.x - LEG_M) * 0.5, 1.2, [0.72, 0.36, 0.03]);
                vec![
                    cuboid(LEG_M, s.y, s.z, Vec3::new(-leg, s.y * 0.5, 0.0), c),
                    cuboid(LEG_M, s.y, s.z, Vec3::new(leg, s.y * 0.5, 0.0), c),
                    cuboid(
                        s.x - 2.0 * LEG_M,
                        beam,
                        s.z,
                        Vec3::Y * (s.y - beam * 0.5),
                        c,
                    ),
                ]
            }
        }
    }

    /// The ground's chunks.
    pub fn source(&self) -> YardSource {
        YardSource { map: self.clone() }
    }
}

/// A piece where it stands.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Placed {
    /// What it is.
    pub kind: PieceKind,
    /// The middle of its footprint, on the ground or on the piece below.
    pub at: Isometry,
}

/// The yard's ground.
#[derive(Clone, Debug)]
pub struct YardSource {
    map: BrawlMap,
}

impl ChunkSource for YardSource {
    fn chunk(&self, c: ChunkCoord) -> Chunk {
        let v = c.voxel();
        let mut chunk = Chunk::air();
        // The ground is the same all the way up a column.
        for z in 0..SAMPLES {
            for x in 0..SAMPLES {
                let g = sample_index(c, x, 0, z);
                let (wx, wz) = (g.x as f32 * v, g.z as f32 * v);
                let ground = self.map.height(wx, wz);
                let top = self.map.surface(wx, wz) as u8;
                for y in 0..SAMPLES {
                    let below = (g.y + y as i64) as f32 * v - ground;
                    let i = index(x, y, z);
                    chunk.sdf[i] = fate_world::voxel::quantise(below / v);
                    chunk.mat[i] = match chunk.sdf[i] {
                        0.. => Material::Air as u8,
                        _ if below > -1.5 => top,
                        _ => Material::Dirt as u8,
                    };
                }
            }
        }
        chunk
    }

    fn surface_layers(&self, _x: i64, _z: i64, lod: u8) -> (i64, i64) {
        let c = ChunkCoord::at_lod(0, 0, 0, lod);
        let band = 2.0 * c.voxel();
        let (lo, hi) = self.map.bounds();
        (
            libm::floorf((lo - band) / c.size()) as i64,
            libm::floorf((hi + band) / c.size()) as i64,
        )
    }
}

/// A box on the ground, seen from above.
#[derive(Copy, Clone, Debug)]
struct Solid {
    x: f32,
    z: f32,
    half: (f32, f32),
    /// The way its length runs.
    dir: (f32, f32),
    /// Its height above the ground, m.
    top: f32,
}

impl Solid {
    /// `(x, z)` along its length and across it.
    fn local(&self, x: f32, z: f32) -> (f32, f32) {
        let (dx, dz) = (x - self.x, z - self.z);
        (
            dx * self.dir.0 + dz * self.dir.1,
            dz * self.dir.0 - dx * self.dir.1,
        )
    }

    /// How far `(x, z)` is from it, m; 0 inside.
    fn distance(&self, x: f32, z: f32) -> f32 {
        let (a, b) = self.local(x, z);
        let (a, b) = (
            (a.abs() - self.half.0).max(0.0),
            (b.abs() - self.half.1).max(0.0),
        );
        libm::sqrtf(a * a + b * b)
    }

    /// The straight line from `p` to `q` passes through it.
    fn blocks(&self, p: Vec3, q: Vec3) -> bool {
        let (a, b) = (self.local(p.x, p.z), self.local(q.x, q.z));
        let (mut from, mut to) = (0.0f32, 1.0f32);
        for (s, e, half) in [(a.0, b.0, self.half.0), (a.1, b.1, self.half.1)] {
            let d = e - s;
            if d.abs() < 1e-6 {
                if s.abs() > half {
                    return false;
                }
                continue;
            }
            let (t0, t1) = ((-half - s) / d, (half - s) / d);
            from = from.max(t0.min(t1));
            to = to.min(t0.max(t1));
        }
        from < to
    }
}

/// Side of a cell of the bots' map, m.
const CELL_M: f32 = 2.5;
/// A bot's middle keeps this far from anything solid, m, and rather
/// [`ROOMY_M`].
const CLEAR_M: f32 = 2.0;
const ROOMY_M: f32 = 4.0;
/// Anything taller than this stops a shot, m.
const SHOT_M: f32 = 2.2;

/// The yard as the bots know it: where they can drive and what stops a shot.
#[derive(Clone, Debug)]
pub struct YardPlan {
    solids: Vec<Solid>,
    /// Cells a side.
    n: i32,
    half: f32,
    /// What a cell costs to cross, 0 for never.
    cost: Vec<u8>,
}

impl YardPlan {
    /// The plan of `map`.
    pub fn new(map: &BrawlMap) -> Self {
        let mut solids: Vec<Solid> = Vec::new();
        for p in map.placed() {
            let base = map.height(p.at.pos.x, p.at.pos.z);
            for (shape, iso, _) in map.shapes(p.kind) {
                let Shape::Cuboid(h) = shape else { continue };
                let at = p.at.pos + p.at.rot * iso.pos;
                // Beams overhead are nobody's way.
                if at.y - h.y > base + 3.5 {
                    continue;
                }
                let dir = p.at.rot * iso.rot * Vec3::X;
                solids.push(Solid {
                    x: at.x,
                    z: at.z,
                    half: (h.x, h.z),
                    dir: (dir.x, dir.z),
                    top: at.y + h.y - base,
                });
            }
        }
        let half = map.size_m * 0.5;
        let n = libm::ceilf(map.size_m / CELL_M) as i32;
        let mut plan = Self {
            solids,
            n,
            half,
            cost: Vec::new(),
        };
        plan.cost = (0..n * n)
            .map(|c| {
                let p = plan.middle(c);
                let near = plan
                    .solids
                    .iter()
                    .map(|s| s.distance(p.x, p.z))
                    .fold(f32::MAX, f32::min);
                match near {
                    d if d < CLEAR_M => 0,
                    d if d < ROOMY_M => 3,
                    _ => 2,
                }
            })
            .collect();
        plan
    }

    /// The middle of cell `c`.
    fn middle(&self, c: i32) -> Vec3 {
        let at = |k: i32| (k as f32 + 0.5) * CELL_M - self.half;
        Vec3::new(at(c % self.n), 0.0, at(c / self.n))
    }

    /// The cell `p` is in, the nearest if it is outside.
    fn cell(&self, p: Vec3) -> i32 {
        let at = |v: f32| (libm::floorf((v + self.half) / CELL_M) as i32).clamp(0, self.n - 1);
        at(p.z) * self.n + at(p.x)
    }

    /// A vehicle can stand at `p`.
    pub fn open(&self, p: Vec3) -> bool {
        self.cost[self.cell(p) as usize] > 0
    }

    /// `p`, or the middle of the nearest cell a vehicle can stand in.
    pub fn nearest_open(&self, p: Vec3) -> Vec3 {
        if self.open(p) {
            return p;
        }
        let d = |c: i32| {
            let m = self.middle(c);
            (m.x - p.x) * (m.x - p.x) + (m.z - p.z) * (m.z - p.z)
        };
        // Ring by ring, and one ring more: a corner is farther than a side.
        let (n, c) = (self.n, self.cell(p));
        let ring = |r: i32| {
            (-r..=r)
                .flat_map(move |dz| (-r..=r).map(move |dx| (dx, dz)))
                .filter(move |(dx, dz)| dx.abs().max(dz.abs()) == r)
                .map(move |(dx, dz)| (c % n + dx, c / n + dz))
                .filter(move |(x, z)| (0..n).contains(x) && (0..n).contains(z))
                .map(move |(x, z)| z * n + x)
                .filter(|c| self.cost[*c as usize] > 0)
        };
        let Some(first) = (1..n).find(|r| ring(*r).next().is_some()) else {
            return p;
        };
        (first..=first + first / 2 + 1)
            .flat_map(ring)
            .min_by(|a, b| d(*a).total_cmp(&d(*b)))
            .map_or(p, |c| self.middle(c))
    }

    /// Nothing tall stands between `a` and `b`, so a shot can pass.
    pub fn sees(&self, a: Vec3, b: Vec3) -> bool {
        !self.solids.iter().any(|s| s.top > SHOT_M && s.blocks(a, b))
    }

    /// A vehicle can drive straight from `a` to `b`. The first metres do not
    /// count: it may stand close to something already.
    fn straight(&self, a: Vec3, b: Vec3) -> bool {
        let (dx, dz) = (b.x - a.x, b.z - a.z);
        let len = libm::sqrtf(dx * dx + dz * dz);
        let steps = libm::ceilf(len) as i32;
        (0..=steps)
            .map(|k| k as f32 / steps.max(1) as f32)
            .filter(|t| t * len > CELL_M)
            .all(|t| self.open(Vec3::new(a.x + dx * t, 0.0, a.z + dz * t)))
    }

    /// The cells from `a` to `b`, the cheapest way. Empty if there is none.
    fn path(&self, a: Vec3, b: Vec3) -> Vec<i32> {
        let (from, to) = (self.cell(a), self.cell(b));
        let n = self.n;
        let ahead = |c: i32| {
            let (dx, dz) = (
                (c % n - to % n).unsigned_abs(),
                (c / n - to / n).unsigned_abs(),
            );
            2 * (10 * dx.max(dz) + 4 * dx.min(dz))
        };
        let mut best = vec![u32::MAX; self.cost.len()];
        let mut back = vec![-1i32; self.cost.len()];
        let mut open = BinaryHeap::new();
        best[from as usize] = 0;
        open.push(Reverse((ahead(from), from)));
        while let Some(Reverse((f, c))) = open.pop() {
            if c == to {
                break;
            }
            let g = best[c as usize];
            if f > g + ahead(c) {
                continue;
            }
            for (dx, dz) in [
                (1, 0),
                (-1, 0),
                (0, 1),
                (0, -1),
                (1, 1),
                (1, -1),
                (-1, 1),
                (-1, -1),
            ] {
                let (x, z) = (c % n + dx, c / n + dz);
                if !(0..n).contains(&x) || !(0..n).contains(&z) {
                    continue;
                }
                let next = z * n + x;
                let cost = u32::from(self.cost[next as usize]);
                // No cutting a corner.
                let corner = dx != 0
                    && dz != 0
                    && (self.cost[(c / n * n + x) as usize] == 0
                        || self.cost[(z * n + c % n) as usize] == 0);
                if cost == 0 || corner {
                    continue;
                }
                let to_next = g + cost * if dx != 0 && dz != 0 { 14 } else { 10 };
                if to_next < best[next as usize] {
                    best[next as usize] = to_next;
                    back[next as usize] = c;
                    open.push(Reverse((to_next + ahead(next), next)));
                }
            }
        }
        if best[to as usize] == u32::MAX {
            return Vec::new();
        }
        let mut path = vec![to];
        while let Some(c) = path.last().copied().filter(|c| *c != from) {
            path.push(back[c as usize]);
        }
        path.reverse();
        path
    }

    /// How long the way from `a` to `b` is, m. `None` if there is none.
    pub fn route_m(&self, a: Vec3, b: Vec3) -> Option<f32> {
        let p = self.path(a, b);
        (!p.is_empty()).then(|| {
            p.windows(2)
                .map(|w| (self.middle(w[0]) - self.middle(w[1])).length())
                .sum()
        })
    }

    /// Where to drive to get from `a` to `b`: the farthest point of the way
    /// there that a straight line reaches.
    pub fn toward(&self, a: Vec3, b: Vec3) -> Vec3 {
        let goal = self.nearest_open(b);
        if self.straight(a, goal) {
            return goal;
        }
        let start = self.nearest_open(a);
        let path = self.path(start, goal);
        path.iter()
            .rev()
            .map(|c| self.middle(*c))
            .find(|p| self.straight(a, *p))
            .unwrap_or(start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> BrawlMap {
        crate::activity::find("activity.scrapyard_brawl")
            .and_then(|d| d.brawl)
            .expect("brawl rules")
            .map
    }

    /// Each half is the other turned half a turn, so the sides are fair.
    #[test]
    fn both_halves_are_the_same() {
        let m = map();
        for k in 0..2000 {
            let (x, z) = ((k % 50) as f32 * 5.0 - 122.0, (k / 50) as f32 * 3.0);
            assert!(
                (m.height(x, z) - m.height(-x, -z)).abs() < 1e-4,
                "({x}, {z})"
            );
            assert_eq!(m.surface(x, z), m.surface(-x, -z), "({x}, {z})");
        }
        let all = m.placed();
        for p in &all {
            let twin = all.iter().any(|q| {
                let d = Vec3::new(
                    p.at.pos.x + q.at.pos.x,
                    p.at.pos.y - q.at.pos.y,
                    p.at.pos.z + q.at.pos.z,
                );
                q.kind == p.kind && d.length() < 0.01
            });
            assert!(twin, "{p:?}");
        }
        for k in 0..6 {
            let (a, b) = (m.spawn(0, k).pos, m.spawn(1, k).pos);
            assert!(Vec3::new(a.x + b.x, a.y - b.y, a.z + b.z).length() < 1e-3);
        }
    }

    /// No slope is steeper than a truck climbs (about 25°).
    #[test]
    fn the_ground_is_drivable() {
        let m = map();
        let (mut steepest, mut lo, mut hi) = (0.0f32, 0.0f32, 0.0f32);
        for z in -124..124 {
            for x in -124..124 {
                let (x, z) = (x as f32, z as f32);
                let h = m.height(x, z);
                let slope = libm::hypotf(m.height(x + 0.5, z) - h, m.height(x, z + 0.5) - h) / 0.5;
                steepest = steepest.max(slope);
                (lo, hi) = (lo.min(h), hi.max(h));
            }
        }
        assert!(steepest < 0.47, "the steepest slope is {steepest}");
        let b = m.bounds();
        assert!(b.0 <= lo && hi <= b.1, "{lo} to {hi} outside {b:?}");
        assert!(lo < -1.0 && hi > 1.0, "a ditch and a berm: {lo} to {hi}");
    }

    /// Every spawn has a way to the zone and to both flanks, and the way to
    /// the zone is about as long for all of them.
    #[test]
    fn every_spawn_reaches_the_zone_and_the_flanks() {
        let m = map();
        let plan = YardPlan::new(&m);
        for team in 0..2 {
            for k in 0..15 {
                let at = m.spawn(team, k).pos;
                assert!(plan.open(at), "team {team} player {k} spawns in the way");
                for to in [(0.0, 0.0), (112.0, 0.0), (-112.0, 0.0)] {
                    let way = plan.route_m(at, plan.nearest_open(Vec3::new(to.0, 0.0, to.1)));
                    let way =
                        way.unwrap_or_else(|| panic!("team {team} player {k}: no way to {to:?}"));
                    assert!(way < 230.0, "team {team} player {k}: {way} m to {to:?}");
                }
            }
        }
    }

    /// The lanes are wide enough for two trucks to pass, 10 m or more, from
    /// spawn side to spawn side.
    #[test]
    fn three_lanes_and_both_flanks_are_clear() {
        let m = map();
        let plan = YardPlan::new(&m);
        for x in [-75.0f32, 75.0] {
            for z in -80..=80 {
                let at = |dx: f32| {
                    plan.solids
                        .iter()
                        .map(|s| s.distance(x + dx, z as f32))
                        .fold(f32::MAX, f32::min)
                };
                assert!(
                    at(0.0) >= 5.0,
                    "the lane at x = {x} is {} m from something at z = {z}",
                    at(0.0)
                );
            }
        }
        for z in 14..=60 {
            for z in [z as f32, -z as f32] {
                let near = plan
                    .solids
                    .iter()
                    .map(|s| s.distance(0.0, z))
                    .fold(f32::MAX, f32::min);
                assert!(
                    near >= 5.0,
                    "the middle lane is {near} m from something at z = {z}"
                );
            }
        }
    }

    #[test]
    fn a_container_stops_a_shot_and_a_barrier_does_not() {
        let m = map();
        let plan = YardPlan::new(&m);
        for p in m.placed() {
            let across = p.at.rot * Vec3::Z * 4.0;
            let (a, b) = (p.at.pos - across, p.at.pos + across);
            if p.kind == PieceKind::Container {
                assert!(!plan.sees(a, b), "{p:?}");
            }
        }
        assert!(
            plan.sees(Vec3::new(0.0, 0.0, 14.0), Vec3::new(0.0, 0.0, -14.0)),
            "through the gantry"
        );
        assert!(
            plan.sees(Vec3::new(12.0, 0.0, 12.0), Vec3::ZERO),
            "over a barrier"
        );
    }
}
